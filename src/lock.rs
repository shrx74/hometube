//! Asking for the password: the page before HomeTube opens, and the settings for it.

use crate::app::{App, Dialog, Options};
use crate::motion;
use crate::mpv::GlInit;
use crate::rows::*;
use crate::store::Store;
use crate::theme::{self, *};
use crate::tray::{Tray, Wish};
use crate::util::MayFail;
use crate::vault::{self, Alone, Key, NewLock, Refused, LEAST};
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Id, Key as Button, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};
use egui_material_icons::icons::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use zeroize::Zeroize;

/// A line for a password: dots instead of letters, and nothing of it stays behind.
fn secret_field(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    hint: &str,
    r: Rect,
    pal: &Pal,
) -> egui::Response {
    let slot = ui.painter().add(egui::Shape::Noop);
    let inner = r.shrink2(vec2(16.0, 8.0));
    let mut c = ui.new_child(UiBuilder::new().max_rect(inner).id_salt(id));
    let edge = field_edge(&c, r);
    let resp = c.put(
        inner,
        egui::TextEdit::singleline(value)
            .password(true)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(regular(15.0))
            .hint_text(egui::RichText::new(hint).color(pal.sub))
            .desired_width(inner.width())
            .align(Align2::LEFT_CENTER),
    );
    name_field(&resp, hint);
    if edge {
        resp.request_focus();
    }
    // The field would otherwise remember what was typed, for Ctrl+Z.
    if let Some(mut s) = egui::TextEdit::load_state(ui.ctx(), resp.id) {
        s.clear_undoer();
        s.store(ui.ctx(), resp.id);
    }
    let t = motion::hover(ui, resp.id, resp.has_focus());
    ui.painter().set(
        slot,
        egui::Shape::Rect(egui::epaint::RectShape::new(
            r,
            round(r.height().min(24.0) / 2.0),
            pal.field,
            Stroke::new(1.0 + 0.5 * t, mix(pal.field_line, pal.text, t)),
            egui::StrokeKind::Inside,
        )),
    );
    resp
}

// ---------------------------------------------------------------- the page before the app

struct Gate {
    dir: PathBuf,
    pal: Pal,
    password: String,
    job: Option<Receiver<Result<Key, Refused>>>,
    /// Wrong tries so far, when the last was, and when the next is allowed.
    tries: u32,
    wrong: Option<Instant>,
    wait: Option<Instant>,
    message: String,
    /// Why the last changes before locking aren't saved yet.
    unsaved: Option<String>,
    frame: u64,
    drawn: Instant,
    steps_done: usize,
    shot: crate::app::Shot,
}

/// Each wrong password after the fourth costs more time.
fn pause_after(tries: u32) -> Duration {
    match tries {
        0..=4 => Duration::ZERO,
        n => Duration::from_secs(1 << (n - 4).min(6)),
    }
}

impl Gate {
    fn new(ctx: &egui::Context, dir: PathBuf, opts: &Options) -> Self {
        let look = vault::look(&dir);
        let theme_id = match (&opts.theme, opts.light) {
            (Some(t), _) => t.clone(),
            (_, true) => "youtube-light".into(),
            _ if look.theme.is_empty() => "youtube-dark".into(),
            _ => look.theme,
        };
        let pal = Pal::for_theme(&theme_id, look.accent);
        theme::apply(ctx, &pal);
        let zoom = opts
            .zoom
            .unwrap_or(if look.zoom > 0.0 { look.zoom } else { 1.0 });
        ctx.set_zoom_factor(zoom.clamp(0.3, 4.0));
        Self {
            dir,
            pal,
            password: String::new(),
            job: None,
            tries: 0,
            wrong: None,
            wait: None,
            message: String::new(),
            unsaved: None,
            frame: 0,
            drawn: Instant::now(),
            steps_done: 0,
            shot: Default::default(),
        }
    }

    fn try_it(&mut self, ctx: &egui::Context, read_only: bool) {
        if self.job.is_some() || self.password.is_empty() || self.wait.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let (ctx, dir) = (ctx.clone(), self.dir.clone());
        let mut password = std::mem::take(&mut self.password);
        std::thread::spawn(move || {
            let r = if read_only {
                vault::unlock(&dir, &password)
            } else {
                vault::open(&dir, &password)
            };
            password.zeroize();
            tx.send(r)
                .may_fail("nobody waits for it once the window is closed");
            ctx.request_repaint();
        });
        self.message.clear();
        self.job = Some(rx);
    }

    /// Returns the key once the right password was entered.
    fn show(&mut self, ui: &mut Ui, opts: &Options) -> Option<Key> {
        let ctx = ui.ctx().clone();
        let pal = self.pal;
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0, pal.bg);
        // As in the app: a hidden window is drawn seldom, and each time stands for longer.
        let gap = std::mem::replace(&mut self.drawn, Instant::now())
            .elapsed()
            .as_secs_f64();
        self.frame += if gap > 0.15 { (gap * 60.0) as u64 } else { 1 };

