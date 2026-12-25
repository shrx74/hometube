//! Reads what somebody brings along from elsewhere: FreeTube's own files and exports, Google
//! Takeout, NewPipe, Invidious and OPML. What a file is, its content says, because Takeout's names
//! and headings are translated. Then it is added to the library; nothing in there is replaced.

use crate::api::Video;
use crate::import::{parse_subscriptions, split_csv_row, sub_from_object};
use crate::store::{Data, List, Profile, Seen, Sub};
use crate::util::{is_id, parse_link, Link};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A watch history of many years has some tens of megabytes.
const BIGGEST: u64 = 300 << 20;
const MOST_FILES: usize = 5_000;
const DEEPEST: usize = 6;

/// A set of channels: FreeTube calls it a profile, HomeTube a group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub name: String,
    pub channels: Vec<String>,
}

/// What was found in the files.
#[derive(Clone, Debug, Default)]
pub struct Brought {
    pub subs: Vec<Sub>,
    pub groups: Vec<Group>,
    pub lists: Vec<List>,
    pub later: Vec<Video>,
    /// The newest first, each video once.
    pub history: Vec<Seen>,
    /// Entries that looked right but couldn't be read.
    pub unread: usize,
    /// What the person should know about the files.
    pub notes: Vec<String>,
}

/// What of it to take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picks {
    pub channels: bool,
    pub groups: bool,
    pub lists: bool,
    pub history: bool,
}

impl Default for Picks {
    fn default() -> Self {
        Self {
            channels: true,
            groups: true,
            lists: true,
            history: true,
        }
    }
}

/// How much was new.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Added {
    pub channels: usize,
    pub groups: usize,
    /// Playlists that weren't here.
    pub lists: usize,
    /// Videos in playlists and in Watch later.
    pub saved: usize,
    pub history: usize,
}

impl Added {
    /// "12 channels, 3 playlists", or nothing when all of it was here.
    pub fn words(&self) -> String {
        use crate::util::count;
        let parts = [
            (self.channels, "channel"),
            (self.groups, "group"),
            (self.lists, "playlist"),
            (self.saved, "saved video"),
            (self.history, "watched video"),
        ];
        let some = parts.iter().filter(|(n, _)| *n > 0);
        some.map(|(n, what)| count(*n, what))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn st<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("").trim()
}

/// A number, also one that was written as text.
fn num(v: &Value) -> f64 {
    let n = v.as_f64().or_else(|| v.as_str()?.trim().parse().ok());
    n.filter(|n| n.is_finite()).unwrap_or(0.0).max(0.0)
}

/// Seconds since 1970, from seconds or thousandths.
fn moment(v: &Value) -> i64 {
    let n = num(v);
    (if n > 1e11 { n / 1000.0 } else { n }) as i64
}

fn is_channel(id: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    id.len() == 24 && id.starts_with("UC") && id.bytes().all(plain)
}

/// A video the way FreeTube writes it down.
fn video(v: &Value) -> Option<Video> {
    let id = v.as_str().unwrap_or_else(|| st(v, "videoId"));
    is_id(id).then(|| Video {
        id: id.into(),
        title: st(v, "title").into(),
        author: st(v, "author").into(),
        author_id: Some(st(v, "authorId"))
            .filter(|c| is_channel(c))
            .unwrap_or("")
            .into(),
        length: num(&v["lengthSeconds"]) as i64,
        published: moment(&v["published"]),
        ..Default::default()
    })
}

impl Brought {
    pub fn is_empty(&self) -> bool {
        self.subs.is_empty()
            && self.groups.is_empty()
            && self.lists.is_empty()
            && self.later.is_empty()
            && self.history.is_empty()
    }

    fn note(&mut self, s: &str) {
        if !self.notes.iter().any(|n| n == s) {
            self.notes.push(s.into());
        }
    }

    fn add_sub(&mut self, s: Sub) {
        if is_channel(&s.id) && !self.subs.iter().any(|h| h.id == s.id) {
            self.subs.push(s);
        }
    }

    fn add_group(&mut self, name: &str, channels: Vec<String>) {
        match self.groups.iter_mut().find(|g| same(&g.name, name)) {
            Some(g) => {
                for c in channels {
                    if !g.channels.contains(&c) {
                        g.channels.push(c);
                    }
                }
            }
            None => self.groups.push(Group {
                name: name.into(),
                channels,
            }),
        }
    }

