//! Feeds the video engine. Servers start sending a small piece of a file many times faster than
//! the whole of it, so this asks for pieces, a few ahead of what is needed. It can also begin
//! before the engine asks: the picture and the sound then come at the same time, where the
//! engine by itself would only ask for the sound once it has the picture.

use crate::net::{Client, Patience, Rule};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

const PIECE: u64 = 1 << 20;
/// Pieces asked for at once, counting the one being read.
const AHEAD: u64 = 3;
/// When nothing has come for this long, the same is asked again beside it: now and then one
/// request takes seconds while the next is answered at once.
const SLOW: Duration = Duration::from_millis(450);
/// A file that doesn't even begin is given up after this, as there may be another one. One that
/// plays is tried until the network is back: if the picture alone were given up, the sound would
/// go on without it.
const FIRST_TRIES: u32 = 2;
/// Read this much in one go and it is playing, not looking for a place to start.
const STEADY: u64 = 256 << 10;
/// Addresses kept for the engine to open, and for asking what became of them.
const KEPT: usize = 60;
/// How many files opened early may wait for someone to press play.
const EARLY: usize = 6;
const PROTOCOL: &CStr = c"hometube";
const LOADING_FAILED: c_int = -13;

#[derive(Default)]
struct Piece {
    /// Where in the piece the data begins: after a jump, what lies before isn't needed.
    from: u64,
    data: Vec<u8>,
    done: bool,
    /// Tells it from an earlier one with the same number.
    mark: u64,
    /// Which of the requests for it was answered first; the other one gives way.
    by: Option<bool>,
}

#[derive(Default)]
struct State {
    pieces: BTreeMap<u64, Piece>,
    size: Option<u64>,
    /// The piece being read; those far from it are let go.
    at: u64,
    marks: u64,
    failed: bool,
    closed: bool,
}

struct Source {
    id: u64,
    url: String,
    /// Asks by the rule of the moment. The number goes up when that changes.
    client: Mutex<(u64, Client)>,
    state: Mutex<State>,
    news: Condvar,
    /// The server said this address is no good (any more), so trying again is pointless.
    refused: AtomicBool,
    /// It stopped coming before its end.
    lost: AtomicBool,
    taken: AtomicBool,
    /// Set once the engine has it open; from then on the engine closes it.
    in_use: AtomicBool,
    order: OnceLock<Order>,
}

/// What a player was last told to play. Each player has its own, so letting go of one leaves
/// the others alone.
#[derive(Clone, Default)]
pub struct Order(Arc<AtomicBool>);

impl Order {
    /// The name under which the engine can open this address. Fetching begins at once.
    pub fn name(&self, url: &str, rule: &Rule) -> String {
        let s = open(url, rule);
        let _ = s.order.set(self.clone());
        s.taken.store(true, Ordering::SeqCst);
        format!("{}://{}", PROTOCOL.to_str().unwrap_or("hometube"), s.id)
    }

    /// The player has moved on or is going away. The engine can't end the wait for a server
    /// that doesn't answer, so that ends here, and what was never opened is let go.
    pub fn give_up(&self) {
        self.0.store(true, Ordering::SeqCst);
        let all = known().lock().unwrap();
        for s in all.iter() {
            if s.order.get().is_some_and(|o| Arc::ptr_eq(&o.0, &self.0))
                && !s.in_use.load(Ordering::SeqCst)
            {
                s.close();
            }
        }
    }

    /// The rest of what is playing comes by this rule. What is still on its way by the old one
    /// is dropped and asked for again.
    pub fn follow(&self, rule: &Rule) {
        for s in known().lock().unwrap().iter() {
            if s.order.get().is_some_and(|o| Arc::ptr_eq(&o.0, &self.0)) {
                s.follow(rule);
            }
        }
    }

