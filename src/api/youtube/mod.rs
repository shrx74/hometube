//! Asks YouTube itself for lists, channels, playlists, comments and chats, the way its website
//! does, without an account and without anything it could know the person by again.

mod read;
#[cfg(test)]
mod tests;
mod words;

#[cfg(test)]
pub(in crate::api) use read::read_anything;
pub(in crate::api) use read::{videos, Page};

use super::*;
use serde_json::json;

const PLACE: &str = "https://www.youtube.com/youtubei/v1";
const SUGGESTIONS: &str = "https://suggestqueries.google.com/complete/search";
/// Where pictures of videos are. Put before "/vi/…", like a server's own address.
pub(super) const PICTURES: &str = "https://i.ytimg.com";
/// The website as it was when this was written. YouTube goes on answering older ones for long.
const VERSION: &str = "2.20261201.01.00";

/// A tab of a channel, in the words YouTube uses for it.
const TABS: [(&str, &str); 4] = [
    ("videos", "EgZ2aWRlb3PyBgQKAjoA"),
    ("shorts", "EgZzaG9ydHPyBgUKA5oBAA=="),
    ("streams", "EgdzdHJlYW1z8gYECgJ6AA=="),
    ("playlists", "EglwbGF5bGlzdHPyBgoKCEIGCgIQaCIA"),
];
const SEARCH_TAB: &str = "EgZzZWFyY2jyBgQKAloA";

const CHANGED: &str =
    "YouTube answers in a way this HomeTube can't read. A newer HomeTube may be able to.";

/// No playlist is read any further than this many parts of a hundred.
const PARTS: usize = 20;

pub(super) struct YouTube {
    client: Client,
    place: String,
}

