//! For people who use the keyboard: a mark around what Tab has chosen, which stays on screen, and
//! which keys belong to it.

use eframe::egui::{
    self, Context, CornerRadius, Event, EventFilter, Id, Key, Modifiers, Order, Rect, Stroke,
    StrokeKind, Ui,
};

/// How close to the edge of a page something may be chosen before the page moves.
const ROOM: f32 = 60.0;

#[derive(Default)]
struct Keyboard {
    /// The last thing used was the keyboard, not the mouse.
    used: bool,
    chosen: Option<Id>,
    /// Chosen just now, so the page may have to move to it.
    fresh: bool,
}

/// Turns the mark on, for every page and every theme.
pub fn install(ctx: &Context) {
    // Only counts the first time.
    ctx.add_plugin(Keyboard::default());
}

/// What the keyboard has chosen, unless that is a text field: those show it themselves.
fn chosen(ctx: &Context) -> Option<Id> {
    ctx.memory(|m| m.focused())
        .filter(|_| !ctx.text_edit_focused())
}

/// The arrows walk through menus and dialogs. On a page they do what they always do there.
fn arrows_walk(ctx: &Context, id: Id) -> bool {
    egui::Popup::is_any_open(ctx)
        || ctx
            .read_response(id)
            .is_some_and(|r| r.layer_id.order != Order::Background)
}

/// The arrows that what is chosen wants for itself, such as a slider.
#[derive(Clone, Copy, PartialEq)]
pub enum Way {
    Sideways,
    UpAndDown,
}

fn arrows_of(ctx: &Context) -> Option<(Id, Way)> {
    ctx.data(|d| d.get_temp(Id::unique("arrows-of")))
}

/// How many steps the arrows ask for of something that has a value or a place, and has been
/// chosen. Right and down count up.
pub fn steps(ui: &Ui, r: &egui::Response, way: Way) -> i32 {
    if !r.has_focus() {
        return 0;
    }
    ui.data_mut(|d| d.insert_temp(Id::unique("arrows-of"), (r.id, way)));
    let (more, less) = match way {
        Way::Sideways => (Key::ArrowRight, Key::ArrowLeft),
        Way::UpAndDown => (Key::ArrowDown, Key::ArrowUp),
    };
    // Each press counts once: what is moved hands the keyboard to its next row, which is drawn a
    // moment later and would count it again.
    let mut steps = 0;
    ui.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Key {
                key, pressed: true, ..
            } if *key == more || *key == less => {
                steps += if *key == more { 1 } else { -1 };
                false
            }
            _ => true,
        });
    });
    steps
}

/// Whether this key is for what the keyboard has chosen, and no shortcut now.
pub fn takes(ctx: &Context, key: Key, m: Modifiers) -> bool {
    let Some(id) = chosen(ctx).filter(|_| m.is_none()) else {
        return false;
    };
    match key {
        Key::Enter | Key::Space => true,
        Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight => {
            let own = match key {
                Key::ArrowUp | Key::ArrowDown => Way::UpAndDown,
                _ => Way::Sideways,
            };
            arrows_of(ctx) == Some((id, own)) || arrows_walk(ctx, id)
        }
        _ => false,
    }
}

/// Whether the keyboard has chosen something in this place, which then shows what it otherwise only
/// shows when it is pointed at.
pub fn inside(ui: &Ui, place: Rect) -> bool {
    let ctx = ui.ctx();
    // As it was a moment ago: while Tab goes from one thing to the next, neither has it.
    let id = ctx.with_plugin(|k: &mut Keyboard| k.chosen.filter(|_| k.used));
    id.flatten()
        .and_then(|id| ctx.read_response(id))
        .is_some_and(|r| r.layer_id == ui.layer_id() && place.expand(1.0).contains_rect(r.rect))
}

/// Puts the cursor into the first field of a window when it opens, and only then: whoever leaves
/// the field again meant to.
pub fn begin_in(field: &egui::Response) {
    let now = field.ctx.cumulative_pass_nr();
    let last = field.ctx.data_mut(|d| {
        let seen = d.get_temp_mut_or(field.id.with("begun"), 0u64);
        std::mem::replace(seen, now)
    });
    if last + 1 < now {
        field.request_focus();
    }
}

/// Call inside a page that scrolls: moves it when what was just chosen is cut off or near its edge.
pub fn follow(ui: &Ui) {
    follow_along(ui, 1);
}

/// The same for a row that scrolls sideways.
pub fn follow_sideways(ui: &Ui) {
    follow_along(ui, 0);
}

