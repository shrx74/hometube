//! The page for Shorts.

use super::player::WHITE;
use super::Mode;
use crate::api::*;
use crate::app::{cx, App};
use crate::motion;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Rect, Ui, UiBuilder, Vec2};
use egui_material_icons::icons::*;

impl App {
    pub fn shorts_page(&mut self, ui: &mut Ui) {
        let view = ui.max_rect();
        let ctx = ui.ctx().clone();
        let pal = self.pal;
        let entry = self.entry_mut();
        let list: Vec<Video> = entry
            .feed
            .as_ref()
            .map(|f| {
                f.items
                    .iter()
                    .filter_map(|i| match i {
                        Item::Video(v) => Some(v.clone()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(f) = &mut entry.feed {
            if entry.tab + 4 > list.len() && !f.finished() {
                f.more(&ctx);
            }
        }
        let at = entry.tab;
        let Some(v) = list.get(at).cloned() else {
            let (error, done) = entry
                .feed
                .as_ref()
                .map(|f| (f.error.clone(), f.finished()))
                .unwrap_or((None, false));
            let mut c = ui.new_child(
                UiBuilder::new().max_rect(view.shrink2(vec2(24.0, view.height() * 0.2))),
            );
            if error.is_some() || done {
                let body = error.unwrap_or_default();
                if notice(
                    &mut c,
                    &cx!(self),
                    ICON_BOLT.outlined(),
                    "No short videos right now",
                    &body,
                    Some("Try again"),
                ) {
                    self.acts.push(Act::Reload);
                }
            } else {
                spinner(ui, view.center(), 26.0, pal.sub);
            }
            return;
        };
        if self
            .playing
            .watch
            .as_ref()
            .is_none_or(|w| w.video.id != v.id)
        {
            self.open_video(&ctx, v.clone(), Vec::new(), String::new(), Some(0.0));
        }
        if self.status().ended {
            self.seek_to(0.0);
            if let Some(e) = &self.playing.engine {
                e.set_paused(false);
            }
        }

        let h = (view.height() - 40.0).max(300.0);
        let w = (h * 9.0 / 16.0).min(view.width() - 170.0);
        let rect = Rect::from_center_size(view.center() - vec2(20.0, 0.0), vec2(w, h));
        self.player(ui, rect, Mode::Short);

        // Who made it, over the picture.
        let shown = self
            .playing
            .watch
            .as_ref()
            .map(|w| w.video.clone())
            .unwrap_or(v.clone());
        let y = rect.bottom() - 150.0;
        {
            let cx = &mut cx!(self);
            let at = Rect::from_min_size(pos2(rect.left() + 16.0, y), Vec2::splat(32.0));
            let known = face_of(cx, &shown);
            face(ui, cx, at, &known, &shown.author);
            let nw = text(
                ui.painter(),
                pos2(at.right() + 8.0, y + 6.0),
                &shown.author,
                spec(medium(14.0), WHITE, w - 190.0, 1, 20.0),
            )
            .x;
            if hit(ui, at.expand2(vec2(nw, 0.0)), "short-by").clicked() {
                cx.acts
                    .push(Act::Go(Route::Channel(shown.author_id.clone())));
            }
            if !shown.author_id.is_empty() {
                subscribe_button(
                    ui,
                    cx,
                    pos2(at.right() + nw + 20.0, y - 2.0),
                    sub_of(&shown),
                );
            }
            text(
                ui.painter(),
                pos2(rect.left() + 16.0, y + 42.0),
                &shown.title,
                spec(regular(14.0), WHITE, w - 32.0, 2, 20.0),
            );
        }

        // The column of round buttons beside it.
        let bx = rect.right() + 40.0;
        let mut by = rect.bottom() - 28.0;
        let liked = self.store.is_liked(&shown.id);
        let likes = self
            .playing
            .watch
            .as_ref()
            .and_then(|w| w.details.ready())
            .map(|d| d.likes)
            .unwrap_or(0);
        let saved = self.store.is_saved_anywhere(&shown.id);
        let buttons = [
            (ICON_OPEN_IN_FULL, "Full page".to_string(), 0),
            (ICON_SHARE.outlined(), "Share".into(), 1),
            (
                if saved {
                    ICON_BOOKMARK
                } else {
                    ICON_BOOKMARK.outlined()
                },
                "Save".into(),
                2,
            ),
            (
                if liked {
                    ICON_THUMB_UP
                } else {
                    ICON_THUMB_UP.outlined()
                },
                if likes > 0 && !self.store.data.settings.hide_likes {
                    short(likes)
                } else {
                    "Like".into()
                },
                3,
            ),
        ];
        for (ic, label, what) in buttons {
            let c = pos2(bx, by - 20.0);
            let r = hit(
                ui,
                Rect::from_center_size(c, Vec2::splat(48.0)),
                ("short-btn", what),
            );
            ui.painter().circle_filled(
                c,
                24.0,
                mix(
                    pal.fill,
                    pal.fill_hover,
                    motion::hover(ui, r.id, r.hovered()),
                ),
            );
            icon(ui.painter(), c, ic, 24.0, pal.text);
            ui.painter().text(
                c + vec2(0.0, 36.0),
                Align2::CENTER_CENTER,
                label,
                regular(12.0),
                pal.text,
            );
            if what == 1 {
                crate::widgets::share_menu(&r, &shown.id, None, &pal, &mut self.acts);
            } else if what == 2 {
                crate::widgets::save_to_menu(&r, &mut cx!(self), &shown);
            } else if r.clicked() {
                self.acts.push(match what {
                    0 => Act::Go(Route::Watch(shown.id.clone())),
                    _ => Act::Like(shown.clone()),
                });
            }
            by -= 84.0;
        }

        // Next and previous, by button, wheel or arrow keys.
        let mut step = 0i32;
        let nx = view.right() - 44.0;
        for (dy, ic, by) in [
            (-34.0, ICON_ARROW_UPWARD, -1),
            (34.0, ICON_ARROW_DOWNWARD, 1),
        ] {
            let c = pos2(nx, view.center().y + dy);
            let ok = by > 0 && at + 1 < list.len() || by < 0 && at > 0;
            if !ok {
                continue;
            }
            let r = hit(
                ui,
                Rect::from_center_size(c, Vec2::splat(56.0)),
                ("short-step", by),
            );
            ui.painter().circle_filled(
                c,
                28.0,
                mix(
                    pal.fill,
                    pal.fill_hover,
                    motion::hover(ui, r.id, r.hovered()),
                ),
            );
            icon(ui.painter(), c, ic, 24.0, pal.text);
            if r.clicked() {
                step = by;
            }
        }
        let now = self.clock();
        let wheel = ui.input(|i| i.smooth_scroll_delta().y);
        // One flick is one short: the roll has to die down before the next one counts.
        if wheel.abs() < 1.0 {
            self.playing.flip_armed = true;
        } else if wheel.abs() > 3.0
            && self.playing.flip_armed
            && now - self.playing.last_flip > 0.35
        {
            self.playing.flip_armed = false;
            step = if wheel < 0.0 { 1 } else { -1 };
        }
        if !ctx.text_edit_focused() {
            for (key, by) in [(egui::Key::ArrowDown, 1), (egui::Key::ArrowUp, -1)] {
                let taken = crate::focus::takes(&ctx, key, egui::Modifiers::NONE);
                if !taken && ui.input(|i| i.key_pressed(key)) {
                    step = by;
                }
            }
        }
        if step != 0 {
            self.playing.last_flip = now;
            let to = at as i32 + step;
            if to >= 0 && (to as usize) < list.len() {
                self.entry_mut().tab = to as usize;
            }
        }
    }
}