impl YouTube {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            place: PLACE.into(),
        }
    }

    #[cfg(test)]
    fn at(client: Client, place: &str) -> Self {
        Self {
            client,
            place: place.into(),
        }
    }

    fn ask(&self, what: &str, mut with: Value) -> Result<Value, String> {
        // English, because the words in the answer are read.
        with["context"] = json!({"client": {
            "clientName": "WEB", "clientVersion": VERSION, "hl": "en", "gl": "US"
        }});
        let url = format!("{}/{what}?prettyPrint=false", self.place);
        let mut resp = self
            .client
            .post(&url, &with, Duration::from_secs(20))
            .map_err(not_there)?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .with_config()
            .limit(40 << 20)
            .read_to_string()
            .map_err(not_there)?;
        match status {
            200 => serde_json::from_str(&text).map_err(|_| CHANGED.into()),
            404 => Err("YouTube doesn't have this.".into()),
            403 | 429 => Err(
                "YouTube turned this down, as it does when it was asked too often or by many people from one address. Try again later, or without a VPN."
                    .into(),
            ),
            500.. => Err("Something is broken at YouTube right now. Try again later.".into()),
            _ => Err(CHANGED.into()),
        }
    }

    /// The part of a list that `cursor` means. Lists here have no page numbers, so a page further
    /// on is reached by asking for each one before it.
    fn list(
        &self,
        what: &str,
        first: impl FnOnce() -> Result<Value, String>,
        cursor: Cursor,
    ) -> Result<read::Page, String> {
        let rest = |t: String| self.ask(what, json!({ "continuation": t }));
        let page = match cursor {
            Cursor::Token(t) => return Ok(read::page(&rest(t)?)),
            Cursor::Page(n) => n,
        };
        let whole = first()?;
        if let Some(why) = read::refusal(&whole) {
            return Err(why);
        }
        if whole.get("contents").is_none() {
            return Err(CHANGED.into());
        }
        let mut found = read::page(&whole);
        for _ in 1..page {
            let Some(t) = found.next.take() else {
                return Ok(read::Page::default());
            };
            found = read::page(&rest(t)?);
        }
        Ok(found)
    }

    pub fn suggestions(&self, q: &str) -> Result<Vec<String>, String> {
        let url = format!("{SUGGESTIONS}?client=firefox&ds=yt&hl=en&q={}", encode(q));
        let mut resp = self
            .client
            .get(&url, &[], Some(Duration::from_secs(8)))
            .map_err(not_there)?;
        if resp.status().as_u16() >= 400 {
            return Err("YouTube suggests nothing right now.".into());
        }
        let text = resp.body_mut().read_to_string().map_err(not_there)?;
        let v = serde_json::from_str(&text).map_err(|_| CHANGED.to_string())?;
        Ok(read::suggestions(&v))
    }

    pub fn search(&self, q: &str, extra: &str, cursor: Cursor) -> Result<read::Page, String> {
        let mut with = json!({ "query": q });
        let filters = words::filters(extra);
        if !filters.is_empty() {
            with["params"] = filters.into();
        }
        self.list("search", || self.ask("search", with), cursor)
    }

    pub fn hashtag(&self, tag: &str, cursor: Cursor) -> Result<read::Page, String> {
        let with = json!({ "browseId": "FEhashtag", "params": words::hashtag(tag) });
        self.list("browse", || self.ask("browse", with), cursor)
    }

    fn tab(&self, id: &str, tab: &str) -> Result<Value, String> {
        if !read::is_channel(id) {
            return Err("That isn't a channel.".into());
        }
        let code = TABS.iter().find(|t| t.0 == tab).map_or(TABS[0].1, |t| t.1);
        let v = self.ask("browse", json!({ "browseId": id, "params": code }))?;
        match read::refusal(&v) {
            Some(why) => Err(why),
            None => Ok(v),
        }
    }

    pub fn channel(&self, id: &str) -> Result<Channel, String> {
        // Any tab has what is above the tabs; this is the one that is looked at next.
        read::channel(&self.tab(id, "videos")?).ok_or(CHANGED.into())
    }

    pub fn channel_tab(
        &self,
        id: &str,
        tab: &str,
        sort: &str,
        cursor: Cursor,
    ) -> Result<read::Page, String> {
        if let Cursor::Token(_) = cursor {
            return self.list("browse", || Ok(Value::Null), cursor);
        }
        let v = self.tab(id, tab)?;
        // A channel without such a tab gets another one shown, which isn't what was asked for.
        let channel = read::channel(&v).ok_or(CHANGED)?;
        if !channel.tabs.iter().any(|t| t == tab) {
            return Ok(read::Page::default());
        }
        let order = match sort {
            "popular" => "Popular",
            "oldest" => "Oldest",
            _ => "",
        };
        let mut found = match read::chip(&v, order) {
            Some(token) => read::page(&self.ask("browse", json!({ "continuation": token }))?),
            None => read::page(&v),
        };
        read::sign(&mut found.items, &channel);
        Ok(found)
    }

    pub fn channel_search(&self, id: &str, q: &str, cursor: Cursor) -> Result<read::Page, String> {
        if !read::is_channel(id) {
            return Err("That isn't a channel.".into());
        }
        let with = json!({ "browseId": id, "params": SEARCH_TAB, "query": q });
        self.list("browse", || self.ask("browse", with), cursor)
    }

    pub fn playlist(&self, id: &str) -> Result<Playlist, String> {
        if !read::is_playlist(id) {
            return Err("That isn't a playlist.".into());
        }
        if id.starts_with("RD") {
            // A mix is made around a video, whose name is usually at the end of the mix's own.
            let around = id.get(id.len().saturating_sub(11)..).unwrap_or("");
            let mut with = json!({ "playlistId": id });
            if id.len() > 11 && crate::util::is_id(around) {
                with["videoId"] = around.into();
            }
            let mut p = read::mix(&self.ask("next", with)?).ok_or("This mix isn't there.")?;
            p.id = id.into();
            return Ok(p);
        }
        let v = self.ask("browse", json!({ "browseId": format!("VL{id}") }))?;
        if let Some(why) = read::refusal(&v) {
            return Err(why);
        }
        let mut p = read::playlist(&v).ok_or(CHANGED)?;
        let mut part = read::page(&v);
        let mut known = HashSet::new();
        for _ in 0..PARTS {
            let before = known.len();
            for v in read::videos(std::mem::take(&mut part.items)) {
                if known.insert(v.id.clone()) {
                    p.videos.push(v);
                }
            }
            let Some(token) = part.next.take().filter(|_| known.len() > before) else {
                break;
            };
            // What is here already is worth showing when a later part doesn't come.
            match self.ask("browse", json!({ "continuation": token })) {
                Ok(v) => part = read::page(&v),
                Err(_) => break,
            }
        }
        p.id = id.into();
        p.count = p.count.max(p.videos.len() as i64);
        if let Some(first) = p.videos.first() {
            p.thumb = thumb_url(PICTURES, &first.id);
        }
        Ok(p)
    }

    /// Title, channel, description and related videos; not how to play it.
    pub fn around(&self, id: &str) -> Result<Details, String> {
        let v = self.ask("next", json!({ "videoId": id }))?;
        if v.get("contents").is_none() {
            return Err(CHANGED.into());
        }
        Ok(read::around(&v, id))
    }

    pub fn comments(
        &self,
        id: &str,
        newest: bool,
        token: Option<&str>,
    ) -> Result<CommentPage, String> {
        let token = token.map_or_else(|| words::comments_of(id, newest), String::from);
        let v = self.ask("next", json!({ "continuation": token }))?;
        Ok(read::comments(&v))
    }

    /// The next part of a livestream's chat. Without `token` it begins now.
    pub fn chat(&self, id: &str, token: Option<&str>) -> Result<Value, String> {
        let start = match token {
            Some(t) => t.to_string(),
            None => read::chat_start(&self.ask("next", json!({ "videoId": id }))?)
                .ok_or("This livestream's chat was not found.")?,
        };
        let v = self.ask("live_chat/get_live_chat", json!({ "continuation": start }))?;
        read::chat(&v).ok_or("This livestream's chat was not found.".into())
    }

    /// "/@name" → the channel's ID.
    pub fn resolve_channel(&self, url: &str) -> Result<String, String> {
        let path = match split_url(url) {
            Some((_, path)) => path.to_string(),
            None => format!("/{}", url.trim_start_matches('/')),
        };
        let with = json!({ "url": format!("https://www.youtube.com{path}") });
        let v = self.ask("navigation/resolve_url", with)?;
        let id = st(&v["endpoint"]["browseEndpoint"], "browseId");
        read::is_channel(&id)
            .then_some(id)
            .ok_or("That channel wasn't found.".into())
    }
}

