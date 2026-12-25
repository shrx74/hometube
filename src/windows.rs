//! More windows of the same HomeTube. Each has tabs, a video and a place on the page of its own;
//! the library, downloads and settings are there once, for all of them.
//!
//! Everything in the app works on the window whose things are in the fields of `App`. The others
//! wait in `App::others`, and are swapped in for as long as something is done in them.
//!
//! The first window belongs to the program itself: when it is closed, all of them are. The others
//! are drawn by themselves and not by the first one, so they go on while that can't be seen.

use crate::app::*;
use crate::lock::Root;
use crate::locks::Mutex;
use crate::mpv::Player;
use crate::widgets::Act;
use eframe::egui::{self, ViewportCommand, ViewportId};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// The first window.
pub const FIRST: u64 = 0;

/// How many there can be. Each may keep a video in memory.
const MOST: usize = 8;

/// A window that wasn't drawn for this long can't be seen; then the first one looks after it.
const UNSEEN: Duration = Duration::from_millis(400);

/// Where a video or a link opens.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Here,
    Tab,
    Window,
}

impl Place {
    /// As it is saved. Without tabs there is only here, or another window.
    pub fn of(saved: &str, tabs: bool) -> Self {
        match saved {
            "window" => Self::Window,
            "tab" if tabs => Self::Tab,
            _ => Self::Here,
        }
    }

    pub fn choices(tabs: bool) -> &'static [(&'static str, &'static str)] {
        const ALL: [(&str, &str); 3] = [
            ("here", "This tab"),
            ("tab", "A new tab"),
            ("window", "A new window"),
        ];
        const NO_TABS: [(&str, &str); 2] = [("here", "This window"), ("window", "A new window")];
        if tabs {
            &ALL
        } else {
            &NO_TABS
        }
    }
}

/// What one window has for itself.
pub struct Window {
    pub id: u64,
    pub playing: Playing,
    pub tabs: Tabs,
    search: SearchBox,
    ask: Asking,
    list: ListPage,
    saving: Saving,
    said: Said,
    moves: Moves,
    menu: SideMenu,
    pub preview: crate::preview::HoverPreview,
    acts: Vec<Act>,
    drawn: Option<Instant>,
}

impl Window {
    pub fn players(&self) -> impl Iterator<Item = &Player> {
        let behind = self.tabs.all.iter().filter_map(|t| t.engine.as_ref());
        let shown = self.playing.engine.iter();
        shown.chain(behind).chain(&self.tabs.spare)
    }
}

pub fn viewport(id: u64) -> ViewportId {
    match id {
        FIRST => ViewportId::ROOT,
        _ => ViewportId::from_hash_of(("window", id)),
    }
}

/// The further windows that are open, for threads that have news for all of them.
static OPEN: Mutex<Vec<ViewportId>> = Mutex::new(Vec::new());

/// Has every window drawn again: something is there that any of them may be waiting for.
pub fn wake(ctx: &egui::Context) {
    ctx.request_repaint_of(ViewportId::ROOT);
    for id in OPEN.lock().iter() {
        ctx.request_repaint_of(*id);
    }
}

impl App {
    /// Puts what the fields hold in place `i` of the others, and what was there in the fields.
    fn trade(&mut self, i: usize) {
        use std::mem::swap;
        let Some(w) = self.others.get_mut(i) else {
            return;
        };
        swap(&mut self.window, &mut w.id);
        swap(&mut self.playing, &mut w.playing);
        swap(&mut self.tabs, &mut w.tabs);
        swap(&mut self.search, &mut w.search);
        swap(&mut self.ask, &mut w.ask);
        swap(&mut self.list, &mut w.list);
        swap(&mut self.saving, &mut w.saving);
        swap(&mut self.said, &mut w.said);
        swap(&mut self.moves, &mut w.moves);
        swap(&mut self.menu, &mut w.menu);
        swap(&mut self.preview, &mut w.preview);
        swap(&mut self.acts, &mut w.acts);
        swap(&mut self.drawn, &mut w.drawn);
        // These are there once.
        swap(&mut self.playing.gl_init, &mut w.playing.gl_init);
        swap(&mut self.playing.ahead, &mut w.playing.ahead);
        swap(&mut self.playing.sleep, &mut w.playing.sleep);
        swap(&mut self.saving.rules, &mut w.saving.rules);
        swap(&mut self.saving.update, &mut w.saving.update);
        swap(&mut self.saving.followed, &mut w.saving.followed);
    }

