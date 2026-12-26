//! The picture itself, what lies over it, and the small player in the corner.

use super::controls::play_sign;
use super::{Mode, Watch, FROM_YOUTUBE};
use crate::api::*;
use crate::app::App;
use crate::mpv::Status;
use crate::sponsor::highlight_time;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Ui,
    UiBuilder, Vec2,
};
use egui_material_icons::icons::*;

pub(super) const WHITE: Color32 = Color32::WHITE;

/// How long a skipped part can be brought back with one click.
const SKIP_NOTE_SECONDS: f64 = 5.0;

/// Room under the subtitles while nothing is in their way, in the engine's 720-line units.
pub(super) const SUB_MARGIN: i32 = 22;

/// Under the spinner of the first video: this takes longer once, and why.
fn helper_note(part: f32) -> String {
    let done = (part * 100.0) as u32;
    format!("Getting the video helper ready, only this once… {done}%")
}

impl App {
    /// "Sponsor skipped", with a way back. Returns whether it is there.
    fn skip_note(&mut self, ui: &mut Ui, rect: Rect, now: f64) -> bool {
        let sb_quiet = self.store.data.settings.sponsor_quiet;
        let Some(w) = &mut self.playing.watch else {
            return false;
        };
        let Some(all) = w.segments.ready() else {
            return false;
        };
        let dark = Pal::new(true);

        if !sb_quiet {
            if let Some((i, at)) = w.skipped {
                let left = SKIP_NOTE_SECONDS - (now - at);
                if let Some(seg) = all.get(i).filter(|_| left > 0.0 && !w.kept.contains(&i)) {
                    let from = seg.from;
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs_f64(left + 0.02));
                    let g = galley(
                        ui.painter(),
                        &format!("{} skipped", seg.label()),
                        &spec(medium(14.0), WHITE, 240.0, 1, 20.0),
                    );
                    let bw = pill_width(ui, false, "Undo");
                    let size = vec2(g.size().x + bw + 48.0, 48.0);
                    let r =
                        Rect::from_min_size(rect.right_bottom() - vec2(size.x + 16.0, 126.0), size);
                    ui.interact(r, ui.scope_id().with("skip-note"), Sense::click());
                    ui.painter()
                        .rect_filled(r, round(24.0), Color32::from_black_alpha(200));
                    ui.painter().circle_filled(
                        pos2(r.left() + 20.0, r.center().y),
                        5.0,
                        seg.color(),
                    );
                    ui.painter()
                        .galley(pos2(r.left() + 34.0, r.center().y - 10.0), g, WHITE);
                    let at = pos2(r.right() - bw - 6.0, r.center().y - 18.0);
                    if pill(ui, at, None, "Undo", Tone::Strong, &dark).clicked() {
                        w.kept.insert(i);
                        self.seek_to(from);
                    }
                    return true;
                }
            }
        }
        false
    }

    /// The way to the best part of the video, until it is reached. It comes and goes with the
    /// player's other buttons.
    fn highlight_button(&mut self, ui: &mut Ui, rect: Rect) {
        let s = &self.store.data.settings;
        if !(s.sponsor_block && s.highlights) {
            return;
        }
        let pos = self.status().pos;
        let marks = self.playing.watch.as_ref().and_then(|w| w.segments.ready());
        let Some(to) = marks
            .and_then(|m| highlight_time(m))
            .filter(|&t| t > pos + 2.0)
        else {
            return;
        };
        let label = format!("Jump to highlight ({})", clock(to));
        let at = pos2(
            rect.right() - pill_width(ui, true, &label) - 16.0,
            rect.bottom() - 120.0,
        );
        if pill(ui, at, Some(ICON_STAR), &label, Tone::Soft, &Pal::new(true)).clicked() {
            self.seek_to(to);
        }
    }

    pub fn player(&mut self, ui: &mut Ui, rect: Rect, mode: Mode) {
        let ctx = ui.ctx().clone();
        let now = self.clock();
        let s = self.status();
        self.take_picture(&ctx, rect, &s);
        let corners = round(match mode {
            Mode::Page | Mode::Mini | Mode::Short => 12.0,
            _ => 0.0,
        });
        ui.painter().rect_filled(rect, corners, Color32::BLACK);
        self.paint_picture(ui, rect, corners, &s, now);
        self.picture_clicks(ui, rect, mode, now);

        let Some(w) = &self.playing.watch else { return };
        if let Some(problem) = w.problem.clone() {
            self.player_problem(ui, rect, &problem);
            return;
        }
        let over = w.ended_at.is_some() && !w.stay;
        if !s.loaded || s.buffering {
            spinner(ui, rect.center(), 26.0, WHITE);
            if let Some(part) = self.downloads.helper_coming().filter(|_| !w.is_local) {
                let at = rect.center() + vec2(0.0, 52.0);
                let text = helper_note(part);
                ui.painter().text(
                    at,
                    Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(14.0),
                    WHITE,
                );
            }
        }
        self.paint_flash(ui, rect, now);
        if self.playing.held.is_some_and(|h| h.fast) && mode != Mode::Mini {
            paint_fast_note(ui, rect);
        }
        let mut place_taken = mode == Mode::Mini;
        if over && mode != Mode::Short {
            self.up_next_card(ui, rect, now, mode);
            place_taken = true;
        } else if mode != Mode::Mini {
            place_taken = self.skip_note(ui, rect, now);
        }

        let show = self.shows_controls(ui, rect, mode, &s, now);
        self.raise_subtitles(sub_margin(show, mode, rect.height()));
        let a = ctx.animate_bool(ui.scope_id().with("controls"), show);
        let mut c = ui.new_child(UiBuilder::new().max_rect(rect).id_salt("controls-ui"));
        c.set_clip_rect(rect.intersect(ui.clip_rect()));
        c.multiply_opacity(a);
        if mode == Mode::Mini {
            self.mini_controls(&mut c, rect, &s, a);
        } else if a > 0.01 {
            if !place_taken {
                self.highlight_button(&mut c, rect);
            }
            self.controls(&mut c, rect, &s, mode);
        }
        self.nerd_stats(ui, rect, mode, now);
    }

    /// The video, or its thumbnail until there is a picture and while only the sound plays.
    fn paint_picture(&mut self, ui: &Ui, rect: Rect, corners: CornerRadius, s: &Status, now: f64) {
        let Some(w) = &self.playing.watch else { return };
        if self.store.data.settings.audio_only {
            if let Some(t) = self.img.get(
                &thumb_url(&self.api.base(), &w.video.id),
                sharpness(ui, 720, 1280),
            ) {
                picture(ui, rect, &t, corners);
            }
            ui.painter()
                .rect_filled(rect, corners, Color32::from_black_alpha(150));
            paint_sound_only(ui, rect.center(), (!s.paused && s.loaded).then_some(now));
        } else if let Some((id, [w, h])) = self.playing.screen.gl_tex {
            picture_id(ui, rect, id, vec2(w as f32, h as f32), corners);
        } else if let Some(t) = &self.playing.screen.tex {
            picture(ui, rect, t, corners);
        } else if w.problem.is_none() {
            if let Some(t) = self.img.get(
                &thumb_url(&self.api.base(), &w.video.id),
                sharpness(ui, 720, 1280),
            ) {
                picture(ui, rect, &t, corners);
                ui.painter()
                    .rect_filled(rect, corners, Color32::from_black_alpha(90));
            }
        }
    }

    fn picture_clicks(&mut self, ui: &Ui, rect: Rect, mode: Mode, now: f64) {
        if self.playing.watch.is_none() {
            return;
        }
        let surface = ui
            .interact(rect, ui.scope_id().with("video"), Sense::click())
            .button("The video: play or pause");
        if surface.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
            self.playing.screen.moved = now;
        }
        // Like everywhere, the click that closes a menu does nothing else.
        let closes = mode != Mode::Mini && self.picture_menu(&surface);
        if closes {
            self.playing.screen.moved = now;
        }
        let Some(w) = &self.playing.watch else { return };
        if surface.clicked() && !closes {
            if self.playing.screen.menu.is_some() {
                self.playing.screen.menu = None;
            } else if mode == Mode::Mini {
                self.acts.push(Act::Go(Route::Watch(w.video.id.clone())));
            } else {
                self.toggle_pause();
            }
        }
        if surface.double_clicked() && !matches!(mode, Mode::Mini | Mode::Short) {
            self.toggle_fullscreen(ui.ctx());
        }
    }

    /// The sign that swells and fades in the middle after a press.
    fn paint_flash(&mut self, ui: &Ui, rect: Rect, now: f64) {
        let Some((ic, at)) = self.playing.screen.flash else {
            return;
        };
        let t = ((now - at) / 0.5) as f32;
        if t >= 1.0 {
            self.playing.screen.flash = None;
            return;
        }
        let a = 1.0 - t;
        ui.painter().circle_filled(
            rect.center(),
            30.0 + 14.0 * t,
            Color32::from_black_alpha((130.0 * a) as u8),
        );
        let white = Color32::from_white_alpha((255.0 * a) as u8);
        icon(ui.painter(), rect.center(), ic, 36.0, white);
        ui.ctx().request_repaint();
    }

    /// Whether the buttons show. Also sees to it that they go again, and in full screen the pointer
    /// with them.
    fn shows_controls(&self, ui: &Ui, rect: Rect, mode: Mode, s: &Status, now: f64) -> bool {
        let screen = &self.playing.screen;
        let inside = ui
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| rect.contains(p) && ui.clip_rect().contains(p));
        let resting = now - screen.moved;
        let show = self.opts.show_controls
            || s.paused
            || screen.menu.is_some()
            || screen.drag.is_some()
            || (inside && resting < 2.5);
        if inside && resting < 2.6 {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(300));
        }
        if mode == Mode::Full && !show && inside {
            ui.ctx().set_cursor_icon(CursorIcon::None);
        }
        show
    }

    fn raise_subtitles(&mut self, margin: i32) {
        if margin == self.playing.screen.sub_margin {
            return;
        }
        if let Some(e) = &self.playing.engine {
            e.set_sub_margin(margin);
            self.playing.screen.sub_margin = margin;
        }
    }

    fn player_problem(&mut self, ui: &mut Ui, rect: Rect, problem: &str) {
        let c = rect.center();
        icon(
            ui.painter(),
            c - vec2(0.0, 60.0),
            ICON_ERROR.outlined(),
            48.0,
            WHITE,
        );
        let g = galley(
            ui.painter(),
            problem,
            &spec(regular(16.0), WHITE, rect.width() * 0.8, 4, 24.0),
        );
        let size = g.size();
        ui.painter()
            .galley(pos2(c.x - size.x / 2.0, c.y - 24.0), g, WHITE);
        let dark = Pal::new(true);
        let bw = pill_width(ui, false, "Try again");
        let y = c.y - 8.0 + size.y;
        let mut x = c.x - bw / 2.0;
        if self.playing.watch.as_ref().is_some_and(Watch::asks) {
            let get = pill_width(ui, false, FROM_YOUTUBE);
            x -= (get + 12.0) / 2.0;
            if pill(
                ui,
                pos2(x + bw + 12.0, y),
                None,
                FROM_YOUTUBE,
                Tone::Soft,
                &dark,
            )
            .clicked()
            {
                let ctx = ui.ctx().clone();
                return self.agree_to_youtube(&ctx);
            }
        }
        if pill(ui, pos2(x, y), None, "Try again", Tone::Strong, &dark).clicked() {
            if let Some(w) = &self.playing.watch {
                let ctx = ui.ctx().clone();
                let (v, q, t) = (w.video.clone(), w.queue.clone(), w.queue_title.clone());
                let at = w.start;
                self.open_video(&ctx, v, q, t, Some(at));
            }
        }
    }

    fn mini_controls(&mut self, ui: &mut Ui, rect: Rect, s: &Status, a: f32) {
        let done = share_done(self.live_span(s).unwrap_or((0.0, s.dur, s.pos)));
        if a > 0.01 {
            ui.painter()
                .rect_filled(rect, round(12.0), Color32::from_black_alpha(120));
            let c = rect.center();
            let (play, playing) = play_sign(s);
            for (dx, ic, what, name) in [
                (-64.0, ICON_SKIP_PREVIOUS, 0, "Previous"),
                (0.0, play, 1, playing),
                (64.0, ICON_SKIP_NEXT, 2, "Next"),
            ] {
                let at = c + vec2(dx, 0.0);
                let r = hit(
                    ui,
                    Rect::from_center_size(at, Vec2::splat(48.0)),
                    ("mini", what),
                )
                .button(name);
                icon(
                    ui.painter(),
                    at,
                    ic,
                    if what == 1 { 40.0 } else { 28.0 },
                    WHITE,
                );
                if r.clicked() {
                    match what {
                        0 => self.play_previous(),
                        1 => self.toggle_pause(),
                        _ => self.play_next(),
                    }
                }
            }
            let x = pos2(rect.right() - 24.0, rect.top() + 24.0);
            let close = hit(ui, Rect::from_center_size(x, Vec2::splat(40.0)), "mini-x");
            if close.button("Close the video").clicked() {
                if self.playing.popout.is_some() {
                    self.acts.push(Act::PopOut);
                }
                self.close_video();
            }
            icon(ui.painter(), x, ICON_CLOSE, 24.0, WHITE);
            let e = pos2(rect.left() + 24.0, rect.top() + 24.0);
            if hit(
                ui,
                Rect::from_center_size(e, Vec2::splat(40.0)),
                "mini-open",
            )
            .button("Back to the video's page")
            .clicked()
            {
                if self.playing.popout.is_some() {
                    self.acts.push(Act::PopOut);
                } else if let Some(w) = &self.playing.watch {
                    self.acts.push(Act::Go(Route::Watch(w.video.id.clone())));
                }
            }
            icon(ui.painter(), e, ICON_OPEN_IN_FULL, 20.0, WHITE);
        }
        // The thin progress line shows even while the buttons are hidden.
        let mut p = ui.painter().clone();
        p.set_opacity(1.0);
        let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), rect.right_bottom());
        p.rect_filled(line, 0, Color32::from_white_alpha(60));
        let mut part = line;
        part.set_width(line.width() * done);
        p.rect_filled(part, 0, self.pal.red);
    }

    pub fn miniplayer(&mut self, ctx: &egui::Context, view: Rect) {
        let (rect, pic) = mini_place(view);
        let w = pic.width();
        self.moves.no_swipe_rects.push(rect);
        egui::Area::new(egui::Id::unique("miniplayer"))
            .order(egui::Order::Middle)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.set_clip_rect(rect.expand(24.0));
                ui.allocate_rect(rect, Sense::hover());
                let pal = self.pal;
                ui.painter().add(
                    egui::Shadow {
                        offset: [0, 4],
                        blur: 24,
                        spread: 0,
                        color: Color32::from_black_alpha(140),
                    }
                    .as_shape(rect, round(12.0)),
                );
                ui.painter().rect_filled(rect, round(12.0), pal.menu);
                self.player(ui, pic, Mode::Mini);
                let Some(watch) = &self.playing.watch else {
                    return;
                };
                let v = watch.video.clone();
                text(
                    ui.painter(),
                    pic.left_bottom() + vec2(16.0, 12.0),
                    &v.title,
                    spec(medium(16.0), pal.text, w - 32.0, 1, 22.0),
                );
                text(
                    ui.painter(),
                    pic.left_bottom() + vec2(16.0, 36.0),
                    &v.author,
                    spec(regular(14.0), pal.sub, w - 32.0, 1, 20.0),
                );
            });
    }
}