/// A rule or a proxy says itself what is wrong; anything else means there is no way to YouTube.
fn not_there(why: impl ToString) -> String {
    let why = why.to_string();
    if why.contains("Privacy settings") || why.contains("proxy") {
        return why;
    }
    "YouTube can't be reached. Is this computer online, and does the proxy work if one is set?"
        .into()
}

/// Puts together what stands around a video and how it is played. Without the second it can still
/// be read about, and says why it doesn't play.
pub(super) fn together(
    around: Result<Details, String>,
    how: Result<Details, String>,
) -> Result<Details, String> {
    match (around, how) {
        (Ok(a), Ok(mut d)) => {
            let (v, from) = (&mut d.video, a.video);
            (v.avatar, v.verified) = (from.avatar, from.verified || v.verified);
            if v.live && !from.title.is_empty() {
                // yt-dlp puts the date and time behind the title of a livestream.
                v.title = from.title.clone();
            }
            for (mine, other) in [
                (&mut v.title, from.title),
                (&mut v.author, from.author),
                (&mut v.author_id, from.author_id),
                (&mut d.desc, a.desc),
            ] {
                if mine.is_empty() {
                    *mine = other;
                }
            }
            if d.sub_text.is_empty() {
                d.sub_text = a.sub_text;
            }
            d.related = a.related;
            Ok(d)
        }
        (Err(_), Ok(d)) => Ok(d),
        (Ok(mut a), Err(why)) if !a.video.title.is_empty() => {
            a.problem = Some(why);
            Ok(a)
        }
        (_, Err(why)) => Err(why),
    }
}

/// Where a picture is at YouTube, also one that was saved with the address of a server. Nobody
/// else is asked for pictures: an imported file can name any address.
pub(super) fn picture(url: &str) -> Option<String> {
    let (host, path) = match url.strip_prefix('/') {
        Some(rest) if !rest.starts_with('/') => ("", url),
        _ => split_url(url)?,
    };
    let host = host.to_ascii_lowercase();
    let one_of = |d: &str| {
        host.strip_suffix(d)
            .is_some_and(|h| h.is_empty() || h.ends_with('.'))
    };
    let out = if ["ytimg.com", "ggpht.com", "googleusercontent.com"]
        .iter()
        .any(|d| one_of(d))
    {
        format!("https://{host}{path}")
    } else if let Some(face) = path.strip_prefix("/ggpht/") {
        format!("https://yt3.ggpht.com/{face}")
    } else if ["/vi/", "/sb/", "/s_p/", "/pl_c/"]
        .iter()
        .any(|p| path.starts_with(p))
    {
        format!("{PICTURES}{path}")
    } else {
        return None;
    };
    is_http_url(&out).then_some(out)
}