        let mut key = None;
        match self.job.as_ref().map(|j| j.try_recv()) {
            Some(Ok(Ok(k))) => key = Some(k),
            Some(Ok(Err(r))) => {
                self.job = None;
                match r {
                    Refused::Wrong => {
                        self.tries += 1;
                        self.wrong = Some(Instant::now());
                        self.message = "That's not the password".into();
                        let pause = pause_after(self.tries);
                        self.wait = (!pause.is_zero()).then(|| Instant::now() + pause);
                    }
                    Refused::Broken(why) => self.message = why,
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.job = None;
                self.message = "That didn't work. Is there enough free memory?".into();
            }
            _ => {}
        }
        let left = self
            .wait
            .map(|t| t.saturating_duration_since(Instant::now()))
            .filter(|d| !d.is_zero());
        if left.is_none() {
            self.wait = None;
        }

        let t = motion::appear(&ctx, Id::unique("gate-in"), 0.35);
        ui.set_opacity(t);
        let mid = all.center() + vec2(0.0, -16.0 + 10.0 * (1.0 - t));
        crate::app::house(ui.painter(), mid - vec2(0.0, 62.0), 1.7, pal.red);

        // A short shake of the head.
        let shake = match self.wrong.map(|w| w.elapsed().as_secs_f32()) {
            Some(s) if s < 0.4 && !motion::still() => {
                ctx.request_repaint();
                (s * 40.0).sin() * 8.0 * (1.0 - s / 0.4)
            }
            _ => 0.0,
        };
        let w = 300f32.min(all.width() - 48.0);
        let field = Rect::from_center_size(mid + vec2(shake, 12.0), vec2(w, 48.0));
        let busy = self.job.is_some() || key.is_some();
        let mut text_r = field;
        text_r.max.x -= 40.0;
        // The frame goes around the button too, so it is painted here and not by the field.
        ui.painter().rect(
            field,
            round(24.0),
            pal.field,
            Stroke::new(1.0, pal.field_line),
            egui::StrokeKind::Inside,
        );
        let resp = ui
            .add_enabled_ui(!busy && left.is_none(), |ui| {
                plain_secret(ui, &mut self.password, "Password", text_r, &pal)
            })
            .inner;
        let focus = motion::hover(ui, resp.id, resp.has_focus());
        ui.painter().rect_stroke(
            field,
            round(24.0),
            Stroke::new(1.5, pal.text.gamma_multiply(0.55 * focus)),
            egui::StrokeKind::Inside,
        );
        if !resp.has_focus() && !busy && left.is_none() {
            resp.request_focus();
        }
        let enter = ui.input(|i| i.key_pressed(Button::Enter));
        let c = pos2(field.right() - 25.0, field.center().y);
        let ready = motion::hover(
            ui,
            Id::unique("gate-ready"),
            !self.password.is_empty() || busy,
        );
        let go = ui
            .interact(
                Rect::from_center_size(c, Vec2::splat(36.0)),
                Id::unique("gate-go"),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        go.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Unlock"));
        ui.painter()
            .circle_filled(c, 17.0, mix(pal.fill, pal.strong, ready));
        if busy {
            egui::Spinner::new()
                .size(18.0)
                .color(pal.on_strong)
                .paint_at(ui, Rect::from_center_size(c, Vec2::splat(18.0)));
        } else {
            icon(
                ui.painter(),
                c,
                ICON_ARROW_FORWARD,
                20.0,
                mix(pal.sub, pal.on_strong, ready),
            );
        }
        if enter || go.clicked() {
            self.try_it(&ctx, opts.read_only());
        }

        let line = match left {
            Some(d) => {
                ctx.request_repaint_after(Duration::from_millis(250));
                format!("Try again in {} s", d.as_secs() + 1)
            }
            None if !self.message.is_empty() => self.message.clone(),
            None => self.unsaved.as_ref().map_or(String::new(), |why| {
                format!("Your last changes aren't saved yet: {why}. HomeTube keeps trying, so leave it open.")
            }),
        };
        if !line.is_empty() {
            let g = galley(
                ui.painter(),
                &line,
                &spec(regular(13.5), pal.sub, w, 3, 19.0),
            );
            ui.painter().galley(
                pos2(mid.x - g.size().x / 2.0, field.bottom() + 14.0),
                g,
                pal.sub,
            );
        }
        self.shot.take(&ctx, opts, self.frame);
        key
    }
}

/// The text of the page's field, without a frame of its own.
fn plain_secret(ui: &mut Ui, value: &mut String, hint: &str, r: Rect, pal: &Pal) -> egui::Response {
    let inner = r.shrink2(vec2(20.0, 10.0));
    let resp = ui.put(
        inner,
        egui::TextEdit::singleline(value)
            .id(Id::unique("gate-password"))
            .password(true)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(regular(16.0))
            .hint_text(egui::RichText::new(hint).color(pal.sub))
            .desired_width(inner.width())
            .align(Align2::LEFT_CENTER),
    );
    if let Some(mut s) = egui::TextEdit::load_state(ui.ctx(), resp.id) {
        s.clear_undoer();
        s.store(ui.ctx(), resp.id);
    }
    resp
}

enum State {
    Open(Box<App>),
    Locked(Box<Gate>),
}

fn gl_of(cc: &eframe::CreationContext<'_>) -> Option<GlInit> {
    let both = cc.gl.clone().zip(cc.get_proc_address.clone());
    both.map(|(gl, get_proc_address)| GlInit {
        gl,
        get_proc_address,
    })
}

fn come_forward(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    // Some desktops don't let a window take the focus; there it is marked instead.
    if !ctx.input(|i| i.focused) {
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
            egui::UserAttentionType::Informational,
        ));
    }
}

/// The whole program: HomeTube itself, or the page that asks for the password.
pub struct Root {
    opts: Options,
    gl: Option<GlInit>,
    dir: PathBuf,
    state: State,
    /// Hears when HomeTube is started once more.
    window: Option<crate::one::Window>,
    /// What was asked for that way while the password page was up.
    asked: Vec<Option<String>>,
    /// The library after locking, for as long as the disk doesn't take the last changes.
    unsaved: Option<Unsaved>,
    /// All windows have the same clock.
    pub began: Instant,
    /// How many there were, one after the other.
    opened: u32,
    ctx: egui::Context,
    /// The icon in the tray, while that is wanted.
    pub tray: Option<Tray>,
    /// There is no window; HomeTube is in the tray.
    rests: bool,
    /// Somebody asked for the window meanwhile.
    wanted: bool,
    /// "Quit" was chosen, so closing the window is the end.
    quit: bool,
}