/// The small sign for sound without a picture, with bars that dance while it plays.
fn paint_sound_only(ui: &Ui, c: Pos2, playing_at: Option<f64>) {
    ui.painter()
        .circle_filled(c, 34.0, Color32::from_black_alpha(160));
    icon(ui.painter(), c, ICON_HEADPHONES, 34.0, WHITE);
    let Some(now) = playing_at else { return };
    for i in -3i32..=3 {
        let phase = now as f32 * 5.0 + i as f32 * 0.85;
        let high = 8.0 + (phase.sin() * 0.5 + 0.5) * 20.0;
        let at = pos2(c.x + i as f32 * 10.0, c.y + 52.0);
        let bar = Rect::from_center_size(at, vec2(5.0, high));
        ui.painter().rect_filled(bar, round(2.0), WHITE);
    }
    ui.ctx().request_repaint();
}

/// Says that the video goes faster. Small and out of the way, for as long as the key is down.
fn paint_fast_note(ui: &Ui, rect: Rect) {
    let note = Rect::from_center_size(rect.center_top() + vec2(0.0, 32.0), vec2(62.0, 28.0));
    ui.painter()
        .rect_filled(note, round(14.0), Color32::from_black_alpha(150));
    let mid = note.center();
    ui.painter().text(
        mid - vec2(9.0, 0.0),
        Align2::CENTER_CENTER,
        "2x",
        medium(13.0),
        WHITE,
    );
    let at = mid + vec2(12.0, 0.0);
    icon(ui.painter(), at, ICON_FAST_FORWARD, 17.0, WHITE);
}

