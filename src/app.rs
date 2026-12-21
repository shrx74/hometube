//! The window: top bar, side menu, moving between pages, and carrying out what was pressed.

use crate::api::*;
use crate::dearrow::DeArrowCache;
use crate::downloads::{self, Downloads, Rules};
use crate::downloads_ui::Sheet;
use crate::images::Images;
use crate::import::ImportOutcome;
use crate::mpv::{GlInit, Player};
use crate::pages::Filters;
use crate::rss::ChannelRefresh;
use crate::scroll::Scroller;
use crate::server::{Helper, Job};
use crate::store::{Settings, Store, Sub};
use crate::theme::{self, *};
use crate::util::*;
use crate::watch::{Mode, Screen, Watch};
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Id, Key, Order, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

macro_rules! cx {
    ($s:tt) => {
        $crate::widgets::Cx {
            pal: $s.pal,
            api: &$s.api,
            img: &mut $s.img,
            dearrow: &mut $s.dearrow,
            store: &mut $s.store,
            acts: &mut $s.acts,
            dl: &$s.downloads,
            base: $s.api.base(),
        }
    };
}
pub(crate) use cx;

pub const NAME: &str = "HomeTube";

/// How the program was started.
#[derive(Clone, Default)]
pub struct Options {
    pub screenshot: Option<PathBuf>,
    pub frames: u64,
    pub silent: bool,
    pub open: Option<String>,
    pub server: Option<String>,
    pub data_dir: Option<PathBuf>,
    pub download_dir: Option<PathBuf>,
    pub light: bool,
    pub theme: Option<String>,
    pub show_controls: bool,
    pub scroll: f32,
    pub zoom: Option<f32>,
    /// Say how evenly the frames came when a check ends.
    pub timings: bool,
    pub setup: Option<String>,
    /// Rehearsed input for checks: (frame, what), such as (40, "click 200 300").
    pub steps: Vec<(u64, String)>,
}

/// One page the person has been to, with everything needed to come back to it.
#[derive(Default)]
pub struct Entry {
    pub key: u64,
    pub route: Option<Route>,
    pub feed: Option<Feed>,
    pub tab: usize,
    pub sort: usize,
    pub filters: Filters,
    pub channel: Load<Channel>,
    pub playlist: Load<Playlist>,
    pub text: String,
}

pub enum Conn {
    Checking,
    Up(String),
    Down(String),
}

/// A connection the person asked for, and what came of it.
pub struct Tried {
    pub address: String,
    since: Instant,
    result: Option<(Instant, Result<String, String>)>,
}

/// An answer that comes at once is still shown as work for this long, so a press is always seen.
pub const SEEN: Duration = Duration::from_millis(700);

impl Tried {
    pub fn outcome(&self) -> Option<&(Instant, Result<String, String>)> {
        self.result.as_ref().filter(|_| self.since.elapsed() > SEEN)
    }
}

pub enum Dialog {
    SaveTo(Video),
    NewList(Option<Video>),
    RenameList(String),
    DeleteList(String),
    ClearHistory,
    NewProfile,
    RenameProfile(String),
    ImportSubs(Vec<Sub>),
    KeyboardShortcuts,
    NewAccount,
    EditAccount(String),
    DeleteAccount(String),
    DeleteFile(PathBuf, String),
}