    /// Brings that window's things into the fields. False if there is no such window.
    fn bring(&mut self, id: u64) -> bool {
        if self.window != id {
            let Some(i) = self.others.iter().position(|w| w.id == id) else {
                return false;
            };
            self.trade(i);
        }
        true
    }

    /// Does something in that window, then goes back to this one. Nothing happens if it is gone.
    pub fn in_window<R>(&mut self, id: u64, work: impl FnOnce(&mut Self) -> R) -> Option<R> {
        let mine = self.window;
        let out = self.bring(id).then(|| work(self));
        // This one may have been closed meanwhile; then it stays with the other.
        self.bring(mine);
        out
    }

    pub fn each_window(&mut self, mut work: impl FnMut(&mut Self)) {
        let others = self.others.iter().map(|w| w.id);
        let all: Vec<u64> = [self.window].into_iter().chain(others).collect();
        for id in all {
            self.in_window(id, &mut work);
        }
    }

    /// Tells the window whose things are in the fields, whichever is being drawn.
    pub fn command(&self, ctx: &egui::Context, what: ViewportCommand) {
        ctx.send_viewport_cmd_to(viewport(self.window), what);
    }

    // ------------------------------------------------------------ opening and closing

    /// Opens one more window, with this in it, or with the start page.
    pub fn open_window(&mut self, ctx: &egui::Context, act: Option<Act>) -> Option<u64> {
        self.new_window(ctx, |app| {
            app.first_tab();
            app.tabs.now = app.entry_for(app.landing());
            app.acts.extend(act);
            app.carry_out(ctx);
        })
    }

    /// Takes a tab out of this window and gives it one of its own.
    pub fn tab_to_window(&mut self, ctx: &egui::Context, id: u64) {
        if self.others.len() + 1 >= MOST {
            self.too_many();
            return;
        }
        let Some(mut tab) = self.take_tab(ctx, id) else {
            return;
        };
        tab.pinned = false;
        // There is room, as asked above.
        self.new_window(ctx, |app| {
            app.tabs.ids = id;
            app.tabs.stage = id;
            app.tabs.all.push(tab);
            app.look_at(ctx, 0);
        });
    }

    fn too_many(&mut self) {
        self.toast("There can't be more windows than this");
    }

    /// Its number, or nothing if there are too many already.
    fn new_window(&mut self, ctx: &egui::Context, fill: impl FnOnce(&mut Self)) -> Option<u64> {
        if self.others.len() + 1 >= MOST {
            self.too_many();
            return None;
        }
        self.windows += 1;
        let id = self.windows;
        let mut preview = crate::preview::HoverPreview::new(self.opts.read_only());
        preview.set_rule(&crate::net::Rule::of(&self.store.data.settings));
        self.others.push(Window {
            id,
            playing: Playing::new(None),
            tabs: Tabs::new(),
            search: Default::default(),
            ask: Default::default(),
            list: Default::default(),
            saving: Saving::new(Default::default()),
            said: Default::default(),
            moves: Default::default(),
            menu: Default::default(),
            preview,
            acts: Vec::new(),
            // As if it had just been drawn: it is about to be.
            drawn: Some(Instant::now()),
        });
        OPEN.lock().push(viewport(id));
        self.in_window(id, fill);
        // The first one makes the window when it is drawn.
        wake(ctx);
        Some(id)
    }

    /// Closes one of the further windows, with its tabs and its video.
    pub fn close_window(&mut self, ctx: &egui::Context, id: u64) {
        if id == FIRST {
            return;
        }
        self.in_window(id, |app| {
            if app.playing_in == id {
                app.keep_usage();
                app.playing_in = FIRST;
            }
            app.drop_players();
            app.preview.shutdown();
        });
        self.bring(FIRST);
        self.others.retain(|w| w.id != id);
        self.focus_in = self.focus_in.filter(|w| *w != id);
        OPEN.lock().retain(|v| *v != viewport(id));
        wake(ctx);
    }

    /// Only the first window stays, and it is the one whose things are in the fields: the others
    /// showed another profile, or a library that isn't there any more.
    pub fn only_first_window(&mut self, ctx: &egui::Context) {
        self.bring(FIRST);
        while let Some(id) = self.others.last().map(|w| w.id) {
            self.close_window(ctx, id);
        }
    }

