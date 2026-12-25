//! The search box and its suggestions.

use super::App;
use crate::api::*;
use crate::motion;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Id, Key, Order, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};
use egui_material_icons::icons::*;

/// A line below the search box. A `past` one was searched for before and can be taken away.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    words: String,
    past: bool,
}

/// What was pressed in the list below the search box.
enum Pressed {
    Search(String),
    Forget(String),
}

impl App {
    pub(super) fn search_box(&mut self, ui: &mut Ui, area: Rect) {
        let ctx = ui.ctx().clone();
        let id = Id::unique(("search-field", self.window));
        let field = Rect::from_min_max(area.min, area.max - vec2(64.0, 0.0));
        let button = Rect::from_min_max(pos2(field.right(), area.top()), area.max);
        let focused = ctx.memory(|m| m.has_focus(id));
        let mut submit = self
            .search_frame(ui, field, button, focused)
            .then(|| self.search.query.clone());

        let (up, down) = if self.search.open && focused {
            ctx.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::NONE, Key::ArrowUp),
                    i.consume_key(egui::Modifiers::NONE, Key::ArrowDown),
                )
            })
        } else {
            (false, false)
        };
        let out = self.search_field(ui, id, field);
        self.want_suggestions(&ctx, focused);

        let rows = rows(
            self.search.query.trim(),
            &self.store.data.searches,
            &self.search.suggestions,
        );
        if down {
            self.search.picked = below(self.search.picked, rows.len());
        }
        if up {
            self.search.picked = above(self.search.picked, rows.len());
        }
        if out.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter)) {
            submit = Some(match self.search.picked.and_then(|p| rows.get(p)) {
                Some(r) => r.words.clone(),
                None => self.search.query.clone(),
            });
        }
        if self.search.open && !rows.is_empty() {
            let pop = Rect::from_min_size(
                field.left_bottom() + vec2(0.0, 4.0),
                vec2(field.width(), rows.len() as f32 * 36.0 + 24.0),
            );
            let pressed = self.suggestions(&ctx, pop, &rows);
            let outside = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !pop.contains(p) && !area.contains(p))
            });
            if outside || ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.search.open = false;
            }
            match pressed {
                Some(Pressed::Search(words)) => submit = Some(words),
                Some(Pressed::Forget(words)) => {
                    self.store.remove_search(&words);
                    self.search.picked = None;
                    self.search.open = true;
                    out.request_focus();
                }
                None => {}
            }
        }
        if let Some(words) = submit {
            self.search.open = false;
            self.search.picked = None;
            ctx.memory_mut(|m| m.surrender_focus(id));
            self.search_for(words.trim());
        }
    }

    /// Goes to what was typed: a page of results, or what a link leads to.
    fn search_for(&mut self, words: &str) {
        if parse_link(words).is_some() {
            self.search.query.clear();
            self.acts.push(link_act(words));
        } else if !words.is_empty() {
            self.store.searched(words);
            self.acts.push(Act::Go(Route::Search(words.into())));
        }
    }

    /// The edges of the field, and the button beside it. True when that was pressed.
    fn search_frame(&self, ui: &Ui, field: Rect, button: Rect, focused: bool) -> bool {
        let pal = self.pal;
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
        let line = if focused { pal.text } else { pal.field_line };
        ui.painter().rect(
            field,
            left,
            pal.field,
            Stroke::new(1.0, line),
            egui::StrokeKind::Inside,
        );
        let r = hit(ui, button, "search-go")
            .button("Search")
            .on_hover_text("Search");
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
        r.clicked()
    }

    /// The text in the box, and the cross that empties it.
    fn search_field(&mut self, ui: &mut Ui, id: Id, field: Rect) -> egui::Response {
        let pal = self.pal;
        let has_text = !self.search.query.is_empty();
        let inner = Rect::from_min_max(
            field.min + vec2(16.0, 8.0),
            field.max - vec2(if has_text { 44.0 } else { 8.0 }, 8.0),
        );
        let mut c = ui.new_child(UiBuilder::new().max_rect(inner).id_salt("search-ui"));
        let out = c.put(
            inner,
            egui::TextEdit::singleline(&mut self.search.query)
                .id(id)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .font(regular(16.0))
                .text_color(pal.text)
                .hint_text(egui::RichText::new("Search").color(pal.sub))
                .desired_width(inner.width())
                .align(Align2::LEFT_CENTER),
        );
        name_field(&out, "Search");
        if self.search.focus {
            self.search.focus = false;
            out.request_focus();
        }
        if has_text {
            let at = pos2(field.right() - 24.0, field.center().y);
            if icon_button(ui, at, ICON_CLOSE, &pal, "Clear").clicked() {
                self.search.query.clear();
                out.request_focus();
            }
        }
        if out.gained_focus() {
            self.search.open = true;
        }
        if out.changed() {
            self.search.open = true;
            self.search.picked = None;
        }
        out
    }

    /// Asks the server for suggestions, one question at a time.
    fn want_suggestions(&mut self, ctx: &egui::Context, focused: bool) {
        if let Some(result) = self.search.suggesting.as_ref().and_then(|s| s.take()) {
            self.search.suggesting = None;
            self.search.suggestions = result.unwrap_or_default();
        }
        let q = self.search.query.trim().to_string();
        if !self.store.data.settings.search_suggestions {
            self.search.suggestions.clear();
            self.search.suggesting = None;
            self.search.asked = q;
        } else if self.search.open
            && focused
            && self.search.suggesting.is_none()
            && q != self.search.asked
        {
            self.search.asked = q.clone();
            if q.is_empty() || !self.up() {
                self.search.suggestions.clear();
            } else {
                let api = self.api.clone();
                self.search.suggesting = Some(Fetch::run(ctx, move || api.suggestions(&q)));
            }
        }
    }

    /// The list below the box, over the page.
    fn suggestions(&self, ctx: &egui::Context, pop: Rect, rows: &[Row]) -> Option<Pressed> {
        egui::Area::new(Id::unique("suggestions"))
            .order(Order::Foreground)
            .fixed_pos(pop.min)
            .show(ctx, |ui| {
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
                ui.painter().rect_filled(pop, round(12.0), self.pal.menu);
                let mut pressed = None;
                for (i, row) in rows.iter().enumerate() {
                    let r = Rect::from_min_size(
                        pop.min + vec2(0.0, 12.0 + 36.0 * i as f32),
                        vec2(pop.width(), 36.0),
                    );
                    let picked = self.search.picked == Some(i);
                    pressed = suggestion(ui, r, i, row, picked, &self.pal).or(pressed);
                }
                pressed
            })
            .inner
    }
}

