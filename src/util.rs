//! Small helpers: times, numbers and links written the way video sites write them.

use crate::api::{split_url, Video};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn now() -> i64 {
    (now_ms() / 1000) as i64
}

pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as i64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// 1234567 → "1.2M"
pub fn short(n: i64) -> String {
    let f = n as f64;
    let (v, unit) = match n {
        i64::MIN..=999 => return n.max(0).to_string(),
        1_000..=999_999 => (f / 1e3, "K"),
        1_000_000..=999_999_999 => (f / 1e6, "M"),
        _ => (f / 1e9, "B"),
    };
    if v < 10.0 {
        let t = format!("{:.1}", (v * 10.0).floor() / 10.0);
        format!("{}{unit}", t.trim_end_matches(".0"))
    } else {
        format!("{}{unit}", v.floor() as i64)
    }
}

/// 1234567 → "1,234,567"
pub fn commas(n: i64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn ago(then: i64) -> String {
    if then <= 0 {
        return String::new();
    }
    let d = (now() - then).max(0);
    let (n, unit) = match d {
        0..=59 => (d, "second"),
        60..=3599 => (d / 60, "minute"),
        3600..=86_399 => (d / 3600, "hour"),
        86_400..=604_799 => (d / 86_400, "day"),
        604_800..=2_591_999 => (d / 604_800, "week"),
        2_592_000..=31_535_999 => (d / 2_592_000, "month"),
        _ => (d / 31_536_000, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Unix time → year, month (1 to 12) and day of the month.
pub fn calendar(t: i64) -> (i64, i64, i64) {
    // Days since 1 March of the year 0, so that a leap day comes last.
    let z = t.div_euclid(86_400) + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = (mp + 2) % 12 + 1;
    let day = doy - (153 * mp + 2) / 5 + 1;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// Unix time → "Dec 21, 2026"
pub fn date(t: i64) -> String {
    let (year, month, day) = calendar(t);
    format!("{} {day}, {year}", MONTHS[(month - 1) as usize])
}

/// "1 view", or as many as `words` say.
pub fn viewed(n: i64, words: String) -> String {
    as_many(n, words, "view")
}

/// "1 subscriber", or as many as `words` say.
pub fn as_many(n: i64, words: String, what: &str) -> String {
    format!("{words} {what}{}", if n == 1 { "" } else { "s" })
}

pub fn views(v: &Video) -> String {
    if v.live {
        return match v.views {
            Some(n) if n > 0 => format!("{} watching", short(n)),
            _ => String::new(),
        };
    }
    match v.views {
        Some(n) if n > 0 => viewed(n, short(n)),
        _ if v.views_text.is_empty() => String::new(),
        // A downloaded file says what it is here instead.
        _ if v.views_text.contains("view") || v.id.starts_with(crate::downloads::FILE) => {
            v.views_text.clone()
        }
        _ => format!("{} views", v.views_text),
    }
}

pub fn when(v: &Video) -> String {
    if v.upcoming {
        return "Upcoming".into();
    }
    if v.live {
        return String::new();
    }
    if !v.published_text.is_empty() {
        return v.published_text.clone();
    }
    ago(v.published)
}

pub fn join_dots(parts: &[String]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" • ")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Video(String, f64),
    Playlist(String),
    Channel(String),
    /// A channel written as a name; the server knows its id.
    Named(String),
}

fn param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query
        .split('&')
        .find_map(|p| p.strip_prefix(key)?.strip_prefix('='))
}

fn seconds(t: &str) -> f64 {
    if let Ok(n) = t.trim_end_matches('s').parse::<f64>() {
        return n;
    }
    let (mut total, mut n) = (0.0, 0.0);
    for c in t.chars() {
        match c {
            '0'..='9' => n = n * 10.0 + c.to_digit(10).unwrap_or(0) as f64,
            'h' => {
                total += n * 3600.0;
                n = 0.0
            }
            'm' => {
                total += n * 60.0;
                n = 0.0
            }
            's' => {
                total += n;
                n = 0.0
            }
            _ => return 0.0,
        }
    }
    total
}

pub fn is_id(s: &str) -> bool {
    s.len() == 11
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Invidious' own page for links that work for everybody: whoever opens one picks a public
/// server there. The person's own server is usually only reachable at home.
pub const INVIDIOUS: &str = "https://redirect.invidious.io";

/// The addresses to share a video by, starting at a second if that isn't 0.
pub fn share_links(id: &str, start: i64) -> [(&'static str, String); 2] {
    let at = |sign: char| {
        if start > 0 {
            format!("{sign}t={start}")
        } else {
            String::new()
        }
    };
    [
        ("Invidious", format!("{INVIDIOUS}/watch?v={id}{}", at('&'))),
        ("YouTube", format!("https://youtu.be/{id}{}", at('?'))),
    ]
}

/// Whether an address is one of a public Invidious server, going by its name.
fn is_invidious(host: &str) -> bool {
    host.ends_with(".invidious.io")
        || host.starts_with("invidious.")
        || host.starts_with("inv.")
        || host == "yewtu.be"
}

/// The address behind a `hometube://` link, which stands for the same one with `https://`. Any web
/// page can send such a link, so only pages of YouTube come through: nothing that changes something,
/// and no place on this computer.
pub fn from_browser(link: &str) -> Option<String> {
    let rest = link.trim().get(SCHEME.len()..)?.trim_start_matches('/');
    // Some programs put the whole address behind it, and browsers then drop the second colon.
    let whole = ["https://", "https//", "http://", "http//"];
    let page = whole.iter().find_map(|w| rest.strip_prefix(w));
    let url = format!("https://{}", page.unwrap_or(rest));
    let (host, _) = split_url(&url)?;
    if !YOUTUBE.contains(&host) || url.len() > 2000 || url.chars().any(char::is_control) {
        return None;
    }
    let plain = |id: &str| {
        let sign = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        (2..=64).contains(&id.len()) && id.bytes().all(sign)
    };
    let fine = match parse_link(&url) {
        Some(Link::Playlist(id) | Link::Channel(id)) => plain(&id),
        Some(Link::Video(..) | Link::Named(_)) => true,
        None => searched(&url).is_some(),
    };
    fine.then_some(url)
}

const YOUTUBE: [&str; 6] = [
    "www.youtube.com",
    "youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtu.be",
    "www.youtube-nocookie.com",
];

/// What the links begin with that the browser hands to HomeTube.
const SCHEME: &str = "hometube:";

pub fn is_from_browser(text: &str) -> bool {
    let start = text.trim_start().get(..SCHEME.len());
    start.is_some_and(|s| s.eq_ignore_ascii_case(SCHEME))
}

/// The words of a search on YouTube.
pub fn searched(url: &str) -> Option<String> {
    let (host, rest) = split_url(url)?;
    let (path, query) = rest.split_once('?')?;
    if !YOUTUBE.contains(&host) || path.trim_matches('/') != "results" {
        return None;
    }
    let words = param(query, "search_query")?.replace('+', " ");
    let words: String = crate::net::decoded(&words)
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    let words = words.trim();
    (!words.is_empty()).then(|| words.into())
}

/// Understands pasted video, playlist and channel addresses.
pub fn parse_link(text: &str) -> Option<Link> {
    let text = text.trim();
    if text.contains(char::is_whitespace) {
        return None;
    }
    let full;
    let url = if text.contains("://") {
        text
    } else if text.starts_with("youtu") || text.starts_with("www.youtu") {
        full = format!("https://{text}");
        &full
    } else {
        return None;
    };
    let (host, rest) = split_url(url)?;
    let host = host.trim_start_matches("www.").trim_start_matches("m.");
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let start = param(query, "t")
        .or(param(query, "start"))
        .map(seconds)
        // "t=inf" is a number too, but no place in a video.
        .filter(|t| t.is_finite() && *t >= 0.0)
        .unwrap_or(0.0);
    let first = path.trim_matches('/');
    if host == "youtu.be" {
        return is_id(first).then(|| Link::Video(first.into(), start));
    }
    let there = is_invidious(host);
    if !there && !host.ends_with("youtube.com") && !host.ends_with("youtube-nocookie.com") {
        return None;
    }
    // Names are looked up by their address on YouTube.
    let named = || {
        Link::Named(if there {
            format!("https://www.youtube.com/{first}")
        } else {
            url.into()
        })
    };
    if let Some(v) = param(query, "v").filter(|v| is_id(v)) {
        return Some(Link::Video(v.into(), start));
    }
    if let Some(l) = param(query, "list") {
        return Some(Link::Playlist(l.into()));
    }
    let mut parts = first.split('/');
    match (parts.next().unwrap_or(""), parts.next()) {
        ("shorts" | "live" | "embed" | "v", Some(id)) if is_id(id) => {
            Some(Link::Video(id.into(), start))
        }
        ("channel", Some(id)) => Some(Link::Channel(id.into())),
        ("c" | "user", Some(_)) => Some(named()),
        (name, _) if name.starts_with('@') => Some(named()),
        _ => None,
    }
}

/// For what may go wrong without the person having to know. `why` tells whoever reads the code.
pub trait MayFail {
    fn may_fail(self, why: &'static str);
}

impl<T, E> MayFail for Result<T, E> {
    fn may_fail(self, _why: &'static str) {}
}

/// Gives memory that isn't used any more back to the computer, in a few seconds and beside the
/// drawing. After a video the system's library keeps hundreds of megabytes of it, and a bit more
/// with every one.
pub fn give_back_memory() {
    static SOON: AtomicBool = AtomicBool::new(false);
    if SOON.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(5));
        SOON.store(false, Ordering::Relaxed);
        trim();
    });
}

/// Only glibc has a way of asking for it.
fn trim() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: it takes no pointers, and glibc allows it at any time and from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Best-effort Unix `0o600` permission hardening for files containing private user data or keys.
#[cfg(unix)]
pub fn restrict_private_file(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).may_fail(
        "some of the files it is asked for aren't there, and some disks know no permissions",
    );
}

/// On Windows the person's own folders are closed to others already.
#[cfg(not(unix))]
pub fn restrict_private_file(_path: &std::path::Path) {}

/// Writes `bytes` to `path` with Unix mode `0o600` (also tightening permissions if the file already existed).
pub fn write_private_file(path: &std::path::Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(bytes.as_ref())?;
        drop(f);
        restrict_private_file(path);
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes)
    }
}

/// Leaves a started program to itself, but notices when it ends so the system can forget it.
pub fn let_go(mut child: std::process::Child) {
    std::thread::spawn(move || child.wait());
}

/// The same moment, moved so that counting days from it gives days on the person's own clock.
pub fn local(t: i64) -> i64 {
    #[cfg(unix)]
    {
        let at = t as libc::time_t;
        // SAFETY: a `tm` is numbers and one pointer that may be null, so all zeros is a valid one.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are to variables that live until after the call, and it writes to
        // nothing but `tm`. It reads the variable TZ, which the app never changes: `net.rs` takes
        // others out, but before any thread is started.
        let known = !unsafe { libc::localtime_r(&at, &mut tm) }.is_null();
        if known {
            return t + tm.tm_gmtoff as i64;
        }
    }
    t
}

/// Bytes as text: two letters or digits for each.
pub fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Mixes the order (Fisher-Yates with a small generator, which `seed` starts).
pub fn shuffle<T>(list: &mut [T], seed: u64) {
    let mut s = seed | 1;
    for i in (1..list.len()).rev() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        list.swap(i, (s % (i as u64 + 1)) as usize);
    }
}

