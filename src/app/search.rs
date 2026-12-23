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

impl App {
    pub(super) fn search_box(&mut self, ui: &mut Ui, area: Rect) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        let id = Id::unique("search-field");
        let field = Rect::from_min_max(area.min, area.max - vec2(64.0, 0.0));
        let button = Rect::from_min_max(pos2(field.right(), area.top()), area.max);
        let focused = ctx.memory(|m| m.has_focus(id));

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
        let line = if focused { pal.link } else { pal.field_line };
        ui.painter().rect(
            field,
            left,
            pal.field,
            Stroke::new(1.0, line),
            egui::StrokeKind::Inside,
        );
        let r = hit(ui, button, "search-go").on_hover_text("Search");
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
        let mut submit = r.clicked().then(|| self.search.query.clone());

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

        // Ask the server for suggestions, one question at a time.
        if let Some(result) = self.search.suggesting.as_ref().and_then(|s| s.take()) {
            self.search.suggesting = None;
            self.search.suggestions = result.unwrap_or_default();
        }
        let q = self.search.query.trim().to_string();
        if !self.store.data.settings.search_suggestions {
            self.search.suggestions.clear();
            self.search.suggesting = None;
            self.search.asked = q.clone();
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
                let q = q.clone();
                self.search.suggesting = Some(Fetch::run(&ctx, move || api.suggestions(&q)));
            }
        }

        let own: Vec<String> = self
            .store
            .data
            .searches
            .iter()
            .filter(|s| s.to_lowercase().starts_with(&q.to_lowercase()) && **s != q)
            .take(if q.is_empty() { 10 } else { 3 })
            .cloned()
            .collect();
        let mut rows: Vec<(String, bool)> = own.into_iter().map(|s| (s, true)).collect();
        if !q.is_empty() {
            for s in &self.search.suggestions {
                if rows.len() < 12 && !rows.iter().any(|r| &r.0 == s) {
                    rows.push((s.clone(), false));
                }
            }
        }
        if down && !rows.is_empty() {
            self.search.picked = Some(self.search.picked.map_or(0, |p| (p + 1) % rows.len()));
        }
        if up && !rows.is_empty() {
            self.search.picked = Some(
                self.search
                    .picked
                    .map_or(rows.len() - 1, |p| (p + rows.len() - 1) % rows.len()),
            );
        }
        if out.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter)) {
            submit = Some(match self.search.picked.and_then(|p| rows.get(p)) {
                Some(r) => r.0.clone(),
                None => self.search.query.clone(),
            });
        }
        let mut remove_search: Option<String> = None;
        if self.search.open && !rows.is_empty() {
            let pop = Rect::from_min_size(
                field.left_bottom() + vec2(0.0, 4.0),
                vec2(field.width(), rows.len() as f32 * 36.0 + 24.0),
            );
            egui::Area::new(Id::unique("suggestions"))
                .order(Order::Foreground)
                .fixed_pos(pop.min)
                .show(&ctx, |ui| {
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
                    ui.painter().rect_filled(pop, round(12.0), pal.menu);
                    for (i, (s, past)) in rows.iter().enumerate() {
                        let r = Rect::from_min_size(
                            pop.min + vec2(0.0, 12.0 + 36.0 * i as f32),
                            vec2(pop.width(), 36.0),
                        );
                        let row_hovered = ui.rect_contains_pointer(r);
                        let click_r = if *past {
                            Rect::from_min_max(r.min, pos2(r.right() - 40.0, r.max.y))
                        } else {
                            r
                        };
                        let resp = hit(ui, click_r, ("sug", i));
                        if row_hovered || resp.hovered() || self.search.picked == Some(i) {
                            ui.painter().rect_filled(r, 0, pal.fill_hover);
                        }
                        icon(
                            ui.painter(),
                            pos2(r.left() + 26.0, r.center().y),
                            if *past { ICON_HISTORY } else { ICON_SEARCH },
                            20.0,
                            pal.text,
                        );
                        text(
                            ui.painter(),
                            pos2(r.left() + 50.0, r.center().y - 11.0),
                            s,
                            spec(
                                medium(15.0),
                                pal.text,
                                r.width() - if *past { 94.0 } else { 60.0 },
                                1,
                                22.0,
                            ),
                        );
                        if *past && (row_hovered || self.search.picked == Some(i)) {
                            let xr = Rect::from_center_size(
                                pos2(r.right() - 22.0, r.center().y),
                                Vec2::splat(26.0),
                            );
                            let xresp = hit(ui, xr, ("sug-del", i))
                                .on_hover_text("Remove from search history");
                            {
                                let t = motion::hover(ui, xresp.id, xresp.hovered());
                                ui.painter().circle_filled(
                                    xr.center(),
                                    13.0,
                                    pal.fill.gamma_multiply(t),
                                );
                            }
                            icon(
                                ui.painter(),
                                xr.center(),
                                ICON_CLOSE,
                                16.0,
                                if xresp.hovered() { pal.text } else { pal.sub },
                            );
                            if xresp.clicked() {
                                remove_search = Some(s.clone());
                            }
                        }
                        if resp.clicked() {
                            submit = Some(s.clone());
                        }
                    }
                });
            let outside = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !pop.contains(p) && !area.contains(p))
            });
            if outside || ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.search.open = false;
            }
        }
        if let Some(q) = remove_search {
            self.store.remove_search(&q);
            self.search.picked = None;
            self.search.open = true;
            out.request_focus();
        }
        if let Some(q) = submit {
            let q = q.trim().to_string();
            self.search.open = false;
            self.search.picked = None;
            ctx.memory_mut(|m| m.surrender_focus(id));
            if parse_link(&q).is_some() {
                self.search.query.clear();
                self.acts.push(link_act(&q));
            } else if !q.is_empty() {
                self.store.searched(&q);
                self.acts.push(Act::Go(Route::Search(q)));
            }
        }
    }
}
