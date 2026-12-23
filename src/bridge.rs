//! A small proxy of HomeTube's own, only on this computer and only for those who know the
//! password. The video engine, ffmpeg and other players know nothing but plain HTTP proxies,
//! and simply connect directly with any other. So they are given this one, and it passes
//! everything on by the rule in `net`: through the real proxy, and not to YouTube when that
//! is switched off. What can't be passed on is refused here.

use crate::locks::Mutex;
use crate::net::{self, Kind, Proxy, Rule};
use crate::util::MayFail;
use chacha20poly1305::aead::Generate;
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

const CONNECT: Duration = Duration::from_secs(10);
/// Tor takes its time to build a way through.
const HANDSHAKE: Duration = Duration::from_secs(40);
/// The first lines of a request; nobody needs more.
const MOST_HEAD: usize = 32 << 10;

/// Who holds one may use the bridge, by its own rule.
pub struct Pass {
    key: String,
    port: u16,
    desk: Arc<Desk>,
}

struct Desk {
    rule: Mutex<Rule>,
    /// Changes with the rule, so a connection made by the old one is noticed.
    turn: AtomicU64,
    open: Mutex<BTreeMap<u64, TcpStream>>,
    refusal: Mutex<Option<String>>,
}

struct Bridge {
    port: u16,
    desks: Arc<Mutex<BTreeMap<String, Weak<Desk>>>>,
}

fn bridge() -> Result<&'static Bridge, String> {
    static BRIDGE: OnceLock<Result<Bridge, String>> = OnceLock::new();
    BRIDGE
        .get_or_init(|| {
            let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                .map_err(|e| format!("The way through the proxy couldn't be opened: {e}"))?;
            let port = l.local_addr().map_err(|e| e.to_string())?.port();
            let desks: Arc<Mutex<BTreeMap<String, Weak<Desk>>>> = Arc::default();
            let known = desks.clone();
            std::thread::spawn(move || {
                for c in l.incoming().flatten() {
                    let known = known.clone();
                    std::thread::spawn(move || serve(c, &known));
                }
            });
            Ok(Bridge { port, desks })
        })
        .as_ref()
        .map_err(String::clone)
}

/// An error when the bridge can't reach through this kind of proxy.
fn carries(rule: &Rule) -> Result<Option<Proxy>, String> {
    let proxy = net::read_proxy(&rule.proxy)?;
    if proxy.as_ref().is_some_and(|p| p.kind == Kind::Https) {
        return Err("An https:// proxy can't carry this. Use an http:// or socks5h:// one, or your address would show.".into());
    }
    Ok(proxy)
}

impl Pass {
    pub fn new(rule: &Rule) -> Result<Self, String> {
        let b = bridge()?;
        let key: [u8; 24] = Generate::generate();
        let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
        let desk = Arc::new(Desk {
            rule: Mutex::new(rule.clone()),
            turn: AtomicU64::new(0),
            open: Mutex::default(),
            refusal: Mutex::default(),
        });
        b.desks.lock().insert(key.clone(), Arc::downgrade(&desk));
        Ok(Self {
            key,
            port: b.port,
            desk,
        })
    }

    /// What to enter as an HTTP proxy.
    pub fn address(&self) -> String {
        format!("http://hometube:{}@127.0.0.1:{}", self.key, self.port)
    }

    /// Whether anything can go this way with the present rule.
    pub fn works(&self) -> Result<(), String> {
        carries(&self.desk.rule.lock()).map(|_| ())
    }

    /// From now on this rule counts, also for what is already on its way: that is cut off, and
    /// whoever still needs it asks again.
    pub fn set(&self, rule: &Rule) {
        let mut now = self.desk.rule.lock();
        if *now != *rule {
            *now = rule.clone();
            self.desk.turn.fetch_add(1, Ordering::SeqCst);
            drop(now);
            self.desk.cut();
        }
    }

    /// Why something was refused last, asked once.
    pub fn refusal(&self) -> Option<String> {
        self.desk.refusal.lock().take()
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        if let Ok(b) = bridge() {
            b.desks.lock().remove(&self.key);
        }
        self.desk.turn.fetch_add(1, Ordering::SeqCst);
        self.desk.cut();
    }
}

