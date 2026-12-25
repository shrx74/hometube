//! The one place that decides how a connection leaves this computer: through the proxy or
//! not, and whether YouTube itself may be asked. What can't keep to that is refused with a
//! message, never sent another way.

use crate::store::Settings;
use crate::util::MayFail;
use std::ffi::OsString;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;
use ureq::http::Response;
use ureq::{Agent, Body};

/// Sent with every request. It says nothing about the person, the computer or this app.
pub const USER_AGENT: &str = "Mozilla/5.0";
/// So a server that sends in circles is left alone.
const MOST_MOVES: usize = 6;

/// What the person chose in Settings about connections.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rule {
    /// As typed; empty for none.
    pub proxy: String,
    /// Whether YouTube's own addresses may be asked.
    pub youtube: bool,
}

/// Whether video comes through the person's own server. "Never contact YouTube" needs that too.
pub fn via_server(s: &Settings) -> bool {
    !s.direct() && (s.through_server || s.strict_server_only)
}

/// What may be done about a video the person's own server can't give.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beyond {
    /// Get it from YouTube directly.
    Fetch,
    /// Only once the person says so.
    Ask,
    Never,
}

impl Beyond {
    pub fn of(s: &Settings, agreed: bool) -> Self {
        let first = s.through_server && !s.direct() && !agreed;
        match (s.strict_server_only, first) {
            (true, _) => Self::Never,
            (_, true) => Self::Ask,
            _ => Self::Fetch,
        }
    }
}

impl Rule {
    pub fn of(s: &Settings) -> Self {
        Self {
            proxy: s.proxy.trim().into(),
            youtube: !via_server(s),
        }
    }

    /// For a video the person said may come from YouTube directly. "Never" stays never.
    pub fn agreed(s: &Settings) -> Self {
        Self {
            youtube: !s.strict_server_only,
            ..Self::of(s)
        }
    }

    /// Whether this address may be asked, and there is a way to it. This computer's own ones need
    /// no proxy, so one that can't be read doesn't stand in their way.
    pub fn reaches(&self, url: &str) -> Result<(), String> {
        self.allows(url)?;
        if !host_of(url).is_some_and(|h| is_this_computer(&h)) {
            read_proxy(&self.proxy)?;
        }
        Ok(())
    }

    /// Whether this address may be asked at all.
    pub fn allows(&self, url: &str) -> Result<(), String> {
        if !self.youtube && is_youtube(url) {
            return Err("Not asked: Privacy settings keep HomeTube away from YouTube.".into());
        }
        Ok(())
    }
}

/// The kinds of proxy there are, with the names of other computers always looked up by the
/// proxy: looking them up here would tell the network what is watched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Http,
    Https,
    Socks4,
    Socks5,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proxy {
    pub kind: Kind,
    pub host: String,
    pub port: u16,
    pub login: Option<(String, String)>,
}

/// The one spelling every program understands. "" stays "", so there is no proxy.
pub fn normalize_proxy_url(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    let (kind, rest) = raw.split_once("://").unwrap_or(("http", raw));
    let kind = kind.to_ascii_lowercase();
    let kind = match kind.as_str() {
        "socks" | "socks5" => "socks5h",
        "socks4" => "socks4a",
        k => k,
    };
    format!("{kind}://{rest}")
}

/// Reads a proxy address. `Ok(None)` only when nothing was entered: what can't be read is an
/// error, so that it never counts as "no proxy".
pub fn read_proxy(raw: &str) -> Result<Option<Proxy>, String> {
    let all = normalize_proxy_url(raw);
    if all.is_empty() {
        return Ok(None);
    }
    let bad = |why: &str| format!("Invalid proxy address: {why}");
    if all.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(bad("it has a space in it"));
    }
    let (kind, rest) = all.split_once("://").unwrap_or_default();
    let (kind, usual) = match kind {
        "http" => (Kind::Http, 80),
        "https" => (Kind::Https, 443),
        "socks4a" => (Kind::Socks4, 1080),
        "socks5h" => (Kind::Socks5, 1080),
        _ => return Err(bad("it has to start with http://, https:// or socks5h://")),
    };
    let place = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (login, place) = match place.rsplit_once('@') {
        Some((who, place)) => {
            let (name, word) = who.split_once(':').unwrap_or((who, ""));
            (Some((decoded(name), decoded(word))), place)
        }
        None => (None, place),
    };
    let (host, port) = split_port(place, usual).ok_or_else(|| bad("the port isn't a number"))?;
    if host.is_empty() {
        return Err(bad("the computer's name is missing"));
    }
    Ok(Some(Proxy {
        kind,
        host,
        port,
        login,
    }))
}