struct Unsaved {
    store: Store,
    /// No other window may open the library meanwhile.
    alone: Option<Alone>,
}

impl Root {
    pub fn new(cc: &eframe::CreationContext<'_>, opts: Options) -> Self {
        let ctx = &cc.egui_ctx;
        install_fonts(ctx);
        let gl = gl_of(cc);
        let dir = opts
            .data_dir
            .clone()
            .unwrap_or_else(crate::store::default_dir);
        if !opts.read_only() {
            keep_to_oneself(&dir, opts.data_dir.is_none());
        }
        let state = if vault::is_locked(&dir) {
            State::Locked(Box::new(Gate::new(ctx, dir.clone(), &opts)))
        } else {
            let alone = (!opts.read_only()).then(|| Alone::share(&dir)).flatten();
            State::Open(Box::new(App::new(
                ctx,
                gl.clone(),
                opts.clone(),
                None,
                alone,
            )))
        };
        let window = (!opts.read_only())
            .then(|| {
                let ctx = ctx.clone();
                crate::one::Window::listen(&dir, move || ctx.request_repaint())
            })
            .flatten();
        Self {
            window,
            gl,
            ..Self::over(ctx, opts, dir, state)
        }
    }

    fn over(ctx: &egui::Context, opts: Options, dir: PathBuf, state: State) -> Self {
        Self {
            opts,
            gl: None,
            dir,
            state,
            window: None,
            asked: Vec::new(),
            unsaved: None,
            began: Instant::now(),
            opened: 0,
            ctx: ctx.clone(),
            tray: None,
            rests: false,
            wanted: false,
            quit: false,
        }
    }

    // ------------------------------------------------------------ in the tray

