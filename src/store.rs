//! Everything the app remembers, kept locally in SQLite (`library.db`) on this computer.

use crate::api::Video;
use crate::db::{Db, DbOp, FeedMeta};
use crate::sponsor::KINDS;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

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

pub const ZOOM_MIN: f32 = 0.5;
pub const ZOOM_MAX: f32 = 2.0;
pub const ZOOM_STEPS: [f32; 9] = [0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];
pub const ZOOM_CHOICES: [f32; 7] = [0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75];

pub const LANDINGS: [(&str, &str); 5] = [
    ("home", "Home"),
    ("subscriptions", "Subscriptions"),
    ("playlists", "Playlists"),
    ("later", "Watch later"),
    ("history", "History"),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub server: String,
    /// Optional backup Invidious servers tried in order if the primary server fails.
    pub fallback_servers: Vec<String>,
    /// Optional HTTP / SOCKS5 / Tor proxy URL (e.g., `socks5://127.0.0.1:9050`).
    pub proxy: String,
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
    pub volume: f32,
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
    /// What to do per kind of segment, where it differs from the usual.
    pub sponsor: BTreeMap<String, u8>,
    pub sponsor_server: String,
    // Audio & player power-user settings
    pub audio_lang: String,
    pub audio_only: bool,
    pub volume_boost: bool,
    pub normalize_audio: bool,
    pub caption_lang: String,
    pub caption_size: u32,
    pub caption_bg: u8,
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
    /// Default page on startup: "home", "subscriptions", "playlists", "later", "history".
    pub landing: String,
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
}

impl Settings {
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
            rss_feeds: true,
            dark: true,
            theme: "youtube-dark".into(),
            accent: 0,
            zoom: 1.0,
            guide_open: true,
            quality: 1080,
            autoplay: true,
            volume: 1.0,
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
            sponsor: BTreeMap::new(),
            sponsor_server: crate::sponsor::SERVER.into(),
            audio_lang: String::new(),
            audio_only: false,
            volume_boost: false,
            normalize_audio: false,
            caption_lang: "en".into(),
            caption_size: 40,
            caption_bg: 75,
            ext_player: "mpv".into(),
            ext_player_args: String::new(),
            screenshot_dir: String::new(),
            screenshot_copy: false,
            dearrow: false,
            dearrow_titles: true,
            dearrow_title_case: false,
            dearrow_thumbs: true,
            dearrow_server: crate::sponsor::SERVER.into(),
            hide_related: false,
            hide_comments: false,
            hide_chat: false,
            hide_views: false,
            hide_likes: false,
            hide_subs: false,
            hide_explore: false,
            landing: "home".into(),
            active_profile: String::new(),
            download_dir: String::new(),
            dl: Default::default(),
            dl_ask: true,
            dl_at_once: 2,
            dl_limit: 0,
            dl_browser: String::new(),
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
}