pub fn validate_proxy(raw: &str) -> Result<Option<ureq::Proxy>, String> {
    if read_proxy(raw)?.is_none() {
        return Ok(None);
    }
    ureq::Proxy::new(&normalize_proxy_url(raw))
        .map(Some)
        .map_err(|e| format!("Invalid proxy address: {e}"))
}

/// "host:80", "host" or "[::1]:80" as name and port.
pub fn split_port(place: &str, usual: u16) -> Option<(String, u16)> {
    let (host, port) = match place.strip_prefix('[') {
        Some(rest) => {
            let (host, port) = rest.split_once(']')?;
            (
                host,
                port.strip_prefix(':').or(port.is_empty().then_some("")),
            )
        }
        None => match place.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (place, Some("")),
        },
    };
    let port = match port? {
        "" => usual,
        p => p.parse().ok().filter(|p| *p > 0)?,
    };
    Some((host.into(), port))
}

/// "%40" → "@".
pub fn decoded(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The name of the computer an address leads to, in small letters.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let place = rest.split(['/', '?', '#', '\\']).next()?;
    let place = place.rsplit_once('@').map_or(place, |(_, p)| p);
    let (host, _) = split_port(place, 80)?;
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// YouTube and the computers Google keeps its videos and pictures on.
pub fn is_youtube_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    [
        "youtube.com",
        "youtu.be",
        "youtube-nocookie.com",
        "youtubei.googleapis.com",
        "youtube.googleapis.com",
        "googlevideo.com",
        "ytimg.com",
        "ggpht.com",
        "googleusercontent.com",
        "gvt1.com",
        "google.com",
    ]
    .iter()
    .any(|d| {
        host.strip_suffix(d)
            .is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
    })
}

pub fn is_youtube(url: &str) -> bool {
    host_of(url).is_some_and(|h| is_youtube_host(&h))
}

pub fn is_this_computer(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// How long something may take.
#[derive(Clone, Copy)]
pub struct Patience {
    pub connect: Duration,
    pub answer: Option<Duration>,
    pub body: Option<Duration>,
    pub whole: Option<Duration>,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(5),
            answer: None,
            body: None,
            whole: Some(Duration::from_secs(45)),
        }
    }
}

/// Asks for things over HTTP by the rule it was made with.
#[derive(Clone)]
pub struct Client {
    rule: Rule,
    /// For this computer's own addresses, which no proxy could reach.
    near: Agent,
    /// For everything else; an error when the proxy can't be used.
    far: Result<Agent, String>,
}

impl Client {
    pub fn new(rule: &Rule, p: Patience) -> Self {
        let agent = |proxy| -> Agent {
            Agent::config_builder()
                .timeout_connect(Some(p.connect))
                .timeout_recv_response(p.answer)
                .timeout_recv_body(p.body)
                .timeout_global(p.whole)
                .http_status_as_error(false)
                .user_agent(USER_AGENT)
                // Each address on the way is looked at in `get`.
                .max_redirects(0)
                .proxy(proxy)
                .build()
                .into()
        };
        Self {
            rule: rule.clone(),
            near: agent(None),
            far: validate_proxy(&rule.proxy).map(agent),
        }
    }

    pub fn rule(&self) -> &Rule {
        &self.rule
    }

