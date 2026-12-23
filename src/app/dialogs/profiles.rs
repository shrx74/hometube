//! Windows about profiles, and about groups of channels.

use super::{decided, note, text_field, title, two, App, Then, WIDE};
use crate::api::Load;
use crate::profile::TINTS;
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Color32, Key, Rect, Sense, Stroke, Ui, Vec2};

impl App {
    /// Makes a group of channels, in the colour after that of the last one.
    pub(super) fn make_group(&mut self, name: &str) -> String {
        let tint = self.store.data.profiles.len() % TINTS.len();
        self.store.create_profile(name, tint)
    }

    pub(super) fn ask_new_group(&mut self, ui: &mut Ui) -> Then {
        let hint = "Group name (e.g. Tech)";
        let Some(yes) = self.ask_name(ui, "New group", hint, "Create", true) else {
            return Then::Stay;
        };
        if yes {
            let name = self.ask.text.clone();
            self.make_group(&name);
            self.toast(&format!("Group \"{name}\" created"));
        }
        Then::Close
    }

    pub(super) fn ask_rename_group(&mut self, ui: &mut Ui, id: &str) -> Then {
        let Some(yes) = self.ask_name(ui, "Rename group", "Group name", "Save", false) else {
            return Then::Stay;
        };
        if yes {
            let name = self.ask.text.clone();
            self.store.rename_profile(id, &name);
            self.toast(&format!("Renamed group to \"{name}\""));
        }
        Then::Close
    }

    pub(super) fn ask_delete_group(&mut self, ui: &mut Ui, id: &str) -> Then {
        let pal = self.pal;
        title(ui, "Delete this group?", &pal);
        note(ui, "You stay subscribed to its channels.", &pal);
        let Some(yes) = two(ui, "Delete group", true, &pal) else {
            return Then::Stay;
        };
        if yes {
            self.store.delete_profile(id);
            self.feed.videos = Load::Idle;
        }
        Then::Close
    }

    pub(super) fn ask_new_account(&mut self, ui: &mut Ui) -> Then {
        let pal = self.pal;
        title(ui, "New profile", &pal);
        note(
            ui,
            "Each profile has its own subscriptions, history, playlists, and library.",
            &pal,
        );
        ui.add_space(10.0);
        let new = self.ask.bio.is_empty();
        let (named, enter) = self.name_field(ui, "Profile name (e.g. Music)", new);
        let enter = self.about_profile(ui, "atint") || enter;
        let pressed = two(ui, "Create & switch", named, &pal);
        let Some(yes) = decided(pressed, enter, named) else {
            return Then::Stay;
        };
        if yes {
            let a = &self.ask;
            let id = self.store.create_account(&a.text, a.tint, &a.bio);
            self.switch_account(ui.ctx(), &id);
        }
        Then::Close
    }

    pub(super) fn ask_edit_account(&mut self, ui: &mut Ui, id: &str) -> Then {
        let pal = self.pal;
        title(ui, "Edit profile", &pal);
        let (named, enter) = self.name_field(ui, "Profile name", false);
        let enter = self.about_profile(ui, "etint") || enter;
        let Some(yes) = decided(two(ui, "Save", named, &pal), enter, named) else {
            return Then::Stay;
        };
        if yes {
            let a = &self.ask;
            self.store.update_account(id, &a.text, a.tint, &a.bio);
            self.toast("Profile updated");
        }
        Then::Close
    }

    /// The description and the colour, below the name. True when Enter was pressed in it.
    fn about_profile(&mut self, ui: &mut Ui, salt: &str) -> bool {
        let pal = self.pal;
        ui.add_space(8.0);
        let hint = "Optional short description";
        let bio = text_field(ui, &mut self.ask.bio, hint, WIDE, &pal);
        ui.add_space(10.0);
        let (r, _) = ui.allocate_exact_size(vec2(WIDE, 34.0), Sense::hover());
        for (i, [red, green, blue]) in TINTS.into_iter().enumerate() {
            let c = pos2(r.left() + 16.0 + i as f32 * 34.0, r.center().y);
            let around = Rect::from_center_size(c, Vec2::splat(30.0));
            let name = format!("Color {}", i + 1);
            let color = hit(ui, around, (salt, i)).choice(i == self.ask.tint, &name);
            if color.clicked() {
                self.ask.tint = i;
            }
            if i == self.ask.tint {
                ui.painter()
                    .circle_stroke(c, 13.0, Stroke::new(2.0, pal.text));
            }
            ui.painter()
                .circle_filled(c, 10.0, Color32::from_rgb(red, green, blue));
        }
        bio.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    }

    pub(super) fn ask_delete_account(&mut self, ui: &mut Ui, id: &str) -> Then {
        let pal = self.pal;
        title(ui, "Delete this profile?", &pal);
        note(
            ui,
            "This permanently removes this profile's subscriptions, history, playlists, and saved data.",
            &pal,
        );
        let Some(yes) = two(ui, "Delete profile", true, &pal) else {
            return Then::Stay;
        };
        let was_active = *id == self.store.active_account_id;
        let before = self.store.data.settings.clone();
        if yes && self.store.delete_account(id) {
            self.faces.others.remove(id);
            if was_active {
                self.playing.ahead.clear();
                self.adopt_settings(ui.ctx(), &before);
                self.tabs_of_profile(ui.ctx());
            } else {
                self.refresh_account_counts();
            }
            self.toast("Profile deleted");
        }
        Then::Close
    }
}