fn suggestion(ui: &Ui, r: Rect, i: usize, row: &Row, picked: bool, pal: &Pal) -> Option<Pressed> {
    let over = ui.rect_contains_pointer(r);
    let click_r = if row.past {
        r.with_max_x(r.right() - 40.0)
    } else {
        r
    };
    let resp = hit(ui, click_r, ("sug", i)).button(&row.words);
    if over || resp.hovered() || picked {
        ui.painter().rect_filled(r, 0, pal.fill_hover);
    }
    icon(
        ui.painter(),
        pos2(r.left() + 26.0, r.center().y),
        if row.past { ICON_HISTORY } else { ICON_SEARCH },
        20.0,
        pal.text,
    );
    let room = r.width() - if row.past { 94.0 } else { 60.0 };
    text(
        ui.painter(),
        pos2(r.left() + 50.0, r.center().y - 11.0),
        &row.words,
        spec(medium(15.0), pal.text, room, 1, 22.0),
    );
    let mut pressed = None;
    if row.past && (over || picked) {
        let at = pos2(r.right() - 22.0, r.center().y);
        let cross = hit(
            ui,
            Rect::from_center_size(at, Vec2::splat(26.0)),
            ("sug-del", i),
        )
        .button("Remove from search history")
        .on_hover_text("Remove from search history");
        let t = motion::hover(ui, cross.id, cross.hovered());
        ui.painter()
            .circle_filled(at, 13.0, pal.fill.gamma_multiply(t));
        let ink = if cross.hovered() { pal.text } else { pal.sub };
        icon(ui.painter(), at, ICON_CLOSE, 16.0, ink);
        if cross.clicked() {
            pressed = Some(Pressed::Forget(row.words.clone()));
        }
    }
    if resp.clicked() {
        pressed = Some(Pressed::Search(row.words.clone()));
    }
    pressed
}