pub struct Store {
    pub data: Data,
    root_dir: PathBuf,
    dir: PathBuf,
    db: Db,
    read_only: bool,
    settings_dirty: bool,
    pub active_account_id: String,
    pub accounts: Vec<AccountMeta>,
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
    pub fn open(root_dir: &Path, read_only: bool) -> Self {
        let mut reg = load_accounts_file(root_dir);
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
        let dir = account_dir(root_dir, &reg.active);
        let (db, data) = Db::open(&dir, read_only);
        // Sync default account display name/tint if user previously customized their profile.
        if let Some(a) = reg.accounts.iter_mut().find(|a| a.id == reg.active) {
            if !data.settings.name.trim().is_empty() && a.name == "Default" {
                a.name = data.settings.name.trim().into();
            }
            if a.tint == 0 && data.settings.tint != 0 {
                a.tint = data.settings.tint;
            }
        }
        Self {
            data,
            root_dir: root_dir.to_path_buf(),
            dir,
            db,
            read_only,
            settings_dirty: false,
            active_account_id: reg.active,
            accounts: reg.accounts,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn account_dir_for(&self, id: &str) -> PathBuf {
        account_dir(&self.root_dir, id)
    }

    pub fn active_account(&self) -> Option<&AccountMeta> {
        self.accounts.iter().find(|a| a.id == self.active_account_id)
    }

    fn save_accounts_registry(&self) {
        if self.read_only {
            return;
        }
        let _ = std::fs::create_dir_all(&self.root_dir);
        let file = AccountsFile {
            active: self.active_account_id.clone(),
            accounts: self.accounts.clone(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&file) {
            let tmp = self.root_dir.join("accounts.json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, self.root_dir.join("accounts.json"));
            }
        }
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
            let (db, _) = Db::open(&dir, false);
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
        self.save_if_needed(true);
        let dir = account_dir(&self.root_dir, id);
        let (db, mut data) = Db::open(&dir, self.read_only);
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
        self.save_accounts_registry();
        true
    }

    /// Deletes a profile and its isolated data directory. Cannot delete the last remaining profile.
    pub fn delete_account(&mut self, id: &str) -> bool {
        if self.accounts.len() <= 1 || id == "default" {
            return false;
        }
        if id == self.active_account_id {
            let fallback = self
                .accounts
                .iter()
                .find(|a| a.id != id)
                .map(|a| a.id.clone())
                .unwrap_or_else(|| "default".into());
            self.switch_account(&fallback);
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
        let (_, data) = Db::open(&dir, true);
        (data.subs.len(), data.lists.len(), data.history.len())
    }

    /// Marks settings as modified; queued to SQLite asynchronously.
    pub fn touch(&mut self) {
        if !self.read_only {
            self.settings_dirty = true;
        }
    }

    pub fn save_if_needed(&mut self, now: bool) {
        if self.read_only {
            return;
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

    pub fn waiting(&self) -> bool {
        self.settings_dirty && !self.read_only
    }

    /// Replaces the entire library (e.g. after restoring a backup).
    pub fn replace_all(&mut self, data: Data) {
        self.data = data;
        self.settings_dirty = false;
        self.db.send(DbOp::ReplaceAll(Box::new(self.data.clone())));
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
            self.db.send(DbOp::UpsertSub(sub.clone(), crate::util::now()));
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
        if toggle(&mut self.data.later, v) {
            self.db
                .send(DbOp::UpsertLater(v.clone(), crate::util::now()));
            true
        } else {
            self.db.send(DbOp::DeleteLater(v.id.clone()));
            false
        }
    }

    pub fn remove_from_saved(&mut self, list: &str, video_id: &str) {
        match list {
            "later" => {
                self.data.later.retain(|v| v.id != video_id);
                self.db.send(DbOp::DeleteLater(video_id.into()));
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
        } else if let Some(h) = self.data.history.iter_mut().find(|h| h.video.id == video.id) {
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
        if h.watched {
            return 0.0;
        }
        let len = v.length.max(h.video.length) as f64;
        if h.pos > 10.0 && h.pos < len * 0.95 {
            h.pos
        } else {
            0.0
        }
    }

    pub fn searched(&mut self, q: &str) {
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
        self.data
            .blocked_keywords
            .sort_by_key(|k| k.to_lowercase());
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

    pub fn save_feed_cache(
        &self,
        channel_id: String,
        videos: Vec<Video>,
        meta: Option<FeedMeta>,
    ) {
        self.db.send(DbOp::SaveFeedCache {
            channel_id,
            videos,
            fetched_at: crate::util::now(),
            meta,
        });
    }
}

fn account_dir(root_dir: &Path, id: &str) -> PathBuf {
    if id.is_empty() || id == "default" {
        root_dir.to_path_buf()
    } else {
        root_dir.join("profiles").join(id)
    }
}

fn load_accounts_file(root_dir: &Path) -> AccountsFile {
    std::fs::read(root_dir.join("accounts.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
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
        let mut s = Store::open(&dir, false);
        s.saw(&v, 0.0);
        s.set_pos("a", 50.0);
        assert!(s.toggle_liked(&v));
        s.save_if_needed(true);
        drop(s);

        let again = Store::open(&dir, false);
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
        let mut s = Store::open(&dir, false);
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

        let again = Store::open(&dir, false);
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
        let mut s = Store::open(&dir, false);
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

        let again = Store::open(&dir, false);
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
        let mut s = Store::open(&dir, false);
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

        let again = Store::open(&dir, false);
        assert_eq!(again.data.profiles.len(), 1);
        assert_eq!(again.active_subs().len(), 1);
        assert!(again.is_blocked_video(&bad_kw));
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn isolated_multi_profile_accounts_switch_and_persist() {
        let dir = tmp_dir("accounts");
        let mut s = Store::open(&dir, false);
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
        let mut s = Store::open(&dir, false);
        s.searched("rust gui");
        s.searched("invidious api");
        s.searched("catppuccin");
        assert_eq!(s.data.searches.len(), 3);

        s.remove_search("invidious api");
        assert_eq!(s.data.searches, vec!["catppuccin", "rust gui"]);
        s.save_if_needed(true);
        drop(s);

        let again = Store::open(&dir, false);
        assert_eq!(again.data.searches, vec!["catppuccin", "rust gui"]);
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
