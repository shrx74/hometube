//! Settings › Profiles, with the groups of channels.

use super::button_row;
use crate::api::Fetch;
use crate::app::{App, Dialog};
use crate::profile::TINTS;
use crate::rows::*;
use crate::store::{AccountMeta, Profile};
use crate::theme::*;
use crate::util::count;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use egui_material_icons::icons::*;

/// The buttons under a profile.
enum Press {
    Switch,
    Edit,
    Photo,
    /// The first letter again, in place of the photo.
    Letter,
    Delete,
}

/// What decides which of them there are.
struct Can {
    active: bool,
    photo: bool,
    can_delete: bool,
}

/// The line under a name: subscriptions, playlists and videos watched.
fn account_line(bio: &str, (subs, lists, watched): (usize, usize, usize)) -> String {
    let counts = [count(subs, "sub"), count(lists, "playlist")].join(" · ");
    let line = format!("{counts} · {watched} watched");
    if bio.is_empty() {
        line
    } else {
        format!("{bio} · {line}")
    }
}

/// "Delete" stands at the right edge, away from the other buttons, which end at `after`. Nothing
/// if it doesn't fit there.
fn delete_at(after: f32, width: f32, right: f32) -> Option<f32> {
    let x = (right - width - 12.0).max(after);
    (x + width <= right - 4.0).then_some(x)
}

impl App {
    pub(super) fn tab_profiles(&mut self, ui: &mut Ui) {
        if self.faces.counts.is_empty() {
            self.refresh_account_counts();
        }
        self.accounts_card(ui);
        ui.add_space(16.0);
        self.groups_card(ui);
    }