    fn add_list(&mut self, name: &str, videos: Vec<Video>) {
        if videos.is_empty() {
            return;
        }
        let name = Some(name.trim()).filter(|n| !n.is_empty());
        self.lists.push(List {
            id: String::new(),
            name: name.unwrap_or("Playlist").into(),
            videos,
        });
    }

    /// Reads one file. False when nothing in it is known.
    pub fn read(&mut self, name: &str, text: &str) -> bool {
        let text = text.trim_start_matches('\u{feff}').trim();
        let found = match text.bytes().next() {
            Some(b'{' | b'[') => self.read_json(text),
            Some(b'<') => false,
            Some(_) => self.read_csv(name, text),
            None => return false,
        };
        if found {
            return true;
        }
        // Everything that only has channels in it.
        let subs = parse_subscriptions(text).unwrap_or_default();
        let known = subs.iter().any(|s| is_channel(&s.id));
        // Takeout also has a table about the person's own channel, which nobody follows.
        if !text.starts_with(['{', '[', '<']) && !text.contains("/channel/") {
            return false;
        }
        for s in subs {
            self.add_sub(s);
        }
        known
    }

    fn read_json(&mut self, text: &str) -> bool {
        if let Ok(v) = serde_json::from_str::<Value>(text) {
            return match &v {
                Value::Array(all) if all.iter().any(|v| v["titleUrl"].is_string()) => {
                    self.read_watched(all)
                }
                Value::Array(all) => self.read_docs(all.iter()),
                one => self.read_docs(std::iter::once(one)),
            };
        }
        // FreeTube only ever writes at the end of its files: a later line about the same thing
        // counts instead of the one before, and one says that something was deleted.
        let mut docs: Vec<(String, Value)> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                self.unread += 1;
                continue;
            };
            let id = st(&v, "_id").to_string();
            let gone = v["$$deleted"].as_bool() == Some(true);
            match at.get(&id).filter(|_| !id.is_empty()) {
                Some(&i) => docs[i].1 = if gone { Value::Null } else { v },
                None if gone => {}
                None => {
                    at.insert(id.clone(), docs.len());
                    docs.push((id, v));
                }
            }
        }
        self.read_docs(docs.iter().map(|(_, v)| v))
    }

    /// Profiles, playlists and watched videos of FreeTube, and playlists of HomeTube and Invidious.
    fn read_docs<'a>(&mut self, docs: impl Iterator<Item = &'a Value>) -> bool {
        let mut found = false;
        for d in docs {
            if let Some(videos) = d["videos"].as_array() {
                let name = [st(d, "playlistName"), st(d, "name"), st(d, "title")];
                let name = name.into_iter().find(|n| !n.is_empty()).unwrap_or("");
                self.read_list(st(d, "_id"), name, videos);
                found = true;
            } else if is_id(st(d, "videoId")) && !d["timeWatched"].is_null() {
                if let Some(video) = video(d) {
                    let (pos, long) = (num(&d["watchProgress"]), video.length as f64);
                    self.history.push(Seen {
                        at: moment(&d["timeWatched"]),
                        pos,
                        watched: long > 0.0 && pos >= long * 0.9,
                        video,
                    });
                }
                found = true;
            } else if let (Some(subs), name) = (d["subscriptions"].as_array(), st(d, "name")) {
                let subs = subs.iter().filter_map(|s| sub_from_object(s.as_object()?));
                let subs: Vec<Sub> = subs.filter(|s| is_channel(&s.id)).collect();
                // The one with everything in it, which can't be deleted there.
                let all = st(d, "_id") == "allChannels" || name.is_empty();
                if !all && !subs.is_empty() {
                    self.add_group(name, subs.iter().map(|s| s.id.clone()).collect());
                }
                found |= !subs.is_empty();
                subs.into_iter().for_each(|s| self.add_sub(s));
            }
            if d["watch_history"].as_array().is_some_and(|h| !h.is_empty()) {
                self.note("Invidious doesn't write down when videos were watched, so its history can't come along.");
            }
            // Beside the channels, in one file.
            for l in d["playlists"].as_array().into_iter().flatten() {
                if let Some(videos) = l["videos"].as_array() {
                    let name = [st(l, "playlistName"), st(l, "name"), st(l, "title")];
                    let name = name.into_iter().find(|n| !n.is_empty()).unwrap_or("");
                    self.read_list("", name, videos);
                    // Only the channels in there are still to be read.
                    found |= d["subscriptions"].is_null();
                }
            }
        }
        found
    }

    fn read_list(&mut self, id: &str, name: &str, videos: &[Value]) {
        let own = |v: &Value| -> Option<Video> {
            // HomeTube's own export has everything about a video.
            let v: Video = serde_json::from_value(v.clone()).ok()?;
            is_id(&v.id).then_some(v)
        };
        let mut seen = HashSet::new();
        let all = videos.iter().filter_map(|v| {
            let read = video(v).or_else(|| own(v));
            self.unread += usize::from(read.is_none());
            read
        });
        let all: Vec<Video> = all.filter(|v| seen.insert(v.id.clone())).collect();
        if id == "watchLater" {
            self.add_later(all);
        } else {
            self.add_list(name, all);
        }
    }

    fn add_later(&mut self, videos: Vec<Video>) {
        for v in videos {
            if !self.later.iter().any(|l| l.id == v.id) {
                self.later.push(v);
            }
        }
    }

    /// Takeout's watch-history.json. It says "Watched …" in the person's language, so what all
    /// titles begin or end with isn't a part of them.
    fn read_watched(&mut self, all: &[Value]) -> bool {
        let entry = |v: &Value| {
            // Advertisements are in there too.
            let ad = v["details"].as_array().is_some_and(|d| !d.is_empty());
            match parse_link(st(v, "titleUrl")) {
                Some(Link::Video(id, _)) if !ad => {
                    Some((id, crate::rss::parse_rfc3339(st(v, "time"))?))
                }
                _ => None,
            }
        };
        let some: Vec<(&Value, (String, i64))> =
            all.iter().filter_map(|v| Some((v, entry(v)?))).collect();
        let titles: Vec<&str> = some.iter().map(|(v, _)| st(v, "title")).collect();
        let (front, back) = around_titles(&titles);
        for (v, (id, at)) in &some {
            let title = st(v, "title");
            let title = title.strip_prefix(front).unwrap_or(title);
            let title = title.strip_suffix(back).unwrap_or(title).trim();
            if title.is_empty() || title.contains("://") {
                // It is gone or private, and only its address is left.
                continue;
            }
            let by = &v["subtitles"][0];
            let channel = crate::import::extract_channel_id(st(by, "url"));
            self.history.push(Seen {
                video: Video {
                    id: id.clone(),
                    title: title.into(),
                    author: st(by, "name").into(),
                    author_id: channel.filter(|c| is_channel(c)).unwrap_or_default(),
                    ..Default::default()
                },
                at: *at,
                pos: 0.0,
                watched: true,
            });
        }
        true
    }

    /// Takeout has a table for each playlist, named after it: the ids of the videos and when each
    /// was added.
    fn read_csv(&mut self, name: &str, text: &str) -> bool {
        let videos: Vec<Video> = text
            .lines()
            .map(split_csv_row)
            .filter(|c| c.len() == 2 && is_id(c[0].trim()))
            .filter(|c| crate::rss::parse_rfc3339(c[1].trim()).is_some())
            .map(|c| Video {
                id: c[0].trim().into(),
                ..Default::default()
            })
            .collect();
        if videos.is_empty() {
            return false;
        }
        let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
        // "Cooking-videos.csv", where the last word is translated.
        let title = stem.rsplit_once('-').map_or(stem, |(t, _)| t).trim();
        if title.eq_ignore_ascii_case("watch later") {
            self.add_later(videos);
        } else {
            self.add_list(title, videos);
        }
        true
    }

    /// Everything was read: the newest first, and each video once.
    fn finish(&mut self) {
        self.history.sort_by_key(|h| std::cmp::Reverse(h.at));
        let mut seen = HashSet::new();
        self.history.retain(|h| seen.insert(h.video.id.clone()));
    }

    /// Adds what was picked to `data`. What is there already stays the way it is.
    pub fn merge(&self, picks: Picks, into: Option<&str>, data: &mut Data) -> Added {
        let mut added = Added::default();
        if picks.channels {
            let have: HashSet<String> = data.subs.iter().map(|s| s.id.clone()).collect();
            let new = self.subs.iter().filter(|s| !have.contains(&s.id));
            let before = data.subs.len();
            data.subs.extend(new.cloned());
            added.channels = data.subs.len() - before;
            data.subs.sort_by_key(|s| s.name.to_lowercase());
            let mut groups: Vec<Group> = Vec::new();
            if picks.groups {
                groups.extend(self.groups.iter().cloned());
            }
            if let Some(name) = into {
                groups.push(Group {
                    name: name.into(),
                    channels: self.subs.iter().map(|s| s.id.clone()).collect(),
                });
            }
            for g in groups {
                added.groups += usize::from(add_group(data, g));
            }
        }
        if picks.lists {
            // The first one ends up on top.
            for l in self.lists.iter().rev() {
                let new = match data.lists.iter_mut().find(|h| same(&h.name, &l.name)) {
                    Some(have) => add_videos(&mut have.videos, &l.videos),
                    None => {
                        let id = free_id("L", |id| data.lists.iter().any(|l| l.id == id));
                        data.lists.insert(0, List { id, ..l.clone() });
                        added.lists += 1;
                        l.videos.len()
                    }
                };
                added.saved += new;
            }
            added.saved += add_videos(&mut data.later, &self.later);
        }
        if picks.history {
            let mut all: Vec<Seen> = data.history.to_vec();
            let new = self.history.iter();
            let new = new.filter(|h| data.history.find(&h.video.id).is_none());
            all.extend(new.cloned());
            added.history = all.len() - data.history.len();
            all.sort_by_key(|h| std::cmp::Reverse(h.at));
            data.history = all.into();
        }
        added
    }
}

fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Puts what is new at the end. Returns how many that were.
fn add_videos(to: &mut Vec<Video>, from: &[Video]) -> usize {
    let mut have: HashSet<String> = to.iter().map(|v| v.id.clone()).collect();
    let before = to.len();
    to.extend(from.iter().filter(|v| have.insert(v.id.clone())).cloned());
    to.len() - before
}

/// True when the group is new.
fn add_group(data: &mut Data, g: Group) -> bool {
    if let Some(have) = data.profiles.iter_mut().find(|p| same(&p.name, &g.name)) {
        for c in g.channels {
            if !have.channels.contains(&c) {
                have.channels.push(c);
            }
        }
        return false;
    }
    let id = free_id("P", |id| data.profiles.iter().any(|p| p.id == id));
    data.profiles.push(Profile {
        id,
        name: g.name.trim().into(),
        color_idx: data.profiles.len(),
        channels: g.channels,
    });
    true
}

/// Several can be made within the same moment.
fn free_id(kind: &str, taken: impl Fn(&str) -> bool) -> String {
    (crate::util::now_ms()..)
        .map(|n| format!("{kind}{n:x}"))
        .find(|id| !taken(id))
        .unwrap_or_default()
}

/// What all titles begin with, and what they end with. Only with enough of them can that be known.
fn around_titles<'a>(titles: &[&'a str]) -> (&'a str, &'a str) {
    const ENGLISH: &str = "Watched ";
    let first = titles.first().copied().unwrap_or("");
    let different: HashSet<&&str> = titles.iter().collect();
    if different.len() < 5 {
        return (
            first
                .get(..ENGLISH.len())
                .filter(|f| *f == ENGLISH)
                .unwrap_or(""),
            "",
        );
    }
    let (mut front, mut back) = (first, first);
    for t in titles {
        let n = front.chars().zip(t.chars()).take_while(|(a, b)| a == b);
        let n: usize = n.map(|(a, _)| a.len_utf8()).sum();
        front = &front[..n];
        let n = back
            .chars()
            .rev()
            .zip(t.chars().rev())
            .take_while(|(a, b)| a == b);
        let n: usize = n.map(|(a, _)| a.len_utf8()).sum();
        back = &back[back.len() - n..];
    }
    // Whole words only: "Watched T" may be how all of them go on.
    let front = &front[..front.rfind(char::is_whitespace).map_or(0, |i| i + 1)];
    let back = &back[back.find(char::is_whitespace).unwrap_or(back.len())..];
    (front, back)
}

