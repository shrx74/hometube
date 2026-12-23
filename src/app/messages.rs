//! Short messages over the page.

use super::App;
use crate::motion;
use crate::scroll::SwipeDir;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Order, Rect, Sense, Stroke, Vec2};
use egui_material_icons::icons::*;
use std::time::Duration;

impl App {
    pub(super) fn show_swipe(&self, ctx: &egui::Context, all: Rect) {
        let Some((dir, progress, ready)) = self.moves.swipe.indicator() else {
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

    pub(super) fn show_toast(&mut self, ctx: &egui::Context, view: Rect) {
        let now = self.clock();
        let Some((msg, at)) = &mut self.said.toast else {
            return;
        };
        if *at < 0.0 {
            *at = now;
        }
        let age = now - *at;
        let stay = seconds_shown(msg, self.said.undo.is_some());
        if age > stay {
            self.said.toast = None;
            self.said.undo = None;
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
        let more = if self.said.undo.is_some() { 72.0 } else { 0.0 };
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
        if self.said.undo.is_none() {
            return;
        }
        let b = Rect::from_center_size(pos2(r.right() - 42.0, r.center().y), vec2(60.0, 34.0));
        let pressed = egui::Area::new(Id::unique("toast-undo"))
            // Above the message itself.
            .order(Order::Debug)
            .fixed_pos(b.min)
            .show(ctx, |ui| {
                let (b, resp) = ui.allocate_exact_size(b.size(), Sense::click());
                let resp = resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .button("Undo");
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
            if let Some(r) = self.said.undo.take() {
                self.store.put_back(r);
            }
            self.said.toast = None;
        }
    }
}

/// Longer messages stay longer, and so do those with something to press.
fn seconds_shown(msg: &str, undo: bool) -> f64 {
    let reading = (msg.chars().count() as f64 / 28.0).min(4.0);
    2.6 + reading + if undo { 3.0 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_time_to_read_a_message_and_to_undo() {
        assert!(seconds_shown("Copied", false) < 3.0);
        let long = "word ".repeat(400);
        assert!(seconds_shown(&long, false) > seconds_shown("Copied", false));
        assert!(seconds_shown(&long, false) < 7.0, "but not for ever");
        assert!(seconds_shown("Removed", true) > 5.0);
    }
}
