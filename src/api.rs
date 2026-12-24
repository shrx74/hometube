//! Talks to the person's Invidious server, and to the next one when it doesn't answer.

use crate::locks::{Mutex, RwLock};
use crate::net::{validate_proxy, Client, Patience, Rule};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Where the server that HomeTube sets up answers. The port is also in `server::PORTS`.
pub const DEFAULT_SERVER: &str = "http://127.0.0.1:28473";
/// Where it answered before version 0.1.2. Many other programs use that port too.
pub const OLD_SERVER: &str = "http://127.0.0.1:3000";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub author: String,
    pub author_id: String,
    pub avatar: String,
    pub verified: bool,
    pub length: i64,
    pub views: Option<i64>,
    pub views_text: String,
    pub published: i64,
    pub published_text: String,
    pub live: bool,
    pub upcoming: bool,
    #[serde(default)]
    pub is_short: bool,
    pub desc: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub handle: String,
    pub avatar: String,
    pub banner: String,
    pub subs: i64,
    pub videos: i64,
    pub views: i64,
    pub joined: i64,
    pub verified: bool,
    pub desc: String,
    pub tabs: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playlist {
    pub id: String,
    pub title: String,
    pub author: String,
    pub author_id: String,
    pub count: i64,
    pub views: i64,
    pub desc: String,
    pub thumb: String,
    pub videos: Vec<Video>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Video(Video),
    Channel(Channel),
    Playlist(Playlist),
}