    /// Shows the icon while it is wanted, and hears what is chosen there. The password page keeps
    /// the one that is there, because it can't know what the locked library says.
    fn follow_tray(&mut self, ctx: &egui::Context) {
        if let State::Open(app) = &mut self.state {
            let on = app.store.data.settings.tray && crate::tray::KNOWN;
            if on && self.tray.is_none() && app.opts.screenshot.is_none() {
                let ctx = ctx.clone();
                self.tray = Some(Tray::new(move || ctx.request_repaint()));
            } else if !on {
                self.tray = None;
            }
            app.prefs.no_tray = self
                .tray
                .as_ref()
                .is_some_and(|t| !t.is_there() && !t.is_starting());
        }
        while let Some(wish) = self.tray.as_ref().and_then(Tray::wish) {
            match wish {
                Wish::Open if self.rests => self.wanted = true,
                Wish::Open => come_forward(ctx),
                Wish::Quit => {
                    self.quit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    /// What goes on while there is no window.
    pub fn logic_unseen(&mut self, ctx: &egui::Context) {
        eframe::App::logic(self, ctx, &mut eframe::Frame::_new_kittest());
    }

    /// What the next window needs, if HomeTube is in the tray.
    pub fn resting(&self) -> Option<egui::Context> {
        self.rests.then(|| self.ctx.clone())
    }

    pub fn wants_window(&self) -> bool {
        self.wanted
    }

    pub fn quitting(&self) -> bool {
        self.quit
    }

    /// There is a window again, after one was closed to the tray.
    pub fn come_back(&mut self, cc: &eframe::CreationContext<'_>) {
        let ctx = &cc.egui_ctx;
        (self.rests, self.wanted) = (false, false);
        self.opened += 1;
        install_fonts_for(ctx, self.opened);
        // Laid-out text among it belongs to the letters of the window that is gone.
        ctx.memory_mut(|m| m.data = Default::default());
        self.gl = gl_of(cc);
        // Without an address only the window was asked for, and here it is.
        self.asked.retain(Option::is_some);
        if let State::Open(app) = &mut self.state {
            app.come_back(ctx, self.gl.clone());
        }
    }

    /// The end of the program.
    pub fn finish(&mut self) {
        self.rests = false;
        if let State::Open(app) = &mut self.state {
            eframe::App::on_exit(&mut **app, None);
        }
        if let Some(rest) = &mut self.unsaved {
            rest.store.save_if_needed(true);
        }
    }

    fn lock(&mut self, ctx: &egui::Context) {
        if let State::Open(app) = &mut self.state {
            app.close(ctx);
            app.only_first_window(ctx);
            self.opts = app.opts.after(app.frame);
        }
        // Nothing the app kept in memory for drawing stays: positions, typed text, pictures.
        ctx.memory_mut(|m| m.data = Default::default());
        self.opts.open = None;
        let gate = State::Locked(Box::new(Gate::new(ctx, self.dir.clone(), &self.opts)));
        if let State::Open(app) = std::mem::replace(&mut self.state, gate) {
            let App { store, lock, .. } = *app;
            let alone = lock.alone;
            self.unsaved = store.waiting().then_some(Unsaved { store, alone });
        }
        ctx.request_repaint();
    }

    /// Draws one of the further windows. Nothing of the library shows in it once that is locked,
    /// and the first window has the page for the password.
    pub fn draw_window(&mut self, ui: &mut Ui, id: u64) {
        match &mut self.state {
            State::Open(app) if !(app.lock.now && app.store.has_password()) => {
                app.draw_window(ui, id);
            }
            _ => crate::windows::blank(ui),
        }
    }

    /// While the password page is up: tries again to save what couldn't be saved before.
    fn save_the_rest(&mut self, ctx: &egui::Context) {
        let State::Locked(gate) = &mut self.state else {
            return;
        };
        if let Some(rest) = &mut self.unsaved {
            rest.store.save_if_needed(false);
            if rest.store.waiting() {
                ctx.request_repaint_after(Duration::from_secs(1));
            } else {
                self.unsaved = None;
            }
        }
        let why = self.unsaved.as_ref().map(|u| u.store.trouble());
        gate.unsaved = why.map(|w| w.unwrap_or("it takes a moment".into()));
    }

    /// Opens what another start of HomeTube asked for, and comes forward.
    fn listen(&mut self, ctx: &egui::Context) {
        while let Some(what) = self.window.as_ref().and_then(|w| w.asked()) {
            self.asked.push(what);
            if self.rests {
                self.wanted = true;
            } else {
                come_forward(ctx);
            }
        }
        if self.rests {
            return;
        }
        if let State::Open(app) = &mut self.state {
            for what in self.asked.drain(..) {
                app.open_from_outside(ctx, what.as_deref());
            }
        }
    }

    fn unlock(&mut self, ctx: &egui::Context, key: Key, frame: u64) {
        let kept = self.unsaved.take();
        let alone = if self.opts.read_only() || kept.is_some() {
            None
        } else {
            match Alone::take(&self.dir) {
                Some(a) => Some(a),
                None => {
                    if let State::Locked(g) = &mut self.state {
                        g.job = None;
                        g.message = "HomeTube is already open in another window".into();
                    }
                    return;
                }
            }
        };
        // Without an address there is nothing to open: the tabs come back anyway.
        self.asked.retain(Option::is_some);
        ctx.memory_mut(|m| m.data = Default::default());
        let opts = self.opts.after(frame);
        let gl = self.gl.clone();
        self.state = State::Open(Box::new(match kept {
            Some(u) => App::with(ctx, gl, opts, u.store, u.alone),
            None => App::new(ctx, gl, opts, Some(key), alone),
        }));
        ctx.request_repaint();
    }
}

impl eframe::App for Root {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        match &mut self.state {
            State::Open(app) => {
                let window = crate::windows::window_of(app, raw.viewport_id);
                app.in_window(window, |app| app.raw_input_hook(ctx, raw));
            }
            State::Locked(g) => {
                if self.opts.screenshot.is_some() {
                    raw.events.clear();
                    raw.focused = true;
                    if let Some((at, step)) = self.opts.steps.get(g.steps_done) {
                        if *at <= g.frame {
                            raw.events.extend(crate::app::rehearse(step));
                            g.steps_done += 1;
                        }
                    }
                }
            }
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.follow_tray(ctx);
        self.listen(ctx);
        self.save_the_rest(ctx);
        match &mut self.state {
            State::Open(app) => {
                app.logic(ctx, frame);
                // Here and not only where it is drawn, or a covered window would stay open.
                if app.lock.now && app.store.has_password() {
                    self.lock(ctx);
                    ctx.request_repaint();
                }
            }
            State::Locked(_) if self.opts.screenshot.is_some() => {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
                ctx.request_repaint();
            }
            _ => {}
        }
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        match &self.state {
            State::Open(app) => app.clear_color(visuals),
            State::Locked(g) => g.pal.bg.to_normalized_gamma_f32(),
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        #[cfg(target_os = "linux")]
        crate::wayland::read_leftovers(frame);
        // Before anything is drawn, so not even one more picture of the library shows.
        if matches!(&self.state, State::Open(a) if a.lock.now && a.store.has_password()) {
            let ctx = ui.ctx().clone();
            self.lock(&ctx);
        }
        let opened = match &mut self.state {
            State::Open(app) => {
                app.ui(ui, frame);
                None
            }
            State::Locked(g) => g.show(ui, &self.opts).map(|k| (k, g.frame)),
        };
        if let Some((key, at)) = opened {
            let ctx = ui.ctx().clone();
            self.unlock(&ctx, key, at);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Without the icon nobody would find the way back.
        if self.quit || !self.tray.as_ref().is_some_and(Tray::is_there) {
            self.finish();
            return;
        }
        self.rests = true;
        self.gl = None;
        if let State::Open(app) = &mut self.state {
            app.go_to_tray(&self.ctx);
        }
    }
}

// ---------------------------------------------------------------- in the app

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PassDo {
    Set,
    Change,
    Remove,
}

enum Done {
    Created(Result<NewLock, String>),
    Changed(Result<(), Refused>),
    /// The password was right, so it can be taken away.
    MayRemove(Result<(), Refused>),
}

/// What is typed in the window about the password, and the work going on for it.
#[derive(Default)]
pub struct PassForm {
    old: String,
    new: String,
    again: String,
    error: String,
    job: Option<Receiver<Done>>,
}

impl PassForm {
    /// Whether everything needed for `what` is typed, and what to say below the fields.
    fn look_over(&self, what: PassDo) -> (bool, String) {
        let short = what != PassDo::Remove && self.new.chars().count() < LEAST;
        let differ = what != PassDo::Remove && self.new != self.again;
        let hint = if !self.error.is_empty() {
            self.error.clone()
        } else if short && !self.new.is_empty() {
            format!("At least {LEAST} characters")
        } else if differ && !self.again.is_empty() {
            "The two don't match yet".into()
        } else {
            String::new()
        };
        let known = what == PassDo::Set || !self.old.is_empty();
        (known && !short && !differ, hint)
    }

    fn wipe(&mut self) {
        self.old.zeroize();
        self.new.zeroize();
        self.again.zeroize();
        self.error.clear();
    }
}

impl Drop for PassForm {
    fn drop(&mut self) {
        self.wipe();
    }
}

/// Whether "Lock by itself" is due after so long without a touch. While something plays or is
/// fetched only time asleep counts, because then nobody was watching either.
fn is_due(limit: Duration, awake: Duration, passed: Duration, busy: bool) -> bool {
    if busy {
        passed.saturating_sub(awake) >= limit
    } else {
        passed.max(awake) >= limit
    }
}

/// Seconds on a clock that goes on while the computer sleeps.
fn real_seconds() -> f64 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: it only writes the time into `t`, which is there until the call is over. A
        // system without this clock answers with an error and leaves `t` alone.
        if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) } == 0 {
            return t.tv_sec as f64 + t.tv_nsec as f64 / 1e9;
        }
    }
    crate::util::now_ms() as f64 / 1000.0
}

/// A moment, and how long ago it was with the time asleep, which `Instant` leaves out.
#[derive(Clone, Copy, Debug)]
pub struct Since {
    awake: Instant,
    real: f64,
}

impl Since {
    pub fn now() -> Self {
        Self {
            awake: Instant::now(),
            real: real_seconds(),
        }
    }

    pub fn awake(&self) -> Duration {
        self.awake.elapsed()
    }

    pub fn passed(&self) -> Duration {
        // The clock of the day can be set back.
        let real = (real_seconds() - self.real).max(0.0);
        Duration::try_from_secs_f64(real)
            .unwrap_or_default()
            .max(self.awake())
    }

    /// As it would be if the computer had slept for so long since then.
    #[cfg(test)]
    pub fn after_sleeping(mut self, seconds: f64) -> Self {
        self.real -= seconds;
        self
    }
}

/// Makes a folder that no other user of the computer can look into.
pub fn private_folder(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)
}

/// Makes sure that no other user of the computer can look into HomeTube's folder. One the person
/// chose and that was there before may hold other things, so that is left as it is.
pub fn keep_to_oneself(dir: &Path, own: bool) {
    if !dir.exists() {
        private_folder(dir).may_fail("opening the library then fails too, and that is said");
    }
    if own {
        only_for_me(dir);
    }
}

#[cfg(unix)]
fn only_for_me(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .may_fail("some disks have no permissions, and on others each file is private as well");
}

/// Elsewhere the folder is inside the person's own, which others can't look into.
#[cfg(not(unix))]
fn only_for_me(_dir: &Path) {}

/// Makes the folder for what is only needed while an encrypted library is open.
pub fn make_private(dir: &Path) {
    private_folder(dir).may_fail("subtitles then can't be kept there, and that is said");
    clear_leftovers(dir);
}

/// If HomeTube was cut off, its folder is still there; the number in the name says whose it was.
fn clear_leftovers(mine: &Path) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let Some(entries) = mine.parent().and_then(|p| std::fs::read_dir(p).ok()) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let owner = name
            .to_str()
            .and_then(|n| n.strip_prefix("hometube-"))
            .and_then(|n| n.parse::<u32>().ok());
        if owner.is_some_and(|n| !Path::new(&format!("/proc/{n}")).exists()) {
            std::fs::remove_dir_all(e.path()).may_fail("the next start tries again");
        }
    }
}

