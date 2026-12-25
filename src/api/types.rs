//! What a video, a channel, a playlist and the rest are, wherever they come from.

use serde::{Deserialize, Serialize};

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
    pub(super) fn key(&self) -> String {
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
    /// How well computers can play its format; of two alike, the higher one is taken.
    pub(super) rank: i64,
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
    /// Where the list of the seek bar's little pictures is, or the list itself.
    pub storyboard: Option<String>,
    pub previews: Vec<Preview>,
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

/// Kinds of videos somebody doesn't want to see in any list.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Kinds {
    pub shorts: bool,
    pub live: bool,
    pub upcoming: bool,
}

impl Kinds {
    pub fn has(self, v: &Video) -> bool {
        self.live && v.live || self.upcoming && v.upcoming || self.shorts && is_short(v)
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