impl Item {
    fn key(&self) -> String {
        match self {
            Item::Video(v) => v.id.clone(),
            Item::Channel(c) => c.id.clone(),
            Item::Playlist(p) => p.id.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quality {
    pub label: String,
    pub height: i64,
    pub fps: i64,
    pub url: String,
    /// The sound is part of this stream already.
    pub has_audio: bool,
    rank: i64,
}

impl Quality {
    /// A finished file on this computer.
    pub fn file(path: &str, height: i64) -> Self {
        Self {
            label: if height > 0 {
                format!("{height}p")
            } else {
                "Downloaded".into()
            },
            height,
            fps: 30,
            url: path.into(),
            has_audio: true,
            rank: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioTrack {
    pub url: String,
    pub label: String,
    pub lang: String,
    pub codec: String,
    pub bitrate: i64,
    pub is_original: bool,
    pub is_drc: bool,
}

impl AudioTrack {
    pub fn display_label(&self) -> String {
        let mut s = if !self.label.is_empty() {
            self.label.clone()
        } else if !self.lang.is_empty() {
            self.lang.to_uppercase()
        } else if self.is_original {
            "Original".into()
        } else {
            "Audio".into()
        };
        if self.is_original && !s.to_lowercase().contains("original") {
            s.push_str(" (Original)");
        }
        if self.is_drc {
            s.push_str(" · DRC");
        }
        if self.bitrate > 0 {
            s.push_str(&format!(" · {}k", self.bitrate / 1000));
        }
        s
    }
}

/// Chooses the best adaptive audio track matching `preferred_lang` (or original, non-DRC by default).
pub fn select_audio_track(tracks: &[AudioTrack], preferred_lang: &str) -> Option<usize> {
    if tracks.is_empty() {
        return None;
    }
    let pref = preferred_lang.trim().to_lowercase();
    tracks
        .iter()
        .enumerate()
        .max_by_key(|(_, t)| {
            let mut score: i64 = t.bitrate / 1000;
            if t.codec.contains("opus") {
                score += 40;
            }
            if t.is_drc {
                score -= 5_000;
            }
            if !pref.is_empty() {
                let lang = t.lang.to_lowercase();
                if lang == pref
                    || lang.starts_with(&format!("{pref}-"))
                    || pref.starts_with(&format!("{lang}-")) && !lang.is_empty()
                {
                    score += 50_000;
                } else if t.is_original {
                    score += 10_000;
                }
            } else if t.is_original {
                score += 20_000;
            }
            score
        })
        .map(|(i, _)| i)
}

/// The original first, evened-out sound last, and the better one before the worse.
pub fn sort_tracks(tracks: &mut [AudioTrack]) {
    tracks.sort_by_key(|t| (!t.is_original, t.is_drc, std::cmp::Reverse(t.bitrate)));
}

#[derive(Clone, Debug, Default)]
pub struct Details {
    pub video: Video,
    pub desc: String,
    pub likes: i64,
    pub sub_text: String,
    pub qualities: Vec<Quality>,
    pub audio: Option<String>,
    pub audio_tracks: Vec<AudioTrack>,
    pub hls: Option<String>,
    pub dash: Option<String>,
    pub captions: Vec<Caption>,
    pub related: Vec<Video>,
    pub storyboard: Option<String>,
    pub chapters: Vec<(f64, String)>,
    pub problem: Option<String>,
    /// YouTube itself may have it, but the person hasn't said that it may be asked.
    pub ask: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Caption {
    pub label: String,
    pub lang: String,
    pub url: String,
}

#[derive(Clone, Debug, Default)]
pub struct Comment {
    pub author: String,
    pub author_id: String,
    pub avatar: String,
    pub text: String,
    pub when: String,
    pub likes: i64,
    pub pinned: bool,
    pub owner: bool,
    pub hearted: bool,
    pub verified: bool,
    pub replies: i64,
    pub replies_token: String,
}

#[derive(Clone, Debug, Default)]
pub struct CommentPage {
    pub total: Option<i64>,
    pub comments: Vec<Comment>,
    pub next: Option<String>,
}

/// One little picture of the hover preview: when it applies and where it sits in its sheet.
#[derive(Clone, Debug)]
pub struct Preview {
    pub from: f64,
    pub to: f64,
    pub sheet: String,
    pub rect: [f32; 4],
}

/// Conditional HTTP response for RSS feeds.
pub enum ConditionalResponse {
    NotModified,
    Body {
        text: String,
        etag: String,
        last_modified: String,
    },
}

// ---------------------------------------------------------------- cancellation & background work

/// Cooperative cancellation token shared between the UI and an in-flight background worker.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Something being fetched on another thread; cancelled automatically on drop.
pub struct Fetch<T> {
    slot: Arc<Mutex<Option<Result<T, String>>>>,
    cancel: CancelToken,
}

impl<T: Send + 'static> Fetch<T> {
    pub fn run(ctx: &Context, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        Self::run_cancellable(ctx, move |_| work())
    }

    pub fn run_cancellable(
        ctx: &Context,
        work: impl FnOnce(CancelToken) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let slot = Arc::new(Mutex::new(None));
        let cancel = CancelToken::new();
        let (out, ctx, tok) = (slot.clone(), ctx.clone(), cancel.clone());
        std::thread::spawn(move || {
            // Without an answer the page would wait forever.
            let work = std::panic::AssertUnwindSafe(|| work(tok.clone()));
            let result = std::panic::catch_unwind(work)
                .unwrap_or_else(|_| Err("Something went wrong while loading this.".into()));
            if !tok.is_cancelled() {
                *out.lock() = Some(result);
                ctx.request_repaint();
            }
        });
        Self { slot, cancel }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn take(&self) -> Option<Result<T, String>> {
        if self.cancel.is_cancelled() {
            return None;
        }
        self.slot.lock().take()
    }
}

impl<T> Drop for Fetch<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[derive(Default)]
pub enum Load<T> {
    #[default]
    Idle,
    Busy(Fetch<T>),
    Ready(T),
    Failed(String),
}

impl<T: Send + 'static> Load<T> {
    pub fn start(ctx: &Context, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        Load::Busy(Fetch::run(ctx, work))
    }

    pub fn start_cancellable(
        ctx: &Context,
        work: impl FnOnce(CancelToken) -> Result<T, String> + Send + 'static,
    ) -> Self {
        Load::Busy(Fetch::run_cancellable(ctx, work))
    }

    /// True when the result arrived just now.
    pub fn poll(&mut self) -> bool {
        if let Load::Busy(f) = self {
            if let Some(result) = f.take() {
                *self = match result {
                    Ok(v) => Load::Ready(v),
                    Err(e) => Load::Failed(e),
                };
                return true;
            }
        }
        false
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Cursor {
    Page(u32),
    Token(String),
}

pub type FeedPage = (Vec<Item>, Option<Cursor>);
type Source = Arc<dyn Fn(Cursor, CancelToken) -> Result<FeedPage, String> + Send + Sync>;

/// A list that grows while the person scrolls.
pub struct Feed {
    pub items: Vec<Item>,
    pub error: Option<String>,
    seen: HashSet<String>,
    source: Source,
    busy: Option<Fetch<FeedPage>>,
    next: Option<Cursor>,
    dry: u32,
}

impl Feed {
    pub fn new(
        source: impl Fn(Cursor) -> Result<FeedPage, String> + Send + Sync + 'static,
    ) -> Self {
        Self::new_cancellable(move |c, _| source(c))
    }

    pub fn new_cancellable(
        source: impl Fn(Cursor, CancelToken) -> Result<FeedPage, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            items: Vec::new(),
            error: None,
            seen: HashSet::new(),
            source: Arc::new(source),
            busy: None,
            next: Some(Cursor::Page(1)),
            dry: 0,
        }
    }

    pub fn loading(&self) -> bool {
        self.busy.is_some()
    }

    pub fn finished(&self) -> bool {
        self.next.is_none() && self.busy.is_none()
    }

    pub fn cancel(&mut self) {
        if let Some(b) = self.busy.take() {
            b.cancel();
        }
    }

    pub fn poll(&mut self) {
        let Some(result) = self.busy.as_ref().and_then(|b| b.take()) else {
            return;
        };
        self.busy = None;
        match result {
            Ok((items, next)) => {
                let before = self.items.len();
                for item in items {
                    if self.seen.insert(item.key()) {
                        self.items.push(item);
                    }
                }
                // Pages with nothing new mean the end, whatever the server says. One alone may
                // only have held things the person has blocked.
                self.dry = if self.items.len() == before {
                    self.dry + 1
                } else {
                    0
                };
                self.next = next.filter(|_| self.dry < 3);
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn more(&mut self, ctx: &Context) {
        if self.busy.is_some() || self.error.is_some() {
            return;
        }
        if let Some(cursor) = self.next.clone() {
            let source = self.source.clone();
            self.busy = Some(Fetch::run_cancellable(ctx, move |cancel| {
                source(cursor, cancel)
            }));
        }
    }

    pub fn retry(&mut self, ctx: &Context) {
        self.error = None;
        self.more(ctx);
    }
}

// ---------------------------------------------------------------- the server

const NOT_THERE: &str = "Your video server isn't answering.";

/// Why a server gave nothing, which decides whether the next one is asked.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    /// It isn't there, or something else answers in its place.
    Down,
    /// It works, but not for this.
    Refused,
    /// Another one would say the same.
    Final,
}

#[derive(Clone)]
pub struct Api {
    client: Arc<RwLock<Client>>,
    servers: Arc<RwLock<Vec<String>>>,
    active_idx: Arc<AtomicUsize>,
    /// While set, no list contains a short.
    pub no_shorts: Arc<AtomicBool>,
}

pub fn is_http_url(url: &str) -> bool {
    if url.is_empty() || url != url.trim() || url.bytes().any(|b| b.is_ascii_control()) {
        return false;
    }
    let bytes = url.as_bytes();
    let rest = if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
        &url[7..]
    } else if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
        &url[8..]
    } else {
        return false;
    };
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..host_end];
    !host.is_empty() && !host.starts_with('/')
}

pub fn clean_address(raw: &str) -> String {
    let raw = raw.trim().trim_end_matches('/');
    if raw.is_empty() {
        DEFAULT_SERVER.into()
    } else if raw.contains("://") {
        if is_http_url(raw) {
            raw.into()
        } else {
            String::new()
        }
    } else {
        format!("http://{raw}")
    }
}

pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What a server means when it only answers with a number.
fn answered(status: u16) -> String {
    let why = match status {
        401 | 403 => "The server refused this",
        404 | 410 => "The server doesn't have this",
        429 => "The server was asked too often. Wait a few minutes",
        500.. => "Something broke on the server",
        _ => "The server can't answer this",
    };
    format!("{why} ({status}).")
}

/// The server's own words, with a full stop like all others.
/// Said when the server is there, but the part of it that gets videos isn't ready yet.
pub const GETTING_READY: &str = "Your server is still getting ready, which can take a few minutes. The video then starts by itself.";

/// What a server says is wrong, for a person to read.
fn sentence(mut words: String) -> String {
    // Its own words are about things nobody has heard of.
    if words.starts_with("Companion is starting") {
        return GETTING_READY.into();
    }
    if words.ends_with(|c: char| c.is_alphanumeric()) {
        words.push('.');
    }
    words
}

impl Api {
    pub fn with_servers(servers: Vec<String>, proxy: &str) -> Self {
        let cleaned = normalize_servers(servers);
        Self {
            client: Arc::new(RwLock::new(Self::client_for(proxy))),
            servers: Arc::new(RwLock::new(cleaned)),
            active_idx: Arc::new(AtomicUsize::new(0)),
            no_shorts: Arc::default(),
        }
    }

    pub fn base(&self) -> String {
        self.active_server().0
    }

    /// Returns `(active_url, using_fallback)`.
    pub fn active_server(&self) -> (String, bool) {
        let list = self.servers.read();
        let idx = self.active_idx.load(Ordering::Relaxed);
        let url = list
            .get(idx)
            .or_else(|| list.first())
            .cloned()
            .unwrap_or_else(|| DEFAULT_SERVER.into());
        (url, idx > 0 && list.len() > 1)
    }

    pub fn set_servers(&self, servers: Vec<String>) {
        *self.servers.write() = normalize_servers(servers);
        self.active_idx.store(0, Ordering::Relaxed);
    }

    pub fn set_proxy(&self, proxy: &str) -> Result<(), String> {
        // Also one that can't be read: it refuses everything outside, where the last one wouldn't.
        *self.client.write() = Self::client_for(proxy);
        validate_proxy(proxy).map(|_| ())
    }

    /// Lists and pictures always come from the person's own server, never from YouTube.
    fn client_for(proxy: &str) -> Client {
        let rule = Rule {
            proxy: proxy.trim().into(),
            youtube: false,
        };
        Client::new(&rule, Patience::default())
    }

    fn client(&self) -> Client {
        self.client.read().clone()
    }

    fn sift(&self, mut items: Vec<Item>) -> Vec<Item> {
        if self.no_shorts.load(Ordering::Relaxed) {
            items.retain(|i| !matches!(i, Item::Video(v) if is_short(v)));
        }
        items
    }

    /// One page of a list whose pages have numbers. After an empty one nothing follows.
    fn numbered(&self, items: Vec<Item>, page: u32) -> FeedPage {
        let next = (!items.is_empty()).then_some(Cursor::Page(page + 1));
        (self.sift(items), next)
    }

    /// Text from an address outside the person's own server (SponsorBlock, DeArrow, etc.).
    pub fn outside(&self, url: &str) -> Result<String, String> {
        let mut resp = self.client().get(url, &[], Some(Duration::from_secs(12)))?;
        let status = resp.status().as_u16();
        if status == 404 {
            return Ok(String::new());
        }
        if status >= 400 {
            return Err(answered(status));
        }
        resp.body_mut().read_to_string().map_err(|e| e.to_string())
    }

    /// Text from the person's own server, wherever the server says it is.
    pub fn own_text(&self, url: &str) -> Result<String, String> {
        let url = self
            .at_home(url)
            .ok_or("This isn't on your video server.")?;
        self.outside(&url)
    }

    /// Conditional GET with `If-None-Match` / `If-Modified-Since` for RSS feeds.
    pub fn get_conditional(
        &self,
        url: &str,
        etag: &str,
        last_modified: &str,
        seconds: u64,
    ) -> Result<ConditionalResponse, String> {
        let mut headers = vec![
            ("If-None-Match", etag),
            ("If-Modified-Since", last_modified),
        ];
        headers.retain(|(_, v)| !v.is_empty());
        let mut resp = self
            .client()
            .get(url, &headers, Some(Duration::from_secs(seconds)))?;
        let status = resp.status().as_u16();
        if status == 304 {
            return Ok(ConditionalResponse::NotModified);
        }
        if status >= 400 {
            return Err(answered(status));
        }
        let header = |name: &str| {
            let value = resp.headers().get(name).and_then(|v| v.to_str().ok());
            value.unwrap_or("").to_string()
        };
        let (new_etag, new_lm) = (header("etag"), header("last-modified"));
        let text = resp
            .body_mut()
            .with_config()
            .limit(10 << 20)
            .read_to_string()
            .map_err(|e| e.to_string())?;
        Ok(ConditionalResponse::Body {
            text,
            etag: new_etag,
            last_modified: new_lm,
        })
    }

    /// Where a channel's picture is, for lists that came without one.
    pub fn channel_face(&self, id: &str) -> Result<String, String> {
        let (v, base) = self.get_with_base(&format!("channels/{id}"), 20)?;
        Ok(avatar(&v, &base))
    }

    /// The address at one of the person's own servers where this picture is, if there is one.
    pub fn at_home(&self, url: &str) -> Option<String> {
        let base = self.base();
        let url = fix_url(&base, &moved_url(&base, url));
        let own = self.servers.read();
        own.iter()
            .any(|s| {
                url.strip_prefix(s.as_str())
                    .is_some_and(|p| p.starts_with('/'))
            })
            .then_some(url)
    }

    pub fn bytes(&self, url: &str) -> Result<Vec<u8>, String> {
        // Addresses out of other apps' files lead to Google; the server has the same pictures.
        // DeArrow's look like the server's own, but only DeArrow has them. Nobody else is asked:
        // an imported file can name any address.
        let target = if url.starts_with(crate::dearrow::THUMB_CDN) {
            url.into()
        } else {
            self.at_home(url)
                .ok_or("This isn't on your video server.")?
        };
        let mut resp = self
            .client()
            .get(&target, &[], None)
            .map_err(|_| "The server didn't answer.".to_string())?;
        let status = resp.status().as_u16();
        if status == 204 || status >= 400 {
            return Err(answered(status));
        }
        let data = resp
            .body_mut()
            .with_config()
            .limit(40 << 20)
            .read_to_vec()
            .map_err(|e| e.to_string())?;
        if data.is_empty() {
            return Err("The server sent nothing.".into());
        }
        Ok(data)
    }

    fn get(&self, path: &str) -> Result<Value, String> {
        self.get_with_base(path, 45).map(|(v, _)| v)
    }

    /// Queries the active server first, failing over across configured fallback servers
    /// on connection errors or HTTP 5xx responses.
    fn get_with_base(&self, path: &str, seconds: u64) -> Result<(Value, String), String> {
        let servers = self.servers.read().clone();
        let start = self
            .active_idx
            .load(Ordering::Relaxed)
            .min(servers.len().saturating_sub(1));
        let mut order: Vec<usize> = (start..servers.len()).chain(0..start).collect();
        if order.is_empty() {
            order.push(0);
        }
        let mut last_err = NOT_THERE.to_string();
        // One video that a server can't give is no reason to hand everything that follows,
        // searches and subscriptions too, to the next one. Only a server that is gone is.
        let mut all_down = true;
        for idx in order {
            let base = servers
                .get(idx)
                .cloned()
                .unwrap_or_else(|| DEFAULT_SERVER.into());
            match self.call_server(&base, path, seconds) {
                Ok(v) => {
                    if all_down {
                        self.active_idx.store(idx, Ordering::Relaxed);
                    }
                    return Ok((v, base));
                }
                Err((err, Fault::Final)) => return Err(err),
                Err((err, fault)) => {
                    last_err = err;
                    all_down &= fault == Fault::Down;
                }
            }
        }
        Err(last_err)
    }

    fn call_server(&self, base: &str, path: &str, seconds: u64) -> Result<Value, (String, Fault)> {
        let url = format!("{base}/api/v1/{path}");
        let mut resp = self
            .client()
            .get(&url, &[], Some(Duration::from_secs(seconds)))
            .map_err(|_| (NOT_THERE.to_string(), Fault::Down))?;
        let status = resp.status().as_u16();
        // What is said about one video says nothing about the server.
        let broken = if status >= 500 && path.starts_with("videos/") {
            Fault::Refused
        } else if status >= 500 {
            Fault::Down
        } else {
            Fault::Final
        };
        let text = resp
            .body_mut()
            .with_config()
            .limit(40 << 20)
            .read_to_string()
            .map_err(|e| (e.to_string(), broken))?;
        let value: Value = serde_json::from_str(&text).map_err(|_| {
            let msg = if status >= 400 {
                answered(status)
            } else if text.trim().is_empty() && path.starts_with("videos/") {
                "Your server has no answer for this video. Downloading it may still work.".into()
            } else {
                "The server sent something this app can't read.".to_string()
            };
            (msg, broken)
        })?;
        if status >= 400 {
            let msg = st(&value, "error");
            let err = if msg.is_empty() {
                answered(status)
            } else {
                sentence(msg)
            };
            // It is there and says why, as with a video YouTube won't give it.
            let fault = if status >= 500 {
                Fault::Refused
            } else {
                Fault::Final
            };
            return Err((err, fault));
        }
        Ok(value)
    }

    /// The server's version, when it is there and really is Invidious.
    /// Always checks the primary server first so we recover automatically once it comes back up.
    pub fn check(&self) -> Result<String, String> {
        let servers = self.servers.read().clone();
        let mut last_err = NOT_THERE.to_string();
        for (idx, base) in servers.iter().enumerate() {
            match self.call_server(base, "stats", 8) {
                Ok(v) => {
                    let name = st(&v["software"], "name");
                    if name == "invidious" {
                        self.active_idx.store(idx, Ordering::Relaxed);
                        return Ok(st(&v["software"], "version"));
                    }
                    last_err = "Something answers at this address, but it isn't Invidious.".into();
                }
                Err((e, _)) => last_err = e,
            }
        }
        Err(last_err)
    }

    pub fn suggestions(&self, q: &str) -> Result<Vec<String>, String> {
        let v = self.get(&format!("search/suggestions?q={}", encode(q)))?;
        Ok(list(&v["suggestions"])
            .iter()
            .filter_map(|s| s.as_str())
            .map(unescape)
            .collect())
    }

    pub fn search(&self, q: &str, extra: &str, page: u32) -> Result<FeedPage, String> {
        let (v, base) =
            self.get_with_base(&format!("search?q={}&page={page}{extra}", encode(q)), 45)?;
        let items = items(&v, &base);
        Ok(self.numbered(items, page))
    }

    pub fn hashtag(&self, tag: &str, page: u32) -> Result<FeedPage, String> {
        let (v, base) = self.get_with_base(&format!("hashtag/{}?page={page}", encode(tag)), 45)?;
        let items = items(&v["results"], &base);
        Ok(self.numbered(items, page))
    }

    pub fn details(&self, id: &str, through_server: bool) -> Result<Details, String> {
        self.details_of(id, through_server, false)
    }

    /// Asks YouTube again, for when the addresses the server remembers don't work.
    pub fn details_anew(&self, id: &str, through_server: bool) -> Result<Details, String> {
        self.details_of(id, through_server, true)
    }

    fn details_of(&self, id: &str, through_server: bool, anew: bool) -> Result<Details, String> {
        if !crate::util::is_id(id) {
            return Err("Invalid video ID.".into());
        }
        // The server keeps its answers for some minutes, but not those for a given country.
        let how = match (through_server, anew) {
            (true, true) => "?local=true&region=US",
            (true, false) => "?local=true",
            (false, true) => "?region=US",
            (false, false) => "",
        };
        let (v, base) = self.get_with_base(&format!("videos/{id}{how}"), 45)?;
        let mut d = details(&v, &base);
        if through_server {
            // Without this the lists lead to YouTube's own addresses.
            for list in [&mut d.hls, &mut d.dash].into_iter().flatten() {
                *list = local_list(&base, list);
            }
        }
        if !crate::util::is_id(&d.video.id) {
            d.video.id = id.to_string();
        }
        if self.no_shorts.load(Ordering::Relaxed) {
            d.related.retain(|v| !is_short(v));
        }
        Ok(d)
    }

    pub fn comments(
        &self,
        id: &str,
        newest: bool,
        token: Option<&str>,
    ) -> Result<CommentPage, String> {
        let mut path = format!(
            "comments/{id}?sort_by={}",
            if newest { "new" } else { "top" }
        );
        if let Some(t) = token {
            path += &format!("&continuation={}", encode(t));
        }
        let (v, base) = self.get_with_base(&path, 45)?;
        Ok(CommentPage {
            total: v["commentCount"].as_i64(),
            comments: list(&v["comments"])
                .iter()
                .map(|c| comment(c, &base))
                .collect(),
            next: some(st(&v, "continuation")),
        })
    }

    pub fn channel(&self, id: &str) -> Result<Channel, String> {
        let (v, base) = self.get_with_base(&format!("channels/{id}"), 45)?;
        let mut c = channel(&v, &base);
        c.banner = list(&v["authorBanners"])
            .first()
            .map(|b| fix_url(&base, &st(b, "url")))
            .unwrap_or_default();
        c.views = num(&v, "totalViews");
        c.joined = num(&v, "joined");
        c.tabs = list(&v["tabs"])
            .iter()
            .filter_map(|t| t.as_str())
            .map(str::to_lowercase)
            .collect();
        Ok(c)
    }

    /// The first page of a channel's tab with nothing left out, how many entries it had, and
    /// whether the server understood all of them.
    pub fn whole_tab(&self, id: &str, tab: &str) -> Result<(Vec<Video>, usize, bool), String> {
        let (v, base) = self.get_with_base(&format!("channels/{id}/{tab}?sort_by=newest"), 30)?;
        let Some(raw) = v["videos"].as_array() else {
            return Err("The server gave no list.".into());
        };
        let clean = raw
            .iter()
            .all(|x| x["type"].as_str() != Some("parse-error"));
        let videos = items(&v["videos"], &base)
            .into_iter()
            .filter_map(|i| match i {
                Item::Video(v) => Some(v),
                _ => None,
            })
            .collect();
        Ok((videos, raw.len(), clean))
    }

    /// One tab of a channel: "videos", "shorts", "streams" or "playlists".
    pub fn channel_tab(
        &self,
        id: &str,
        tab: &str,
        sort: &str,
        cursor: Cursor,
    ) -> Result<FeedPage, String> {
        let mut path = format!("channels/{id}/{tab}?sort_by={sort}");
        if let Cursor::Token(t) = &cursor {
            path += &format!("&continuation={}", encode(t));
        }
        let (v, base) = self.get_with_base(&path, 45)?;
        let field = if tab == "playlists" {
            "playlists"
        } else {
            "videos"
        };
        let all = items(&v[field], &base);
        Ok((
            if tab == "shorts" { all } else { self.sift(all) },
            some(st(&v, "continuation")).map(Cursor::Token),
        ))
    }

    pub fn channel_search(&self, id: &str, q: &str, page: u32) -> Result<FeedPage, String> {
        let (v, base) = self.get_with_base(
            &format!("channels/{id}/search?q={}&page={page}", encode(q)),
            45,
        )?;
        let items = items(&v, &base);
        Ok(self.numbered(items, page))
    }

    pub fn playlist(&self, id: &str) -> Result<Playlist, String> {
        let path = if id.starts_with("RD") {
            format!("mixes/{id}")
        } else {
            format!("playlists/{id}")
        };
        let (v, base) = self.get_with_base(&path, 45)?;
        let mut p = playlist(&v, &base);
        p.id = id.into();
        // The server hands out 100 or so at a time.
        let mut page = 2;
        while !id.starts_with("RD") && (p.videos.len() as i64) < p.count && page <= 10 {
            let Ok((mv, mbase)) = self.get_with_base(&format!("{path}?page={page}"), 45) else {
                break;
            };
            let more = playlist(&mv, &mbase).videos;
            let known: HashSet<String> = p.videos.iter().map(|v| v.id.clone()).collect();
            let fresh: Vec<Video> = more
                .into_iter()
                .filter(|v| !known.contains(&v.id))
                .collect();
            if fresh.is_empty() {
                break;
            }
            p.videos.extend(fresh);
            page += 1;
        }
        Ok(p)
    }

    /// What a pasted address such as "/@name" points to: a channel id.
    pub fn resolve_channel(&self, url: &str) -> Result<String, String> {
        let v = self.get(&format!("resolveurl?url={}", encode(url)))?;
        some(st(&v, "ucid"))
            .or_else(|| some(st(&v, "browseId")))
            .ok_or("That channel wasn't found.".into())
    }

    pub fn previews(&self, url: &str) -> Result<Vec<Preview>, String> {
        let text = String::from_utf8_lossy(&self.bytes(url)?).into_owned();
        Ok(parse_previews(&text, &self.base()))
    }

    /// Raw JSON endpoint helper (used by live chat polling).
    pub fn get_json(&self, path: &str, seconds: u64) -> Result<(Value, String), String> {
        self.get_with_base(path, seconds)
    }

    /// Fetches several things at once and keeps the ones that worked, in order.
    pub fn many<T: Send + 'static>(
        jobs: Vec<Box<dyn FnOnce() -> Result<T, String> + Send>>,
    ) -> (Vec<T>, Option<String>) {
        Self::many_cancellable(jobs, &CancelToken::new())
    }

    pub fn many_cancellable<T: Send + 'static>(
        jobs: Vec<Box<dyn FnOnce() -> Result<T, String> + Send>>,
        cancel: &CancelToken,
    ) -> (Vec<T>, Option<String>) {
        let mut out = Vec::new();
        let mut error = None;
        let mut jobs = jobs.into_iter();
        loop {
            if cancel.is_cancelled() {
                break;
            }
            let batch: Vec<_> = jobs.by_ref().take(6).map(std::thread::spawn).collect();
            if batch.is_empty() {
                break;
            }
            for t in batch {
                match t.join() {
                    Ok(Ok(v)) => out.push(v),
                    Ok(Err(e)) => error = Some(e),
                    Err(_) => {}
                }
            }
        }
        (out, error)
    }
}

fn normalize_servers(servers: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for s in servers {
        let clean = clean_address(&s);
        if !clean.is_empty() && !out.contains(&clean) {
            out.push(clean);
        }
    }
    if out.is_empty() {
        out.push(DEFAULT_SERVER.into());
    }
    out
}

// ---------------------------------------------------------------- reading the answers

fn st(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn num(v: &Value, key: &str) -> i64 {
    match &v[key] {
        Value::Number(n) => n.as_i64().or(n.as_f64().map(|f| f as i64)).unwrap_or(0),
        Value::String(s) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn flag(v: &Value, key: &str) -> bool {
    v[key].as_bool().unwrap_or(false)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map(|a| a.as_slice()).unwrap_or(&[])
}

fn some(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

pub fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// Splits "https://host/path?x" into ("host", "/path?x").
pub fn split_url(url: &str) -> Option<(&str, &str)> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("//"))?;
    Some(match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    })
}

/// Pictures in the library were saved with the server's address at that time.
fn moved_url(base: &str, url: &str) -> String {
    match url.strip_prefix(OLD_SERVER) {
        Some(path) if path.starts_with('/') => format!("{base}{path}"),
        _ => url.into(),
    }
}

/// Asks the server for a list of pieces that come through it as well.
fn local_list(base: &str, url: &str) -> String {
    let own = url.strip_prefix(base).is_some_and(|p| p.starts_with('/'));
    if !own || url.contains("local=true") {
        return url.into();
    }
    let sign = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sign}local=true")
}

/// Points an address at the person's own server wherever the server can fetch it for them,
/// so pictures and video don't come from YouTube directly.
pub fn fix_url(base: &str, url: &str) -> String {
    if url.is_empty() {
        return String::new();
    }
    let base_ok = is_http_url(base);
    if url.starts_with('/') && !url.starts_with("//") {
        if !base_ok {
            return String::new();
        }
        let out = format!("{base}{url}");
        return if is_http_url(&out) {
            out
        } else {
            String::new()
        };
    }
    let Some((host, path)) = split_url(url) else {
        return String::new();
    };
    let ours = [
        "/videoplayback",
        "/api/",
        "/vi/",
        "/ggpht/",
        "/companion/",
        "/latest_version",
        "/sb/",
        "/s_p/",
        "/pl_c/",
    ];
    let out = if base_ok && (host.ends_with("ggpht.com") || host.ends_with("googleusercontent.com"))
    {
        format!("{base}/ggpht{path}")
    } else if base_ok
        && (host.ends_with("ytimg.com")
            || (!host.ends_with("googlevideo.com") && ours.iter().any(|p| path.starts_with(p))))
    {
        format!("{base}{path}")
    } else if url.starts_with("//") {
        format!("https:{url}")
    } else {
        url.into()
    };
    if is_http_url(&out) {
        out
    } else {
        String::new()
    }
}

fn avatar(v: &Value, base: &str) -> String {
    let all = list(&v["authorThumbnails"]);
    let best = all
        .iter()
        .find(|t| num(t, "width") >= 88)
        .or_else(|| all.last());
    best.map(|t| fix_url(base, &st(t, "url")))
        .unwrap_or_default()
}

fn video(v: &Value, base: &str) -> Video {
    let count = v["viewCount"].as_i64();
    Video {
        id: st(v, "videoId"),
        title: st(v, "title"),
        author: st(v, "author"),
        author_id: st(v, "authorId"),
        avatar: avatar(v, base),
        verified: flag(v, "authorVerified"),
        length: num(v, "lengthSeconds"),
        views: count,
        views_text: st(v, "viewCountText"),
        published: num(v, "published"),
        published_text: st(v, "publishedText"),
        live: flag(v, "liveNow"),
        upcoming: flag(v, "isUpcoming"),
        is_short: st(v, "type").eq_ignore_ascii_case("shortVideo") || flag(v, "isShort"),
        desc: st(v, "description"),
    }
}

/// The server doesn't mark shorts, so this goes by what gives them away: they last up to a
/// minute, or their title carries the tag.
pub fn is_short(v: &Video) -> bool {
    if v.is_short {
        return true;
    }
    const TAGS: [&str; 7] = [
        "short",
        "shorts",
        "shortsfeed",
        "shortsvideo",
        "shortvideo",
        "ytshorts",
        "youtubeshorts",
    ];
    if !v.live && !v.upcoming && (1..=60).contains(&v.length) {
        return true;
    }
    v.title.to_lowercase().split('#').skip(1).any(|t| {
        let word: String = t.chars().take_while(|c| c.is_alphanumeric()).collect();
        TAGS.contains(&word.as_str())
    })
}

fn channel(v: &Value, base: &str) -> Channel {
    Channel {
        id: st(v, "authorId"),
        name: st(v, "author"),
        handle: st(v, "channelHandle"),
        avatar: avatar(v, base),
        subs: num(v, "subCount"),
        videos: num(v, "videoCount"),
        verified: flag(v, "authorVerified"),
        desc: st(v, "description"),
        ..Default::default()
    }
}

fn playlist(v: &Value, base: &str) -> Playlist {
    let videos: Vec<Video> = list(&v["videos"])
        .iter()
        .map(|x| video(x, base))
        .filter(|x| crate::util::is_id(&x.id))
        .collect();
    let mut thumb = fix_url(base, &st(v, "playlistThumbnail"));
    if thumb.is_empty() {
        if let Some(first) = videos.first() {
            thumb = thumb_url(base, &first.id);
        }
    }
    Playlist {
        id: st(v, "playlistId"),
        title: st(v, "title"),
        author: st(v, "author"),
        author_id: st(v, "authorId"),
        count: num(v, "videoCount").max(videos.len() as i64),
        views: num(v, "viewCount"),
        desc: st(v, "description"),
        thumb,
        videos,
    }
}

pub fn items(v: &Value, base: &str) -> Vec<Item> {
    let mut out = Vec::new();
    for x in list(v) {
        match x["type"].as_str().unwrap_or("video") {
            "channel" => out.push(Item::Channel(channel(x, base))),
            "playlist" => out.push(Item::Playlist(playlist(x, base))),
            "category" => out.extend(items(&x["contents"], base)),
            "hashtag" | "parse-error" => {}
            _ => {
                let v = video(x, base);
                if crate::util::is_id(&v.id) {
                    out.push(Item::Video(v));
                }
            }
        }
    }
    out
}

/// Thumbnail candidates, best first; the picture loader takes the first that exists.
pub fn thumb_url(base: &str, id: &str) -> String {
    // A downloaded file brings its own picture.
    if id.starts_with(crate::downloads::FILE) {
        return id.into();
    }
    format!("{base}/vi/{id}/hq720.jpg|{base}/vi/{id}/mqdefault.jpg")
}

fn comment(v: &Value, base: &str) -> Comment {
    let mut face = avatar(v, base);
    if face.is_empty() {
        face = fix_url(base, &st(v, "authorThumbnail"));
    }
    Comment {
        author: st(v, "author"),
        author_id: st(v, "authorId"),
        avatar: face,
        text: st(v, "content"),
        when: st(v, "publishedText") + if flag(v, "isEdited") { " (edited)" } else { "" },
        likes: num(v, "likeCount"),
        pinned: flag(v, "isPinned"),
        owner: flag(v, "authorIsChannelOwner"),
        hearted: v["creatorHeart"].is_object(),
        verified: flag(v, "verified"),
        replies: num(&v["replies"], "replyCount"),
        replies_token: st(&v["replies"], "continuation"),
    }
}

fn parse_audio_track(f: &Value, kind: &str, url: String) -> AudioTrack {
    let bitrate = num(f, "bitrate");
    let codec = kind
        .split("codecs=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap_or(kind)
        .to_string();
    let track_obj = &f["audioTrack"];
    let mut label = st(track_obj, "displayName");
    if label.is_empty() {
        label = st(f, "audioTrackName");
    }
    let mut lang = st(track_obj, "id");
    if lang.is_empty() {
        lang = st(f, "language");
    }
    // Strip YouTube track suffixes like "en.4" or "es-419.3" -> "en", "es-419".
    if let Some((code, _)) = lang.split_once('.') {
        lang = code.to_string();
    }
    let is_original = flag(track_obj, "audioIsDefault")
        || url.contains("original")
        || label.to_lowercase().contains("original");
    let is_drc = flag(f, "isDrc")
        || url.contains("drc%3D1")
        || url.contains("drc%253D1")
        || url.contains("drc=1")
        || st(f, "audioQuality").to_lowercase().contains("drc");
    if label.is_empty() {
        label = if !lang.is_empty() {
            lang.to_uppercase()
        } else if codec.contains("opus") {
            "Opus".into()
        } else {
            "AAC".into()
        };
    }
    AudioTrack {
        url,
        label,
        lang,
        codec,
        bitrate,
        is_original,
        is_drc,
    }
}

/// "1080p60" → 1080.
fn label_height(label: &str) -> Option<i64> {
    let digits = label.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok()
}

fn details(v: &Value, base: &str) -> Details {
    let live = flag(v, "liveNow");
    let mut qualities: Vec<Quality> = Vec::new();
    let mut audio_tracks: Vec<AudioTrack> = Vec::new();
    for f in list(&v["adaptiveFormats"]) {
        let kind = st(f, "type");
        let url = fix_url(base, &st(f, "url"));
        if url.is_empty() {
            continue;
        }
        if kind.starts_with("audio/") {
            let track = parse_audio_track(f, &kind, url);
            // Deduplicate tracks sharing the same language/original/drc key by keeping the best codec/bitrate.
            let key_match = |a: &AudioTrack, b: &AudioTrack| {
                a.lang == b.lang
                    && a.label == b.label
                    && a.is_original == b.is_original
                    && a.is_drc == b.is_drc
            };
            let rank =
                |t: &AudioTrack| t.bitrate / 1000 + if t.codec.contains("opus") { 40 } else { 0 };
            match audio_tracks.iter_mut().find(|t| key_match(t, &track)) {
                Some(existing) if rank(&track) > rank(existing) => *existing = track,
                Some(_) => {}
                None => audio_tracks.push(track),
            }
        } else if kind.starts_with("video/") {
            let label = st(f, "qualityLabel");
            let Some(height) = label_height(&label).filter(|h| *h != 0) else {
                continue;
            };
            // Most computers decode VP9 and H.264 in hardware; AV1 less often.
            let rank = if kind.contains("vp9") || kind.contains("vp09") {
                3
            } else if kind.contains("avc1") {
                2
            } else {
                1
            };
            let fps = num(f, "fps");
            match qualities.iter_mut().find(|q| q.label == label) {
                Some(q) if q.rank >= rank => {}
                Some(q) => {
                    q.url = url;
                    q.rank = rank;
                }
                None => qualities.push(Quality {
                    label,
                    height,
                    fps,
                    url,
                    has_audio: false,
                    rank,
                }),
            }
        }
    }
    sort_tracks(&mut audio_tracks);
    let default_audio = select_audio_track(&audio_tracks, "").map(|i| audio_tracks[i].url.clone());
    if default_audio.is_none() {
        qualities.clear();
    }
    // Ready-made streams with sound: a fallback, and the only choice for some videos.
    for f in list(&v["formatStreams"]) {
        let url = fix_url(base, &st(f, "url"));
        let label = st(f, "qualityLabel");
        let height = label_height(&label).unwrap_or(360);
        if !url.is_empty() && !qualities.iter().any(|q| q.label == label) {
            qualities.push(Quality {
                label,
                height,
                fps: num(f, "fps"),
                url,
                has_audio: true,
                rank: 0,
            });
        }
    }
    qualities.sort_by_key(|q| std::cmp::Reverse((q.height, q.fps)));

    let desc = st(v, "description");
    let length = num(v, "lengthSeconds");
    let storyboard = list(&v["storyboards"])
        .iter()
        .filter(|s| num(s, "width") >= 100 && num(s, "count") > 1)
        .min_by_key(|s| num(s, "width"))
        .map(|s| fix_url(base, &st(s, "url")));
    Details {
        video: video(v, base),
        chapters: chapters(&desc, length),
        desc,
        likes: num(v, "likeCount"),
        sub_text: st(v, "subCountText"),
        qualities,
        audio: default_audio,
        audio_tracks,
        hls: if live {
            some(fix_url(base, &st(v, "hlsUrl")))
        } else {
            None
        },
        dash: some(fix_url(base, &st(v, "dashUrl"))),
        captions: list(&v["captions"])
            .iter()
            .map(|c| Caption {
                label: st(c, "label"),
                lang: some(st(c, "language_code")).unwrap_or_else(|| st(c, "languageCode")),
                url: fix_url(base, &st(c, "url")),
            })
            .collect(),
        related: list(&v["recommendedVideos"])
            .iter()
            .map(|r| video(r, base))
            .filter(|r| crate::util::is_id(&r.id))
            .collect(),
        storyboard,
        problem: some(st(v, "error")),
        ask: false,
    }
}

/// "1:02:03" → seconds.
pub fn parse_clock(s: &str) -> Option<f64> {
    let parts: Vec<&str> = s.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let mut total = 0u64;
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n: u64 = p.parse().ok()?;
        if i > 0 && (n > 59 || p.len() != 2) {
            return None;
        }
        total = total * 60 + n;
    }
    Some(total as f64)
}

/// Chapters written as a list of times in the description, the way creators do it.
pub fn chapters(desc: &str, length: i64) -> Vec<(f64, String)> {
    let mut out: Vec<(f64, String)> = Vec::new();
    for line in desc.lines() {
        let found = line.split_whitespace().take(3).find_map(|w| {
            let bare = w.trim_matches(|c: char| !c.is_ascii_digit());
            parse_clock(bare).map(|t| (t, w.to_string()))
        });
        let Some((t, word)) = found else { continue };
        let title = line.replacen(&word, "", 1);
        let title = title
            .trim_matches(|c: char| c.is_whitespace() || "-–—:|•()[]".contains(c))
            .to_string();
        if title.is_empty() || t >= length as f64 {
            continue;
        }
        if out.last().is_some_and(|l| l.0 >= t) {
            continue;
        }
        out.push((t, title));
    }
    if out.len() >= 3 && out[0].0 == 0.0 {
        out
    } else {
        Vec::new()
    }
}

fn vtt_time(s: &str) -> Option<f64> {
    let (clock, ms) = s.trim().split_once('.').unwrap_or((s.trim(), "0"));
    Some(parse_clock(clock)? + ms.parse::<f64>().ok()? / 1000.0)
}

pub fn parse_previews(text: &str, base: &str) -> Vec<Preview> {
    let mut out = Vec::new();
    let mut time = None;
    for line in text.lines() {
        if let Some((a, b)) = line.split_once("-->") {
            time = vtt_time(a).zip(vtt_time(b));
        } else if let (Some((from, to)), Some((sheet, pos))) = (time, line.split_once("#xywh=")) {
            let n: Vec<f32> = pos
                .split(',')
                .filter_map(|x| x.trim().parse().ok())
                .collect();
            if let [x, y, w, h] = n[..] {
                out.push(Preview {
                    from,
                    to,
                    sheet: fix_url(base, sheet.trim()),
                    rect: [x, y, w, h],
                });
            }
            time = None;
        }
    }
    out
}

/// Everything a server can answer, for the test with broken input.
#[cfg(test)]
pub fn read_anything(v: &Value, base: &str) {
    for x in std::iter::once(v).chain(list(v)) {
        let read = video(x, base);
        crate::util::when(&read);
        crate::util::ago(read.published);
        channel(x, base);
        playlist(x, base);
    }
    list(&v["comments"]).iter().for_each(|c| {
        comment(c, base);
    });
    let d = details(v, base);
    assert!(d.chapters.iter().all(|c| c.0.is_finite()));
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: &str = "http://127.0.0.1:3000";

    #[test]
    fn saved_pictures_follow_the_server() {
        let new = DEFAULT_SERVER;
        assert_eq!(
            moved_url(new, "http://127.0.0.1:3000/vi/a/b.jpg"),
            format!("{new}/vi/a/b.jpg")
        );
        for other in [
            "http://127.0.0.1:30001/vi/a.jpg",
            "https://a.example/vi/a.jpg",
        ] {
            assert_eq!(moved_url(new, other), other);
        }
    }

    #[test]
    fn addresses_go_through_the_local_server() {
        assert_eq!(
            fix_url(B, "https://yt3.ggpht.com/ytc/abc=s88"),
            format!("{B}/ggpht/ytc/abc=s88")
        );
        assert_eq!(
            fix_url(B, "/videoplayback?x=1"),
            format!("{B}/videoplayback?x=1")
        );
        assert_eq!(
            fix_url(B, "http://localhost/vi/a/b.jpg"),
            format!("{B}/vi/a/b.jpg")
        );
        let direct = "https://r1---sn.googlevideo.com/videoplayback?x=1";
        assert_eq!(fix_url(B, direct), direct);
    }

    #[test]
    fn streams_and_multi_track_audio_are_chosen_sensibly() {
        let v: Value = serde_json::json!({
            "videoId": "aaaaaaaaaaa", "title": "t", "lengthSeconds": 60, "viewCount": 5,
            "adaptiveFormats": [
                {"type": "video/mp4; codecs=\"avc1\"", "url": "/videoplayback?1", "qualityLabel": "1080p60", "fps": 60},
                {"type": "video/webm; codecs=\"vp9\"", "url": "/videoplayback?2", "qualityLabel": "1080p60", "fps": 60},
                {"type": "video/mp4; codecs=\"avc1\"", "url": "/videoplayback?3", "qualityLabel": "720p", "fps": 30},
                {"type": "audio/mp4; codecs=\"mp4a\"", "url": "/videoplayback?dub_es", "bitrate": "130000", "audioTrack": {"id": "es.3", "displayName": "Spanish"}},
                {"type": "audio/webm; codecs=\"opus\"", "url": "/videoplayback?orig_en&drc=1", "bitrate": "140000", "audioTrack": {"id": "en.4", "displayName": "English original", "audioIsDefault": true}},
                {"type": "audio/webm; codecs=\"opus\"", "url": "/videoplayback?orig_en", "bitrate": "128000", "audioTrack": {"id": "en.4", "displayName": "English original", "audioIsDefault": true}},
            ],
            "formatStreams": [{"type": "video/mp4", "url": "/videoplayback?4", "qualityLabel": "360p"}],
        });
        let d = details(&v, B);
        let labels: Vec<&str> = d.qualities.iter().map(|q| q.label.as_str()).collect();
        assert_eq!(labels, ["1080p60", "720p", "360p"]);
        assert!(d.qualities[0].url.ends_with("?2"));
        assert!(d.qualities[2].has_audio);
        // Retains all distinct audio tracks (non-DRC original, DRC original, Spanish dub).
        assert_eq!(d.audio_tracks.len(), 3);
        // Default chooses original non-DRC.
        let default_i = select_audio_track(&d.audio_tracks, "").unwrap();
        assert!(d.audio_tracks[default_i].is_original);
        assert!(!d.audio_tracks[default_i].is_drc);
        assert!(d.audio.unwrap().ends_with("?orig_en"));
        // Preferred language chooses Spanish dub over original.
        let es_i = select_audio_track(&d.audio_tracks, "es").unwrap();
        assert_eq!(d.audio_tracks[es_i].lang, "es");
        assert!(d.audio_tracks[es_i].url.ends_with("?dub_es"));
    }

    #[test]
    fn the_original_sound_comes_first_and_the_evened_out_one_last() {
        let track = |label: &str, is_original, is_drc, bitrate| AudioTrack {
            url: String::new(),
            label: label.into(),
            lang: String::new(),
            codec: String::new(),
            bitrate,
            is_original,
            is_drc,
        };
        let mut all = [
            track("dubbed, evened out", false, true, 900),
            track("dubbed", false, false, 100),
            track("original, evened out", true, true, 900),
            track("original, small", true, false, 50),
            track("original", true, false, 100),
        ];
        sort_tracks(&mut all);
        let order = all.map(|t| t.label);
        assert_eq!(
            order,
            [
                "original",
                "original, small",
                "original, evened out",
                "dubbed",
                "dubbed, evened out"
            ]
        );
    }

    #[test]
    fn a_label_begins_with_its_height() {
        assert_eq!(label_height("1080p60 HDR"), Some(1080));
        for odd in ["", "HD 720p", "99999999999999999999p"] {
            assert_eq!(label_height(odd), None, "{odd}");
        }
    }

    #[test]
    fn cancelling_is_noticed() {
        let tok = CancelToken::new();
        assert!(!tok.is_cancelled());
        tok.cancel();
        assert!(tok.is_cancelled());
    }

    /// Answers each address by `what` and notes what was asked.
    fn server(
        what: impl Fn(&str) -> (u16, &'static str) + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let notes = asked.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let lines: Vec<String> = BufReader::new(c.try_clone().unwrap())
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|l| !l.is_empty())
                    .collect();
                let path = lines[0].split(' ').nth(1).unwrap().to_string();
                let (status, body) = what(&path);
                notes.lock().push(path);
                let _ = write!(
                    c,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (at, asked)
    }

    #[test]
    fn one_refused_video_does_not_hand_everything_to_the_backup_server() {
        let (backup, asked) = server(|_| (200, r#"{"videoId": "aaaaaaaaaaa"}"#));
        for answer in [
            r#"{"error": "Sign in to confirm you're not a bot"}"#,
            // From something in front of the server.
            "<html>Bad gateway</html>",
            "",
        ] {
            asked.lock().clear();
            let (own, _) = server(move |p| {
                if p.contains("/videos/") {
                    (500, answer)
                } else {
                    (200, "[]")
                }
            });
            let api = Api::with_servers(vec![own.clone(), backup.clone()], "");
            assert!(api.details("aaaaaaaaaaa", true).is_ok());
            assert_eq!(api.active_server(), (own, false), "{answer}");
            api.search("private words", "", 1).unwrap();
            assert_eq!(asked.lock().len(), 1, "only the video");
        }
        // One that is gone is still replaced.
        let api = Api::with_servers(vec!["http://127.0.0.1:9".into(), backup.clone()], "");
        let _ = api.details("aaaaaaaaaaa", true);
        assert_eq!(api.active_server(), (backup, true));
    }

    #[test]
    fn a_saved_proxy_that_cannot_be_read_stops_requests_to_the_outside() {
        let (own, asked) = server(|_| (200, "hi"));
        let api = Api::with_servers(vec![own.clone()], "sock5://127.0.0.1:9050");
        let e = api.outside("http://outside.invalid/").unwrap_err();
        assert!(e.contains("proxy"), "{e}");
        assert!(api.outside(&own).is_ok());
        assert_eq!(asked.lock().len(), 1);
    }

    #[test]
    fn pictures_out_of_other_files_come_from_the_own_server() {
        let (own, asked) = server(|_| (200, "hi"));
        let api = Api::with_servers(vec![own.clone()], "");
        for url in [
            "https://yt3.ggpht.com/abc=s88",
            "https://yt3.googleusercontent.com/abc=s88",
            "http://old-server.invalid/ggpht/abc=s88",
        ] {
            api.bytes(url).unwrap();
            assert_eq!(asked.lock().pop().unwrap(), "/ggpht/abc=s88");
            assert_eq!(api.at_home(url), Some(format!("{own}/ggpht/abc=s88")));
        }
        assert_eq!(api.at_home("http://elsewhere.invalid/a.jpg"), None);
        let (stranger, told) = server(|_| (200, "hi"));
        assert!(api.bytes(&format!("{stranger}/you.png")).is_err());
        assert!(api.own_text(&format!("{stranger}/words.vtt")).is_err());
        assert!(api.own_text(&format!("{own}/words.vtt")).is_ok());
        assert!(told.lock().is_empty(), "nobody else is asked");
        assert_eq!(api.at_home(&format!("{own}0/a.jpg")), None);
    }

    #[test]
    fn better_thumbnails_come_from_dearrow_itself() {
        let (own, asked) = server(|_| (200, "hi"));
        // A proxy that nobody can use, so that nothing goes out.
        let api = Api::with_servers(vec![own], "http://127.0.0.1:9");
        let url = format!("{}?videoID=aaaaaaaaaaa", crate::dearrow::THUMB_CDN);
        assert!(api.bytes(&url).is_err());
        assert!(asked.lock().is_empty(), "the own server doesn't have them");
    }

    #[test]
    fn a_new_proxy_that_cannot_be_read_stops_requests_to_the_outside() {
        let api = Api::with_servers(vec!["http://127.0.0.1:9".into()], "");
        assert!(api.set_proxy("couldn't be read: 5").is_err());
        let e = api.outside("http://outside.invalid/").unwrap_err();
        assert!(e.contains("proxy"), "it was tried without one: {e}");
    }

    #[test]
    fn lists_of_pieces_are_asked_for_through_the_server() {
        let (own, _) = server(|_| {
            (
                200,
                r#"{"videoId": "aaaaaaaaaaa", "liveNow": true, "hlsUrl": "/api/manifest/hls_variant/a?b=c", "dashUrl": "/api/manifest/dash/id/a"}"#,
            )
        });
        let api = Api::with_servers(vec![own.clone()], "");
        let d = api.details("aaaaaaaaaaa", true).unwrap();
        let (dash, hls) = (d.dash.unwrap(), d.hls.unwrap());
        assert_eq!(dash, format!("{own}/api/manifest/dash/id/a?local=true"));
        assert_eq!(
            hls,
            format!("{own}/api/manifest/hls_variant/a?b=c&local=true")
        );
        assert_eq!(local_list(&own, &hls), hls);
        let d = api.details("aaaaaaaaaaa", false).unwrap();
        assert!(!d.dash.unwrap().contains("local"));
    }

    #[test]
    fn chapters_and_previews() {
        let c = chapters("Hi\n0:00 Intro\n1:30 - Middle\n(2:05) End\nsee 9:99", 200);
        assert_eq!(
            c,
            vec![
                (0.0, "Intro".into()),
                (90.0, "Middle".into()),
                (125.0, "End".into())
            ]
        );
        assert!(chapters("1:00 only\n2:00 two\n3:00 three", 400).is_empty());
        let p = parse_previews(
            "WEBVTT\n\n00:00:00.000 --> 00:00:05.000\n/sb/i/a/b/M0.jpg?q#xywh=160,0,160,90\n",
            B,
        );
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].rect, [160.0, 0.0, 160.0, 90.0]);
        assert_eq!(p[0].to, 5.0);
    }

    #[test]
    fn is_http_url_checks_edge_cases() {
        assert!(is_http_url("http://127.0.0.1:28473/api/v1/stats"));
        assert!(is_http_url("https://example.com/path?x=1#y"));
        assert!(is_http_url("HTTP://EXAMPLE.COM/a"));
        assert!(is_http_url("HTTPS://example.com"));
        assert!(!is_http_url(""));
        assert!(!is_http_url(" https://example.com"));
        assert!(!is_http_url("https://example.com "));
        assert!(!is_http_url("https://example.com/a\nb"));
        assert!(!is_http_url("https://example.com/a\rb"));
        assert!(!is_http_url("https://example.com/a\0b"));
        assert!(!is_http_url("https:///foo"));
        assert!(!is_http_url("https://?q=1"));
        assert!(!is_http_url("https://"));
        assert!(!is_http_url("file:///etc/passwd"));
        assert!(!is_http_url("av://lavfi:testsrc"));
    }

    #[test]
    fn fix_url_rejects_non_http_and_accepts_safe_urls() {
        assert_eq!(fix_url(B, "file:///etc/passwd"), "");
        assert_eq!(fix_url(B, "av://lavfi:testsrc"), "");
        assert_eq!(fix_url(B, "edl://foo"), "");
        assert_eq!(fix_url("not-http", "/etc/passwd"), "");
        assert_eq!(
            fix_url(B, "http://example.com/stream"),
            "http://example.com/stream"
        );
        assert_eq!(
            fix_url(B, "https://example.com/stream"),
            "https://example.com/stream"
        );
        assert_eq!(fix_url(B, "//cdn.example/x"), "https://cdn.example/x");
        assert_eq!(
            fix_url(B, "/videoplayback?id=1"),
            format!("{B}/videoplayback?id=1")
        );
    }

    #[test]
    fn items_validates_video_ids() {
        let data = serde_json::json!([
            {"type": "video", "videoId": "file:/etc/passwd", "title": "bad1"},
            {"type": "video", "videoId": "../secret", "title": "bad2"},
            {"type": "video", "videoId": "-exec", "title": "bad3"},
            {"type": "video", "videoId": "", "title": "bad4"},
            {"type": "video", "videoId": "dQw4w9WgXcQ", "title": "good"},
        ]);
        let parsed = items(&data, B);
        assert_eq!(parsed.len(), 1);
        match &parsed[0] {
            Item::Video(v) => assert_eq!(v.id, "dQw4w9WgXcQ"),
            other => panic!("expected video, got {other:?}"),
        }
    }

    #[test]
    fn a_number_from_the_server_comes_with_words() {
        for status in [400, 403, 404, 418, 429, 500, 502, 503] {
            let said = answered(status);
            assert!(said.ends_with(&format!(" ({status}).")), "{said}");
        }
        let own = |s: &str| sentence(s.into());
        assert_eq!(own("Video unavailable"), "Video unavailable.");
        assert_eq!(own("Not now!"), "Not now!");
        assert_eq!(own("Gone."), "Gone.");
    }
}