impl Desk {
    fn cut(&self) {
        for (_, c) in std::mem::take(&mut *self.open.lock()) {
            hang_up(&c);
        }
    }

    /// Notes a connection so that it can be cut off. `None` when the rule has changed since.
    fn note(&self, turn: u64, c: &TcpStream) -> Option<u64> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut open = self.open.lock();
        if self.turn.load(Ordering::SeqCst) != turn {
            return None;
        }
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        open.insert(n, c.try_clone().ok()?);
        Some(n)
    }
}

/// For other programs, such as ffmpeg or a player. It lasts as long as HomeTube is open.
pub fn shared(rule: &Rule) -> Result<String, String> {
    static PASSES: Mutex<Vec<(Rule, Pass)>> = Mutex::new(Vec::new());
    carries(rule)?;
    let mut all = PASSES.lock();
    if let Some((_, p)) = all.iter().find(|(r, _)| r == rule) {
        return Ok(p.address());
    }
    let p = Pass::new(rule)?;
    let at = p.address();
    all.push((rule.clone(), p));
    Ok(at)
}

struct Head {
    method: String,
    target: String,
    lines: Vec<String>,
}

/// Reads up to the empty line, byte by byte, so nothing after it is taken along.
fn read_head(c: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut head = Vec::new();
    let mut b = [0u8];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= MOST_HEAD || c.read(&mut b)? == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        head.push(b[0]);
    }
    Ok(head)
}

fn parsed(head: &[u8]) -> Option<Head> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n").filter(|l| !l.is_empty());
    let mut first = lines.next()?.split(' ');
    Some(Head {
        method: first.next()?.into(),
        target: first.next()?.into(),
        lines: lines.map(str::to_string).collect(),
    })
}

fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let (n, value) = line.split_once(':')?;
    n.trim().eq_ignore_ascii_case(name).then(|| value.trim())
}

fn say(c: &mut TcpStream, status: &str, more: &str, why: &str) {
    write!(
        c,
        "HTTP/1.1 {status}\r\n{more}Content-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{why}",
        why.len()
    )
    .may_fail("whoever has hung up needs no answer");
}

fn serve(mut c: TcpStream, desks: &Mutex<BTreeMap<String, Weak<Desk>>>) {
    c.set_read_timeout(Some(HANDSHAKE))
        .may_fail("then it only waits longer for somebody who says nothing");
    let Some(head) = read_head(&mut c).ok().and_then(|h| parsed(&h)) else {
        return;
    };
    let key = head
        .lines
        .iter()
        .find_map(|l| field(l, "proxy-authorization"))
        .and_then(|v| v.split_once(' '))
        .filter(|(how, _)| how.eq_ignore_ascii_case("basic"))
        .and_then(|(_, v)| from_base64(v.trim()))
        .and_then(|v| v.split_once(':').map(|(_, key)| key.to_string()));
    let desk = key.and_then(|k| desks.lock().get(&k)?.upgrade());
    let Some(desk) = desk else {
        // Many programs only send the password when they are asked for it.
        say(
            &mut c,
            "407 Proxy Authentication Required",
            "Proxy-Authenticate: Basic realm=\"HomeTube\"\r\n",
            "",
        );
        return;
    };
    let turn = desk.turn.load(Ordering::SeqCst);
    let rule = desk.rule.lock().clone();
    if let Err((status, why)) = pass_on(&mut c, &head, &rule, &desk, turn) {
        say(&mut c, status, "", &why);
        *desk.refusal.lock() = Some(why);
    }
}

