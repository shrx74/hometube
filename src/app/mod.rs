//! The window: top bar, side menu, moving between pages, and carrying out what was pressed.

mod actions;
mod connection;
mod dialogs;
mod messages;
mod moving;
mod search;
mod settings;
mod shortcuts;
mod side_menu;
mod testing;
mod top_bar;
mod window;

use crate::api::*;
use crate::db::Trouble;
use crate::dearrow::DeArrowCache;
use crate::downloads::{self, Downloads, Rules};
use crate::downloads_ui::Sheet;
use crate::images::Images;
use crate::import::ImportOutcome;
use crate::motion;
use crate::mpv::{GlInit, Player};
use crate::net::Rule;
use crate::pages::Filters;
use crate::preview::HoverPreview;
use crate::rss::ChannelRefresh;
use crate::scroll::{Scroller, SwipeDir, SwipeNav};
use crate::server::Helper;
use crate::store::{Data, Store, Sub};
use crate::theme::{self, *};
use crate::watch::{Mode, Screen, Watch};
use crate::widgets::*;
pub use dialogs::{note, text_field};
use eframe::egui::{self, pos2, vec2, Id, Rect, Ui, UiBuilder};
use shortcuts::Nudge;
pub use side_menu::GUIDE;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
pub use testing::{rehearse, Shot};
pub use top_bar::house;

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

    pub fn no_shorts(&self) -> bool {
        self.store.data.settings.no_shorts
    }

    pub fn sub_cache_dir(&self) -> PathBuf {
        if self.store.has_password() {
            return crate::vault::private_cache();
        }
        crate::subtitles::cache_dir(&self.data_dir, self.custom_dir)
    }

    /// Every player there is, whichever tab has it.
    fn players(&self) -> impl Iterator<Item = &Player> {
        let behind = self.tabs.iter().filter_map(|t| t.engine.as_ref());
        self.engine.iter().chain(behind).chain(&self.spare)
    }

    /// Seconds since the start. Unlike the drawing clock, it runs on while the window is hidden.
    pub fn clock(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    /// True for the first moment, when nobody knows yet whether the server is there.
    pub fn just_opened(&self) -> bool {
        self.started.elapsed() < Duration::from_millis(400)
    }
}