    /// Asks for `url` and goes where the answer points, with the same rule for every step.
    pub fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        within: Option<Duration>,
    ) -> Result<Response<Body>, String> {
        let mut at = url.to_string();
        for _ in 0..=MOST_MOVES {
            if !crate::api::is_http_url(&at) {
                return Err("Refused to open an unsupported address.".into());
            }
            self.rule.allows(&at)?;
            let near = host_of(&at).is_some_and(|h| is_this_computer(&h));
            let agent = if near {
                &self.near
            } else {
                self.far.as_ref().map_err(String::clone)?
            };
            let mut ask = agent.get(&at);
            for (name, value) in headers {
                ask = ask.header(*name, *value);
            }
            let resp = match within {
                Some(t) => ask.config().timeout_global(Some(t)).build().call(),
                None => ask.call(),
            }
            .map_err(|e| e.to_string())?;
            let next = matches!(resp.status().as_u16(), 301 | 302 | 303 | 307 | 308)
                .then(|| resp.headers().get("location")?.to_str().ok())
                .flatten()
                .and_then(|to| joined(&at, to));
            match next {
                Some(to) => at = to,
                None => return Ok(resp),
            }
        }
        Err("The server sent this request in circles.".into())
    }

    /// Where `url` points to, without going there.
    pub fn leads_to(&self, url: &str) -> Result<Option<String>, String> {
        self.rule.allows(url)?;
        let resp = self
            .far
            .as_ref()
            .map_err(String::clone)?
            .get(url)
            .config()
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .call()
            .map_err(|e| e.to_string())?;
        let to = resp.headers().get("location").and_then(|l| l.to_str().ok());
        Ok(to.and_then(|to| joined(url, to)))
    }

    /// Hands `json` to `url`. Nothing is followed from there: it would get what was handed over.
    pub fn post(
        &self,
        url: &str,
        json: &serde_json::Value,
        within: Duration,
    ) -> Result<Response<Body>, String> {
        if !crate::api::is_http_url(url) {
            return Err("Refused to open an unsupported address.".into());
        }
        self.rule.allows(url)?;
        let near = host_of(url).is_some_and(|h| is_this_computer(&h));
        let agent = if near {
            &self.near
        } else {
            self.far.as_ref().map_err(String::clone)?
        };
        agent
            .post(url)
            .config()
            .timeout_global(Some(within))
            .build()
            .send_json(json)
            .map_err(|e| e.to_string())
    }
}

