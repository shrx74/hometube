//! Settings › Privacy, with what can be taken along.

use crate::api::Fetch;
use crate::app::{App, Dialog};
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::Ui;
use egui_material_icons::icons::*;

/// A file to save: dialog title, file name, kind, ending, content and what to say after.
type Save = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Result<String, String>,
    &'static str,
);

impl App {
    pub(super) fn tab_privacy(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Privacy", "tab-privacy", |ui| {
            toggle_row(
                ui,
                "Stream through your server",
                "Videos come from your server. If it can't give one, you are asked before YouTube is",
                &mut s.through_server,
                &pal,
            );
            toggle_row(
                ui,
                "Never contact YouTube directly",
                "Only what your server can give, without asking. Downloads still come from YouTube",
                &mut s.strict_server_only,
                &pal,
            );
            toggle_row(
                ui,
                "Save watch and search history",
                "",
                &mut s.keep_history,
                &pal,
            );
            toggle_row(
                ui,
                "Search suggestions",
                "Show suggestions while typing",
                &mut s.search_suggestions,
                &pal,
            );
        });

        ui.add_space(16.0);
        self.password_card(ui, s);

        ui.add_space(16.0);
        panel_card(ui, &pal, "Your data", "tab-data", |ui| {
            let busy = self.import_job.is_some();
            let subs = self.store.data.subs.len();
            let lists = self.store.data.lists.len();
            let mut job: Option<Save> = None;

            let b = action_row(
                ui,
                "Subscriptions",
                &if busy {
                    "Working…".to_string()
                } else {
                    crate::util::count(subs, "channel")
                },
                &[
                    (Some(ICON_UPLOAD_FILE.outlined()), "Import", Tone::Soft),
                    (Some(ICON_DOWNLOAD), "Export", Tone::Soft),
                ],
                &pal,
            );
            if b[0].clicked() && !busy {
                self.import_job = Some(Fetch::run(ui.ctx(), crate::import::pick_import_subs));
            }
            dropdown(&b[1], 260.0, &pal, |ui| {
                if menu_item(ui, None, "For other apps (OPML)", &pal) {
                    job = Some((
                        "Export subscriptions (OPML)",
                        "hometube-subscriptions.opml",
                        "OPML",
                        "opml",
                        Ok(crate::import::export_opml(&self.store.data.subs)),
                        "Subscriptions exported as OPML",
                    ));
                }
                if menu_item(ui, None, "For HomeTube (JSON)", &pal) {
                    job = Some((
                        "Export subscriptions (JSON)",
                        "hometube-subscriptions.json",
                        "JSON",
                        "json",
                        crate::import::export_subs_json(&self.store.data.subs),
                        "Subscriptions exported as JSON",
                    ));
                }
            });
            if action_row(
                ui,
                "Playlists",
                &crate::util::count(lists, "playlist"),
                &[(Some(ICON_DOWNLOAD), "Export", Tone::Soft)],
                &pal,
            )[0]
            .clicked()
            {
                job = Some((
                    "Export playlists (JSON)",
                    "hometube-playlists.json",
                    "JSON",
                    "json",
                    crate::import::export_playlists_json(&self.store.data.lists),
                    "Playlists exported",
                ));
            }
            let b = action_row(
                ui,
                "Backup",
                "Everything in this profile, in one file",
                &[
                    (Some(ICON_RESTORE), "Restore", Tone::Soft),
                    (Some(ICON_SAVE.outlined()), "Back up", Tone::Soft),
                ],
                &pal,
            );
            if b[0].clicked() && !busy {
                let key = self.store.key();
                self.import_job = Some(Fetch::run(ui.ctx(), move || {
                    crate::import::pick_restore_backup(key)
                }));
            }
            if b[1].clicked() {
                job = Some((
                    "Backup HomeTube profile",
                    "hometube-backup.json",
                    "JSON",
                    "json",
                    crate::import::export_backup_json(&self.store.data),
                    "Profile backup saved",
                ));
            }
            if action_row(
                ui,
                "Watch and search history",
                "Kept only on this computer",
                &[(Some(ICON_DELETE.outlined()), "Clear", Tone::Danger)],
                &pal,
            )[0]
            .clicked()
            {
                self.ask.dialog = Some(Dialog::ClearHistory);
            }

            if let Some((title, file, kind, ext, content, done)) = job.filter(|_| !busy) {
                match content {
                    Ok(content) => {
                        self.import_job = Some(Fetch::run(ui.ctx(), move || {
                            crate::import::pick_save_text(title, file, kind, ext, content, done)
                        }));
                    }
                    Err(e) => self.toast(&e),
                }
            }
        });
    }
}
