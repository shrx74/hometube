//! The windows that ask or tell something.

use super::App;
use super::Dialog;
use crate::api::*;
use crate::db::Trouble;
use crate::downloads::{self};
use crate::motion;
use crate::store::Data;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Id, Key, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};
use egui_material_icons::icons::*;
use std::time::{Duration, Instant};

impl App {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        let pal = self.pal;
        let mut keep = true;
        let mut restore = None;
        let mut mend = None;
        let shown = egui::Modal::new(Id::unique("dialog"))
            .frame(menu_frame(&pal).inner_margin(24))
            .show(ctx, |ui| {
                ui.set_opacity(motion::appear(ui.ctx(), Id::unique("dialog-in"), 0.14));
                ui.set_width(320.0);
                let title = |ui: &mut Ui, s: &str| {
                    let (r, _) = ui.allocate_exact_size(vec2(320.0, 40.0), Sense::hover());
                    text(
                        ui.painter(),
                        r.min,
                        s,
                        spec(medium(18.0), pal.text, 320.0, 1, 26.0),
                    );
                };
                let either = |ui: &mut Ui, no: &str, ok: &str, enabled: bool| -> Option<bool> {
                    let deletes = ok.starts_with("Delete") || ok.starts_with("Clear");
                    ui.add_space(16.0);
                    let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                    let w = pill_width(ui, false, ok);
                    let c = pill_width(ui, false, no);
                    let mut out = None;
                    if pill(
                        ui,
                        pos2(r.right() - w - 8.0 - c, r.top()),
                        None,
                        no,
                        Tone::Plain,
                        &pal,
                    )
                    .clicked()
                    {
                        out = Some(false);
                    }
                    let tone = match (enabled, deletes) {
                        (true, true) => Tone::Danger,
                        (true, false) => Tone::Strong,
                        _ => Tone::Soft,
                    };
                    if pill(ui, pos2(r.right() - w, r.top()), None, ok, tone, &pal).clicked()
                        && enabled
                    {
                        out = Some(true);
                    }
                    out
                };
                let two = |ui: &mut Ui, ok: &str, enabled: bool| either(ui, "Cancel", ok, enabled);
                let ok = |ui: &mut Ui| {
                    ui.add_space(16.0);
                    let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                    let at = pos2(r.right() - pill_width(ui, false, "OK"), r.top());
                    pill(ui, at, None, "OK", Tone::Strong, &pal).clicked()
                };
                match &dialog {
                    Dialog::Password(what) => keep = self.password_dialog(ui, *what),
                    Dialog::ClearStats => {
                        title(ui, "Delete your stats?");
                        note(
                            ui,
                            "Everything counted so far goes away and can't be brought back. Your history and playlists stay.",
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Delete stats", true) {
                            if yes {
                                self.forget_usage();
                                self.toast("Stats deleted");
                            }
                            keep = false;
                        }
                    }
                    Dialog::Limit(shorts) => {
                        title(ui, "That's your limit for today");
                        note(ui, &self.limit_words(*shorts), &pal);
                        if let Some(stop) = either(ui, "15 more minutes", "Stop for today", true) {
                            if !stop {
                                self.allow_more(*shorts);
                                self.with_stage(ctx, |app| {
                                    if app.status().paused {
                                        app.toggle_pause();
                                    }
                                });
                            } else {
                                self.with_stage(ctx, |app| {
                                    if app.route() == Route::Shorts {
                                        app.acts.push(Act::Go(Route::Home));
                                    }
                                });
                            }
                            keep = false;
                        }
                    }
                    Dialog::Break(watched, paused) => {
                        title(ui, "Time for a break");
                        note(
                            ui,
                            &format!(
                                "You've been watching for {}. Stand up, look out of a window, drink something.",
                                crate::stats::span(*watched)
                            ),
                            &pal,
                        );
                        if let Some(rest) = either(ui, "Keep watching", "Take a break", true) {
                            let paused = *paused;
                            self.with_stage(ctx, |app| {
                                let still = app.status().paused;
                                if (rest && !still) || (!rest && paused && still) {
                                    app.toggle_pause();
                                }
                            });
                            keep = false;
                        }
                    }
                    Dialog::SaveTo(v) => {
                        title(ui, "Save video to…");
                        let row = |ui: &mut Ui, label: &str, on: bool| {
                            let (r, resp) =
                                ui.allocate_exact_size(vec2(320.0, 40.0), Sense::click());
                            {
                                let t = motion::hover(ui, resp.id, resp.hovered());
                                ui.painter().rect_filled(
                                    r.expand2(vec2(8.0, 0.0)),
                                    round(8.0),
                                    pal.fill_hover.gamma_multiply(t),
                                );
                            }
                            icon(
                                ui.painter(),
                                pos2(r.left() + 12.0, r.center().y),
                                if on {
                                    ICON_CHECK_BOX
                                } else {
                                    ICON_CHECK_BOX_OUTLINE_BLANK
                                },
                                24.0,
                                pal.text,
                            );
                            text(
                                ui.painter(),
                                pos2(r.left() + 40.0, r.center().y - 10.0),
                                label,
                                spec(regular(14.0), pal.text, 270.0, 1, 20.0),
                            );
                            resp.clicked()
                        };
                        if row(ui, "Watch later", self.store.is_later(&v.id)) {
                            self.store.toggle_later(v);
                        }
                        let lists: Vec<(String, String, bool)> = self
                            .store
                            .data
                            .lists
                            .iter()
                            .map(|l| {
                                (
                                    l.id.clone(),
                                    l.name.clone(),
                                    self.store.is_in_list(&l.id, &v.id),
                                )
                            })
                            .collect();
                        egui::ScrollArea::vertical()
                            .max_height(320.0)
                            .show(ui, |ui| {
                                for (id, name, on) in lists {
                                    if row(ui, &name, on) {
                                        self.store.toggle_in_list(&id, v);
                                    }
                                }
                            });
                        ui.add_space(16.0);
                        if self.saveto_creating {
                            let r = text_field(
                                ui,
                                &mut self.dialog_text,
                                "Choose a name",
                                320.0,
                                &pal,
                            );
                            if self.dialog_text.is_empty() && !r.has_focus() {
                                r.request_focus();
                            }
                            let named = !self.dialog_text.trim().is_empty();
                            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                            ui.add_space(10.0);
                            let (br, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                            let create_w = pill_width(ui, false, "Create");
                            let cancel_w = pill_width(ui, false, "Cancel");
                            if pill(
                                ui,
                                pos2(br.right() - create_w - 8.0 - cancel_w, br.top()),
                                None,
                                "Cancel",
                                Tone::Plain,
                                &pal,
                            )
                            .clicked()
                            {
                                self.dialog_text.clear();
                                self.saveto_creating = false;
                            }
                            let tone = if named { Tone::Strong } else { Tone::Soft };
                            if (pill(
                                ui,
                                pos2(br.right() - create_w, br.top()),
                                None,
                                "Create",
                                tone,
                                &pal,
                            )
                            .clicked()
                                || enter)
                                && named
                            {
                                let name = self.dialog_text.trim().to_string();
                                self.store.new_list(&name, Some(v));
                                self.toast = Some((format!("Playlist \"{name}\" created"), -1.0));
                                self.dialog_text.clear();
                                self.saveto_creating = false;
                            }
                        } else {
                            let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                            if pill(ui, r.min, Some(ICON_ADD), "New playlist", Tone::Soft, &pal)
                                .clicked()
                            {
                                self.dialog_text.clear();
                                self.saveto_creating = true;
                            }
                            let w = pill_width(ui, false, "Done");
                            if pill(
                                ui,
                                pos2(r.right() - w, r.top()),
                                None,
                                "Done",
                                Tone::Strong,
                                &pal,
                            )
                            .clicked()
                            {
                                keep = false;
                            }
                        }
                    }
                    Dialog::Note(d) => {
                        title(
                            ui,
                            match (&d.id, self.store.is_later(&d.video.id)) {
                                (Some(_), _) => "Edit note",
                                (_, true) => "Add a note",
                                _ => "Save with a note",
                            },
                        );
                        let (r, _) = ui.allocate_exact_size(vec2(320.0, 104.0), Sense::hover());
                        ui.painter().rect(
                            r,
                            round(8.0),
                            pal.field,
                            Stroke::new(1.0, pal.field_line),
                            egui::StrokeKind::Inside,
                        );
                        let inner = r.shrink2(vec2(14.0, 10.0));
                        let mut c = ui.new_child(UiBuilder::new().max_rect(inner).id_salt("note"));
                        let edit = egui::ScrollArea::vertical()
                            .auto_shrink(false)
                            .show(&mut c, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.dialog_text)
                                        .frame(egui::Frame::NONE)
                                        .margin(egui::Margin::ZERO)
                                        .font(regular(15.0))
                                        // Enter saves, as in the other windows; Shift+Enter is a new line.
                                        .return_key(egui::KeyboardShortcut::new(
                                            egui::Modifiers::SHIFT,
                                            Key::Enter,
                                        ))
                                        .hint_text(
                                            egui::RichText::new("What to remember").color(pal.sub),
                                        )
                                        .desired_rows(4)
                                        .desired_width(inner.width()),
                                )
                            })
                            .inner;
                        if motion::appear(ui.ctx(), Id::unique("note-focus"), 0.01) < 1.0
                            || !edit.has_focus() && ui.input(|i| i.pointer.any_released())
                        {
                            edit.request_focus();
                        }
                        if d.at >= 0.0 {
                            let (r, _) = ui.allocate_exact_size(vec2(320.0, 42.0), Sense::hover());
                            let at = r.min + vec2(0.0, 10.0);
                            if crate::notes::time_chip(ui, "window", at, d.at, self.note_timed, &pal).clicked() {
                                self.note_timed = !self.note_timed;
                            }
                        }
                        let enter = ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
                        let at = if self.note_timed { d.at } else { -1.0 };
                        let ready = !self.dialog_text.trim().is_empty() || at >= 0.0;
                        match two(ui, "Save", ready) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && ready) => {
                                let words = std::mem::take(&mut self.dialog_text);
                                match &d.id {
                                    Some(id) => self.store.edit_note(id, at, &words),
                                    None => {
                                        let new = self.store.add_note(&d.video, at, &words);
                                        self.toast(if new {
                                            "Saved to Watch later with your note"
                                        } else {
                                            "Note saved"
                                        });
                                    }
                                }
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::NewList(v) => {
                        title(ui, "New playlist");
                        let r = text_field(ui, &mut self.dialog_text, "Choose a name", 320.0, &pal);
                        if self.dialog_text.is_empty() && !r.has_focus() {
                            r.request_focus();
                        }
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Create", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                let name = self.dialog_text.clone();
                                self.store.new_list(&name, v.as_ref());
                                self.toast = Some((format!("Playlist \"{name}\" created"), -1.0));
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::RenameList(id) => {
                        title(ui, "Rename playlist");
                        let r = text_field(ui, &mut self.dialog_text, "Playlist name", 320.0, &pal);
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Save", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                let name = self.dialog_text.clone();
                                self.store.rename_list(id, &name);
                                self.toast(&format!("Renamed to \"{name}\""));
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::DeleteList(id) => {
                        title(ui, "Delete this playlist?");
                        note(ui, "The videos themselves aren't affected.", &pal);
                        if let Some(yes) = two(ui, "Delete", true) {
                            if yes {
                                self.store.delete_list(id);
                                self.acts.push(Act::Go(Route::Playlists));
                            }
                            keep = false;
                        }
                    }
                    Dialog::ClearHistory => {
                        title(ui, "Clear history?");
                        note(
                            ui,
                            "This removes every watched video, where you stopped in it, and your past searches.",
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Clear history", true) {
                            if yes {
                                self.store.clear_history();
                                self.img.clear_cache();
                                crate::subtitles::clear_cache(&self.sub_cache_dir());
                            }
                            keep = false;
                        }
                    }
                    Dialog::NewProfile => {
                        title(ui, "New group");
                        let r = text_field(ui, &mut self.dialog_text, "Group name (e.g. Tech)", 320.0, &pal);
                        if self.dialog_text.is_empty() && !r.has_focus() {
                            r.request_focus();
                        }
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Create", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                let name = self.dialog_text.clone();
                                let idx = self.store.data.profiles.len() % crate::profile::TINTS.len();
                                self.store.create_profile(&name, idx);
                                self.toast(&format!("Group \"{name}\" created"));
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::RenameProfile(id) => {
                        title(ui, "Rename group");
                        let r = text_field(ui, &mut self.dialog_text, "Group name", 320.0, &pal);
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Save", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                let name = self.dialog_text.clone();
                                self.store.rename_profile(id, &name);
                                self.toast(&format!("Renamed group to \"{name}\""));
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::DeleteGroup(id) => {
                        title(ui, "Delete this group?");
                        note(ui, "You stay subscribed to its channels.", &pal);
                        if let Some(yes) = two(ui, "Delete group", true) {
                            if yes {
                                self.store.delete_profile(id);
                                self.sub_feed = Load::Idle;
                            }
                            keep = false;
                        }
                    }
                    Dialog::Closed(why, copy) => {
                        let words = match why {
                            Trouble::Blocked(e) => {
                                title(ui, "Your library can't be opened");
                                format!("Nothing is saved this time, because {e}. Check that the disk isn't full or read-only, then restart HomeTube.")
                            }
                            Trouble::NoLock => {
                                title(ui, "Your library can't be opened");
                                "It is encrypted, but \"lock.json\" is missing from HomeTube's folder. Without that file no password opens it. Put it back if you have a copy, then restart HomeTube. Nothing is saved this time.".into()
                            }
                            Trouble::Newer => {
                                title(ui, "This library is from a newer HomeTube");
                                "This version would damage it, so it only shows what it can read, and nothing is saved. Get the newest HomeTube to go on.".into()
                            }
                            Trouble::Missing => {
                                title(ui, "Your library is gone");
                                "Its file isn't in HomeTube's folder any more, but there are backups. You can use the newest one or begin with an empty library. Until you choose, nothing is saved.".into()
                            }
                            Trouble::Damaged => {
                                title(ui, "Your library is damaged");
                                let left = crate::import::contents(&self.store.data);
                                format!("Its file can't be read completely. What is left: {left}. You can go on with that. The damaged file is kept in the \"backups\" folder in HomeTube's folder. Until you choose, nothing is saved.")
                            }
                        };
                        note(ui, &words, &pal);
                        if self.store.proxy_lost() {
                            ui.add_space(8.0);
                            note(ui, "Your settings can't be read either, so HomeTube connects to nothing until you have checked the proxy in Settings.", &pal);
                        }
                        let go_on = match why {
                            Trouble::Damaged => Some("Keep what's left"),
                            Trouble::Missing => Some("Begin empty"),
                            _ => None,
                        };
                        let Some(go_on) = go_on else {
                            keep = !ok(ui);
                            return;
                        };
                        if let Some((path, day)) = copy {
                            ui.add_space(16.0);
                            let (r, _) = ui.allocate_exact_size(vec2(320.0, 36.0), Sense::hover());
                            let label = format!("Use the backup from {day}");
                            let at = pos2(r.right() - pill_width(ui, false, &label), r.top());
                            if pill(ui, at, None, &label, Tone::Strong, &pal).clicked() {
                                mend = Some(Some(path.clone()));
                                keep = false;
                            }
                        }
                        if let Some(yes) = either(ui, "Not now", go_on, true) {
                            if yes {
                                mend = Some(None);
                            }
                            keep = false;
                        }
                    }
                    Dialog::Notes(notes) => {
                        title(ui, "About your library");
                        for n in notes {
                            note(ui, n, &pal);
                            ui.add_space(8.0);
                        }
                        keep = !ok(ui);
                    }
                    Dialog::Restore(data, sifted) => {
                        title(ui, "Replace your library?");
                        let now = crate::import::contents(&self.store.data);
                        note(ui, &format!("What you have now: {now}."), &pal);
                        ui.add_space(8.0);
                        let new = crate::import::contents(data);
                        note(ui, &format!("What the backup has: {new}."), &pal);
                        ui.add_space(8.0);
                        if sifted.unread > 0 {
                            let n = count(sifted.unread, "thing");
                            note(
                                ui,
                                &format!("Left out: {n} in it that can't be read."),
                                &pal,
                            );
                            ui.add_space(8.0);
                        }
                        if sifted.left_out > 0 {
                            let n = count(sifted.left_out, "file");
                            note(
                                ui,
                                &format!("Left out: {n} outside your download folder."),
                                &pal,
                            );
                            ui.add_space(8.0);
                        }
                        note(
                            ui,
                            "All of it is replaced, and most settings too. A copy of what you have now goes into the \"backups\" folder in HomeTube's folder. It can be restored like this one.",
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Replace", true) {
                            if yes {
                                restore = Some((data.clone(), sifted.kept.join(", ")));
                            }
                            keep = false;
                        }
                    }
                    Dialog::ImportSubs(subs) => {
                        title(ui, &format!("Import {}", count(subs.len(), "channel")));
                        note(
                            ui,
                            "They are added to your subscriptions. Type a name to put them in a new group as well.",
                            &pal,
                        );
                        ui.add_space(10.0);
                        text_field(
                            ui,
                            &mut self.dialog_text,
                            "New group (optional)",
                            320.0,
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Import", true) {
                            if yes {
                                let new_name = self.dialog_text.trim().to_string();
                                let target_profile = if !new_name.is_empty() {
                                    let idx = self.store.data.profiles.len()
                                        % crate::profile::TINTS.len();
                                    Some(self.store.create_profile(&new_name, idx))
                                } else {
                                    let active = self.store.data.settings.active_profile.clone();
                                    (!active.is_empty()).then_some(active)
                                };
                                let added = self
                                    .store
                                    .merge_imported_subs(subs.clone(), target_profile.as_deref());
                                self.sub_feed = Load::Idle;
                                self.toast(&format!("Added {}", count(added, "new subscription")));
                            }
                            keep = false;
                        }
                    }
                    Dialog::NewAccount => {
                        title(ui, "New profile");
                        note(
                            ui,
                            "Each profile has its own subscriptions, history, playlists, and library.",
                            &pal,
                        );
                        ui.add_space(10.0);
                        let r = text_field(
                            ui,
                            &mut self.dialog_text,
                            "Profile name (e.g. Music)",
                            320.0,
                            &pal,
                        );
                        if self.dialog_text.is_empty() && self.dialog_bio.is_empty() && !r.has_focus() {
                            r.request_focus();
                        }
                        ui.add_space(8.0);
                        let bio = text_field(
                            ui,
                            &mut self.dialog_bio,
                            "Optional short description",
                            320.0,
                            &pal,
                        );
                        ui.add_space(10.0);
                        let (tr, _) = ui.allocate_exact_size(vec2(320.0, 34.0), Sense::hover());
                        for (i, [a, g, bl]) in crate::profile::TINTS.into_iter().enumerate() {
                            let c = pos2(tr.left() + 16.0 + i as f32 * 34.0, tr.center().y);
                            if hit(
                                ui,
                                Rect::from_center_size(c, Vec2::splat(30.0)),
                                ("atint", i),
                            )
                            .clicked()
                            {
                                self.dialog_tint = i;
                            }
                            if i == self.dialog_tint {
                                ui.painter()
                                    .circle_stroke(c, 13.0, Stroke::new(2.0, pal.text));
                            }
                            ui.painter()
                                .circle_filled(c, 10.0, Color32::from_rgb(a, g, bl));
                        }
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = (r.lost_focus() || bio.lost_focus())
                            && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Create & switch", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                let id = self.store.create_account(
                                    &self.dialog_text,
                                    self.dialog_tint,
                                    &self.dialog_bio,
                                );
                                self.switch_account(ctx, &id);
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::EditAccount(id) => {
                        title(ui, "Edit profile");
                        let r = text_field(ui, &mut self.dialog_text, "Profile name", 320.0, &pal);
                        ui.add_space(8.0);
                        let bio = text_field(
                            ui,
                            &mut self.dialog_bio,
                            "Optional short description",
                            320.0,
                            &pal,
                        );
                        ui.add_space(10.0);
                        let (tr, _) = ui.allocate_exact_size(vec2(320.0, 34.0), Sense::hover());
                        for (i, [a, g, bl]) in crate::profile::TINTS.into_iter().enumerate() {
                            let c = pos2(tr.left() + 16.0 + i as f32 * 34.0, tr.center().y);
                            if hit(
                                ui,
                                Rect::from_center_size(c, Vec2::splat(30.0)),
                                ("etint", i),
                            )
                            .clicked()
                            {
                                self.dialog_tint = i;
                            }
                            if i == self.dialog_tint {
                                ui.painter()
                                    .circle_stroke(c, 13.0, Stroke::new(2.0, pal.text));
                            }
                            ui.painter()
                                .circle_filled(c, 10.0, Color32::from_rgb(a, g, bl));
                        }
                        let named = !self.dialog_text.trim().is_empty();
                        let enter = (r.lost_focus() || bio.lost_focus())
                            && ui.input(|i| i.key_pressed(Key::Enter));
                        match two(ui, "Save", named) {
                            Some(false) => keep = false,
                            x if x == Some(true) || (enter && named) => {
                                self.store.update_account(
                                    id,
                                    &self.dialog_text,
                                    self.dialog_tint,
                                    &self.dialog_bio,
                                );
                                self.toast("Profile updated");
                                keep = false;
                            }
                            _ => {}
                        }
                    }
                    Dialog::DeleteFile(path, ask) => {
                        title(ui, "Delete this file?");
                        // It names every file that goes, so it is never cut off early.
                        note_of(ui, ask, 24, &pal);
                        if let Some(yes) = two(ui, "Delete file", true) {
                            if yes {
                                let root = self.download_root();
                                // A file that is playing is let go first.
                                let id = format!("{}{}", downloads::FILE, path.display());
                                self.close_everywhere(ctx, &id);
                                match downloads::delete(&root, path) {
                                    Ok(()) => self.toast("File deleted"),
                                    Err(e) => self.toast(&e),
                                }
                                self.downloads.library.look(&root, 0);
                            }
                            keep = false;
                        }
                    }
                    Dialog::DeleteAccount(id) => {
                        title(ui, "Delete this profile?");
                        note(
                            ui,
                            "This permanently removes this profile's subscriptions, history, playlists, and saved data.",
                            &pal,
                        );
                        if let Some(yes) = two(ui, "Delete profile", true) {
                            let was_active = *id == self.store.active_account_id;
                            let before = self.store.data.settings.clone();
                            if yes && self.store.delete_account(id) {
                                self.account_avatars.remove(id);
                                if was_active {
                                    self.ahead.clear();
                                    self.adopt_settings(ctx, &before);
                                    self.tabs_of_profile(ctx);
                                } else {
                                    self.refresh_account_counts();
                                }
                                self.toast("Profile deleted");
                            }
                            keep = false;
                        }
                    }
                }
            });
        let t = motion::appear(ctx, Id::unique("dialog-grow"), 0.16);
        motion::grow_in(ctx, &shown.response, shown.response.rect.center(), t);
        if shown.should_close() {
            keep = false;
            self.saveto_creating = false;
        }
        if keep && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
        if let Some((data, kept)) = restore {
            self.restore(ctx, *data, &kept);
        }
        if let Some(copy) = mend {
            let before = self.store.data.settings.clone();
            let done = self.store.mend(copy.as_deref());
            self.keep_tabs_again();
            self.adopt_settings(ctx, &before);
            match done {
                Ok(()) => self.toast("Your library is saved again"),
                Err(e) => self.toast(&e),
            }
        }
    }

    /// Says so if the library that was just opened can't be used.
    pub(super) fn look_at_library(&mut self) {
        if let Some(why) = self.store.closed() {
            self.dialog = Some(Dialog::Closed(why.clone(), self.store.newest_copy()));
        }
    }

    /// Says when saving stops working, now and then while it doesn't, and when it does again.
    pub(super) fn tell_saving(&mut self) {
        if let Some(why) = self.store.lost() {
            self.toast(&format!("Something couldn't be saved: {why}"));
        }
        match (self.store.trouble(), self.told_unsaved) {
            (Some(why), told) => {
                if told.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
                    self.told_unsaved = Some(Instant::now());
                    self.toast(&format!(
                        "HomeTube can't save at the moment: {why}. It keeps trying, so leave it open."
                    ));
                }
            }
            (None, Some(_)) => {
                self.told_unsaved = None;
                self.toast("Everything is saved again");
            }
            (None, None) => {}
        }
    }

    /// Puts a backup in the library's place. `kept` names the settings that didn't change.
    fn restore(&mut self, ctx: &egui::Context, data: Data, kept: &str) {
        let before = self.store.data.settings.clone();
        if let Err(e) = self.store.replace_all(data) {
            self.toast(&e);
            return;
        }
        self.keep_tabs_again();
        self.adopt_settings(ctx, &before);
        if kept.is_empty() {
            self.toast("Library restored from backup");
        } else {
            self.toast(&format!("Backup restored. Kept your current {kept}."));
        }
    }
}

pub fn note(ui: &mut Ui, s: &str, pal: &Pal) {
    note_of(ui, s, 6, pal);
}

fn note_of(ui: &mut Ui, s: &str, rows: usize, pal: &Pal) {
    let w = ui.available_width();
    let g = galley(
        ui.painter(),
        s,
        &spec(regular(14.0), pal.sub, w, rows, 20.0),
    );
    let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
    ui.painter().galley(r.min, g, pal.sub);
}

pub fn text_field(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    width: f32,
    pal: &Pal,
) -> egui::Response {
    let (r, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
    let edge = ui.painter().add(egui::Shape::Noop);
    let inner = r.shrink2(vec2(14.0, 10.0));
    let mut c = ui.new_child(UiBuilder::new().max_rect(inner).id_salt(("field", hint)));
    let pressed = crate::rows::field_edge(&c, r);
    let resp = c.put(
        inner,
        egui::TextEdit::singleline(value)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(regular(15.0))
            .hint_text(egui::RichText::new(hint).color(pal.sub))
            .desired_width(inner.width())
            .align(Align2::LEFT_CENTER),
    );
    if pressed {
        resp.request_focus();
    }
    // The edge lights up while it is typed in.
    let t = motion::hover(ui, resp.id, resp.has_focus());
    let line = Stroke::new(1.0 + 0.5 * t, mix(pal.field_line, pal.text, t));
    let kind = egui::StrokeKind::Inside;
    ui.painter().set(
        edge,
        egui::epaint::RectShape::new(r, round(8.0), pal.field, line, kind),
    );
    resp
}