    fn given_up(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

fn known() -> &'static Mutex<VecDeque<Arc<Source>>> {
    static KNOWN: OnceLock<Mutex<VecDeque<Arc<Source>>>> = OnceLock::new();
    KNOWN.get_or_init(Default::default)
}

/// The same one for the same rule, so that its connections are used again.
fn client(rule: &Rule) -> Client {
    static LAST: Mutex<Vec<Client>> = Mutex::new(Vec::new());
    let mut all = LAST.lock().unwrap();
    if let Some(c) = all.iter().find(|c| c.rule() == rule) {
        return c.clone();
    }
    let c = Client::new(
        rule,
        Patience {
            connect: Duration::from_secs(5),
            answer: Some(Duration::from_secs(6)),
            body: Some(Duration::from_secs(25)),
            whole: None,
        },
    );
    all.truncate(3);
    all.insert(0, c.clone());
    c
}

/// The whole size out of "bytes 0-99/1234".
fn whole_size(range: &str) -> Option<u64> {
    range.rsplit_once('/')?.1.trim().parse().ok()
}

enum Trouble {
    Refused,
    Again,
}

impl Source {
    fn new(url: &str, rule: &Rule) -> Arc<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let s = Arc::new(Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            url: url.into(),
            client: Mutex::new((0, client(rule))),
            state: Default::default(),
            news: Condvar::new(),
            refused: AtomicBool::new(false),
            lost: AtomicBool::new(false),
            taken: AtomicBool::new(false),
            in_use: AtomicBool::new(false),
            order: OnceLock::new(),
        });
        let mut all = known().lock().unwrap();
        all.push_back(s.clone());
        while all.len() > KEPT {
            if let Some(old) = all.pop_front() {
                if !old.taken.load(Ordering::SeqCst) {
                    old.close();
                }
            }
        }
        // Opened early, but something else was played.
        let early: Vec<_> = all
            .iter()
            .filter(|s| !s.taken.load(Ordering::SeqCst) && !s.state.lock().unwrap().closed)
            .cloned()
            .collect();
        for old in early.iter().take(early.len().saturating_sub(EARLY)) {
            old.close();
        }
        s
    }

    fn follow(&self, rule: &Rule) {
        let mut now = self.client.lock().unwrap();
        if now.1.rule() != rule {
            *now = (now.0 + 1, client(rule));
            // A no on the old way says nothing about the new one.
            self.refused.store(false, Ordering::SeqCst);
        }
    }

    fn close(&self) {
        let mut st = self.state.lock().unwrap();
        st.closed = true;
        st.pieces.clear();
        self.news.notify_all();
    }

    /// Asks for the pieces from byte `pos` on that aren't here yet and lets go of the others.
    fn want(self: &Arc<Self>, st: &mut State, pos: u64, ahead: u64) {
        let (at, off) = (pos / PIECE, pos % PIECE);
        // Asking ahead at an address that is no good would only be more of the same.
        let ahead = if self.refused.load(Ordering::SeqCst) {
            1
        } else {
            ahead
        };
        st.at = at;
        let last = st.size.map_or(at + ahead, |s| s.div_ceil(PIECE));
        st.pieces
            .retain(|n, p| *n + 1 >= at && *n < at + AHEAD + 1 && (*n != at || p.from <= off));
        for n in at..(at + ahead).min(last.max(at + 1)) {
            if st.pieces.contains_key(&n) {
                continue;
            }
            st.marks += 1;
            let (mark, from) = (st.marks, if n == at { off } else { 0 });
            st.pieces.insert(
                n,
                Piece {
                    from,
                    mark,
                    ..Default::default()
                },
            );
            let me = self.clone();
            std::thread::spawn(move || me.fetch(n, mark, false));
            if n == at && ahead == 1 {
                let me = self.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(SLOW);
                    me.fetch(n, mark, true);
                });
            }
        }
    }

    fn fetch(&self, n: u64, mark: u64, second: bool) {
        let mut turn = 0;
        loop {
            let no = match self.fetch_once(n, mark, second) {
                Ok(()) => return,
                Err(Trouble::Refused) => true,
                Err(Trouble::Again) => false,
            };
            // The second one only counts once it was the first to be answered.
            let st = self.state.lock().unwrap();
            if second
                && st
                    .pieces
                    .get(&n)
                    .is_none_or(|p| p.mark != mark || p.by != Some(true))
            {
                return;
            }
            drop(st);
            if no {
                self.refused.store(true, Ordering::SeqCst);
                break;
            }
            turn += 1;
            let begun = self.state.lock().unwrap().size.is_some();
            if !begun && turn >= FIRST_TRIES {
                break;
            }
            std::thread::sleep(Duration::from_millis(100 << turn.min(5)));
        }
        let mut st = self.state.lock().unwrap();
        if st
            .pieces
            .get(&n)
            .is_some_and(|p| p.mark == mark && p.by.is_none_or(|b| b == second))
        {
            st.pieces.remove(&n);
            // One that was only asked for ahead of time is asked for again when it is needed.
            if n == st.at {
                st.failed = true;
                self.lost.store(true, Ordering::SeqCst);
            }
        }
        self.news.notify_all();
    }

    fn fetch_once(&self, n: u64, mark: u64, second: bool) -> Result<(), Trouble> {
        // A second try goes on where the first one broke off.
        let have = {
            let st = self.state.lock().unwrap();
            match st.pieces.get(&n) {
                Some(p) if p.mark == mark && p.by.is_none_or(|b| b == second) => {
                    p.from + p.data.len() as u64
                }
                _ => return Ok(()),
            }
        };
        let (from, end) = (n * PIECE + have, (n + 1) * PIECE);
        if from >= end {
            return Ok(());
        }
        let (turn, client) = self.client.lock().unwrap().clone();
        let same_rule = || self.client.lock().unwrap().0 == turn;
        if client.rule().allows(&self.url).is_err() {
            return Err(Trouble::Refused);
        }
        let range = format!("bytes={from}-{}", end - 1);
        let resp = client
            .get(&self.url, &[("Range", &range)], None)
            .map_err(|_| Trouble::Again)?;
        if !same_rule() {
            return Err(Trouble::Again);
        }
        let code = resp.status().as_u16();
        let header = |name: &str| resp.headers().get(name).and_then(|v| v.to_str().ok());
        let size = match code {
            206 => header("content-range").and_then(whole_size),
            200 => header("content-length").and_then(|v| v.trim().parse().ok()),
            // Past the end of the file.
            416 => Some(from),
            400..=499 => return Err(Trouble::Refused),
            _ => return Err(Trouble::Again),
        };
        {
            let mut st = self.state.lock().unwrap();
            if st.size.is_none() {
                st.size = size;
            }
            match st.pieces.get_mut(&n) {
                Some(p) if p.mark == mark && p.by.is_none_or(|b| b == second) => {
                    p.by = Some(second)
                }
                _ => return Ok(()),
            }
            if code == 416 {
                if let Some(p) = st.pieces.get_mut(&n).filter(|p| p.mark == mark) {
                    p.done = true;
                }
                self.news.notify_all();
                return Ok(());
            }
            self.news.notify_all();
        }
        let mut body = resp.into_body().into_reader();
        // A server that doesn't know pieces sends everything from the start.
        let mut skip = if code == 200 { from } else { 0 };
        let mut left = end - from;
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let most = if skip > 0 { skip } else { left }.min(buf.len() as u64) as usize;
            let got = if most == 0 {
                0
            } else {
                body.read(&mut buf[..most]).map_err(|_| Trouble::Again)?
            };
            if !same_rule() {
                return Err(Trouble::Again);
            }
            if skip > 0 && got > 0 {
                skip -= got as u64;
                continue;
            }
            let mut st = self.state.lock().unwrap();
            let size = st.size;
            let Some(p) = st.pieces.get_mut(&n).filter(|p| p.mark == mark) else {
                return Ok(());
            };
            p.data.extend_from_slice(&buf[..got]);
            left -= got as u64;
            if got == 0 {
                let here = n * PIECE + p.from + p.data.len() as u64;
                if left > 0 && size.is_some_and(|s| here < s) {
                    return Err(Trouble::Again);
                }
                p.done = true;
                if size.is_none() && left > 0 {
                    st.size = Some(here);
                }
                self.news.notify_all();
                return Ok(());
            }
            self.news.notify_all();
        }
    }
}

