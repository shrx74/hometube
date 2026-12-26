//! Every setting, its usual value, and how saved ones are read.

use crate::sponsor::KINDS;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

const LANDINGS: [(&str, &str); 5] = [
    ("home", "Home"),
    ("subscriptions", "Subscriptions"),
    ("playlists", "Playlists"),
    ("later", "Watch later"),
    ("history", "History"),
];

/// The pages that can be the first one.
pub fn landings(no_home: bool) -> &'static [(&'static str, &'static str)] {
    &LANDINGS[usize::from(no_home)..]
}

/// Stands where a proxy was that couldn't be read.
pub(super) const UNREADABLE: &str = "couldn't be read:";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub server: String,
    /// Optional backup Invidious servers tried in order if the primary server fails.
    pub fallback_servers: Vec<String>,
    /// Optional HTTP / SOCKS5 / Tor proxy URL (e.g., `socks5h://127.0.0.1:9050`; `socks5://` is upgraded to `socks5h://`).
    pub proxy: String,
    /// Videos come from YouTube itself, without a server. "Never contact YouTube directly" wins.
    pub youtube_direct: bool,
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
    /// The best part of a video, as SponsorBlock knows it: a dot on the time line and a button.
    pub highlights: bool,
    /// What to do per kind of segment, where it differs from the usual.
    pub sponsor: BTreeMap<String, u8>,
    pub sponsor_server: String,
    // Audio & player power-user settings
    /// Play a muted preview when hovering over a video thumbnail.
    pub hover_previews: bool,
    /// A count on the bell, and a desktop note while HomeTube is in the background.
    pub notify_new: bool,
    /// Both only once a day, in the evening.
    pub notify_daily: bool,
    /// Closing the window leaves HomeTube running behind an icon in the tray.
    pub tray: bool,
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
    /// No Home page: what was chosen by the person comes first, not what somebody recommends.
    pub hide_home: bool,
    pub hide_related: bool,
    pub hide_comments: bool,
    pub hide_chat: bool,
    pub hide_views: bool,
    pub hide_likes: bool,
    pub hide_subs: bool,
    pub hide_explore: bool,
    /// Hide the HomeTube logo in the top bar.
    pub hide_logo: bool,
    /// Videos of these kinds are left out of every list, as Shorts are with `no_shorts`.
    pub hide_live: bool,
    pub hide_upcoming: bool,
    /// What stands on and below the picture of a video.
    pub hide_dates: bool,
    pub hide_lengths: bool,
    pub hide_progress: bool,
    /// Parts of the page of a video.
    pub hide_description: bool,
    pub hide_chapters: bool,
    pub hide_notes: bool,
    pub hide_like: bool,
    pub hide_share: bool,
    pub hide_download: bool,
    pub hide_save: bool,
    pub hide_comment_faces: bool,
    /// The tab with a channel's playlists.
    pub hide_channel_lists: bool,
    /// The bell in the top bar, and the channels in the side menu.
    pub hide_bell: bool,
    pub hide_channels: bool,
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
    /// Whether there are tabs at all.
    pub tabs: bool,
    /// Where a video chosen on a page opens: "here", "tab" or "window".
    pub videos_in: String,
    /// The same for what the browser or another program sends.
    pub links_in: String,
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
    /// A looser limit waits until tomorrow, and extra time is given once a day.
    pub limit_strict: bool,
    pub limits: crate::limits::Limits,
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
    /// What a new library begins with: videos without setting anything up, and nothing hidden or
    /// limited: each of those is a switch of its own. Libraries from before keep what they have,
    /// so this isn't the usual value.
    pub fn fresh() -> Self {
        Self {
            youtube_direct: true,
            no_shorts: false,
            ..Default::default()
        }
    }

    /// The person chose where videos come from.
    pub fn come_from_youtube(&mut self, direct: bool) {
        self.youtube_direct = direct;
        if direct {
            // Both at once can't be, and this was chosen last.
            self.strict_server_only = false;
        }
    }

    /// The kinds of videos that are left out of every list.
    pub fn unwanted(&self) -> crate::api::Kinds {
        crate::api::Kinds {
            shorts: self.no_shorts,
            live: self.hide_live,
            upcoming: self.hide_upcoming,
        }
    }

    /// Whether YouTube itself is asked for everything, and no server.
    pub fn direct(&self) -> bool {
        self.youtube_direct && !self.strict_server_only
    }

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
    fn switches(&mut self) -> [(&'static str, &mut bool, bool); 20] {
        [
            ("youtube_direct", &mut self.youtube_direct, false),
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
            youtube_direct: false,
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
            highlights: true,
            sponsor: BTreeMap::new(),
            sponsor_server: crate::sponsor::SERVER.into(),
            hover_previews: true,
            notify_new: true,
            notify_daily: false,
            tray: false,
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
            hide_home: false,
            hide_related: false,
            hide_comments: false,
            hide_chat: false,
            hide_views: false,
            hide_likes: false,
            hide_subs: false,
            hide_explore: false,
            hide_logo: false,
            hide_live: false,
            hide_upcoming: false,
            hide_dates: false,
            hide_lengths: false,
            hide_progress: false,
            hide_description: false,
            hide_chapters: false,
            hide_notes: false,
            hide_like: false,
            hide_share: false,
            hide_download: false,
            hide_save: false,
            hide_comment_faces: false,
            hide_channel_lists: false,
            hide_bell: false,
            hide_channels: false,
            less_motion: false,
            follow_system: false,
            grid_density: 1,
            card_faces: true,
            round_corners: true,
            landing: "home".into(),
            tabs: true,
            videos_in: "here".into(),
            links_in: "tab".into(),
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
            limit_strict: false,
            limits: Default::default(),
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