fn pass_on(
    c: &mut TcpStream,
    head: &Head,
    rule: &Rule,
    desk: &Desk,
    turn: u64,
) -> Result<(), (&'static str, String)> {
    let no = |e: String| ("403 Forbidden", e);
    let tunnel = head.method == "CONNECT";
    let url = if tunnel {
        format!("https://{}", head.target)
    } else {
        head.target.clone()
    };
    if !crate::api::is_http_url(&url) || (!tunnel && !url[..7].eq_ignore_ascii_case("http://")) {
        return Err(no("Refused to open an unsupported address.".into()));
    }
    rule.allows(&url).map_err(no)?;
    let rest = &url[url.find("://").map_or(0, |i| i + 3)..];
    let (place, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let place = place.rsplit_once('@').map_or(place, |(_, p)| p);
    let (host, port) = net::split_port(place, if tunnel { 443 } else { 80 })
        .filter(|(h, _)| !h.is_empty())
        .ok_or_else(|| no("Refused to open an unsupported address.".into()))?;

    // This computer's own addresses mean nothing to a proxy elsewhere.
    let proxy = if net::is_this_computer(&host) {
        None
    } else {
        carries(rule).map_err(no)?
    };
    let gone = |e: io::Error| ("502 Bad Gateway", format!("No connection: {e}"));
    // A plain request is something HTTP proxies take as it is; not all of them make tunnels
    // for one.
    let as_it_is = !tunnel && proxy.as_ref().is_some_and(|p| p.kind == Kind::Http);
    let mut out = match &proxy {
        None => dial(&host, port),
        Some(p) if as_it_is => dial(&p.host, p.port),
        Some(p) => through(p, &host, port),
    }
    .map_err(gone)?;

    if tunnel {
        c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .map_err(gone)?;
    } else {
        let target = if as_it_is {
            url.clone()
        } else if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        let mut ask = format!("{} {target} HTTP/1.1\r\n", head.method);
        for l in &head.lines {
            let ours = l
                .split(':')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            // One request for each connection, so none can follow under an older rule.
            if !ours.starts_with("proxy-") && ours != "connection" && ours != "keep-alive" {
                ask += l;
                ask += "\r\n";
            }
        }
        if let Some(login) = proxy.as_ref().filter(|_| as_it_is).and_then(login_line) {
            ask += &login;
        }
        ask += "Connection: close\r\n\r\n";
        out.write_all(ask.as_bytes()).map_err(gone)?;
    }

    let notes = [desk.note(turn, c), desk.note(turn, &out)];
    if notes.iter().all(Option::is_some) {
        join(c, &out);
    }
    hang_up(c);
    hang_up(&out);
    let mut open = desk.open.lock();
    for n in notes.into_iter().flatten() {
        open.remove(&n);
    }
    Ok(())
}

fn hang_up(c: &TcpStream) {
    c.shutdown(Shutdown::Both)
        .may_fail("the other side may have hung up first");
}

/// Carries everything both ways until both sides are done.
fn join(a: &TcpStream, b: &TcpStream) {
    for c in [a, b] {
        c.set_read_timeout(None)
            .may_fail("then a long rest ends it, and the player asks again");
        c.set_nodelay(true).may_fail("it is only a little slower");
    }
    let one_way = |mut from: &TcpStream, mut to: &TcpStream| {
        let mut buf = vec![0u8; 64 << 10];
        loop {
            match from.read(&mut buf) {
                Ok(0) => break,
                Ok(n) if to.write_all(&buf[..n]).is_ok() => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                _ => {
                    hang_up(from);
                    hang_up(to);
                    return;
                }
            }
        }
        to.shutdown(Shutdown::Write)
            .may_fail("the other side may have hung up first");
    };
    std::thread::scope(|s| {
        s.spawn(|| one_way(a, b));
        // When the answer is complete, nobody needs the other direction any more.
        one_way(b, a);
        hang_up(a);
        hang_up(b);
    });
}

fn dial(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for at in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&at, CONNECT) {
            Ok(c) => return Ok(c),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn login_line(p: &Proxy) -> Option<String> {
    let (name, word) = p.login.as_ref()?;
    let login = to_base64(format!("{name}:{word}").as_bytes());
    Some(format!("Proxy-Authorization: Basic {login}\r\n"))
}

/// A connection to `host` that the proxy makes. It is told the name, never looked up here.
fn through(p: &Proxy, host: &str, port: u16) -> io::Result<TcpStream> {
    let mut c = dial(&p.host, p.port)?;
    c.set_read_timeout(Some(HANDSHAKE))?;
    let no = |why: &str| io::Error::other(format!("the proxy said no ({why})"));
    let ip = host.parse::<std::net::IpAddr>().ok();
    match p.kind {
        Kind::Http | Kind::Https => {
            let host = if host.contains(':') {
                format!("[{host}]")
            } else {
                host.into()
            };
            write!(
                c,
                "CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n{}\r\n",
                login_line(p).unwrap_or_default()
            )?;
            let head = read_head(&mut c)?;
            let first = String::from_utf8_lossy(&head);
            let code = first.split(' ').nth(1).unwrap_or("");
            if !code.starts_with('2') {
                return Err(no(code));
            }
        }
        Kind::Socks5 => {
            let login = p.login.as_ref().filter(|l| !l.0.is_empty());
            c.write_all(if login.is_some() {
                &[5, 2, 0, 2]
            } else {
                &[5, 1, 0]
            })?;
            let mut two = [0u8; 2];
            c.read_exact(&mut two)?;
            match (two, login) {
                ([5, 0], _) => {}
                ([5, 2], Some((name, word))) => {
                    let mut ask = vec![1];
                    for s in [name, word] {
                        ask.push(u8::try_from(s.len()).map_err(|_| no("login"))?);
                        ask.extend(s.as_bytes());
                    }
                    c.write_all(&ask)?;
                    c.read_exact(&mut two)?;
                    if two[1] != 0 {
                        return Err(no("login"));
                    }
                }
                _ => return Err(no("login")),
            }
            let mut ask = vec![5, 1, 0];
            match ip {
                Some(std::net::IpAddr::V4(ip)) => {
                    ask.push(1);
                    ask.extend(ip.octets());
                }
                Some(std::net::IpAddr::V6(ip)) => {
                    ask.push(4);
                    ask.extend(ip.octets());
                }
                None => {
                    ask.push(3);
                    ask.push(u8::try_from(host.len()).map_err(|_| no("name"))?);
                    ask.extend(host.as_bytes());
                }
            }
            ask.extend(port.to_be_bytes());
            c.write_all(&ask)?;
            let mut four = [0u8; 4];
            c.read_exact(&mut four)?;
            if four[1] != 0 {
                return Err(no(&four[1].to_string()));
            }
            let rest = match four[3] {
                1 => 4,
                4 => 16,
                _ => {
                    let mut one = [0u8];
                    c.read_exact(&mut one)?;
                    one[0] as usize
                }
            };
            c.read_exact(&mut vec![0u8; rest + 2])?;
        }
        Kind::Socks4 => {
            let mut ask = vec![4, 1];
            ask.extend(port.to_be_bytes());
            match ip {
                Some(std::net::IpAddr::V4(ip)) => ask.extend(ip.octets()),
                Some(_) => return Err(no("address")),
                // Not an address: the name follows at the end.
                None => ask.extend([0, 0, 0, 1]),
            }
            if let Some((name, _)) = &p.login {
                ask.extend(name.bytes().filter(|b| *b != 0));
            }
            ask.push(0);
            if ip.is_none() {
                ask.extend(host.bytes().filter(|b| *b != 0));
                ask.push(0);
            }
            c.write_all(&ask)?;
            let mut eight = [0u8; 8];
            c.read_exact(&mut eight)?;
            if eight[1] != 90 {
                return Err(no(&eight[1].to_string()));
            }
        }
    }
    Ok(c)
}

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn to_base64(data: &[u8]) -> String {
    let mut out = String::new();
    for three in data.chunks(3) {
        let n = three
            .iter()
            .chain(&[0; 3])
            .take(3)
            .fold(0u32, |n, b| n << 8 | *b as u32);
        for i in 0..4 {
            out.push(if i <= three.len() {
                LETTERS[(n >> (18 - 6 * i)) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    out
}

fn from_base64(s: &str) -> Option<String> {
    let (mut out, mut n, mut bits) = (Vec::new(), 0u32, 0);
    for b in s.trim_end_matches('=').bytes() {
        n = n << 6 | LETTERS.iter().position(|l| *l == b)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    String::from_utf8(out).ok()
}

/// For the test with broken input.
#[cfg(test)]
pub fn read_anything(bytes: &[u8]) {
    if let Some(h) = parsed(bytes) {
        for l in &h.lines {
            field(l, "proxy-authorization").and_then(from_base64);
        }
        net::split_port(&h.target, 443);
    }
    from_base64(&String::from_utf8_lossy(bytes));
    from_base64(&to_base64(bytes));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};

    fn listen(
        f: impl Fn(TcpStream, &std::sync::mpsc::Sender<String>) + Send + Sync + 'static,
    ) -> (u16, Receiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                f(c, &tx);
            }
        });
        (port, rx)
    }

    /// The outside world: says who asked for what.
    fn outside() -> (u16, Receiver<String>) {
        listen(|mut c, tx| {
            let head = read_head(&mut c).unwrap();
            tx.send(String::from_utf8(head).unwrap()).unwrap();
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi");
        })
    }

    /// A SOCKS5 proxy that wants a password and takes everything to `to`.
    fn socks(to: u16) -> (u16, Receiver<String>) {
        listen(move |mut c, tx| {
            let mut b = [0u8; 4];
            c.read_exact(&mut b).unwrap();
            assert_eq!(b, [5, 2, 0, 2]);
            c.write_all(&[5, 2]).unwrap();
            let mut login = [0u8; 9];
            c.read_exact(&mut login).unwrap();
            assert_eq!(&login, b"\x01\x02me\x04pa:s");
            c.write_all(&[1, 0]).unwrap();
            let mut b = [0u8; 5];
            c.read_exact(&mut b).unwrap();
            assert_eq!(b[..4], [5, 1, 0, 3], "a name, not an address");
            let mut name = vec![0; b[4] as usize + 2];
            c.read_exact(&mut name).unwrap();
            name.truncate(b[4] as usize);
            tx.send(String::from_utf8(name).unwrap()).unwrap();
            c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            let out = TcpStream::connect(("127.0.0.1", to)).unwrap();
            std::thread::spawn(move || join(&c, &out));
        })
    }

    fn rule(proxy: String, youtube: bool) -> Rule {
        Rule { proxy, youtube }
    }

    /// Sends this to the bridge and gives back all that comes.
    fn ask(p: &Pass, first: &str, key: Option<&str>, then: &str) -> String {
        let mut c = TcpStream::connect(("127.0.0.1", p.port)).unwrap();
        let login = key.map_or(String::new(), |k| {
            let login = to_base64(format!("hometube:{k}").as_bytes());
            format!("Proxy-Authorization: Basic {login}\r\n")
        });
        write!(
            c,
            "{first} HTTP/1.1\r\nHost: x\r\nRange: bytes=0-\r\n{login}\r\n"
        )
        .unwrap();
        let mut all = String::new();
        if !then.is_empty() {
            all = String::from_utf8(read_head(&mut c).unwrap()).unwrap();
            let _ = c.write_all(then.as_bytes());
        }
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut buf = [0; 500];
        while let Ok(n @ 1..) = c.read(&mut buf) {
            all += std::str::from_utf8(&buf[..n]).unwrap();
        }
        all
    }

    #[test]
    fn everything_goes_through_the_proxy_with_the_name_only() {
        let (out, seen) = outside();
        let (port, names) = socks(out);
        let p = Pass::new(&rule(format!("socks5://me:pa%3As@127.0.0.1:{port}"), true)).unwrap();
        let got = ask(&p, "GET http://outside.invalid/a?b", Some(&p.key), "");
        assert!(got.ends_with("hi"), "{got}");
        assert_eq!(names.recv().unwrap(), "outside.invalid");
        let head = seen.recv().unwrap();
        assert!(head.starts_with("GET /a?b HTTP/1.1\r\n"), "{head}");
        assert!(
            head.contains("Range: bytes=0-") && !head.contains("Proxy"),
            "{head}"
        );
        // The encrypted kind is only passed along.
        let got = ask(
            &p,
            "CONNECT outside.invalid:443",
            Some(&p.key),
            "GET /c HTTP/1.1\r\n\r\n",
        );
        assert!(got.contains(" 200 ") && got.ends_with("hi"), "{got}");
        assert_eq!(names.recv().unwrap(), "outside.invalid");
    }

    #[test]
    fn a_proxy_that_is_down_or_unusable_lets_nothing_out() {
        let dead = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        for proxy in [
            format!("socks5h://{dead}"),
            format!("http://{dead}"),
            format!("https://{dead}"),
            "sock5://a".into(),
        ] {
            let p = Pass::new(&rule(proxy, true)).unwrap();
            for first in ["CONNECT outside.invalid:443", "GET http://outside.invalid/"] {
                let got = ask(&p, first, Some(&p.key), "");
                assert!(got.contains(" 403 ") || got.contains(" 502 "), "{got}");
                // Nor was it tried without the proxy, which begins with looking up the name.
                assert!(!got.contains("lookup"), "{got}");
                assert!(p.refusal().is_some() && p.refusal().is_none());
            }
        }
        let by = |proxy: &str| shared(&rule(proxy.into(), true));
        assert!(by("https://a").is_err() && by("sock5://a").is_err());
        assert_eq!(by("socks5h://127.0.0.1:9"), by("socks5h://127.0.0.1:9"));
    }

    #[test]
    fn this_computer_is_asked_without_the_proxy() {
        let (out, seen) = outside();
        let (port, names) = socks(out);
        let p = Pass::new(&rule(
            format!("socks5h://me:pa%3As@127.0.0.1:{port}"),
            false,
        ))
        .unwrap();
        let got = ask(
            &p,
            &format!("GET http://127.0.0.1:{out}/list"),
            Some(&p.key),
            "",
        );
        assert!(got.ends_with("hi"), "{got}");
        assert!(seen.recv().unwrap().starts_with("GET /list"));
        assert!(names.try_recv().is_err());
    }

    #[test]
    fn youtube_is_refused_when_that_is_switched_off() {
        let p = Pass::new(&rule(String::new(), false)).unwrap();
        for first in [
            "CONNECT r1---sn.googlevideo.com:443",
            "CONNECT R1---sn.GoogleVideo.com.:443",
            "GET http://www.youtube.com/watch",
        ] {
            let got = ask(&p, first, Some(&p.key), "");
            assert!(got.contains(" 403 "), "{got}");
        }
        assert!(p.refusal().unwrap().contains("Privacy"));
    }

    #[test]
    fn strangers_are_turned_away() {
        let (out, seen) = outside();
        let p = Pass::new(&Rule::default()).unwrap();
        let first = format!("GET http://127.0.0.1:{out}/");
        for key in [None, Some(""), Some("0000")] {
            let got = ask(&p, &first, key, "");
            assert!(got.contains(" 407 ") && got.contains("Basic"), "{got}");
        }
        let (key, port) = (p.key.clone(), p.port);
        drop(p);
        let other = Pass::new(&Rule::default()).unwrap();
        assert_eq!(other.port, port);
        assert!(ask(&other, &first, Some(&key), "").contains(" 407 "));
        assert!(seen.try_recv().is_err());
    }

    #[test]
    fn a_new_rule_cuts_off_what_was_on_its_way() {
        // Sends for ever, as a long video would.
        let (out, _) = listen(|mut c, _| {
            std::thread::spawn(move || {
                let _ = read_head(&mut c);
                while c.write_all(&[b'x'; 1000]).is_ok() {
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
        });
        let p = Pass::new(&Rule::default()).unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", p.port)).unwrap();
        let login = to_base64(format!("hometube:{}", p.key).as_bytes());
        write!(
            c,
            "GET http://127.0.0.1:{out}/ HTTP/1.1\r\nProxy-Authorization: basic {login}\r\n\r\n"
        )
        .unwrap();
        c.read_exact(&mut [0; 5000]).unwrap();
        p.set(&Rule::default());
        c.read_exact(&mut [0; 5000]).unwrap();
        p.set(&rule("socks5h://127.0.0.1:9".into(), false));
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let end = io::copy(&mut c, &mut io::sink());
        assert!(!end.is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock));
        assert!(p.desk.open.lock().is_empty());
    }

    #[test]
    fn letters_for_passwords() {
        for (plain, coded) in [
            ("", ""),
            ("a", "YQ=="),
            ("ab", "YWI="),
            ("me:pä", "bWU6cMOk"),
        ] {
            assert_eq!(to_base64(plain.as_bytes()), coded);
            assert_eq!(from_base64(coded).unwrap(), plain);
        }
        assert!(from_base64("!").is_none());
    }
}
