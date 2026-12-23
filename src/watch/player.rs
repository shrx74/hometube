//! The picture itself, what lies over it, and the small player in the corner.

use super::{Mode, Watch, FROM_YOUTUBE};
use crate::api::*;
use crate::app::App;
use crate::mpv::Status;
use crate::sponsor::highlight_time;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, Rect, Sense, Ui, UiBuilder, Vec2,
};
use egui_material_icons::icons::*;

pub(super) const WHITE: Color32 = Color32::WHITE;

impl App {
    /// "Sponsor skipped", with a way back, or "Jump to highlight" when a POI marker exists.
    fn skip_note(&mut self, ui: &mut Ui, rect: Rect, now: f64) {
        let pos = self.status().pos;
        let sb_on = self.store.data.settings.sponsor_block;
        let sb_quiet = self.store.data.settings.sponsor_quiet;
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let Some(all) = w.segments.ready() else {
            return;
        };
        let dark = Pal::new(true);

        if !sb_quiet {
            if let Some((i, at)) = w.skipped {
                let left = 5.0 - (now - at);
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
                    return;
                }
            }
        }

        // Show "Jump to highlight" pill before the POI timestamp when SponsorBlock has one.
        if sb_on {
            if let Some(poi) = highlight_time(all).filter(|&t| t > pos + 2.0) {
                let label = format!("Jump to highlight ({})", clock(poi));
                let bw = pill_width(ui, true, &label);
                let at = pos2(rect.right() - bw - 16.0, rect.bottom() - 120.0);
                if pill(ui, at, Some(ICON_STAR), &label, Tone::Soft, &dark).clicked() {
                    self.seek_to(poi);
                }
            }
        }
    }

    pub fn player(&mut self, ui: &mut Ui, rect: Rect, mode: Mode) {
        let ctx = ui.ctx().clone();
        let now = self.clock();
        let s = self.status();
        self.take_picture(&ctx, rect, &s);
        let radius = match mode {
            Mode::Page | Mode::Mini | Mode::Short => 12.0,
            _ => 0.0,
        };
        ui.painter()
            .rect_filled(rect, round(radius), Color32::BLACK);
        let Some(w) = &self.playing.watch else { return };
        let audio_only = self.store.data.settings.audio_only;
        if audio_only {
            let max_w = if ctx.pixels_per_point() > 1.25 {
                1280
            } else {
                720
            };
            if let Some(t) = self
                .img
                .get(&thumb_url(&self.api.base(), &w.video.id), max_w)
            {
                picture(ui, rect, &t, round(radius));
            }
            ui.painter()
                .rect_filled(rect, round(radius), Color32::from_black_alpha(150));
            // Subtle cover art / audio-only badge and animated bars.
            let c = rect.center();
            ui.painter()
                .circle_filled(c, 34.0, Color32::from_black_alpha(160));
            icon(ui.painter(), c, ICON_HEADPHONES, 34.0, WHITE);
            if !s.paused && s.loaded {
                let t = now as f32;
                for i in -3i32..=3 {
                    let phase = t * 5.0 + i as f32 * 0.85;
                    let bh = 8.0 + ((phase.sin() * 0.5 + 0.5) * 20.0);
                    let bx = c.x + i as f32 * 10.0;
                    let bar_r = Rect::from_center_size(pos2(bx, c.y + 52.0), vec2(5.0, bh));
                    ui.painter().rect_filled(bar_r, round(2.0), WHITE);
                }
                ctx.request_repaint();
            }
        } else if let Some((tex_id, [tw, th])) = self.playing.screen.gl_tex {
            picture_id(ui, rect, tex_id, vec2(tw as f32, th as f32), round(radius));
        } else if let Some(t) = &self.playing.screen.tex {
            picture(ui, rect, t, round(radius));
        } else if w.problem.is_none() {
            let max_w = if ctx.pixels_per_point() > 1.25 {
                1280
            } else {
                720
            };
            if let Some(t) = self
                .img
                .get(&thumb_url(&self.api.base(), &w.video.id), max_w)
            {
                picture(ui, rect, &t, round(radius));
                ui.painter()
                    .rect_filled(rect, round(radius), Color32::from_black_alpha(90));
            }
        }

        let surface = ui.interact(rect, ui.scope_id().with("video"), Sense::click());
        if surface.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
            self.playing.screen.moved = now;
        }
        if surface.clicked() {
            if self.playing.screen.menu.is_some() {
                self.playing.screen.menu = None;
            } else if mode == Mode::Mini {
                self.acts.push(Act::Go(Route::Watch(w.video.id.clone())));
            } else {
                self.toggle_pause();
            }
        }
        if surface.double_clicked() && !matches!(mode, Mode::Mini | Mode::Short) {
            self.toggle_fullscreen(&ctx);
        }

        if let Some(problem) = self.playing.watch.as_ref().and_then(|w| w.problem.clone()) {
            self.player_problem(ui, rect, &problem);
            return;
        }
        let Some(w) = &self.playing.watch else { return };
        let waiting = !s.loaded || s.buffering;
        if waiting {
            spinner(ui, rect.center(), 26.0, WHITE);
        }
        if let Some((ic, at)) = self.playing.screen.flash {
            let t = ((now - at) / 0.5) as f32;
            if t < 1.0 {
                let a = 1.0 - t;
                let r = 30.0 + 14.0 * t;
                ui.painter().circle_filled(
                    rect.center(),
                    r,
                    Color32::from_black_alpha((130.0 * a) as u8),
                );
                icon(
                    ui.painter(),
                    rect.center(),
                    ic,
                    36.0,
                    Color32::from_white_alpha((255.0 * a) as u8),
                );
                ctx.request_repaint();
            } else {
                self.playing.screen.flash = None;
            }
        }
        if self.playing.held.is_some_and(|h| h.fast) && mode != Mode::Mini {
            // Small and out of the way, for as long as the key is down.
            let note =
                Rect::from_center_size(rect.center_top() + vec2(0.0, 32.0), vec2(62.0, 28.0));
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
            icon(
                ui.painter(),
                mid + vec2(12.0, 0.0),
                ICON_FAST_FORWARD,
                17.0,
                WHITE,
            );
        }
        if w.ended_at.is_some() && !w.stay && mode != Mode::Short {
            self.up_next_card(ui, rect, now, mode);
        } else if mode != Mode::Mini {
            self.skip_note(ui, rect, now);
        }

        let inside = ui
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| rect.contains(p) && ui.clip_rect().contains(p));
        let show = self.opts.show_controls
            || s.paused
            || self.playing.screen.menu.is_some()
            || self.playing.screen.drag.is_some()
            || (inside && now - self.playing.screen.moved < 2.5);
        if inside && now - self.playing.screen.moved < 2.6 {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        if mode == Mode::Full && !show && inside {
            ctx.set_cursor_icon(CursorIcon::None);
        }
        // Like YouTube, subtitles move up while the controls are showing, so they never overlap.
        let margin = if show && !matches!(mode, Mode::Mini | Mode::Short) && rect.height() > 0.0 {
            22 + ((if mode == Mode::Full { 88.0 } else { 70.0 }) / rect.height() * 720.0) as i32
        } else {
            22
        };
        if margin != self.playing.screen.sub_margin {
            if let Some(e) = &self.playing.engine {
                e.set_sub_margin(margin);
                self.playing.screen.sub_margin = margin;
            }
        }
        let a = ctx.animate_bool(ui.scope_id().with("controls"), show);
        let mut c = ui.new_child(UiBuilder::new().max_rect(rect).id_salt("controls-ui"));
        c.set_clip_rect(rect.intersect(ui.clip_rect()));
        c.multiply_opacity(a);
        if mode == Mode::Mini {
            self.mini_controls(&mut c, rect, &s, a);
        } else if a > 0.01 {
            self.controls(&mut c, rect, &s, mode);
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
        let done = if let Some((lo, hi, pos)) = self.live_span(s) {
            ((pos - lo) / (hi - lo)) as f32
        } else if s.dur > 0.0 {
            (s.pos / s.dur) as f32
        } else {
            0.0
        };
        if a > 0.01 {
            ui.painter()
                .rect_filled(rect, round(12.0), Color32::from_black_alpha(120));
            let c = rect.center();
            let ic = if s.ended {
                ICON_REPLAY
            } else if s.paused {
                ICON_PLAY_ARROW
            } else {
                ICON_PAUSE
            };
            for (dx, ic, what) in [
                (-64.0, ICON_SKIP_PREVIOUS, 0),
                (0.0, ic, 1),
                (64.0, ICON_SKIP_NEXT, 2),
            ] {
                let at = c + vec2(dx, 0.0);
                let r = hit(
                    ui,
                    Rect::from_center_size(at, Vec2::splat(48.0)),
                    ("mini", what),
                );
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
            if hit(ui, Rect::from_center_size(x, Vec2::splat(40.0)), "mini-x").clicked() {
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
        let w = 400.0f32.min(view.width() * 0.45);
        let h = w * 9.0 / 16.0;
        let rect = Rect::from_min_size(
            view.right_bottom() - vec2(w + 24.0, h + 72.0 + 16.0),
            vec2(w, h + 72.0),
        );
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
                let pic = Rect::from_min_size(rect.min, vec2(w, h));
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

pub(super) fn glass(ui: &Ui, rect: Rect, strong: bool) {
    ui.painter().rect_filled(
        rect,
        round(rect.height() / 2.0),
        Color32::from_black_alpha(if strong { 150 } else { 95 }),
    );
}