impl App {
    /// Settings › Privacy.
    pub fn password_card(&mut self, ui: &mut Ui, s: &mut crate::store::Settings) {
        let pal = self.pal;
        section(ui, &pal, "", "tab-password", |ui| {
            let mut ask = None;
            if !self.store.has_password() {
                if button_row(
                    ui,
                    "Password",
                    "Asked before HomeTube opens. Your library is then encrypted.",
                    (Some(ICON_LOCK.outlined()), "Set password", Tone::Strong),
                    &pal,
                ) {
                    ask = Some(PassDo::Set);
                }
            } else {
                let b = action_row(
                    ui,
                    "Password",
                    About::Now("On"),
                    &[(None, "Change", Tone::Soft), (None, "Remove", Tone::Danger)],
                    &pal,
                );
                if b[0].clicked() {
                    ask = Some(PassDo::Change);
                }
                if b[1].clicked() {
                    ask = Some(PassDo::Remove);
                }
                const AFTER: [u32; 7] = [0, 1, 5, 10, 15, 30, 60];
                let names = [
                    "Never",
                    "After 1 min",
                    "After 5 min",
                    "After 10 min",
                    "After 15 min",
                    "After 30 min",
                    "After 1 h",
                ];
                let on = AFTER.iter().position(|m| *m == s.lock_after).unwrap_or(0);
                if let Some(i) = dropdown_row(
                    ui,
                    "lock-after",
                    "Auto-lock",
                    "When nothing plays and nobody touches it",
                    &names,
                    on,
                    &pal,
                ) {
                    s.lock_after = AFTER[i];
                }
                if button_row(
                    ui,
                    "Lock now",
                    "",
                    (Some(ICON_LOCK.outlined()), "Lock", Tone::Soft),
                    &pal,
                ) {
                    self.lock.now = true;
                }
            }
            if let Some(what) = ask {
                self.lock.pass.wipe();
                self.ask.dialog = Some(Dialog::Password(what));
            }
        });
    }

