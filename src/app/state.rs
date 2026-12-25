//! What the app keeps in mind, in parts that belong together.

use super::shortcuts::Nudge;
use super::{Conn, Dialog, Entry, Shot, Tried};
use crate::api::*;
use crate::downloads::Rules;
use crate::downloads_ui::Sheet;
use crate::mpv::{GlInit, Player};
use crate::rss::ChannelRefresh;
use crate::scroll::{Scroller, SwipeDir, SwipeNav};
use crate::server::Helper;
use crate::store::Settings;
use crate::watch::{Screen, Watch};
use eframe::egui::{self, Rect};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// What plays on the tab on screen, and how it is shown.
#[derive(Default)]
pub struct Playing {
    pub gl_init: Option<GlInit>,
    pub engine: Option<Player>,
    pub watch: Option<Watch>,
    pub screen: Screen,
    pub caption_due: Option<crate::watch::PendingCaption>,
    pub ahead: crate::ahead::Ahead,
    /// With --timings: when a video was opened, until it plays.
    pub video_asked: Option<Instant>,
    /// When the sleep timer pauses the video.
    pub sleep: Option<crate::watch::Sleep>,
    pub held: Option<crate::watch::Held>,
    /// The small always-on-top player window: the size to go back to.
    pub popout: Option<egui::Vec2>,
    pub fullscreen: bool,
    /// The miniplayer's button was pressed, so the video goes on after leaving its page.
    pub keep_going: bool,
    pub last_flip: f64,
    pub flip_armed: bool,
    pub transcript_find: String,
}

impl Playing {
    pub fn new(gl_init: Option<GlInit>) -> Self {
        Self {
            gl_init,
            flip_armed: true,
            ..Default::default()
        }
    }
}

/// The open tabs, and the pages of the one on screen.
#[derive(Default)]
pub struct Tabs {
    pub all: Vec<crate::tabs::Tab>,
    /// The place in `all` of the one on screen.
    pub here: usize,
    /// The name-number of the tab whose video plays, or played last.
    pub stage: u64,
    /// At work for a tab that isn't on screen.
    pub behind: bool,
    /// Players without a tab, kept for the next video.
    pub spare: Vec<Player>,
    /// Tabs that were closed, and where they were.
    pub closed: Vec<(usize, crate::tabs::Tab)>,
    pub ids: u64,
    /// Counts the times a tab was looked at.
    pub uses: u64,
    /// The tab being dragged, and where in it the pointer took hold.
    pub drag: Option<(u64, f32)>,
    pub strip_at: f32,
    pub strip_seen: (usize, usize),
    /// The pages of the tab on screen; see `tabs` for how it gets here.
    pub past: Vec<Entry>,
    pub future: Vec<Entry>,
    pub now: Entry,
    pub next_key: u64,
}

impl Tabs {
    /// None yet; `App::open_tabs` puts the first ones in.
    pub fn new() -> Self {
        Self {
            next_key: 1,
            ..Default::default()
        }
    }
}

/// The search box at the top.
#[derive(Default)]
pub struct SearchBox {
    pub query: String,
    pub asked: String,
    pub suggestions: Vec<String>,
    pub suggesting: Option<Fetch<Vec<String>>>,
    pub open: bool,
    pub picked: Option<usize>,
    pub focus: bool,
    /// The channel asked for, and the tab that asked.
    pub resolving: Option<(u64, Fetch<String>)>,
}

/// The window that asks something, and what is typed into it.
#[derive(Default)]
pub struct Asking {
    pub dialog: Option<Dialog>,
    pub text: String,
    pub bio: String,
    pub tint: usize,
    pub new_list: bool,
    /// What of the things from elsewhere to take.
    pub picks: crate::bring::Picks,
    /// The note being written belongs to a moment, not to the whole video.
    pub note_timed: bool,
}

/// The server: is it there, and what is being done about it.
pub struct Connection {
    pub helper: Helper,
    pub conn: Conn,
    /// Checks in a row that failed while the server was thought to be up.
    pub misses: u32,
    pub tried: Option<Tried>,
    /// When "Check again" was pressed.
    pub look_asked: Option<Instant>,
    pub checking: Option<Fetch<String>>,
    pub checked_at: f64,
    pub address: String,
    pub fallback: String,
}

impl Connection {
    pub(super) fn new(helper: Helper, address: String) -> Self {
        Self {
            helper,
            conn: Conn::Checking,
            misses: 0,
            tried: None,
            look_asked: None,
            checking: None,
            // Long ago, so the first look comes at once.
            checked_at: -100.0,
            address,
            fallback: String::new(),
        }
    }
}

/// What the pages for downloads keep.
pub struct Saving {
    pub rules: Rules,
    /// The window that asks how to save a video.
    pub sheet: Option<Sheet>,
    pub link: String,
    pub list: Option<Fetch<Playlist>>,
    pub pick: Option<Fetch<PathBuf>>,
    pub update: Option<Fetch<String>>,
    /// The files that are picked to be moved together, while they are.
    pub picked: Option<std::collections::HashSet<PathBuf>>,
    /// What is being dragged to another folder.
    pub drag: Option<crate::widgets::Moving>,
    /// The files the library was last compared with, for those that were moved.
    pub followed: std::sync::Arc<Vec<crate::downloads::Item>>,
}

