//! Settings › Data: what is kept here, to bring along, take away or delete.

use super::button_row;
use crate::api::Fetch;
use crate::app::{App, Dialog};
use crate::rows::*;
use crate::store::Settings;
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

fn counted(rows: &[crate::stats::Row]) -> String {
    match rows.chunk_by(|a, b| a.day == b.day).count() {
        0 => "Nothing counted yet".into(),
        days => format!("{} counted", crate::util::count(days, "day")),
    }
}

impl App {
    pub(super) fn tab_data(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        section(ui, &pal, "", "tab-data", |ui| {
            let busy = self.import_job.is_some();
            let subs = self.store.data.subs.len();
            let mut job: Option<Save> = None;

            let b = action_row(
                ui,
                "Subscriptions",
                About::Now(&if busy {
                    "Working…".to_string()
                } else {
                    count(subs, "channel")
                }),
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
            if button_row(ui, "Playlists", About::Now(&have), export, &pal) {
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
        section(ui, &pal, "History", "tab-data-kept", |ui| {
            if button_row(
                ui,
                "Watch and search history",
                "",
                (Some(ICON_DELETE.outlined()), "Clear", Tone::Danger),
                &pal,
            ) {
                self.ask.dialog = Some(Dialog::ClearHistory);
            }
        });
        section(ui, &pal, "Stats", "tab-stats", |ui| {
            toggle_row(
                ui,
                "Count what I watch",
                "Kept only on this computer",
                &mut s.stats,
                &pal,
            );
            let b = action_row(
                ui,
                "Stats",
                About::Now(&counted(&self.store.data.stats)),
                &[
                    (Some(ICON_BAR_CHART), "Open", Tone::Soft),
                    (Some(ICON_DELETE.outlined()), "Delete", Tone::Danger),
                ],
                &pal,
            );
            if b[0].clicked() {
                self.acts.push(Act::Go(Route::Stats));
            }
            if b[1].clicked() {
                self.ask.dialog = Some(Dialog::ClearStats);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_are_counted_in_days() {
        let row = |day| crate::stats::Row {
            day,
            ..Default::default()
        };
        assert_eq!(counted(&[]), "Nothing counted yet");
        assert_eq!(counted(&[row(5), row(5)]), "1 day counted");
        assert_eq!(counted(&[row(5), row(5), row(9)]), "2 days counted");
    }
}
