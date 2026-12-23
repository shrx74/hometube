//! Everything the app remembers, kept locally in SQLite (`library.db`) on this computer.

use crate::api::Video;
use crate::backups::{self, Why};
use crate::db::{Db, DbOp, FeedMeta, Trouble};
use crate::sponsor::KINDS;
use crate::vault::{Key, NewLock};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sub {
    pub id: String,
    pub name: String,
    pub avatar: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountMeta {
    pub id: String,
    pub name: String,
    pub tint: usize,
    pub bio: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct AccountsFile {
    active: String,
    accounts: Vec<AccountMeta>,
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

/// What was just taken off Watch later, so it can be put back.
pub struct Removed {
    /// The video and where in the list it was.
    pub video: Option<(usize, Video)>,
    pub notes: Vec<Note>,
}

pub const ZOOM_MIN: f32 = 0.5;
pub const ZOOM_MAX: f32 = 2.0;
pub const ZOOM_STEPS: [f32; 11] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

/// The next size up (`up`) or down from `cur`, in the same steps everywhere.
pub fn zoom_step(cur: f32, up: bool) -> f32 {
    let next = if up {
        ZOOM_STEPS.iter().copied().find(|&s| s > cur + 0.005)
    } else {
        ZOOM_STEPS.iter().rev().copied().find(|&s| s < cur - 0.005)
    };
    next.unwrap_or(if up { ZOOM_MAX } else { ZOOM_MIN })
}

pub const LANDINGS: [(&str, &str); 5] = [
    ("home", "Home"),
    ("subscriptions", "Subscriptions"),
    ("playlists", "Playlists"),
    ("later", "Watch later"),
    ("history", "History"),
];

/// Stands where a proxy was that couldn't be read.
const UNREADABLE: &str = "couldn't be read:";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub server: String,
    /// Optional backup Invidious servers tried in order if the primary server fails.
    pub fallback_servers: Vec<String>,
    /// Optional HTTP / SOCKS5 / Tor proxy URL (e.g., `socks5h://127.0.0.1:9050`; `socks5://` is upgraded to `socks5h://`).
    pub proxy: String,
    /// Never contact YouTube directly; keep all playback and subtitles on the configured server only.
    pub strict_server_only: bool,
    /// Show autocomplete suggestions while typing in the search bar.
    pub search_suggestions: bool,
    /// Fetch subscriptions via fast concurrent Atom/RSS feeds with ETag caching.
    pub rss_feeds: bool,
    pub dark: bool,
    /// Named color theme preset ID (e.g. `"catppuccin-mocha"`, `"dracula"`, `"youtube-dark"`).
    pub theme: String,
    /// Optional accent override index into `theme::ACCENTS` (`0` = theme default).
    pub accent: usize,
    /// Extra interface scale on top of the display's own DPI scaling (1.0 = native).
    pub zoom: f32,
    pub guide_open: bool,
    pub quality: i64,
    pub autoplay: bool,
    /// 1.0 is as loud as the file, 0.5 half of that, 2.0 twice.
    pub volume: f32,
    /// Isn't there in settings from before the slider was even; `carry_over` works those out.
    pub volume_even: bool,
    pub muted: bool,
    pub speed: f32,
    pub captions: bool,
    pub theater: bool,
    pub through_server: bool,
    pub keep_history: bool,
    /// The person's own name, shown next to their picture.
    pub name: String,
    pub tint: usize,
    pub no_shorts: bool,
    /// Let Home follow on from what was watched.
    pub home_history: bool,
    /// Keep a video going in the corner when its page is left by other ways than the button.
    pub corner: bool,
    /// 0 to 3, slow to fastest.
    pub scroll_speed: usize,
    pub sponsor_block: bool,
    /// Skip SponsorBlock segments without showing the skipped toast message.
    pub sponsor_quiet: bool,
    /// What to do per kind of segment, where it differs from the usual.
    pub sponsor: BTreeMap<String, u8>,
    pub sponsor_server: String,
    // Audio & player power-user settings
    /// Play a muted preview when hovering over a video thumbnail.
    pub hover_previews: bool,
    /// A count on the bell, and a desktop note while HomeTube is in the background.
    pub notify_new: bool,
    /// Look once a day whether a newer HomeTube is out.
    pub update_check: bool,
    /// The newest version already mentioned, so it is said only once.
    pub update_seen: String,
    pub audio_lang: String,
    pub audio_only: bool,
    pub volume_boost: bool,
    pub normalize_audio: bool,
    pub caption_lang: String,
    pub caption_size: u32,
    pub caption_bg: u8,
    /// Font, colours, edges and position of subtitles.
    pub sub_style: crate::substyle::SubStyle,
    pub auto_subtitles: bool,
    pub ext_player: String,
    pub ext_player_args: String,
    pub screenshot_dir: String,
    pub screenshot_copy: bool,
    // DeArrow settings
    pub dearrow: bool,
    pub dearrow_titles: bool,
    pub dearrow_title_case: bool,
    pub dearrow_thumbs: bool,
    pub dearrow_server: String,
    // Distraction-free settings
    pub hide_related: bool,
    pub hide_comments: bool,
    pub hide_chat: bool,
    pub hide_views: bool,
    pub hide_likes: bool,
    pub hide_subs: bool,
    pub hide_explore: bool,
    /// Hide the HomeTube logo in the top bar.
    pub hide_logo: bool,
    /// No fades and slides.
    pub less_motion: bool,
    /// Light or dark follows the computer's own setting.
    pub follow_system: bool,
    /// Cards per row: 0 bigger (fewer), 1 normal, 2 smaller (more).
    pub grid_density: usize,
    /// Channel pictures under video cards.
    pub card_faces: bool,
    /// Rounded corners on thumbnails and cards.
    pub round_corners: bool,
    /// Default page on startup: "home", "subscriptions", "playlists", "later", "history".
    pub landing: String,
    /// Open the tabs from last time again.
    pub keep_tabs: bool,
    /// Active subscription profile ID (empty = All Subscriptions).
    pub active_profile: String,
    /// Where downloads go; empty is "hometube" in the person's videos.
    pub download_dir: String,
    pub dl: crate::downloads::DlOptions,
    pub dl_ask: bool,
    pub dl_at_once: usize,
    /// In KB/s; 0 is no limit.
    pub dl_limit: u32,
    pub dl_browser: String,
    /// Download and update bundled helper tools (yt-dlp, qjs) automatically from GitHub.
    pub auto_update_tools: bool,
    /// Count what is watched, for the Stats page.
    pub stats: bool,
    /// Entries left out of the side menu, by their ids in `app::GUIDE`.
    pub guide_hide: Vec<String>,
    /// Say when it is time for a break, every so many minutes of watching.
    pub break_on: bool,
    pub break_every: u32,
    /// Also pause the video then.
    pub break_pause: bool,
    /// Minutes a day, for everything and for Shorts alone; 0 is no limit.
    pub limit_day: u32,
    pub limit_shorts: u32,
    /// Shortcuts that differ from the usual ones: what they do, and the keys.
    pub keys: BTreeMap<String, Vec<String>>,
    /// Seconds the arrow keys and J and L jump, and percent the volume keys change.
    pub seek_small: u32,
    pub seek_big: u32,
    pub volume_step: u32,
    /// Show on Discord what is playing.
    pub discord: bool,
    /// What Discord knows this app by, where none is built in.
    pub discord_app: String,
    /// The title and everything else about the video; without it only that one is playing.
    pub discord_title: bool,
    /// What it shows besides the title.
    pub discord_picture: bool,
    pub discord_channel: bool,
    pub discord_time: bool,
    pub discord_link: bool,
    /// Ask for the password again after so many minutes without a touch; 0 is never.
    pub lock_after: u32,
}

impl Settings {
    /// Reads saved settings, also those an older HomeTube wrote, and names what couldn't be read.
    /// That has its usual value then, except where the usual one would let somebody know more:
    /// there it takes the one that gives away the least.
    pub fn read(json: &str) -> (Self, Vec<String>) {
        let whole = serde_json::from_str::<serde_json::Value>(json).ok();
        let whole = whole.filter(|v| v.is_object());
        let raw = whole.clone().unwrap_or_default();
        let (mut s, bad) = match &whole {
            Some(v) => crate::careful::read::<Self>(v),
            None => (Self::default(), vec!["all of them".to_string()]),
        };
        s.carry_over(&raw);
        let lost = |name: &str| whole.is_none() || bad.iter().any(|b| b == name);
        for (name, mine, careful) in s.switches() {
            if lost(name) {
                *mine = careful;
            }
        }
        if lost("lock_after") {
            s.lock_after = 5;
        }
        if lost("proxy") {
            // Never none at all: this is no address, so every connection is refused until the
            // person has looked at it.
            let was = raw.get("proxy").map(|v| v.to_string()).unwrap_or_default();
            let was: String = was.chars().take(80).collect();
            s.proxy = format!("{UNREADABLE} {was}").trim().into();
        }
        (s, bad)
    }

    /// What meant something else in 0.2.0. It had no application of its own at Discord: without
    /// an ID nothing was shown there, and turning it on didn't change that.
    fn carry_over(&mut self, raw: &serde_json::Value) {
        let from_then = raw.get("discord").is_some() && raw.get("discord_picture").is_none();
        if from_then && !crate::discord::is_app_id(&self.discord_app) {
            self.discord = false;
        }
        // Up to 0.2.0 the volume meant its third power, so a saved one would suddenly be much
        // louder. Asked of what was saved: here the mark has its usual value when it is missing.
        if raw.get("volume_even").and_then(|v| v.as_bool()) != Some(true) {
            self.volume = self.volume.powi(3).clamp(0.0, self.max_volume());
            self.volume_even = true;
        }
    }

    /// Every switch that decides whether somebody learns something, or whether what was watched is
    /// written down, with the position that gives away the least.
    fn switches(&mut self) -> [(&'static str, &mut bool, bool); 19] {
        [
            ("through_server", &mut self.through_server, true),
            ("strict_server_only", &mut self.strict_server_only, true),
            ("keep_history", &mut self.keep_history, false),
            ("stats", &mut self.stats, false),
            ("search_suggestions", &mut self.search_suggestions, false),
            ("home_history", &mut self.home_history, false),
            ("hover_previews", &mut self.hover_previews, false),
            ("update_check", &mut self.update_check, false),
            ("auto_update_tools", &mut self.auto_update_tools, false),
            ("sponsor_block", &mut self.sponsor_block, false),
            ("dearrow", &mut self.dearrow, false),
            ("dearrow_titles", &mut self.dearrow_titles, false),
            ("dearrow_thumbs", &mut self.dearrow_thumbs, false),
            ("discord", &mut self.discord, false),
            ("discord_title", &mut self.discord_title, false),
            ("discord_picture", &mut self.discord_picture, false),
            ("discord_channel", &mut self.discord_channel, false),
            ("discord_time", &mut self.discord_time, false),
            ("discord_link", &mut self.discord_link, false),
        ]
    }

    /// Leaves every privacy switch where it is in `now` if that gives away less. Returns whether
    /// one had to be held back.
    pub fn no_less_private_than(&mut self, now: &Self) -> bool {
        let mut held = false;
        for ((_, mine, careful), (_, theirs, _)) in
            self.switches().into_iter().zip(now.clone().switches())
        {
            if *theirs == careful && *mine != careful {
                *mine = careful;
                held = true;
            }
        }
        // Zero is never.
        if now.lock_after > 0 && (self.lock_after == 0 || self.lock_after > now.lock_after) {
            self.lock_after = now.lock_after;
            held = true;
        }
        held
    }

    pub fn sponsor_mode(&self, kind: usize) -> u8 {
        let k = &KINDS[kind];
        self.sponsor.get(k.key).copied().unwrap_or(k.usual)
    }

    pub fn scroll_pace(&self) -> f32 {
        [0.6, 1.0, 1.5, 2.2][self.scroll_speed.min(3)]
    }

    pub fn zoom_clamped(&self) -> f32 {
        if self.zoom.is_finite() {
            self.zoom.clamp(ZOOM_MIN, ZOOM_MAX)
        } else {
            1.0
        }
    }

    pub fn resolved_theme_id(&self) -> &str {
        if self.theme.is_empty() {
            if self.dark {
                "youtube-dark"
            } else {
                "youtube-light"
            }
        } else {
            &self.theme
        }
    }

    pub fn max_volume(&self) -> f32 {
        if self.volume_boost {
            2.0
        } else {
            1.0
        }
    }

    pub fn all_servers(&self) -> Vec<String> {
        let mut out = vec![self.server.clone()];
        for s in &self.fallback_servers {
            let trimmed = s.trim();
            if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
                out.push(trimmed.to_string());
            }
        }
        out
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            server: crate::api::DEFAULT_SERVER.into(),
            fallback_servers: Vec::new(),
            proxy: String::new(),
            strict_server_only: false,
            search_suggestions: true,
            rss_feeds: true,
            dark: true,
            theme: "youtube-dark".into(),
            accent: 0,
            zoom: 1.0,
            guide_open: true,
            quality: 1080,
            autoplay: true,
            volume: 1.0,
            volume_even: true,
            muted: false,
            speed: 1.0,
            captions: false,
            theater: false,
            through_server: true,
            keep_history: true,
            name: String::new(),
            tint: 0,
            no_shorts: true,
            home_history: false,
            corner: false,
            scroll_speed: 1,
            sponsor_block: true,
            sponsor_quiet: false,
            sponsor: BTreeMap::new(),
            sponsor_server: crate::sponsor::SERVER.into(),
            hover_previews: true,
            notify_new: true,
            update_check: true,
            update_seen: String::new(),
            audio_lang: String::new(),
            audio_only: false,
            volume_boost: false,
            normalize_audio: false,
            caption_lang: "en".into(),
            caption_size: 40,
            caption_bg: 75,
            sub_style: Default::default(),
            auto_subtitles: true,
            ext_player: "mpv".into(),
            ext_player_args: String::new(),
            screenshot_dir: String::new(),
            screenshot_copy: false,
            dearrow: false,
            dearrow_titles: true,
            dearrow_title_case: false,
            dearrow_thumbs: false,
            dearrow_server: crate::sponsor::SERVER.into(),
            hide_related: false,
            hide_comments: false,
            hide_chat: false,
            hide_views: false,
            hide_likes: false,
            hide_subs: false,
            hide_explore: false,
            hide_logo: false,
            less_motion: false,
            follow_system: false,
            grid_density: 1,
            card_faces: true,
            round_corners: true,
            landing: "home".into(),
            keep_tabs: true,
            active_profile: String::new(),
            download_dir: String::new(),
            dl: Default::default(),
            dl_ask: true,
            dl_at_once: 2,
            dl_limit: 0,
            dl_browser: String::new(),
            auto_update_tools: true,
            stats: true,
            guide_hide: Vec::new(),
            break_on: false,
            break_every: 45,
            break_pause: true,
            limit_day: 0,
            limit_shorts: 0,
            keys: BTreeMap::new(),
            seek_small: 5,
            seek_big: 10,
            volume_step: 5,
            discord: false,
            discord_app: String::new(),
            discord_title: true,
            discord_picture: true,
            discord_channel: true,
            discord_time: true,
            discord_link: true,
            lock_after: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub settings: Settings,
    pub profiles: Vec<Profile>,
    pub subs: Vec<Sub>,
    pub history: Vec<Seen>,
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

pub struct Store {
    pub data: Data,
    root_dir: PathBuf,
    dir: PathBuf,
    db: Db,
    read_only: bool,
    settings_dirty: bool,
    /// Why the list of profiles couldn't be saved, and when that is tried again.
    list_unsaved: Option<(String, Instant)>,
    pub active_account_id: String,
    pub accounts: Vec<AccountMeta>,
    /// Set while a password protects the library.
    key: Option<Key>,
    /// The last thing taken off Watch later, until the app has offered to put it back.
    pub removed: Option<Removed>,
    /// What the person has to know about the library, until the app has said it.
    pub to_say: Vec<String>,
}

/// Where the app keeps its files.
pub fn default_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or(home)
            .join("HomeTube")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/HomeTube")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or(home.join(".local/share"))
            .join("hometube")
    }
}

/// Default folder for saved video screenshots.
pub fn default_screenshot_dir(data_dir: &Path) -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(h) = home {
        let pics = h.join("Pictures");
        if pics.is_dir() {
            return pics.join("HomeTube");
        }
    }
    data_dir.join("screenshots")
}

impl Store {
    pub fn open(root_dir: &Path, read_only: bool, key: Option<Key>) -> Self {
        let mut notes = Vec::new();
        let mut reg = load_accounts(root_dir, key.as_ref(), read_only, &mut notes);
        if reg.accounts.is_empty() {
            reg.accounts.push(AccountMeta {
                id: "default".into(),
                name: "Default".into(),
                tint: 0,
                bio: String::new(),
            });
        }
        if reg.active.is_empty() || !reg.accounts.iter().any(|a| a.id == reg.active) {
            reg.active = reg.accounts[0].id.clone();
        }
        if let Some(key) = key.as_ref().filter(|_| !read_only) {
            // Finishes the job if the computer went off while a password was being set.
            for dir in every_dir(root_dir, &reg.accounts, Some(key)) {
                match crate::db::finish_sealing(&dir, key) {
                    Ok(said) => notes.extend(said.map(String::from)),
                    Err(e) => {
                        notes.push(format!(
                            "A part of your library isn't encrypted yet, and is still readable in HomeTube's folder. It is tried again at the next start. ({e})"
                        ));
                    }
                }
            }
        }
        let dir = account_dir(root_dir, &reg.active);
        let (db, data) = Db::open(&dir, read_only, key.as_ref());
        // Sync default account display name/tint if user previously customized their profile.
        if let Some(a) = reg.accounts.iter_mut().find(|a| a.id == reg.active) {
            if !data.settings.name.trim().is_empty() && a.name == "Default" {
                a.name = data.settings.name.trim().into();
            }
            if a.tint == 0 && data.settings.tint != 0 {
                a.tint = data.settings.tint;
            }
        }
        let mut store = Self {
            data,
            root_dir: root_dir.to_path_buf(),
            dir,
            db,
            read_only,
            settings_dirty: false,
            list_unsaved: None,
            active_account_id: reg.active,
            accounts: reg.accounts,
            key,
            removed: None,
            to_say: notes,
        };
        store.mind_unread();
        store
    }

    /// Whether there was a proxy or not is unknown, so nothing connects until somebody says.
    pub fn proxy_lost(&self) -> bool {
        self.data.settings.proxy.starts_with(UNREADABLE)
    }

    /// Keeps a copy of what couldn't be read in the library, and says what it was.
    fn mind_unread(&mut self) {
        let unread = std::mem::take(&mut self.data.unread);
        if self.read_only || self.unsaved() {
            return;
        }
        for (name, text) in unread.texts {
            self.db.send(DbOp::Keep(name, text));
        }
        if !unread.settings.is_empty() {
            // Written again, or the next start would say the same.
            self.touch();
            let mut said = format!(
                "Some settings couldn't be read: {}. They are back to the usual, or to the more private choice where that matters.",
                unread.settings.join(", ")
            );
            if self.proxy_lost() {
                said +=
                    " HomeTube connects to nothing until you have checked the proxy in Settings.";
            }
            self.to_say.push(said);
        }
    }

    pub fn has_password(&self) -> bool {
        self.key.is_some()
    }

    /// Lets go of the library's file while it is being replaced. Everything has to be in it.
    fn let_go(&mut self) -> Result<Vec<PathBuf>, String> {
        if self.read_only || self.unsaved() {
            return Err("The library can't be written right now.".into());
        }
        if !self.all_saved() {
            return Err(self.why_not_saved());
        }
        self.db = Db::open(&self.dir, true, self.key.as_ref()).0;
        Ok(every_dir(&self.root_dir, &self.accounts, self.key.as_ref()))
    }

    /// Encrypts the libraries of all profiles. The password counts only once every one of them
    /// has been written and read back, and the readable ones go after that. So whenever this is
    /// cut off, the next start finds everything: without a password before that moment, with it
    /// afterwards.
    pub fn set_password(&mut self, new: NewLock) -> Result<(), String> {
        let dirs = self.let_go()?;
        let done = dirs
            .iter()
            .try_for_each(|d| crate::db::seal_dir(d, &new.key))
            .and_then(|_| new.save(&self.root_dir));
        if done.is_ok() {
            self.key = Some(new.key);
            for d in &dirs {
                if let Err(e) = crate::db::drop_readable(d) {
                    self.to_say.push(format!(
                        "Your library is encrypted, but the readable one couldn't be deleted. HomeTube tries again at the next start. ({e})"
                    ));
                }
            }
        } else {
            dirs.iter().for_each(|d| crate::db::forget_vault(d));
        }
        self.db = Db::open(&self.dir, false, self.key.as_ref()).0;
        done.map_err(|e| format!("The password couldn't be set, so everything is as before. ({e})"))
    }

    /// Makes the libraries of all profiles readable again, then takes the password away.
    pub fn remove_password(&mut self) -> Result<(), String> {
        let Some(key) = self.key.clone() else {
            return Ok(());
        };
        let dirs = self.let_go()?;
        let done = dirs
            .iter()
            .try_for_each(|d| crate::db::decrypt_dir(d, &key))
            .and_then(|_| crate::vault::remove(&self.root_dir));
        if done.is_ok() {
            self.key = None;
            dirs.iter().for_each(|d| crate::db::forget_vault(d));
        } else {
            // The password stays, so nothing readable may.
            for d in &dirs {
                if let Err(e) = crate::db::finish_sealing(d, &key) {
                    self.to_say.push(format!(
                        "A readable copy of your library is still in HomeTube's folder. It is deleted at the next start. ({e})"
                    ));
                }
            }
        }
        self.db = Db::open(&self.dir, false, self.key.as_ref()).0;
        done.map_err(|e| format!("The password couldn't be removed, so it stays. ({e})"))
    }

    /// True when the library can't be used: this run saves nothing.
    pub fn unsaved(&self) -> bool {
        self.db.closed().is_some()
    }

    /// Why that is.
    pub fn closed(&self) -> Option<&Trouble> {
        self.db.closed()
    }

    /// The newest of HomeTube's own copies, and its day.
    pub fn newest_copy(&self) -> Option<(PathBuf, String)> {
        backups::newest(&self.dir, self.key.as_ref())
    }

    /// Begins a new library, with a copy or with what could be read of the damaged one. That one
    /// is kept.
    pub fn mend(&mut self, copy: Option<&Path>) -> Result<(), String> {
        let can = matches!(self.closed(), Some(Trouble::Damaged | Trouble::Missing));
        if self.read_only || !can {
            return Err("There is nothing to mend.".into());
        }
        let mut data = self.data.clone();
        if let Some(path) = copy {
            let text = backups::read(path, self.key.as_ref())?;
            data = crate::import::parse_backup_json(&text)?;
            if !self.proxy_lost() {
                data.settings = self.data.settings.clone();
            }
        }
        crate::db::put_aside(&self.dir)?;
        let (db, _) = Db::open_new(&self.dir, false, self.key.as_ref());
        self.db = db;
        if self.unsaved() {
            return Err("A new library couldn't be made.".into());
        }
        self.data = data;
        self.db.send(DbOp::ReplaceAll(Box::new(self.data.clone())));
        self.settings_dirty = false;
        if self.db.flush() {
            Ok(())
        } else {
            Err(self.why_not_saved())
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn account_dir_for(&self, id: &str) -> PathBuf {
        account_dir(&self.root_dir, id)
    }

    pub fn active_account(&self) -> Option<&AccountMeta> {
        self.accounts
            .iter()
            .find(|a| a.id == self.active_account_id)
    }

    fn save_accounts_registry(&mut self) {
        if self.read_only {
            return;
        }
        let file = AccountsFile {
            active: self.active_account_id.clone(),
            accounts: self.accounts.clone(),
        };
        self.list_unsaved = write_accounts(&self.root_dir, &file)
            .err()
            .map(|e| (e, Instant::now() + Duration::from_secs(5)));
    }

    /// Creates a new isolated user profile inheriting server/proxy/theme/zoom settings.
    pub fn create_account(&mut self, name: &str, tint: usize, bio: &str) -> String {
        let id = format!("acct_{:x}", crate::util::now_ms());
        let clean = if name.trim().is_empty() {
            "New profile".to_string()
        } else {
            name.trim().chars().take(40).collect()
        };
        let meta = AccountMeta {
            id: id.clone(),
            name: clean.clone(),
            tint,
            bio: bio.trim().chars().take(120).collect(),
        };
        self.accounts.push(meta);
        self.save_accounts_registry();

        if !self.read_only {
            let dir = account_dir(&self.root_dir, &id);
            let mut init = Data::default();
            // Inherit server, proxy, theme, and DPI zoom so the new profile works immediately.
            init.settings.server = self.data.settings.server.clone();
            init.settings.fallback_servers = self.data.settings.fallback_servers.clone();
            init.settings.proxy = self.data.settings.proxy.clone();
            init.settings.dark = self.data.settings.dark;
            init.settings.theme = self.data.settings.theme.clone();
            init.settings.accent = self.data.settings.accent;
            init.settings.zoom = self.data.settings.zoom;
            init.settings.name = clean;
            init.settings.tint = tint;
            let (db, _) = Db::open(&dir, false, self.key.as_ref());
            db.send(DbOp::ReplaceAll(Box::new(init)));
            db.flush();
        }
        id
    }

    /// Updates a profile's display name, color tint, and bio.
    pub fn update_account(&mut self, id: &str, name: &str, tint: usize, bio: &str) {
        let clean: String = name.trim().chars().take(40).collect();
        let clean_bio: String = bio.trim().chars().take(120).collect();
        if let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) {
            if !clean.is_empty() {
                a.name = clean.clone();
            }
            a.tint = tint;
            a.bio = clean_bio;
        }
        if id == self.active_account_id {
            if !clean.is_empty() {
                self.data.settings.name = clean;
            }
            self.data.settings.tint = tint;
            self.touch();
        }
        self.save_accounts_registry();
    }

    /// Switches to another isolated profile, flushing the current SQLite DB first.
    pub fn switch_account(&mut self, id: &str) -> bool {
        if id == self.active_account_id || !self.accounts.iter().any(|a| a.id == id) {
            return false;
        }
        if !self.all_saved() {
            // What is still waiting would be gone with this library.
            let why = self.why_not_saved();
            self.to_say.push(why);
            return false;
        }
        let dir = account_dir(&self.root_dir, id);
        let (db, mut data) = Db::open(&dir, self.read_only, self.key.as_ref());
        if let Some(meta) = self.accounts.iter().find(|a| a.id == id) {
            if data.settings.name.trim().is_empty() {
                data.settings.name = meta.name.clone();
            }
            data.settings.tint = meta.tint;
        }
        self.db = db;
        self.dir = dir;
        self.data = data;
        self.active_account_id = id.into();
        self.settings_dirty = false;
        self.mind_unread();
        self.save_accounts_registry();
        true
    }

    /// Deletes a profile and its isolated data directory. Cannot delete the last remaining profile.
    pub fn delete_account(&mut self, id: &str) -> bool {
        // Only real profile folders inside "profiles" are ever wiped.
        if self.accounts.len() <= 1 || id == "default" || !safe_account_id(id) {
            return false;
        }
        if id == self.active_account_id {
            let fallback = self
                .accounts
                .iter()
                .find(|a| a.id != id)
                .map(|a| a.id.clone())
                .unwrap_or_else(|| "default".into());
            // Never wipe the folder that is still in use.
            if !self.switch_account(&fallback) {
                return false;
            }
        }
        self.accounts.retain(|a| a.id != id);
        self.save_accounts_registry();
        if !self.read_only {
            let dir = account_dir(&self.root_dir, id);
            let _ = std::fs::remove_dir_all(&dir);
        }
        true
    }

    /// Returns `(subs_count, playlists_count, history_count)` for a profile card.
    pub fn account_counts(&self, id: &str) -> (usize, usize, usize) {
        if id == self.active_account_id {
            return (
                self.data.subs.len(),
                self.data.lists.len(),
                self.data.history.len(),
            );
        }
        let dir = account_dir(&self.root_dir, id);
        let (_, data) = Db::open(&dir, true, self.key.as_ref());
        (data.subs.len(), data.lists.len(), data.history.len())
    }

    /// Marks settings as modified; queued to SQLite asynchronously.
    pub fn touch(&mut self) {
        if !self.read_only {
            self.settings_dirty = true;
        }
    }

    fn all_saved(&mut self) -> bool {
        self.save_if_needed(false);
        self.db.flush()
    }

    #[cfg(test)]
    pub fn flushed(&mut self) -> bool {
        self.all_saved()
    }

    fn why_not_saved(&self) -> String {
        let why = self.trouble().unwrap_or_default();
        format!("Something isn't saved yet, so this has to wait. ({why})")
    }

    /// Why saving doesn't work at the moment. It is tried again and again.
    pub fn trouble(&self) -> Option<String> {
        let list = self.list_unsaved.as_ref().map(|(e, _)| e.clone());
        self.db.trouble().or(list)
    }

    /// Something that couldn't be saved and never will be, told once.
    pub fn lost(&self) -> Option<String> {
        self.db.lost()
    }

    pub fn save_if_needed(&mut self, now: bool) {
        if self.read_only {
            return;
        }
        if (self.list_unsaved.as_ref()).is_some_and(|(_, next)| now || Instant::now() >= *next) {
            self.save_accounts_registry();
        }
        if self.settings_dirty {
            self.settings_dirty = false;
            self.db
                .send(DbOp::SaveSettings(Box::new(self.data.settings.clone())));
        }
        if now {
            self.db.flush();
        }
    }

    pub fn save_tabs(&mut self, text: String) {
        self.data.tabs = text.clone();
        self.db.send(DbOp::Keep("tabs", text));
    }

    pub fn save_alerts(&self) {
        if let Ok(text) = serde_json::to_string(&self.data.alerts) {
            self.db.send(DbOp::Keep("alerts", text));
        }
    }

    pub fn waiting(&self) -> bool {
        !self.read_only && (self.settings_dirty || self.list_unsaved.is_some() || self.db.saving())
    }

    /// Replaces the entire library with a backup. What was there before is kept as a backup of
    /// its own first, and without that nothing is replaced.
    pub fn replace_all(&mut self, data: Data) -> Result<(), String> {
        if self.read_only || self.unsaved() {
            return Err("The library can't be written right now.".into());
        }
        backups::keep(&self.dir, self.key.as_ref(), Why::Restore, &self.data).map_err(|e| {
            format!(
                "A copy of your library couldn't be saved first, so nothing was replaced. ({e})"
            )
        })?;
        self.data = data;
        self.settings_dirty = false;
        self.db.send(DbOp::ReplaceAll(Box::new(self.data.clone())));
        Ok(())
    }

    /// The key of the encrypted library, for reading HomeTube's own copies of it.
    pub fn key(&self) -> Option<Key> {
        self.key.clone()
    }

    // ------------------------------------------------------------ subscriptions & profiles

    pub fn is_sub(&self, id: &str) -> bool {
        self.data.subs.iter().any(|s| s.id == id)
    }

    pub fn toggle_sub(&mut self, sub: Sub) -> bool {
        if self.is_sub(&sub.id) {
            self.data.subs.retain(|s| s.id != sub.id);
            for p in &mut self.data.profiles {
                p.channels.retain(|c| c != &sub.id);
            }
            self.db.send(DbOp::DeleteSub(sub.id));
            false
        } else {
            self.db
                .send(DbOp::UpsertSub(sub.clone(), crate::util::now()));
            let cid = sub.id.clone();
            self.data.subs.push(sub);
            self.data.subs.sort_by_key(|s| s.name.to_lowercase());
            // If an active profile is chosen, add the new channel to it automatically.
            let active = self.data.settings.active_profile.clone();
            if !active.is_empty() {
                self.set_sub_in_profile(&active, &cid, true);
            }
            true
        }
    }

    pub fn update_sub_meta(&mut self, id: &str, name: &str, avatar: &str) {
        if let Some(s) = self.data.subs.iter_mut().find(|s| s.id == id) {
            if s.name != name || s.avatar != avatar {
                s.name = name.into();
                s.avatar = avatar.into();
                self.db.send(DbOp::UpsertSub(s.clone(), crate::util::now()));
            }
        }
    }

    /// Merges imported subscriptions into the library and optionally into a specific profile.
    pub fn merge_imported_subs(&mut self, subs: Vec<Sub>, profile_id: Option<&str>) -> usize {
        let mut added = 0;
        let now = crate::util::now();
        for s in subs {
            if s.id.is_empty() {
                continue;
            }
            if !self.is_sub(&s.id) {
                self.db.send(DbOp::UpsertSub(s.clone(), now));
                self.data.subs.push(s.clone());
                added += 1;
            }
            if let Some(pid) = profile_id {
                self.set_sub_in_profile(pid, &s.id, true);
            }
        }
        self.data.subs.sort_by_key(|s| s.name.to_lowercase());
        added
    }

    pub fn active_profile(&self) -> Option<&Profile> {
        let id = &self.data.settings.active_profile;
        if id.is_empty() {
            None
        } else {
            self.data.profiles.iter().find(|p| &p.id == id)
        }
    }

    pub fn active_subs(&self) -> Vec<Sub> {
        match self.active_profile() {
            Some(p) => {
                let set: HashSet<&str> = p.channels.iter().map(String::as_str).collect();
                self.data
                    .subs
                    .iter()
                    .filter(|s| set.contains(s.id.as_str()))
                    .cloned()
                    .collect()
            }
            None => self.data.subs.clone(),
        }
    }

    pub fn create_profile(&mut self, name: &str, color_idx: usize) -> String {
        let id = format!("P{:x}", crate::util::now_ms());
        let p = Profile {
            id: id.clone(),
            name: name.trim().into(),
            color_idx,
            channels: Vec::new(),
        };
        let pos = self.data.profiles.len() as i64;
        self.data.profiles.push(p.clone());
        self.db.send(DbOp::UpsertProfile(p, pos));
        id
    }

    pub fn rename_profile(&mut self, id: &str, name: &str) {
        if let Some((pos, p)) = self
            .data
            .profiles
            .iter_mut()
            .enumerate()
            .find(|(_, p)| p.id == id)
        {
            p.name = name.trim().into();
            self.db.send(DbOp::UpsertProfile(p.clone(), pos as i64));
        }
    }

    pub fn recolor_profile(&mut self, id: &str, color_idx: usize) {
        if let Some((pos, p)) = self
            .data
            .profiles
            .iter_mut()
            .enumerate()
            .find(|(_, p)| p.id == id)
        {
            p.color_idx = color_idx;
            self.db.send(DbOp::UpsertProfile(p.clone(), pos as i64));
        }
    }

    pub fn delete_profile(&mut self, id: &str) {
        self.data.profiles.retain(|p| p.id != id);
        if self.data.settings.active_profile == id {
            self.data.settings.active_profile.clear();
            self.touch();
        }
        self.db.send(DbOp::DeleteProfile(id.into()));
    }

    pub fn sub_in_profile(&self, profile_id: &str, channel_id: &str) -> bool {
        self.data
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .is_some_and(|p| p.channels.iter().any(|c| c == channel_id))
    }

    pub fn set_sub_in_profile(&mut self, profile_id: &str, channel_id: &str, member: bool) {
        let Some(p) = self.data.profiles.iter_mut().find(|p| p.id == profile_id) else {
            return;
        };
        let has = p.channels.iter().any(|c| c == channel_id);
        if member && !has {
            p.channels.push(channel_id.into());
            self.db.send(DbOp::SetProfileSub {
                profile_id: profile_id.into(),
                channel_id: channel_id.into(),
                member: true,
            });
        } else if !member && has {
            p.channels.retain(|c| c != channel_id);
            self.db.send(DbOp::SetProfileSub {
                profile_id: profile_id.into(),
                channel_id: channel_id.into(),
                member: false,
            });
        }
    }

    pub fn toggle_sub_in_profile(&mut self, profile_id: &str, channel_id: &str) -> bool {
        let now = !self.sub_in_profile(profile_id, channel_id);
        self.set_sub_in_profile(profile_id, channel_id, now);
        now
    }

    // ------------------------------------------------------------ likes, later, playlists

    pub fn is_liked(&self, id: &str) -> bool {
        self.data.liked.iter().any(|v| v.id == id)
    }

    pub fn is_later(&self, id: &str) -> bool {
        self.data.later.iter().any(|v| v.id == id)
    }

    pub fn is_in_list(&self, list_id: &str, video_id: &str) -> bool {
        self.data
            .lists
            .iter()
            .any(|l| l.id == list_id && l.videos.iter().any(|v| v.id == video_id))
    }

    pub fn is_saved_anywhere(&self, video_id: &str) -> bool {
        self.is_later(video_id)
            || self
                .data
                .lists
                .iter()
                .any(|l| l.videos.iter().any(|v| v.id == video_id))
    }

    pub fn find_list_by_name(&self, name: &str) -> Option<&List> {
        let needle = name.trim();
        self.data
            .lists
            .iter()
            .find(|l| l.name.trim().eq_ignore_ascii_case(needle))
    }

    pub fn toggle_liked(&mut self, v: &Video) -> bool {
        if toggle(&mut self.data.liked, v) {
            self.db
                .send(DbOp::UpsertLiked(v.clone(), crate::util::now()));
            true
        } else {
            self.db.send(DbOp::DeleteLiked(v.id.clone()));
            false
        }
    }

    pub fn toggle_later(&mut self, v: &Video) -> bool {
        let at = self.data.later.iter().position(|x| x.id == v.id);
        if toggle(&mut self.data.later, v) {
            self.db
                .send(DbOp::UpsertLater(v.clone(), crate::util::now()));
            true
        } else {
            self.db.send(DbOp::DeleteLater(v.id.clone()));
            self.took_off_later(at.unwrap_or(0), v);
            false
        }
    }

    /// Notes belong to a video on Watch later, so they go with it. Remembers both for "Undo".
    fn took_off_later(&mut self, at: usize, v: &Video) {
        let (gone, kept) = std::mem::take(&mut self.data.notes)
            .into_iter()
            .partition(|n| n.video == v.id);
        self.data.notes = kept;
        for n in &gone {
            self.db.send(DbOp::DeleteNote(n.id.clone()));
        }
        self.removed = Some(Removed {
            video: Some((at, v.clone())),
            notes: gone,
        });
    }

    pub fn put_back(&mut self, r: Removed) {
        if let Some((at, v)) = r.video {
            if !self.is_later(&v.id) {
                let at = at.min(self.data.later.len());
                self.data.later.insert(at, v);
                self.db.send(DbOp::ReplaceLater(self.data.later.clone()));
            }
        }
        for n in r.notes {
            if !self.data.notes.iter().any(|x| x.id == n.id) {
                self.db.send(DbOp::UpsertNote(n.clone()));
                self.data.notes.push(n);
            }
        }
    }

    /// This video's notes: those about all of it first, then in order of their moment.
    pub fn notes_of(&self, video_id: &str) -> Vec<Note> {
        let mut out: Vec<Note> = self
            .data
            .notes
            .iter()
            .filter(|n| n.video == video_id)
            .cloned()
            .collect();
        out.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.made.cmp(&b.made)));
        out
    }

    /// Writes a note, saving the video to Watch later if it isn't there yet.
    /// Returns whether that was needed.
    pub fn add_note(&mut self, v: &Video, at: f64, text: &str) -> bool {
        let new = !v.id.is_empty() && !self.is_later(&v.id);
        if new {
            self.toggle_later(v);
        }
        let n = Note {
            id: format!("N{:x}{}", crate::util::now_ms(), self.data.notes.len()),
            video: v.id.clone(),
            at: if at.is_finite() && at >= 0.0 {
                at
            } else {
                -1.0
            },
            text: text.trim().chars().take(2000).collect(),
            made: crate::util::now(),
        };
        self.db.send(DbOp::UpsertNote(n.clone()));
        self.data.notes.push(n);
        new
    }

    pub fn edit_note(&mut self, id: &str, at: f64, text: &str) {
        if let Some(n) = self.data.notes.iter_mut().find(|n| n.id == id) {
            n.at = at;
            n.text = text.trim().chars().take(2000).collect();
            self.db.send(DbOp::UpsertNote(n.clone()));
        }
    }

    pub fn delete_note(&mut self, id: &str) {
        if let Some(i) = self.data.notes.iter().position(|n| n.id == id) {
            let n = self.data.notes.remove(i);
            self.db.send(DbOp::DeleteNote(n.id.clone()));
            self.removed = Some(Removed {
                video: None,
                notes: vec![n],
            });
        }
    }

    // ------------------------------------------------------------ stats

    pub fn count(&mut self, rows: Vec<crate::stats::Row>) {
        for r in rows {
            self.db.send(DbOp::AddStat(r.clone()));
            crate::stats::merge(&mut self.data.stats, r);
        }
    }

    pub fn clear_stats(&mut self) {
        self.data.stats.clear();
        self.db.send(DbOp::ClearStats);
    }

    pub fn remove_from_saved(&mut self, list: &str, video_id: &str) {
        match list {
            "later" => {
                if let Some(v) = self.data.later.iter().find(|v| v.id == video_id).cloned() {
                    self.toggle_later(&v);
                }
            }
            "liked" => {
                self.data.liked.retain(|v| v.id != video_id);
                self.db.send(DbOp::DeleteLiked(video_id.into()));
            }
            id => {
                if let Some(l) = self.data.lists.iter_mut().find(|l| l.id == id) {
                    l.videos.retain(|v| v.id != video_id);
                    self.db.send(DbOp::ReplacePlaylistItems {
                        playlist_id: l.id.clone(),
                        videos: l.videos.clone(),
                        now: crate::util::now(),
                    });
                }
            }
        }
    }

    pub fn toggle_in_list(&mut self, list: &str, v: &Video) -> bool {
        match self.data.lists.iter_mut().find(|l| l.id == list) {
            Some(l) => {
                let on = toggle(&mut l.videos, v);
                self.db.send(DbOp::ReplacePlaylistItems {
                    playlist_id: l.id.clone(),
                    videos: l.videos.clone(),
                    now: crate::util::now(),
                });
                on
            }
            None => false,
        }
    }

    pub fn new_list(&mut self, name: &str, first: Option<&Video>) -> String {
        let videos: Vec<Video> = first.cloned().into_iter().collect();
        self.new_list_with_videos(name, videos)
    }

    pub fn new_list_with_videos(&mut self, name: &str, videos: Vec<Video>) -> String {
        let id = format!("L{:x}", crate::util::now_ms());
        let clean = name.trim().to_string();
        let now = crate::util::now();
        self.data.lists.insert(
            0,
            List {
                id: id.clone(),
                name: clean.clone(),
                videos: videos.clone(),
            },
        );
        self.db.send(DbOp::UpsertPlaylist {
            id: id.clone(),
            name: clean,
            created_at: now,
        });
        if !videos.is_empty() {
            self.db.send(DbOp::ReplacePlaylistItems {
                playlist_id: id.clone(),
                videos,
                now,
            });
        }
        id
    }

    pub fn rename_list(&mut self, id: &str, name: &str) {
        let clean = name.trim().to_string();
        if clean.is_empty() {
            return;
        }
        if let Some(l) = self.data.lists.iter_mut().find(|l| l.id == id) {
            l.name = clean.clone();
            self.db.send(DbOp::RenamePlaylist {
                id: id.into(),
                name: clean,
            });
        }
    }

    pub fn delete_list(&mut self, id: &str) {
        self.data.lists.retain(|l| l.id != id);
        self.db.send(DbOp::DeletePlaylist(id.into()));
    }

    /// Reorders an item in a local playlist by moving it up (`delta = -1`) or down (`delta = 1`).
    #[cfg(test)]
    pub fn move_in_list(&mut self, list_id: &str, video_id: &str, delta: isize) -> bool {
        let Some(l) = self.data.lists.iter_mut().find(|l| l.id == list_id) else {
            return false;
        };
        let Some(idx) = l.videos.iter().position(|v| v.id == video_id) else {
            return false;
        };
        let target = idx as isize + delta;
        if target < 0 || target as usize >= l.videos.len() {
            return false;
        }
        l.videos.swap(idx, target as usize);
        self.db.send(DbOp::ReplacePlaylistItems {
            playlist_id: l.id.clone(),
            videos: l.videos.clone(),
            now: crate::util::now(),
        });
        true
    }

    /// Moves an item within a local playlist from index `from` to index `to`.
    pub fn reorder_in_list(&mut self, list_id: &str, from: usize, to: usize) -> bool {
        let Some(l) = self.data.lists.iter_mut().find(|l| l.id == list_id) else {
            return false;
        };
        if from >= l.videos.len() || to >= l.videos.len() || from == to {
            return false;
        }
        let item = l.videos.remove(from);
        l.videos.insert(to, item);
        self.db.send(DbOp::ReplacePlaylistItems {
            playlist_id: l.id.clone(),
            videos: l.videos.clone(),
            now: crate::util::now(),
        });
        true
    }

    /// Saves a remote playlist locally, merging new videos into an existing list with the same
    /// name (case-insensitive, trimmed). Returns `(list_id, added_count, merged)`.
    pub fn save_remote_playlist(
        &mut self,
        name: &str,
        videos: Vec<Video>,
    ) -> (String, usize, bool) {
        let trimmed = name.trim();
        let label = if trimmed.is_empty() {
            "Playlist"
        } else {
            trimmed
        };
        if let Some(l) = self
            .data
            .lists
            .iter_mut()
            .find(|l| l.name.trim().eq_ignore_ascii_case(label))
        {
            let mut added = 0;
            for v in videos {
                if !l.videos.iter().any(|x| x.id == v.id) {
                    l.videos.push(v);
                    added += 1;
                }
            }
            if added > 0 {
                self.db.send(DbOp::ReplacePlaylistItems {
                    playlist_id: l.id.clone(),
                    videos: l.videos.clone(),
                    now: crate::util::now(),
                });
            }
            (l.id.clone(), added, true)
        } else {
            let count = videos.len();
            let id = self.new_list_with_videos(label, videos);
            (id, count, false)
        }
    }

    // ------------------------------------------------------------ history & watch state

    pub fn saw(&mut self, video: &Video, pos: f64) {
        if !self.data.settings.keep_history || video.id.is_empty() {
            return;
        }
        let prev_watched = self
            .data
            .history
            .iter()
            .find(|h| h.video.id == video.id)
            .is_some_and(|h| h.watched);
        let watched = prev_watched || (video.length > 0 && pos >= video.length as f64 * 0.9);
        self.data.history.retain(|h| h.video.id != video.id);
        let mut video = video.clone();
        video.desc = video.desc.chars().take(200).collect();
        let entry = Seen {
            video,
            at: crate::util::now(),
            pos,
            watched,
        };
        self.db.send(DbOp::UpsertHistory(entry.clone()));
        self.data.history.insert(0, entry);
        self.data.history.truncate(3000);
    }

    /// Cheap O(1) SQLite row update for playback position; never rewrites the whole library.
    pub fn set_pos(&mut self, id: &str, pos: f64) {
        if let Some(h) = self.data.history.iter_mut().find(|h| h.video.id == id) {
            if (h.pos - pos).abs() > 4.0 {
                h.pos = pos;
                let reached_end = h.video.length > 0 && pos >= h.video.length as f64 * 0.9;
                if reached_end {
                    h.watched = true;
                }
                self.db.send(DbOp::UpdateHistoryPos {
                    video_id: id.into(),
                    pos,
                    watched: h.watched,
                });
            }
        }
    }

    pub fn is_watched(&self, id: &str) -> bool {
        self.data.history.iter().any(|h| {
            h.video.id == id
                && (h.watched || (h.video.length > 0 && h.pos >= h.video.length as f64 * 0.9))
        })
    }

    pub fn set_watched(&mut self, video: &Video, watched: bool) {
        if video.id.is_empty() {
            return;
        }
        if watched {
            let pos = if video.length > 0 {
                video.length as f64
            } else {
                1.0
            };
            self.data.history.retain(|h| h.video.id != video.id);
            let mut v = video.clone();
            v.desc = v.desc.chars().take(200).collect();
            let entry = Seen {
                video: v,
                at: crate::util::now(),
                pos,
                watched: true,
            };
            self.db.send(DbOp::UpsertHistory(entry.clone()));
            self.data.history.insert(0, entry);
            self.data.history.truncate(3000);
        } else if let Some(h) = self
            .data
            .history
            .iter_mut()
            .find(|h| h.video.id == video.id)
        {
            h.watched = false;
            h.pos = 0.0;
            self.db.send(DbOp::UpsertHistory(h.clone()));
        }
    }

    pub fn forget_seen(&mut self, id: &str) {
        self.data.history.retain(|h| h.video.id != id);
        self.db.send(DbOp::DeleteHistory(id.into()));
    }

    pub fn clear_history(&mut self) {
        self.data.history.clear();
        for q in self.data.searches.drain(..) {
            self.db.send(DbOp::RemoveSearch(q));
        }
        self.db.send(DbOp::ClearHistory);
    }

    /// How far into the video the person got, 0 to 1.
    pub fn progress(&self, v: &Video) -> Option<f32> {
        let h = self.data.history.iter().find(|h| h.video.id == v.id)?;
        if h.watched {
            return Some(1.0);
        }
        if v.length <= 0 {
            return None;
        }
        Some((h.pos / v.length as f64).clamp(0.0, 1.0) as f32)
    }

    pub fn resume_at(&self, v: &Video) -> f64 {
        let Some(h) = self.data.history.iter().find(|h| h.video.id == v.id) else {
            return 0.0;
        };
        let len = v.length.max(h.video.length) as f64;
        // After it was watched once, its place from 90 percent on is only where it ended.
        let end = if h.watched { 0.9 } else { 0.95 };
        if h.pos > 10.0 && h.pos < len * end {
            h.pos
        } else {
            0.0
        }
    }

    pub fn searched(&mut self, q: &str) {
        if !self.data.settings.keep_history {
            return;
        }
        self.data.searches.retain(|s| s != q);
        self.data.searches.insert(0, q.into());
        self.data.searches.truncate(40);
        self.db
            .send(DbOp::UpsertSearch(q.into(), crate::util::now()));
    }

    pub fn remove_search(&mut self, q: &str) {
        let before = self.data.searches.len();
        self.data.searches.retain(|s| s != q);
        if self.data.searches.len() != before {
            self.db.send(DbOp::RemoveSearch(q.into()));
        }
    }

    /// The best channel picture known for this channel, when a list came without one.
    pub fn known_avatar(&self, channel: &str) -> String {
        self.data
            .subs
            .iter()
            .find(|s| s.id == channel)
            .map(|s| s.avatar.clone())
            .unwrap_or_default()
    }

    // ------------------------------------------------------------ blocking & SponsorBlock allowlist

    pub fn is_blocked_channel(&self, channel_id: &str) -> bool {
        !channel_id.is_empty()
            && self
                .data
                .blocked_channels
                .iter()
                .any(|c| c.id == channel_id)
    }

    pub fn is_blocked_video(&self, v: &Video) -> bool {
        if self.is_blocked_channel(&v.author_id) {
            return true;
        }
        if self.data.blocked_keywords.is_empty() {
            return false;
        }
        let lower = v.title.to_lowercase();
        self.data
            .blocked_keywords
            .iter()
            .any(|kw| !kw.is_empty() && lower.contains(&kw.to_lowercase()))
    }

    pub fn block_channel(&mut self, id: &str, name: &str) {
        if id.is_empty() || self.is_blocked_channel(id) {
            return;
        }
        let ch = BlockedChannel {
            id: id.into(),
            name: if name.trim().is_empty() {
                id.into()
            } else {
                name.trim().into()
            },
        };
        self.data.blocked_channels.insert(0, ch.clone());
        self.db
            .send(DbOp::UpsertBlockedChannel(ch, crate::util::now()));
    }

    pub fn unblock_channel(&mut self, id: &str) {
        self.data.blocked_channels.retain(|c| c.id != id);
        self.db.send(DbOp::DeleteBlockedChannel(id.into()));
    }

    pub fn add_blocked_keyword(&mut self, kw: &str) -> bool {
        let clean = kw.trim().to_string();
        if clean.is_empty()
            || self
                .data
                .blocked_keywords
                .iter()
                .any(|k| k.eq_ignore_ascii_case(&clean))
        {
            return false;
        }
        self.data.blocked_keywords.push(clean.clone());
        self.data.blocked_keywords.sort_by_key(|k| k.to_lowercase());
        self.db.send(DbOp::UpsertBlockedKeyword(clean));
        true
    }

    pub fn remove_blocked_keyword(&mut self, kw: &str) {
        self.data.blocked_keywords.retain(|k| k != kw);
        self.db.send(DbOp::DeleteBlockedKeyword(kw.into()));
    }

    pub fn is_sponsor_allowed(&self, channel_id: &str) -> bool {
        !channel_id.is_empty()
            && self
                .data
                .sponsor_allowlist
                .iter()
                .any(|c| c.id == channel_id)
    }

    pub fn toggle_sponsor_allow(&mut self, id: &str, name: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        if self.is_sponsor_allowed(id) {
            self.data.sponsor_allowlist.retain(|c| c.id != id);
            self.db.send(DbOp::DeleteSponsorAllow(id.into()));
            false
        } else {
            let ch = BlockedChannel {
                id: id.into(),
                name: if name.trim().is_empty() {
                    id.into()
                } else {
                    name.trim().into()
                },
            };
            self.data.sponsor_allowlist.push(ch.clone());
            self.data
                .sponsor_allowlist
                .sort_by_key(|c| c.name.to_lowercase());
            self.db.send(DbOp::UpsertSponsorAllow(ch));
            true
        }
    }

    // ------------------------------------------------------------ RSS feed cache

    pub fn load_feed_cache(&self, channel_ids: &[String]) -> Vec<Video> {
        self.db.load_feed_cache(channel_ids)
    }

    pub fn load_feed_meta(&self) -> HashMap<String, FeedMeta> {
        self.db.load_feed_meta()
    }

    pub fn save_feed_cache(&self, channel_id: String, videos: Vec<Video>, meta: Option<FeedMeta>) {
        self.db.send(DbOp::SaveFeedCache {
            channel_id,
            videos,
            fetched_at: crate::util::now(),
            meta,
        });
    }
}