/// Begins to fetch a file, because it is about to be played.
pub fn early(url: &str, rule: &Rule) {
    drop(open(url, rule));
}

fn open(url: &str, rule: &Rule) -> Arc<Source> {
    let found = known()
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|s| s.url == url && !s.taken.load(Ordering::SeqCst))
        .filter(|s| {
            let st = s.state.lock().unwrap();
            !st.closed && !st.failed
        })
        .cloned();
    if let Some(s) = &found {
        s.follow(rule);
    }
    found.unwrap_or_else(|| {
        let s = Source::new(url, rule);
        s.want(&mut s.state.lock().unwrap(), 0, 1);
        s
    })
}

fn last(url: &str) -> Option<Arc<Source>> {
    known()
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|s| s.url == url)
        .cloned()
}

/// True when the server turned this address away, so only a new one can help.
pub fn refused(url: &str) -> bool {
    last(url).is_some_and(|s| s.refused.load(Ordering::SeqCst))
}

/// True when this file stopped coming half way.
pub fn lost(url: &str) -> bool {
    last(url).is_some_and(|s| s.lost.load(Ordering::SeqCst))
}

// ---------------------------------------------------------------- the engine's side

#[repr(C)]
pub struct Info {
    cookie: *mut c_void,
    read: Option<unsafe extern "C" fn(*mut c_void, *mut c_char, u64) -> i64>,
    seek: Option<unsafe extern "C" fn(*mut c_void, i64) -> i64>,
    size: Option<unsafe extern "C" fn(*mut c_void) -> i64>,
    close: Option<unsafe extern "C" fn(*mut c_void)>,
    cancel: Option<unsafe extern "C" fn(*mut c_void)>,
}

pub type OpenFn = unsafe extern "C" fn(*mut c_void, *mut c_char, *mut Info) -> c_int;
pub type AddFn = unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void, OpenFn) -> c_int;