    // ------------------------------------------------------------ with every frame

    /// While a window is drawn: whether keys go to it.
    pub fn note_focus(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.focused) {
            self.focus_in = Some(self.window);
        } else if self.focus_in == Some(self.window) {
            self.focus_in = None;
        }
    }

    /// Whether the person is in any of the windows. For what is done for all of them, outside of
    /// drawing one.
    pub fn in_front(&self, ctx: &egui::Context) -> bool {
        // `raw`: while the window can't be seen, only that is up to date.
        self.focus_in.is_some_and(|w| w != FIRST)
            || ctx.input_for(ViewportId::ROOT, |i| i.raw.focused)
    }

    /// Whether a video plays, in whichever window and tab.
    pub fn plays_anywhere(&self) -> bool {
        self.players().any(|p| {
            let s = p.status();
            s.loaded && !s.paused && !s.ended
        })
    }

    /// What was just pressed in this window may have changed something that the others show, and
    /// the first one does what is done once, such as locking.
    pub fn tell_other_windows(&self, ctx: &egui::Context) {
        use egui::Event::{Key, PointerButton, Text, Touch};
        let pressed = |e: &_| {
            matches!(
                e,
                Key { .. } | PointerButton { .. } | Text(_) | Touch { .. }
            )
        };
        if !self.others.is_empty() && ctx.input(|i| i.events.iter().any(pressed)) {
            wake(ctx);
        }
    }

    /// Pauses what plays in the other windows, because this one begins.
    pub fn hold_other_windows(&mut self) {
        self.playing_in = self.window;
        for w in &mut self.others {
            if let Some(v) = &mut w.playing.watch {
                v.hold(w.playing.engine.as_ref());
            }
            for t in &mut w.tabs.all {
                t.hold();
            }
        }
    }

    /// Before the first window is drawn: looks after those that aren't drawn by themselves, because
    /// they are on another workspace or covered. Music goes on to the next video there too.
    pub fn look_after_windows(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let all: Vec<_> = self.others.iter().map(|w| (w.id, w.drawn)).collect();
        for (id, drawn) in all {
            let unseen = drawn.is_none_or(|t| t.elapsed() > UNSEEN);
            self.in_window(id, |app| {
                app.know_picture(frame);
                if unseen {
                    app.window_logic(ctx);
                }
            });
        }
    }

    /// Says which further windows there are. Called while the first one is drawn; one that isn't
    /// named any more is taken away.
    pub fn show_windows(&self, ctx: &egui::Context) {
        let size = self.geometry.map_or([1280.0, 800.0], |g| [g.w, g.h]);
        for w in &self.others {
            let id = w.id;
            let window = egui::ViewportBuilder::default()
                .with_title(NAME)
                .with_app_id("hometube")
                .with_icon(crate::icon())
                .with_inner_size(size)
                .with_min_inner_size([560.0, 420.0]);
            ctx.show_viewport_deferred(viewport(id), window, move |ui, _| draw(ui, id));
        }
    }

    /// Draws one of the further windows, inside its own frame.
    pub fn draw_window(&mut self, ui: &mut egui::Ui, id: u64) {
        let ctx = ui.ctx().clone();
        let there = self.in_window(id, |app| {
            app.drawn = Some(Instant::now());
            // The first window only hears of what is pressed in itself.
            if ctx.input(|i| !i.events.is_empty() || i.pointer.any_down()) {
                app.lock.touched = crate::lock::Since::now();
            }
            app.window_logic(&ctx);
            app.draw_picture();
            app.window_ui(ui);
        });
        if there.is_none() {
            blank(ui);
        } else if ctx.input(|i| i.viewport().close_requested()) {
            self.close_window(&ctx, id);
        }
    }
}

/// What a window shows that is closed already. Some desktops only let the first window take it
/// away, and don't draw that one while it can't be seen. Until then it makes itself small.
pub fn blank(ui: &egui::Ui) {
    ui.painter()
        .rect_filled(ui.max_rect(), 0, egui::Color32::BLACK);
    ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
}

// ------------------------------------------------------------ for the window system

/// The whole program, as the window system knows it. It is shared, because the further windows are
/// drawn from a function that can't hold anything.
pub struct Program(Rc<RefCell<Root>>, Instant);

