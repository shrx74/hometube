//! What a library holds.

use super::Settings;
use crate::api::Video;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sub {
    pub id: String,
    pub name: String,
    pub avatar: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub color_idx: usize,
    pub channels: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockedChannel {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub video: Video,
    pub at: i64,
    pub pos: f64,
    pub watched: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct List {
    pub id: String,
    pub name: String,
    pub videos: Vec<Video>,
}

/// Something written down about a saved video: at a moment in it, or about all of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub id: String,
    pub video: String,
    /// Seconds into the video; below zero it is about the whole video.
    pub at: f64,
    pub text: String,
    pub made: i64,
}

/// The longest a note can be. The fields for it take no more, so nothing is cut off unseen.
pub const NOTE_LETTERS: usize = 2000;

/// What was just taken off Watch later, so it can be put back.
pub struct Removed {
    /// The video and where in the list it was.
    pub video: Option<(usize, Video)>,
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub settings: Settings,
    pub profiles: Vec<Profile>,
    pub subs: Vec<Sub>,
    pub history: super::History,
    pub liked: Vec<Video>,
    pub later: Vec<Video>,
    pub lists: Vec<List>,
    pub searches: Vec<String>,
    pub blocked_channels: Vec<BlockedChannel>,
    pub blocked_keywords: Vec<String>,
    pub sponsor_allowlist: Vec<BlockedChannel>,
    pub notes: Vec<Note>,
    pub stats: Vec<crate::stats::Row>,
    /// The notifications, and which channels send none.
    pub alerts: crate::alerts::Alerts,
    /// The open tabs, as `kept.rs` writes them. Not part of a backup.
    #[serde(skip)]
    pub tabs: String,
    /// What was there but couldn't be read.
    #[serde(skip)]
    pub unread: Unread,
}

#[derive(Clone, Debug, Default)]
pub struct Unread {
    /// The settings, by their names in the file.
    pub settings: Vec<String>,
    /// Everything else.
    pub things: usize,
    /// The text they were in, under the name its copy is kept by.
    pub texts: Vec<(&'static str, String)>,
}