/// "1 video", "2 videos".
pub fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_from_a_web_page_opens_only_pages_of_youtube() {
        for (link, page) in [
            (
                "hometube://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42",
                "www.youtube.com/watch?v=dQw4w9WgXcQ&t=42",
            ),
            ("HomeTube://youtu.be/dQw4w9WgXcQ", "youtu.be/dQw4w9WgXcQ"),
            (
                "hometube://https//youtu.be/dQw4w9WgXcQ",
                "youtu.be/dQw4w9WgXcQ",
            ),
            (
                "hometube:https://youtu.be/dQw4w9WgXcQ",
                "youtu.be/dQw4w9WgXcQ",
            ),
            ("hometube://www.youtube.com/@name", "www.youtube.com/@name"),
            (
                "hometube://www.youtube.com/playlist?list=PLabc-_1",
                "www.youtube.com/playlist?list=PLabc-_1",
            ),
            (
                "hometube://www.youtube.com/results?search_query=a+b",
                "www.youtube.com/results?search_query=a+b",
            ),
        ] {
            assert!(is_from_browser(link), "{link}");
            assert_eq!(
                from_browser(link),
                Some(format!("https://{page}")),
                "{link}"
            );
        }
        for link in [
            "hometube:",
            "hometube://settings",
            "hometube://server",
            "hometube://downloads",
            "hometube:///etc/passwd",
            "hometube://file:///etc/passwd",
            "hometube://--data-dir",
            "hometube://127.0.0.1:3000/watch?v=dQw4w9WgXcQ",
            "hometube://evilyoutube.com/@name",
            "hometube://x@www.youtube.com/@name",
            "hometube://www.youtube.com/",
            "hometube://www.youtube.com/channel/..%2f..%2fx",
            "hometube://www.youtube.com/playlist?list=a/../b",
            "hometube://www.youtube.com/results?search_query=",
            "hometube://www.youtube.com/@a\nb",
        ] {
            assert!(is_from_browser(link), "{link}");
            assert_eq!(from_browser(link), None, "{link}");
        }
        for text in [
            "",
            "home",
            "hometube",
            "https://youtu.be/x",
            "\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}",
        ] {
            assert!(!is_from_browser(text), "{text}");
        }
        let words =
            |q: &str| searched(&format!("https://www.youtube.com/results?search_query={q}"));
        assert_eq!(
            words("slow+trips%20%C3%A9&sp=x").as_deref(),
            Some("slow trips \u{e9}")
        );
        assert_eq!(words("+"), None);
    }

    #[test]
    fn one_of_a_thing_is_not_called_many() {
        for (n, words) in [(0, "0 videos"), (1, "1 video"), (2, "2 videos")] {
            assert_eq!(as_many(n, short(n), "video"), words);
        }
    }

    /// Small pieces that are freed below one that is still used stay with the program otherwise.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn freed_memory_goes_back_to_the_computer() {
        let used = || {
            let all = std::fs::read_to_string("/proc/self/status").unwrap();
            let line = all.lines().find(|l| l.starts_with("RssAnon")).unwrap();
            let kb = line.split_whitespace().nth(1).unwrap();
            kb.parse::<i64>().unwrap() / 1024
        };
        let mut pieces: Vec<_> = (0..4000).map(|_| vec![1u8; 50_000]).collect();
        let last = pieces.pop();
        drop(pieces);
        let kept = used();
        trim();
        let after = used();
        assert!(after < kept - 100, "{kept} MB, then {after}");
        drop(last);
    }

    #[test]
    fn a_link_starts_at_a_real_moment() {
        for (t, at) in [
            ("42", 42.0),
            ("1h2m3s", 3723.0),
            ("inf", 0.0),
            ("NaN", 0.0),
            ("-5", 0.0),
            ("4e308s", 0.0),
            ("421e308", 0.0),
        ] {
            let link = parse_link(&format!("https://youtu.be/dQw4w9WgXcQ?t={t}"));
            assert_eq!(link, Some(Link::Video("dQw4w9WgXcQ".into(), at)), "{t}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn private_file_permissions_are_0600() {
        use std::os::unix::fs::PermissionsExt;

        let dir =
            std::env::temp_dir().join(format!("hometube-priv-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();

        let fresh = dir.join("fresh.txt");
        write_private_file(&fresh, b"secret").unwrap();
        let mode = std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let existing = dir.join("existing.txt");
        std::fs::write(&existing, b"old").unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            std::fs::metadata(&existing).unwrap().permissions().mode() & 0o777,
            0o644
        );
        write_private_file(&existing, b"new").unwrap();
        assert_eq!(
            std::fs::metadata(&existing).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(std::fs::read(&existing).unwrap(), b"new");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn numbers_and_dates() {
        assert_eq!(short(999), "999");
        assert_eq!(short(1_250), "1.2K");
        assert_eq!(short(2_000_000), "2M");
        assert_eq!(short(45_900_000), "45M");
        assert_eq!(commas(1_234_567), "1,234,567");
        assert_eq!(clock(3_725.0), "1:02:05");
        assert_eq!(date(1_797_811_200), "Dec 21, 2026");
        assert_eq!(date(951_782_400), "Feb 29, 2000");
    }

    #[test]
    fn links() {
        let id = "aqz-KE-bpKQ";
        let v = |t| Some(Link::Video(id.into(), t));
        assert_eq!(
            parse_link(&format!("https://www.youtube.com/watch?v={id}&t=1m5s")),
            v(65.0)
        );
        assert_eq!(parse_link(&format!("youtu.be/{id}?t=42")), v(42.0));
        assert_eq!(
            parse_link(&format!("https://youtube.com/shorts/{id}")),
            v(0.0)
        );
        assert_eq!(
            parse_link("https://www.youtube.com/playlist?list=PLx"),
            Some(Link::Playlist("PLx".into()))
        );
        assert!(matches!(
            parse_link("https://www.youtube.com/@someone"),
            Some(Link::Named(_))
        ));
        for (_, link) in share_links(id, 42) {
            assert_eq!(parse_link(&link), v(42.0), "{link}");
        }
        assert_eq!(
            share_links(id, 0)[0].1,
            format!("https://redirect.invidious.io/watch?v={id}")
        );
        assert_eq!(
            parse_link(&format!("https://inv.nadeko.net/watch?v={id}")),
            v(0.0)
        );
        assert_eq!(
            parse_link("https://yewtu.be/@someone"),
            Some(Link::Named("https://www.youtube.com/@someone".into()))
        );
        assert_eq!(parse_link("funny cats"), None);
        assert_eq!(parse_link("https://example.org/watch?v=aqz-KE-bpKQ"), None);
    }

    #[test]
    fn shuffling_keeps_every_video_once() {
        for seed in [0, 1, 7, u64::MAX] {
            let mut l: Vec<u32> = (0..50).collect();
            shuffle(&mut l, seed);
            assert_ne!(l, (0..50).collect::<Vec<_>>(), "{seed}");
            l.sort_unstable();
            assert_eq!(l, (0..50).collect::<Vec<_>>(), "{seed}");
        }
        shuffle::<u32>(&mut [], 3);
        let mut one = [1];
        shuffle(&mut one, 3);
        assert_eq!(one, [1]);
    }

    #[test]
    fn one_view_is_not_many() {
        assert_eq!(viewed(1, commas(1)), "1 view");
        assert_eq!(viewed(1_200, commas(1_200)), "1,200 views");
        assert_eq!(viewed(0, commas(0)), "0 views");
    }
}