fn follow_along(ui: &Ui, way: usize) {
    let ctx = ui.ctx();
    let id = ctx.with_plugin(|k: &mut Keyboard| k.chosen.filter(|_| k.fresh));
    let Some(r) = id.flatten().and_then(|id| ctx.read_response(id)) else {
        return;
    };
    let (view, page, near) = (ui.clip_rect(), ui.max_rect(), r.rect.expand(ROOM));
    // What is beside the page or in the bars around it is none of its business.
    let across = 1 - way;
    let beside =
        r.rect.min[across] < page.min[across] - 1.0 || r.rect.max[across] > page.max[across] + 1.0;
    let in_a_bar = !view.intersects(r.rect) && r.interact_rect.is_positive();
    let near_edge = near.min[way] < view.min[way] || near.max[way] > view.max[way];
    if r.layer_id == ui.layer_id() && !beside && !in_a_bar && near_edge {
        ui.scroll_to_rect(near, None);
    }
}

impl egui::Plugin for Keyboard {
    fn debug_name(&self) -> &'static str {
        "keyboard"
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let pointer = ctx.input(|i| {
            for e in &i.events {
                match e {
                    Event::Key { pressed: true, .. } => self.used = true,
                    Event::PointerButton { pressed: true, .. } => self.used = false,
                    _ => {}
                }
            }
            i.pointer.any_pressed()
        });
        let id = chosen(ctx);
        if let Some(id) = id.filter(|_| pointer) {
            // The mouse took over. Space would press a thing that nothing shows as chosen.
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        let now = ctx.memory(|m| m.focused());
        self.fresh = self.used && now.is_some() && now != self.chosen;
        self.chosen = now;
        if self.fresh {
            ctx.request_repaint();
        }
        let Some(id) = id.filter(|_| self.used) else {
            return;
        };
        let arrows = !arrows_walk(ctx, id);
        let own = arrows_of(ctx).filter(|a| a.0 == id).map(|a| a.1);
        ctx.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                EventFilter {
                    horizontal_arrows: arrows || own == Some(Way::Sideways),
                    vertical_arrows: arrows || own == Some(Way::UpAndDown),
                    ..Default::default()
                },
            );
        });
        let Some(r) = ctx.read_response(id) else {
            return;
        };
        if r.interact_rect.is_positive() {
            mark(ctx, r.layer_id, r.interact_rect);
        }
    }
}