/// Room under the subtitles. Like YouTube, they move up while the controls are showing, so the two
/// never overlap.
fn sub_margin(controls: bool, mode: Mode, high: f32) -> i32 {
    if !controls || matches!(mode, Mode::Mini | Mode::Short) || high <= 0.0 {
        return SUB_MARGIN;
    }
    let buttons = if mode == Mode::Full { 88.0 } else { 70.0 };
    SUB_MARGIN + (buttons / high * 720.0) as i32
}

/// How far through the video this place is, from 0 to 1.
fn share_done((from, to, pos): (f64, f64, f64)) -> f32 {
    if to > from {
        ((pos - from) / (to - from)) as f32
    } else {
        0.0
    }
}

/// Where the small player goes, and the picture in it. Below that is room for the title.
fn mini_place(view: Rect) -> (Rect, Rect) {
    let w = 400.0f32.min(view.width() * 0.45);
    let h = w * 9.0 / 16.0;
    let min = view.right_bottom() - vec2(w + 24.0, h + 72.0 + 16.0);
    (
        Rect::from_min_size(min, vec2(w, h + 72.0)),
        Rect::from_min_size(min, vec2(w, h)),
    )
}

pub(super) fn glass(ui: &Ui, rect: Rect, strong: bool) {
    ui.painter().rect_filled(
        rect,
        round(rect.height() / 2.0),
        Color32::from_black_alpha(if strong { 150 } else { 95 }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_to_the_highlight_comes_and_goes_with_the_controls() {
        use crate::app::robot::{Mood, Robot};
        // The invented video can't be played, and an answer about it would end in saying so.
        let mut r = Robot::new(Mood::Silent);
        r.go(Route::Watch("demo0000001".into()));
        r.until("the video is there", |r| r.app.playing.watch.is_some());
        let highlight = crate::sponsor::Segment {
            action: crate::sponsor::Action::Poi,
            kind: None,
            from: 42.0,
            to: 42.0,
            description: String::new(),
        };
        if let Some(w) = &mut r.app.playing.watch {
            w.segments = Load::Ready(vec![highlight]);
        }
        r.app.store.data.settings.sponsor_block = true;
        let offered = |r: &Robot| r.find("Jump to highlight (0:42)").is_some();
        r.app.opts.show_controls = true;
        r.frames(12);
        assert!(offered(&r));
        r.app.opts.show_controls = false;
        r.frames(40);
        assert!(!offered(&r), "it doesn't lie over the video all the time");
        r.app.opts.show_controls = true;
        r.frames(12);
        assert!(offered(&r));
        r.app.store.data.settings.highlights = false;
        r.frames(3);
        assert!(!offered(&r));
    }

    #[test]
    fn subtitles_make_room_for_the_buttons_and_only_for_them() {
        assert_eq!(sub_margin(false, Mode::Page, 540.0), 22);
        // 70 points of a picture 540 high are 93 of the engine's 720 lines.
        assert_eq!(sub_margin(true, Mode::Page, 540.0), 22 + 93);
        assert_eq!(sub_margin(true, Mode::Full, 720.0), 22 + 88);
        // Their buttons lie elsewhere.
        assert_eq!(sub_margin(true, Mode::Mini, 225.0), 22);
        assert_eq!(sub_margin(true, Mode::Short, 700.0), 22);
        // A window that is being made has no size yet.
        assert_eq!(sub_margin(true, Mode::Page, 0.0), 22);
    }

    #[test]
    fn the_thin_line_fits_the_place_in_the_video() {
        assert_eq!(share_done((0.0, 60.0, 15.0)), 0.25);
        // What is left of a livestream begins later than zero.
        assert_eq!(share_done((100.0, 200.0, 150.0)), 0.5);
        assert_eq!(share_done((0.0, 0.0, 0.0)), 0.0, "nothing has loaded");
    }

    #[test]
    fn the_small_player_stays_in_the_corner_of_any_window() {
        for size in [vec2(1440.0, 900.0), vec2(500.0, 400.0)] {
            let view = Rect::from_min_size(pos2(0.0, 40.0), size);
            let (all, pic) = mini_place(view);
            assert!(view.contains_rect(all) && all.contains_rect(pic), "{size}");
            assert_eq!(all.max, view.max - vec2(24.0, 16.0));
            assert!((pic.width() / pic.height() - 16.0 / 9.0).abs() < 0.01);
        }
        let wide = mini_place(Rect::from_min_size(Pos2::ZERO, vec2(2000.0, 900.0)));
        assert_eq!(wide.1.width(), 400.0);
    }
}
