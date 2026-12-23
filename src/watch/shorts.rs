//! The page for Shorts.

use super::page::like_label;
use super::player::WHITE;
use super::Mode;
use crate::api::*;
use crate::app::{cx, App};
use crate::motion;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Rect, Response, Ui, UiBuilder, Vec2};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

impl App {
    pub fn shorts_page(&mut self, ui: &mut Ui) {
        let view = ui.max_rect();
        let ctx = ui.ctx().clone();
        let entry = self.entry_mut();
        let at = entry.tab;
        let count = entry.feed.as_ref().map_or(0, |f| shorts_in(f).count());
        if let Some(f) = &mut entry.feed {
            if at + 4 > count && !f.finished() {
                f.more(&ctx);
            }
        }
        let Some(v) = entry
            .feed
            .as_ref()
            .and_then(|f| shorts_in(f).nth(at))
            .cloned()
        else {
            self.instead_of_a_short(ui, view);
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

        let rect = picture_place(view);
        self.player(ui, rect, Mode::Short);
        let shown = self
            .playing
            .watch
            .as_ref()
            .map(|w| w.video.clone())
            .unwrap_or(v);
        self.short_maker(ui, rect, &shown);
        self.short_buttons(ui, rect, &shown);

        let step = self.short_step(ui, view, at, count);
        if step != 0 {
            self.playing.last_flip = self.clock();
            if let Some(to) = stepped(at, step, count) {
                self.entry_mut().tab = to;
            }
        }
    }

    /// Instead of a short: still loading, or why there is none.
    fn instead_of_a_short(&mut self, ui: &mut Ui, view: Rect) {
        let (error, done) = self
            .entry_mut()
            .feed
            .as_ref()
            .map(|f| (f.error.clone(), f.finished()))
            .unwrap_or((None, false));
        let mut c =
            ui.new_child(UiBuilder::new().max_rect(view.shrink2(vec2(24.0, view.height() * 0.2))));
        if error.is_none() && !done {
            spinner(ui, view.center(), 26.0, self.pal.sub);
            return;
        }
        let (ic, title, why) = match error {
            Some(e) => (ICON_ERROR, "Shorts didn't load", e),
            None => (
                ICON_BOLT,
                "No Shorts right now",
                "The channels you follow have no new ones. Look again later.".into(),
            ),
        };
        if notice(
            &mut c,
            &cx!(self),
            ic.outlined(),
            title,
            &why,
            Some("Try again"),
        ) {
            self.acts.push(Act::Reload);
        }
    }

    /// Who made it and what it is called, over the picture.
    fn short_maker(&mut self, ui: &Ui, rect: Rect, shown: &Video) {
        let y = rect.bottom() - 150.0;
        let cx = &mut cx!(self);
        let at = Rect::from_min_size(pos2(rect.left() + 16.0, y), Vec2::splat(32.0));
        let known = face_of(cx, shown);
        face(ui, cx, at, &known, &shown.author);
        // On a narrow picture the button has no room behind the name and goes above it.
        let beside = rect.width() >= NARROW;
        let room = rect.width() - if beside { 210.0 } else { 72.0 };
        let nw = text(
            ui.painter(),
            pos2(at.right() + 8.0, y + 6.0),
            &shown.author,
            spec(medium(14.0), WHITE, room, 1, 20.0),
        )
        .x;
        let by = hit(ui, at.expand2(vec2(nw, 0.0)), "short-by").link_to(&shown.author);
        if by.clicked() {
            cx.acts
                .push(Act::Go(Route::Channel(shown.author_id.clone())));
        }
        if !shown.author_id.is_empty() {
            let place = if beside {
                pos2(at.right() + nw + 20.0, y - 2.0)
            } else {
                pos2(at.left(), y - 48.0)
            };
            subscribe_button(ui, cx, place, sub_of(shown));
        }
        text(
            ui.painter(),
            pos2(rect.left() + 16.0, y + 42.0),
            &shown.title,
            spec(regular(14.0), WHITE, rect.width() - 32.0, 2, 20.0),
        );
    }

    /// The column of round buttons beside the picture, from the bottom up.
    fn short_buttons(&mut self, ui: &Ui, rect: Rect, shown: &Video) {
        let pal = self.pal;
        let mut c = pos2(rect.right() + 40.0, rect.bottom() - 48.0);
        let mut button = |salt: i32, ic: MaterialIcon, label: &str| {
            let r = round_button(ui, &pal, c, 24.0, ic, ("short-btn", salt), label);
            ui.painter().text(
                c + vec2(0.0, 36.0),
                Align2::CENTER_CENTER,
                label,
                regular(12.0),
                pal.text,
            );
            c.y -= 84.0;
            r
        };
        let filled = |on: bool, ic: MaterialIcon| if on { ic } else { ic.outlined() };

        if button(0, ICON_OPEN_IN_FULL, "Full page").clicked() {
            self.acts.push(Act::Go(Route::Watch(shown.id.clone())));
        }
        let r = button(1, ICON_SHARE.outlined(), "Share");
        share_menu(&r, &shown.id, None, &pal, &mut self.acts);
        let saved = self.store.is_saved_anywhere(&shown.id);
        let liked = self.store.is_liked(&shown.id);
        let r = button(2, filled(saved, ICON_BOOKMARK), "Save");
        save_to_menu(&r, &mut cx!(self), shown);
        let likes = self
            .playing
            .watch
            .as_ref()
            .and_then(|w| w.details.ready())
            .map_or(0, |d| d.likes);
        let label = like_label(likes, self.store.data.settings.hide_likes);
        if button(3, filled(liked, ICON_THUMB_UP), &label).clicked() {
            self.acts.push(Act::Like(shown.clone()));
        }
    }

    /// Whether to go to the next (1) or the previous short (-1), by button, wheel or arrow keys.
    fn short_step(&mut self, ui: &Ui, view: Rect, at: usize, count: usize) -> i32 {
        let mut step = 0;
        for (dy, ic, by, name) in [
            (-34.0, ICON_ARROW_UPWARD, -1, "Previous Short"),
            (34.0, ICON_ARROW_DOWNWARD, 1, "Next Short"),
        ] {
            if stepped(at, by, count).is_none() {
                continue;
            }
            let c = pos2(view.right() - 44.0, view.center().y + dy);
            let b = round_button(ui, &self.pal, c, 28.0, ic, ("short-step", by), name);
            if b.clicked() {
                step = by;
            }
        }
        let wheel = ui.input(|i| i.smooth_scroll_delta().y);
        let since = self.clock() - self.playing.last_flip;
        let (armed, flicked) = flick(wheel, self.playing.flip_armed, since);
        self.playing.flip_armed = armed;
        step = flicked.unwrap_or(step);
        let ctx = ui.ctx();
        if !ctx.text_edit_focused() {
            for (key, by) in [(egui::Key::ArrowDown, 1), (egui::Key::ArrowUp, -1)] {
                let taken = crate::focus::takes(ctx, key, egui::Modifiers::NONE);
                if !taken && ui.input(|i| i.key_pressed(key)) {
                    step = by;
                }
            }
        }
        step
    }
}

/// Pictures narrower than this have no room for a name and a button beside each other.
const NARROW: f32 = 300.0;

fn shorts_in(feed: &Feed) -> impl Iterator<Item = &Video> {
    feed.items.iter().filter_map(|i| match i {
        Item::Video(v) => Some(v),
        _ => None,
    })
}

/// Where the picture goes: as high as the page allows, with room for the buttons beside it.
fn picture_place(view: Rect) -> Rect {
    let h = (view.height() - 40.0).max(300.0);
    let w = (h * 9.0 / 16.0).min(view.width() - 170.0);
    Rect::from_center_size(view.center() - vec2(20.0, 0.0), vec2(w, h))
}

/// The place after a step, if there is a short there.
fn stepped(at: usize, step: i32, count: usize) -> Option<usize> {
    let to = at.checked_add_signed(step as isize)?;
    (to < count).then_some(to)
}

/// One flick is one short: the roll has to die down before the next one counts.
/// Gives whether the next flick counts, and which way this one goes.
fn flick(wheel: f32, armed: bool, since_last: f64) -> (bool, Option<i32>) {
    if wheel.abs() < 1.0 {
        (true, None)
    } else if wheel.abs() > 3.0 && armed && since_last > 0.35 {
        (false, Some(if wheel < 0.0 { 1 } else { -1 }))
    } else {
        (armed, None)
    }
}

fn round_button(
    ui: &Ui,
    pal: &Pal,
    c: egui::Pos2,
    radius: f32,
    ic: MaterialIcon,
    salt: (&str, i32),
    name: &str,
) -> Response {
    let r = hit(
        ui,
        Rect::from_center_size(c, Vec2::splat(radius * 2.0)),
        salt,
    )
    .button(name);
    let t = motion::hover(ui, r.id, r.hovered());
    ui.painter()
        .circle_filled(c, radius, mix(pal.fill, pal.fill_hover, t));
    icon(ui.painter(), c, ic, 24.0, pal.text);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_no_step_past_either_end() {
        assert_eq!(stepped(0, -1, 3), None);
        assert_eq!(stepped(0, 1, 3), Some(1));
        assert_eq!(stepped(2, 1, 3), None);
        assert_eq!(stepped(2, -1, 3), Some(1));
        assert_eq!(stepped(0, 1, 0), None);
        // The list was loaded again and is shorter now.
        assert_eq!(stepped(9, -1, 3), None);
    }

    #[test]
    fn one_roll_of_the_wheel_is_one_short() {
        let (mut armed, mut last, mut steps) = (true, -10.0, Vec::new());
        // A long roll that slowly dies down, and a second one right after it.
        let rolls = [-2.0, -30.0, -50.0, -20.0, -5.0, -2.0, -0.5, 0.0, 12.0, 8.0];
        for (i, wheel) in rolls.into_iter().enumerate() {
            let now = i as f64 * 0.1;
            let (next, step) = flick(wheel, armed, now - last);
            armed = next;
            if let Some(step) = step {
                last = now;
                steps.push((i, step));
            }
        }
        assert_eq!(steps, [(1, 1), (8, -1)]);
    }

    #[test]
    fn a_second_flick_waits_a_moment_but_is_not_lost() {
        assert_eq!(flick(20.0, true, 0.2), (true, None));
        assert_eq!(flick(20.0, true, 0.4), (false, Some(-1)));
        assert_eq!(flick(20.0, false, 9.0), (false, None));
    }

    #[test]
    fn the_picture_leaves_room_for_the_buttons() {
        for size in [vec2(1240.0, 800.0), vec2(500.0, 800.0), vec2(400.0, 200.0)] {
            let view = Rect::from_min_size(pos2(200.0, 60.0), size);
            let r = picture_place(view);
            assert!(r.left() >= view.left(), "{size:?}");
            // The buttons reach 64 to the right of it.
            assert!(r.right() + 64.0 <= view.right() + 0.01, "{size:?}");
        }
        let wide = picture_place(Rect::from_min_size(pos2(0.0, 0.0), vec2(1240.0, 840.0)));
        assert_eq!(wide.size(), vec2(450.0, 800.0));
    }

    #[test]
    fn only_videos_count_as_shorts() {
        let mut feed = Feed::new(|_| Ok((Vec::new(), None)));
        feed.items = vec![
            Item::Playlist(Default::default()),
            Item::Video(Video::default()),
        ];
        assert_eq!(shorts_in(&feed).count(), 1);
    }
}
