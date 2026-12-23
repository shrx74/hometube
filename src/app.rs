//! The window: top bar, side menu, moving between pages, and carrying out what was pressed.

use crate::api::*;
use crate::db::Trouble;
use crate::dearrow::DeArrowCache;
use crate::downloads::{self, Downloads, Rules};
use crate::downloads_ui::Sheet;
use crate::images::Images;
use crate::import::ImportOutcome;
use crate::keys;
use crate::motion;
use crate::mpv::{GlInit, Player};
use crate::net::Rule;
use crate::pages::Filters;
use crate::preview::HoverPreview;
use crate::rss::ChannelRefresh;
use crate::scroll::{Scroller, SwipeDir, SwipeNav};
use crate::server::{Helper, Job};
use crate::store::{Data, Settings, Store, Sub};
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
            preview: &mut $s.preview,
            store: &mut $s.store,
            acts: &mut $s.acts,
            dl: &$s.downloads,
            base: $s.api.base(),
        }
    };
}
pub(crate) use cx;

pub const NAME: &str = "HomeTube";

/// Entries of the side menu that can be left out: name in the settings file, and label.
pub const GUIDE: [(&str, &str); 9] = [
    ("shorts", "Shorts"),
    ("subscriptions", "Subscriptions"),
    ("history", "History"),
    ("playlists", "Playlists"),
    ("later", "Watch later"),
    ("liked", "Liked videos"),
    ("downloads", "Downloads"),
    ("stats", "Stats"),
    ("server", "Video server"),
];

/// The picture a check asked for.
#[derive(Default)]
pub struct Shot {
    asked: bool,
    done: Arc<Mutex<Option<bool>>>,
}

impl Shot {
    /// Takes it once `frame` is late enough, then closes the window. True when it is saved.
    pub fn take(&mut self, ctx: &egui::Context, opts: &Options, frame: u64) -> bool {
        let Some(path) = opts.screenshot.clone() else {
            return false;
        };
        ctx.request_repaint();
        if frame >= opts.frames && !self.asked {
            self.asked = true;
            let done = self.done.clone();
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
        let saved = self.done.lock().unwrap().is_some();
        if saved {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        saved
    }
}

/// Our own mark: a little house with a play sign in it.
pub fn house(p: &egui::Painter, c: egui::Pos2, size: f32, red: Color32) {
    let at = |x: f32, y: f32| c + vec2(x, y) * size;
    let roof = vec![at(-13.0, -2.0), at(0.0, -13.0), at(13.0, -2.0)];
    p.add(egui::Shape::convex_polygon(roof, red, Stroke::NONE));
    p.rect_filled(
        Rect::from_min_max(at(-10.0, -4.0), at(10.0, 11.0)),
        round(3.0 * size),
        red,
    );
    p.add(egui::Shape::convex_polygon(
        vec![at(-3.5, -3.5), at(5.5, 2.0), at(-3.5, 7.5)],
        Color32::WHITE,
        Stroke::NONE,
    ));
}

/// When the program began, for --timings.
pub static LAUNCHED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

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
    /// Keep the window visible during a --screenshot run.
    pub visible: bool,
    pub setup: Option<String>,
    /// Rehearsed input for checks: (frame, what), such as (40, "click 200 300").
    pub steps: Vec<(u64, String)>,
    /// A check with a library of its own that it may change.
    pub writes: bool,
}

impl Options {
    /// What is left of a check after so many frames.
    pub fn after(&self, frame: u64) -> Self {
        let mut o = self.clone();
        o.steps.retain(|s| s.0 > frame);
        o.steps.iter_mut().for_each(|s| s.0 -= frame);
        o.frames = o.frames.saturating_sub(frame);
        o
    }

    /// A check looks at the library but never changes it.
    pub fn read_only(&self) -> bool {
        self.screenshot.is_some() && !(self.writes && self.data_dir.is_some())
    }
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
    DeleteGroup(String),
    ImportSubs(Vec<Sub>),
    /// The library can't be used, and what can be done about it.
    Closed(Trouble, Option<(PathBuf, String)>),
    /// What happened to the library. It stays until it is closed.
    Notes(Vec<String>),
    /// A backup, and what of it can't be taken over.
    Restore(Box<Data>, crate::import::Sifted),
    NewAccount,
    EditAccount(String),
    DeleteAccount(String),
    DeleteFile(PathBuf, String),
    Note(Box<crate::notes::Draft>),
    ClearStats,
    Password(crate::lock::PassDo),
    /// A daily limit is reached: for Shorts alone, or everything.
    Limit(bool),
    /// Seconds watched in one go, and whether the video was paused for it.
    Break(f64, bool),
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
    pub caption_due: Option<crate::watch::PendingCaption>,
    pub data_dir: PathBuf,
    pub custom_dir: bool,
    pub last_flip: f64,
    pub flip_armed: bool,
    pub conn: Conn,
    /// Checks in a row that failed while the server was thought to be up.
    misses: u32,
    pub tried: Option<Tried>,
    /// When "Check again" was pressed.
    pub look_asked: Option<Instant>,
    started: Instant,
    pub scroller: Scroller,
    pub swipe: SwipeNav,
    pub no_swipe_rects: Vec<Rect>,
    pub pending_swipe: Option<SwipeDir>,
    pub preview: HoverPreview,
    pub ahead: crate::ahead::Ahead,
    /// Keys that scroll: how far, in points or in screenfuls.
    nudge: Option<Nudge>,
    beats: Vec<(Instant, Duration)>,
    /// With --timings: when a video was opened, until it plays.
    pub video_asked: Option<Instant>,
    checking: Option<Fetch<String>>,
    checked_at: f64,
    /// The pages of the tab on screen; see `tabs` for how it gets here.
    pub past: Vec<Entry>,
    pub future: Vec<Entry>,
    pub now: Entry,
    next_key: u64,
    pub tabs: Vec<crate::tabs::Tab>,
    /// The place in `tabs` of the one on screen.
    pub here: usize,
    /// The name-number of the tab whose video plays, or played last.
    pub stage: u64,
    /// At work for a tab that isn't on screen.
    pub behind: bool,
    /// Players without a tab, kept for the next video.
    pub spare: Vec<Player>,
    /// Tabs that were closed, and where they were.
    pub closed: Vec<(usize, crate::tabs::Tab)>,
    pub tab_ids: u64,
    /// Counts the times a tab was looked at.
    pub uses: u64,
    /// The tab being dragged, and where in it the pointer took hold.
    pub tab_drag: Option<(u64, f32)>,
    pub strip_at: f32,
    pub strip_seen: (usize, usize),
    pub fullscreen: bool,
    /// The small always-on-top player window: the size to go back to.
    pub popout: Option<egui::Vec2>,
    /// When the sleep timer pauses the video.
    pub sleep: Option<crate::watch::Sleep>,
    /// The window's last ordinary size, saved when the app closes.
    geometry: Option<crate::window::Geometry>,
    /// Media keys and the desktop's playback controls.
    media: crate::media::Media,
    /// The look for a newer HomeTube, and what it found.
    update_job: Option<Fetch<Option<String>>>,
    pub new_version: Option<String>,
    pub bell: crate::alerts::Bell,
    pub held: Option<crate::watch::Held>,
    pub drawer: bool,
    more_subs: bool,
    pub query: String,
    pub asked_query: String,
    suggestions: Vec<String>,
    suggesting: Option<Fetch<Vec<String>>>,
    pub search_open: bool,
    picked: Option<usize>,
    focus_search: bool,
    pub dialog: Option<Dialog>,
    pub dialog_text: String,
    pub dialog_bio: String,
    pub dialog_tint: usize,
    pub settings_tab: usize,
    /// Settings layout held while the size buttons are being clicked: (wide, until).
    pub settings_hold: Option<(bool, f64)>,
    pub settings_wide: bool,
    pub dearrow_test: Option<Fetch<String>>,
    pub dearrow_test_msg: Option<String>,
    pub account_avatars: HashMap<String, Option<egui::TextureHandle>>,
    pub account_counts_cache: HashMap<String, (usize, usize, usize)>,
    pub choosing_for: Option<String>,
    toast: Option<(String, f64)>,
    /// When the person was last told that saving doesn't work.
    told_unsaved: Option<Instant>,
    /// What the "Undo" on that toast puts back.
    undo: Option<crate::store::Removed>,
    /// The note being written belongs to a moment, not to the whole video.
    pub note_timed: bool,
    pub usage: crate::stats_ui::Usage,
    /// What is typed into the search in Settings, and what it found.
    pub find: crate::settings_ui::Find,
    pub transcript_find: String,
    /// Go back to the password page.
    pub lock_now: bool,
    pub pass: crate::lock::PassForm,
    /// Kept while this window has the library open.
    pub alone: Option<crate::vault::Alone>,
    /// When a key or the mouse was last used.
    pub touched: crate::lock::Since,
    /// The time of the input that was looked at last.
    pub input_at: f64,
    pub discord: crate::discord::Discord,
    pub discord_input: String,
    pub keeper: crate::kept::Keeper,
    /// The shortcut being chosen in Settings: what for, and the keys it takes the place of.
    pub recording: Option<(&'static str, Option<String>)>,
    pub sub_feed: Load<Vec<Video>>,
    pub sub_feed_for: u64,
    pub sub_feed_profile: String,
    pub sub_feed_cached: Vec<Video>,
    pub rss_refresh: Option<Fetch<(Vec<ChannelRefresh>, Option<String>)>>,
    pub sub_hide_watched: bool,
    pub sub_hide_live: bool,
    pub sub_search: String,
    pub playlist_search: String,
    pub playlist_sort: usize,
    pub playlist_drag: Option<(String, usize)>,
    saveto_creating: bool,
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
    pub frame: u64,
    /// When the last frame was drawn, for picture runs in a window that isn't on screen.
    drawn: Instant,
    steps_done: usize,
    /// Rehearsed input that no drawn frame has taken in yet.
    rehearsed: Vec<egui::Event>,
    shot: Shot,
}

impl App {
    pub fn new(
        ctx: &egui::Context,
        gl_init: Option<GlInit>,
        opts: Options,
        key: Option<crate::vault::Key>,
        alone: Option<crate::vault::Alone>,
    ) -> Self {
        // Handle Ctrl/Cmd + / - / 0 ourselves so the chosen scale is remembered.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        // A hidden check window may get one frame a second; its rehearsed press and release
        // must still count as a click.
        if opts.screenshot.is_some() {
            ctx.options_mut(|o| o.input_options.max_click_duration = 30.0);
        }
        let custom_dir = opts.data_dir.is_some();
        let dir = opts
            .data_dir
            .clone()
            .unwrap_or_else(crate::store::default_dir);
        let read_only = opts.read_only();
        let locked = key.is_some();
        let mut store = Store::open(&dir, read_only, key);
        if locked {
            crate::lock::make_private(&crate::vault::private_cache());
        }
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
        let cache_dir = crate::images::cache_dir(&dir, custom_dir);
        let st_init = store.data.settings.clone();
        motion::set_still(st_init.less_motion);
        let active_dir = store.dir().to_path_buf();
        let dl_rules = Rules::of(&st_init);
        let downloads = Downloads::new(
            ctx,
            &dir,
            dl_rules.clone(),
            read_only,
            !read_only || opts.download_dir.is_some(),
        );
        let initial_dl_root = opts.download_dir.clone().unwrap_or_else(|| {
            let own = st_init.download_dir.trim();
            if own.is_empty() {
                downloads::default_folder()
            } else {
                own.into()
            }
        });
        let mut app = Self {
            downloads,
            dl_rules,
            sheet: None,
            dl_link: String::new(),
            dl_list: None,
            dl_pick: None,
            dl_update: None,
            img: Images::new(ctx, &api, cache_dir, initial_dl_root, read_only || locked),
            dearrow: DeArrowCache::default(),
            preview: {
                let mut p = HoverPreview::new(read_only);
                p.set_rule(&Rule::of(&st_init));
                p
            },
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
            data_dir: dir.clone(),
            custom_dir,
            last_flip: 0.0,
            flip_armed: true,
            conn: Conn::Checking,
            misses: 0,
            tried: None,
            look_asked: None,
            started: Instant::now(),
            scroller: Scroller::default(),
            swipe: SwipeNav::default(),
            no_swipe_rects: Vec::new(),
            pending_swipe: None,
            ahead: Default::default(),
            nudge: None,
            beats: Vec::new(),
            video_asked: None,
            checking: None,
            checked_at: -100.0,
            past: Vec::new(),
            future: Vec::new(),
            now: Entry::default(),
            next_key: 1,
            tabs: Vec::new(),
            here: 0,
            stage: 0,
            behind: false,
            spare: Vec::new(),
            closed: Vec::new(),
            tab_ids: 0,
            uses: 0,
            tab_drag: None,
            strip_at: 0.0,
            strip_seen: (0, 0),
            fullscreen: false,
            popout: None,
            sleep: None,
            geometry: None,
            media: crate::media::Media::new(ctx, opts.screenshot.is_none()),
            update_job: (!read_only && st_init.update_check).then(|| {
                let proxy = st_init.proxy.clone();
                Fetch::run(ctx, move || crate::updates::newer_version(&proxy))
            }),
            new_version: None,
            bell: Default::default(),
            held: None,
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
            settings_hold: None,
            settings_wide: true,
            dearrow_test: None,
            dearrow_test_msg: None,
            account_avatars: HashMap::new(),
            account_counts_cache: HashMap::new(),
            choosing_for: None,
            toast: None,
            undo: None,
            told_unsaved: None,
            note_timed: false,
            usage: Default::default(),
            find: Default::default(),
            transcript_find: String::new(),
            lock_now: false,
            pass: Default::default(),
            alone,
            touched: crate::lock::Since::now(),
            input_at: 0.0,
            discord: Default::default(),
            discord_input: st_init.discord_app.clone(),
            keeper: Default::default(),
            recording: None,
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
            playlist_drag: None,
            saveto_creating: false,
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
            shot: Shot::default(),
            opts,
        };
        if locked && !read_only {
            // Usually long gone, unless HomeTube was cut off while the password was being set.
            app.clear_watched_traces();
        }
        app.look_at_library();
        let first = app.opts.open.clone();
        app.downloads.library.look(&app.download_root(), 0);
        app.open_tabs(ctx, first.as_deref());
        app
    }