/// Where FreeTube keeps its things on this computer, if it is here.
pub fn freetube() -> Option<PathBuf> {
    let env = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let home = env("HOME");
    let under = |p: &str| home.as_ref().map(|h| h.join(p));
    [
        env("XDG_CONFIG_HOME").map(|d| d.join("FreeTube")),
        under(".config/FreeTube"),
        under(".var/app/io.freetubeapp.FreeTube/config/FreeTube"),
        under("Library/Application Support/FreeTube"),
        env("APPDATA").map(|d| d.join("FreeTube")),
    ]
    .into_iter()
    .flatten()
    .find(|d| d.join("profiles.db").is_file())
}

const FREETUBE: [&str; 3] = ["profiles.db", "playlists.db", "history.db"];

/// Reads FreeTube's own files. They are only looked at, never changed.
pub fn read_freetube(dir: &Path) -> Result<Brought, String> {
    let files = FREETUBE.iter().map(|n| dir.join(n)).filter(|p| p.is_file());
    read_files(files.collect())
}

/// Reads these files, and what is in these folders.
pub fn read_files(picked: Vec<PathBuf>) -> Result<Brought, String> {
    let mut files = Vec::new();
    let alone = picked.len() == 1 && picked[0].is_file();
    for p in picked {
        if p.is_dir() {
            look_into(&p, DEEPEST, &mut files);
        } else {
            files.push(p);
        }
    }
    let mut all = Brought::default();
    for f in &files {
        let name = f.file_name().unwrap_or_default().to_string_lossy();
        match read_file(f) {
            Ok(text) if is_backup(&text) => {
                all.note("One file is a whole HomeTube backup. Use Restore for it.");
            }
            Ok(text) if text.trim_start().to_lowercase().starts_with("<html") => {
                all.note("Google wrote the history as a web page, which can't be read. Ask Google again and choose JSON for the history.");
            }
            Ok(text) => {
                all.read(&name, &text);
            }
            Err(e) => all.note(&e),
        }
    }
    all.finish();
    if !all.is_empty() {
        return Ok(all);
    }
    Err(match (all.notes.is_empty(), alone) {
        (false, _) => all.notes.join(" "),
        (true, true) => "Nothing that HomeTube knows was found in that file.".into(),
        (true, false) => "Nothing that HomeTube knows was found there.".into(),
    })
}