/// Profile ids name a folder, so only plain letters, digits, `-` and `_` are allowed.
fn safe_account_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn account_dir(root_dir: &Path, id: &str) -> PathBuf {
    // An odd id (from an edited accounts.json) never points outside "profiles".
    if id == "default" || !safe_account_id(id) {
        root_dir.to_path_buf()
    } else {
        root_dir.join("profiles").join(id)
    }
}

/// The folders of all profiles, also of one that is on the disk but not in the list: a password
/// covers those too, unless they are encrypted with one that is gone.
fn every_dir(root_dir: &Path, accounts: &[AccountMeta], key: Option<&Key>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let listed = accounts.iter().map(|a| account_dir(root_dir, &a.id));
    let found = std::fs::read_dir(root_dir.join("profiles"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| crate::db::can_be_read(p, key));
    for dir in [root_dir.to_path_buf()]
        .into_iter()
        .chain(listed)
        .chain(found)
    {
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// Reads the list of profiles. If a part of it can't be read, the profiles whose folders are
/// still there come back all the same, and a copy of the file is kept.
fn load_accounts(
    root_dir: &Path,
    key: Option<&Key>,
    read_only: bool,
    notes: &mut Vec<String>,
) -> AccountsFile {
    let path = root_dir.join("accounts.json");
    let bytes = match std::fs::read(&path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(Vec::new()),
    };
    let (mut reg, bad) = match &bytes {
        Some(b) => {
            let v = serde_json::from_slice(b).unwrap_or_default();
            crate::careful::read::<AccountsFile>(&v)
        }
        None => Default::default(),
    };
    let had = reg.accounts.len();
    reg.accounts
        .retain(|a| a.id == "default" || safe_account_id(&a.id));
    if bytes.is_some() && bad.is_empty() && reg.accounts.len() == had && had > 0 {
        return reg;
    }
    let found = |dir: &Path, id: &str, usual: &str| {
        crate::db::can_be_read(dir, key).then(|| {
            let data = Db::open(dir, true, key).1;
            let name = data.settings.name.trim();
            AccountMeta {
                id: id.into(),
                name: if name.is_empty() { usual } else { name }.into(),
                tint: data.settings.tint,
                bio: String::new(),
            }
        })
    };
    let before = reg.accounts.len();
    if !reg.accounts.iter().any(|a| a.id == "default") {
        if let Some(a) = found(root_dir, "default", "Default") {
            reg.accounts.insert(0, a);
        }
    }
    let mut ids: Vec<String> = std::fs::read_dir(root_dir.join("profiles"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|id| safe_account_id(id) && !reg.accounts.iter().any(|a| a.id == *id))
        .collect();
    ids.sort();
    for id in ids {
        let dir = account_dir(root_dir, &id);
        reg.accounts.extend(found(&dir, &id, "Profile"));
    }
    for a in &mut reg.accounts {
        if a.name.trim().is_empty() {
            a.name = "Profile".into();
        }
    }
    // Without a list and with one profile, this is a first start or an old library.
    if read_only || (bytes.is_none() && reg.accounts.len() <= 1) {
        return reg;
    }
    if let Some(b) = bytes.filter(|b| !b.is_empty()) {
        let _ = crate::vault::write_whole(&root_dir.join("accounts.json.unread"), &b);
    }
    if reg.active.is_empty() {
        reg.active = reg.accounts.first().map_or(String::new(), |a| a.id.clone());
    }
    let _ = write_accounts(root_dir, &reg);
    let back = reg.accounts.len() - before;
    notes.push(format!(
        "The list of profiles couldn't be read completely. {} found again by their folders. Check the names in Settings.",
        match back {
            0 => "None had to be".to_string(),
            1 => "One was".to_string(),
            n => format!("{n} were"),
        }
    ));
    reg
}

fn write_accounts(root_dir: &Path, file: &AccountsFile) -> Result<(), String> {
    let json = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root_dir)
        .and_then(|_| crate::vault::write_whole(&root_dir.join("accounts.json"), json.as_bytes()))
        .map_err(|e| e.to_string())
}

fn toggle(list: &mut Vec<Video>, v: &Video) -> bool {
    if list.iter().any(|x| x.id == v.id) {
        list.retain(|x| x.id != v.id);
        false
    } else {
        list.insert(0, v.clone());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "hometube-store-{tag}-{}-{}",
            crate::util::now_ms(),
            std::process::id()
        ))
    }

    #[test]
    fn remembers_between_starts() {
        let dir = tmp_dir("basic");
        let v = Video {
            id: "a".into(),
            length: 100,
            ..Default::default()
        };
        let mut s = Store::open(&dir, false, None);
        s.saw(&v, 0.0);
        s.set_pos("a", 50.0);
        assert!(s.toggle_liked(&v));
        s.save_if_needed(true);
        drop(s);

        let again = Store::open(&dir, false, None);
        assert!(again.is_liked("a"));
        assert_eq!(again.progress(&v), Some(0.5));
        assert_eq!(again.resume_at(&v), 50.0);
        assert_eq!(again.data.settings.zoom_clamped(), 1.0);
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zoom_defaults_clamps_and_persists() {
        let dir = tmp_dir("zoom");
        let mut s = Store::open(&dir, false, None);
        assert_eq!(s.data.settings.zoom_clamped(), 1.0);
        s.data.settings.zoom = 10.0;
        assert_eq!(s.data.settings.zoom_clamped(), ZOOM_MAX);
        s.data.settings.zoom = 0.1;
        assert_eq!(s.data.settings.zoom_clamped(), ZOOM_MIN);
        s.data.settings.zoom = f32::NAN;
        assert_eq!(s.data.settings.zoom_clamped(), 1.0);
        s.data.settings.zoom = 1.25;
        s.touch();
        s.save_if_needed(true);
        drop(s);

        let again = Store::open(&dir, false, None);
        assert_eq!(again.data.settings.zoom_clamped(), 1.25);
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn playlist_reordering_and_watch_state_persist() {
        let dir = tmp_dir("pl");
        let v1 = Video {
            id: "v1".into(),
            title: "First".into(),
            length: 120,
            ..Default::default()
        };
        let v2 = Video {
            id: "v2".into(),
            title: "Second".into(),
            length: 240,
            ..Default::default()
        };
        let mut s = Store::open(&dir, false, None);
        let pid = s.new_list_with_videos("My List", vec![v1.clone(), v2.clone()]);
        assert!(s.move_in_list(&pid, "v2", -1));
        s.rename_list(&pid, "Renamed List");

        assert!(!s.is_watched("v1"));
        s.set_watched(&v1, true);
        assert!(s.is_watched("v1"));
        assert_eq!(s.progress(&v1), Some(1.0));
        s.set_watched(&v1, false);
        assert!(!s.is_watched("v1"));
        s.set_watched(&v2, true);
        s.save_if_needed(true);
        drop(s);

        let again = Store::open(&dir, false, None);
        assert_eq!(again.data.lists[0].name, "Renamed List");
        assert_eq!(again.data.lists[0].videos[0].id, "v2");
        assert_eq!(again.data.lists[0].videos[1].id, "v1");
        assert!(again.is_watched("v2"));
        assert!(!again.is_watched("v1"));
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn blocking_keywords_channels_and_profiles_work() {
        let dir = tmp_dir("filter");
        let mut s = Store::open(&dir, false, None);
        s.block_channel("UCbad", "Spammer");
        assert!(s.add_blocked_keyword("clickbait"));
        assert!(!s.add_blocked_keyword("CLICKBAIT"));

        let bad_ch = Video {
            id: "1".into(),
            title: "Normal title".into(),
            author_id: "UCbad".into(),
            ..Default::default()
        };
        let bad_kw = Video {
            id: "2".into(),
            title: "TOP 10 ClickBait Moments".into(),
            author_id: "UCok".into(),
            ..Default::default()
        };
        let good = Video {
            id: "3".into(),
            title: "Rust Async Explained".into(),
            author_id: "UCok".into(),
            ..Default::default()
        };
        assert!(s.is_blocked_video(&bad_ch));
        assert!(s.is_blocked_video(&bad_kw));
        assert!(!s.is_blocked_video(&good));

        s.toggle_sub(Sub {
            id: "UCa".into(),
            name: "Alpha".into(),
            avatar: String::new(),
        });
        s.toggle_sub(Sub {
            id: "UCb".into(),
            name: "Beta".into(),
            avatar: String::new(),
        });
        let p = s.create_profile("Tech", 2);
        s.set_sub_in_profile(&p, "UCa", true);
        s.data.settings.active_profile = p.clone();
        s.touch();
        assert_eq!(s.active_subs().len(), 1);
        assert_eq!(s.active_subs()[0].id, "UCa");
        s.save_if_needed(true);
        drop(s);

        let again = Store::open(&dir, false, None);
        assert_eq!(again.data.profiles.len(), 1);
        assert_eq!(again.active_subs().len(), 1);
        assert!(again.is_blocked_video(&bad_kw));
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn isolated_multi_profile_accounts_switch_and_persist() {
        let dir = tmp_dir("accounts");
        let mut s = Store::open(&dir, false, None);
        s.toggle_sub(Sub {
            id: "UCmain".into(),
            name: "Main Channel".into(),
            avatar: String::new(),
        });
        s.new_list("Main List", None);
        s.save_if_needed(true);

        let work_id = s.create_account("Work", 3, "Coding & talks");
        assert!(s.switch_account(&work_id));
        assert!(s.data.subs.is_empty());
        assert!(s.data.lists.is_empty());
        s.toggle_sub(Sub {
            id: "UCwork".into(),
            name: "Work Channel".into(),
            avatar: String::new(),
        });
        s.save_if_needed(true);

        // Switch back to default: original data is untouched and Work's sub is isolated.
        assert!(s.switch_account("default"));
        assert_eq!(s.data.subs.len(), 1);
        assert_eq!(s.data.subs[0].id, "UCmain");
        assert_eq!(s.data.lists.len(), 1);

        // Switching to Work again restores Work's isolated data.
        assert!(s.switch_account(&work_id));
        assert_eq!(s.data.subs.len(), 1);
        assert_eq!(s.data.subs[0].id, "UCwork");

        // Deleting Work switches back to default and removes its directory.
        assert!(s.delete_account(&work_id));
        assert_eq!(s.active_account_id, "default");
        assert_eq!(s.accounts.len(), 1);
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_search_history_item_persists() {
        let dir = tmp_dir("search-del");
        let mut s = Store::open(&dir, false, None);
        s.searched("rust gui");
        s.searched("invidious api");
        s.searched("catppuccin");
        assert_eq!(s.data.searches.len(), 3);

        s.remove_search("invidious api");
        assert_eq!(s.data.searches, vec!["catppuccin", "rust gui"]);
        s.save_if_needed(true);
        drop(s);

        let again = Store::open(&dir, false, None);
        assert_eq!(again.data.searches, vec!["catppuccin", "rust gui"]);
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn searched_respects_keep_history_and_clear_history_clears_searches() {
        let dir = tmp_dir("search-privacy");
        let v = Video {
            id: "vid1".into(),
            title: "Sample".into(),
            length: 60,
            ..Default::default()
        };
        let mut s = Store::open(&dir, false, None);
        assert!(s.data.settings.keep_history);
        assert!(s.data.settings.hover_previews);
        assert!(!s.data.settings.hide_logo);
        assert!(!s.data.settings.sponsor_quiet);
        assert!(!s.data.settings.strict_server_only);
        assert!(s.data.settings.search_suggestions);

        // With keep_history == true, searches are recorded.
        s.searched("recorded query");
        assert_eq!(s.data.searches, vec!["recorded query"]);

        // With keep_history == false, searches are ignored and not persisted.
        s.data.settings.keep_history = false;
        s.touch();
        s.searched("ignored query");
        assert_eq!(s.data.searches, vec!["recorded query"]);

        // Re-enable keep_history, record watch history + another search, then clear_history.
        s.data.settings.keep_history = true;
        s.touch();
        s.saw(&v, 10.0);
        s.searched("second query");
        assert_eq!(s.data.history.len(), 1);
        assert_eq!(s.data.searches, vec!["second query", "recorded query"]);

        s.clear_history();
        assert!(s.data.history.is_empty());
        assert!(s.data.searches.is_empty());
        s.save_if_needed(true);
        drop(s);

        let again = Store::open(&dir, false, None);
        assert!(again.data.history.is_empty());
        assert!(again.data.searches.is_empty());
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reorder_in_list_moves_validates_and_persists() {
        let dir = tmp_dir("reorder");
        let v = |id: &str| Video {
            id: id.into(),
            title: id.into(),
            ..Default::default()
        };
        let mut s = Store::open(&dir, false, None);
        let pid = s.new_list_with_videos("Order", vec![v("a"), v("b"), v("c"), v("d")]);

        // Reject out-of-bounds, unknown list, and no-op moves.
        assert!(!s.reorder_in_list("missing", 0, 1));
        assert!(!s.reorder_in_list(&pid, 4, 1));
        assert!(!s.reorder_in_list(&pid, 1, 4));
        assert!(!s.reorder_in_list(&pid, 2, 2));

        // Move forward: a,b,c,d -> b,c,a,d
        assert!(s.reorder_in_list(&pid, 0, 2));
        let ids: Vec<&str> = s.data.lists[0]
            .videos
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(ids, vec!["b", "c", "a", "d"]);

        // Move backward: b,c,a,d -> b,d,c,a
        assert!(s.reorder_in_list(&pid, 3, 1));
        let ids: Vec<&str> = s.data.lists[0]
            .videos
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(ids, vec!["b", "d", "c", "a"]);

        s.save_if_needed(true);
        drop(s);

        let again = Store::open(&dir, false, None);
        let ids: Vec<&str> = again.data.lists[0]
            .videos
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(ids, vec!["b", "d", "c", "a"]);
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn is_in_list_and_is_saved_anywhere_track_later_and_lists() {
        let dir = tmp_dir("saved-anywhere");
        let v1 = Video {
            id: "v1".into(),
            ..Default::default()
        };
        let v2 = Video {
            id: "v2".into(),
            ..Default::default()
        };
        let v3 = Video {
            id: "v3".into(),
            ..Default::default()
        };
        let mut s = Store::open(&dir, false, None);
        let pid = s.new_list("Favorites", Some(&v2));
        assert!(s.find_list_by_name("  favorites  ").is_some());
        assert!(s.find_list_by_name("Other").is_none());

        s.toggle_later(&v1);
        assert!(s.is_later("v1"));
        assert!(s.is_saved_anywhere("v1"));
        assert!(!s.is_in_list(&pid, "v1"));

        assert!(s.is_in_list(&pid, "v2"));
        assert!(s.is_saved_anywhere("v2"));
        assert!(!s.is_later("v2"));

        assert!(!s.is_saved_anywhere(&v3.id));
        assert!(!s.is_in_list(&pid, &v3.id));

        s.toggle_later(&v1);
        assert!(!s.is_saved_anywhere("v1"));

        s.toggle_in_list(&pid, &v2);
        assert!(!s.is_in_list(&pid, "v2"));
        assert!(!s.is_saved_anywhere("v2"));

        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_remote_playlist_creates_then_merges_without_duplicates() {
        let dir = tmp_dir("remote-pl");
        let v = |id: &str| Video {
            id: id.into(),
            title: id.into(),
            ..Default::default()
        };
        let mut s = Store::open(&dir, false, None);

        let (id1, added1, merged1) = s.save_remote_playlist("  Rust Talks  ", vec![v("a"), v("b")]);
        assert!(!merged1);
        assert_eq!(added1, 2);

        let (id2, added2, merged2) =
            s.save_remote_playlist("rust talks", vec![v("b"), v("c"), v("a"), v("d")]);
        assert!(merged2);
        assert_eq!(id1, id2);
        assert_eq!(added2, 2);

        // Saving identical items again adds zero and stays merged.
        let (id3, added3, merged3) = s.save_remote_playlist("RUST TALKS", vec![v("a"), v("c")]);
        assert!(merged3);
        assert_eq!(id1, id3);
        assert_eq!(added3, 0);

        s.save_if_needed(true);
        drop(s);

        let again = Store::open(&dir, false, None);
        assert_eq!(again.data.lists.len(), 1);
        assert_eq!(again.data.lists[0].name, "Rust Talks");
        let ids: Vec<&str> = again.data.lists[0]
            .videos
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(ids, vec!["a", "b", "c", "d"]);
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_live_on_watch_later_and_come_back_with_undo() {
        let dir = tmp_dir("notes");
        let v = |id: &str| Video {
            id: id.into(),
            title: id.into(),
            ..Default::default()
        };
        let mut s = Store::open(&dir, false, None);
        s.toggle_later(&v("a"));
        s.toggle_later(&v("b"));
        s.toggle_later(&v("c"));
        assert!(!s.add_note(&v("b"), 62.0, " the good part "));
        assert!(!s.add_note(&v("b"), -1.0, "show this to Sam"));
        assert!(
            s.add_note(&v("d"), 3.0, "new"),
            "saving a note saves the video"
        );
        let notes = s.notes_of("b");
        assert_eq!(
            (notes[0].at, notes[1].text.as_str()),
            (-1.0, "the good part")
        );

        s.removed = None;
        s.remove_from_saved("later", "b");
        assert!(s.notes_of("b").is_empty());
        let gone = s.removed.take().unwrap();
        s.put_back(gone);
        drop(s);
        let mut s = Store::open(&dir, false, None);
        let ids: Vec<_> = s.data.later.iter().map(|v| v.id.clone()).collect();
        assert_eq!(ids, ["d", "c", "b", "a"], "back in its old place");
        assert_eq!(s.notes_of("b").len(), 2);

        let id = s.notes_of("b")[1].id.clone();
        s.edit_note(&id, 65.0, "better");
        assert_eq!(s.notes_of("b")[1].text, "better");
        s.delete_note(&id);
        assert_eq!(s.notes_of("b").len(), 1);
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_password_covers_every_profile() {
        let dir = tmp_dir("password");
        let mut s = Store::open(&dir, false, None);
        s.new_list("Mine", None);
        let other = s.create_account("Other", 1, "");
        let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
        s.set_password(new).unwrap();
        s.new_list("Later", None);
        let third = s.create_account("Third", 1, "");
        assert!(s.switch_account(&other));
        s.new_list("Theirs", None);
        drop(s);
        for d in [
            dir.clone(),
            account_dir(&dir, &other),
            account_dir(&dir, &third),
        ] {
            assert!(!d.join("library.db").exists(), "{d:?}");
            assert!(d.join("library.vault").exists(), "{d:?}");
        }
        let key = crate::vault::unlock(&dir, "a password").unwrap();
        let mut s = Store::open(&dir, false, Some(key));
        assert_eq!(s.data.lists[0].name, "Theirs");
        assert_eq!(s.account_counts("default").1, 2);
        s.remove_password().unwrap();
        assert!(!crate::vault::is_locked(&dir));
        s.new_list("After", None);
        drop(s);
        let mut s = Store::open(&dir, false, None);
        assert_eq!(s.data.lists.len(), 2);
        assert!(s.switch_account("default"));
        assert_eq!(s.data.lists.len(), 2);
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two profiles with something in each, the second one in use.
    fn two_profiles(dir: &Path) -> String {
        let mut s = Store::open(dir, false, None);
        s.new_list("Mine", None);
        let other = s.create_account("Other", 1, "");
        assert!(s.switch_account(&other));
        s.data.settings.strict_server_only = true;
        s.touch();
        s.new_list("Theirs", None);
        s.save_if_needed(true);
        other
    }

    /// Both libraries are whole, with the lock as it is now, and nothing says otherwise.
    fn all_there(dir: &Path, password: &str) -> Result<(), String> {
        let key = crate::vault::is_locked(dir)
            .then(|| crate::vault::unlock(dir, password).map_err(|e| format!("{e:?}")))
            .transpose()?;
        let mut s = Store::open(dir, false, key);
        for want in ["Theirs", "Mine"] {
            let id = match want {
                "Mine" => "default".to_string(),
                _ => s.accounts[1].id.clone(),
            };
            s.switch_account(&id);
            let lists: Vec<_> = s.data.lists.iter().map(|l| l.name.clone()).collect();
            if s.unsaved() || lists != [want] {
                return Err(format!("{want}: {lists:?}, unsaved {}", s.unsaved()));
            }
        }
        Ok(())
    }

    fn set_password(s: &mut Store, dir: &Path) -> Result<(), String> {
        let new = crate::vault::prepare(dir, "a password", &Default::default())?;
        s.set_password(new)
    }

    /// A folder where a file has to be written, as a full disk would stop it.
    fn in_the_way(file: &Path) -> PathBuf {
        let mut name = file.file_name().unwrap().to_os_string();
        name.push(".tmp");
        let p = file.with_file_name(name);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn a_password_that_cannot_be_set_loses_nothing() {
        let dir = tmp_dir("nopass");
        let other = two_profiles(&dir);
        let theirs = account_dir(&dir, &other);
        // Room for the first profile but not the second, nor to undo the first.
        let a = in_the_way(&theirs.join("library.vault"));
        let b = in_the_way(&dir.join("library.db"));
        let mut s = Store::open(&dir, false, None);
        let said = set_password(&mut s, &dir);
        // Room again, and the app goes on being used.
        std::fs::remove_dir(a).unwrap();
        std::fs::remove_dir(b).unwrap();
        s.searched("something");
        drop(s);
        for start in 1..=2 {
            assert_eq!(all_there(&dir, "a password"), Ok(()), "start {start}");
        }
        assert!(said.is_err());
        assert!(!crate::vault::is_locked(&dir), "it said no");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The lock is there but the library isn't encrypted yet, and there is no room for that:
    /// how an older HomeTube left it when it was cut off.
    #[test]
    fn a_library_without_room_to_encrypt_it_still_opens() {
        let dir = tmp_dir("noroom");
        two_profiles(&dir);
        let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
        new.save(&dir).unwrap();
        let block = in_the_way(&dir.join("library.vault"));
        assert_eq!(all_there(&dir, "a password"), Ok(()), "no room");
        std::fs::remove_dir(&block).unwrap();
        assert_eq!(all_there(&dir, "a password"), Ok(()), "room again");
        assert_eq!(all_there(&dir, "a password"), Ok(()), "once more");
        assert!(!dir.join("library.db").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Cut off after each step of setting and of removing a password.
    #[test]
    fn a_cut_off_password_change_leaves_everything() {
        use crate::db::{decrypt_dir, drop_readable, forget_vault, seal_dir};
        for steps in 0..=12 {
            let dir = tmp_dir(&format!("cut{steps}"));
            let other = two_profiles(&dir);
            let theirs = account_dir(&dir, &other);
            let dirs = [&dir, &theirs];
            let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
            let mut left = steps;
            let mut step = |f: &dyn Fn() -> Result<(), String>| {
                if left > 0 {
                    left -= 1;
                    f().unwrap();
                }
            };
            step(&|| seal_dir(dirs[0], &new.key));
            step(&|| seal_dir(dirs[1], &new.key));
            step(&|| new.save(&dir));
            step(&|| drop_readable(dirs[0]));
            step(&|| drop_readable(dirs[1]));
            step(&|| decrypt_dir(dirs[0], &new.key));
            step(&|| decrypt_dir(dirs[1], &new.key));
            step(&|| std::fs::remove_file(dir.join("lock.json")).map_err(|e| e.to_string()));
            step(&|| crate::vault::remove(&dir));
            step(&|| {
                forget_vault(dirs[0]);
                Ok(())
            });
            step(&|| {
                forget_vault(dirs[1]);
                Ok(())
            });
            assert_eq!(all_there(&dir, "a password"), Ok(()), "after {steps} steps");
            assert_eq!(all_there(&dir, "a password"), Ok(()), "{steps}, again");
            if crate::vault::is_locked(&dir) {
                let left = dirs.iter().any(|d| d.join("library.db").exists());
                assert!(!left, "readable after {steps} steps");
            } else {
                // And a password can be set from there.
                let mut s = Store::open(&dir, false, None);
                assert_eq!(set_password(&mut s, &dir), Ok(()), "after {steps} steps");
                drop(s);
                assert_eq!(
                    all_there(&dir, "a password"),
                    Ok(()),
                    "{steps}, new password"
                );
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// An encrypted library from an earlier password, left behind when that was removed.
    #[test]
    fn a_left_over_encrypted_library_is_no_obstacle() {
        let dir = tmp_dir("leftover");
        two_profiles(&dir);
        let mut s = Store::open(&dir, false, None);
        set_password(&mut s, &dir).unwrap();
        let old = std::fs::read(dir.join("library.vault")).unwrap();
        s.remove_password().unwrap();
        drop(s);
        std::fs::write(dir.join("library.vault"), &old).unwrap();
        let mut s = Store::open(&dir, false, None);
        assert_eq!(set_password(&mut s, &dir), Ok(()));
        drop(s);
        assert_eq!(all_there(&dir, "a password"), Ok(()));

        // The same where an older HomeTube already locked the person out.
        let mut s = Store::open(&dir, false, crate::vault::unlock(&dir, "a password").ok());
        s.remove_password().unwrap();
        drop(s);
        std::fs::write(dir.join("library.vault"), &old).unwrap();
        let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
        new.save(&dir).unwrap();
        assert_eq!(all_there(&dir, "a password"), Ok(()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_password_that_cannot_be_removed_leaves_nothing_readable() {
        let dir = tmp_dir("stays");
        let other = two_profiles(&dir);
        let mut s = Store::open(&dir, false, None);
        set_password(&mut s, &dir).unwrap();
        let theirs = account_dir(&dir, &other);
        let block = in_the_way(&theirs.join("library.db"));
        assert!(s.remove_password().is_err());
        assert!(s.has_password() && !s.unsaved());
        drop(s);
        assert!(!dir.join("library.db").exists(), "the one already done");
        std::fs::remove_dir(block).unwrap();
        // Half a file from an older HomeTube that was cut off here.
        std::fs::write(theirs.join("library.db.tmp"), "SQLite format 3").unwrap();
        assert_eq!(all_there(&dir, "a password"), Ok(()));
        assert!(!theirs.join("library.db.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Somebody put an old copy back while a password was set.
    #[test]
    fn a_readable_library_beside_the_encrypted_one_is_kept_encrypted() {
        let dir = tmp_dir("beside");
        let mut s = Store::open(&dir, false, None);
        s.new_list("From the copy", None);
        s.save_if_needed(true);
        drop(s);
        let old = std::fs::read(dir.join("library.db")).unwrap();
        let mut s = Store::open(&dir, false, None);
        set_password(&mut s, &dir).unwrap();
        s.new_list("Newer", None);
        drop(s);
        std::fs::write(dir.join("library.db"), old).unwrap();
        let key = crate::vault::unlock(&dir, "a password").unwrap();
        let s = Store::open(&dir, false, Some(key));
        assert_eq!(s.data.lists.len(), 2);
        assert!(!s.to_say.is_empty(), "and says so");
        assert!(!dir.join("library.db").exists());
        let kept = copies(&dir);
        let found = kept.iter().filter(|n| n.starts_with("found-")).count();
        assert_eq!(found, 1);
        assert!(kept.iter().all(|n| n.ends_with(".vault")));
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_was_there_before_a_restore_is_kept() {
        for password in [false, true] {
            let dir = tmp_dir("restore");
            let mut s = Store::open(&dir, false, None);
            s.new_list("Before", None);
            if password {
                set_password(&mut s, &dir).unwrap();
            }
            let mut new = Data::default();
            new.searches.push("from the backup".into());
            // Today's copy is made meanwhile, and isn't what this is about.
            assert!(s.all_saved());
            let _ = std::fs::remove_dir_all(dir.join("backups"));
            // Nowhere to put the copy: then nothing is replaced.
            std::fs::write(dir.join("backups"), "").unwrap();
            assert!(s.replace_all(new.clone()).is_err());
            assert_eq!(s.data.lists.len(), 1);
            std::fs::remove_file(dir.join("backups")).unwrap();

            s.replace_all(new).unwrap();
            assert_eq!((s.data.lists.len(), s.data.searches.len()), (0, 1));
            // Today's own copy may be there or on its way, too.
            let kept = copies(&dir);
            let copy = kept.iter().find(|n| n.starts_with("before-restore"));
            let copy = dir.join("backups").join(copy.unwrap());
            let raw = std::fs::read(&copy).unwrap();
            assert_eq!(raw.windows(6).any(|w| w == b"Before"), !password);
            // And it can be restored in turn.
            let text = backups::read(&copy, s.key().as_ref()).unwrap();
            s.replace_all(crate::import::parse_backup_json(&text).unwrap())
                .unwrap();
            drop(s);
            let key = password.then(|| crate::vault::unlock(&dir, "a password").unwrap());
            let s = Store::open(&dir, false, key);
            assert_eq!(s.data.lists[0].name, "Before");
            let kept = copies(&dir);
            let before = kept.iter().filter(|n| n.starts_with("before-restore"));
            assert_eq!(before.count(), 2);
            drop(s);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Runs SQL on a library that isn't open.
    fn sql(dir: &Path, text: &str) {
        let c = rusqlite::Connection::open(dir.join("library.db")).unwrap();
        c.execute_batch(text).unwrap();
    }

    #[test]
    fn one_bad_setting_costs_only_itself() {
        let dir = tmp_dir("badset");
        let mut s = Store::open(&dir, false, None);
        s.data.settings.theme = "nord".into();
        s.data.settings.proxy = "socks5h://127.0.0.1:9050".into();
        s.data.settings.strict_server_only = true;
        s.data.settings.keep_history = false;
        s.data.settings.dl.height = 720;
        s.touch();
        s.save_if_needed(true);
        drop(s);
        let set = |key: &str, value: &str| {
            sql(
                &dir,
                &format!("UPDATE settings SET value = json_set(value, '$.{key}', json('{value}')) WHERE key = 'app'"),
            )
        };
        for (key, value) in [
            ("zoom", "null"),
            ("zoom", "1e300"),
            ("quality", "\"best\""),
            ("dl.container", "4"),
        ] {
            set(key, value);
            let mut s = Store::open(&dir, false, None);
            let st = &s.data.settings;
            assert_eq!(st.theme, "nord", "{key}: {value}");
            assert_eq!(st.proxy, "socks5h://127.0.0.1:9050");
            assert!(st.strict_server_only && !st.keep_history);
            assert_eq!((st.zoom, st.quality, st.dl.height), (1.0, 1080, 720));
            assert!(!s.to_say.is_empty(), "and it is said");
            assert!(s.to_say[0].contains(key));
            s.save_if_needed(true);
            drop(s);
            let again = Store::open(&dir, false, None);
            assert!(again.to_say.is_empty(), "but only once");
            assert_eq!(again.data.settings.theme, "nord");
        }
        let c = rusqlite::Connection::open(dir.join("library.db")).unwrap();
        let copy: String = c
            .query_row(
                "SELECT value FROM settings WHERE key = 'app-unread'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(copy.contains("\"container\":4"), "what was there is kept");
        drop(c);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_cannot_be_read_is_never_less_private() {
        for (json, all) in [
            (r#"{"proxy": 9050, "theme": "nord"}"#, false),
            (r#"{"proxy": null, "theme": "nord"}"#, false),
            (r#"{"proxy": "socks5h://127.0.0.1:90"#, true),
            ("7", true),
            ("", true),
        ] {
            let (s, bad) = Settings::read(json);
            assert!(!bad.is_empty());
            assert!(
                crate::net::validate_proxy(&s.proxy).is_err(),
                "{json} became {:?}",
                s.proxy
            );
            assert_eq!(s.strict_server_only && !s.keep_history, all, "{json}");
            assert_eq!(s.lock_after > 0, all, "{json}");
        }
        let (s, _) = Settings::read(
            r#"{"strict_server_only": 1, "keep_history": "no", "lock_after": -1, "discord": 0}"#,
        );
        assert!(s.strict_server_only && !s.keep_history && !s.discord);
        assert_eq!((s.lock_after, s.proxy.as_str()), (5, ""));
        // Nothing is wrong with what isn't there.
        assert_eq!(Settings::read("{}"), (Settings::default(), Vec::new()));
    }

    #[test]
    fn profiles_come_back_when_their_list_is_damaged() {
        let dir = tmp_dir("badacc");
        let other = two_profiles(&dir);
        let list = dir.join("accounts.json");
        let good = std::fs::read_to_string(&list).unwrap();
        let bad_tint = good.replacen("\"tint\": 1", "\"tint\": -1", 1);
        assert_ne!(good, bad_tint);
        for damaged in [&bad_tint, "{ \"active\": \"acc", "", "[]", "null"] {
            std::fs::write(&list, damaged).unwrap();
            let mut s = Store::open(&dir, false, None);
            let ids: Vec<_> = s.accounts.iter().map(|a| a.id.clone()).collect();
            assert_eq!(ids, ["default".to_string(), other.clone()], "{damaged}");
            assert_eq!(s.accounts[1].name, "Other", "{damaged}");
            assert!(!s.to_say.is_empty());
            s.switch_account(&other);
            assert_eq!(s.data.lists[0].name, "Theirs");
            drop(s);
            if !damaged.is_empty() {
                let copy = std::fs::read_to_string(dir.join("accounts.json.unread")).unwrap();
                assert_eq!(copy, *damaged);
            }
            assert!(Store::open(&dir, false, None).to_say.is_empty());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_list_of_profiles_that_could_not_be_saved_is_tried_again() {
        let dir = tmp_dir("listagain");
        let mut s = Store::open(&dir, false, None);
        let block = in_the_way(&dir.join("accounts.json"));
        s.create_account("Other", 1, "");
        assert!(s.trouble().is_some() && s.waiting());
        std::fs::remove_dir(block).unwrap();
        s.save_if_needed(true);
        assert!(s.trouble().is_none());
        drop(s);
        assert_eq!(Store::open(&dir, false, None).accounts.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_library_goes_on_with_what_is_left() {
        for password in [false, true] {
            let dir = tmp_dir("mend");
            let mut s = Store::open(&dir, false, None);
            for i in 0..200 {
                s.toggle_sub(Sub {
                    id: format!("UC{i}"),
                    ..Default::default()
                });
            }
            s.searched("a word");
            assert!(s.all_saved());
            drop(s);
            sql(&dir, "DROP TABLE searches;");
            if password {
                // The encrypted one holds the same damage.
                let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
                crate::db::seal_dir(&dir, &new.key).unwrap();
                new.save(&dir).unwrap();
                crate::db::drop_readable(&dir).unwrap();
            }
            let key = || password.then(|| crate::vault::unlock(&dir, "a password").unwrap());
            let mut s = Store::open(&dir, false, key());
            assert_eq!(s.closed(), Some(&Trouble::Damaged));
            assert_eq!(s.data.subs.len(), 200, "what can be read is shown");
            s.mend(None).unwrap();
            assert!(!s.unsaved());
            s.new_list("After", None);
            drop(s);
            let kept = std::fs::read_dir(dir.join("backups")).unwrap().count();
            assert!(kept > 0, "the damaged file is kept");
            let s = Store::open(&dir, false, key());
            assert!(!s.unsaved());
            assert_eq!((s.data.subs.len(), s.data.lists.len()), (200, 1));
            assert_eq!(dir.join("library.db").exists(), !password);
            drop(s);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    fn copies(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(dir.join("backups"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        out.sort();
        out
    }

    #[test]
    fn a_copy_a_day_is_kept_and_can_take_the_place_of_a_lost_library() {
        for password in [false, true] {
            let dir = tmp_dir("daily");
            let mut s = Store::open(&dir, false, None);
            s.new_list("Mine", None);
            s.data.settings.proxy = "socks5h://127.0.0.1:9050".into();
            s.touch();
            assert!(s.all_saved());
            drop(s);
            assert!(copies(&dir).is_empty(), "nothing in it yet");
            // Older ones, of which the oldest have to go.
            std::fs::create_dir_all(dir.join("backups")).unwrap();
            for day in 10..17 {
                let old = dir.join(format!("backups/library-2020-01-{day}-101500-1.json"));
                std::fs::write(old, "{}").unwrap();
            }
            for _ in 0..3 {
                drop(Store::open(&dir, false, None));
            }
            let names = copies(&dir);
            assert_eq!(names.len(), 5, "{names:?}");
            assert_eq!(names.iter().filter(|n| n.contains("-2020-")).count(), 4);
            assert!(names[0].contains("2020-01-13"), "{names:?}");
            let mut file = "library.db";
            if password {
                let mut s = Store::open(&dir, false, None);
                set_password(&mut s, &dir).unwrap();
                drop(s);
                file = "library.vault";
                assert!(copies(&dir).iter().all(|n| n.ends_with(".vault")));
                for e in std::fs::read_dir(dir.join("backups")).unwrap().flatten() {
                    let raw = std::fs::read(e.path()).unwrap();
                    assert!(!raw.windows(4).any(|w| w == b"Mine" || w == b"9050"));
                }
            }
            let key = || password.then(|| crate::vault::unlock(&dir, "a password").unwrap());
            std::fs::remove_file(dir.join(file)).unwrap();
            let mut s = Store::open(&dir, false, key());
            assert_eq!(s.closed(), Some(&Trouble::Missing));
            assert!(s.proxy_lost(), "nobody knows whether there was one");
            assert!(!dir.join(file).exists(), "nothing begins without asking");
            let (copy, day) = s.newest_copy().unwrap();
            assert!(day.starts_with("20") && !day.starts_with("2020"), "{day}");
            s.mend(Some(&copy)).unwrap();
            assert_eq!(s.data.lists[0].name, "Mine");
            assert_eq!(s.data.settings.proxy, "socks5h://127.0.0.1:9050");
            drop(s);
            let s = Store::open(&dir, false, key());
            assert!(!s.unsaved());
            assert_eq!(s.data.lists[0].name, "Mine");
            drop(s);
            if password {
                let mut s = Store::open(&dir, false, key());
                s.remove_password().unwrap();
                assert!(copies(&dir).iter().all(|n| n.ends_with(".json")));
                assert!(s.newest_copy().is_some());
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn what_is_deleted_from_the_history_goes_from_the_copies_too() {
        for password in [false, true] {
            let dir = tmp_dir("forget");
            let mut s = Store::open(&dir, false, None);
            for id in ["aaaaaaaaaaa", "bbbbbbbbbbb"] {
                s.saw(
                    &Video {
                        id: id.into(),
                        ..Default::default()
                    },
                    5.0,
                );
            }
            s.searched("first word");
            s.searched("second word");
            s.new_list("Mine", None);
            if password {
                set_password(&mut s, &dir).unwrap();
            }
            drop(s);
            let key = || password.then(|| crate::vault::unlock(&dir, "a password").unwrap());
            drop(Store::open(&dir, false, key()));
            let copy = || {
                let name = &copies(&dir)[0];
                let text = backups::read(&dir.join("backups").join(name), key().as_ref());
                crate::import::parse_backup_json(&text.unwrap()).unwrap()
            };
            assert_eq!((copy().history.len(), copy().searches.len()), (2, 2));
            let mut s = Store::open(&dir, false, key());
            s.forget_seen("aaaaaaaaaaa");
            s.remove_search("first word");
            drop(s);
            let c = copy();
            assert_eq!(c.history.len(), 1);
            assert_eq!(c.history[0].video.id, "bbbbbbbbbbb");
            assert_eq!(c.searches, ["second word"]);
            let mut s = Store::open(&dir, false, key());
            s.clear_history();
            assert!(s.all_saved());
            assert!(copy().history.is_empty() && copy().searches.is_empty());
            assert_eq!(copy().lists.len(), 1, "the rest stays");
            drop(s);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// The app asks for `closed` after every switch, and says what it finds.
    #[test]
    fn a_profile_that_cannot_be_opened_is_known_after_switching() {
        let dir = tmp_dir("blockedprofile");
        let mut s = Store::open(&dir, false, None);
        s.new_list("Mine", None);
        let other = s.create_account("Other", 1, "");
        let file = account_dir(&dir, &other).join("library.db");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(&file).unwrap();
        s.switch_account(&other);
        assert!(matches!(s.closed(), Some(Trouble::Blocked(_))));
        s.switch_account("default");
        assert_eq!(s.closed(), None);
        assert_eq!(s.data.lists[0].name, "Mine");
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_video_keeps_its_place_the_second_time_too() {
        let dir = tmp_dir("again");
        let mut s = Store::open(&dir, false, None);
        let v = Video {
            id: "aaaaaaaaaaa".into(),
            length: 1000,
            ..Default::default()
        };
        s.saw(&v, 0.0);
        s.set_pos(&v.id, 400.0);
        assert_eq!(s.resume_at(&v), 400.0);
        s.set_pos(&v.id, 1000.0);
        assert!(s.is_watched(&v.id));
        assert_eq!(s.resume_at(&v), 0.0, "from the beginning after the end");
        s.set_pos(&v.id, 920.0);
        assert_eq!(s.resume_at(&v), 0.0, "stopped during the credits");
        // The second time.
        s.saw(&v, 0.0);
        s.set_pos(&v.id, 300.0);
        assert_eq!(s.resume_at(&v), 300.0);
        assert!(s.is_watched(&v.id), "it stays marked as watched");
        drop(s);
        let s = Store::open(&dir, false, None);
        assert_eq!(s.resume_at(&v), 300.0);
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_saved_volume_stays_as_loud_as_it_was() {
        let read = |json: &str| Settings::read(json).0;
        let old = read(r#"{"volume":0.66}"#);
        assert!((old.volume - 0.2875).abs() < 0.001, "{}", old.volume);
        // Only once.
        let again = read(&serde_json::to_string(&old).unwrap());
        assert_eq!(again.volume, old.volume);
        assert_eq!(read(r#"{"volume":1.0}"#).volume, 1.0);
        assert_eq!(read(r#"{"volume":2.0,"volume_boost":true}"#).volume, 2.0);
        assert_eq!(read("{}").volume, 1.0);
        // Also when something else in there can't be read.
        let odd = read(r#"{"volume":0.5,"zoom":null}"#);
        assert_eq!(odd.volume, 0.125);
        let v = serde_json::json!({ "settings": { "volume": 0.5 }, "subs": [] });
        assert_eq!(crate::db::read_json(v).settings.volume, 0.125);
    }
}