/// What is offered for what was typed: past searches that begin like it, then what the server
/// suggests, each only once.
fn rows(typed: &str, past: &[String], suggested: &[String]) -> Vec<Row> {
    let begins = typed.to_lowercase();
    let mut out: Vec<Row> = past
        .iter()
        .filter(|s| s.to_lowercase().starts_with(&begins) && *s != typed)
        .take(if typed.is_empty() { 10 } else { 3 })
        .map(|s| Row {
            words: s.clone(),
            past: true,
        })
        .collect();
    if typed.is_empty() {
        return out;
    }
    for s in suggested {
        if out.len() < 12 && !out.iter().any(|r| r.words == *s) {
            out.push(Row {
                words: s.clone(),
                past: false,
            });
        }
    }
    out
}

/// The line the down arrow goes to: the first, and after the last one the first again.
fn below(picked: Option<usize>, count: usize) -> Option<usize> {
    if count == 0 {
        return picked;
    }
    Some(picked.map_or(0, |p| (p + 1) % count))
}

/// The line the up arrow goes to: the last, and before the first one the last again.
fn above(picked: Option<usize>, count: usize) -> Option<usize> {
    if count == 0 {
        return picked;
    }
    Some(picked.map_or(count - 1, |p| (p + count - 1) % count))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    fn shown(rows: &[Row]) -> Vec<(&str, bool)> {
        rows.iter().map(|r| (r.words.as_str(), r.past)).collect()
    }

    #[test]
    fn past_searches_come_before_suggestions_and_nothing_twice() {
        let past = list(&["Cats", "dogs", "cat videos", "cat", "cat food", "cat toys"]);
        let new = list(&["cat", "cat videos", "cat naps", "cat naps"]);
        assert_eq!(
            shown(&rows("cat", &past, &new)),
            [
                ("Cats", true),
                ("cat videos", true),
                ("cat food", true),
                ("cat", false),
                ("cat naps", false)
            ]
        );
    }

    #[test]
    fn an_empty_box_offers_only_past_searches() {
        let past: Vec<String> = (0..20).map(|i| format!("search {i}")).collect();
        let rows = rows("", &past, &list(&["left over from before"]));
        assert_eq!(rows.len(), 10);
        assert!(rows.iter().all(|r| r.past));
    }

    #[test]
    fn the_list_never_gets_longer_than_twelve() {
        let past = list(&["a1", "a2", "a3", "a4"]);
        let new: Vec<String> = (0..50).map(|i| format!("a new {i}")).collect();
        assert_eq!(rows("a", &past, &new).len(), 12);
    }

    #[test]
    fn the_arrows_go_round_in_the_list() {
        assert_eq!(below(None, 3), Some(0));
        assert_eq!(below(Some(2), 3), Some(0));
        assert_eq!(above(None, 3), Some(2));
        assert_eq!(above(Some(0), 3), Some(2));
        // The list got shorter meanwhile, or is empty.
        assert!(below(Some(9), 3).is_some_and(|p| p < 3));
        assert!(above(Some(9), 3).is_some_and(|p| p < 3));
        assert_eq!((below(Some(1), 0), above(None, 0)), (Some(1), None));
    }
}
