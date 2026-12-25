//! The window: top bar, side menu, moving between pages, and carrying out what was pressed.

mod actions;
mod connection;
mod dialogs;
mod messages;
mod moving;
#[cfg(test)]
pub mod robot;
mod search;
mod settings;
mod shortcuts;
mod side_menu;
mod state;
mod testing;
mod top_bar;
mod window;

use crate::api::*;
use crate::db::Trouble;
use crate::dearrow::DeArrowCache;
use crate::downloads::{self, Downloads, Rules};
use crate::images::Images;
use crate::import::ImportOutcome;
use crate::motion;
use crate::mpv::{GlInit, Player};
use crate::net::Rule;
use crate::pages::Filters;
use crate::preview::HoverPreview;
use crate::scroll::SwipeDir;
use crate::server::Helper;
use crate::store::{Data, Settings, Store};
use crate::theme::{self, *};
use crate::watch::Mode;
use crate::widgets::*;
pub use dialogs::{note, text_field};
use eframe::egui::{self, pos2, vec2, Id, Rect, Ui, UiBuilder};
pub use settings::tint_color;
pub use side_menu::GUIDE;
pub use state::*;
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
        self.outcome_after(self.since.elapsed())
    }

    fn outcome_after(&self, since: Duration) -> Option<&(Instant, Result<String, String>)> {
        self.result.as_ref().filter(|_| since > SEEN)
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
    /// Where to bring things from; with the folder of FreeTube, if that is on this computer.
    Bring(Option<PathBuf>),
    /// What was found there, to choose from.
    Brought(Box<crate::bring::Brought>),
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
    /// A new folder in this one, and what goes into it.
    NewFolder(String, Option<Moving>),
    RenameFolder(String),
    /// With what to say about it.
    DeleteFolder(String, String),
    Move(Moving),
    /// The browser extension was saved here.
    Extension(PathBuf),
    Note(Box<crate::notes::Draft>),
    ClearStats,
    Password(crate::lock::PassDo),
    /// A daily limit is reached: for Shorts alone, or everything.
    Limit(bool),
    /// Home is hidden, and can be opened for a while once this wait is over.
    LookAround(crate::lock::Since),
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
    pub downloads: Downloads,
    pub data_dir: PathBuf,
    pub custom_dir: bool,
    pub started: Instant,
    pub preview: HoverPreview,
    /// The window's last ordinary size, saved when the app closes.
    pub geometry: Option<crate::window::Geometry>,
    /// Media keys and the desktop's playback controls.
    pub media: crate::media::Media,
    /// The look for a newer HomeTube, and what it found.
    pub update_job: Option<Fetch<Option<String>>>,
    pub new_version: Option<String>,
    pub bell: crate::alerts::Bell,
    pub usage: crate::stats_ui::Usage,
    /// Since when a hidden Home is open.
    pub looking: Option<crate::lock::Since>,
    pub discord: crate::discord::Discord,
    pub keeper: crate::kept::Keeper,
    pub import_job: Option<Fetch<ImportOutcome>>,
    /// Titles for videos that came without one.
    pub names: crate::names::Names,
    pub frame: u64,
    pub playing: Playing,
    pub tabs: Tabs,
    pub search: SearchBox,
    pub ask: Asking,
    pub server: Connection,
    pub saving: Saving,
    pub feed: NewVideos,
    pub prefs: Prefs,
    pub list: ListPage,
    pub faces: Faces,
    pub said: Said,
    pub moves: Moves,
    pub trial: Trial,
    pub lock: Locking,
    pub menu: SideMenu,
    /// The window whose things are in the fields above; see `windows`.
    pub window: u64,
    /// The other windows, each with its own.
    pub others: Vec<crate::windows::Window>,
    /// The number of the newest one.
    pub windows: u64,
    /// The window whose video plays, or played last.
    pub playing_in: u64,
    /// The window that keys go to, if it is one of ours.
    pub focus_in: Option<u64>,
    /// When this window was last drawn.
    pub drawn: Option<Instant>,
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
        if self.trial.rehearsed.is_empty() {
            if let Some((at, step)) = self.opts.steps.get(self.trial.steps_done) {
                if *at <= self.frame {
                    raw.events.extend(rehearse(step));
                    self.trial.steps_done += 1;
                }
            }
            self.smooth(ctx, raw);
            self.trial.rehearsed = std::mem::take(&mut raw.events);
        }
        raw.events = self.trial.rehearsed.clone();
    }

    /// Runs before every frame, and by itself while the window is on another workspace or behind
    /// a full-screen one, so that music goes on to the next video there too.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.opts.screenshot.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
        self.know_picture(frame);
        self.watch_server(ctx);
        self.window_logic(ctx);
        self.look_after_windows(ctx, frame);
        // Not in `ui`: eframe leaves that out while the window can't be seen.
        self.with_stage(ctx, |app| app.media_keys(ctx));
        self.watch_channels(ctx);
        self.mind_home(ctx);
        self.keep_tabs(Some(ctx), false);
        self.dearrow.tick();
        self.poll_sub_feed();
        self.tick_downloads();
        // It can bring a window of its own: not over one that is being written in.
        let free = self.ask.dialog.is_none();
        if let Some(r) = self
            .import_job
            .as_ref()
            .filter(|_| free)
            .and_then(|j| j.take())
        {
            self.import_job = None;
            match r {
                Ok(ImportOutcome::Brought(all)) => {
                    self.ask.text.clear();
                    self.ask.picks = crate::bring::Picks {
                        // Somebody who keeps no history may not want an old one either.
                        history: self.store.data.settings.keep_history,
                        ..Default::default()
                    };
                    self.ask.dialog = Some(Dialog::Brought(all));
                }
                Ok(ImportOutcome::Backup(mut data)) => {
                    let sifted = crate::import::sanitize_backup(
                        &mut data,
                        &self.store.data.settings,
                        &self.download_root(),
                    );
                    self.ask.dialog = Some(Dialog::Restore(data, sifted));
                }
                Ok(ImportOutcome::Saved(msg)) => self.toast(&msg),
                Err(e) if !e.is_empty() => self.toast(&e),
                Err(_) => {}
            }
        }
        if let Some(r) = self.prefs.dearrow_test.as_ref().and_then(|t| t.take()) {
            self.prefs.dearrow_test = None;
            match r {
                Ok(msg) => {
                    self.prefs.dearrow_said = Some(msg.clone());
                    self.toast(&msg);
                }
                Err(e) => {
                    let msg = format!("DeArrow check failed: {e}");
                    self.prefs.dearrow_said = Some(msg.clone());
                    self.toast(&msg);
                }
            }
        }
        if let Some(r) = self.faces.choosing.as_ref().and_then(|c| c.take()) {
            self.faces.choosing = None;
            let target = self.faces.choosing_for.take();
            match r {
                Ok(p) => {
                    let active = target
                        .as_deref()
                        .is_none_or(|id| id == self.store.active_account_id);
                    if active {
                        self.faces.own =
                            Some(ctx.load_texture("me", p, egui::TextureOptions::LINEAR));
                    } else if let Some(id) = target {
                        let tex = ctx.load_texture(
                            format!("acct-face-{id}"),
                            p,
                            egui::TextureOptions::LINEAR,
                        );
                        self.faces.others.insert(id, Some(tex));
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
        if self.ask.dialog.is_none() && !self.store.to_say.is_empty() {
            let notes = std::mem::take(&mut self.store.to_say);
            self.ask.dialog = Some(Dialog::Notes(notes));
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
        self.know_picture(frame);
        self.draw_picture();
        self.show_windows(ui.ctx());
        self.window_ui(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.opts.timings && self.opts.screenshot.is_none() {
            self.say_timings();
        }
        self.put_away();
    }
}

impl App {
    /// What a window does before it is drawn, or without being drawn while it can't be seen.
    pub fn window_logic(&mut self, ctx: &egui::Context) {
        if let Some(dir) = self.moves.pending_swipe.take() {
            self.step(ctx, dir == SwipeDir::Back);
        }
        self.tick_video(ctx);
        if self.stage_at() != self.tabs.here {
            self.in_tab(ctx, self.stage_at(), |app| app.tick_video(ctx));
        }
        let resolving = self.search.resolving.as_ref();
        if let Some((tab, r)) = resolving.and_then(|(tab, r)| Some((*tab, r.take()?))) {
            self.search.resolving = None;
            // In the tab that asked, if it is still there.
            let at = self.tabs.all.iter().position(|t| t.id == tab);
            match (r, at) {
                (Ok(id), Some(i)) => {
                    self.in_tab(ctx, i, |app| app.acts.push(Act::Go(Route::Channel(id))))
                }
                (Err(e), _) => self.toast(&e),
                (Ok(_), None) => {}
            }
        }
        self.carry_out(ctx);
    }

    /// Draws the window whose things are in the fields.
    pub fn window_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.note_focus(&ctx);
        self.tell_moment(&ctx);
        let began = Instant::now();
        // A hidden window gets a few frames a second; each then stands for the time it took.
        let gap = (began - std::mem::replace(&mut self.trial.drawn, began)).as_secs_f64();
        self.frame += if gap > 0.15 { (gap * 60.0) as u64 } else { 1 };
        self.moves.no_swipe_rects.clear();
        if self.window == crate::windows::FIRST {
            self.note_geometry(&ctx);
        }
        self.watch_for_news();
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
        self.follow_tab_settings(&ctx);

        let window = ui.max_rect();
        ui.painter().rect_filled(window, 0, self.pal.bg);
        // Below the tabs, which make way for a video that fills the window.
        let mut all = window;
        let on_watch = matches!(self.route(), Route::Watch(_));
        if self.playing.popout.is_some() && !on_watch {
            self.toggle_popout(&ctx);
        }
        if (self.playing.fullscreen || self.playing.popout.is_some()) && on_watch {
            // The small on-top window gets the compact mini-player buttons, which fit it.
            let mode = if self.playing.popout.is_some() {
                Mode::Mini
            } else {
                Mode::Full
            };
            self.player(ui, all, mode);
        } else {
            let tabs = self.store.data.settings.tabs;
            all.min.y += if tabs { crate::tabs::STRIP } else { 0.0 };
            let bar = Rect::from_min_size(all.min, vec2(all.width(), 56.0));
            let gw = self.guide_width(all.width());
            let side = Rect::from_min_max(bar.left_bottom(), pos2(all.left() + gw, all.bottom()));
            let page = Rect::from_min_max(pos2(all.left() + gw, bar.bottom()), all.max);
            let key = self.tabs.now.key;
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
            if tabs {
                self.tab_strip(ui, window.with_max_y(all.top()));
            }

            if self.playing.watch.is_some() && !on_watch && self.route() != Route::Shorts {
                self.miniplayer(&ctx, page);
            }
            if self.menu.drawer {
                self.show_drawer(&ctx, all);
            }
        }
        self.download_sheet(&ctx);
        self.dialogs(&ctx);
        let blocked_by_ui = self.ask.dialog.is_some()
            || self.saving.sheet.is_some()
            || self.menu.drawer
            || self.playing.fullscreen
            || self.playing.popout.is_some()
            || self.moves.scroller.moving()
            || self.moves.swipe.active()
            || !ctx.input(|i| i.focused);
        self.preview.tick(
            &ctx,
            self.store.data.settings.hover_previews,
            blocked_by_ui,
            &self.playing.ahead,
            &self.api.base(),
            crate::net::via_server(&self.store.data.settings),
            &self.download_root(),
        );
        self.look_ahead(&ctx);
        if self.moves.scroller.moving() || self.moves.swipe.moving() {
            ctx.request_repaint();
        }
        self.show_swipe(&ctx, all);
        self.show_toast(&ctx, all);
        self.choose_place(&ctx, on_watch);
        self.carry_out(&ctx);
        self.tell_other_windows(&ctx);
        self.moves.nudge = None;
        self.trial.rehearsed.clear();
        if self.opts.timings {
            self.note_timings(began);
        }
        if self.window == crate::windows::FIRST {
            self.take_shot(&ctx);
        }
    }

    pub fn new(
        ctx: &egui::Context,
        gl_init: Option<GlInit>,
        opts: Options,
        key: Option<crate::vault::Key>,
        alone: Option<crate::vault::Alone>,
    ) -> Self {
        let dir = opts.data_dir.clone();
        let dir = dir.unwrap_or_else(crate::store::default_dir);
        let store = Store::open(&dir, opts.read_only(), key);
        Self::with(ctx, gl_init, opts, store, alone)
    }

    /// With a library that is already open.
    pub fn with(
        ctx: &egui::Context,
        gl_init: Option<GlInit>,
        opts: Options,
        mut store: Store,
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
        let locked = store.has_password();
        if locked {
            crate::lock::make_private(&crate::vault::private_cache());
        }
        // Respect the OS display scaling (`native_pixels_per_point`) and apply any user zoom on top.
        let zoom = opts
            .zoom
            .map(|z| z.clamp(0.3, 4.0))
            .unwrap_or_else(|| store.data.settings.zoom_clamped());
        ctx.set_zoom_factor(zoom);
        let (theme_id, accent) = first_look(&opts, &store.data.settings);
        let pal = Pal::for_theme(&theme_id, accent);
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
        if opts.server.is_some() {
            store.data.settings.youtube_direct = false;
        }
        let api = Api::with_servers(servers, &store.data.settings.proxy);
        api.set_direct(store.data.settings.direct(), &store.data.settings.proxy);
        api.no_shorts
            .store(store.data.settings.no_shorts, Ordering::Relaxed);
        match &opts.setup {
            Some(step) => helper.pretend(step),
            None => helper.check(ctx),
        }
        let cache_dir = crate::images::cache_dir(&dir, custom_dir);
        let st = store.data.settings.clone();
        motion::set_still(st.less_motion);
        let rules = Rules::of(&st);
        let downloads = Downloads::new(
            ctx,
            &dir,
            rules.clone(),
            read_only,
            !read_only || opts.download_dir.is_some(),
        );
        api.play_with({
            let dl = downloads.clone();
            move |id| dl.find(id)
        });
        if api.is_direct() {
            downloads.prepare();
        }
        let faces = Faces {
            own: crate::profile::load(store.dir())
                .map(|p| ctx.load_texture("me", p, egui::TextureOptions::LINEAR)),
            ..Default::default()
        };
        let root = chosen_download_root(&opts, &st);
        let img = Images::new(ctx, &api, cache_dir, root, read_only || locked);
        let mut preview = HoverPreview::new(read_only);
        preview.set_rule(&Rule::of(&st));
        let media = crate::media::Media::new(ctx, opts.screenshot.is_none());
        let update_job = (!read_only && st.update_check).then(|| {
            let proxy = st.proxy.clone();
            Fetch::run(ctx, move || crate::updates::newer_version(&proxy))
        });
        let mut app = Self {
            playing: Playing::new(gl_init),
            tabs: Tabs::new(),
            search: Default::default(),
            ask: Default::default(),
            server: Connection::new(helper, api.base()),
            saving: Saving::new(rules),
            feed: Default::default(),
            list: Default::default(),
            faces,
            said: Default::default(),
            moves: Default::default(),
            trial: Trial::new(),
            lock: Locking::new(alone),
            menu: Default::default(),
            prefs: Prefs::new(&st),
            downloads,
            img,
            dearrow: DeArrowCache::default(),
            preview,
            pal,
            api,
            store,
            acts: Vec::new(),
            data_dir: dir.clone(),
            custom_dir,
            started: Instant::now(),
            // Or a window that starts maximized takes the screen's size for its ordinary one.
            geometry: crate::window::load(&dir),
            media,
            update_job,
            new_version: None,
            bell: Default::default(),
            usage: Default::default(),
            discord: Default::default(),
            keeper: Default::default(),
            import_job: None,
            names: Default::default(),
            looking: None,
            frame: 0,
            opts,
            window: crate::windows::FIRST,
            others: Vec::new(),
            windows: crate::windows::FIRST,
            playing_in: crate::windows::FIRST,
            focus_in: None,
            drawn: None,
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
    pub fn players(&self) -> impl Iterator<Item = &Player> {
        let behind = self.tabs.all.iter().filter_map(|t| t.engine.as_ref());
        self.playing
            .engine
            .iter()
            .chain(behind)
            .chain(&self.tabs.spare)
            .chain(self.others.iter().flat_map(crate::windows::Window::players))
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

/// The theme to begin with, and its accent. One asked for at the start comes as it is.
fn first_look(opts: &Options, st: &Settings) -> (String, usize) {
    match &opts.theme {
        Some(t) => (t.clone(), 0),
        None if opts.light => ("youtube-light".into(), 0),
        None => (st.resolved_theme_id().into(), st.accent),
    }
}

/// Where downloads go: for this run only, else where the person wants them, else the usual place.
pub fn chosen_download_root(opts: &Options, st: &Settings) -> PathBuf {
    match (&opts.download_dir, st.download_dir.trim()) {
        (Some(d), _) => d.clone(),
        (None, "") => downloads::default_folder(),
        (None, own) => own.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_asked_for_at_the_start_wins_over_the_saved_one() {
        let mut st = Settings::default();
        (st.theme, st.accent) = ("nord".into(), 2);
        let mut opts = Options::default();
        assert_eq!(first_look(&opts, &st), ("nord".into(), 2));
        opts.light = true;
        assert_eq!(first_look(&opts, &st), ("youtube-light".into(), 0));
        opts.theme = Some("dracula".into());
        assert_eq!(first_look(&opts, &st), ("dracula".into(), 0));
    }

    #[test]
    fn downloads_go_where_this_run_was_told_first() {
        let mut st = Settings::default();
        let mut opts = Options::default();
        st.download_dir = "  ".into();
        assert_eq!(
            chosen_download_root(&opts, &st),
            downloads::default_folder()
        );
        st.download_dir = " /films ".into();
        assert_eq!(chosen_download_root(&opts, &st), PathBuf::from("/films"));
        opts.download_dir = Some("/tmp/check".into());
        assert_eq!(
            chosen_download_root(&opts, &st),
            PathBuf::from("/tmp/check")
        );
    }

    #[test]
    fn a_check_never_changes_a_library_that_is_not_its_own() {
        let mut o = Options::default();
        assert!(!o.read_only());
        o.screenshot = Some("a.png".into());
        o.writes = true;
        assert!(o.read_only(), "it would be the person's own");
        o.data_dir = Some("/tmp/check".into());
        assert!(!o.read_only());
        o.writes = false;
        assert!(o.read_only());
    }

    #[test]
    fn after_locking_a_check_goes_on_with_its_later_steps() {
        let o = Options {
            frames: 100,
            steps: vec![(10, "a".into()), (40, "b".into()), (60, "c".into())],
            ..Default::default()
        };
        let left = o.after(40);
        assert_eq!((left.frames, left.steps), (60, vec![(20, "c".into())]));
        assert_eq!(o.after(500).frames, 0);
    }

    #[test]
    fn an_answer_that_comes_at_once_is_shown_a_moment_later() {
        let mut t = Tried {
            address: String::new(),
            since: Instant::now(),
            result: None,
        };
        assert!(t.outcome_after(SEEN * 9).is_none());
        t.result = Some((Instant::now(), Ok("2.0".into())));
        assert!(t.outcome_after(SEEN / 2).is_none());
        assert!(t.outcome_after(SEEN * 2).is_some());
    }
}