/// The files the engine has open, by number. It is only ever given the number: some versions
/// cancel a file they have closed already, or are just closing, and then find nothing here.
fn open_files() -> &'static Mutex<BTreeMap<usize, Arc<Reader>>> {
    static OPEN: OnceLock<Mutex<BTreeMap<usize, Arc<Reader>>>> = OnceLock::new();
    OPEN.get_or_init(Default::default)
}

fn hand_out(r: Reader) -> *mut c_void {
    // Never the same number twice, and never 0.
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    open_files().lock().unwrap().insert(n, Arc::new(r));
    n as *mut c_void
}

fn opened(n: *mut c_void) -> Option<Arc<Reader>> {
    open_files().lock().unwrap().get(&(n as usize)).cloned()
}

struct Reader {
    from: Arc<Source>,
    pos: AtomicU64,
    /// How much was read since the last jump.
    run: AtomicU64,
    /// The engine gave up on it, for example because another video was opened.
    stop: AtomicBool,
}

impl Reader {
    /// Copies what is there at the current place, waiting for the first of it. 0 is the end.
    fn read(&self, out: &mut [u8]) -> Option<usize> {
        let s = &self.from;
        let pos = self.pos.load(Ordering::SeqCst);
        let (n, off) = (pos / PIECE, (pos % PIECE) as usize);
        let mut st = s.state.lock().unwrap();
        loop {
            if self.stop.load(Ordering::SeqCst) || st.closed {
                return None;
            }
            if st.size.is_some_and(|size| pos >= size) || out.is_empty() {
                return Some(0);
            }
            if st.failed {
                // The next read may try again; the engine decides whether there is one.
                st.failed = false;
                return None;
            }
            let steady = self.run.load(Ordering::SeqCst) >= STEADY;
            s.want(&mut st, pos, if steady { AHEAD } else { 1 });
            if let Some(p) = st.pieces.get(&n) {
                let off = off - p.from as usize;
                let there = p.data.len().saturating_sub(off).min(out.len());
                if there > 0 {
                    self.run.fetch_add(there as u64, Ordering::SeqCst);
                    out[..there].copy_from_slice(&p.data[off..off + there]);
                    self.pos.store(pos + there as u64, Ordering::SeqCst);
                    return Some(there);
                }
                if p.done {
                    return Some(0);
                }
            }
            st = s.news.wait_timeout(st, Duration::from_secs(1)).unwrap().0;
        }
    }

    /// Waits until the server has answered. False if it won't.
    fn ready(&self) -> bool {
        let s = &self.from;
        let given_up = || s.order.get().is_some_and(Order::given_up);
        let mut st = s.state.lock().unwrap();
        loop {
            if st.failed || st.closed || given_up() {
                return false;
            }
            if st.size.is_some() || st.pieces.values().any(|p| !p.data.is_empty() || p.done) {
                return true;
            }
            st = s.news.wait_timeout(st, Duration::from_secs(1)).unwrap().0;
        }
    }
}

unsafe extern "C" fn on_open(_: *mut c_void, uri: *mut c_char, info: *mut Info) -> c_int {
    let id = unsafe { CStr::from_ptr(uri) }
        .to_str()
        .ok()
        .and_then(|u| u.rsplit_once('/'))
        .and_then(|(_, n)| n.parse::<u64>().ok());
    let from = known()
        .lock()
        .unwrap()
        .iter()
        .find(|s| Some(s.id) == id)
        .cloned();
    let Some(mut from) = from else {
        return LOADING_FAILED;
    };
    let order = from.order.get().cloned().unwrap_or_default();
    if order.given_up() {
        return LOADING_FAILED;
    }
    if from.state.lock().unwrap().closed {
        // Opened before and let go, as when a video repeats.
        let rule = from.client.lock().unwrap().1.rule().clone();
        from = Source::new(&from.url.clone(), &rule);
        let _ = from.order.set(order);
        from.taken.store(true, Ordering::SeqCst);
        from.want(&mut from.state.lock().unwrap(), 0, 1);
    }
    let r = Reader {
        from,
        pos: AtomicU64::new(0),
        run: AtomicU64::new(0),
        stop: AtomicBool::new(false),
    };
    if !r.ready() {
        r.from.close();
        return LOADING_FAILED;
    }
    r.from.in_use.store(true, Ordering::SeqCst);
    unsafe {
        *info = Info {
            cookie: hand_out(r),
            read: Some(on_read),
            seek: Some(on_seek),
            size: Some(on_size),
            close: Some(on_close),
            cancel: Some(on_cancel),
        };
    }
    0
}