fn is_backup(text: &str) -> bool {
    text.get(..text.len().min(200))
        .is_some_and(|t| t.contains("\"hometube_backup\""))
}

fn read_file(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map(|m| m.len());
    if size.is_ok_and(|s| s > BIGGEST) {
        return Err("That file is too big to be one of these.".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("That file couldn't be read: {e}"))?;
    if bytes.starts_with(b"PK\x03\x04") {
        return Err(
            "Unpack the ZIP file first, then choose the folder that came out of it.".into(),
        );
    }
    String::from_utf8(bytes).map_err(|_| "That file isn't text.".into())
}

/// Files that can be one of these, in this folder and those in it. Links aren't followed.
fn look_into(dir: &Path, deep: usize, out: &mut Vec<PathBuf>) {
    let mut all: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    all.sort_by_key(|e| e.file_name());
    for e in all {
        let Ok(kind) = e.file_type() else { continue };
        let path = e.path();
        if kind.is_dir() && deep > 0 {
            look_into(&path, deep - 1, out);
        } else if kind.is_file() && out.len() < MOST_FILES {
            let end = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ["csv", "json", "opml", "xml", "db", "html"].contains(&&*end.to_lowercase()) {
                out.push(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "UCaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "UCbbbbbbbbbbbbbbbbbbbbbb";

    /// A folder with these files, read and removed again.
    fn folder(name: &str, files: &[(&str, &str)]) -> Result<Brought, String> {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("hometube-bring-{name}-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let all = read_files(vec![dir.clone()]);
        std::fs::remove_dir_all(dir).unwrap();
        all
    }

    fn names(all: &[Video]) -> Vec<&str> {
        all.iter().map(|v| v.id.as_str()).collect()
    }

    fn freetube_files() -> [(&'static str, String); 3] {
        let sub =
            |id: &str, name: &str| format!(r#"{{"id":"{id}","name":"{name}","thumbnail":null}}"#);
        let (a, b) = (sub(A, "Alpha"), sub(B, "Beta"));
        let v = |id: &str, title: &str| {
            format!(
                r#"{{"videoId":"{id}","title":"{title}","author":"Alpha","authorId":"{A}","lengthSeconds":100,"published":1700000000000,"timeAdded":1,"type":"video"}}"#
            )
        };
        let seen = |id: &str, at: u64, pos: f64| {
            format!(
                r#"{{"videoId":"{id}","title":"T {id}","author":"Alpha","authorId":"{A}","lengthSeconds":100,"watchProgress":{pos},"timeWatched":{at},"type":"video","_id":"{id}"}}"#
            )
        };
        [
            // Written at the end again and again: only the last line about a thing counts.
            ("profiles.db", format!(
                "{{\"_id\":\"allChannels\",\"name\":\"All Channels\",\"subscriptions\":[{a}]}}\n\
                 {{\"_id\":\"1\",\"name\":\"Old name\",\"subscriptions\":[]}}\n\
                 {{\"_id\":\"2\",\"name\":\"Gone\",\"subscriptions\":[{a}]}}\n\
                 {{\"$$deleted\":true,\"_id\":\"2\"}}\n\
                 {{\"_id\":\"1\",\"name\":\"Tech\",\"subscriptions\":[{b}]}}\n\
                 {{\"_id\":\"allChannels\",\"name\":\"All Channels\",\"subscriptions\":[{a},{b}]}}\n"
            )),
            ("playlists.db", format!(
                "{{\"_id\":\"watchLater\",\"playlistName\":\"Watch Later\",\"videos\":[{}]}}\n\
                 {{\"_id\":\"favorites\",\"playlistName\":\"Favorites\",\"videos\":[]}}\n\
                 {{\"_id\":\"x\",\"playlistName\":\"Cooking\",\"videos\":[{},{},{},7]}}\n",
                v("aaaaaaaaaaa", "Later"), v("bbbbbbbbbbb", "Soup"), v("ccccccccccc", "Bread"), v("bbbbbbbbbbb", "Soup")
            )),
            ("history.db", format!(
                "{}\n{}\n{}\nbroken\n",
                seen("aaaaaaaaaaa", 1_700_000_001_000, 30.5), seen("bbbbbbbbbbb", 1_700_000_900_000, 96.0), seen("aaaaaaaaaaa", 1_700_000_500_000, 40.0)
            )),
        ]
    }

    fn from_freetube() -> Brought {
        let files = freetube_files();
        folder("freetube", &files.each_ref().map(|(n, t)| (*n, t.as_str()))).unwrap()
    }

    #[test]
    fn everything_from_freetube_arrives() {
        let all = from_freetube();
        assert_eq!(
            all.subs.iter().map(|s| &*s.name).collect::<Vec<_>>(),
            ["Alpha", "Beta"]
        );
        let tech = Group {
            name: "Tech".into(),
            channels: vec![B.into()],
        };
        assert_eq!(
            all.groups,
            [tech],
            "neither the deleted one nor the one with all channels"
        );
        assert_eq!(names(&all.later), ["aaaaaaaaaaa"]);
        assert_eq!(
            (all.lists.len(), all.lists[0].name.as_str()),
            (1, "Cooking")
        );
        assert_eq!(names(&all.lists[0].videos), ["bbbbbbbbbbb", "ccccccccccc"]);
        let (v, seen) = (&all.lists[0].videos[0], &all.history);
        assert_eq!(
            (v.title.as_str(), v.length, v.published),
            ("Soup", 100, 1_700_000_000)
        );
        assert_eq!(
            (seen.len(), seen[0].video.id.as_str(), seen[0].watched),
            (2, "bbbbbbbbbbb", true)
        );
        assert_eq!(
            (seen[1].at, seen[1].pos, seen[1].watched),
            (1_700_000_500, 40.0, false)
        );
        assert_eq!(all.unread, 2, "the seven and the broken line");
    }

    #[test]
    fn everything_from_google_arrives() {
        // As it comes in German, where the names of files, headings and titles are translated.
        let watched = |id: &str, title: &str, at: &str, more: &str| {
            format!(
                r#"{{"header":"YouTube","title":"{title} angesehen","titleUrl":"https://www.youtube.com/watch?v={id}","subtitles":[{{"name":"Alpha","url":"https://www.youtube.com/channel/{A}"}}],"time":"{at}"{more}}}"#
            )
        };
        let ad = r#","details":[{"name":"From Google Ads"}]"#;
        let history = [
            watched("aaaaaaaaaaa", "Eins", "2024-05-01T10:00:00.123Z", ""),
            watched("bbbbbbbbbbb", "Zwei", "2024-05-03T10:00:00Z", ""),
            watched("ccccccccccc", "Drei", "2024-05-02T10:00:00Z", ""),
            watched("ddddddddddd", "Vier", "2024-04-02T10:00:00Z", ""),
            watched("eeeeeeeeeee", "Kauf mich", "2024-04-02T10:00:00Z", ad),
            watched("fffffffffff", "https://www.youtube.com/watch?v=fffffffffff", "2024-04-02T10:00:00Z", ""),
            r#"{"header":"YouTube","title":"Beitrag angesehen","titleUrl":"https://www.youtube.com/post/x","time":"2024-04-02T10:00:00Z"}"#.into(),
        ];
        let all = folder("takeout", &[
            ("Takeout/YouTube/abos/Abos.csv", &format!("Kanal-ID,Kanal-URL,Kanaltitel\n{A},http://www.youtube.com/channel/{A},\"Alpha, die Erste\"\n")),
            ("Takeout/YouTube/kanäle/Kanal.csv", &format!("Kanal-ID,Land,Titel\n{B},DE,Ich selbst\n")),
            ("Takeout/YouTube/playlists/Playlists.csv", "Playlist-ID,Titel\nPLabcdefghijk,Kochen und Backen\n"),
            ("Takeout/YouTube/playlists/Kochen und Backen-Videos.csv", "Video-ID,Zeitstempel\naaaaaaaaaaa,2024-05-01T10:00:00+00:00\nbbbbbbbbbbb,2024-05-01T10:00:00+00:00\n"),
            ("Takeout/YouTube/playlists/Watch later-videos.csv", "Video ID,Playlist Video Creation Timestamp\nccccccccccc,2024-05-01T10:00:00+00:00\n"),
            ("Takeout/YouTube/videos/Videos.csv", "Video-ID,Dauer,Titel\nggggggggggg,100,Mein Video\n"),
            ("Takeout/YouTube/verlauf/Wiedergabeverlauf.json", &format!("[{}]", history.join(","))),
            ("Takeout/YouTube/verlauf/Suchverlauf.html", "<html><body>x</body></html>"),
        ]).unwrap();
        assert_eq!(
            all.subs.len(),
            1,
            "not the person's own channel: {:?}",
            all.subs
        );
        assert_eq!(all.subs[0].name, "Alpha, die Erste");
        assert_eq!(
            (all.lists.len(), all.lists[0].name.as_str()),
            (1, "Kochen und Backen")
        );
        assert_eq!(names(&all.lists[0].videos), ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
        assert_eq!(names(&all.later), ["ccccccccccc"]);
        let seen: Vec<(&str, &str)> = all
            .history
            .iter()
            .map(|h| (&*h.video.title, &*h.video.author_id))
            .collect();
        assert_eq!(seen, [("Zwei", A), ("Drei", A), ("Eins", A), ("Vier", A)]);
        assert_eq!(all.history[2].at, 1_714_557_600);
        assert!(all.notes[0].contains("JSON"), "{:?}", all.notes);
    }

    #[test]
    fn words_around_titles_are_found_in_any_language() {
        let of = |t: &[&str]| -> (String, String) {
            let (a, b) = around_titles(t);
            (a.into(), b.into())
        };
        let own = |a: &str, b: &str| (a.to_string(), b.to_string());
        let en = [
            "Watched The A",
            "Watched The B",
            "Watched The C",
            "Watched Tea",
            "Watched Toast",
        ];
        assert_eq!(of(&en), own("Watched ", ""));
        let fr = [
            "Vous avez regardé Un",
            "Vous avez regardé Deux",
            "Vous avez regardé Trois",
            "Vous avez regardé Où",
            "Vous avez regardé Oh",
        ];
        assert_eq!(of(&fr), own("Vous avez regardé ", ""));
        // Too few to know, but English is known.
        assert_eq!(of(&en[..2]), own("Watched ", ""));
        assert_eq!(of(&["Über A", "Über B"]), own("", ""));
        assert_eq!(of(&["A", "B", "C", "D", "E"]), own("", ""));
        assert_eq!(of(&[]), own("", ""));
    }

    #[test]
    fn bringing_things_twice_adds_nothing_the_second_time() {
        let mut data = Data::default();
        let mine = |id: &str, title: &str| Video {
            id: id.into(),
            title: title.into(),
            ..Default::default()
        };
        data.lists.push(List {
            id: "L1".into(),
            name: "cooking".into(),
            videos: vec![mine("ccccccccccc", "My bread")],
        });
        data.history = vec![Seen {
            video: mine("bbbbbbbbbbb", "Mine"),
            at: 5,
            pos: 1.0,
            watched: false,
        }]
        .into();
        let all = from_freetube();
        let added = all.merge(Picks::default(), None, &mut data);
        assert_eq!(
            added,
            Added {
                channels: 2,
                groups: 1,
                lists: 0,
                saved: 2,
                history: 1
            }
        );
        assert_eq!(
            added.words(),
            "2 channels, 1 group, 2 saved videos, 1 watched video"
        );
        assert_eq!(data.lists.len(), 1, "both are called Cooking");
        assert_eq!(
            data.lists[0].videos[0].title, "My bread",
            "what was here stays"
        );
        let seen: Vec<(&str, i64)> = data.history.iter().map(|h| (&*h.video.id, h.at)).collect();
        assert_eq!(seen, [("aaaaaaaaaaa", 1_700_000_500), ("bbbbbbbbbbb", 5)]);
        assert_eq!(data.profiles[0].channels, [B]);
        assert!(data.stats.is_empty(), "nobody watched these here");

        let before = serde_json::to_string(&data).unwrap();
        assert_eq!(
            all.merge(Picks::default(), None, &mut data),
            Added::default()
        );
        assert_eq!(serde_json::to_string(&data).unwrap(), before);
    }

    #[test]
    fn only_what_is_picked_comes_along() {
        let all = from_freetube();
        let none = Picks {
            channels: false,
            groups: true,
            lists: false,
            history: false,
        };
        let mut data = Data::default();
        assert_eq!(all.merge(none, None, &mut data), Added::default());
        assert!(data.subs.is_empty() && data.profiles.is_empty());
        let subs = Picks {
            channels: true,
            groups: false,
            ..none
        };
        assert_eq!(all.merge(subs, Some("From FreeTube"), &mut data).groups, 1);
        assert_eq!(
            (data.profiles.len(), data.profiles[0].channels.len()),
            (1, 2)
        );
        // Several made at once are still told apart.
        let mut data = Data::default();
        let mut all = Brought::default();
        for n in 0..20 {
            all.add_list(
                &format!("List {n}"),
                vec![Video {
                    id: "aaaaaaaaaaa".into(),
                    ..Default::default()
                }],
            );
        }
        all.merge(Picks::default(), None, &mut data);
        let ids: HashSet<&str> = data.lists.iter().map(|l| l.id.as_str()).collect();
        assert_eq!((ids.len(), data.lists[0].name.as_str()), (20, "List 0"));
    }

    #[test]
    fn other_apps_and_own_exports_are_known_too() {
        let read = |text: &str| {
            let mut all = Brought::default();
            assert!(all.read("x.json", text), "{text}");
            all
        };
        let all = read(&format!(
            r#"{{"subscriptions":["{A}","{B}"],"watch_history":["aaaaaaaaaaa"],"playlists":[{{"title":"Mine","privacy":"Private","videos":["aaaaaaaaaaa","bbbbbbbbbbb"]}}]}}"#
        ));
        assert_eq!((all.subs.len(), all.groups.len()), (2, 0));
        assert_eq!(
            (all.lists[0].name.as_str(), all.lists[0].videos.len()),
            ("Mine", 2)
        );
        assert!(all.notes[0].contains("Invidious"));
        let all = read(&format!(
            r#"{{"app_version":"0.27","subscriptions":[{{"service_id":0,"url":"https://www.youtube.com/channel/{A}","name":"Alpha"}}]}}"#
        ));
        assert_eq!((all.subs[0].name.as_str(), all.groups.len()), ("Alpha", 0));

        let v = Video {
            id: "aaaaaaaaaaa".into(),
            title: "One".into(),
            views: Some(5),
            ..Default::default()
        };
        let list = List {
            id: "L1".into(),
            name: "Own".into(),
            videos: vec![v.clone()],
        };
        let all = read(&crate::import::export_playlists_json(&[list]).unwrap());
        assert_eq!(
            (all.lists[0].name.as_str(), &all.lists[0].videos[0]),
            ("Own", &v)
        );
        let opml = crate::import::export_opml(&[Sub {
            id: A.into(),
            name: "Alpha".into(),
            ..Default::default()
        }]);
        let mut all = Brought::default();
        assert!(all.read("x.opml", &opml) && all.subs.len() == 1);
    }

    #[test]
    fn files_that_are_something_else_say_so() {
        for (text, why) in [
            ("PK\u{3}\u{4}zip", "Unpack"),
            ("<html><body>History</body></html>", "JSON"),
            ("{\"hometube_backup\":1,\"subs\":[]}", "Restore"),
            ("some words\nand more", "Nothing"),
            ("{\"a\":1}", "Nothing"),
            ("", "Nothing"),
        ] {
            let e = folder("other", &[("one.json", text)]).unwrap_err();
            assert!(e.contains(why), "{text:?}: {e}");
        }
    }
}