/// Where `to` leads when it is found at `from`.
fn joined(from: &str, to: &str) -> Option<String> {
    let to = to.split('#').next()?.trim();
    if to.contains("://") {
        return Some(to.into());
    }
    let (kind, rest) = from.split_once("://")?;
    if let Some(rest) = to.strip_prefix("//") {
        return Some(format!("{kind}://{rest}"));
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (place, path) = rest.split_at(end);
    if to.starts_with('/') {
        return Some(format!("{kind}://{place}{to}"));
    }
    let path = path.split(['?', '#']).next().unwrap_or("");
    if to.starts_with('?') {
        return Some(format!("{kind}://{place}{path}{to}"));
    }
    let folder = path.rsplit_once('/').map_or("", |(f, _)| f);
    Some(format!("{kind}://{place}{folder}/{to}"))
}

/// These name places that a proxy isn't used for. They are meant for the computer's own proxy, but
/// the video engine, ffmpeg and other players would leave out HomeTube's for them too.
const EXCEPTIONS: [&str; 2] = ["no_proxy", "NO_PROXY"];

static FOR_OTHERS: OnceLock<Vec<(&'static str, OsString)>> = OnceLock::new();

/// Call first of all, before anything else runs that could be reading them.
pub fn drop_exceptions() {
    let had = EXCEPTIONS.map(|name| (name, std::env::var_os(name)));
    for name in EXCEPTIONS {
        std::env::remove_var(name);
    }
    let had = had.into_iter().filter_map(|(n, v)| Some((n, v?)));
    FOR_OTHERS
        .set(had.collect())
        .may_fail("a second call has nothing left to keep");
}

/// For a program that has nothing to do with videos: it finds everything as the person set it.
pub fn with_exceptions(c: &mut Command) {
    c.envs(FOR_OTHERS.get().into_iter().flatten().cloned());
}

/// For a program that fetches videos.
pub fn without_exceptions(c: &mut Command) {
    for name in EXCEPTIONS {
        c.env_remove(name);
    }
}

/// The proxy for ffmpeg, which goes around every kind but plain HTTP ones: a bridge on this
/// computer that passes everything on to the real one. `Ok(None)` without a proxy.
pub fn for_ffmpeg(proxy: &str) -> Result<Option<String>, String> {
    if read_proxy(proxy)?.is_none() {
        return Ok(None);
    }
    crate::bridge::shared(&Rule {
        proxy: proxy.into(),
        youtube: true,
    })
    .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locks::Mutex;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    fn rule(proxy: &str, youtube: bool) -> Rule {
        Rule {
            proxy: proxy.into(),
            youtube,
        }
    }

    /// Notes the first line of every request and gives each the same answer.
    fn server(answer: String) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap().to_string();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let notes = seen.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut lines = BufReader::new(c.try_clone().unwrap()).lines();
                let all: Vec<String> = lines
                    .by_ref()
                    .map_while(Result::ok)
                    .take_while(|l| !l.is_empty())
                    .collect();
                notes.lock().push(all.join("\n"));
                let _ = c.write_all(answer.as_bytes());
            }
        });
        (at, seen)
    }

    fn ok() -> String {
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi".into()
    }

    fn moved(to: &str) -> String {
        format!(
            "HTTP/1.1 302 F\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    }

    #[test]
    fn programs_that_fetch_videos_hear_of_no_exceptions() {
        let mut c = Command::new("x");
        c.env("NO_PROXY", "*").env("no_proxy", "*").env("A", "b");
        without_exceptions(&mut c);
        let left: Vec<_> = c.get_envs().filter(|(_, v)| v.is_some()).collect();
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn a_proxy_that_cannot_be_read_only_stops_what_needs_it() {
        let rule = Rule {
            proxy: "sock5://127.0.0.1:9050".into(),
            youtube: true,
        };
        assert!(rule.reaches("http://127.0.0.1:28473/videoplayback").is_ok());
        for away in ["https://server.example/a", "https://r1.googlevideo.com/a"] {
            let why = rule.reaches(away).unwrap_err();
            assert!(why.contains("proxy"), "{why}");
        }
        let strict = Rule {
            proxy: String::new(),
            youtube: false,
        };
        assert!(strict.reaches("https://r1.googlevideo.com/a").is_err());
    }

    #[test]
    fn every_spelling_of_a_proxy_is_understood_alike() {
        for (typed, meant) in [
            ("127.0.0.1:8080", "http://127.0.0.1:8080"),
            ("HTTP://127.0.0.1:8080", "http://127.0.0.1:8080"),
            ("socks://127.0.0.1:9050", "socks5h://127.0.0.1:9050"),
            ("Socks5://127.0.0.1:9050", "socks5h://127.0.0.1:9050"),
            ("socks4://127.0.0.1:9050", "socks4a://127.0.0.1:9050"),
            ("https://p.example", "https://p.example"),
        ] {
            assert_eq!(normalize_proxy_url(typed), meant);
            assert!(validate_proxy(typed).unwrap().is_some(), "{typed}");
        }
        let p = read_proxy("me:p%40ss@[::1]:81").unwrap().unwrap();
        assert_eq!((p.kind, p.host.as_str(), p.port), (Kind::Http, "::1", 81));
        assert_eq!(p.login, Some(("me".into(), "p@ss".into())));
    }

    #[test]
    fn a_proxy_that_cannot_be_read_is_never_no_proxy() {
        for bad in [
            "sock5://a:1",
            "http://",
            "http://a:99999",
            "http://a:x",
            "a b:80",
            "://",
            "http://:80",
        ] {
            assert!(read_proxy(bad).is_err(), "{bad}");
            assert!(validate_proxy(bad).is_err(), "{bad}");
            let c = Client::new(&rule(bad, true), Patience::default());
            assert!(c
                .get("http://outside.invalid/", &[], None)
                .unwrap_err()
                .contains("proxy"));
        }
        assert!(read_proxy("  ").unwrap().is_none());
    }

    #[test]
    fn youtube_is_recognised_however_it_is_written() {
        for yes in [
            "https://www.youtube.com/watch?v=x",
            "https://youtu.be/x",
            "https://RR1---sn-a.GoogleVideo.com:443/videoplayback",
            "https://yt3.ggpht.com./a",
            "http://me@i.ytimg.com/vi/a.jpg",
            "https://manifest.googlevideo.com?x",
        ] {
            assert!(is_youtube(yes), "{yes}");
        }
        for no in [
            "http://127.0.0.1:3000/vi/a",
            "https://notyoutube.com/",
            "https://youtube.com.example/",
            "https://sponsor.ajay.app/youtube.com",
        ] {
            assert!(!is_youtube(no), "{no}");
        }
    }

    #[test]
    fn the_switches_decide_about_youtube() {
        let mut s = Settings::default();
        for (via, never, usual, agreed) in [
            (true, false, false, true),
            (true, true, false, false),
            (false, false, true, true),
            (false, true, false, false),
        ] {
            (s.through_server, s.strict_server_only) = (via, never);
            assert_eq!(Rule::of(&s).youtube, usual, "{via} {never}");
            assert_eq!(Rule::agreed(&s).youtube, agreed, "{via} {never}");
            assert_eq!(Beyond::of(&s, false) == Beyond::Fetch, usual);
            assert_eq!(Beyond::of(&s, true) == Beyond::Fetch, agreed);
            assert_eq!(Beyond::of(&s, false) == Beyond::Never, never);
        }
        // Without a server YouTube is asked for everything, unless "never" is on: that wins.
        (s.youtube_direct, s.through_server) = (true, true);
        for (never, asked) in [(false, true), (true, false)] {
            s.strict_server_only = never;
            assert_eq!((s.direct(), Rule::of(&s).youtube), (asked, asked));
            assert_eq!(via_server(&s), never);
            assert_eq!(Beyond::of(&s, false) == Beyond::Fetch, asked);
        }
        s.come_from_youtube(true);
        assert!(s.direct(), "chosen last");
        s.come_from_youtube(false);
        assert!(!s.direct() && via_server(&s));

        let c = Client::new(&rule("", false), Patience::default());
        let e = c.get("https://youtu.be/x", &[], None).unwrap_err();
        assert!(e.contains("Privacy"), "{e}");
    }

    #[test]
    fn everything_outside_takes_the_proxy_and_this_computer_does_not() {
        let (proxy, asked) = server(ok());
        let (own, seen) = server(ok());
        let c = Client::new(&rule(&proxy, true), Patience::default());
        c.get(&format!("http://{own}/a"), &[], None).unwrap();
        assert_eq!((asked.lock().len(), seen.lock().len()), (0, 1));
        let _ = c.get("http://outside.invalid/b", &[], None);
        assert_eq!((asked.lock().len(), seen.lock().len()), (1, 1));
        assert!(asked.lock()[0].contains("outside.invalid"));
        assert!(!seen.lock()[0].to_lowercase().contains("hometube"));
        assert!(!seen.lock()[0].to_lowercase().contains("ureq"));
    }

    #[test]
    fn an_answer_that_points_elsewhere_gets_the_same_rule() {
        // From this computer to the outside: through the proxy, like anything else.
        let (proxy, asked) = server(ok());
        let (own, _) = server(moved("http://outside.invalid/b"));
        let c = Client::new(&rule(&proxy, true), Patience::default());
        let _ = c.get(&format!("http://{own}/a"), &[], None);
        assert_eq!(asked.lock().len(), 1);
        // And to YouTube: not at all, when that is switched off.
        let (own, _) = server(moved("https://r1.googlevideo.com/videoplayback"));
        let c = Client::new(&rule("", false), Patience::default());
        let e = c.get(&format!("http://{own}/a"), &[], None).unwrap_err();
        assert!(e.contains("Privacy"), "{e}");
        let (own, _) = server(moved("/again"));
        let e = c.get(&format!("http://{own}/a"), &[], None).unwrap_err();
        assert!(e.contains("circles"), "{e}");
    }

    #[test]
    fn addresses_are_put_together() {
        let from = "http://a.example:1/b/c?d";
        for (to, all) in [
            ("https://x/y", "https://x/y"),
            ("//x/y", "http://x/y"),
            ("/y?z#w", "http://a.example:1/y?z"),
            ("y", "http://a.example:1/b/y"),
            ("?e", "http://a.example:1/b/c?e"),
        ] {
            assert_eq!(joined(from, to).unwrap(), all);
        }
    }

    #[test]
    fn only_this_computer_counts_as_this_computer() {
        let near = |url: &str| host_of(url).is_some_and(|h| is_this_computer(&h));
        assert!(near("http://127.0.0.1:28473/api/v1/trending"));
        assert!(near("http://localhost:3000/"));
        assert!(near("http://[::1]:28473/"));
        assert!(near("http://127.0.0.2/"));
        assert!(!near("https://sponsor.ajay.app/"));
        assert!(!near("https://127.0.0.1.evil.com/"));
        assert!(!near("https://localhost.example/"));
    }
}