/// Two lines, one in the colour of the letters and one in that of the page, so that it stands out
/// on both and on a video too.
fn mark(ctx: &Context, layer: egui::LayerId, around: Rect) {
    let at = around.expand(2.0).intersect(ctx.content_rect().shrink(3.0));
    let style = ctx.global_style();
    let (ink, back) = (style.visuals.text_color(), style.visuals.panel_fill);
    let corners = CornerRadius::same((at.height() / 2.0).min(10.0) as u8);
    let p = ctx.layer_painter(layer);
    for (wide, color) in [(6.0, back), (2.0, ink)] {
        let line = Stroke::new(wide, color);
        p.rect_stroke(at, corners, line, StrokeKind::Middle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast;
    use crate::theme::{self, Pal, THEMES};
    use crate::widgets::{hit, pill, Tone};
    use eframe::egui::{pos2, vec2, PointerButton, RawInput, Sense, Shape};

    const VIEW: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0, 400.0));

    fn press(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    /// Draws one picture after `events` and says around what the mark is, if there is one.
    fn frame(
        ctx: &Context,
        pal: &Pal,
        events: Vec<Event>,
        draw: impl FnMut(&mut Ui),
    ) -> Option<Rect> {
        let input = RawInput {
            screen_rect: Some(VIEW),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, draw);
        out.textures_delta.clear();
        out.shapes.iter().rev().find_map(|s| match &s.shape {
            Shape::Rect(r) if r.stroke == Stroke::new(2.0, pal.text) => Some(r.rect),
            _ => None,
        })
    }

    fn context(pal: &Pal) -> Context {
        let ctx = Context::default();
        theme::install_fonts(&ctx);
        theme::apply(&ctx, pal);
        ctx
    }

    #[test]
    fn every_theme_shows_what_tab_has_chosen() {
        for t in THEMES {
            let pal = Pal::for_theme(t.id, 0);
            assert!(contrast(pal.text, pal.bg) > 4.5, "{}", t.id);
            let ctx = context(&pal);
            let mut name = String::new();
            let mut spots = [Rect::NOTHING; 2];
            let mut go = |events| {
                frame(&ctx, &pal, events, |ui| {
                    spots[0] = pill(ui, pos2(20.0, 20.0), None, "Cancel", Tone::Plain, &pal).rect;
                    spots[1] = pill(ui, pos2(120.0, 20.0), None, "Delete", Tone::Danger, &pal).rect;
                    ui.add_space(100.0);
                    ui.text_edit_singleline(&mut name);
                })
            };
            assert_eq!(go(vec![]), None, "{}: nothing is chosen yet", t.id);
            let first = go(vec![press(Key::Tab)]).expect(t.id);
            let second = go(vec![press(Key::Tab)]).expect(t.id);
            // Text fields show it themselves.
            assert_eq!(go(vec![press(Key::Tab)]), None, "{}", t.id);
            assert!(first.contains_rect(spots[0]) && !first.intersects(spots[1]));
            assert!(second.contains_rect(spots[1]) && !second.intersects(spots[0]));
        }
    }

    #[test]
    fn the_mouse_takes_the_mark_away() {
        let pal = Pal::new(true);
        let ctx = context(&pal);
        let draw = |ui: &mut Ui| {
            pill(ui, pos2(20.0, 20.0), None, "Like", Tone::Soft, &pal);
        };
        frame(&ctx, &pal, vec![], draw);
        assert!(frame(&ctx, &pal, vec![press(Key::Tab)], draw).is_some());
        assert!(takes(&ctx, Key::Space, Modifiers::NONE));
        let at = pos2(40.0, 40.0);
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(&ctx, &pal, vec![Event::PointerMoved(at)], draw);
        assert_eq!(frame(&ctx, &pal, vec![button(true)], draw), None);
        assert_eq!(frame(&ctx, &pal, vec![button(false)], draw), None);
        // Space pauses the video again instead of pressing what was clicked.
        assert!(!takes(&ctx, Key::Space, Modifiers::NONE));
    }

    #[test]
    fn shortcuts_go_on_working_after_tab() {
        let pal = Pal::new(true);
        let ctx = context(&pal);
        let draw = |ui: &mut Ui| {
            hit(
                ui,
                Rect::from_min_size(pos2(20.0, 20.0), vec2(40.0, 40.0)),
                "a",
            );
            hit(
                ui,
                Rect::from_min_size(pos2(90.0, 20.0), vec2(40.0, 40.0)),
                "b",
            );
        };
        frame(&ctx, &pal, vec![], draw);
        let first = frame(&ctx, &pal, vec![press(Key::Tab)], draw);
        assert!(first.is_some());
        frame(&ctx, &pal, vec![], draw);
        for key in [Key::K, Key::F, Key::PageDown, Key::Escape, Key::ArrowRight] {
            assert!(!takes(&ctx, key, Modifiers::NONE), "{key:?}");
        }
        assert!(takes(&ctx, Key::Enter, Modifiers::NONE));
        assert!(!takes(&ctx, Key::Enter, Modifiers::ALT));
        // The arrows are shortcuts here, so they must not also move on to the next button.
        frame(&ctx, &pal, vec![press(Key::ArrowRight)], draw);
        assert_eq!(frame(&ctx, &pal, vec![], draw), first);
        frame(&ctx, &pal, vec![press(Key::Escape)], draw);
        assert!(!takes(&ctx, Key::Enter, Modifiers::NONE));
    }

    #[test]
    fn the_page_moves_to_what_was_chosen() {
        let pal = Pal::new(true);
        let ctx = context(&pal);
        let draw = |ui: &mut Ui| {
            hit(
                ui,
                Rect::from_min_size(pos2(5.0, 5.0), vec2(30.0, 30.0)),
                "bar",
            );
            let page = Rect::from_min_max(pos2(0.0, 50.0), VIEW.max);
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(page));
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(&mut c, |ui| {
                    follow(ui);
                    for _ in 0..40 {
                        let (r, _) = ui.allocate_exact_size(vec2(500.0, 90.0), Sense::click());
                        ui.painter().rect_filled(r, 0, pal.fill);
                    }
                });
        };
        frame(&ctx, &pal, vec![], draw);
        for n in 0..30 {
            frame(&ctx, &pal, vec![press(Key::Tab)], draw);
            // It glides there.
            let at = (0..60).fold(None, |_, _| frame(&ctx, &pal, vec![], draw));
            assert!(
                at.is_some_and(|r| r.height() > 30.0 && VIEW.contains_rect(r)),
                "{n}: {at:?}"
            );
            assert!(
                n == 0 || at.is_some_and(|r| r.height() > 90.0),
                "{n}: {at:?} is cut off"
            );
        }
    }
}