unsafe extern "C" fn on_read(n: *mut c_void, buf: *mut c_char, len: u64) -> i64 {
    let out = unsafe { std::slice::from_raw_parts_mut(buf as *mut u8, len as usize) };
    opened(n)
        .and_then(|r| r.read(out))
        .map_or(-1, |got| got as i64)
}

unsafe extern "C" fn on_seek(n: *mut c_void, to: i64) -> i64 {
    let Some(r) = opened(n) else { return -1 };
    r.pos.store(to.max(0) as u64, Ordering::SeqCst);
    r.run.store(0, Ordering::SeqCst);
    to.max(0)
}

unsafe extern "C" fn on_size(n: *mut c_void) -> i64 {
    let size = opened(n).and_then(|r| r.from.state.lock().unwrap().size);
    size.map_or(-1, |s| s as i64)
}

unsafe extern "C" fn on_cancel(n: *mut c_void) {
    let Some(r) = opened(n) else { return };
    r.stop.store(true, Ordering::SeqCst);
    let _st = r.from.state.lock().unwrap();
    r.from.news.notify_all();
}

unsafe extern "C" fn on_close(n: *mut c_void) {
    let r = open_files().lock().unwrap().remove(&(n as usize));
    if let Some(r) = r {
        r.from.close();
    }
}