    fn accounts_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        panel_card(ui, &pal, "Profiles", "tab-accounts", |ui| {
            if button_row(
                ui,
                "Separate people or moods",
                "Each profile has its own subscriptions, history, playlists and settings",
                (
                    Some(ICON_PERSON_ADD.outlined()),
                    "New profile",
                    Tone::Strong,
                ),
                &pal,
            ) {
                self.ask.text.clear();
                self.ask.bio.clear();
                self.ask.tint = self.store.accounts.len() % TINTS.len();
                self.ask.dialog = Some(Dialog::NewAccount);
            }
            ui.add_space(8.0);
            let accounts = self.store.accounts.clone();
            let mut pressed = None;
            for a in &accounts {
                if let Some(p) = self.account_row(ui, a, accounts.len() > 1) {
                    pressed = Some((a, p));
                }
                ui.add_space(10.0);
            }
            if let Some((a, p)) = pressed {
                self.account_pressed(ui, a, p);
            }
        });
    }

    /// A profile in its box. Says which of its buttons was pressed.
    fn account_row(&mut self, ui: &mut Ui, a: &AccountMeta, several: bool) -> Option<Press> {
        let pal = self.pal;
        let active = a.id == self.store.active_account_id;
        let counts = self.faces.counts.get(&a.id).copied().unwrap_or_default();
        let photo = self.account_avatar(ui.ctx(), &a.id).is_some();
        let avail = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(avail, 112.0), Sense::hover());
        let border = if active {
            Stroke::new(1.5, pal.sub)
        } else {
            Stroke::new(1.0, pal.line)
        };
        ui.painter()
            .rect(r, round(12.0), pal.bg, border, egui::StrokeKind::Inside);
        let face = pos2(r.left() + 44.0, r.center().y);
        self.draw_account_face(ui, &a.id, &a.name, a.tint, face, 56.0);
        let x = r.left() + 86.0;
        let name_w = text(
            ui.painter(),
            pos2(x, r.top() + 14.0),
            &a.name,
            spec(bold(16.0), pal.text, (avail - 260.0).max(120.0), 1, 22.0),
        )
        .x;
        if active {
            let at = pos2(x + name_w + 10.0, r.top() + 15.0);
            let badge = Rect::from_min_size(at, vec2(54.0, 20.0));
            ui.painter().rect_filled(badge, round(10.0), pal.strong);
            ui.painter().text(
                badge.center(),
                Align2::CENTER_CENTER,
                "Active",
                medium(11.0),
                pal.on_strong,
            );
        }
        text(
            ui.painter(),
            pos2(x, r.top() + 40.0),
            &account_line(&a.bio, counts),
            spec(regular(13.0), pal.sub, (avail - 104.0).max(140.0), 1, 18.0),
        );
        // One can't delete the first profile, nor the only one.
        let can_delete = a.id != "default" && several;
        let at = pos2(x, r.top() + 66.0);
        self.account_buttons(
            ui,
            at,
            r.right(),
            Can {
                active,
                photo,
                can_delete,
            },
        )
    }

    /// The buttons under a profile, from `at` to the right edge of its box. The last two are left
    /// out when there is no room for them.
    fn account_buttons(&mut self, ui: &Ui, at: Pos2, right: f32, can: Can) -> Option<Press> {
        let pal = self.pal;
        let mut pressed = None;
        let mut x = at.x;
        let mut press = |x: &mut f32, ic, label: &str, tone, what: Press| {
            let b = pill(ui, pos2(*x, at.y), ic, label, tone, &pal);
            if b.clicked() {
                pressed = Some(what);
            }
            *x = b.rect.right() + 8.0;
        };
        if !can.active {
            let ic = Some(ICON_SWAP_HORIZ);
            press(&mut x, ic, "Switch", Tone::Strong, Press::Switch);
        }
        let ic = Some(ICON_EDIT.outlined());
        press(&mut x, ic, "Edit", Tone::Soft, Press::Edit);
        let ic = Some(ICON_ADD_A_PHOTO.outlined());
        let label = if can.photo { "Change photo" } else { "Photo" };
        press(&mut x, ic, label, Tone::Soft, Press::Photo);
        if can.photo && x + 100.0 <= right {
            press(&mut x, None, "Use letter", Tone::Plain, Press::Letter);
        }
        if can.can_delete {
            let w = pill_width(ui, true, "Delete");
            if let Some(mut x) = delete_at(x, w, right) {
                let ic = Some(ICON_DELETE.outlined());
                press(&mut x, ic, "Delete", Tone::Plain, Press::Delete);
            }
        }
        pressed
    }

    fn account_pressed(&mut self, ui: &Ui, a: &AccountMeta, press: Press) {
        let id = a.id.clone();
        match press {
            Press::Switch => self.acts.push(Act::SwitchAccount(id)),
            Press::Edit => {
                self.ask.text = a.name.clone();
                self.ask.bio = a.bio.clone();
                self.ask.tint = a.tint;
                self.ask.dialog = Some(Dialog::EditAccount(id));
            }
            // One picture is being chosen already.
            Press::Photo if self.faces.choosing.is_some() => {}
            Press::Photo => {
                let dir = self.store.account_dir_for(&id);
                self.faces.choosing_for = Some(id);
                self.faces.choosing =
                    Some(Fetch::run(ui.ctx(), move || crate::profile::choose(&dir)));
            }
            Press::Letter => {
                let dir = self.store.account_dir_for(&id);
                crate::profile::clear(&dir);
                if id == self.store.active_account_id {
                    self.faces.own = None;
                }
                self.faces.others.remove(&id);
            }
            Press::Delete => self.ask.dialog = Some(Dialog::DeleteAccount(id)),
        }
    }

    /// Groups of subscriptions: their colour, name and size.
    fn groups_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        panel_card(ui, &pal, "Channel groups", "tab-sub-groups", |ui| {
            if button_row(
                ui,
                "Sort your subscriptions",
                "Groups show as filters on the Subscriptions page",
                (Some(ICON_ADD), "New group", Tone::Soft),
                &pal,
            ) {
                self.ask.text.clear();
                self.ask.dialog = Some(Dialog::NewProfile);
            }
            let profiles = self.store.data.profiles.clone();
            for p in &profiles {
                self.group_row(ui, p);
            }
        });
    }

    fn group_row(&mut self, ui: &mut Ui, p: &Profile) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
        let dot = pos2(r.left() + 12.0, r.center().y);
        let around = Rect::from_center_size(dot, Vec2::splat(24.0));
        if hit(ui, around, ("pcol", &p.id))
            .on_hover_text("Change color")
            .clicked()
        {
            self.store.recolor_profile(&p.id, next_tint(p.color_idx));
        }
        let [red, green, blue] = TINTS[p.color_idx % TINTS.len()];
        let color = Color32::from_rgb(red, green, blue);
        ui.painter().circle_filled(dot, 8.0, color);
        text(
            ui.painter(),
            pos2(r.left() + 30.0, r.top() + 11.0),
            &format!("{} · {}", p.name, count(p.channels.len(), "channel")),
            spec(medium(14.0), pal.text, r.width() - 200.0, 1, 20.0),
        );
        let delete = pos2(r.right() - pill_width(ui, false, "Delete"), r.top() + 3.0);
        let rename = delete - vec2(pill_width(ui, false, "Rename") + 8.0, 0.0);
        if pill(ui, rename, None, "Rename", Tone::Plain, &pal).clicked() {
            self.ask.text = p.name.clone();
            self.ask.dialog = Some(Dialog::RenameProfile(p.id.clone()));
        }
        if pill(ui, delete, None, "Delete", Tone::Plain, &pal).clicked() {
            self.ask.dialog = Some(Dialog::DeleteGroup(p.id.clone()));
        }
    }
}

/// The colour after this one. A library from elsewhere can have any number here.
fn next_tint(color_idx: usize) -> usize {
    (color_idx % TINTS.len() + 1) % TINTS.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_says_what_is_in_it() {
        assert_eq!(
            account_line("", (1, 0, 5)),
            "1 sub · 0 playlists · 5 watched"
        );
        assert_eq!(
            account_line("For evenings", (2, 1, 0)),
            "For evenings · 2 subs · 1 playlist · 0 watched"
        );
    }

    #[test]
    fn delete_stays_right_or_away() {
        assert_eq!(delete_at(200.0, 90.0, 600.0), Some(498.0));
        // Close to the others it moves up to them, up to the edge.
        assert_eq!(delete_at(504.0, 90.0, 600.0), Some(504.0));
        assert_eq!(delete_at(507.0, 90.0, 600.0), None);
    }

    #[test]
    fn a_group_with_any_number_gets_a_next_colour() {
        let last = TINTS.len() - 1;
        assert_eq!((next_tint(0), next_tint(last)), (1, 0));
        assert_eq!(next_tint(last + 1), 1);
        assert_eq!(
            next_tint(usize::MAX),
            (usize::MAX % TINTS.len() + 1) % TINTS.len()
        );
    }
}