    /// The window to set, change or remove the password. False closes it.
    pub fn password_dialog(&mut self, ui: &mut Ui, what: PassDo) -> bool {
        let pal = self.pal;
        let title = match what {
            PassDo::Set => "Set a password",
            PassDo::Change => "Change password",
            PassDo::Remove => "Remove password?",
        };
        let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
        text(
            ui.painter(),
            r.min,
            title,
            spec(medium(18.0), pal.text, 320.0, 1, 26.0),
        );
        crate::app::note(
            ui,
            match what {
                PassDo::Set => "HomeTube asks for it when it opens. Write it down somewhere safe: if it's lost, your library can't be opened again by anyone.",
                PassDo::Change => "The new one counts from now on.",
                PassDo::Remove => "HomeTube then opens without asking, and your library is no longer encrypted.",
            },
            &pal,
        );
        ui.add_space(14.0);
        let busy = self.lock.pass.job.is_some();
        let f = &mut self.lock.pass;
        let mut fields: Vec<(&str, &str, &mut String)> = Vec::new();
        if what != PassDo::Set {
            fields.push(("pass-old", "Current password", &mut f.old));
        }
        if what != PassDo::Remove {
            fields.push(("pass-new", "New password", &mut f.new));
            fields.push(("pass-again", "New password again", &mut f.again));
        }
        let mut first = None;
        ui.add_enabled_ui(!busy, |ui| {
            for (id, hint, value) in fields {
                let (r, _) = ui.allocate_exact_size(vec2(320.0, 44.0), Sense::hover());
                let resp = secret_field(ui, id, value, hint, r, &pal);
                first.get_or_insert(resp);
                ui.add_space(4.0);
            }
        });
        if let Some(r) = first {
            crate::focus::begin_in(&r);
        }
        let (complete, hint) = f.look_over(what);
        let hint = if busy { "Working…".into() } else { hint };
        let (r, _) = ui.allocate_exact_size(vec2(320.0, 20.0), Sense::hover());
        text(
            ui.painter(),
            r.min,
            &hint,
            spec(regular(13.0), pal.sub, 320.0, 1, 18.0),
        );
        let ready = !busy && complete;

        ui.add_space(8.0);
        let ok = match what {
            PassDo::Set => "Set password",
            PassDo::Change => "Change",
            PassDo::Remove => "Remove",
        };
        let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
        let w = pill_width(ui, false, ok);
        let c = pill_width(ui, false, "Cancel");
        let at = pos2(r.right() - w - 8.0 - c, r.top());
        if pill(ui, at, None, "Cancel", Tone::Plain, &pal).clicked() && !busy {
            self.lock.pass.wipe();
            return false;
        }
        let tone = match (ready, what) {
            (false, _) => Tone::Soft,
            (_, PassDo::Remove) => Tone::Danger,
            _ => Tone::Strong,
        };
        let press = pill(ui, pos2(r.right() - w, r.top()), None, ok, tone, &pal).clicked();
        if ready && (press || ui.input(|i| i.key_pressed(Button::Enter))) {
            self.start_password(ui.ctx(), what);
        }
        true
    }