impl Saving {
    pub fn new(rules: Rules) -> Self {
        Self {
            rules,
            sheet: None,
            link: String::new(),
            list: None,
            pick: None,
            update: None,
            picked: None,
            drag: None,
            followed: Default::default(),
        }
    }
}

/// New videos of the subscriptions, and how they are narrowed down.
#[derive(Default)]
pub struct NewVideos {
    pub videos: Load<Vec<Video>>,
    pub made_for: u64,
    pub profile: String,
    pub cached: Vec<Video>,
    pub refresh: Option<Fetch<(Vec<ChannelRefresh>, Option<String>)>>,
    pub hide_watched: bool,
    pub hide_live: bool,
    pub search: String,
}

/// What Settings keeps while it is open: the part shown, and text not saved yet.
#[derive(Default)]
pub struct Prefs {
    pub tab: usize,
    /// "Close to tray" is on, but this desktop has no tray.
    pub no_tray: bool,
    /// Settings layout held while the size buttons are being clicked: (wide, until).
    pub hold: Option<(bool, f64)>,
    pub wide: bool,
    /// What is typed into the search in Settings, and what it found.
    pub find: crate::settings_ui::Find,
    /// The shortcut being chosen in Settings: what for, and the keys it takes the place of.
    pub recording: Option<(&'static str, Option<String>)>,
    pub dearrow_test: Option<Fetch<String>>,
    pub dearrow_said: Option<String>,
    pub proxy: String,
    pub keyword: String,
    pub player: String,
    pub player_args: String,
    pub sponsor_server: String,
    pub dearrow_server: String,
    pub screenshot_dir: String,
    pub discord_app: String,
    /// The daily limits as they were before the person began to change them, and until when that
    /// still counts as the same change.
    pub limits_were: [Option<(u32, f64)>; 2],
}

impl Prefs {
    pub(super) fn new(st: &Settings) -> Self {
        let mut p = Self {
            wide: true,
            ..Default::default()
        };
        p.follow(st);
        p
    }

    /// Puts what is saved into the text fields.
    pub(super) fn follow(&mut self, st: &Settings) {
        self.proxy = st.proxy.clone();
        self.player = st.ext_player.clone();
        self.player_args = st.ext_player_args.clone();
        self.sponsor_server = st.sponsor_server.clone();
        self.dearrow_server = st.dearrow_server.clone();
        self.screenshot_dir = st.screenshot_dir.clone();
        self.discord_app = st.discord_app.clone();
        self.limits_were = [None; 2];
    }
}

/// The search, order and dragging on the page of a playlist.
#[derive(Default)]
pub struct ListPage {
    pub search: String,
    pub sort: usize,
    pub drag: Option<(String, usize)>,
}

/// Pictures of the profiles.
#[derive(Default)]
pub struct Faces {
    pub own: Option<egui::TextureHandle>,
    pub others: HashMap<String, Option<egui::TextureHandle>>,
    pub counts: HashMap<String, (usize, usize, usize)>,
    pub choosing: Option<Fetch<egui::ColorImage>>,
    pub choosing_for: Option<String>,
}

/// Short messages over the page.
#[derive(Default)]
pub struct Said {
    pub toast: Option<(String, f64)>,
    /// What the "Undo" on that toast puts back.
    pub undo: Option<crate::store::Removed>,
    /// When the person was last told that saving doesn't work.
    pub told_unsaved: Option<Instant>,
}

/// Scrolling and swiping.
#[derive(Default)]
pub struct Moves {
    pub scroller: Scroller,
    pub swipe: SwipeNav,
    pub no_swipe_rects: Vec<Rect>,
    pub pending_swipe: Option<SwipeDir>,
    /// Keys that scroll: how far, in points or in screenfuls.
    pub(super) nudge: Option<Nudge>,
}

/// For trying the app out: made-up key presses, pictures and timings.
pub struct Trial {
    pub beats: Vec<(Instant, Duration)>,
    /// When the last frame was drawn, for picture runs in a window that isn't on screen.
    pub drawn: Instant,
    pub steps_done: usize,
    /// Rehearsed input that no drawn frame has taken in yet.
    pub rehearsed: Vec<egui::Event>,
    pub shot: Shot,
}

impl Trial {
    pub(super) fn new() -> Self {
        Self {
            beats: Vec::new(),
            drawn: Instant::now(),
            steps_done: 0,
            rehearsed: Vec::new(),
            shot: Shot::default(),
        }
    }
}

/// The password, and when to lock.
pub struct Locking {
    /// Go back to the password page.
    pub now: bool,
    pub pass: crate::lock::PassForm,
    /// Kept while this window has the library open.
    pub alone: Option<crate::vault::Alone>,
    /// When a key or the mouse was last used.
    pub touched: crate::lock::Since,
    /// The time of the input that was looked at last.
    pub input_at: f64,
}

impl Locking {
    pub(super) fn new(alone: Option<crate::vault::Alone>) -> Self {
        Self {
            now: false,
            pass: Default::default(),
            alone,
            touched: crate::lock::Since::now(),
            input_at: 0.0,
        }
    }
}

/// The menu on the left.
#[derive(Default)]
pub struct SideMenu {
    pub drawer: bool,
    pub more_subs: bool,
}
