//! Where everything about videos is asked: the person's own Invidious server, with the next one
//! when it doesn't answer, or YouTube directly.

mod invidious;
mod load;
mod types;
mod youtube;

#[cfg(test)]
mod tests;

use crate::locks::RwLock;
use crate::net::{validate_proxy, Client, Patience, Rule};
use crate::util::MayFail;
#[cfg(test)]
pub use invidious::read_anything;
#[cfg(test)]
pub fn read_anything_direct(v: &Value) {
    youtube::read_anything(v);
}
use invidious::{avatar, channel, comment, details, list, num, playlist, some, st};
pub use invidious::{items, parse_previews};
pub use load::*;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
pub use types::*;
use youtube::YouTube;

/// Where the server that HomeTube sets up answers. The port is also in `server::PORTS`.
pub const DEFAULT_SERVER: &str = "http://127.0.0.1:28473";
/// Where it answered before version 0.1.2. Many other programs use that port too.
pub const OLD_SERVER: &str = "http://127.0.0.1:3000";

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

/// Finds out how to play a video, without a server.
type Finder = Box<dyn Fn(&str) -> Result<Details, String> + Send + Sync>;

#[derive(Clone)]
pub struct Api {
    client: Arc<RwLock<Client>>,
    /// YouTube itself is asked, and no server.
    direct: Arc<AtomicBool>,
    finder: Arc<OnceLock<Finder>>,
    servers: Arc<RwLock<Vec<String>>>,
    active_idx: Arc<AtomicUsize>,
    /// While set, no list contains a short.
    /// Kept in step with the settings, for the threads that fetch lists.
    pub unwanted: Arc<RwLock<Kinds>>,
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
            client: Arc::new(RwLock::new(Self::client_for(proxy, false))),
            direct: Arc::default(),
            finder: Arc::default(),
            servers: Arc::new(RwLock::new(cleaned)),
            active_idx: Arc::new(AtomicUsize::new(0)),
            unwanted: Arc::default(),
        }
    }

    /// Whether YouTube itself is asked, and no server.
    pub fn is_direct(&self) -> bool {
        self.direct.load(Ordering::Relaxed)
    }

    pub fn set_direct(&self, on: bool, proxy: &str) {
        self.direct.store(on, Ordering::Relaxed);
        *self.client.write() = Self::client_for(proxy, on);
    }

    /// What finds out how to play a video when there is no server to say so.
    pub fn play_with(&self, f: impl Fn(&str) -> Result<Details, String> + Send + Sync + 'static) {
        self.finder
            .set(Box::new(f))
            .may_fail("the first one stays, and does the same");
    }

    fn youtube(&self) -> Option<YouTube> {
        self.is_direct().then(|| YouTube::new(self.client()))
    }

    /// What goes before "/vi/…" for the picture of a video.
    pub fn base(&self) -> String {
        if self.is_direct() {
            return youtube::PICTURES.into();
        }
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
        *self.client.write() = Self::client_for(proxy, self.is_direct());
        validate_proxy(proxy).map(|_| ())
    }

    /// With a server, lists and pictures always come from there and never from YouTube.
    fn client_for(proxy: &str, direct: bool) -> Client {
        let rule = Rule {
            proxy: proxy.trim().into(),
            youtube: direct,
        };
        Client::new(&rule, Patience::default())
    }

    fn client(&self) -> Client {
        self.client.read().clone()
    }

    fn sift(&self, mut items: Vec<Item>) -> Vec<Item> {
        let unwanted = *self.unwanted.read();
        items.retain(|i| !matches!(i, Item::Video(v) if unwanted.has(v)));
        items
    }

    /// One page of a list whose pages have numbers. After an empty one nothing follows.
    fn numbered(&self, items: Vec<Item>, page: u32) -> FeedPage {
        let next = (!items.is_empty()).then_some(Cursor::Page(page + 1));
        (self.sift(items), next)
    }

    fn found(&self, page: youtube::Page) -> FeedPage {
        (self.sift(page.items), page.next.map(Cursor::Token))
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

    /// Text from where videos come from: the person's own server, or YouTube.
    pub fn own_text(&self, url: &str) -> Result<String, String> {
        if self.is_direct() {
            if !crate::net::is_youtube(url) {
                return Err("This isn't at YouTube.".into());
            }
            return self.outside(url);
        }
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
        if let Some(yt) = self.youtube() {
            return Ok(yt.channel(id)?.avatar);
        }
        let (v, base) = self.get_with_base(&format!("channels/{id}"), 20)?;
        Ok(avatar(&v, &base))
    }

    /// The address where this picture is, at one of the person's own servers or at YouTube, if
    /// there is one.
    pub fn at_home(&self, url: &str) -> Option<String> {
        if self.is_direct() {
            return youtube::picture(url);
        }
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

    /// Where a channel's newest videos are listed for feed readers.
    pub fn feed_url(&self, id: &str) -> String {
        if self.is_direct() {
            return format!("https://www.youtube.com/feeds/videos.xml?channel_id={id}");
        }
        format!("{}/feed/channel/{id}", self.base())
    }

    pub fn suggestions(&self, q: &str) -> Result<Vec<String>, String> {
        if let Some(yt) = self.youtube() {
            return yt.suggestions(q);
        }
        let v = self.get(&format!("search/suggestions?q={}", encode(q)))?;
        Ok(list(&v["suggestions"])
            .iter()
            .filter_map(|s| s.as_str())
            .map(unescape)
            .collect())
    }

    pub fn search(&self, q: &str, extra: &str, at: Cursor) -> Result<FeedPage, String> {
        if let Some(yt) = self.youtube() {
            return Ok(self.found(yt.search(q, extra, at)?));
        }
        let page = at.number();
        let (v, base) =
            self.get_with_base(&format!("search?q={}&page={page}{extra}", encode(q)), 45)?;
        let items = items(&v, &base);
        Ok(self.numbered(items, page))
    }

    pub fn hashtag(&self, tag: &str, at: Cursor) -> Result<FeedPage, String> {
        if let Some(yt) = self.youtube() {
            return Ok(self.found(yt.hashtag(tag, at)?));
        }
        let page = at.number();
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
        if let Some(yt) = self.youtube() {
            return self.details_from(yt, id);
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
        let unwanted = *self.unwanted.read();
        d.related.retain(|v| !unwanted.has(v));
        Ok(d)
    }

    /// What stands around a video and how to play it are found by two different ones, so both
    /// are asked at once.
    fn details_from(&self, yt: YouTube, id: &str) -> Result<Details, String> {
        let around = {
            let id = id.to_string();
            std::thread::spawn(move || yt.around(&id))
        };
        let how = match self.finder.get() {
            Some(find) => find(id),
            None => Err("Nothing here can play videos.".into()),
        };
        let around = around.join().unwrap_or(Err(String::new()));
        let mut d = youtube::together(around, how)?;
        let unwanted = *self.unwanted.read();
        d.related.retain(|v| !unwanted.has(v));
        Ok(d)
    }

    /// Videos that go with this one.
    /// What a video is called and whose it is, without asking how to play it.
    pub fn about(&self, id: &str) -> Result<Video, String> {
        match self.youtube() {
            Some(yt) if crate::util::is_id(id) => Ok(yt.around(id)?.video),
            // The server says it by itself, also when the videos come straight from YouTube.
            _ => Ok(self.details(id, true)?.video),
        }
    }

    pub fn related(&self, id: &str) -> Result<Vec<Video>, String> {
        let all = match self.youtube() {
            Some(yt) if crate::util::is_id(id) => yt.around(id)?.related,
            _ => return Ok(self.details(id, true)?.related),
        };
        let all = self.sift(all.into_iter().map(Item::Video).collect());
        Ok(youtube::videos(all))
    }

    pub fn comments(
        &self,
        id: &str,
        newest: bool,
        token: Option<&str>,
    ) -> Result<CommentPage, String> {
        if let Some(yt) = self.youtube() {
            return yt.comments(id, newest, token);
        }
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
        if let Some(yt) = self.youtube() {
            return yt.channel(id);
        }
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
        if let Some(yt) = self.youtube() {
            let all = yt.channel_tab(id, tab, "newest", Cursor::Page(1))?.items;
            let count = all.len();
            let videos = youtube::videos(all);
            let clean = videos.len() == count;
            return Ok((videos, count, clean));
        }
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
        if let Some(yt) = self.youtube() {
            let found = yt.channel_tab(id, tab, sort, cursor)?;
            let next = found.next.map(Cursor::Token);
            let shorts = tab == "shorts";
            return Ok(if shorts {
                (found.items, next)
            } else {
                (self.sift(found.items), next)
            });
        }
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

    pub fn channel_search(&self, id: &str, q: &str, at: Cursor) -> Result<FeedPage, String> {
        if let Some(yt) = self.youtube() {
            return Ok(self.found(yt.channel_search(id, q, at)?));
        }
        let page = at.number();
        let (v, base) = self.get_with_base(
            &format!("channels/{id}/search?q={}&page={page}", encode(q)),
            45,
        )?;
        let items = items(&v, &base);
        Ok(self.numbered(items, page))
    }

    pub fn playlist(&self, id: &str) -> Result<Playlist, String> {
        if let Some(yt) = self.youtube() {
            return yt.playlist(id);
        }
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
        if let Some(yt) = self.youtube() {
            return yt.resolve_channel(url);
        }
        let v = self.get(&format!("resolveurl?url={}", encode(url)))?;
        some(st(&v, "ucid"))
            .or_else(|| some(st(&v, "browseId")))
            .ok_or("That channel wasn't found.".into())
    }

    pub fn previews(&self, url: &str) -> Result<Vec<Preview>, String> {
        let text = String::from_utf8_lossy(&self.bytes(url)?).into_owned();
        Ok(parse_previews(&text, &self.base()))
    }

    /// The next part of a livestream's chat, and where the pictures in it are.
    pub fn chat(&self, id: &str, token: Option<&str>) -> Result<(Value, String), String> {
        if let Some(yt) = self.youtube() {
            // Without a place to go through, addresses stay as they are.
            return Ok((yt.chat(id, token)?, String::new()));
        }
        let mut path = format!("livechat/{id}");
        if let Some(t) = token {
            path += &format!("?continuation={}", encode(t));
        }
        self.get_with_base(&path, 12)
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

/// Thumbnail candidates, best first; the picture loader takes the first that exists.
pub fn thumb_url(base: &str, id: &str) -> String {
    // A downloaded file brings its own picture.
    if id.starts_with(crate::downloads::FILE) {
        return id.into();
    }
    format!("{base}/vi/{id}/hq720.jpg|{base}/vi/{id}/mqdefault.jpg")
}