    fn start_password(&mut self, ctx: &egui::Context, what: PassDo) {
        self.lock.pass.error.clear();
        if what == PassDo::Set {
            // Another window would go on writing the library without a password.
            drop(self.lock.alone.take());
            self.lock.alone = vault::Alone::take(&self.data_dir);
            if self.lock.alone.is_none() {
                self.lock.alone = vault::Alone::share(&self.data_dir);
                self.lock.pass.error = "Close the other HomeTube window first".into();
                return;
            }
        }
        let (tx, rx) = channel();
        let dir = self.data_dir.clone();
        let look = self.look();
        let mut old = std::mem::take(&mut self.lock.pass.old);
        let mut new = std::mem::take(&mut self.lock.pass.new);
        self.lock.pass.again.zeroize();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let done = match what {
                PassDo::Set => Done::Created(vault::prepare(&dir, &new, &look)),
                PassDo::Change => Done::Changed(vault::change(&dir, &old, &new)),
                PassDo::Remove => Done::MayRemove(vault::unlock(&dir, &old).map(|_| ())),
            };
            old.zeroize();
            new.zeroize();
            tx.send(done)
                .may_fail("nobody waits for it once the library is closed");
            ctx.request_repaint();
        });
        self.lock.pass.job = Some(rx);
    }

    /// How the password page should look: like the app does now.
    pub fn look(&self) -> vault::Look {
        let s = &self.store.data.settings;
        vault::Look {
            theme: s.resolved_theme_id().to_string(),
            accent: s.accent,
            zoom: s.zoom_clamped(),
        }
    }

    pub fn poll_password(&mut self, ctx: &egui::Context) {
        self.lock_when_idle(ctx);
        let Some(job) = &self.lock.pass.job else {
            return;
        };
        let done = match job.try_recv() {
            Ok(d) => d,
            Err(TryRecvError::Empty) => return,
            Err(_) => Done::Changed(Err(Refused::Broken("That didn't work.".into()))),
        };
        self.lock.pass.job = None;
        let refused = |r: Refused| match r {
            Refused::Wrong => "The current password isn't right".to_string(),
            Refused::Broken(why) => why,
        };
        let result = match done {
            Done::Created(Err(e)) => Err(e),
            Done::Created(Ok(new)) => self.store.set_password(new).map(|_| {
                let clean = self.clear_watched_traces();
                make_private(&vault::private_cache());
                if clean {
                    "HomeTube asks for your password from now on"
                } else {
                    crate::subtitles::NOT_CLEARED
                }
            }),
            Done::Changed(r) => r.map(|_| "Password changed").map_err(refused),
            Done::MayRemove(Err(r)) => Err(refused(r)),
            Done::MayRemove(Ok(())) => self.store.remove_password().map(|_| {
                self.img.keep_off_disk(false);
                std::fs::remove_dir_all(vault::private_cache())
                    .may_fail("there is often none, and the library can be read again anyway");
                drop(self.lock.alone.take());
                self.lock.alone = vault::Alone::share(&self.data_dir);
                "Password removed"
            }),
        };
        match result {
            Ok(msg) => {
                self.lock.pass.wipe();
                if matches!(self.ask.dialog, Some(Dialog::Password(_))) {
                    self.ask.dialog = None;
                }
                self.toast(msg);
            }
            Err(e) => self.lock.pass.error = e,
        }
    }

    /// Pictures and subtitles say what was watched too, so with a password they stay off the disk.
    /// False when some couldn't be removed.
    pub fn clear_watched_traces(&mut self) -> bool {
        self.img.keep_off_disk(true);
        crate::subtitles::clear_cache(&crate::subtitles::cache_dir(
            &self.data_dir,
            self.custom_dir,
        ))
    }

    fn lock_when_idle(&mut self, ctx: &egui::Context) {
        let after = self.store.data.settings.lock_after;
        if after == 0 || !self.store.has_password() {
            return;
        }
        let limit = Duration::from_secs(after as u64 * 60);
        let busy = self.plays_anywhere() || self.downloads.busy();
        // Before a new touch counts: the one that wakes the computer comes too late.
        if is_due(
            limit,
            self.lock.touched.awake(),
            self.lock.touched.passed(),
            busy,
        ) {
            self.lock.now = true;
            ctx.request_repaint();
            return;
        }
        // A covered window isn't drawn, and still holds the input from when it last was.
        let (time, touched) = ctx.input(|i| (i.time, !i.events.is_empty() || i.pointer.any_down()));
        let new = std::mem::replace(&mut self.lock.input_at, time) != time;
        if busy || (touched && new) {
            self.lock.touched = Since::now();
        }
        let left = limit.saturating_sub(self.lock.touched.passed());
        // Not in one go: a timer stands still while the computer sleeps.
        ctx.request_repaint_after(left.min(Duration::from_secs(10)) + Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn nobody_else_can_look_into_the_folder() {
        use std::os::unix::fs::PermissionsExt;
        let name = format!("hometube-own-folder-{}", crate::util::now_ms());
        let base = std::env::temp_dir().join(name);
        let mode = |p: &Path| p.metadata().unwrap().permissions().mode() & 0o777;
        let open = |p: &Path| {
            std::fs::create_dir_all(p).unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let new = base.join("new");
        keep_to_oneself(&new, false);
        assert_eq!(mode(&new), 0o700);
        let (old, chosen) = (base.join("old"), base.join("chosen"));
        open(&old);
        open(&chosen);
        keep_to_oneself(&old, true);
        keep_to_oneself(&chosen, false);
        assert_eq!((mode(&old), mode(&chosen)), (0o700, 0o755));

        // The library from before 0.1.0 lies in there for everybody to read, too.
        let bak = old.join("library.json.bak");
        std::fs::write(&bak, "{}").unwrap();
        std::fs::set_permissions(&bak, std::fs::Permissions::from_mode(0o644)).unwrap();
        let mut s = crate::store::Store::open(&old, false, None);
        s.create_account("Other", 0, "");
        assert_eq!(mode(&bak), 0o600);
        assert_eq!(mode(&old.join("library.db")), 0o600);
        assert_eq!(mode(&old.join("profiles")), 0o700);
        drop(s);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The disk is full while the person is away. Locking comes first, but it loses nothing.
    #[test]
    fn locking_keeps_what_could_not_be_saved_yet() {
        use eframe::App as _;
        for room_before_the_password in [true, false] {
            let name = format!("hometube-unsaved-{}", crate::util::now_ms());
            let dir = std::env::temp_dir().join(name);
            let mut s = Store::open(&dir, false, None);
            s.new_list("Before", None);
            let new = vault::prepare(&dir, "a password", &Default::default()).unwrap();
            s.set_password(new).unwrap();
            drop(s);
            let ctx = egui::Context::default();
            theme::install_fonts(&ctx);
            let opts = Options {
                screenshot: Some(dir.join("never.png")),
                frames: u64::MAX,
                writes: true,
                silent: true,
                server: Some("http://127.0.0.1:9".into()),
                data_dir: Some(dir.clone()),
                download_dir: Some(dir.join("downloads")),
                ..Default::default()
            };
            let key = || vault::unlock(&dir, "a password").unwrap();
            let app = App::new(&ctx, None, opts.clone(), Some(key()), Alone::take(&dir));
            let mut root = Root::over(&ctx, opts, dir.clone(), State::Open(Box::new(app)));
            let mut frame = eframe::Frame::_new_kittest();
            // In the way of the file, as a full disk would be.
            let block = dir.join("library.vault.tmp");
            std::fs::create_dir(&block).unwrap();
            let State::Open(app) = &mut root.state else {
                panic!("it is open");
            };
            app.store.new_list("While the disk was full", None);
            app.lock.now = true;
            root.logic(&ctx, &mut frame);
            root.logic(&ctx, &mut frame);
            let State::Locked(gate) = &root.state else {
                panic!("it stays open");
            };
            assert!(gate.unsaved.is_some(), "it is said");
            assert!(Alone::take(&dir).is_none(), "no other window gets in");
            let free = || std::fs::remove_dir(&block).unwrap();
            if room_before_the_password {
                free();
                for _ in 0..400 {
                    std::thread::sleep(Duration::from_millis(50));
                    root.logic(&ctx, &mut frame);
                    if root.unsaved.is_none() {
                        break;
                    }
                }
                assert!(root.unsaved.is_none(), "nothing stays in memory any longer");
            }
            root.unlock(&ctx, key(), 0);
            let State::Open(app) = &mut root.state else {
                panic!("the password was right");
            };
            assert_eq!(app.store.data.lists.len(), 2);
            if !room_before_the_password {
                assert!(app.store.waiting());
                free();
            }
            assert!(app.store.flushed());
            app.close(&ctx);
            drop(root);
            let s = Store::open(&dir, true, Some(key()));
            assert_eq!(s.data.lists.len(), 2);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn no_window_shows_anything_of_a_locked_library() {
        use eframe::App as _;
        let dir =
            std::env::temp_dir().join(format!("hometube-lock-windows-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        ctx.enable_accesskit();
        theme::install_fonts(&ctx);
        let opts = Options {
            screenshot: Some(dir.join("never.png")),
            frames: u64::MAX,
            writes: true,
            silent: true,
            server: Some("http://127.0.0.1:9".into()),
            data_dir: Some(dir.clone()),
            download_dir: Some(dir.join("downloads")),
            ..Default::default()
        };
        let mut app = App::new(&ctx, None, opts.clone(), None, Alone::take(&dir));
        let new = vault::prepare(&dir, "a password", &app.look()).unwrap();
        app.store.set_password(new).unwrap();
        app.store.new_list("A secret list", None);
        let mut root = Root::over(&ctx, opts, dir.clone(), State::Open(Box::new(app)));
        let State::Open(app) = &mut root.state else {
            panic!("it is open");
        };
        let playlists = Act::Go(crate::widgets::Route::Playlists);
        app.open_window(&ctx, Some(playlists));
        let words = |root: &mut Root| {
            let mut out = ctx.run_ui(Default::default(), |ui| root.draw_window(ui, 1));
            out.textures_delta.clear();
            // What a screen reader hears is what is there to be seen.
            format!("{:?}", out.platform_output.accesskit_update)
        };
        let shown = (0..20).any(|_| words(&mut root).contains("A secret list"));
        assert!(shown);
        let State::Open(app) = &mut root.state else {
            panic!("it is open");
        };
        app.lock.now = true;
        // Already before the first window has heard of it.
        assert!(!words(&mut root).contains("secret"));
        root.logic(&ctx, &mut eframe::Frame::_new_kittest());
        assert!(matches!(root.state, State::Locked(_)));
        assert!(!words(&mut root).contains("secret"));
        drop(root);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_the_window_is_the_end_unless_there_is_an_icon() {
        let dir = std::env::temp_dir().join(format!("hometube-no-tray-{}", crate::util::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx);
        let opts = Options {
            screenshot: Some(dir.join("never.png")),
            writes: true,
            silent: true,
            server: Some("http://127.0.0.1:9".into()),
            data_dir: Some(dir.clone()),
            download_dir: Some(dir.join("downloads")),
            ..Default::default()
        };
        let mut app = App::new(&ctx, None, opts.clone(), None, Alone::take(&dir));
        assert!(!app.store.data.settings.tray, "it is for who asks for it");
        // Wanted, but the desktop hasn't got one.
        app.store.data.settings.tray = true;
        let mut root = Root::over(&ctx, opts, dir.clone(), State::Open(Box::new(app)));
        eframe::App::on_exit(&mut root, None);
        assert!(root.resting().is_none());
        drop(root);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn time_asleep_counts_for_locking() {
        let min = |m: u64| Duration::from_secs(m * 60);
        assert!(!is_due(min(10), min(9), min(9), false));
        assert!(is_due(min(10), min(10), min(10), false));
        assert!(is_due(min(10), min(1), min(600), false), "slept");
        // A film goes on for hours without a touch, but not while the lid is closed.
        assert!(!is_due(min(10), min(120), min(120), true));
        assert!(is_due(min(10), min(0), min(600), true));

        let t = Since::now();
        assert!(t.passed() < min(1));
        let slept = t.after_sleeping(3600.0);
        assert!(slept.passed() >= min(59) && slept.awake() < min(1));
        // The clock was set back.
        assert!(t.after_sleeping(-3600.0).passed() < min(1));
    }

    #[test]
    fn a_password_is_only_taken_when_it_was_typed_twice_and_is_long_enough() {
        let form = |old: &str, new: &str, again: &str| {
            let mut f = PassForm::default();
            f.old = old.into();
            f.new = new.into();
            f.again = again.into();
            f
        };
        let ok = |what, f: PassForm| f.look_over(what).0;
        let (good, short) = ("x".repeat(LEAST), "x".repeat(LEAST - 1));
        assert!(ok(PassDo::Set, form("", &good, &good)));
        assert!(!ok(PassDo::Set, form("", &short, &short)));
        assert!(!ok(PassDo::Set, form("", &good, "")));
        // Letters count, not the bytes they take.
        assert!(!ok(
            PassDo::Set,
            form("", &"é".repeat(LEAST - 1), &"é".repeat(LEAST - 1))
        ));
        // Changing and removing need the old one too.
        assert!(!ok(PassDo::Change, form("", &good, &good)));
        assert!(ok(PassDo::Change, form("old", &good, &good)));
        assert!(!ok(PassDo::Remove, form("", "", "")));
        assert!(ok(PassDo::Remove, form("old", "", "")));
    }

    #[test]
    fn nothing_is_said_about_a_password_before_it_is_typed() {
        let mut f = PassForm::default();
        assert_eq!(f.look_over(PassDo::Set), (false, String::new()));
        f.new = "x".repeat(LEAST);
        assert_eq!(
            f.look_over(PassDo::Set).1,
            "",
            "the second field is still empty"
        );
        f.again = "y".into();
        assert!(f.look_over(PassDo::Set).1.contains("match"));
        f.error = "The current password isn't right".into();
        assert_eq!(f.look_over(PassDo::Change).1, f.error);
    }

    #[test]
    fn guessing_gets_slower() {
        assert!(pause_after(4).is_zero());
        assert_eq!(pause_after(5).as_secs(), 2);
        assert_eq!(pause_after(8).as_secs(), 16);
        assert_eq!(pause_after(500).as_secs(), 64);
    }
}
