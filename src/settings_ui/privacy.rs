//! Settings › Privacy, with what can be taken along.

use super::{button_row, word_row};
use crate::api::Fetch;
use crate::app::{note, App, Dialog};
use crate::rows::*;
use crate::store::Settings;
use crate::theme::Pal;
use crate::util::count;
use crate::widgets::*;
use eframe::egui::Ui;
use egui_material_icons::icons::*;

/// A file to save.
struct Save {
    /// What the window that asks where says.
    title: &'static str,
    file: &'static str,
    /// Its kind and ending.
    kind: (&'static str, &'static str),
    content: Result<String, String>,
    /// What to say when it is saved.
    done: &'static str,
}

const JSON: (&str, &str) = ("JSON", "json");

const YOUTUBE: &str = "youtube";
const SERVER: &str = "server";

/// Who learns what, with the choice of where videos come from.
fn source_note(direct: bool, proxy: bool) -> &'static str {
    match (direct, proxy) {
        (true, false) => "Works without a server. YouTube sees your internet address and what you search and watch, but no account.",
        (true, true) => "Works without a server. YouTube sees your proxy's address and what is searched and watched, but no account.",
        (false, _) => "Your Invidious server asks YouTube, and this app asks your server",
    }
}

/// What a server may leave to YouTube.
fn server_rows(ui: &mut Ui, s: &mut Settings, pal: &Pal) {
    toggle_row(
        ui,
        "Stream through your server",
        "YouTube is asked by your server and not by this app. If the server can't give a video, you are asked first.",
        &mut s.through_server,
        pal,
    );
    toggle_row(
        ui,
        "Never contact YouTube directly",
        "What your server can't give doesn't play, and you aren't asked. Downloads still go to YouTube.",
        &mut s.strict_server_only,
        pal,
    );
}

impl App {
    pub(super) fn tab_privacy(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Privacy", "tab-privacy", |ui| {
            let mut from = if s.direct() { YOUTUBE } else { SERVER }.to_string();
            word_row(
                ui,
                "source",
                "Where videos come from",
                source_note(s.direct(), !s.proxy.trim().is_empty()),
                &[(YOUTUBE, "YouTube"), (SERVER, "Own server")],
                &mut from,
                &pal,
            );
            if (from == YOUTUBE) != s.direct() {
                s.come_from_youtube(from == YOUTUBE);
            }
            if !s.direct() {
                server_rows(ui, s, &pal);
            }
            toggle_row(
                ui,
                "Save watch and search history",
                "Kept on this computer only. Turned off, nothing new is added, and what is there stays until you clear it.",
                &mut s.keep_history,
                &pal,
            );
            toggle_row(
                ui,
                "Search suggestions",
                if s.direct() {
                    "Sends the letters you type to YouTube while you type"
                } else {
                    "Sends the letters you type to your server while you type"
                },
                &mut s.search_suggestions,
                &pal,
            );
            note(
                ui,
                if s.direct() {
                    "SponsorBlock and DeArrow, Discord and the check for new versions ask others, and have switches of their own."
                } else {
                    "These are about your server and YouTube. SponsorBlock and DeArrow, Discord and the check for new versions ask others, and have switches of their own. A server on this computer uses your own internet address."
                },
                &pal,
            );
        });

        ui.add_space(16.0);
        self.password_card(ui, s);

        ui.add_space(16.0);
        self.data_card(ui);
    }

    /// What is kept here, to bring along, take away or delete.
    fn data_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        panel_card(ui, &pal, "Your data", "tab-data", |ui| {
            let busy = self.import_job.is_some();
            let subs = self.store.data.subs.len();
            let mut job: Option<Save> = None;

            let b = action_row(
                ui,
                "Subscriptions",
                &if busy {
                    "Working…".to_string()
                } else {
                    format!(
                        "{}. Import also takes playlists and history.",
                        count(subs, "channel")
                    )
                },
                &[
                    (Some(ICON_UPLOAD_FILE.outlined()), "Import", Tone::Soft),
                    (Some(ICON_DOWNLOAD), "Export", Tone::Soft),
                ],
                &pal,
            );
            if b[0].clicked() && !busy {
                self.acts.push(Act::Import);
            }
            dropdown(&b[1], 260.0, &pal, |ui| {
                if menu_item(ui, None, "For other apps (OPML)", &pal) {
                    job = Some(Save {
                        title: "Export subscriptions (OPML)",
                        file: "hometube-subscriptions.opml",
                        kind: ("OPML", "opml"),
                        content: Ok(crate::import::export_opml(&self.store.data.subs)),
                        done: "Subscriptions exported as OPML",
                    });
                }
                if menu_item(ui, None, "For HomeTube (JSON)", &pal) {
                    job = Some(Save {
                        title: "Export subscriptions (JSON)",
                        file: "hometube-subscriptions.json",
                        kind: JSON,
                        content: crate::import::export_subs_json(&self.store.data.subs),
                        done: "Subscriptions exported as JSON",
                    });
                }
            });
            let export = (Some(ICON_DOWNLOAD), "Export", Tone::Soft);
            let have = count(self.store.data.lists.len(), "playlist");
            if button_row(ui, "Playlists", &have, export, &pal) {
                job = Some(Save {
                    title: "Export playlists (JSON)",
                    file: "hometube-playlists.json",
                    kind: JSON,
                    content: crate::import::export_playlists_json(&self.store.data.lists),
                    done: "Playlists exported",
                });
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
                job = Some(Save {
                    title: "Backup HomeTube profile",
                    file: "hometube-backup.json",
                    kind: JSON,
                    content: crate::import::export_backup_json(&self.store.data),
                    done: "Profile backup saved",
                });
            }
            if button_row(
                ui,
                "Watch and search history",
                "Kept only on this computer",
                (Some(ICON_DELETE.outlined()), "Clear", Tone::Danger),
                &pal,
            ) {
                self.ask.dialog = Some(Dialog::ClearHistory);
            }

            if let Some(save) = job.filter(|_| !busy) {
                match save.content {
                    Ok(content) => {
                        self.import_job = Some(Fetch::run(ui.ctx(), move || {
                            let (kind, ending) = save.kind;
                            crate::import::pick_save_text(
                                save.title, save.file, kind, ending, content, save.done,
                            )
                        }));
                    }
                    Err(e) => self.toast(&e),
                }
            }
        });
    }
}