thread_local! {
    static RUNNING: RefCell<Weak<RefCell<Root>>> = const { RefCell::new(Weak::new()) };
}

impl Program {
    pub fn new(root: Rc<RefCell<Root>>) -> Self {
        RUNNING.with(|r| *r.borrow_mut() = Rc::downgrade(&root));
        let began = root.borrow().began;
        Self(root, began)
    }
}

fn draw(ui: &mut egui::Ui, id: u64) {
    let Some(root) = RUNNING.with(|r| r.borrow().upgrade()) else {
        return;
    };
    // The window system draws one after the other. If that ever changes, this one waits its turn.
    match root.try_borrow_mut() {
        Ok(mut root) => root.draw_window(ui, id),
        Err(_) => ui.ctx().request_repaint(),
    };
}

impl eframe::App for Program {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // The window's own clock begins again when it comes back from the tray, and what moves on
        // screen would stand still until it has caught up.
        raw.time = Some(self.1.elapsed().as_secs_f64());
        self.0.borrow_mut().raw_input_hook(ctx, raw);
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.0.borrow_mut().logic(ctx, frame);
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        self.0.borrow().clear_color(visuals)
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.0.borrow_mut().ui(ui, frame);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.0.borrow_mut().on_exit(gl);
    }
}

/// Which window an event is for.
pub fn window_of(app: &App, which: ViewportId) -> u64 {
    let others = app.others.iter().map(|w| w.id);
    let mut all = [app.window].into_iter().chain(others);
    all.find(|id| viewport(*id) == which).unwrap_or(FIRST)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::robot::{Mood, Robot};

    #[test]
    fn being_in_a_further_window_counts_as_being_in_the_app() {
        let mut r = Robot::new(Mood::Fine);
        r.app.acts.push(Act::InWindow(None));
        r.frames(3);
        r.window = 1;
        r.frames(2);
        // The keys go to that one now, and the first window has heard so.
        assert!(!r.ctx.input_for(ViewportId::ROOT, |i| i.raw.focused));
        assert!(r.app.in_front(&r.ctx));
        r.app.close_window(&r.ctx.clone(), 1);
        assert!(!r.app.in_front(&r.ctx), "it is gone");
    }

    #[test]
    fn what_is_pressed_in_one_window_is_heard_in_the_first() {
        let mut r = Robot::new(Mood::Fine);
        r.app.acts.push(Act::InWindow(None));
        r.frames(3);
        // Only this window is drawn from here on: the robot itself never lets the first one rest.
        let heard = std::sync::Arc::new(Mutex::new(false));
        let ear = heard.clone();
        r.ctx.set_request_repaint_callback(move |i| {
            *ear.lock() |= i.viewport_id == ViewportId::ROOT;
        });
        let mut draw = |events| {
            // egui says it once, until that window was drawn. So the first one gets there, empty.
            while r.ctx.has_requested_repaint() {
                let mut out = r.ctx.run_ui(Default::default(), |_| ());
                out.textures_delta.clear();
            }
            *heard.lock() = false;
            let input = egui::RawInput {
                viewport_id: viewport(1),
                viewports: [(viewport(1), Default::default())].into_iter().collect(),
                events,
                ..Default::default()
            };
            let app = &mut r.app;
            let mut out = r.ctx.run_ui(input, |ui| app.draw_window(ui, 1));
            out.textures_delta.clear();
            *heard.lock()
        };
        // A thread that was still at work may have news at first.
        assert!((0..100).any(|_| !draw(vec![])), "it never rests");
        assert!(draw(vec![egui::Event::Text("a".into())]));
    }

    /// Otherwise the library is locked in the middle of it.
    #[test]
    #[ignore = "Requires libmpv"]
    fn a_video_in_a_further_window_is_heard_of() {
        let mut r = Robot::new(Mood::Fine);
        r.app.acts.push(Act::InWindow(None));
        r.frames(3);
        assert!(!r.app.plays_anywhere());
        let fonts = std::env::temp_dir();
        let p = Player::new(&r.ctx, true, None, &fonts).unwrap();
        p.load_pattern();
        r.app.in_window(1, |app| app.playing.engine = Some(p));
        r.until("it plays", |r| r.app.plays_anywhere());
        assert_eq!(r.app.window, FIRST);
        r.app.close_window(&r.ctx.clone(), 1);
        assert!(!r.app.plays_anywhere());
    }
}