    /// The page that a new window or tab starts with.
    pub fn landing(&self) -> Route {
        if self.opts.screenshot.is_some() {
            return Route::Home;
        }
        match self.store.data.settings.landing.as_str() {
            "subscriptions" => Route::Subscriptions,
            "playlists" => Route::Playlists,
            "later" => Route::Later,
            "history" => Route::History,
            _ => Route::Home,
        }
    }

    /// Opens a page named on the command line: a video address or "search:cats", "history"…
    pub fn open_named(&mut self, what: &str) {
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
            "stats" => Route::Stats,
            "settings" => {
                self.settings_tab = match rest {
                    "theme" | "themes" | "appearance" => 1,
                    "player" | "playback" => 2,
                    "external" | "proxy" | "network" | "advanced" => 3,
                    "profiles" | "profile" => 4,
                    "distraction" | "focus" => 5,
                    "privacy" | "data" => 6,
                    "sponsor" | "dearrow" => 8,
                    "downloads" => 9,
                    "shortcuts" | "keys" => 10,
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
            "list" => Route::List(rest.into()),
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

    pub fn entry_for(&mut self, route: Route) -> Entry {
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
        if !self.behind {
            self.preview.stop();
            self.swipe.cancel();
            self.playlist_drag = None;
            self.drawer = false;
            self.search_open = false;
        }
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
        self.preview.stop();
        self.swipe.cancel();
        self.playlist_drag = None;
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
        if (self.fullscreen || self.popout.is_some()) && !self.behind {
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

    pub fn arrived(&mut self, ctx: &egui::Context) {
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

    pub fn sub_cache_dir(&self) -> PathBuf {
        if self.store.has_password() {
            return crate::vault::private_cache();
        }
        crate::subtitles::cache_dir(&self.data_dir, self.custom_dir)
    }

    /// Makes pages and the player follow changed settings live.
    pub fn settings_changed(&mut self, ctx: &egui::Context, before: &Settings) {
        let now = self.store.data.settings.clone();
        motion::set_still(now.less_motion);
        if now.download_dir != before.download_dir {
            self.img.set_download_root(self.download_root());
        }
        if now.fallback_servers != before.fallback_servers && self.opts.server.is_none() {
            self.api.set_servers(now.all_servers());
        }
        if now.proxy != before.proxy {
            if let Err(e) = self.api.set_proxy(&now.proxy) {
                self.toast(&e);
            }
        }
        let rule = Rule::of(&now);
        if rule != Rule::of(before) || Rule::agreed(&now) != Rule::agreed(before) {
            // Also for what is playing: its next piece already goes the new way.
            self.preview.set_rule(&rule);
            self.ahead.clear();
            self.follow_rules();
        }
        if now.all_servers() != before.all_servers() {
            self.ahead.clear();
        }
        if !now.hover_previews && before.hover_previews {
            self.preview.stop();
        }
        for e in self.players() {
            if now.volume_boost != before.volume_boost {
                e.set_volume_max(if now.volume_boost { 200 } else { 100 });
            }
            if now.normalize_audio != before.normalize_audio {
                e.set_normalize(now.normalize_audio);
            }
            if now.caption_size != before.caption_size
                || now.caption_bg != before.caption_bg
                || now.sub_style != before.sub_style
            {
                e.set_subtitle_style(now.caption_size, now.caption_bg, &now.sub_style);
            }
        }
        // A bigger letter or another layout means the lines are cut differently.
        let cut = |s: &Settings| {
            (
                s.sub_style.as_written,
                crate::subtitles::line_room(
                    s.caption_size,
                    s.sub_style.font == crate::substyle::MONOSPACE,
                    false,
                ),
            )
        };
        if cut(&now) != cut(before) {
            self.reshow_subtitles();
            for i in 0..self.tabs.len() {
                self.in_tab(ctx, i, |app| {
                    if app.behind {
                        app.reshow_subtitles();
                    }
                });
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
        self.change_pages(|app, e| {
            if now.no_shorts && e.route == Some(Route::Shorts) {
                return false;
            }
            if now.no_shorts
                && matches!(e.route, Some(Route::Channel(_)))
                && e.tab == crate::pages::SHORTS_TAB
            {
                e.tab = 0;
            }
            if e.feed.is_some() {
                app.fill(e);
            }
            true
        });
    }

    /// Every player there is, whichever tab has it.
    fn players(&self) -> impl Iterator<Item = &Player> {
        let behind = self.tabs.iter().filter_map(|t| t.engine.as_ref());
        self.engine.iter().chain(behind).chain(&self.spare)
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
        if self.popout.is_some() {
            // In the small window the full-screen button brings the big one back.
            self.toggle_popout(ctx);
            return;
        }
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    /// Shrinks the window to just the video, kept above other windows, or brings it back.
    pub fn toggle_popout(&mut self, ctx: &egui::Context) {
        use egui::ViewportCommand as V;
        if let Some(size) = self.popout.take() {
            ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::Normal));
            ctx.send_viewport_cmd(V::MinInnerSize(vec2(560.0, 420.0)));
            ctx.send_viewport_cmd(V::InnerSize(size));
            return;
        }
        if self.fullscreen {
            self.fullscreen = false;
            ctx.send_viewport_cmd(V::Fullscreen(false));
        }
        self.screen.menu = None;
        let size = ctx
            .input(|i| i.viewport().inner_rect)
            .map(|r| r.size())
            .unwrap_or(vec2(1280.0, 800.0));
        self.popout = Some(size);
        ctx.send_viewport_cmd(V::Maximized(false));
        ctx.send_viewport_cmd(V::MinInnerSize(vec2(256.0, 144.0)));
        ctx.send_viewport_cmd(V::InnerSize(vec2(480.0, 270.0)));
        ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::AlwaysOnTop));
    }

    pub fn toast(&mut self, text: &str) {
        self.undo = None;
        self.toast = Some((text.into(), -1.0));
    }

    /// After something was taken off Watch later, says so and offers to put it back.
    fn offer_undo(&mut self) {
        let Some(r) = self.store.removed.take() else {
            return;
        };
        let msg = match (&r.video, r.notes.len()) {
            (None, _) => "Note deleted".to_string(),
            (_, 0) => "Removed from Watch later".to_string(),
            (_, n) => format!("Removed from Watch later, with {}", count(n, "note")),
        };
        self.toast(&msg);
        self.undo = Some(r);
    }

    pub fn carry_out(&mut self, ctx: &egui::Context) {
        for act in std::mem::take(&mut self.acts) {
            match act {
                Act::Go(r) => self.go(ctx, r),
                Act::PopOut => self.toggle_popout(ctx),
                Act::InTab(act, name) => self.open_behind(ctx, *act, name),
                Act::NewTab => self.new_tab(ctx),
                Act::ShowTab(id) => self.select_tab(ctx, id),
                Act::CloseTab(id) => self.close_tab(ctx, id),
                Act::RefreshTab(id) => self.refresh_tab(ctx, id),
                Act::PinTab(id) => self.pin_tab(id),
                Act::Transcript => self.toggle_transcript(ctx),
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
                // Taking it off is said with an "Undo", see `offer_undo`.
                Act::Later(v) => {
                    if self.store.toggle_later(&v) {
                        self.toast("Saved to Watch later");
                    }
                }
                Act::Note(v) => self.write_note(v),
                Act::SaveTo(v) => {
                    self.saveto_creating = false;
                    self.dialog_text.clear();
                    self.dialog = Some(Dialog::SaveTo(v));
                }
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
                Act::ReorderInList(list_id, from, to) => {
                    self.store.reorder_in_list(&list_id, from, to);
                }
                Act::SaveRemotePlaylist(name, videos) => {
                    let label = if name.trim().is_empty() {
                        "Saved playlist".to_string()
                    } else {
                        name.trim().to_string()
                    };
                    let (_, n, merged) = self.store.save_remote_playlist(&label, videos);
                    self.toast(&if merged && n > 0 {
                        format!("Added {n} new videos to \"{label}\"")
                    } else if merged {
                        format!("\"{label}\" is already up to date")
                    } else {
                        format!("Saved \"{label}\" ({n} videos)")
                    });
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
                    let is_local = std::path::Path::new(&url).is_absolute()
                        || self
                            .watch
                            .as_ref()
                            .is_some_and(|w| downloads::local_path(&w.video.id).is_some());
                    let dl_root = self.download_root();
                    let allow_local_root = is_local.then_some(dl_root.as_path());
                    // Opening it there is a choice of its own, like a download.
                    let rule = Rule::agreed(&self.store.data.settings);
                    match crate::mpv::launch_external(
                        &cmd,
                        &args,
                        &url,
                        &title,
                        pos,
                        allow_local_root,
                        &rule,
                    ) {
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
                        format!("Sponsor parts from {name} are no longer skipped")
                    } else {
                        format!("Sponsor parts from {name} are skipped again")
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
                Act::SaveSubtitles => {
                    if self.import_job.is_some() {
                        self.toast("A file dialog is already open");
                    } else if let Some(w) = &self.watch {
                        let title = if w.video.title.is_empty() {
                            "subtitles"
                        } else {
                            &w.video.title
                        };
                        let clean_title = downloads::clean_name(title);
                        let pref_lang =
                            crate::subtitles::clean_lang(&self.store.data.settings.caption_lang);
                        if let Some(res) = w.sub_active.clone() {
                            let lang = crate::subtitles::clean_lang(&res.lang);
                            let file_name = format!("{clean_title}.{lang}.srt");
                            self.import_job = Some(Fetch::run(ctx, move || {
                                let srt = crate::subtitles::read_as_srt(&res.path)?;
                                crate::import::pick_save_text(
                                    "Save subtitles",
                                    &file_name,
                                    "SubRip subtitles",
                                    "srt",
                                    srt,
                                    "Subtitles saved",
                                )
                            }));
                        } else if w.is_local {
                            let sidecar = w
                                .caption
                                .and_then(|i| w.details.ready()?.captions.get(i).cloned())
                                .or_else(|| w.details.ready()?.captions.first().cloned());
                            match sidecar {
                                Some(cap) => {
                                    let lang = crate::subtitles::clean_lang(&cap.lang);
                                    let file_name = format!("{clean_title}.{lang}.srt");
                                    let path = PathBuf::from(cap.url);
                                    self.import_job = Some(Fetch::run(ctx, move || {
                                        let srt = crate::subtitles::read_as_srt(&path)?;
                                        crate::import::pick_save_text(
                                            "Save subtitles",
                                            &file_name,
                                            "SubRip subtitles",
                                            "srt",
                                            srt,
                                            "Subtitles saved",
                                        )
                                    }));
                                }
                                None => self.toast("This video has no subtitles"),
                            }
                        } else {
                            let id = w.video.id.clone();
                            let lang = w
                                .caption
                                .and_then(|i| {
                                    w.details.ready()?.captions.get(i).map(|c| c.lang.clone())
                                })
                                .map(|l| crate::subtitles::clean_lang(&l))
                                .unwrap_or(pref_lang);
                            let file_name = format!("{clean_title}.{lang}.srt");
                            let api = self.api.clone();
                            let dl = self.downloads.clone();
                            let allow_ytdlp = self.downloads.allowed && self.may_ask_youtube();
                            let cache = self.sub_cache_dir();
                            let caps = w
                                .details
                                .ready()
                                .map(|d| d.captions.clone())
                                .unwrap_or_default();
                            self.toast("Fetching subtitles…");
                            self.import_job = Some(Fetch::run(ctx, move || {
                                let res = crate::subtitles::fetch_subtitle(
                                    &api,
                                    &dl,
                                    &cache,
                                    &id,
                                    &lang,
                                    &caps,
                                    allow_ytdlp,
                                )?;
                                let srt = crate::subtitles::read_as_srt(&res.path)?;
                                crate::import::pick_save_text(
                                    "Save subtitles",
                                    &file_name,
                                    "SubRip subtitles",
                                    "srt",
                                    srt,
                                    "Subtitles saved",
                                )
                            }));
                        }
                    }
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
                Act::DeleteFile(path) => {
                    let ask = downloads::delete_question(&self.download_root(), &path);
                    self.dialog = Some(Dialog::DeleteFile(path, ask));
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
        } else if larger || smaller {
            Some(crate::store::zoom_step(cur, larger))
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
        let (back, forward) = ctx.input(|i| {
            (
                i.pointer.button_pressed(egui::PointerButton::Extra1),
                i.pointer.button_pressed(egui::PointerButton::Extra2),
            )
        });
        if back {
            self.step(ctx, true);
        }
        if forward {
            self.step(ctx, false);
        }
        let pressed: Vec<(Key, egui::Modifiers, bool)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        repeat,
                        ..
                    } => Some((*key, *modifiers, *repeat)),
                    _ => None,
                })
                .collect()
        });
        if self.recording.is_some() {
            if let Some((key, m)) = recorded(&pressed) {
                self.record_key(key, m);
            }
            return;
        }
        let typing = ctx.text_edit_focused() || self.dialog.is_some() || self.sheet.is_some();
        for (key, m, again) in pressed {
            // One of these could be saved as a shortcut of its own up to 0.2.0.
            if only_goes_along(key) || crate::focus::takes(ctx, key, m) {
                continue;
            }
            if typing && !keys::while_typing(key, m) {
                continue;
            }
            if let Some(n) = keys::tab_number(key, m) {
                self.tab_number(ctx, n);
                continue;
            }
            let what = keys::meaning(&self.store.data.settings.keys, key, m);
            if what == Some(keys::Do::Pause) && self.watch.is_some() {
                // A held key repeats, which would pause and play in turns.
                if key == Key::Space && !again {
                    self.hold_down();
                }
                if key == Key::Space || again {
                    continue;
                }
            }
            let done = what.is_some_and(|what| self.shortcut(ctx, what));
            if !done && !typing && !(m.ctrl || m.command || m.alt) {
                self.fixed_key(ctx, key, m);
            }
        }
        self.tend_hold(ctx, typing);
    }

    /// Settings asked for a new key and this is it.
    fn record_key(&mut self, key: Key, m: egui::Modifiers) {
        let Some((id, old)) = self.recording.take() else {
            return;
        };
        if key == Key::Escape {
            return;
        }
        let combo = keys::write(key, m);
        let name = keys::caps(&combo).join(" + ");
        if keys::fixed(key, m) {
            self.toast(&format!("{name} is already used by HomeTube itself"));
            return;
        }
        let own = &mut self.store.data.settings.keys;
        let before = keys::assign(own, id, old.as_deref(), &combo);
        self.store.touch();
        if let Some(what) = before {
            self.toast(&format!("{name} no longer does \"{what}\""));
        }
    }

    /// Carries out a shortcut. False if it means nothing here, so the key can do something else.
    fn shortcut(&mut self, ctx: &egui::Context, what: keys::Do) -> bool {
        use keys::Do;
        let playing = self.watch.is_some();
        let on_page = matches!(self.route(), Route::Watch(_));
        let st = &self.store.data.settings;
        let (small, big) = (st.seek_small.max(1) as f64, st.seek_big.max(1) as f64);
        match what {
            Do::Search => self.focus_search = true,
            Do::Back => self.step(ctx, true),
            Do::Forward => self.step(ctx, false),
            Do::Refresh => self.refresh_page(ctx),
            Do::Stats => self.acts.push(Act::Go(Route::Stats)),
            Do::Lock => {
                if !self.store.has_password() {
                    return false;
                }
                self.lock_now = true;
            }
            Do::NewTab => self.new_tab(ctx),
            Do::CloseTab => self.close_tab(ctx, self.tabs[self.here].id),
            Do::ReopenTab => self.reopen_tab(ctx),
            Do::NextTab => self.step_tab(ctx, 1),
            Do::PreviousTab => self.step_tab(ctx, -1),
            _ if !playing => return false,
            Do::Pause => self.toggle_pause(),
            Do::BackSmall => self.seek_by(-small),
            Do::ForwardSmall => self.seek_by(small),
            Do::BackBig => self.seek_by(-big),
            Do::ForwardBig => self.seek_by(big),
            Do::Start => self.seek_to(0.0),
            Do::Live if on_page && self.watch.as_ref().is_some_and(|w| w.video.live) => {
                self.jump_to_live()
            }
            Do::Louder | Do::Quieter if on_page => {
                let st = &self.store.data.settings;
                let by = st.volume_step.clamp(1, 50) as f32 / 100.0;
                let by = if what == Do::Louder { by } else { -by };
                let v = (st.volume + by).clamp(0.0, st.max_volume());
                self.set_volume(v, false);
                self.toast(&format!("Volume {:.0}%", v * 100.0));
            }
            Do::Mute => {
                let s = &self.store.data.settings;
                let (v, muted) = (s.volume, !s.muted);
                self.set_volume(v, muted);
            }
            Do::Subtitles => self.toggle_captions(ctx),
            Do::Transcript if on_page => self.toggle_transcript(ctx),
            Do::Shot if on_page => self.take_video_screenshot(ctx),
            Do::Note => {
                if let Some(w) = &self.watch {
                    let v = w.video.clone();
                    self.acts.push(Act::Note(v));
                }
            }
            Do::Full if on_page => self.toggle_fullscreen(ctx),
            Do::Theater if on_page => {
                let s = &mut self.store.data.settings;
                s.theater = !s.theater;
                self.store.touch();
            }
            Do::Mini if on_page => self.leave_watch(),
            Do::Mini => {
                if let Some(w) = &self.watch {
                    self.acts.push(Act::Go(Route::Watch(w.video.id.clone())));
                }
            }
            Do::Next => self.play_next(),
            Do::Previous => self.play_previous(),
            Do::Faster => self.step_speed(1),
            Do::Slower => self.step_speed(-1),
            Do::FineSlower => self.nudge_speed(-0.05),
            Do::FineFaster => self.nudge_speed(0.05),
            Do::FrameBack | Do::FrameForward if on_page && self.status().paused => {
                if let Some(e) = &self.engine {
                    e.frame_step(what == Do::FrameForward);
                }
            }
            _ => return false,
        }
        true
    }

    /// Keys that always mean the same: leaving things, scrolling, and jumping by tenths.
    fn fixed_key(&mut self, ctx: &egui::Context, key: Key, m: egui::Modifiers) {
        let playing = self.watch.is_some();
        let on_page = matches!(self.route(), Route::Watch(_));
        match key {
            Key::Escape if self.screen.menu.is_some() => self.screen.menu = None,
            Key::Escape if self.fullscreen || self.popout.is_some() => self.toggle_fullscreen(ctx),
            Key::Escape => self.drawer = false,
            Key::PageDown => self.nudge = Some(Nudge::Screens(0.9)),
            Key::PageUp => self.nudge = Some(Nudge::Screens(-0.9)),
            Key::End => self.nudge = Some(Nudge::Screens(1e4)),
            Key::Home if !playing => self.nudge = Some(Nudge::Screens(-1e4)),
            Key::Space if !playing => {
                self.nudge = Some(Nudge::Screens(if m.shift { -0.9 } else { 0.9 }));
            }
            Key::ArrowDown | Key::ArrowUp if !on_page && self.route() != Route::Shorts => {
                let by = if key == Key::ArrowDown { 120.0 } else { -120.0 };
                self.nudge = Some(Nudge::Points(by));
            }
            _ if playing && key as i32 >= Key::Num0 as i32 && key as i32 <= Key::Num9 as i32 => {
                let n = key as i32 - Key::Num0 as i32;
                self.seek_to_part(n as f64 / 10.0);
            }
            _ => {}
        }
    }

    /// Call inside the page's scroll area: carries out what the scrolling keys asked for.
    pub fn nudge_page(&mut self, ui: &Ui, height: f32) {
        self.note_scroll(self.now.key, ui.clip_rect().top() - ui.cursor().top());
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
        let hide_logo = self.store.data.settings.hide_logo;
        let compact_logo = bar.width() < 560.0;
        if !hide_logo && self.logo(ui, pos2(bar.left() + 72.0, mid), compact_logo) {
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
                        Some(if on {
                            ICON_CHECK
                        } else {
                            ICON_PERSON.outlined()
                        }),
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

        // Search, centred like the web page's.
        let lo = bar.left()
            + if hide_logo {
                68.0
            } else if compact_logo {
                108.0
            } else {
                220.0
            };
        let hi = right - 108.0;
        let w = (hi - lo).clamp(80.0, 600.0).min((hi - lo).max(80.0));
        let x = (bar.center().x - w / 2.0).clamp(lo, (hi - w).max(lo));
        self.search_box(ui, Rect::from_min_size(pos2(x, mid - 20.0), vec2(w, 40.0)));
    }

    fn logo(&self, ui: &Ui, at: egui::Pos2, compact: bool) -> bool {
        let p = ui.painter();
        house(p, at + vec2(13.0, 0.0), 1.0, self.pal.red);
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
                    let pos = w.place(self.engine.as_ref());
                    // With new addresses: the old ones may be why it is refreshed.
                    self.ahead.forget(&w.video.id);
                    self.open_video(ctx, w.video, w.queue, w.queue_title, Some(pos));
                } else {
                    self.arrived(ctx);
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
        let tex = crate::profile::load(&dir)
            .map(|p| ctx.load_texture(format!("acct-face-{id}"), p, egui::TextureOptions::LINEAR));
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
        self.keep_usage();
        self.keep_tabs(None, true);
        let before = self.store.data.settings.clone();
        if !self.store.switch_account(id) {
            return;
        }
        self.account_avatars.remove(id);
        self.ahead.clear();
        self.adopt_settings(ctx, &before);
        self.tabs_of_profile(ctx);
        let label = self
            .store
            .active_account()
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "Profile".into());
        self.toast(&format!("Switched to {label}"));
        self.look_at_library();
    }

    /// Makes everything follow the store after its whole content changed: another profile, or a
    /// restored backup.
    fn adopt_settings(&mut self, ctx: &egui::Context, before: &Settings) {
        self.follow_server();
        let st = self.store.data.settings.clone();
        let active_dir = self.store.dir().to_path_buf();
        self.me = crate::profile::load(&active_dir)
            .map(|p| ctx.load_texture("me", p, egui::TextureOptions::LINEAR));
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
        self.settings_changed(ctx, before);
        self.sub_feed = Load::Idle;
        self.rss_refresh = None;
        self.sub_feed_cached.clear();
        self.forget_bell();
        self.past.clear();
        self.future.clear();
        for t in &mut self.tabs {
            t.past.clear();
            t.future.clear();
        }
        self.closed.clear();
        self.dearrow.clear();
        self.refresh_account_counts();
        self.acts.push(Act::Reload);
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

    /// Light or dark by hand: the same family of theme, and no longer the computer's choice.
    pub fn set_dark(&mut self, ctx: &egui::Context, dark: bool) {
        let st = &mut self.store.data.settings;
        st.follow_system = false;
        let id = theme::counterpart(st.resolved_theme_id(), dark);
        let accent = st.accent;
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
            mix(
                pal.field_button,
                pal.fill_hover,
                motion::hover(ui, r.id, r.hovered()),
            ),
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
                .hint_text(egui::RichText::new("Search").color(pal.sub))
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
        if !self.store.data.settings.search_suggestions {
            self.suggestions.clear();
            self.suggesting = None;
            self.asked_query = q.clone();
        } else if self.search_open && focused && self.suggesting.is_none() && q != self.asked_query
        {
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
                            {
                                let t = motion::hover(ui, xresp.id, xresp.hovered());
                                ui.painter().circle_filled(
                                    xr.center(),
                                    13.0,
                                    pal.fill.gamma_multiply(t),
                                );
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

    /// Whether an entry of the side menu is shown; see `GUIDE`.
    fn in_guide(&self, id: &str) -> bool {
        !self.store.data.settings.guide_hide.iter().any(|h| h == id)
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
            (
                ICON_BAR_CHART,
                ICON_BAR_CHART.outlined(),
                "Stats",
                Route::Stats,
            ),
        ]
        .into_iter()
        .filter(|row| match row.3 {
            Route::Shorts => !no_shorts && self.in_guide("shorts"),
            Route::Subscriptions => self.in_guide("subscriptions"),
            Route::Downloads => self.in_guide("downloads"),
            Route::Stats => self.in_guide("stats"),
            _ => true,
        })
        .collect::<Vec<_>>()
        .into_iter()
        .enumerate()
        {
            let r = Rect::from_min_size(
                area.min + vec2(4.0, 4.0 + 74.0 * i as f32),
                vec2(64.0, 74.0),
            );
            let resp = hit(ui, r, ("mini", i));
            let on = route == to;
            let t = motion::hover(ui, resp.id, resp.hovered());
            let lit = motion::hover(ui, resp.id.with("on"), on);
            ui.painter().rect_filled(
                r,
                round(10.0),
                mix(pal.fill.gamma_multiply(lit), pal.fill_hover, t),
            );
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
            link(&resp, &pal, &mut self.acts, label, || Act::Go(to));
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
                crate::focus::follow(ui);
                let mut go = Vec::new();
                let mut row = |ui: &mut Ui, ic: MaterialIcon, label: &str, to: Route| {
                    let (r, _) = ui.allocate_exact_size(vec2(240.0, 40.0), Sense::hover());
                    let r = Rect::from_min_size(r.min + vec2(12.0, 0.0), vec2(208.0, 40.0));
                    let resp = hit(ui, r, ("guide", label));
                    let on = route == to;
                    let t = motion::hover(ui, resp.id, resp.hovered());
                    let lit = motion::hover(ui, resp.id.with("on"), on);
                    ui.painter().rect_filled(
                        r,
                        round(10.0),
                        mix(pal.fill.gamma_multiply(lit), pal.fill_hover, t),
                    );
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
                    link(&resp, &pal, &mut go, label, || Act::Go(to));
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
                if !self.store.data.settings.no_shorts && self.in_guide("shorts") {
                    row(ui, ICON_BOLT, "Shorts", Route::Shorts);
                }
                let mut jump = None;
                if self.in_guide("subscriptions") {
                    line(ui);
                    jump = heading(ui, "Subscriptions", Some(Route::Subscriptions));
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
                        let pill_r =
                            Rect::from_min_size(r.min + vec2(12.0, 2.0), vec2(208.0, 32.0));
                        let resp = hit(ui, pill_r, "guide-profile");
                        ui.painter().rect_filled(
                            pill_r,
                            round(8.0),
                            mix(
                                pal.fill,
                                pal.fill_hover,
                                motion::hover(ui, resp.id, resp.hovered()),
                            ),
                        );
                        if let Some(col) = active_tint {
                            ui.painter().circle_filled(
                                pos2(pill_r.left() + 16.0, pill_r.center().y),
                                5.0,
                                col,
                            );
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
                        let resp =
                            sub_row(ui, &mut cx!(self), s, self.now.route.as_ref() == Some(&to));
                        link(&resp, &pal, &mut self.acts, &s.name, || Act::Go(to));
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
                        {
                            let t = motion::hover(ui, resp.id, resp.hovered());
                            ui.painter().rect_filled(
                                r,
                                round(10.0),
                                pal.fill_hover.gamma_multiply(t),
                            );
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
                }
                line(ui);
                jump = heading(ui, "You", Some(Route::You)).or(jump);
                for (id, ic, label, to) in [
                    ("history", ICON_HISTORY, "History", Route::History),
                    (
                        "playlists",
                        ICON_PLAYLIST_PLAY,
                        "Playlists",
                        Route::Playlists,
                    ),
                    ("later", ICON_SCHEDULE, "Watch later", Route::Later),
                    ("liked", ICON_THUMB_UP, "Liked videos", Route::Liked),
                    ("downloads", ICON_DOWNLOAD, "Downloads", Route::Downloads),
                    ("stats", ICON_BAR_CHART, "Stats", Route::Stats),
                ] {
                    if self.in_guide(id) {
                        row(ui, ic, label, to);
                    }
                }
                let topics: Vec<_> = crate::pages::TOPICS
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| self.in_guide(t.name))
                    .collect();
                if !self.store.data.settings.hide_explore && !topics.is_empty() {
                    line(ui);
                    heading(ui, "Explore", None);
                    for (i, t) in topics {
                        row(ui, t.icon, t.name, Route::Topic(i));
                    }
                }
                line(ui);
                row(ui, ICON_SETTINGS, "Settings", Route::Settings);
                if self.in_guide("server") {
                    row(ui, ICON_DNS, "Video server", Route::Server);
                }
                ui.add_space(24.0);
                self.acts.append(&mut go);
                self.acts.extend(jump.map(Act::Go));
            });
    }

    // ------------------------------------------------------------ dialogs and notes

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let pal = self.pal;
        let mut keep = true;
        let mut restore = None;
        let mut mend = None;
        let shown = egui::Modal::new(Id::unique("dialog"))
            .frame(menu_frame(&pal).inner_margin(24))
            .show(ctx, |ui| {
                ui.set_opacity(motion::appear(ui.ctx(), Id::unique("dialog-in"), 0.14));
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
                let either = |ui: &mut Ui, no: &str, ok: &str, enabled: bool| -> Option<bool> {
                    let deletes = ok.starts_with("Delete") || ok.starts_with("Clear");
                    ui.add_space(16.0);
                    let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                    let w = pill_width(ui, false, ok);
                    let c = pill_width(ui, false, no);
                    let mut out = None;
                    if pill(
                        ui,
                        pos2(r.right() - w - 8.0 - c, r.top()),
                        None,
                        no,
                        Tone::Plain,
                        &pal,
                    )
                    .clicked()
                    {
                        out = Some(false);
                    }
                    let tone = match (enabled, deletes) {
                        (true, true) => Tone::Danger,
                        (true, false) => Tone::Strong,
                        _ => Tone::Soft,
                    };
                    if pill(ui, pos2(r.right() - w, r.top()), None, ok, tone, &pal).clicked()
                        && enabled
                    {
                        out = Some(true);
                    }
                    out
                };
                let two = |ui: &mut Ui, ok: &str, enabled: bool| either(ui, "Cancel", ok, enabled);
                let ok = |ui: &mut Ui| {
                    ui.add_space(16.0);
                    let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                    let at = pos2(r.right() - pill_width(ui, false, "OK"), r.top());
                    pill(ui, at, None, "OK", Tone::Strong, &pal).clicked()
                };
                match &dialog {
                    Dialog::Password(what) => keep = self.password_dialog(ui, *what),
                    Dialog::ClearStats => {
                        title(ui, "Delete your stats?");
                        note(
                            ui,
                            "Everything counted so far goes away and can't be brought back. Your history and playlists stay.",
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Delete stats", true) {
                            if yes {
                                self.forget_usage();
                                self.toast("Stats deleted");
                            }
                            keep = false;
                        }
                    }
                    Dialog::Limit(shorts) => {
                        title(ui, "That's your limit for today");
                        note(ui, &self.limit_words(*shorts), &pal);
                        if let Some(stop) = either(ui, "15 more minutes", "Stop for today", true) {
                            if !stop {
                                self.allow_more(*shorts);
                                self.with_stage(ctx, |app| {
                                    if app.status().paused {
                                        app.toggle_pause();
                                    }
                                });
                            } else {
                                self.with_stage(ctx, |app| {
                                    if app.route() == Route::Shorts {
                                        app.acts.push(Act::Go(Route::Home));
                                    }
                                });
                            }
                            keep = false;
                        }
                    }
                    Dialog::Break(watched, paused) => {
                        title(ui, "Time for a break");
                        note(
                            ui,
                            &format!(
                                "You've been watching for {}. Stand up, look out of a window, drink something.",
                                crate::stats::span(*watched)
                            ),
                            &pal,
                        );
                        if let Some(rest) = either(ui, "Keep watching", "Take a break", true) {
                            let paused = *paused;
                            self.with_stage(ctx, |app| {
                                let still = app.status().paused;
                                if (rest && !still) || (!rest && paused && still) {
                                    app.toggle_pause();
                                }
                            });
                            keep = false;
                        }
                    }
                    Dialog::SaveTo(v) => {
                        title(ui, "Save video to…");
                        let row = |ui: &mut Ui, label: &str, on: bool| {
                            let (r, resp) =
                                ui.allocate_exact_size(vec2(320.0, 40.0), Sense::click());
                            {
                                let t = motion::hover(ui, resp.id, resp.hovered());
                                ui.painter().rect_filled(
                                    r.expand2(vec2(8.0, 0.0)),
                                    round(8.0),
                                    pal.fill_hover.gamma_multiply(t),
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
                                    self.store.is_in_list(&l.id, &v.id),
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
                        if self.saveto_creating {
                            let r = text_field(
                                ui,
                                &mut self.dialog_text,
                                "Choose a name",
                                320.0,
                                &pal,
                            );
                            if self.dialog_text.is_empty() && !r.has_focus() {
                                r.request_focus();
                            }
                            let named = !self.dialog_text.trim().is_empty();
                            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                            ui.add_space(10.0);
                            let (br, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                            let create_w = pill_width(ui, false, "Create");
                            let cancel_w = pill_width(ui, false, "Cancel");
                            if pill(
                                ui,
                                pos2(br.right() - create_w - 8.0 - cancel_w, br.top()),
                                None,
                                "Cancel",
                                Tone::Plain,
                                &pal,
                            )
                            .clicked()
                            {
                                self.dialog_text.clear();
                                self.saveto_creating = false;
                            }
                            let tone = if named { Tone::Strong } else { Tone::Soft };
                            if (pill(
                                ui,
                                pos2(br.right() - create_w, br.top()),
                                None,
                                "Create",
                                tone,
                                &pal,
                            )
                            .clicked()
                                || enter)
                                && named
                            {
                                let name = self.dialog_text.trim().to_string();
                                self.store.new_list(&name, Some(v));
                                self.toast = Some((format!("Playlist \"{name}\" created"), -1.0));
                                self.dialog_text.clear();
                                self.saveto_creating = false;
                            }
                        } else {
                            let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                            if pill(ui, r.min, Some(ICON_ADD), "New playlist", Tone::Soft, &pal)
                                .clicked()
                            {
                                self.dialog_text.clear();
                                self.saveto_creating = true;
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
                    }
                    Dialog::Note(d) => {
                        title(
                            ui,
                            match (&d.id, self.store.is_later(&d.video.id)) {
                                (Some(_), _) => "Edit note",
                                (_, true) => "Add a note",
                                _ => "Save with a note",
                            },
                        );
                        let (r, _) = ui.allocate_exact_size(vec2(320.0, 104.0), Sense::hover());
                        ui.painter().rect(
                            r,
                            round(8.0),
                            pal.field,
                            Stroke::new(1.0, pal.field_line),
                            egui::StrokeKind::Inside,
                        );
                        let inner = r.shrink2(vec2(14.0, 10.0));
                        let mut c = ui.new_child(UiBuilder::new().max_rect(inner).id_salt("note"));
                        let edit = egui::ScrollArea::vertical()
                            .auto_shrink(false)
                            .show(&mut c, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.dialog_text)
                                        .frame(egui::Frame::NONE)
                                        .margin(egui::Margin::ZERO)
                                        .font(regular(15.0))
                                        // Enter saves, as in the other windows; Shift+Enter is a new line.
                                        .return_key(egui::KeyboardShortcut::new(
                                            egui::Modifiers::SHIFT,
                                            Key::Enter,
                                        ))
                                        .hint_text(
                                            egui::RichText::new("What to remember").color(pal.sub),
                                        )
                                        .desired_rows(4)
                                        .desired_width(inner.width()),
                                )
                            })
                            .inner;
                        if motion::appear(ui.ctx(), Id::unique("note-focus"), 0.01) < 1.0
                            || !edit.has_focus() && ui.input(|i| i.pointer.any_released())
                        {
                            edit.request_focus();
                        }
                        if d.at >= 0.0 {
                            let (r, _) = ui.allocate_exact_size(vec2(320.0, 42.0), Sense::hover());
                            let at = r.min + vec2(0.0, 10.0);
                            if crate::notes::time_chip(ui, "window", at, d.at, self.note_timed, &pal).clicked() {
                                self.note_timed = !self.note_timed;
                            }
                        }
                        let enter = ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
                        let at = if self.note_timed { d.at } else { -1.0 };
                        let ready = !self.dialog_text.trim().is_empty() || at >= 0.0;
                        match two(ui, "Save", ready) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && ready) => {
                                let words = std::mem::take(&mut self.dialog_text);
                                match &d.id {
                                    Some(id) => self.store.edit_note(id, at, &words),
                                    None => {
                                        let new = self.store.add_note(&d.video, at, &words);
                                        self.toast(if new {
                                            "Saved to Watch later with your note"
                                        } else {
                                            "Note saved"
                                        });
                                    }
                                }
                                keep = false;
                            }
                            _ => {}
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
                        title(ui, "Clear history?");
                        note(
                            ui,
                            "This removes every watched video, where you stopped in it, and your past searches.",
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Clear history", true) {
                            if yes {
                                self.store.clear_history();
                                self.img.clear_cache();
                                crate::subtitles::clear_cache(&self.sub_cache_dir());
                            }
                            keep = false;
                        }
                    }
                    Dialog::NewProfile => {
                        title(ui, "New group");
                        let r = text_field(ui, &mut self.dialog_text, "Group name (e.g. Tech)", 320.0, &pal);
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
                                self.toast(&format!("Group \"{name}\" created"));
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::RenameProfile(id) => {
                        title(ui, "Rename group");
                        let r = text_field(ui, &mut self.dialog_text, "Group name", 320.0, &pal);
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Save", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                let name = self.dialog_text.clone();
                                self.store.rename_profile(id, &name);
                                self.toast(&format!("Renamed group to \"{name}\""));
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::DeleteGroup(id) => {
                        title(ui, "Delete this group?");
                        note(ui, "You stay subscribed to its channels.", &pal);
                        if let Some(yes) = two(ui, "Delete group", true) {
                            if yes {
                                self.store.delete_profile(id);
                                self.sub_feed = Load::Idle;
                            }
                            keep = false;
                        }
                    }
                    Dialog::Closed(why, copy) => {
                        let words = match why {
                            Trouble::Blocked(e) => {
                                title(ui, "Your library can't be opened");
                                format!("Nothing is saved this time, because {e}. Check that the disk isn't full or read-only, then restart HomeTube.")
                            }
                            Trouble::NoLock => {
                                title(ui, "Your library can't be opened");
                                "It is encrypted, but \"lock.json\" is missing from HomeTube's folder. Without that file no password opens it. Put it back if you have a copy, then restart HomeTube. Nothing is saved this time.".into()
                            }
                            Trouble::Newer => {
                                title(ui, "This library is from a newer HomeTube");
                                "This version would damage it, so it only shows what it can read, and nothing is saved. Get the newest HomeTube to go on.".into()
                            }
                            Trouble::Missing => {
                                title(ui, "Your library is gone");
                                "Its file isn't in HomeTube's folder any more, but there are backups. You can use the newest one or begin with an empty library. Until you choose, nothing is saved.".into()
                            }
                            Trouble::Damaged => {
                                title(ui, "Your library is damaged");
                                let left = crate::import::contents(&self.store.data);
                                format!("Its file can't be read completely. What is left: {left}. You can go on with that. The damaged file is kept in the \"backups\" folder in HomeTube's folder. Until you choose, nothing is saved.")
                            }
                        };
                        note(ui, &words, &pal);
                        if self.store.proxy_lost() {
                            ui.add_space(8.0);
                            note(ui, "Your settings can't be read either, so HomeTube connects to nothing until you have checked the proxy in Settings.", &pal);
                        }
                        let go_on = match why {
                            Trouble::Damaged => Some("Keep what's left"),
                            Trouble::Missing => Some("Begin empty"),
                            _ => None,
                        };
                        let Some(go_on) = go_on else {
                            keep = !ok(ui);
                            return;
                        };
                        if let Some((path, day)) = copy {
                            ui.add_space(16.0);
                            let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                            let label = format!("Use the backup from {day}");
                            let at = pos2(r.right() - pill_width(ui, false, &label), r.top());
                            if pill(ui, at, None, &label, Tone::Strong, &pal).clicked() {
                                mend = Some(Some(path.clone()));
                                keep = false;
                            }
                        }
                        if let Some(yes) = either(ui, "Not now", go_on, true) {
                            if yes {
                                mend = Some(None);
                            }
                            keep = false;
                        }
                    }
                    Dialog::Notes(notes) => {
                        title(ui, "About your library");
                        for n in notes {
                            note(ui, n, &pal);
                            ui.add_space(8.0);
                        }
                        keep = !ok(ui);
                    }
                    Dialog::Restore(data, sifted) => {
                        title(ui, "Replace your library?");
                        let now = crate::import::contents(&self.store.data);
                        note(ui, &format!("What you have now: {now}."), &pal);
                        ui.add_space(8.0);
                        let new = crate::import::contents(data);
                        note(ui, &format!("What the backup has: {new}."), &pal);
                        ui.add_space(8.0);
                        if sifted.unread > 0 {
                            let n = count(sifted.unread, "thing");
                            note(
                                ui,
                                &format!("Left out: {n} in it that can't be read."),
                                &pal,
                            );
                            ui.add_space(8.0);
                        }
                        if sifted.left_out > 0 {
                            let n = count(sifted.left_out, "file");
                            note(
                                ui,
                                &format!("Left out: {n} outside your download folder."),
                                &pal,
                            );
                            ui.add_space(8.0);
                        }
                        note(
                            ui,
                            "All of it is replaced, and most settings too. A copy of what you have now goes into the \"backups\" folder in HomeTube's folder. It can be restored like this one.",
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Replace", true) {
                            if yes {
                                restore = Some((data.clone(), sifted.kept.join(", ")));
                            }
                            keep = false;
                        }
                    }
                    Dialog::ImportSubs(subs) => {
                        title(ui, &format!("Import {}", count(subs.len(), "channel")));
                        note(
                            ui,
                            "They are added to your subscriptions. Type a name to put them in a new group as well.",
                            &pal,
                        );
                        ui.add_space(10.0);
                        text_field(
                            ui,
                            &mut self.dialog_text,
                            "New group (optional)",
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
                                self.toast(&format!("Added {}", count(added, "new subscription")));
                            }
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
                        if self.dialog_text.is_empty() && self.dialog_bio.is_empty() && !r.has_focus() {
                            r.request_focus();
                        }
                        ui.add_space(8.0);
                        let bio = text_field(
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
                        let enter = (r.lost_focus() || bio.lost_focus())
                            && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Create & switch", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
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
                        title(ui, "Edit profile");
                        let r = text_field(ui, &mut self.dialog_text, "Profile name", 320.0, &pal);
                        ui.add_space(8.0);
                        let bio = text_field(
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
                        let enter = (r.lost_focus() || bio.lost_focus())
                            && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Save", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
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
                    Dialog::DeleteFile(path, ask) => {
                        title(ui, "Delete this file?");
                        // It names every file that goes, so it is never cut off early.
                        note_of(ui, ask, 24, &pal);
                        if let Some(yes) = two(ui, "Delete file", true) {
                            if yes {
                                let root = self.download_root();
                                // A file that is playing is let go first.
                                let id = format!("{}{}", downloads::FILE, path.display());
                                self.close_everywhere(ctx, &id);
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
                            let was_active = *id == self.store.active_account_id;
                            let before = self.store.data.settings.clone();
                            if yes && self.store.delete_account(id) {
                                self.account_avatars.remove(id);
                                if was_active {
                                    self.ahead.clear();
                                    self.adopt_settings(ctx, &before);
                                    self.tabs_of_profile(ctx);
                                } else {
                                    self.refresh_account_counts();
                                }
                                self.toast("Profile deleted");
                            }
                            keep = false;
                        }
                    }
                }
            });
        let t = motion::appear(ctx, Id::unique("dialog-grow"), 0.16);
        motion::grow_in(ctx, &shown.response, shown.response.rect.center(), t);
        if shown.should_close() {
            keep = false;
            self.saveto_creating = false;
        }
        if keep && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
        if let Some((data, kept)) = restore {
            self.restore(ctx, *data, &kept);
        }
        if let Some(copy) = mend {
            let before = self.store.data.settings.clone();
            let done = self.store.mend(copy.as_deref());
            self.keep_tabs_again();
            self.adopt_settings(ctx, &before);
            match done {
                Ok(()) => self.toast("Your library is saved again"),
                Err(e) => self.toast(&e),
            }
        }
    }

    /// Says so if the library that was just opened can't be used.
    fn look_at_library(&mut self) {
        if let Some(why) = self.store.closed() {
            self.dialog = Some(Dialog::Closed(why.clone(), self.store.newest_copy()));
        }
    }

    /// Says when saving stops working, now and then while it doesn't, and when it does again.
    fn tell_saving(&mut self) {
        if let Some(why) = self.store.lost() {
            self.toast(&format!("Something couldn't be saved: {why}"));
        }
        match (self.store.trouble(), self.told_unsaved) {
            (Some(why), told) => {
                if told.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
                    self.told_unsaved = Some(Instant::now());
                    self.toast(&format!(
                        "HomeTube can't save at the moment: {why}. It keeps trying, so leave it open."
                    ));
                }
            }
            (None, Some(_)) => {
                self.told_unsaved = None;
                self.toast("Everything is saved again");
            }
            (None, None) => {}
        }
    }

    /// Puts a backup in the library's place. `kept` names the settings that didn't change.
    fn restore(&mut self, ctx: &egui::Context, data: Data, kept: &str) {
        let before = self.store.data.settings.clone();
        if let Err(e) = self.store.replace_all(data) {
            self.toast(&e);
            return;
        }
        self.keep_tabs_again();
        self.adopt_settings(ctx, &before);
        if kept.is_empty() {
            self.toast("Library restored from backup");
        } else {
            self.toast(&format!("Backup restored. Kept your current {kept}."));
        }
    }

    fn show_swipe(&self, ctx: &egui::Context, all: Rect) {
        let Some((dir, progress, ready)) = self.swipe.indicator() else {
            return;
        };
        let p = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("swipe")));
        let slide = -28.0 + progress.clamp(0.0, 1.35) * 72.0;
        let x = match dir {
            SwipeDir::Back => all.left() + slide,
            SwipeDir::Forward => all.right() - slide,
        };
        let center = pos2(x, all.center().y);
        let radius = if ready { 24.0 } else { 22.0 };
        let alpha = progress.clamp(0.25, 1.0);
        let (fill, border, ink) = if ready {
            (self.pal.strong, None, self.pal.on_strong)
        } else {
            (
                self.pal.menu.gamma_multiply(alpha),
                Some(Stroke::new(1.0, self.pal.line.gamma_multiply(alpha))),
                self.pal.text.gamma_multiply(alpha),
            )
        };
        p.add(
            egui::Shadow {
                offset: [0, 3],
                blur: 16,
                spread: 0,
                color: Color32::from_black_alpha(
                    ((if self.pal.dark { 130.0 } else { 55.0 }) * alpha) as u8,
                ),
            }
            .as_shape(
                Rect::from_center_size(center, Vec2::splat(radius * 2.0)),
                round(radius),
            ),
        );
        p.circle_filled(center, radius, fill);
        if let Some(stroke) = border {
            p.circle_stroke(center, radius, stroke);
        }
        let ic = match dir {
            SwipeDir::Back => ICON_ARROW_BACK,
            SwipeDir::Forward => ICON_ARROW_FORWARD,
        };
        icon(&p, center, ic, 22.0, ink);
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
        // Longer messages stay longer.
        let stay = 2.6
            + (msg.chars().count() as f64 / 28.0).min(4.0)
            + if self.undo.is_some() { 3.0 } else { 0.0 };
        if age > stay {
            self.toast = None;
            self.undo = None;
            return;
        }
        let still = motion::still();
        let shown = if still {
            1.0
        } else {
            motion::ease((age / 0.18) as f32)
                * (1.0 - ((age - stay + 0.2) / 0.2).clamp(0.0, 1.0) as f32)
        };
        if shown < 1.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_secs_f64((stay - 0.2 - age).max(0.01)));
        }
        let mut p = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("toast")));
        p.set_opacity(shown);
        let pal = self.pal;
        let room = (view.width() - 80.0).clamp(160.0, 500.0);
        let g = galley(&p, msg, &spec(regular(14.0), pal.on_strong, room, 3, 20.0));
        let more = if self.undo.is_some() { 72.0 } else { 0.0 };
        let size = g.size() + vec2(32.0 + more, 28.0);
        let r = Rect::from_min_size(
            view.left_bottom() + vec2(24.0, -24.0 - size.y + (1.0 - shown) * 16.0),
            size,
        );
        p.add(
            egui::Shadow {
                offset: [0, 4],
                blur: 20,
                spread: 0,
                color: Color32::from_black_alpha(70),
            }
            .as_shape(r, round(10.0)),
        );
        p.rect_filled(r, round(10.0), pal.strong);
        p.galley(r.min + vec2(16.0, 14.0), g, pal.on_strong);
        if self.undo.is_none() {
            return;
        }
        let b = Rect::from_center_size(pos2(r.right() - 42.0, r.center().y), vec2(60.0, 34.0));
        let pressed = egui::Area::new(Id::unique("toast-undo"))
            // Above the message itself.
            .order(Order::Debug)
            .fixed_pos(b.min)
            .show(ctx, |ui| {
                let (b, resp) = ui.allocate_exact_size(b.size(), Sense::click());
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                let t = motion::hover(ui, resp.id, resp.hovered());
                ui.set_opacity(shown);
                ui.painter().rect_filled(
                    b,
                    round(17.0),
                    pal.on_strong.gamma_multiply(0.08 + 0.08 * t),
                );
                ui.painter().text(
                    b.center(),
                    Align2::CENTER_CENTER,
                    "Undo",
                    medium(14.0),
                    pal.on_strong,
                );
                resp.clicked()
            })
            .inner;
        if pressed {
            if let Some(r) = self.undo.take() {
                self.store.put_back(r);
            }
            self.toast = None;
        }
    }

    /// Remembers how long this frame took, and says when the first one and a video came.
    fn note_timings(&mut self, began: Instant) {
        if self.beats.is_empty() {
            if let Some(start) = LAUNCHED.get() {
                let ms = start.elapsed().as_millis();
                eprintln!("timings: first frame after {ms} ms");
            }
        }
        self.beats.push((began, began.elapsed()));
        if let Some(asked) = self.video_asked {
            let s = self.status();
            if s.loaded && s.pos > 0.0 {
                let ms = asked.elapsed().as_millis();
                eprintln!("timings: video plays after {ms} ms");
                self.video_asked = None;
            }
        }
    }

    /// Prints how evenly the last frames came, leaving out the first second when enough remain.
    fn say_timings(&self) {
        let from = self.beats.first().map(|b| b.0 + Duration::from_secs(1));
        let warm: Vec<_> = self
            .beats
            .iter()
            .filter(|b| Some(b.0) >= from)
            .copied()
            .collect();
        let beats: &[(Instant, Duration)] = if warm.len() >= 2 { &warm } else { &self.beats };
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let intervals_ms: Vec<f64> = beats.windows(2).map(|w| ms(w[1].0 - w[0].0)).collect();
        let draw_ms: Vec<f64> = beats.iter().map(|b| ms(b.1)).collect();
        eprintln!("{}", timing_summary(&intervals_ms, &draw_ms));
        if intervals_ms.is_empty() {
            return;
        }
        let mut worst: Vec<_> = beats
            .windows(2)
            .map(|w| (ms(w[1].0 - w[0].0), ms(w[0].1), ms(w[0].0 - beats[0].0)))
            .collect();
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (gap, own, when) in worst.iter().take(6) {
            eprintln!(
                "  {gap:.1} ms gap, {own:.1} ms ui draw, at {:.2} s",
                when / 1000.0
            );
        }
    }

    fn take_shot(&mut self, ctx: &egui::Context) {
        if self.shot.take(ctx, &self.opts, self.frame)
            && self.opts.timings
            && !self.beats.is_empty()
        {
            self.say_timings();
            self.beats.clear();
        }
    }
}

fn sub_row(ui: &mut Ui, cx: &mut Cx, s: &Sub, on: bool) -> egui::Response {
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
    resp
}

pub fn note(ui: &mut Ui, s: &str, pal: &Pal) {
    note_of(ui, s, 6, pal);
}

fn note_of(ui: &mut Ui, s: &str, rows: usize, pal: &Pal) {
    let w = ui.available_width();
    let g = galley(
        ui.painter(),
        s,
        &spec(regular(14.0), pal.sub, w, rows, 20.0),
    );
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
    let edge = ui.painter().add(egui::Shape::Noop);
    let inner = r.shrink2(vec2(14.0, 10.0));
    let mut c = ui.new_child(UiBuilder::new().max_rect(inner).id_salt(("field", hint)));
    let pressed = crate::rows::field_edge(&c, r);
    let resp = c.put(
        inner,
        egui::TextEdit::singleline(value)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(regular(15.0))
            .hint_text(egui::RichText::new(hint).color(pal.sub))
            .desired_width(inner.width())
            .align(Align2::LEFT_CENTER),
    );
    if pressed {
        resp.request_focus();
    }
    // The edge lights up while it is typed in.
    let t = motion::hover(ui, resp.id, resp.has_focus());
    let line = Stroke::new(1.0 + 0.5 * t, mix(pal.field_line, pal.text, t));
    let kind = egui::StrokeKind::Inside;
    ui.painter().set(
        edge,
        egui::epaint::RectShape::new(r, round(8.0), pal.field, line, kind),
    );
    resp
}

#[derive(Clone, Copy)]
enum Nudge {
    Points(f32),
    Screens(f32),
}

/// Ctrl, Shift and the like, which only mean something together with another key.
fn only_goes_along(k: Key) -> bool {
    matches!(
        k,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
    )
}

/// The key a new shortcut is made of. Those that go along with it are pressed first.
fn recorded(pressed: &[(Key, egui::Modifiers, bool)]) -> Option<(Key, egui::Modifiers)> {
    let (key, m, _) = pressed.iter().find(|(k, ..)| !only_goes_along(*k))?;
    Some((*key, *m))
}

/// Turns one rehearsed step into the events a mouse or keyboard would make.
pub fn rehearse(step: &str) -> Vec<egui::Event> {
    let mut words = step.split_whitespace();
    let what = words.next().unwrap_or("");
    let rest: Vec<&str> = words.collect();
    let at = || {
        let n = |i: usize| rest.get(i).and_then(|w| w.parse().ok()).unwrap_or(0.0);
        pos2(n(0), n(1))
    };
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    let button = |pressed| egui::Event::PointerButton {
        pos: at(),
        button: if what.starts_with("middle-") {
            egui::PointerButton::Middle
        } else if what.starts_with("right-") {
            egui::PointerButton::Secondary
        } else {
            egui::PointerButton::Primary
        },
        pressed,
        modifiers: if what.starts_with("ctrl-") {
            ctrl
        } else {
            Default::default()
        },
    };
    // Ctrl stays down until the next step that goes without it.
    let mods = egui::Event::ModifiersChanged(if what.starts_with("ctrl-") {
        ctrl
    } else {
        Default::default()
    });
    match what {
        "move" => vec![mods, egui::Event::PointerMoved(at())],
        "down" | "middle-down" | "ctrl-down" | "right-down" => {
            vec![mods, egui::Event::PointerMoved(at()), button(true)]
        }
        "up" | "middle-up" | "ctrl-up" | "right-up" => {
            vec![mods, egui::Event::PointerMoved(at()), button(false)]
        }
        "type" => vec![egui::Event::Text(rest.join(" "))],
        // "wheel -1" is one notch down; "pan -20" moves two fingers, "swipe 40" sideways; "land"
        // and "lift" are the fingers coming and going.
        "wheel" | "pan" | "swipe" | "land" | "lift" => vec![egui::Event::MouseWheel {
            unit: if what == "wheel" {
                egui::MouseWheelUnit::Line
            } else {
                egui::MouseWheelUnit::Point
            },
            delta: if what == "swipe" {
                vec2(at().x, 0.0)
            } else {
                vec2(0.0, at().x)
            },
            phase: match what {
                "land" => egui::TouchPhase::Start,
                "lift" => egui::TouchPhase::End,
                _ => egui::TouchPhase::Move,
            },
            source: egui::MouseWheelSource::Unknown,
            modifiers: Default::default(),
        }],
        // "hold Space" and "release Space"; holding it again is the keyboard repeating it.
        "key" | "shift" | "ctrl" | "ctrl-shift" | "hold" | "release" => rest
            .first()
            .and_then(|k| Key::from_name(k))
            .map(|key| {
                let modifiers = if what == "shift" {
                    egui::Modifiers::SHIFT
                } else if what == "ctrl" {
                    ctrl
                } else if what == "ctrl-shift" {
                    ctrl | egui::Modifiers::SHIFT
                } else {
                    egui::Modifiers::NONE
                };
                [true, false]
                    .into_iter()
                    .filter(|down| what != if *down { "release" } else { "hold" })
                    .map(|pressed| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.opts.screenshot.is_none() {
            self.smooth(ctx, raw);
            return;
        }
        // The real mouse and keyboard stay out of a check, wherever the pointer happens to be.
        raw.events.clear();
        raw.focused = true;
        // A hidden window draws about once a second, which would turn every click into a long press.
        ctx.options_mut(|o| o.input_options.max_click_duration = f64::INFINITY);
        // One step per drawn frame, so a press and its release never fall together.
        if self.rehearsed.is_empty() {
            if let Some((at, step)) = self.opts.steps.get(self.steps_done) {
                if *at <= self.frame {
                    raw.events.extend(rehearse(step));
                    self.steps_done += 1;
                }
            }
            self.smooth(ctx, raw);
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
        if let Some(dir) = self.pending_swipe.take() {
            self.step(ctx, dir == SwipeDir::Back);
        }
        self.watch_server(ctx);
        self.tick_video(ctx);
        if !self.on_stage() {
            self.with_stage(ctx, |app| app.tick_video(ctx));
        }
        self.keep_tabs(Some(ctx), false);
        self.tell_moment(ctx);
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
                Ok(ImportOutcome::Backup(mut data)) => {
                    let sifted = crate::import::sanitize_backup(
                        &mut data,
                        &self.store.data.settings,
                        &self.download_root(),
                    );
                    self.dialog = Some(Dialog::Restore(data, sifted));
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
        self.offer_undo();
        self.with_stage(ctx, |app| {
            app.count_usage(ctx);
            app.tell_discord();
        });
        self.poll_password(ctx);
        if self.dialog.is_none() && !self.store.to_say.is_empty() {
            let notes = std::mem::take(&mut self.store.to_say);
            self.dialog = Some(Dialog::Notes(notes));
        }
        self.store.save_if_needed(false);
        self.tell_saving();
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
        self.no_swipe_rects.clear();
        self.note_geometry(&ctx);
        self.with_stage(&ctx, |app| app.media_keys(&ctx));
        self.watch_for_news(&ctx);
        // "System" mode: switch with the computer's light/dark setting.
        if self.store.data.settings.follow_system && self.opts.theme.is_none() {
            if let Some(sys) = ctx.system_theme() {
                let dark = sys == egui::Theme::Dark;
                if dark != self.pal.dark {
                    let st = &self.store.data.settings;
                    let id = theme::counterpart(st.resolved_theme_id(), dark);
                    let accent = st.accent;
                    self.set_theme(&ctx, id, accent, true);
                }
            }
        }
        self.preview.begin_frame();
        self.img.tick();
        self.keys(&ctx);

        let window = ui.max_rect();
        ui.painter().rect_filled(window, 0, self.pal.bg);
        // Below the tabs, which make way for a video that fills the window.
        let mut all = window;
        let on_watch = matches!(self.route(), Route::Watch(_));
        if self.popout.is_some() && !on_watch {
            self.toggle_popout(&ctx);
        }
        if (self.fullscreen || self.popout.is_some()) && on_watch {
            // The small on-top window gets the compact mini-player buttons, which fit it.
            let mode = if self.popout.is_some() {
                Mode::Mini
            } else {
                Mode::Full
            };
            self.player(ui, all, mode);
        } else {
            all.min.y += crate::tabs::STRIP;
            let bar = Rect::from_min_size(all.min, vec2(all.width(), 56.0));
            let gw = self.guide_width(all.width());
            let side = Rect::from_min_max(bar.left_bottom(), pos2(all.left() + gw, all.bottom()));
            let page = Rect::from_min_max(pos2(all.left() + gw, bar.bottom()), all.max);
            let key = self.now.key;
            // Pages fade and rise into place, but never one with a playing video: that would blink.
            let t = if !on_watch && self.route() != Route::Shorts {
                motion::appear(&ctx, Id::unique(("page-in", key)), 0.22)
            } else {
                1.0
            };
            let place = page.translate(vec2(0.0, (10.0 * (1.0 - t)).round()));
            let mut c = ui.new_child(UiBuilder::new().max_rect(place).id_salt(("page", key)));
            c.set_clip_rect(page);
            c.set_opacity(t);
            self.page(&mut c);
            if gw > 100.0 {
                self.guide(ui, side);
            } else if gw > 0.0 {
                self.mini_guide(ui, side);
            }
            self.masthead(ui, bar);
            self.tab_strip(ui, window.with_max_y(all.top()));

            if self.watch.is_some() && !on_watch && self.route() != Route::Shorts {
                self.miniplayer(&ctx, page);
            }
            if self.drawer {
                self.show_drawer(&ctx, all);
            }
        }
        self.download_sheet(&ctx);
        self.dialogs(&ctx);
        let blocked_by_ui = self.dialog.is_some()
            || self.sheet.is_some()
            || self.drawer
            || self.fullscreen
            || self.popout.is_some()
            || self.scroller.moving()
            || self.swipe.active()
            || !ctx.input(|i| i.focused);
        self.preview.tick(
            &ctx,
            self.store.data.settings.hover_previews,
            blocked_by_ui,
            &self.ahead,
            &self.api.base(),
            crate::net::via_server(&self.store.data.settings),
            &self.download_root(),
        );
        self.look_ahead(&ctx);
        if self.scroller.moving() || self.swipe.moving() {
            ctx.request_repaint();
        }
        self.show_swipe(&ctx, all);
        self.show_toast(&ctx, all);
        // Ctrl opens whatever was clicked in a new tab, also where a link doesn't say its name.
        if ctx.input(|i| i.modifiers.command && i.pointer.primary_released()) {
            for act in &mut self.acts {
                if matches!(act, Act::Go(_) | Act::Play { .. }) {
                    let plain = std::mem::replace(act, Act::NewTab);
                    *act = Act::InTab(Box::new(plain), String::new());
                }
            }
        }
        self.carry_out(&ctx);
        self.nudge = None;
        self.rehearsed.clear();
        if self.opts.timings {
            self.note_timings(began);
        }
        self.take_shot(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.opts.timings && self.opts.screenshot.is_none() {
            self.say_timings();
        }
        self.put_away();
    }
}

impl App {
    /// A newer HomeTube, and new uploads from subscriptions.
    fn watch_for_news(&mut self, ctx: &egui::Context) {
        if let Some(res) = self.update_job.as_ref().and_then(|j| j.take()) {
            self.update_job = None;
            if let Ok(Some(v)) = res {
                self.new_version = Some(v.clone());
                if self.store.data.settings.update_seen != v {
                    self.store.data.settings.update_seen = v.clone();
                    self.store.touch();
                    self.toast(&format!(
                        "HomeTube {v} is out. Get it from Settings › General."
                    ));
                }
            }
        }
        self.watch_channels(ctx);
    }

    /// Leaves everything saved and stopped, for the end or for the password page.
    pub fn close(&mut self, ctx: &egui::Context) {
        if self.fullscreen || self.popout.is_some() {
            self.toggle_fullscreen(ctx);
        }
        self.put_away();
    }

    fn put_away(&mut self) {
        self.keep_usage();
        self.keep_tabs(None, true);
        self.store.save_if_needed(true);
        if let (Some(g), None) = (self.geometry, &self.opts.screenshot) {
            crate::window::save(&self.data_dir, g);
        }
        self.discord.stop();
        self.preview.shutdown();
        self.drop_players();
        self.downloads.close();
        if self.store.has_password() {
            if !self.opts.read_only() {
                crate::vault::set_look(&self.data_dir, &self.look());
            }
            // Ours alone: the folder has this program's number in its name.
            let _ = std::fs::remove_dir_all(crate::vault::private_cache());
        }
    }

    /// What Discord friends see, if that was turned on.
    fn tell_discord(&mut self) {
        let st = &self.store.data.settings;
        if !st.discord || self.opts.screenshot.is_some() {
            self.discord.stop();
            return;
        }
        let s = self.status();
        let playing = s.loaded && !s.paused && !s.ended;
        let now = self
            .watch
            .as_ref()
            .filter(|_| playing)
            .filter(|w| !w.video.title.is_empty())
            .map(|w| {
                let face = self.store.known_avatar(&w.video.author_id);
                crate::discord::Activity::about(&w.video, st, s.pos, s.dur, &face)
            });
        let app = crate::discord::app_id(&st.discord_app).to_string();
        self.discord.show(&app, now);
    }

    /// Carries out media-key presses and tells the desktop what is playing.
    fn media_keys(&mut self, ctx: &egui::Context) {
        use crate::media::Cmd;
        for cmd in self.media.commands() {
            if self.watch.is_none() {
                continue;
            }
            let s = self.status();
            match cmd {
                Cmd::Toggle => self.toggle_pause(),
                Cmd::Play if s.paused || s.ended => self.toggle_pause(),
                Cmd::Pause | Cmd::Stop if !s.paused && !s.ended => self.toggle_pause(),
                Cmd::Next => self.play_next(),
                Cmd::Previous => self.play_previous(),
                Cmd::SeekBy(by) => self.seek_by(by),
                Cmd::Jump(way) => {
                    let big = self.store.data.settings.seek_big.max(1) as f64;
                    self.seek_by(way * big);
                }
                Cmd::SetPos(to) => self.seek_to(to),
                Cmd::Raise => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
                _ => {}
            }
        }
        let s = self.status();
        let now = match &self.watch {
            Some(w) => crate::media::NowPlaying {
                id: w.video.id.clone(),
                title: w.video.title.clone(),
                artist: w.video.author.clone(),
                length: if w.video.live {
                    0.0
                } else if s.dur > 0.0 {
                    s.dur
                } else {
                    w.video.length as f64
                },
                playing: Some(s.loaded && !s.paused && !s.ended),
            },
            None => crate::media::NowPlaying::default(),
        };
        let clock = self.clock();
        self.media.show(now, s.pos, clock);
    }

    /// Notes the window's size, skipping the full-screen and small on-top states.
    fn note_geometry(&mut self, ctx: &egui::Context) {
        if self.fullscreen || self.popout.is_some() {
            return;
        }
        let (rect, maxed, full) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.inner_rect,
                v.maximized.unwrap_or(false),
                v.fullscreen.unwrap_or(false),
            )
        });
        let Some(r) = rect.filter(|_| !full) else {
            return;
        };
        let size = r.size() * ctx.zoom_factor();
        match &mut self.geometry {
            // A maximized window keeps the size it had before, to come back to.
            Some(g) if maxed => g.maximized = true,
            _ => {
                self.geometry = Some(crate::window::Geometry {
                    w: size.x,
                    h: size.y,
                    maximized: maxed,
                })
            }
        }
    }

    fn smooth(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let now = raw
            .time
            .unwrap_or_else(|| self.started.elapsed().as_secs_f64());
        let ptr = raw
            .events
            .iter()
            .rev()
            .find_map(|e| match e {
                egui::Event::PointerMoved(p) => Some(*p),
                _ => None,
            })
            .or_else(|| ctx.pointer_hover_pos());
        let swipe_allowed = self.dialog.is_none()
            && self.sheet.is_none()
            && !self.drawer
            && !self.fullscreen
            && self.popout.is_none()
            && self.screen.drag.is_none()
            && !ptr.is_some_and(|p| self.no_swipe_rects.iter().any(|r| r.contains(p)));
        if let Some(dir) = self.swipe.frame(
            now,
            &mut raw.events,
            swipe_allowed,
            !self.past.is_empty(),
            !self.future.is_empty(),
        ) {
            self.pending_swipe = Some(dir);
        }
        self.scroller.pace = self.store.data.settings.scroll_pace();
        self.scroller.frame(now, &mut raw.events);
    }

    fn show_drawer(&mut self, ctx: &egui::Context, all: Rect) {
        egui::Area::new(Id::unique("drawer"))
            .order(Order::Foreground)
            .fixed_pos(all.min)
            .show(ctx, |ui| {
                ui.set_clip_rect(all);
                let t = motion::appear(ui.ctx(), Id::unique("drawer-in"), 0.2);
                let back = ui.allocate_rect(all, Sense::click());
                ui.painter()
                    .rect_filled(all, 0, Color32::from_black_alpha((128.0 * t) as u8));
                let panel = Rect::from_min_size(
                    all.min - vec2(240.0 * (1.0 - t), 0.0),
                    vec2(240.0, all.height()),
                );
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

/// Formats frame-interval percentiles, dropped-frame counts, and UI draw durations.
fn timing_summary(intervals_ms: &[f64], draw_ms: &[f64]) -> String {
    let frames = draw_ms.len().max(if intervals_ms.is_empty() {
        0
    } else {
        intervals_ms.len() + 1
    });
    if intervals_ms.is_empty() || frames < 2 {
        return format!("timings: {frames} frames (need at least 2 frames for intervals)");
    }
    let mut sorted_intervals = intervals_ms.to_vec();
    sorted_intervals.sort_by(f64::total_cmp);
    let pct = |sorted: &[f64], p: f64| {
        sorted[((sorted.len() - 1) as f64 * p).clamp(0.0, (sorted.len() - 1) as f64) as usize]
    };
    let p50 = pct(&sorted_intervals, 0.50);
    let p95 = pct(&sorted_intervals, 0.95);
    let p99 = pct(&sorted_intervals, 0.99);
    let max = pct(&sorted_intervals, 1.00);
    let dropped_60 = intervals_ms.iter().filter(|&&ms| ms > 16.7).count();
    let dropped_30 = intervals_ms.iter().filter(|&&ms| ms > 33.3).count();

    let (draw_mean, draw_p95, draw_p99) = if draw_ms.is_empty() {
        (0.0, 0.0, 0.0)
    } else {
        let mut sorted_draw = draw_ms.to_vec();
        sorted_draw.sort_by(f64::total_cmp);
        let mean = sorted_draw.iter().sum::<f64>() / sorted_draw.len() as f64;
        (mean, pct(&sorted_draw, 0.95), pct(&sorted_draw, 0.99))
    };

    format!(
        "timings: {frames} frames | interval p50 {p50:.2} ms, p95 {p95:.2} ms, p99 {p99:.2} ms, max {max:.2} ms | dropped >16.7ms (60 fps): {dropped_60}, >33.3ms (30 fps): {dropped_30} | ui draw mean {draw_mean:.2} ms, p95 {draw_p95:.2} ms, p99 {draw_p99:.2} ms"
    )
}

#[cfg(test)]
mod tests {
    use super::{recorded, timing_summary};
    use eframe::egui::{Key, Modifiers};

    #[test]
    fn a_shortcut_waits_for_the_key_that_goes_with_ctrl() {
        let ctrl = (Key::ControlLeft, Modifiers::CTRL, false);
        let shift = (Key::ShiftRight, Modifiers::SHIFT, false);
        assert_eq!(recorded(&[ctrl]), None);
        assert_eq!(recorded(&[ctrl, shift]), None);
        let g = (Key::G, Modifiers::CTRL, false);
        assert_eq!(recorded(&[g]), Some((Key::G, Modifiers::CTRL)));
        assert_eq!(recorded(&[ctrl, g]), Some((Key::G, Modifiers::CTRL)));
        let (key, m) = recorded(&[ctrl, g]).unwrap();
        assert_eq!(crate::keys::write(key, m), "Ctrl+G");
    }

    #[test]
    fn timing_summary_handles_fewer_than_two_frames() {
        let empty = timing_summary(&[], &[]);
        assert!(empty.contains("0 frames"), "got: {empty}");
        assert!(empty.contains("at least 2 frames"), "got: {empty}");

        let one = timing_summary(&[], &[4.2]);
        assert!(one.contains("1 frames"), "got: {one}");
        assert!(one.contains("at least 2 frames"), "got: {one}");
    }

    #[test]
    fn timing_summary_formats_percentiles_drops_and_draw_times() {
        // 100 intervals (101 frames): 1..=100 ms, so p50=50, p95=95, p99=99, max=100.
        // >16.7ms: 17..=100 => 84 dropped; >33.3ms: 34..=100 => 67 dropped.
        let intervals: Vec<f64> = (1..=100).map(f64::from).collect();
        // 101 draw durations: 0..=10.0 ms in 0.1 ms steps => mean=5.00, p95=9.50.
        let draws: Vec<f64> = (0..=100).map(|i| i as f64 * 0.1).collect();
        let s = timing_summary(&intervals, &draws);
        assert!(s.contains("101 frames"), "got: {s}");
        assert!(
            s.contains("p50 50.00 ms, p95 95.00 ms, p99 99.00 ms, max 100.00 ms"),
            "got: {s}"
        );
        assert!(
            s.contains("dropped >16.7ms (60 fps): 84, >33.3ms (30 fps): 67"),
            "got: {s}"
        );
        assert!(s.contains("ui draw mean 5.00 ms, p95 9.50 ms"), "got: {s}");
    }
}