pub struct App {
    pub opts: Options,
    pub pal: Pal,
    pub api: Api,
    pub img: Images,
    pub dearrow: DeArrowCache,
    pub store: Store,
    pub acts: Vec<Act>,
    pub helper: Helper,
    pub downloads: Downloads,
    pub dl_rules: Rules,
    /// The window that asks how to save a video.
    pub sheet: Option<Sheet>,
    pub dl_link: String,
    pub dl_list: Option<Fetch<Playlist>>,
    pub dl_pick: Option<Fetch<PathBuf>>,
    pub dl_update: Option<Fetch<String>>,
    pub gl_init: Option<GlInit>,
    pub engine: Option<Player>,
    pub watch: Option<Watch>,
    pub screen: Screen,
    pub caption_due: Option<(String, String)>,
    pub last_flip: f64,
    pub flip_armed: bool,
    pub conn: Conn,
    /// Checks in a row that failed while the server was thought to be up.
    misses: u32,
    pub tried: Option<Tried>,
    /// When "Check again" was pressed.
    pub look_asked: Option<Instant>,
    started: Instant,
    scroller: Scroller,
    /// Keys that scroll: how far, in points or in screenfuls.
    nudge: Option<Nudge>,
    beats: Vec<(Instant, Duration)>,
    checking: Option<Fetch<String>>,
    checked_at: f64,
    past: Vec<Entry>,
    future: Vec<Entry>,
    now: Entry,
    next_key: u64,
    pub fullscreen: bool,
    drawer: bool,
    more_subs: bool,
    query: String,
    asked_query: String,
    suggestions: Vec<String>,
    suggesting: Option<Fetch<Vec<String>>>,
    search_open: bool,
    picked: Option<usize>,
    focus_search: bool,
    pub dialog: Option<Dialog>,
    pub dialog_text: String,
    pub dialog_bio: String,
    pub dialog_tint: usize,
    pub settings_tab: usize,
    pub settings_sort_az: bool,
    pub dearrow_test: Option<Fetch<String>>,
    pub dearrow_test_msg: Option<String>,
    pub account_avatars: HashMap<String, Option<egui::TextureHandle>>,
    pub account_counts_cache: HashMap<String, (usize, usize, usize)>,
    pub choosing_for: Option<String>,
    toast: Option<(String, f64)>,
    pub sub_feed: Load<Vec<Video>>,
    pub sub_feed_for: usize,
    pub sub_feed_profile: String,
    pub sub_feed_cached: Vec<Video>,
    pub rss_refresh: Option<Fetch<(Vec<ChannelRefresh>, Option<String>)>>,
    pub sub_hide_watched: bool,
    pub sub_hide_live: bool,
    pub sub_search: String,
    pub playlist_search: String,
    pub playlist_sort: usize,
    pub fallback_input: String,
    pub proxy_input: String,
    pub keyword_input: String,
    pub ext_player_input: String,
    pub ext_args_input: String,
    pub sponsor_server_input: String,
    pub dearrow_server_input: String,
    pub screenshot_dir_input: String,
    pub import_job: Option<Fetch<ImportOutcome>>,
    resolving: Option<Fetch<String>>,
    pub address: String,
    /// The miniplayer's button was pressed, so the video goes on after leaving its page.
    keep_going: bool,
    pub me: Option<egui::TextureHandle>,
    pub choosing: Option<Fetch<egui::ColorImage>>,
    frame: u64,
    /// When the last frame was drawn, for picture runs in a window that isn't on screen.
    drawn: Instant,
    steps_done: usize,
    /// Rehearsed input that no drawn frame has taken in yet.
    rehearsed: Vec<egui::Event>,
    shot_asked: bool,
    shot_done: Arc<Mutex<Option<bool>>>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, opts: Options) -> Self {
        let ctx = &cc.egui_ctx;
        install_fonts(ctx);
        // Handle Ctrl/Cmd + / - / 0 ourselves so the chosen scale is remembered.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let custom_dir = opts.data_dir.is_some();
        let dir = opts
            .data_dir
            .clone()
            .unwrap_or_else(crate::store::default_dir);
        // A check run looks at the library but never changes it.
        let read_only = opts.screenshot.is_some();
        let mut store = Store::open(&dir, read_only);
        // Respect the OS display scaling (`native_pixels_per_point`) and apply any user zoom on top.
        let zoom = opts
            .zoom
            .map(|z| z.clamp(0.3, 4.0))
            .unwrap_or_else(|| store.data.settings.zoom_clamped());
        ctx.set_zoom_factor(zoom);
        let theme_id = if let Some(t) = &opts.theme {
            t.clone()
        } else if opts.light {
            "youtube-light".to_string()
        } else {
            store.data.settings.resolved_theme_id().to_string()
        };
        let accent_idx = if opts.light || opts.theme.is_some() {
            0
        } else {
            store.data.settings.accent
        };
        let pal = Pal::for_theme(&theme_id, accent_idx);
        theme::apply(ctx, &pal);
        let helper = Helper::new(&dir);
        if helper.on_new_port() && store.data.settings.server == OLD_SERVER {
            store.data.settings.server = DEFAULT_SERVER.into();
            store.touch();
        }
        let servers = match &opts.server {
            Some(s) => vec![s.clone()],
            None => store.data.settings.all_servers(),
        };
        let api = Api::with_servers(servers, &store.data.settings.proxy);
        api.no_shorts
            .store(store.data.settings.no_shorts, Ordering::Relaxed);
        match &opts.setup {
            Some(step) => helper.pretend(step),
            None => helper.check(ctx),
        }
        let gl_init = cc
            .gl
            .clone()
            .zip(cc.get_proc_address.clone())
            .map(|(gl, get_proc_address)| GlInit {
                gl,
                get_proc_address,
            });
        let cache_dir = crate::images::cache_dir(&dir, custom_dir);
        let st_init = store.data.settings.clone();
        let active_dir = store.dir().to_path_buf();
        let dl_rules = Rules::of(&st_init);
        let downloads = Downloads::new(
            ctx,
            &dir,
            dl_rules.clone(),
            read_only,
            !read_only || opts.download_dir.is_some(),
        );
        let mut app = Self {
            downloads,
            dl_rules,
            sheet: None,
            dl_link: String::new(),
            dl_list: None,
            dl_pick: None,
            dl_update: None,
            img: Images::new(ctx, &api, cache_dir, read_only),
            dearrow: DeArrowCache::default(),
            pal,
            address: api.base(),
            api,
            store,
            acts: Vec::new(),
            helper,
            gl_init,
            engine: None,
            watch: None,
            screen: Screen::default(),
            caption_due: None,
            last_flip: 0.0,
            flip_armed: true,
            conn: Conn::Checking,
            misses: 0,
            tried: None,
            look_asked: None,
            started: Instant::now(),
            scroller: Scroller::default(),
            nudge: None,
            beats: Vec::new(),
            checking: None,
            checked_at: -100.0,
            past: Vec::new(),
            future: Vec::new(),
            now: Entry::default(),
            next_key: 1,
            fullscreen: false,
            drawer: false,
            more_subs: false,
            query: String::new(),
            asked_query: String::new(),
            suggestions: Vec::new(),
            suggesting: None,
            search_open: false,
            picked: None,
            focus_search: false,
            dialog: None,
            dialog_text: String::new(),
            dialog_bio: String::new(),
            dialog_tint: 0,
            settings_tab: 0,
            settings_sort_az: false,
            dearrow_test: None,
            dearrow_test_msg: None,
            account_avatars: HashMap::new(),
            account_counts_cache: HashMap::new(),
            choosing_for: None,
            toast: None,
            sub_feed: Load::Idle,
            sub_feed_for: 0,
            sub_feed_profile: String::new(),
            sub_feed_cached: Vec::new(),
            rss_refresh: None,
            sub_hide_watched: false,
            sub_hide_live: false,
            sub_search: String::new(),
            playlist_search: String::new(),
            playlist_sort: 0,
            fallback_input: String::new(),
            proxy_input: st_init.proxy,
            keyword_input: String::new(),
            ext_player_input: st_init.ext_player,
            ext_args_input: st_init.ext_player_args,
            sponsor_server_input: st_init.sponsor_server,
            dearrow_server_input: st_init.dearrow_server,
            screenshot_dir_input: st_init.screenshot_dir,
            import_job: None,
            resolving: None,
            keep_going: false,
            me: crate::profile::load(&active_dir)
                .map(|p| ctx.load_texture("me", p, egui::TextureOptions::LINEAR)),
            choosing: None,
            frame: 0,
            drawn: Instant::now(),
            steps_done: 0,
            rehearsed: Vec::new(),
            shot_asked: false,
            shot_done: Arc::default(),
            opts,
        };
        let first = app.opts.open.clone();
        let landing = if app.opts.screenshot.is_some() {
            Route::Home
        } else {
            match app.store.data.settings.landing.as_str() {
                "subscriptions" => Route::Subscriptions,
                "playlists" => Route::Playlists,
                "later" => Route::Later,
                "history" => Route::History,
                _ => Route::Home,
            }
        };
        app.now = app.entry_for(landing);
        app.downloads.library.look(&app.download_root(), 0);
        if let Some(what) = first {
            app.open_named(&what);
        }
        app
    }

    /// Opens a page named on the command line: a video address or "search:cats", "history"…
    fn open_named(&mut self, what: &str) {
        let (name, rest) = what.split_once(':').unwrap_or((what, ""));
        let route = match name {
            "home" => Route::Home,
            "shorts" if !self.no_shorts() => Route::Shorts,
            "shorts" => Route::Home,
            "subscriptions" => Route::Subscriptions,
            "history" => Route::History,
            "you" => Route::You,
            "playlists" => Route::Playlists,
            "later" => Route::Later,
            "liked" => Route::Liked,
            "downloads" => Route::Downloads,
            "settings" => {
                self.settings_tab = match rest {
                    "theme" | "themes" => 1,
                    "player" => 2,
                    "external" => 3,
                    "downloads" => 9,
                    "profiles" | "profile" => 4,
                    "distraction" => 5,
                    "privacy" | "data" => 6,
                    "proxy" | "network" => 7,
                    "sponsor" | "dearrow" => 8,
                    _ => 0,
                };
                if self.settings_tab == 4 {
                    self.refresh_account_counts();
                }
                Route::Settings
            }
            "server" => Route::Server,
            "search" => {
                self.query = rest.into();
                Route::Search(rest.into())
            }
            "channel" => Route::Channel(rest.into()),
            "playlist" => Route::Playlist(rest.into()),
            _ => {
                let act = link_act(what);
                if !matches!(act, Act::Browser(_)) {
                    self.acts.push(act);
                }
                return;
            }
        };
        self.acts.push(Act::Go(route));
    }

    // ------------------------------------------------------------ moving around

    pub fn entry_mut(&mut self) -> &mut Entry {
        &mut self.now
    }

    pub fn route(&self) -> Route {
        self.now.route.clone().unwrap_or(Route::Home)
    }

    fn entry_for(&mut self, route: Route) -> Entry {
        self.next_key += 1;
        let mut e = Entry {
            key: self.next_key,
            route: Some(route),
            ..Default::default()
        };
        self.fill(&mut e);
        e
    }

    fn go(&mut self, ctx: &egui::Context, route: Route) {
        self.drawer = false;
        self.search_open = false;
        if let Route::Search(q) = &route {
            self.query = q.clone();
            self.asked_query = q.clone();
        }
        if route == self.route() {
            // Pressing the page you are on refreshes it, as on the web.
            if !matches!(route, Route::Watch(_)) {
                self.now = self.entry_for(route);
            }
            return;
        }
        let mut entry = self.entry_for(route);
        std::mem::swap(&mut entry, &mut self.now);
        self.leaving(ctx, &mut entry);
        self.past.push(entry);
        if self.past.len() > 40 {
            self.past.remove(0);
        }
        self.future.clear();
        self.arrived(ctx);
    }

    fn step(&mut self, ctx: &egui::Context, back: bool) {
        let from = if back {
            self.past.pop()
        } else {
            self.future.pop()
        };
        let Some(mut entry) = from else { return };
        std::mem::swap(&mut entry, &mut self.now);
        self.leaving(ctx, &mut entry);
        if back {
            self.future.push(entry);
        } else {
            self.past.push(entry);
        }
        self.arrived(ctx);
    }

    fn leaving(&mut self, ctx: &egui::Context, from: &mut Entry) {
        if let Some(feed) = &mut from.feed {
            feed.cancel();
        }
        self.playlist_search.clear();
        self.playlist_sort = 0;
        if self.fullscreen {
            self.toggle_fullscreen(ctx);
        }
        self.screen.menu = None;
        let going = std::mem::take(&mut self.keep_going) || self.store.data.settings.corner;
        let to_watch = matches!(self.now.route, Some(Route::Watch(_)));
        match from.route {
            // A short stops when you leave, unless you opened its full page.
            Some(Route::Shorts) if !to_watch => self.close_video(),
            Some(Route::Watch(_)) if !to_watch => {
                let s = self.status();
                if !going || s.ended || s.error.is_some() || self.now.route == Some(Route::Shorts) {
                    self.close_video();
                }
            }
            _ => {}
        }
    }

    fn arrived(&mut self, ctx: &egui::Context) {
        if let Some(Route::Watch(id)) = self.now.route.clone() {
            if self.watch.as_ref().is_none_or(|w| w.video.id != id) {
                let known = self
                    .store
                    .data
                    .history
                    .iter()
                    .find(|h| h.video.id == id)
                    .map(|h| h.video.clone());
                let v = known.unwrap_or(Video {
                    id,
                    ..Default::default()
                });
                self.open_video(ctx, v, Vec::new(), String::new(), None);
            }
        }
    }

    /// Leaves the watch page but keeps the video going in the corner.
    pub fn leave_watch(&mut self) {
        self.keep_going = true;
        let back = self
            .past
            .iter()
            .rev()
            .find_map(|e| {
                e.route
                    .clone()
                    .filter(|r| !matches!(r, Route::Watch(_) | Route::Shorts))
            })
            .unwrap_or(Route::Home);
        self.acts.push(Act::Go(back));
    }

    pub fn no_shorts(&self) -> bool {
        self.store.data.settings.no_shorts
    }

    /// Makes pages and the player follow changed settings live.
    pub fn settings_changed(&mut self, before: &Settings) {
        let now = self.store.data.settings.clone();
        if now.fallback_servers != before.fallback_servers && self.opts.server.is_none() {
            self.api.set_servers(now.all_servers());
        }
        if now.proxy != before.proxy {
            match self.api.set_proxy(&now.proxy) {
                Ok(()) => {
                    if let Some(e) = &self.engine {
                        e.set_proxy(&now.proxy);
                    }
                }
                Err(e) => self.toast(&e),
            }
        }
        if let Some(e) = &self.engine {
            if now.volume_boost != before.volume_boost {
                e.set_volume_max(if now.volume_boost { 200 } else { 100 });
            }
            if now.normalize_audio != before.normalize_audio {
                e.set_normalize(now.normalize_audio);
            }
            if now.caption_size != before.caption_size || now.caption_bg != before.caption_bg {
                e.set_subtitle_style(now.caption_size, now.caption_bg);
            }
        }
        if now.dearrow_server != before.dearrow_server || now.dearrow != before.dearrow {
            self.dearrow.clear();
        }
        if now.rss_feeds != before.rss_feeds {
            self.sub_feed = Load::Idle;
        }
        let shorts = now.no_shorts != before.no_shorts;
        if !shorts && now.home_history == before.home_history {
            return;
        }
        self.api.no_shorts.store(now.no_shorts, Ordering::Relaxed);
        if shorts {
            self.sub_feed = Load::Idle;
        }
        let keep = |e: &Entry| !(now.no_shorts && e.route == Some(Route::Shorts));
        for back in [true, false] {
            let side = if back {
                &mut self.past
            } else {
                &mut self.future
            };
            let mut entries = std::mem::take(side);
            entries.retain(keep);
            for e in &mut entries {
                if now.no_shorts && matches!(e.route, Some(Route::Channel(_))) {
                    e.tab = if e.tab == crate::pages::SHORTS_TAB {
                        0
                    } else {
                        e.tab
                    };
                }
                if e.feed.is_some() {
                    self.fill(e);
                }
            }
            if back {
                self.past = entries;
            } else {
                self.future = entries;
            }
        }
    }

    /// The person's own circle: their picture, else their first letter.
    pub fn my_face(&self, ui: &Ui, at: egui::Pos2, size: f32) {
        let st = &self.store.data.settings;
        let r = Rect::from_center_size(at, Vec2::splat(size));
        if let Some(t) = &self.me {
            picture(ui, r, t, round(size / 2.0));
            return;
        }
        let [a, b, c] = crate::profile::TINTS[st.tint % crate::profile::TINTS.len()];
        ui.painter()
            .circle_filled(at, size / 2.0, Color32::from_rgb(a, b, c));
        match st.name.trim().chars().next() {
            Some(l) => {
                ui.painter().text(
                    at,
                    Align2::CENTER_CENTER,
                    l.to_uppercase(),
                    medium(size * 0.5),
                    Color32::WHITE,
                );
            }
            None => icon(ui.painter(), at, ICON_PERSON, size * 0.62, Color32::WHITE),
        }
    }

    pub fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    pub fn toast(&mut self, text: &str) {
        self.toast = Some((text.into(), -1.0));
    }

    fn carry_out(&mut self, ctx: &egui::Context) {
        for act in std::mem::take(&mut self.acts) {
            match act {
                Act::Go(r) => self.go(ctx, r),
                Act::Play {
                    mut video,
                    queue,
                    title,
                    start,
                } => {
                    // Without the server, a downloaded copy is as good as the original.
                    if matches!(self.conn, Conn::Down(_)) {
                        if let Some(i) = self.downloads.library.find(&video.id) {
                            if downloads::local_path(&video.id).is_none() {
                                video = i.video;
                            }
                        }
                    }
                    let same = self
                        .watch
                        .as_ref()
                        .is_some_and(|w| w.video.id == video.id && queue.is_empty());
                    let id = video.id.clone();
                    if same {
                        if let Some(t) = start {
                            self.seek_to(t);
                        }
                    } else {
                        self.open_video(ctx, video, queue, title, start);
                    }
                    self.go(ctx, Route::Watch(id));
                }
                Act::Enqueue(v) => self.enqueue(v),
                Act::Subscribe(s) => {
                    let name = s.name.clone();
                    let on = self.store.toggle_sub(s);
                    self.toast(&if on {
                        format!("Subscribed to {name}")
                    } else {
                        format!("Unsubscribed from {name}")
                    });
                }
                Act::Like(v) => {
                    let on = self.store.toggle_liked(&v);
                    self.toast(if on {
                        "Added to Liked videos"
                    } else {
                        "Removed from Liked videos"
                    });
                }
                Act::Later(v) => {
                    let on = self.store.toggle_later(&v);
                    self.toast(if on {
                        "Saved to Watch later"
                    } else {
                        "Removed from Watch later"
                    });
                }
                Act::SaveTo(v) => self.dialog = Some(Dialog::SaveTo(v)),
                Act::Copy(t) => {
                    // A check run leaves the person's clipboard alone.
                    if self.opts.screenshot.is_none() {
                        ctx.copy_text(t);
                    }
                    self.toast("Copied");
                }
                Act::Browser(u) => ctx.open_url(egui::OpenUrl::new_tab(u)),
                Act::Resolve(u) => {
                    let api = self.api.clone();
                    self.resolving = Some(Fetch::run(ctx, move || api.resolve_channel(&u)));
                }
                Act::ForgetSeen(id) => {
                    self.store.forget_seen(&id);
                }
                Act::RemoveFrom(list, id) => {
                    self.store.remove_from_saved(&list, &id);
                }
                Act::NewList => {
                    self.dialog_text.clear();
                    self.dialog = Some(Dialog::NewList(None));
                }
                Act::RenameList(id, current) => {
                    self.dialog_text = current;
                    self.dialog = Some(Dialog::RenameList(id));
                }
                Act::DeleteList(id) => self.dialog = Some(Dialog::DeleteList(id)),
                Act::MoveInList(list_id, video_id, delta) => {
                    self.store.move_in_list(&list_id, &video_id, delta);
                }
                Act::SaveRemotePlaylist(name, videos) => {
                    let count = videos.len();
                    let label = if name.trim().is_empty() {
                        "Saved playlist".to_string()
                    } else {
                        name
                    };
                    self.store.new_list_with_videos(&label, videos);
                    self.toast(&format!("Saved \"{label}\" ({count} videos) locally"));
                }
                Act::SaveQueueAsPlaylist(name, videos) => {
                    let count = videos.len();
                    let label = if name.trim().is_empty() || name == "Queue" {
                        format!("Queue ({count})")
                    } else {
                        name
                    };
                    self.store.new_list_with_videos(&label, videos);
                    self.toast(&format!("Saved queue as \"{label}\""));
                }
                Act::MarkWatched(v, watched) => {
                    self.store.set_watched(&v, watched);
                    self.toast(if watched {
                        "Marked as watched"
                    } else {
                        "Marked as unwatched"
                    });
                }
                Act::HideChannel(id, name) => {
                    self.store.block_channel(&id, &name);
                    self.toast(&format!("Hid channel {name}"));
                }
                Act::OpenExternal { url, title, pos } => {
                    let cmd = self.store.data.settings.ext_player.clone();
                    let args = self.store.data.settings.ext_player_args.clone();
                    match crate::mpv::launch_external(&cmd, &args, &url, &title, pos) {
                        Ok(()) => {
                            if let Some(e) = &self.engine {
                                e.set_paused(true);
                            }
                            self.toast(&format!("Opened in {cmd}"));
                        }
                        Err(e) => self.toast(&e),
                    }
                }
                Act::ToggleSponsorAllow(id, name) => {
                    let on = self.store.toggle_sponsor_allow(&id, &name);
                    self.toast(&if on {
                        format!("SponsorBlock paused for {name}")
                    } else {
                        format!("SponsorBlock active for {name}")
                    });
                }
                Act::SwitchProfile(pid) => {
                    self.store.data.settings.active_profile = pid;
                    self.store.touch();
                    self.sub_feed = Load::Idle;
                    self.rss_refresh = None;
                    self.sub_feed_cached.clear();
                }
                Act::SwitchAccount(aid) => {
                    self.switch_account(ctx, &aid);
                }
                Act::OpenSettingsTab(tab) => {
                    self.settings_tab = tab;
                    if tab == 4 {
                        self.refresh_account_counts();
                    }
                    self.go(ctx, Route::Settings);
                }
                Act::ScreenshotVideo => {
                    self.take_video_screenshot(ctx);
                }
                Act::Reload => {
                    let route = self.route();
                    let (tab, sort, filters) =
                        (self.now.tab, self.now.sort, self.now.filters.clone());
                    self.next_key += 1;
                    let mut e = Entry {
                        key: self.next_key,
                        route: Some(route),
                        tab,
                        sort,
                        filters,
                        ..Default::default()
                    };
                    self.fill(&mut e);
                    self.now = e;
                }
                Act::Seek(t) => self.seek_to(t),
                Act::Download(videos, title) => self.ask_download(ctx, videos, title),
                Act::Reveal(path) => {
                    if self.opts.screenshot.is_none() {
                        if let Err(e) = downloads::reveal(&path) {
                            self.toast(&e);
                        }
                    }
                }
                Act::DeleteFile(path, title) => {
                    self.dialog = Some(Dialog::DeleteFile(path, title));
                }
            }
        }
    }

    // ------------------------------------------------------------ the server

    /// Starts the person's own server, and follows it if that moved it to the newer port.
    pub fn start_server(&mut self, ctx: &egui::Context) {
        self.helper.start(ctx);
        self.follow_server();
    }

    fn follow_server(&mut self) {
        if self.store.data.settings.server != OLD_SERVER || !self.helper.on_new_port() {
            return;
        }
        self.store.data.settings.server = DEFAULT_SERVER.into();
        self.store.touch();
        if self.opts.server.is_none() {
            self.api.set_servers(self.store.data.settings.all_servers());
            self.address = self.api.base();
            self.checking = None;
            self.checked_at = -100.0;
        }
    }

    pub fn use_server(&mut self, address: &str) {
        self.store.data.settings.server = clean_address(address);
        self.store.touch();
        self.api.set_servers(self.store.data.settings.all_servers());
        self.address = self.api.base();
        // The page stays as it is while we ask; only the line under the address changes.
        self.conn = Conn::Down(String::new());
        self.misses = 0;
        self.checked_at = -100.0;
        self.checking = None;
        self.tried = Some(Tried {
            address: self.api.base(),
            since: Instant::now(),
            result: None,
        });
    }

    /// Seconds since the start. Unlike the drawing clock, it runs on while the window is hidden.
    pub fn clock(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// True for the first moment, when nobody knows yet whether the server is there.
    pub fn just_opened(&self) -> bool {
        self.started.elapsed() < Duration::from_millis(400)
    }

    pub fn check_now(&mut self) {
        self.checked_at = -100.0;
    }

    fn watch_server(&mut self, ctx: &egui::Context) {
        let now = self.clock();
        let job = self.helper.progress();
        if job.finished && job.job == Job::Stop {
            self.helper.settle();
            self.conn = Conn::Down(String::new());
            self.misses = 0;
            self.tried = None;
            self.toast("The server is stopped");
        }
        if let Some(r) = self.checking.as_ref().and_then(|c| c.take()) {
            self.checking = None;
            self.checked_at = now;
            let was_up = matches!(self.conn, Conn::Up(_));
            if let Some(t) = &mut self.tried {
                if t.result.is_none() || r.is_ok() {
                    t.result = Some((Instant::now(), r.clone()));
                    ctx.request_repaint_after(SEEN);
                }
            }
            match r {
                Ok(v) => {
                    self.misses = 0;
                    if matches!(self.conn, Conn::Down(_)) {
                        self.toast("Your video server is connected");
                    }
                    self.conn = Conn::Up(v);
                    if !was_up {
                        if job.job == Job::Start {
                            self.helper.settle();
                        }
                        self.img.forget_failures();
                        if self.now.feed.as_ref().is_some_and(|f| f.items.is_empty())
                            || matches!(self.now.channel, Load::Failed(_))
                            || matches!(self.now.playlist, Load::Failed(_))
                        {
                            self.acts.push(Act::Reload);
                        }
                        if matches!(self.sub_feed, Load::Failed(_)) {
                            self.sub_feed = Load::Idle;
                        }
                    }
                }
                // One missed answer from a busy server is no reason to change the page.
                Err(_) if was_up && self.misses < 2 => self.misses += 1,
                Err(e) => self.conn = Conn::Down(e),
            }
        }
        let every = match &self.conn {
            Conn::Up(_) if self.misses == 0 => 60.0,
            Conn::Up(_) => 2.0,
            _ if job.finished => 1.0,
            _ => 3.0,
        };
        if self.checking.is_none() {
            let left = self.checked_at + every - now;
            if left <= 0.0 {
                let api = self.api.clone();
                self.checking = Some(Fetch::run(ctx, move || api.check()));
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(left));
            }
        }
    }

    pub fn up(&self) -> bool {
        matches!(self.conn, Conn::Up(_))
    }

    // ------------------------------------------------------------ keyboard

    pub fn set_zoom(&mut self, ctx: &egui::Context, zoom: f32, save: bool) {
        let z = zoom.clamp(crate::store::ZOOM_MIN, crate::store::ZOOM_MAX);
        ctx.set_zoom_factor(z);
        if save {
            self.store.data.settings.zoom = z;
            self.store.touch();
        }
    }

    fn zoom_keys(&mut self, ctx: &egui::Context) {
        use egui::gui_zoom::kb_shortcuts::{ZOOM_IN, ZOOM_IN_SECONDARY, ZOOM_OUT, ZOOM_RESET};
        let (reset, larger, smaller) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&ZOOM_RESET),
                i.consume_shortcut(&ZOOM_IN) || i.consume_shortcut(&ZOOM_IN_SECONDARY),
                i.consume_shortcut(&ZOOM_OUT),
            )
        });
        let cur = ctx.zoom_factor();
        let next = if reset {
            Some(1.0)
        } else if larger {
            Some(
                crate::store::ZOOM_STEPS
                    .iter()
                    .copied()
                    .find(|&s| s > cur + 0.005)
                    .unwrap_or(crate::store::ZOOM_MAX),
            )
        } else if smaller {
            Some(
                crate::store::ZOOM_STEPS
                    .iter()
                    .rev()
                    .copied()
                    .find(|&s| s < cur - 0.005)
                    .unwrap_or(crate::store::ZOOM_MIN),
            )
        } else {
            None
        };
        if let Some(z) = next {
            self.set_zoom(ctx, z, self.opts.zoom.is_none());
            self.toast(&format!("Zoom {:.0}%", z * 100.0));
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        self.zoom_keys(ctx);
        let reload = ctx.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                Key::R,
            )) || i.consume_key(egui::Modifiers::NONE, Key::F5)
        });
        if reload {
            self.refresh_page(ctx);
        }
        let (back, forward) = ctx.input(|i| {
            (
                i.pointer.button_pressed(egui::PointerButton::Extra1)
                    || i.modifiers.alt && i.key_pressed(Key::ArrowLeft),
                i.pointer.button_pressed(egui::PointerButton::Extra2)
                    || i.modifiers.alt && i.key_pressed(Key::ArrowRight),
            )
        });
        if back {
            self.step(ctx, true);
        }
        if forward {
            self.step(ctx, false);
        }
        if ctx.egui_wants_keyboard_input() || self.dialog.is_some() || self.sheet.is_some() {
            return;
        }
        let pressed: Vec<(Key, egui::Modifiers)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some((*key, *modifiers)),
                    _ => None,
                })
                .collect()
        });
        let playing = self.watch.is_some();
        let on_page = matches!(self.route(), Route::Watch(_));
        for (key, m) in pressed {
            if m.ctrl || m.command || m.alt {
                continue;
            }
            match key {
                Key::Slash => self.focus_search = true,
                Key::Escape if self.screen.menu.is_some() => self.screen.menu = None,
                Key::Escape if self.fullscreen => self.toggle_fullscreen(ctx),
                Key::Escape => self.drawer = false,
                Key::PageDown => self.nudge = Some(Nudge::Screens(0.9)),
                Key::PageUp => self.nudge = Some(Nudge::Screens(-0.9)),
                Key::End => self.nudge = Some(Nudge::Screens(1e4)),
                Key::Space if !playing => {
                    let by = if m.shift { -0.9 } else { 0.9 };
                    self.nudge = Some(Nudge::Screens(by));
                }
                Key::Home if !playing => self.nudge = Some(Nudge::Screens(-1e4)),
                Key::ArrowDown if !on_page && self.route() != Route::Shorts => {
                    self.nudge = Some(Nudge::Points(120.0))
                }
                Key::ArrowUp if !on_page && self.route() != Route::Shorts => {
                    self.nudge = Some(Nudge::Points(-120.0))
                }
                _ if !playing => {}
                Key::Space | Key::K => self.toggle_pause(),
                Key::J => self.seek_by(-10.0),
                Key::L => self.seek_by(10.0),
                Key::ArrowLeft => self.seek_by(-5.0),
                Key::ArrowRight => self.seek_by(5.0),
                Key::ArrowUp | Key::ArrowDown if on_page => {
                    let by = if key == Key::ArrowUp { 0.05 } else { -0.05 };
                    let max_v = self.store.data.settings.max_volume();
                    let v = (self.store.data.settings.volume + by).clamp(0.0, max_v);
                    self.set_volume(v, false);
                    self.toast(&format!("Volume {:.0}%", v * 100.0));
                }
                Key::M => {
                    let s = &self.store.data.settings;
                    let (v, muted) = (s.volume, !s.muted);
                    self.set_volume(v, muted);
                }
                Key::C => self.toggle_captions(),
                Key::S if on_page => self.take_video_screenshot(ctx),
                Key::F if on_page => self.toggle_fullscreen(ctx),
                Key::T if on_page => {
                    let s = &mut self.store.data.settings;
                    s.theater = !s.theater;
                    self.store.touch();
                }
                Key::I if on_page => self.leave_watch(),
                Key::I => {
                    if let Some(w) = &self.watch {
                        self.acts.push(Act::Go(Route::Watch(w.video.id.clone())));
                    }
                }
                Key::N if m.shift => self.play_next(),
                Key::P if m.shift => self.play_previous(),
                Key::Period if m.shift => self.step_speed(1),
                Key::Comma if m.shift => self.step_speed(-1),
                Key::OpenBracket => self.nudge_speed(-0.05),
                Key::CloseBracket => self.nudge_speed(0.05),
                Key::Period if on_page && self.status().paused => {
                    if let Some(e) = &self.engine {
                        e.frame_step(true);
                    }
                }
                Key::Comma if on_page && self.status().paused => {
                    if let Some(e) = &self.engine {
                        e.frame_step(false);
                    }
                }
                Key::Home => self.seek_to(0.0),
                Key::Num0
                | Key::Num1
                | Key::Num2
                | Key::Num3
                | Key::Num4
                | Key::Num5
                | Key::Num6
                | Key::Num7
                | Key::Num8
                | Key::Num9 => {
                    let n = key as i32 - Key::Num0 as i32;
                    let d = self.status().dur;
                    if d > 0.0 {
                        self.seek_to(d * n as f64 / 10.0);
                    }
                }
                _ => {}
            }
        }
    }

    /// Call inside the page's scroll area: carries out what the scrolling keys asked for.
    pub fn nudge_page(&mut self, ui: &Ui, height: f32) {
        let by = match self.nudge.take() {
            Some(Nudge::Points(n)) => n,
            Some(Nudge::Screens(n)) => n * height,
            None => return,
        };
        ui.scroll_with_delta_animation(
            vec2(0.0, -by),
            egui::style::ScrollAnimation::new(4000.0, egui::Rangef::new(0.12, 0.35)),
        );
    }

    // ------------------------------------------------------------ the top bar

    fn masthead(&mut self, ui: &mut Ui, bar: Rect) {
        let pal = self.pal;
        ui.painter().rect_filled(bar, 0, pal.bg);
        let mid = bar.center().y;
        if icon_button(ui, pos2(bar.left() + 36.0, mid), ICON_MENU, &pal, "Menu").clicked() {
            if self.guide_width(bar.width()) == 0.0 || bar.width() < 1000.0 {
                self.drawer = !self.drawer;
            } else {
                let s = &mut self.store.data.settings;
                s.guide_open = !s.guide_open;
                self.store.touch();
            }
        }
        let compact_logo = bar.width() < 560.0;
        if self.logo(ui, pos2(bar.left() + 72.0, mid), compact_logo) {
            self.acts.push(Act::Go(Route::Home));
        }

        // Right side: create, notifications, account.
        let right = bar.right() - 16.0;
        let who = pos2(right - 20.0, mid);
        let r = hit(
            ui,
            Rect::from_center_size(who, Vec2::splat(40.0)),
            "account",
        );
        self.my_face(ui, who, 32.0);
        let dark = pal.dark;
        let mut theme_change = false;
        let accounts_snap = self.store.accounts.clone();
        let active_acct = self.store.active_account_id.clone();
        let mut switch_acct: Option<String> = None;
        dropdown(&r, 270.0, &pal, |ui| {
            let (h, resp) = ui.allocate_exact_size(vec2(270.0, 64.0), Sense::click());
            self.my_face(ui, pos2(h.left() + 36.0, h.center().y), 40.0);
            let name = self.store.data.settings.name.trim().to_string();
            let fallback_name = self
                .store
                .active_account()
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "Your profile".into());
            text(
                ui.painter(),
                h.min + vec2(68.0, 12.0),
                if name.is_empty() {
                    &fallback_name
                } else {
                    &name
                },
                spec(medium(16.0), pal.text, 186.0, 1, 22.0),
            );
            text(
                ui.painter(),
                h.min + vec2(68.0, 33.0),
                "Manage profiles",
                spec(regular(13.0), pal.link, 186.0, 1, 20.0),
            );
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.acts.push(Act::OpenSettingsTab(4));
                ui.close();
            }
            if accounts_snap.len() > 1 {
                let (sep, _) = ui.allocate_exact_size(vec2(270.0, 9.0), Sense::hover());
                ui.painter()
                    .hline(sep.x_range(), sep.center().y, Stroke::new(1.0, pal.line));
                for acct in &accounts_snap {
                    let on = acct.id == active_acct;
                    if menu_item(
                        ui,
                        Some(if on { ICON_CHECK } else { ICON_PERSON.outlined() }),
                        &acct.name,
                        &pal,
                    ) && !on
                    {
                        switch_acct = Some(acct.id.clone());
                    }
                }
            }
            let (sep, _) = ui.allocate_exact_size(vec2(270.0, 9.0), Sense::hover());
            ui.painter()
                .hline(sep.x_range(), sep.center().y, Stroke::new(1.0, pal.line));
            if menu_item(ui, Some(ICON_GROUP.outlined()), "Profile manager", &pal) {
                self.acts.push(Act::OpenSettingsTab(4));
            }
            if menu_item(ui, Some(ICON_PALETTE.outlined()), "Themes", &pal) {
                self.acts.push(Act::OpenSettingsTab(1));
            }
            for (ic, label, route) in [
                (ICON_ACCOUNT_CIRCLE.outlined(), "Your library", Route::You),
                (ICON_HISTORY, "History", Route::History),
                (ICON_DNS.outlined(), "Video server", Route::Server),
                (ICON_SETTINGS.outlined(), "Settings", Route::Settings),
            ] {
                if menu_item(ui, Some(ic), label, &pal) {
                    self.acts.push(Act::Go(route));
                }
            }
            let (ic, label) = if dark {
                (ICON_LIGHT_MODE.outlined(), "Quick switch: Light")
            } else {
                (ICON_DARK_MODE.outlined(), "Quick switch: Dark")
            };
            theme_change = menu_item(ui, Some(ic), label, &pal);
        });
        if let Some(id) = switch_acct {
            self.acts.push(Act::SwitchAccount(id));
        }
        if theme_change {
            self.set_dark(ui.ctx(), !dark);
        }
        self.bell(ui, pos2(right - 72.0, mid));
        let small = bar.width() < 900.0;
        let cw = pill_width(ui, true, if small { "" } else { "Create" });
        let cx0 = right - 100.0 - cw;
        let r = pill(
            ui,
            pos2(cx0, mid - 18.0),
            Some(ICON_ADD),
            if small { "" } else { "Create" },
            Tone::Soft,
            &pal,
        );
        dropdown(&r, 220.0, &pal, |ui| {
            if menu_item(ui, Some(ICON_PLAYLIST_ADD.outlined()), "New playlist", &pal) {
                self.acts.push(Act::NewList);
            }
        });

        // Search, centred like the web page's.
        let lo = bar.left() + if compact_logo { 108.0 } else { 220.0 };
        let hi = cx0 - 20.0;
        let w = (hi - lo).clamp(80.0, 600.0).min((hi - lo).max(80.0));
        let x = (bar.center().x - w / 2.0).clamp(lo, (hi - w).max(lo));
        self.search_box(ui, Rect::from_min_size(pos2(x, mid - 20.0), vec2(w, 40.0)));
    }

    fn logo(&self, ui: &Ui, at: egui::Pos2, compact: bool) -> bool {
        // Our own mark: a little house with a play sign in it.
        let p = ui.painter();
        let c = at + vec2(13.0, 0.0);
        let roof = vec![
            c + vec2(-13.0, -2.0),
            c + vec2(0.0, -13.0),
            c + vec2(13.0, -2.0),
        ];
        p.add(egui::Shape::convex_polygon(
            roof,
            self.pal.red,
            Stroke::NONE,
        ));
        p.rect_filled(
            Rect::from_min_max(c + vec2(-10.0, -4.0), c + vec2(10.0, 11.0)),
            round(3.0),
            self.pal.red,
        );
        p.add(egui::Shape::convex_polygon(
            vec![
                c + vec2(-3.5, -3.5),
                c + vec2(5.5, 2.0),
                c + vec2(-3.5, 7.5),
            ],
            Color32::WHITE,
            Stroke::NONE,
        ));
        let w = if compact {
            0.0
        } else {
            let g = galley(p, NAME, &spec(bold(20.0), self.pal.text, 200.0, 1, 24.0));
            let w = g.size().x;
            p.galley(at + vec2(32.0, -12.0), g, self.pal.text);
            w
        };
        hit(
            ui,
            Rect::from_min_size(at - vec2(4.0, 20.0), vec2(w + 36.0, 40.0)),
            "logo",
        )
        .clicked()
    }

    fn bell(&mut self, ui: &mut Ui, at: egui::Pos2) {
        let pal = self.pal;
        let r = icon_button(
            ui,
            at,
            ICON_NOTIFICATIONS.outlined(),
            &pal,
            "New from your subscriptions",
        );
        if r.clicked() {
            self.want_sub_feed(ui.ctx());
        }
        let cx = &mut cx!(self);
        let feed = &self.sub_feed;
        dropdown(&r, 420.0, &pal, |ui| {
            let (h, _) = ui.allocate_exact_size(vec2(420.0, 36.0), Sense::hover());
            text(
                ui.painter(),
                h.min + vec2(16.0, 4.0),
                "New from your subscriptions",
                spec(medium(16.0), pal.text, 380.0, 1, 22.0),
            );
            let list = match feed {
                Load::Ready(l) => &l[..l.len().min(6)],
                _ => &[],
            };
            for v in list {
                let (r, resp) = ui.allocate_exact_size(vec2(420.0, 76.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 0, pal.fill_hover);
                }
                let f =
                    Rect::from_center_size(pos2(r.left() + 36.0, r.center().y), Vec2::splat(40.0));
                let known = face_of(cx, v);
                face(ui, cx, f, &known, &v.author);
                text(
                    ui.painter(),
                    r.min + vec2(68.0, 10.0),
                    &format!("{}: {}", v.author, v.title),
                    spec(regular(14.0), pal.text, 220.0, 2, 19.0),
                );
                text(
                    ui.painter(),
                    r.min + vec2(68.0, 52.0),
                    &when(v),
                    spec(regular(12.0), pal.sub, 220.0, 1, 16.0),
                );
                let pic =
                    Rect::from_min_size(pos2(r.right() - 116.0, r.top() + 10.0), vec2(100.0, 56.0));
                thumb(ui, cx, pic, v, 6.0);
                if resp.clicked() {
                    cx.acts.push(play(v));
                }
            }
            if list.is_empty() {
                let msg = match feed {
                    Load::Failed(e) => e.clone(),
                    Load::Busy(_) => "Looking for new videos…".into(),
                    _ => "Subscribe to channels and their newest videos appear here.".into(),
                };
                let (r, _) = ui.allocate_exact_size(vec2(420.0, 90.0), Sense::hover());
                text(
                    ui.painter(),
                    r.min + vec2(16.0, 20.0),
                    &msg,
                    spec(regular(14.0), pal.sub, 380.0, 3, 20.0),
                );
            }
        });
    }

    pub fn refresh_page(&mut self, ctx: &egui::Context) {
        self.img.forget_failures();
        self.dearrow.clear();
        match self.route() {
            Route::Subscriptions => {
                self.sub_feed = Load::Idle;
                self.rss_refresh = None;
                self.want_sub_feed(ctx);
            }
            Route::Watch(_) => {
                if let Some(w) = self.watch.take() {
                    let pos = self.status().pos;
                    self.open_video(ctx, w.video, w.queue, w.queue_title, Some(pos));
                }
            }
            Route::Server => {
                self.helper.check(ctx);
                self.check_now();
            }
            _ => self.acts.push(Act::Reload),
        }
        self.toast("Refreshing…");
    }

    pub fn refresh_account_counts(&mut self) {
        self.account_counts_cache.clear();
        let ids: Vec<String> = self.store.accounts.iter().map(|a| a.id.clone()).collect();
        for id in ids {
            let counts = self.store.account_counts(&id);
            self.account_counts_cache.insert(id, counts);
        }
    }

    pub fn account_avatar(&mut self, ctx: &egui::Context, id: &str) -> Option<egui::TextureHandle> {
        if id == self.store.active_account_id {
            return self.me.clone();
        }
        if let Some(cached) = self.account_avatars.get(id) {
            return cached.clone();
        }
        let dir = self.store.account_dir_for(id);
        let tex = crate::profile::load(&dir).map(|p| {
            ctx.load_texture(format!("acct-face-{id}"), p, egui::TextureOptions::LINEAR)
        });
        self.account_avatars.insert(id.into(), tex.clone());
        tex
    }

    pub fn draw_account_face(
        &mut self,
        ui: &Ui,
        id: &str,
        name: &str,
        tint: usize,
        at: egui::Pos2,
        size: f32,
    ) {
        let r = Rect::from_center_size(at, Vec2::splat(size));
        if let Some(t) = self.account_avatar(ui.ctx(), id) {
            picture(ui, r, &t, round(size / 2.0));
            return;
        }
        let [a, b, c] = crate::profile::TINTS[tint % crate::profile::TINTS.len()];
        ui.painter()
            .circle_filled(at, size / 2.0, Color32::from_rgb(a, b, c));
        match name.trim().chars().next() {
            Some(l) => {
                ui.painter().text(
                    at,
                    Align2::CENTER_CENTER,
                    l.to_uppercase(),
                    medium(size * 0.5),
                    Color32::WHITE,
                );
            }
            None => icon(ui.painter(), at, ICON_PERSON, size * 0.62, Color32::WHITE),
        }
    }

    pub fn switch_account(&mut self, ctx: &egui::Context, id: &str) {
        let before = self.store.data.settings.clone();
        if !self.store.switch_account(id) {
            return;
        }
        self.follow_server();
        let st = self.store.data.settings.clone();
        let active_dir = self.store.dir().to_path_buf();
        self.me = crate::profile::load(&active_dir)
            .map(|p| ctx.load_texture("me", p, egui::TextureOptions::LINEAR));
        self.account_avatars.remove(id);
        self.set_theme(ctx, st.resolved_theme_id(), st.accent, false);
        if self.opts.zoom.is_none() {
            ctx.set_zoom_factor(st.zoom_clamped());
        }
        self.proxy_input = st.proxy.clone();
        self.ext_player_input = st.ext_player.clone();
        self.ext_args_input = st.ext_player_args.clone();
        self.sponsor_server_input = st.sponsor_server.clone();
        self.dearrow_server_input = st.dearrow_server.clone();
        self.screenshot_dir_input = st.screenshot_dir.clone();
        self.settings_changed(&before);
        self.sub_feed = Load::Idle;
        self.rss_refresh = None;
        self.sub_feed_cached.clear();
        self.past.clear();
        self.future.clear();
        self.dearrow.clear();
        self.refresh_account_counts();
        self.acts.push(Act::Reload);
        let label = self
            .store
            .active_account()
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "Profile".into());
        self.toast(&format!("Switched to {label}"));
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, theme_id: &str, accent: usize, save: bool) {
        let pal = Pal::for_theme(theme_id, accent);
        self.pal = pal;
        theme::apply(ctx, &self.pal);
        if save {
            self.store.data.settings.theme = theme_id.into();
            self.store.data.settings.dark = pal.dark;
            self.store.data.settings.accent = accent;
            self.store.touch();
        }
    }

    pub fn set_dark(&mut self, ctx: &egui::Context, dark: bool) {
        let id = if dark {
            "youtube-dark"
        } else {
            "youtube-light"
        };
        let accent = self.store.data.settings.accent;
        self.set_theme(ctx, id, accent, true);
    }

    fn search_box(&mut self, ui: &mut Ui, area: Rect) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        let id = Id::unique("search-field");
        let field = Rect::from_min_max(area.min, area.max - vec2(64.0, 0.0));
        let button = Rect::from_min_max(pos2(field.right(), area.top()), area.max);
        let focused = ctx.memory(|m| m.has_focus(id));

        let left = egui::CornerRadius {
            nw: 20,
            sw: 20,
            ne: 0,
            se: 0,
        };
        let right = egui::CornerRadius {
            nw: 0,
            sw: 0,
            ne: 20,
            se: 20,
        };
        let line = if focused { pal.link } else { pal.field_line };
        ui.painter().rect(
            field,
            left,
            pal.field,
            Stroke::new(1.0, line),
            egui::StrokeKind::Inside,
        );
        let r = hit(ui, button, "search-go").on_hover_text("Search");
        ui.painter().rect(
            button,
            right,
            if r.hovered() {
                pal.fill_hover
            } else {
                pal.field_button
            },
            Stroke::new(1.0, pal.field_line),
            egui::StrokeKind::Inside,
        );
        icon(ui.painter(), button.center(), ICON_SEARCH, 22.0, pal.text);
        let mut submit = r.clicked().then(|| self.query.clone());

        let (up, down) = if self.search_open && focused {
            ctx.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                )
            })
        } else {
            (false, false)
        };

        let has_text = !self.query.is_empty();
        let inner = Rect::from_min_max(
            field.min + vec2(16.0, 8.0),
            field.max - vec2(if has_text { 44.0 } else { 8.0 }, 8.0),
        );
        let mut c = ui.new_child(UiBuilder::new().max_rect(inner).id_salt("search-ui"));
        let out = c.put(
            inner,
            egui::TextEdit::singleline(&mut self.query)
                .id(id)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .font(regular(16.0))
                .text_color(pal.text)
                .hint_text(egui::RichText::new("Search or ask a question").color(pal.sub))
                .desired_width(inner.width())
                .align(Align2::LEFT_CENTER),
        );
        if self.focus_search {
            self.focus_search = false;
            out.request_focus();
        }
        if has_text {
            let at = pos2(field.right() - 24.0, field.center().y);
            if icon_button(ui, at, ICON_CLOSE, &pal, "Clear").clicked() {
                self.query.clear();
                out.request_focus();
            }
        }
        if out.gained_focus() {
            self.search_open = true;
        }
        if out.changed() {
            self.search_open = true;
            self.picked = None;
        }

        // Ask the server for suggestions, one question at a time.
        if let Some(result) = self.suggesting.as_ref().and_then(|s| s.take()) {
            self.suggesting = None;
            self.suggestions = result.unwrap_or_default();
        }
        let q = self.query.trim().to_string();
        if self.search_open && focused && self.suggesting.is_none() && q != self.asked_query {
            self.asked_query = q.clone();
            if q.is_empty() || !self.up() {
                self.suggestions.clear();
            } else {
                let api = self.api.clone();
                let q = q.clone();
                self.suggesting = Some(Fetch::run(&ctx, move || api.suggestions(&q)));
            }
        }

        let own: Vec<String> = self
            .store
            .data
            .searches
            .iter()
            .filter(|s| s.to_lowercase().starts_with(&q.to_lowercase()) && **s != q)
            .take(if q.is_empty() { 10 } else { 3 })
            .cloned()
            .collect();
        let mut rows: Vec<(String, bool)> = own.into_iter().map(|s| (s, true)).collect();
        if !q.is_empty() {
            for s in &self.suggestions {
                if rows.len() < 12 && !rows.iter().any(|r| &r.0 == s) {
                    rows.push((s.clone(), false));
                }
            }
        }
        if down && !rows.is_empty() {
            self.picked = Some(self.picked.map_or(0, |p| (p + 1) % rows.len()));
        }
        if up && !rows.is_empty() {
            self.picked = Some(
                self.picked
                    .map_or(rows.len() - 1, |p| (p + rows.len() - 1) % rows.len()),
            );
        }
        if out.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter)) {
            submit = Some(match self.picked.and_then(|p| rows.get(p)) {
                Some(r) => r.0.clone(),
                None => self.query.clone(),
            });
        }
        let mut remove_search: Option<String> = None;
        if self.search_open && !rows.is_empty() {
            let pop = Rect::from_min_size(
                field.left_bottom() + vec2(0.0, 4.0),
                vec2(field.width(), rows.len() as f32 * 36.0 + 24.0),
            );
            egui::Area::new(Id::unique("suggestions"))
                .order(Order::Foreground)
                .fixed_pos(pop.min)
                .show(&ctx, |ui| {
                    ui.set_clip_rect(pop.expand(40.0));
                    ui.allocate_rect(pop, Sense::click());
                    ui.painter().add(
                        egui::Shadow {
                            offset: [0, 4],
                            blur: 32,
                            spread: 0,
                            color: Color32::from_black_alpha(110),
                        }
                        .as_shape(pop, round(12.0)),
                    );
                    ui.painter().rect_filled(pop, round(12.0), pal.menu);
                    for (i, (s, past)) in rows.iter().enumerate() {
                        let r = Rect::from_min_size(
                            pop.min + vec2(0.0, 12.0 + 36.0 * i as f32),
                            vec2(pop.width(), 36.0),
                        );
                        let row_hovered = ui.rect_contains_pointer(r);
                        let click_r = if *past {
                            Rect::from_min_max(r.min, pos2(r.right() - 40.0, r.max.y))
                        } else {
                            r
                        };
                        let resp = hit(ui, click_r, ("sug", i));
                        if row_hovered || resp.hovered() || self.picked == Some(i) {
                            ui.painter().rect_filled(r, 0, pal.fill_hover);
                        }
                        icon(
                            ui.painter(),
                            pos2(r.left() + 26.0, r.center().y),
                            if *past { ICON_HISTORY } else { ICON_SEARCH },
                            20.0,
                            pal.text,
                        );
                        text(
                            ui.painter(),
                            pos2(r.left() + 50.0, r.center().y - 11.0),
                            s,
                            spec(
                                medium(15.0),
                                pal.text,
                                r.width() - if *past { 94.0 } else { 60.0 },
                                1,
                                22.0,
                            ),
                        );
                        if *past && (row_hovered || self.picked == Some(i)) {
                            let xr = Rect::from_center_size(
                                pos2(r.right() - 22.0, r.center().y),
                                Vec2::splat(26.0),
                            );
                            let xresp = hit(ui, xr, ("sug-del", i))
                                .on_hover_text("Remove from search history");
                            if xresp.hovered() {
                                ui.painter().circle_filled(xr.center(), 13.0, pal.fill);
                            }
                            icon(
                                ui.painter(),
                                xr.center(),
                                ICON_CLOSE,
                                16.0,
                                if xresp.hovered() { pal.text } else { pal.sub },
                            );
                            if xresp.clicked() {
                                remove_search = Some(s.clone());
                            }
                        }
                        if resp.clicked() {
                            submit = Some(s.clone());
                        }
                    }
                });
            let outside = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !pop.contains(p) && !area.contains(p))
            });
            if outside || ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.search_open = false;
            }
        }
        if let Some(q) = remove_search {
            self.store.remove_search(&q);
            self.picked = None;
            self.search_open = true;
            out.request_focus();
        }
        if let Some(q) = submit {
            let q = q.trim().to_string();
            self.search_open = false;
            self.picked = None;
            ctx.memory_mut(|m| m.surrender_focus(id));
            if parse_link(&q).is_some() {
                self.query.clear();
                self.acts.push(link_act(&q));
            } else if !q.is_empty() {
                self.store.searched(&q);
                self.acts.push(Act::Go(Route::Search(q)));
            }
        }
    }

    // ------------------------------------------------------------ the side menu

    /// 240 open, 72 narrow, 0 on the watch page, as on the web.
    fn guide_width(&self, window: f32) -> f32 {
        if matches!(self.route(), Route::Watch(_)) || window < 700.0 {
            0.0
        } else if self.store.data.settings.guide_open && window >= 1000.0 {
            240.0
        } else {
            72.0
        }
    }

    fn mini_guide(&mut self, ui: &mut Ui, area: Rect) {
        let pal = self.pal;
        ui.painter().rect_filled(area, 0, pal.bg);
        let route = self.route();
        let no_shorts = self.no_shorts();
        for (i, (full, line, label, to)) in [
            (ICON_HOME, ICON_HOME.outlined(), "Home", Route::Home),
            (ICON_BOLT, ICON_BOLT.outlined(), "Shorts", Route::Shorts),
            (
                ICON_SUBSCRIPTIONS,
                ICON_SUBSCRIPTIONS.outlined(),
                "Subscriptions",
                Route::Subscriptions,
            ),
            (
                ICON_ACCOUNT_CIRCLE,
                ICON_ACCOUNT_CIRCLE.outlined(),
                "You",
                Route::You,
            ),
            (
                ICON_DOWNLOAD,
                ICON_DOWNLOAD.outlined(),
                "Downloads",
                Route::Downloads,
            ),
        ]
        .into_iter()
        .filter(|row| row.3 != Route::Shorts || !no_shorts)
        .enumerate()
        {
            let r = Rect::from_min_size(
                area.min + vec2(4.0, 4.0 + 74.0 * i as f32),
                vec2(64.0, 74.0),
            );
            let resp = hit(ui, r, ("mini", i));
            if resp.hovered() {
                ui.painter().rect_filled(r, round(10.0), pal.fill_hover);
            }
            let on = route == to;
            icon(
                ui.painter(),
                pos2(r.center().x, r.top() + 28.0),
                if on { full } else { line },
                24.0,
                pal.text,
            );
            ui.painter().text(
                pos2(r.center().x, r.top() + 53.0),
                Align2::CENTER_CENTER,
                label,
                regular(10.0),
                pal.text,
            );
            if resp.clicked() {
                self.acts.push(Act::Go(to));
            }
        }
    }

    fn guide(&mut self, ui: &mut Ui, area: Rect) {
        let pal = self.pal;
        ui.painter().rect_filled(area, 0, pal.bg);
        let route = self.route();
        let mut c = ui.new_child(UiBuilder::new().max_rect(area).id_salt("guide"));
        c.set_clip_rect(area.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt("guide-scroll")
            .auto_shrink(false)
            .show(&mut c, |ui| {
                let mut go = None;
                let mut row = |ui: &mut Ui, ic: MaterialIcon, label: &str, to: Route| {
                    let (r, _) = ui.allocate_exact_size(vec2(240.0, 40.0), Sense::hover());
                    let r = Rect::from_min_size(r.min + vec2(12.0, 0.0), vec2(208.0, 40.0));
                    let resp = hit(ui, r, ("guide", label));
                    let on = route == to;
                    if on || resp.hovered() {
                        ui.painter().rect_filled(
                            r,
                            round(10.0),
                            if resp.hovered() {
                                pal.fill_hover
                            } else {
                                pal.fill
                            },
                        );
                    }
                    icon(
                        ui.painter(),
                        pos2(r.left() + 24.0, r.center().y),
                        if on { ic } else { ic.outlined() },
                        24.0,
                        pal.text,
                    );
                    text(
                        ui.painter(),
                        pos2(r.left() + 60.0, r.center().y - 10.0),
                        label,
                        spec(
                            if on { medium(14.0) } else { regular(14.0) },
                            pal.text,
                            140.0,
                            1,
                            20.0,
                        ),
                    );
                    if resp.clicked() {
                        go = Some(to);
                    }
                };
                let line = |ui: &mut Ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(240.0, 25.0), Sense::hover());
                    ui.painter().hline(
                        r.left()..=r.right() - 8.0,
                        r.center().y,
                        Stroke::new(1.0, pal.line),
                    );
                };
                let heading = |ui: &mut Ui, label: &str, to: Option<Route>| {
                    let (r, _) = ui.allocate_exact_size(vec2(240.0, 40.0), Sense::hover());
                    let r = Rect::from_min_size(r.min + vec2(12.0, 0.0), vec2(208.0, 40.0));
                    let w = text(
                        ui.painter(),
                        pos2(r.left() + 12.0, r.center().y - 11.0),
                        label,
                        spec(bold(16.0), pal.text, 180.0, 1, 22.0),
                    )
                    .x;
                    let to = to?;
                    icon(
                        ui.painter(),
                        pos2(r.left() + 12.0 + w + 14.0, r.center().y),
                        ICON_CHEVRON_RIGHT,
                        18.0,
                        pal.text,
                    );
                    hit(ui, r, ("guide-h", label)).clicked().then_some(to)
                };
                ui.add_space(12.0);
                row(ui, ICON_HOME, "Home", Route::Home);
                if !self.store.data.settings.no_shorts {
                    row(ui, ICON_BOLT, "Shorts", Route::Shorts);
                }
                line(ui);
                let mut jump = heading(ui, "Subscriptions", Some(Route::Subscriptions));
                // Profile switcher in the side guide when profiles exist.
                if !self.store.data.profiles.is_empty() {
                    let active_id = self.store.data.settings.active_profile.clone();
                    let active_name = self
                        .store
                        .active_profile()
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| "All subscriptions".into());
                    let active_tint = self.store.active_profile().map(|p| {
                        let [r, g, b] =
                            crate::profile::TINTS[p.color_idx % crate::profile::TINTS.len()];
                        Color32::from_rgb(r, g, b)
                    });
                    let (r, _) = ui.allocate_exact_size(vec2(240.0, 36.0), Sense::hover());
                    let pill_r = Rect::from_min_size(r.min + vec2(12.0, 2.0), vec2(208.0, 32.0));
                    let resp = hit(ui, pill_r, "guide-profile");
                    ui.painter().rect_filled(
                        pill_r,
                        round(8.0),
                        if resp.hovered() {
                            pal.fill_hover
                        } else {
                            pal.fill
                        },
                    );
                    if let Some(col) = active_tint {
                        ui.painter()
                            .circle_filled(pos2(pill_r.left() + 16.0, pill_r.center().y), 5.0, col);
                    } else {
                        icon(
                            ui.painter(),
                            pos2(pill_r.left() + 16.0, pill_r.center().y),
                            ICON_GROUP.outlined(),
                            16.0,
                            pal.sub,
                        );
                    }
                    text(
                        ui.painter(),
                        pos2(pill_r.left() + 30.0, pill_r.center().y - 9.0),
                        &active_name,
                        spec(medium(13.0), pal.text, 150.0, 1, 18.0),
                    );
                    icon(
                        ui.painter(),
                        pos2(pill_r.right() - 16.0, pill_r.center().y),
                        ICON_ARROW_DROP_DOWN,
                        18.0,
                        pal.sub,
                    );
                    let profiles: Vec<(String, String)> = self
                        .store
                        .data
                        .profiles
                        .iter()
                        .map(|p| (p.id.clone(), p.name.clone()))
                        .collect();
                    let mut picked_profile = None;
                    dropdown(&resp, 210.0, &pal, |ui| {
                        if menu_item(
                            ui,
                            active_id.is_empty().then_some(ICON_CHECK),
                            "All subscriptions",
                            &pal,
                        ) {
                            picked_profile = Some(String::new());
                        }
                        for (pid, pname) in &profiles {
                            if menu_item(
                                ui,
                                (active_id == *pid).then_some(ICON_CHECK),
                                pname,
                                &pal,
                            ) {
                                picked_profile = Some(pid.clone());
                            }
                        }
                    });
                    if let Some(pid) = picked_profile {
                        self.acts.push(Act::SwitchProfile(pid));
                    }
                }
                let subs = self.store.active_subs();
                let shown = if self.more_subs {
                    subs.len()
                } else {
                    subs.len().min(7)
                };
                for s in &subs[..shown] {
                    let to = Route::Channel(s.id.clone());
                    if sub_row(ui, &mut cx!(self), s, self.now.route.as_ref() == Some(&to)) {
                        jump = Some(to);
                    }
                }
                if subs.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(240.0, 64.0), Sense::hover());
                    text(
                        ui.painter(),
                        r.min + vec2(24.0, 4.0),
                        "Channels you subscribe to appear here.",
                        spec(regular(13.0), pal.sub, 190.0, 3, 19.0),
                    );
                }
                if subs.len() > 7 {
                    let (r, _) = ui.allocate_exact_size(vec2(240.0, 40.0), Sense::hover());
                    let r = Rect::from_min_size(r.min + vec2(12.0, 0.0), vec2(208.0, 40.0));
                    let resp = hit(ui, r, "more-subs");
                    if resp.hovered() {
                        ui.painter().rect_filled(r, round(10.0), pal.fill_hover);
                    }
                    icon(
                        ui.painter(),
                        pos2(r.left() + 24.0, r.center().y),
                        if self.more_subs {
                            ICON_KEYBOARD_ARROW_UP
                        } else {
                            ICON_KEYBOARD_ARROW_DOWN
                        },
                        24.0,
                        pal.text,
                    );
                    text(
                        ui.painter(),
                        pos2(r.left() + 60.0, r.center().y - 10.0),
                        if self.more_subs {
                            "Show less"
                        } else {
                            "Show more"
                        },
                        spec(regular(14.0), pal.text, 140.0, 1, 20.0),
                    );
                    if resp.clicked() {
                        self.more_subs = !self.more_subs;
                    }
                }
                line(ui);
                jump = heading(ui, "You", Some(Route::You)).or(jump);
                row(ui, ICON_HISTORY, "History", Route::History);
                row(ui, ICON_PLAYLIST_PLAY, "Playlists", Route::Playlists);
                row(ui, ICON_SCHEDULE, "Watch later", Route::Later);
                row(ui, ICON_THUMB_UP, "Liked videos", Route::Liked);
                row(ui, ICON_DOWNLOAD, "Downloads", Route::Downloads);
                if !self.store.data.settings.hide_explore {
                    line(ui);
                    heading(ui, "Explore", None);
                    for (i, t) in crate::pages::TOPICS.iter().enumerate() {
                        row(ui, t.icon, t.name, Route::Topic(i));
                    }
                }
                line(ui);
                row(ui, ICON_SETTINGS, "Settings", Route::Settings);
                row(ui, ICON_DNS, "Video server", Route::Server);
                ui.add_space(24.0);
                if let Some(to) = go.or(jump) {
                    self.acts.push(Act::Go(to));
                }
            });
    }

    // ------------------------------------------------------------ dialogs and notes

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let pal = self.pal;
        let mut keep = true;
        let shown = egui::Modal::new(Id::unique("dialog"))
            .frame(menu_frame(&pal).inner_margin(24))
            .show(ctx, |ui| {
                ui.set_width(320.0);
                let title = |ui: &mut Ui, s: &str| {
                    let (r, _) = ui.allocate_exact_size(vec2(320.0, 40.0), Sense::hover());
                    text(
                        ui.painter(),
                        r.min,
                        s,
                        spec(medium(18.0), pal.text, 320.0, 1, 26.0),
                    );
                };
                let two = |ui: &mut Ui, ok: &str, enabled: bool| -> Option<bool> {
                    ui.add_space(16.0);
                    let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                    let w = pill_width(ui, false, ok);
                    let c = pill_width(ui, false, "Cancel");
                    let mut out = None;
                    if pill(
                        ui,
                        pos2(r.right() - w - 8.0 - c, r.top()),
                        None,
                        "Cancel",
                        Tone::Plain,
                        &pal,
                    )
                    .clicked()
                    {
                        out = Some(false);
                    }
                    let tone = if enabled { Tone::Strong } else { Tone::Soft };
                    if pill(ui, pos2(r.right() - w, r.top()), None, ok, tone, &pal).clicked()
                        && enabled
                    {
                        out = Some(true);
                    }
                    out
                };
                match &dialog {
                    Dialog::SaveTo(v) => {
                        title(ui, "Save video to…");
                        let row = |ui: &mut Ui, label: &str, on: bool| {
                            let (r, resp) =
                                ui.allocate_exact_size(vec2(320.0, 40.0), Sense::click());
                            if resp.hovered() {
                                ui.painter().rect_filled(
                                    r.expand2(vec2(8.0, 0.0)),
                                    round(8.0),
                                    pal.fill_hover,
                                );
                            }
                            icon(
                                ui.painter(),
                                pos2(r.left() + 12.0, r.center().y),
                                if on {
                                    ICON_CHECK_BOX
                                } else {
                                    ICON_CHECK_BOX_OUTLINE_BLANK
                                },
                                24.0,
                                pal.text,
                            );
                            text(
                                ui.painter(),
                                pos2(r.left() + 40.0, r.center().y - 10.0),
                                label,
                                spec(regular(14.0), pal.text, 270.0, 1, 20.0),
                            );
                            resp.clicked()
                        };
                        if row(ui, "Watch later", self.store.is_later(&v.id)) {
                            self.store.toggle_later(v);
                        }
                        let lists: Vec<(String, String, bool)> = self
                            .store
                            .data
                            .lists
                            .iter()
                            .map(|l| {
                                (
                                    l.id.clone(),
                                    l.name.clone(),
                                    l.videos.iter().any(|x| x.id == v.id),
                                )
                            })
                            .collect();
                        egui::ScrollArea::vertical()
                            .max_height(320.0)
                            .show(ui, |ui| {
                                for (id, name, on) in lists {
                                    if row(ui, &name, on) {
                                        self.store.toggle_in_list(&id, v);
                                    }
                                }
                            });
                        ui.add_space(16.0);
                        let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                        if pill(ui, r.min, Some(ICON_ADD), "New playlist", Tone::Soft, &pal)
                            .clicked()
                        {
                            self.dialog_text.clear();
                            self.dialog = Some(Dialog::NewList(Some(v.clone())));
                            keep = false;
                        }
                        let w = pill_width(ui, false, "Done");
                        if pill(
                            ui,
                            pos2(r.right() - w, r.top()),
                            None,
                            "Done",
                            Tone::Strong,
                            &pal,
                        )
                        .clicked()
                        {
                            keep = false;
                        }
                    }
                    Dialog::NewList(v) => {
                        title(ui, "New playlist");
                        let r = text_field(ui, &mut self.dialog_text, "Choose a name", 320.0, &pal);
                        if self.dialog_text.is_empty() && !r.has_focus() {
                            r.request_focus();
                        }
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Create", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                let name = self.dialog_text.clone();
                                self.store.new_list(&name, v.as_ref());
                                self.toast = Some((format!("Playlist \"{name}\" created"), -1.0));
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::RenameList(id) => {
                        title(ui, "Rename playlist");
                        let r = text_field(ui, &mut self.dialog_text, "Playlist name", 320.0, &pal);
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Save", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                let name = self.dialog_text.clone();
                                self.store.rename_list(id, &name);
                                self.toast(&format!("Renamed to \"{name}\""));
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::DeleteList(id) => {
                        title(ui, "Delete this playlist?");
                        note(ui, "The videos themselves aren't affected.", &pal);
                        if let Some(yes) = two(ui, "Delete", true) {
                            if yes {
                                self.store.delete_list(id);
                                self.acts.push(Act::Go(Route::Playlists));
                            }
                            keep = false;
                        }
                    }
                    Dialog::ClearHistory => {
                        title(ui, "Clear watch history?");
                        note(
                            ui,
                            "This removes every watched video and where you stopped in it.",
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Clear history", true) {
                            if yes {
                                self.store.clear_history();
                            }
                            keep = false;
                        }
                    }
                    Dialog::NewProfile => {
                        title(ui, "New profile");
                        let r = text_field(ui, &mut self.dialog_text, "Profile name (e.g. Tech)", 320.0, &pal);
                        if self.dialog_text.is_empty() && !r.has_focus() {
                            r.request_focus();
                        }
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Create", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                let name = self.dialog_text.clone();
                                let idx = self.store.data.profiles.len() % crate::profile::TINTS.len();
                                self.store.create_profile(&name, idx);
                                self.toast(&format!("Profile \"{name}\" created"));
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::RenameProfile(id) => {
                        title(ui, "Rename profile");
                        let r = text_field(ui, &mut self.dialog_text, "Profile name", 320.0, &pal);
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Save", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                let name = self.dialog_text.clone();
                                self.store.rename_profile(id, &name);
                                self.toast(&format!("Renamed profile to \"{name}\""));
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::ImportSubs(subs) => {
                        title(ui, &format!("Import {} channels", subs.len()));
                        note(
                            ui,
                            "Import into your current profile, or type a name below to group them into a new profile.",
                            &pal,
                        );
                        ui.add_space(10.0);
                        text_field(
                            ui,
                            &mut self.dialog_text,
                            "Optional new profile name",
                            320.0,
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Import", true) {
                            if yes {
                                let new_name = self.dialog_text.trim().to_string();
                                let target_profile = if !new_name.is_empty() {
                                    let idx = self.store.data.profiles.len()
                                        % crate::profile::TINTS.len();
                                    Some(self.store.create_profile(&new_name, idx))
                                } else {
                                    let active = self.store.data.settings.active_profile.clone();
                                    (!active.is_empty()).then_some(active)
                                };
                                let added = self
                                    .store
                                    .merge_imported_subs(subs.clone(), target_profile.as_deref());
                                self.sub_feed = Load::Idle;
                                self.toast(&format!("Imported {added} new subscriptions"));
                            }
                            keep = false;
                        }
                    }
                    Dialog::KeyboardShortcuts => {
                        title(ui, "Keyboard shortcuts");
                        egui::ScrollArea::vertical()
                            .max_height(380.0)
                            .show(ui, |ui| {
                                for (keys, what) in [
                                    ("Ctrl + R / F5", "Refresh current page"),
                                    ("Space or K", "Play or pause"),
                                    ("J / L", "Back or forward 10 seconds"),
                                    ("Left / Right", "Back or forward 5 seconds"),
                                    (", / . (paused)", "Previous or next frame"),
                                    ("Up / Down", "Volume"),
                                    ("M", "Mute"),
                                    ("S", "Save video screenshot"),
                                    ("F", "Full screen"),
                                    ("T", "Theater mode"),
                                    ("I", "Miniplayer"),
                                    ("C", "Captions"),
                                    ("0 to 9", "Jump to tenth of video"),
                                    ("Shift + < / >", "Slower or faster"),
                                    ("[ / ]", "Fine speed (±0.05x)"),
                                    ("Shift + N / P", "Next or previous video"),
                                    ("/", "Focus search"),
                                    ("Alt + Left / Right", "Page back or forward"),
                                    ("Ctrl + / - / 0", "Zoom in, out, or reset"),
                                ] {
                                    let (r, _) = ui
                                        .allocate_exact_size(vec2(320.0, 28.0), Sense::hover());
                                    text(
                                        ui.painter(),
                                        r.min + vec2(0.0, 4.0),
                                        keys,
                                        spec(medium(13.0), pal.text, 130.0, 1, 18.0),
                                    );
                                    text(
                                        ui.painter(),
                                        r.min + vec2(134.0, 4.0),
                                        what,
                                        spec(regular(13.0), pal.sub, 186.0, 1, 18.0),
                                    );
                                }
                            });
                        ui.add_space(12.0);
                        let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                        let w = pill_width(ui, false, "Close");
                        if pill(
                            ui,
                            pos2(r.right() - w, r.top()),
                            None,
                            "Close",
                            Tone::Strong,
                            &pal,
                        )
                        .clicked()
                        {
                            keep = false;
                        }
                    }
                    Dialog::NewAccount => {
                        title(ui, "New profile");
                        note(
                            ui,
                            "Each profile has its own subscriptions, history, playlists, and library.",
                            &pal,
                        );
                        ui.add_space(10.0);
                        let r = text_field(
                            ui,
                            &mut self.dialog_text,
                            "Profile name (e.g. Music)",
                            320.0,
                            &pal,
                        );
                        if self.dialog_text.is_empty() && !r.has_focus() {
                            r.request_focus();
                        }
                        ui.add_space(8.0);
                        text_field(
                            ui,
                            &mut self.dialog_bio,
                            "Optional short description",
                            320.0,
                            &pal,
                        );
                        ui.add_space(10.0);
                        let (tr, _) = ui.allocate_exact_size(vec2(320.0, 34.0), Sense::hover());
                        for (i, [a, g, bl]) in crate::profile::TINTS.into_iter().enumerate() {
                            let c = pos2(tr.left() + 16.0 + i as f32 * 34.0, tr.center().y);
                            if hit(
                                ui,
                                Rect::from_center_size(c, Vec2::splat(30.0)),
                                ("atint", i),
                            )
                            .clicked()
                            {
                                self.dialog_tint = i;
                            }
                            if i == self.dialog_tint {
                                ui.painter()
                                    .circle_stroke(c, 13.0, Stroke::new(2.0, pal.text));
                            }
                            ui.painter()
                                .circle_filled(c, 10.0, Color32::from_rgb(a, g, bl));
                        }
                        let named = !self.dialog_text.trim().is_empty();
                        match two(ui, "Create & switch", named) {
                            Some(false) => keep = false,
                            Some(true) => {
                                let id = self.store.create_account(
                                    &self.dialog_text,
                                    self.dialog_tint,
                                    &self.dialog_bio,
                                );
                                self.switch_account(ctx, &id);
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::EditAccount(id) => {
                        title(ui, "Customize profile");
                        text_field(ui, &mut self.dialog_text, "Profile name", 320.0, &pal);
                        ui.add_space(8.0);
                        text_field(
                            ui,
                            &mut self.dialog_bio,
                            "Optional short description",
                            320.0,
                            &pal,
                        );
                        ui.add_space(10.0);
                        let (tr, _) = ui.allocate_exact_size(vec2(320.0, 34.0), Sense::hover());
                        for (i, [a, g, bl]) in crate::profile::TINTS.into_iter().enumerate() {
                            let c = pos2(tr.left() + 16.0 + i as f32 * 34.0, tr.center().y);
                            if hit(
                                ui,
                                Rect::from_center_size(c, Vec2::splat(30.0)),
                                ("etint", i),
                            )
                            .clicked()
                            {
                                self.dialog_tint = i;
                            }
                            if i == self.dialog_tint {
                                ui.painter()
                                    .circle_stroke(c, 13.0, Stroke::new(2.0, pal.text));
                            }
                            ui.painter()
                                .circle_filled(c, 10.0, Color32::from_rgb(a, g, bl));
                        }
                        let named = !self.dialog_text.trim().is_empty();
                        match two(ui, "Save", named) {
                            Some(false) => keep = false,
                            Some(true) => {
                                self.store.update_account(
                                    id,
                                    &self.dialog_text,
                                    self.dialog_tint,
                                    &self.dialog_bio,
                                );
                                self.toast("Profile updated");
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::DeleteFile(path, name) => {
                        title(ui, "Delete this file?");
                        note(
                            ui,
                            &format!("\"{name}\" is removed from your computer for good."),
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Delete file", true) {
                            if yes {
                                let root = self.download_root();
                                // A file that is playing is let go first.
                                let id = format!("{}{}", downloads::FILE, path.display());
                                if self.watch.as_ref().is_some_and(|w| w.video.id == id) {
                                    self.close_video();
                                    self.acts.push(Act::Go(Route::Downloads));
                                }
                                match downloads::delete(&root, path) {
                                    Ok(()) => self.toast("File deleted"),
                                    Err(e) => self.toast(&e),
                                }
                                self.downloads.library.look(&root, 0);
                            }
                            keep = false;
                        }
                    }
                    Dialog::DeleteAccount(id) => {
                        title(ui, "Delete this profile?");
                        note(
                            ui,
                            "This permanently removes this profile's subscriptions, history, playlists, and saved data.",
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Delete profile", true) {
                            if yes && self.store.delete_account(id) {
                                let active_dir = self.store.dir().to_path_buf();
                                self.me = crate::profile::load(&active_dir).map(|p| {
                                    ctx.load_texture("me", p, egui::TextureOptions::LINEAR)
                                });
                                self.account_avatars.remove(id);
                                self.refresh_account_counts();
                                self.sub_feed = Load::Idle;
                                self.acts.push(Act::Reload);
                                self.toast("Profile deleted");
                            }
                            keep = false;
                        }
                    }
                }
            });
        if shown.should_close() {
            keep = false;
        }
        if keep && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }

    fn show_toast(&mut self, ctx: &egui::Context, view: Rect) {
        let now = self.clock();
        let Some((msg, at)) = &mut self.toast else {
            return;
        };
        if *at < 0.0 {
            *at = now;
        }
        let age = now - *at;
        if age > 3.0 {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_secs_f64((3.05 - age).max(0.01)));
        let p = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("toast")));
        let pal = self.pal;
        let g = galley(&p, msg, &spec(regular(14.0), pal.on_strong, 500.0, 1, 20.0));
        let r = Rect::from_min_size(
            view.left_bottom() + vec2(24.0, -72.0),
            g.size() + vec2(32.0, 28.0),
        );
        p.rect_filled(r, round(8.0), pal.strong);
        p.galley(r.min + vec2(16.0, 14.0), g, pal.on_strong);
    }

    /// Prints how evenly the last frames came, leaving out the first second.
    fn say_timings(&mut self) {
        let from = self.beats.first().map(|b| b.0 + Duration::from_secs(1));
        let beats: Vec<_> = std::mem::take(&mut self.beats)
            .into_iter()
            .filter(|b| Some(b.0) >= from)
            .collect();
        let sorted = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v
        };
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let gaps = sorted(beats.windows(2).map(|w| ms(w[1].0 - w[0].0)).collect());
        let work = sorted(beats.iter().map(|b| ms(b.1)).collect());
        if gaps.is_empty() {
            return;
        }
        let at = |v: &[f64], p: f64| v[((v.len() - 1) as f64 * p) as usize];
        for (name, v) in [("between frames", &gaps), ("work per frame", &work)] {
            println!(
                "{name}: {} counted, middle {:.2} ms, 95% under {:.2}, 99% under {:.2}, longest {:.2}",
                v.len(),
                at(v, 0.5),
                at(v, 0.95),
                at(v, 0.99),
                at(v, 1.0)
            );
        }
        let late = gaps.iter().filter(|g| **g > at(&gaps, 0.5) * 1.9).count();
        println!("late frames: {late}");
        let mut worst: Vec<_> = beats
            .windows(2)
            .map(|w| (ms(w[1].0 - w[0].0), ms(w[0].1), ms(w[0].0 - beats[0].0)))
            .collect();
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (gap, own, when) in worst.iter().take(6) {
            println!(
                "  {gap:.1} ms gap, {own:.1} of it ours, at {:.2} s",
                when / 1000.0
            );
        }
    }

    fn take_shot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.opts.screenshot.clone() else {
            return;
        };
        ctx.request_repaint();
        if self.frame >= self.opts.frames && !self.shot_asked {
            self.shot_asked = true;
            let done = self.shot_done.clone();
            ctx.request_screenshot(move |img| {
                let [w, h] = img.resolution();
                let bytes: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
                if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    let _ = std::fs::create_dir_all(dir);
                }
                let ok = image::save_buffer(
                    &path,
                    &bytes,
                    w as u32,
                    h as u32,
                    image::ExtendedColorType::Rgba8,
                );
                if let Err(e) = &ok {
                    eprintln!("The picture couldn't be saved: {e}");
                }
                *done.lock().unwrap() = Some(ok.is_ok());
            });
        }
        if self.shot_done.lock().unwrap().is_some() {
            if self.opts.timings {
                self.say_timings();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn sub_row(ui: &mut Ui, cx: &mut Cx, s: &Sub, on: bool) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(240.0, 40.0), Sense::hover());
    let r = Rect::from_min_size(r.min + vec2(12.0, 0.0), vec2(208.0, 40.0));
    let resp = hit(ui, r, ("sub", &s.id));
    if on || resp.hovered() {
        ui.painter().rect_filled(r, round(10.0), cx.pal.fill_hover);
    }
    let f = Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), Vec2::splat(24.0));
    face(ui, cx, f, &face_key(&s.avatar, &s.id), &s.name);
    text(
        ui.painter(),
        pos2(r.left() + 60.0, r.center().y - 10.0),
        &s.name,
        spec(regular(14.0), cx.pal.text, 140.0, 1, 20.0),
    );
    resp.clicked()
}

pub fn note(ui: &mut Ui, s: &str, pal: &Pal) {
    let w = ui.available_width();
    let g = galley(ui.painter(), s, &spec(regular(14.0), pal.sub, w, 6, 20.0));
    let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
    ui.painter().galley(r.min, g, pal.sub);
}

pub fn text_field(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    width: f32,
    pal: &Pal,
) -> egui::Response {
    let (r, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
    ui.painter().rect(
        r,
        round(8.0),
        pal.field,
        Stroke::new(1.0, pal.field_line),
        egui::StrokeKind::Inside,
    );
    let inner = r.shrink2(vec2(14.0, 10.0));
    ui.new_child(UiBuilder::new().max_rect(inner).id_salt(("field", hint)))
        .put(
            inner,
            egui::TextEdit::singleline(value)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .font(regular(15.0))
                .hint_text(egui::RichText::new(hint).color(pal.sub))
                .desired_width(inner.width())
                .align(Align2::LEFT_CENTER),
        )
}

#[derive(Clone, Copy)]
enum Nudge {
    Points(f32),
    Screens(f32),
}

/// Turns one rehearsed step into the events a mouse or keyboard would make.
fn rehearse(step: &str) -> Vec<egui::Event> {
    let mut words = step.split_whitespace();
    let what = words.next().unwrap_or("");
    let rest: Vec<&str> = words.collect();
    let at = || {
        let n = |i: usize| rest.get(i).and_then(|w| w.parse().ok()).unwrap_or(0.0);
        pos2(n(0), n(1))
    };
    let button = |pressed| egui::Event::PointerButton {
        pos: at(),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    match what {
        "move" => vec![egui::Event::PointerMoved(at())],
        "down" => vec![egui::Event::PointerMoved(at()), button(true)],
        "up" => vec![egui::Event::PointerMoved(at()), button(false)],
        "type" => vec![egui::Event::Text(rest.join(" "))],
        // "wheel -1" is one notch down; "pan -20" moves two fingers, "lift" lets go.
        "wheel" | "pan" | "lift" => vec![egui::Event::MouseWheel {
            unit: if what == "wheel" {
                egui::MouseWheelUnit::Line
            } else {
                egui::MouseWheelUnit::Point
            },
            delta: vec2(0.0, at().x),
            phase: if what == "lift" {
                egui::TouchPhase::End
            } else {
                egui::TouchPhase::Move
            },
            source: egui::MouseWheelSource::Unknown,
            modifiers: Default::default(),
        }],
        "key" | "shift" => rest
            .first()
            .and_then(|k| Key::from_name(k))
            .map(|key| {
                let modifiers = if what == "shift" {
                    egui::Modifiers::SHIFT
                } else {
                    egui::Modifiers::NONE
                };
                [true, false]
                    .map(|pressed| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    })
                    .to_vec()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.opts.screenshot.is_none() {
            self.smooth(raw);
            return;
        }
        // The real mouse and keyboard stay out of a check, wherever the pointer happens to be.
        raw.events.clear();
        raw.focused = true;
        // One step per drawn frame, so a press and its release never fall together.
        if self.rehearsed.is_empty() {
            if let Some((at, step)) = self.opts.steps.get(self.steps_done) {
                if *at <= self.frame {
                    raw.events.extend(rehearse(step));
                    self.steps_done += 1;
                }
            }
            self.smooth(raw);
            self.rehearsed = std::mem::take(&mut raw.events);
        }
        raw.events = self.rehearsed.clone();
    }

    /// Runs before every frame, and by itself while the window is on another workspace or behind
    /// a full-screen one, so that music goes on to the next video there too.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.opts.screenshot.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
        self.watch_server(ctx);
        self.tick_video(ctx);
        self.dearrow.tick();
        self.poll_sub_feed();
        self.tick_downloads();
        if let Some(r) = self.import_job.as_ref().and_then(|j| j.take()) {
            self.import_job = None;
            match r {
                Ok(ImportOutcome::Subs(subs)) => {
                    self.dialog_text.clear();
                    self.dialog = Some(Dialog::ImportSubs(subs));
                }
                Ok(ImportOutcome::Backup(data)) => {
                    let before = self.store.data.settings.clone();
                    self.store.replace_all(*data);
                    let dark = self.store.data.settings.dark;
                    self.set_dark(ctx, dark);
                    self.set_zoom(ctx, self.store.data.settings.zoom_clamped(), false);
                    self.settings_changed(&before);
                    self.sub_feed = Load::Idle;
                    self.toast("Library restored from backup");
                }
                Ok(ImportOutcome::Saved(msg)) => self.toast(&msg),
                Err(e) if !e.is_empty() => self.toast(&e),
                Err(_) => {}
            }
        }
        if let Some(r) = self.resolving.as_ref().and_then(|r| r.take()) {
            self.resolving = None;
            match r {
                Ok(id) => self.acts.push(Act::Go(Route::Channel(id))),
                Err(e) => self.toast(&e),
            }
        }
        if let Some(r) = self.dearrow_test.as_ref().and_then(|t| t.take()) {
            self.dearrow_test = None;
            match r {
                Ok(msg) => {
                    self.dearrow_test_msg = Some(msg.clone());
                    self.toast(&msg);
                }
                Err(e) => {
                    let msg = format!("DeArrow check failed: {e}");
                    self.dearrow_test_msg = Some(msg.clone());
                    self.toast(&msg);
                }
            }
        }
        if let Some(r) = self.choosing.as_ref().and_then(|c| c.take()) {
            self.choosing = None;
            let target = self.choosing_for.take();
            match r {
                Ok(p) => {
                    let active = target
                        .as_deref()
                        .is_none_or(|id| id == self.store.active_account_id);
                    if active {
                        self.me = Some(ctx.load_texture("me", p, egui::TextureOptions::LINEAR));
                    } else if let Some(id) = target {
                        let tex = ctx.load_texture(
                            format!("acct-face-{id}"),
                            p,
                            egui::TextureOptions::LINEAR,
                        );
                        self.account_avatars.insert(id, Some(tex));
                    }
                    self.toast("That's the new picture");
                }
                Err(e) if !e.is_empty() => self.toast(&e),
                Err(_) => {}
            }
        }
        self.carry_out(ctx);
        self.store.save_if_needed(false);
        if self.store.waiting() {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.pal.bg.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.render_gl_frame(frame);
        let began = Instant::now();
        // A hidden window gets a few frames a second; each then stands for the time it took.
        let gap = (began - std::mem::replace(&mut self.drawn, began)).as_secs_f64();
        self.frame += if gap > 0.15 { (gap * 60.0) as u64 } else { 1 };
        if self.scroller.moving() {
            ctx.request_repaint();
        }
        self.img.tick();
        self.keys(&ctx);

        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0, self.pal.bg);
        let on_watch = matches!(self.route(), Route::Watch(_));
        if self.fullscreen && on_watch {
            self.player(ui, all, Mode::Full);
        } else {
            let bar = Rect::from_min_size(all.min, vec2(all.width(), 56.0));
            let gw = self.guide_width(all.width());
            let side = Rect::from_min_max(bar.left_bottom(), pos2(all.left() + gw, all.bottom()));
            let page = Rect::from_min_max(pos2(all.left() + gw, bar.bottom()), all.max);
            let key = self.now.key;
            let mut c = ui.new_child(UiBuilder::new().max_rect(page).id_salt(("page", key)));
            c.set_clip_rect(page);
            self.page(&mut c);
            if gw > 100.0 {
                self.guide(ui, side);
            } else if gw > 0.0 {
                self.mini_guide(ui, side);
            }
            self.masthead(ui, bar);

            if self.watch.is_some() && !on_watch && self.route() != Route::Shorts {
                self.miniplayer(&ctx, page);
            }
            if self.drawer {
                self.show_drawer(&ctx, all);
            }
        }
        self.download_sheet(&ctx);
        self.dialogs(&ctx);
        self.show_toast(&ctx, all);
        self.carry_out(&ctx);
        self.nudge = None;
        self.rehearsed.clear();
        if self.opts.timings {
            self.beats.push((began, began.elapsed()));
        }
        self.take_shot(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.store.save_if_needed(true);
        self.engine = None;
        self.downloads.close();
    }
}

impl App {
    fn smooth(&mut self, raw: &mut egui::RawInput) {
        let now = raw
            .time
            .unwrap_or_else(|| self.started.elapsed().as_secs_f64());
        self.scroller.pace = self.store.data.settings.scroll_pace();
        self.scroller.frame(now, &mut raw.events);
    }

    fn show_drawer(&mut self, ctx: &egui::Context, all: Rect) {
        egui::Area::new(Id::unique("drawer"))
            .order(Order::Foreground)
            .fixed_pos(all.min)
            .show(ctx, |ui| {
                ui.set_clip_rect(all);
                let back = ui.allocate_rect(all, Sense::click());
                ui.painter()
                    .rect_filled(all, 0, Color32::from_black_alpha(128));
                let panel = Rect::from_min_size(all.min, vec2(240.0, all.height()));
                ui.interact(panel, ui.scope_id().with("drawer-panel"), Sense::click());
                ui.painter().rect_filled(panel, 0, self.pal.bg);
                let top = pos2(panel.left() + 36.0, panel.top() + 28.0);
                if icon_button(ui, top, ICON_MENU, &self.pal, "Close menu").clicked()
                    || back.clicked()
                {
                    self.drawer = false;
                }
                if self.logo(ui, pos2(panel.left() + 72.0, panel.top() + 28.0), false) {
                    self.acts.push(Act::Go(Route::Home));
                }
                let mut list = panel;
                list.min.y += 56.0;
                self.guide(ui, list);
            });
    }
}
