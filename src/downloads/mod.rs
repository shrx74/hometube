//! Downloads: getting yt-dlp, the queue that runs it, and the folder of finished files.
//!
//! A download is made in a hidden work folder inside the chosen one and moved out only when it
//! is complete, so half a video never shows up among the finished ones.

mod answers;
mod files;
mod folders;
mod library;
mod options;
mod queue;
mod tools;

pub use answers::{bytes_text, Probe, OFFLINE};
pub use files::{
    choose_folder, clean_name, default_folder, delete, delete_question, downloads_folder,
    path_inside, reveal,
};
pub use folders::{
    below, clean_folder, delete_folder, depth, inside, join, last, missing, move_folder,
    move_video, new_folder, number, order, parent, rename_folder, targets, Card, Finder, Folder,
    OWN,
};
pub use library::{
    cover_in, is_audio, local_details, local_path, online, real_id, short_path, Item,
};
pub use options::{DlOptions, Rules};
pub use queue::{Batch, BatchSummary, Downloads, Job, News, State};
use std::time::Duration;
pub(crate) use tools::newest;
pub use tools::{has_ffmpeg, quiet};

/// Ids of videos that are files on this computer start with this, then the full path.
pub const FILE: &str = "file:";

/// Where the app keeps what it knows about the files, inside the download folder.
const HIDDEN: &str = ".hometube";

const VIDEO_KINDS: [&str; 9] = [
    "mp4", "mkv", "webm", "mov", "avi", "m4v", "ts", "flv", "mpg",
];

const AUDIO_KINDS: [&str; 8] = ["mp3", "m4a", "opus", "flac", "wav", "ogg", "aac", "oga"];

const FRESH: Duration = Duration::from_secs(7 * 24 * 3600);

#[cfg(test)]
pub use {
    answers::{captions_of, parse_ytdlp_details, previews_of, read_probe, Stream},
    library::cover,
};
#[cfg(test)]
mod tests;