/// Teaches an engine to open the names that `name` gives out.
///
/// # Safety
/// `add` has to be `mpv_stream_cb_add_ro` and `handle` an engine that is running.
pub unsafe fn teach(add: AddFn, handle: *mut c_void) {
    unsafe { add(handle, PROTOCOL.as_ptr(), std::ptr::null_mut(), on_open) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    /// Serves `data`; the first `bad` requests break off half way, and "/gone" is refused.
    fn serve(data: Vec<u8>, bad: usize, ranges: bool) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for (i, c) in l.incoming().enumerate() {
                let (mut c, data) = (c.unwrap(), data.clone());
                std::thread::spawn(move || {
                    let mut lines = BufReader::new(c.try_clone().unwrap()).lines();
                    let first = lines.next().unwrap().unwrap();
                    let mut range = None;
                    for l in lines.map_while(Result::ok).take_while(|l| !l.is_empty()) {
                        if let Some(r) = l.to_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = r.split_once('-').unwrap();
                            range =
                                Some((a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
                        }
                    }
                    if first.contains("/gone") {
                        let _ = c.write_all(
                            b"HTTP/1.1 403 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        return;
                    }
                    let (a, b) = range.filter(|_| ranges).unwrap_or((0, data.len() - 1));
                    let b = b.min(data.len() - 1);
                    let head = if ranges {
                        format!("206 Partial\r\nContent-Range: bytes {a}-{b}/{}", data.len())
                    } else {
                        "200 OK".into()
                    };
                    let part = &data[a..=b];
                    let _ = write!(
                        c,
                        "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        part.len()
                    );
                    let _ = c.write_all(if i < bad {
                        &part[..part.len() / 2]
                    } else {
                        part
                    });
                });
            }
        });
        at
    }

    fn reader(url: &str) -> Reader {
        let from = open(url, &anywhere());
        from.taken.store(true, Ordering::SeqCst);
        Reader {
            from,
            pos: AtomicU64::new(0),
            run: AtomicU64::new(0),
            stop: AtomicBool::new(false),
        }
    }

    fn all(r: &Reader) -> Vec<u8> {
        let (mut out, mut buf) = (Vec::new(), vec![0; 100_000]);
        while let Some(n @ 1..) = r.read(&mut buf) {
            out.extend_from_slice(&buf[..n]);
        }
        out
    }

    fn anywhere() -> Rule {
        Rule {
            proxy: String::new(),
            youtube: true,
        }
    }

    fn sample() -> Vec<u8> {
        (0..PIECE as usize * 5 / 2)
            .map(|i| (i * 7 + i / 251) as u8)
            .collect()
    }

    #[test]
    fn a_file_comes_whole_even_when_the_line_drops() {
        let data = sample();
        for (bad, ranges) in [(0, true), (2, true), (0, false)] {
            let r = reader(&format!("{}/a", serve(data.clone(), bad, ranges)));
            assert!(r.ready());
            assert!(all(&r) == data, "{bad} {ranges}");
        }
    }

    #[test]
    fn jumps_land_where_they_should() {
        let data = sample();
        let n = hand_out(reader(&format!("{}/b", serve(data.clone(), 0, true))));
        let r = opened(n).unwrap();
        for at in [2_000_000usize, 5, 1_048_570, data.len() - 3, data.len()] {
            unsafe { on_seek(n, at as i64) };
            let mut buf = [0; 3];
            let mut got = Vec::new();
            while got.len() < 3 {
                match r.read(&mut buf) {
                    Some(n @ 1..) => got.extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
            let end = (at + got.len()).min(data.len());
            assert_eq!(got, data[at..end], "{at}");
            assert_eq!(got.is_empty(), at == data.len());
        }
    }

    #[test]
    fn a_refused_address_says_so_and_a_cancelled_one_lets_go() {
        let base = serve(sample(), 0, true);
        let url = format!("{base}/gone");
        assert!(!reader(&url).ready());
        assert!(refused(&url) && lost(&url));
        let r = reader(&format!("{base}/c"));
        r.stop.store(true, Ordering::SeqCst);
        assert_eq!(r.read(&mut [0; 10]), None);
    }

    fn empty() -> Info {
        Info {
            cookie: std::ptr::null_mut(),
            read: None,
            seek: None,
            size: None,
            close: None,
            cancel: None,
        }
    }

    /// Opens a file as the engine does.
    fn engine_opens(name: &str) -> Option<Info> {
        let (uri, mut info) = (CString::new(name).unwrap(), empty());
        let r = unsafe { on_open(std::ptr::null_mut(), uri.as_ptr() as *mut _, &mut info) };
        (r == 0).then_some(info)
    }

    #[test]
    fn a_cancel_after_the_end_or_during_it_does_nothing() {
        let from = reader(&format!("{}/end", serve(sample(), 0, true))).from;
        for i in 0..2000 {
            let n = hand_out(Reader {
                from: from.clone(),
                pos: AtomicU64::new(0),
                run: AtomicU64::new(0),
                stop: AtomicBool::new(false),
            });
            if i % 2 == 0 {
                // At the same moment, from two threads, as the engine may do.
                let (there, here) = (n as usize, Arc::new(std::sync::Barrier::new(2)));
                let at_once = here.clone();
                let other = std::thread::spawn(move || {
                    at_once.wait();
                    unsafe { on_cancel(there as *mut c_void) };
                });
                here.wait();
                unsafe { on_close(n) };
                other.join().unwrap();
            } else {
                unsafe { on_close(n) };
            }
            // Whatever takes the place of the closed file in memory must stay as it is.
            let next: Vec<_> = (0..8)
                .map(|_| Box::new([0x55u8; size_of::<Reader>()]))
                .collect();
            unsafe { on_cancel(n) };
            assert!(next.iter().all(|b| b.iter().all(|x| *x == 0x55)));
            assert!(opened(n).is_none());
        }
    }

    /// Takes every request and never answers.
    fn silent() -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || l.incoming().collect::<Vec<_>>());
        at
    }

    #[test]
    fn a_player_that_moves_on_ends_its_own_wait_and_no_other() {
        let base = silent();
        let (mine, other) = (Order::default(), Order::default());
        let wait = |o: &Order, what: &str| {
            let name = o.name(&format!("{base}/{what}"), &anywhere());
            std::thread::spawn(move || {
                let began = Instant::now();
                (engine_opens(&name).is_some(), began.elapsed())
            })
        };
        let (a, b) = (wait(&mine, "a"), wait(&other, "b"));
        let late = mine.name(&format!("{base}/late"), &anywhere());
        std::thread::sleep(Duration::from_millis(300));
        mine.give_up();
        let (opened, took) = a.join().unwrap();
        assert!(!opened && took < Duration::from_secs(2), "{took:?}");
        // The engine may only get round to the next one afterwards.
        let began = Instant::now();
        assert!(engine_opens(&late).is_none());
        assert!(began.elapsed() < Duration::from_secs(1));
        assert!(!b.is_finished());
        other.give_up();
        assert!(b.join().unwrap().1 < Duration::from_secs(2));
    }

    #[test]
    fn files_of_a_skipped_video_are_let_go() {
        let base = serve(sample(), 0, true);
        let (skipped, playing) = (Order::default(), Order::default());
        let url = |what: &str| format!("{base}/{what}");
        skipped.name(&url("skipped"), &anywhere());
        let f = engine_opens(&playing.name(&url("playing"), &anywhere())).unwrap();
        skipped.give_up();
        playing.give_up();
        assert!(last(&url("skipped")).unwrap().state.lock().unwrap().closed);
        // The engine still has this one, and closes it itself.
        assert!(!last(&url("playing")).unwrap().state.lock().unwrap().closed);
        unsafe { f.close.unwrap()(f.cookie) };
        assert!(last(&url("playing")).unwrap().state.lock().unwrap().closed);
    }

    /// Reads a file while the network is away for a time after its first piece.
    fn through_an_outage(gone: Duration) {
        let data = sample();
        let from = serve(data.clone(), 0, true).replace("http://", "");
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/outage", l.local_addr().unwrap());
        let away = Arc::new(AtomicBool::new(false));
        let is_away = away.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                // Drops the connection without a word while the network is away.
                if is_away.load(Ordering::SeqCst) {
                    continue;
                }
                let mut to = std::net::TcpStream::connect(&from).unwrap();
                let (mut c2, mut to2) = (c.try_clone().unwrap(), to.try_clone().unwrap());
                std::thread::spawn(move || std::io::copy(&mut c2, &mut to2));
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut to, &mut c);
                    let _ = c.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        let r = reader(&url);
        assert!(r.ready());
        let mut buf = vec![0; 1000];
        let got = r.read(&mut buf).unwrap();
        assert!(buf[..got] == data[..got]);
        away.store(true, Ordering::SeqCst);
        std::thread::spawn(move || {
            std::thread::sleep(gone);
            away.store(false, Ordering::SeqCst);
        });
        assert!(all(&r) == data[got..], "it ended early");
        assert!(!lost(&url));
    }

    #[test]
    fn a_file_goes_on_when_the_network_is_back() {
        through_an_outage(Duration::from_secs(3));
    }

    #[test]
    #[ignore = "Takes a minute"]
    fn a_file_goes_on_after_a_long_time_without_network() {
        through_an_outage(Duration::from_secs(50));
    }

    /// A server of which each request goes to `answer`, with its number and where it begins.
    fn odd(
        answer: impl Fn(usize, u64, &mut std::net::TcpStream) + Send + Sync + 'static,
    ) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let answer = Arc::new(answer);
        std::thread::spawn(move || {
            for (i, c) in l.incoming().enumerate() {
                let (mut c, answer) = (c.unwrap(), answer.clone());
                std::thread::spawn(move || {
                    let lines = BufReader::new(c.try_clone().unwrap()).lines();
                    let mut from = 0;
                    for l in lines.map_while(Result::ok).take_while(|l| !l.is_empty()) {
                        if let Some(r) = l.to_lowercase().strip_prefix("range: bytes=") {
                            from = r.split_once('-').unwrap().0.parse().unwrap();
                        }
                    }
                    answer(i, from, &mut c);
                });
            }
        });
        at
    }

    const NO: &[u8] = b"HTTP/1.1 403 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

    #[test]
    fn a_refused_address_is_not_asked_again_and_again() {
        let refused = Arc::new(AtomicU64::new(0));
        let count = refused.clone();
        let url = odd(move |_, from, c| {
            if from >= PIECE * 2 {
                count.fetch_add(1, Ordering::SeqCst);
                let _ = c.write_all(NO);
                return;
            }
            let _ = write!(
                c,
                "HTTP/1.1 206 P\r\nContent-Range: bytes {from}-{}/{}\r\nContent-Length: {PIECE}\r\nConnection: close\r\n\r\n",
                from + PIECE - 1,
                PIECE * 8
            );
            let _ = c.write_all(&vec![7; PIECE as usize]);
        });
        let r = reader(&format!("{url}/half"));
        let mut buf = vec![0; 32 << 10];
        let mut got = 0;
        while let Some(n @ 1..) = r.read(&mut buf) {
            got += n as u64;
            // About as fast as a video is read.
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, PIECE * 2);
        assert!(lost(&format!("{url}/half")));
        let asked = refused.load(Ordering::SeqCst);
        assert!(asked <= 4, "asked {asked} times");
    }

    #[test]
    fn a_no_counts_only_for_the_way_it_was_asked() {
        let url = format!("{}/gone?way", serve(sample(), 0, true));
        let r = reader(&url);
        assert!(!r.ready() && refused(&url));
        r.from.follow(&Rule::default());
        assert!(!refused(&url));
    }

    #[test]
    fn a_wait_ends_when_the_second_request_is_refused_later() {
        // The first is slow, the second breaks off half way, and then the address is no good.
        let url = odd(|i, _, c| match i {
            0 => std::thread::sleep(Duration::from_secs(30)),
            1 => {
                let _ = c.write_all(b"HTTP/1.1 206 P\r\nContent-Range: bytes 0-1048575/9000000\r\nContent-Length: 1048576\r\n\r\nabc");
            }
            _ => {
                let _ = c.write_all(NO);
            }
        });
        let r = reader(&format!("{url}/second"));
        let (said, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || said.send(all(&r)));
        let got = heard.recv_timeout(Duration::from_secs(8));
        assert_eq!(got.expect("it still waits"), b"abc");
        assert!(refused(&format!("{url}/second")));
    }

    #[test]
    fn a_request_that_hangs_is_asked_again() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/slow", l.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            for (i, c) in l.incoming().enumerate() {
                let mut c = c.unwrap();
                if i == 0 {
                    kept.push(c);
                    continue;
                }
                let _ = c.read(&mut [0; 2000]);
                let _ = c.write_all(
                    b"HTTP/1.1 206 P\r\nContent-Range: bytes 0-2/3\r\nContent-Length: 3\r\n\r\nabc",
                );
            }
        });
        let began = Instant::now();
        assert_eq!(all(&reader(&url)), b"abc");
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    /// An HTTP proxy that has every file, and says which hosts were asked for.
    fn proxy(data: Vec<u8>) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (notes, data) = (seen.clone(), Arc::new(data));
        std::thread::spawn(move || {
            for c in l.incoming() {
                let (mut c, data, notes) = (c.unwrap(), data.clone(), notes.clone());
                std::thread::spawn(move || {
                    let mut from = BufReader::new(c.try_clone().unwrap());
                    let mut head = || -> Vec<String> {
                        from.by_ref()
                            .lines()
                            .map_while(Result::ok)
                            .take_while(|l| !l.is_empty())
                            .collect()
                    };
                    let mut lines = head();
                    notes.lock().unwrap().push(lines.concat());
                    if lines.first().is_some_and(|l| l.starts_with("CONNECT")) {
                        let _ = c.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
                        lines = head();
                    }
                    let range = lines
                        .iter()
                        .find_map(|l| {
                            l.to_lowercase()
                                .strip_prefix("range: bytes=")
                                .map(String::from)
                        })
                        .unwrap();
                    let (from, to) = range.split_once('-').unwrap();
                    let from: usize = from.parse().unwrap();
                    let to = (to.parse::<usize>().unwrap() + 1).min(data.len());
                    let _ = write!(
                        c,
                        "HTTP/1.1 206 P\r\nContent-Range: bytes {from}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        to - 1,
                        data.len(),
                        to - from
                    );
                    // Slow enough that something is always on its way.
                    for part in data[from..to].chunks(64 << 10) {
                        if c.write_all(part).is_err() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                });
            }
        });
        (at, seen)
    }

    #[test]
    fn a_new_proxy_also_counts_for_what_is_playing() {
        let data: Vec<_> = (0..PIECE as usize * 6)
            .map(|i| (i * 7 + i / 251) as u8)
            .collect();
        let ((old, before), (new, after)) = (proxy(data.clone()), proxy(data.clone()));
        let by = |proxy: &str, youtube| Rule {
            proxy: proxy.into(),
            youtube,
        };
        let order = Order::default();
        let name = order.name("http://video.invalid/videoplayback", &by(&old, true));
        let f = engine_opens(&name).unwrap();
        let mut out = Vec::new();
        let mut buf = vec![0u8; 100_000];
        let mut read = |out: &mut Vec<u8>| {
            let n = unsafe { f.read.unwrap()(f.cookie, buf.as_mut_ptr() as *mut _, 100_000) };
            out.extend_from_slice(&buf[..n.max(0) as usize]);
            n
        };
        while out.len() < 300_000 {
            assert!(read(&mut out) > 0);
        }
        order.follow(&by(&new, true));
        while read(&mut out) > 0 {}
        assert!(out == data);
        // Until the change the first three pieces were asked for, one of them perhaps twice. The
        // other three can only be asked for after it.
        assert!(before.lock().unwrap().len() <= 4);
        assert!(after.lock().unwrap().len() >= 3);
        unsafe { f.close.unwrap()(f.cookie) };
    }

    #[test]
    fn youtube_is_left_alone_when_it_may_not_be_asked() {
        let (at, seen) = proxy(sample());
        let url = "http://r1.googlevideo.com/videoplayback";
        let rule = Rule {
            proxy: at,
            youtube: false,
        };
        assert!(engine_opens(&Order::default().name(url, &rule)).is_none());
        assert!(refused(url) && seen.lock().unwrap().is_empty());
    }

    #[test]
    fn a_proxy_that_cannot_be_read_stops_a_video() {
        let l = TcpListener::bind("0.0.0.0:0").unwrap();
        // An address of this computer that isn't 127.0.0.1, so it counts as another one.
        let url = format!("http://0.0.0.0:{}/x", l.local_addr().unwrap().port());
        let rule = Rule {
            proxy: "nonsense://x".into(),
            youtube: true,
        };
        assert!(engine_opens(&Order::default().name(&url, &rule)).is_none());
        l.set_nonblocking(true).unwrap();
        assert!(l.accept().is_err());
    }

    #[test]
    fn sizes_are_read_from_ranges() {
        assert_eq!(whole_size("bytes 0-99/1234"), Some(1234));
        assert_eq!(whole_size("bytes 0-99/*"), None);
    }
}
