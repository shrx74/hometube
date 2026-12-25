//! Small movements: things fade and slide in instead of popping up.

use eframe::egui::{self, Color32, Context, Id, Painter, Pos2, Ui};
use std::sync::atomic::{AtomicBool, Ordering};

/// Set when the person asked for less motion; everything then jumps straight to its end.
static STILL: AtomicBool = AtomicBool::new(false);

pub fn set_still(on: bool) {
    STILL.store(on, Ordering::Relaxed);
}

pub fn still() -> bool {
    STILL.load(Ordering::Relaxed)
}

/// Fast at first, gentle at the end.
pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// The same thing in another window moves by itself: egui remembers by name for all of them.
fn here(ctx: &Context, id: Id, what: &str) -> Id {
    id.with((what, ctx.viewport_id()))
}

/// From 0 to 1 since something came on screen. Call it every frame the thing is shown: a frame
/// without a call means it was gone, and the next call starts over.
pub fn appear(ctx: &Context, id: Id, seconds: f32) -> f32 {
    if still() {
        return 1.0;
    }
    let frame = ctx.cumulative_frame_nr();
    let now = ctx.input(|i| i.time);
    let id = here(ctx, id, "appear");
    let start = ctx.data_mut(|d| {
        let (seen, start) = d.get_temp::<(u64, f64)>(id).unwrap_or((0, now));
        let start = if seen + 1 >= frame && seen > 0 {
            start
        } else {
            now
        };
        d.insert_temp(id, (frame, start));
        start
    });
    let t = ((now - start) as f32 / seconds.max(0.01)).clamp(0.0, 1.0);
    if t < 1.0 {
        ctx.request_repaint();
    }
    ease(t)
}

/// 0 at rest, 1 while pointed at, and a short fade between the two.
pub fn hover(ui: &Ui, id: Id, over: bool) -> f32 {
    let secs = if still() { 0.0 } else { 0.1 };
    ui.ctx()
        .animate_bool_with_time(here(ui.ctx(), id, "hover"), over, secs)
}

/// Glides towards `target`; the first time it is there at once.
pub fn glide(ctx: &Context, id: Id, target: f32) -> f32 {
    let secs = if still() { 0.0 } else { 0.16 };
    ctx.animate_value_with_time(here(ctx, id, "glide"), target, secs)
}

/// Something is held in place `at`; let go, it glides on from there.
pub fn hold(ctx: &Context, id: Id, at: f32) {
    ctx.animate_value_with_time(here(ctx, id, "glide"), at, 0.0);
}

/// Lets a window or menu grow the last bit into place; `t` is how far it is, from `appear`.
pub fn grow_in(ctx: &Context, shown: &egui::Response, from: Pos2, t: f32) {
    let size = 0.95 + 0.05 * t;
    let move_by = from.to_vec2() * (1.0 - size);
    ctx.set_transform_layer(shown.layer_id, egui::emath::TSTransform::new(move_by, size));
}

/// An icon turned by `turns` of a full circle.
pub fn turned_icon(
    p: &Painter,
    center: Pos2,
    ic: egui_material_icons::MaterialIcon,
    size: f32,
    turns: f32,
    color: Color32,
) {
    let g = p.layout_no_wrap(
        ic.codepoint.to_string(),
        crate::theme::icon_font(ic, size),
        color,
    );
    // Turn about the glyph's middle, then put that middle on `center`.
    let half = g.size() / 2.0;
    let rot = egui::emath::Rot2::from_angle(turns * std::f32::consts::TAU);
    let mut shape = egui::epaint::TextShape::new(center - rot * half, g, color);
    shape.angle = turns * std::f32::consts::TAU;
    p.add(shape);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_starts_and_ends_where_it_should() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert!(ease(0.5) > 0.5);
        assert_eq!(ease(7.0), 1.0);
    }

    /// Two windows can show the same thing, and egui counts the frames of each by itself.
    #[test]
    fn what_appears_in_two_windows_comes_to_rest_in_both() {
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        let first = egui::ViewportId::ROOT;
        let second = egui::ViewportId::from_hash_of("second");
        let draw = |window, time| {
            let input = egui::RawInput {
                viewport_id: window,
                viewports: [(window, Default::default())].into_iter().collect(),
                time: Some(time),
                ..Default::default()
            };
            let mut t = (0.0, 0.0);
            let mut out = ctx.run_ui(input, |ui| {
                if window == first {
                    let ctx = ui.ctx();
                    ctx.show_viewport_deferred(second, Default::default(), |_, _| {});
                }
                let id = Id::unique("page");
                let goal = if window == first { 1.0 } else { 0.0 };
                t = (appear(ui.ctx(), id, 0.2), glide(ui.ctx(), id, goal));
            });
            out.textures_delta.clear();
            t
        };
        for i in 0..5 {
            draw(first, i as f64 * 0.02);
        }
        for i in 5..30 {
            draw(first, i as f64 * 0.02);
            draw(second, i as f64 * 0.02);
        }
        assert_eq!(draw(first, 0.6), (1.0, 1.0));
        assert_eq!(draw(second, 0.6), (1.0, 0.0));
    }
}
