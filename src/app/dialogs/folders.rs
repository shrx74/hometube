//! The windows about folders in Downloads.

use super::{note, note_of, title, two, App, Dialog, Then};
use crate::downloads::{self, depth, last, OWN};
use crate::widgets::*;
use eframe::egui::Ui;
use egui_material_icons::icons::*;

impl App {
    pub(super) fn ask_new_folder(&mut self, ui: &mut Ui, at: &str, what: Option<&Moving>) -> Then {
        let Some(yes) = self.ask_name(ui, "New folder", "Choose a name", "Create", true) else {
            return Then::Stay;
        };
        if yes {
            let root = self.download_root();
            match (downloads::new_folder(&root, at, &self.ask.text), what) {
                (Ok(to), Some(what)) => self.put(what, &to),
                (Ok(to), None) => {
                    self.toast(&format!("Folder \"{}\" created", last(&to)));
                    self.downloads.library.look(&root, 0);
                }
                (Err(e), _) => {
                    self.toast(&e);
                    return Then::Stay;
                }
            }
        }
        Then::Close
    }

    pub(super) fn ask_rename_folder(&mut self, ui: &mut Ui, at: &str) -> Then {
        let Some(yes) = self.ask_name(ui, "Rename folder", "Folder name", "Save", false) else {
            return Then::Stay;
        };
        if yes {
            let name = self.ask.text.clone();
            let done = |root: &std::path::Path| downloads::rename_folder(root, at, &name);
            if !self.change_folder(at, done, "Renamed to") {
                return Then::Stay;
            }
        }
        Then::Close
    }

    pub(super) fn ask_delete_folder(&mut self, ui: &mut Ui, at: &str, ask: &str) -> Then {
        let pal = self.pal;
        title(ui, "Delete this folder?", &pal);
        note_of(ui, ask, 12, &pal);
        let Some(yes) = two(ui, "Delete folder", true, &pal) else {
            return Then::Stay;
        };
        if yes {
            self.delete_folder(ui.ctx(), at);
        }
        Then::Close
    }

    /// Where to move something: the folders there are, or a new one.
    pub(super) fn ask_move(&mut self, ui: &mut Ui, what: &Moving) -> Then {
        let pal = self.pal;
        title(ui, "Move to", &pal);
        let library = &self.downloads.library;
        let mut all = downloads::targets(&library.items(), &library.folders());
        if let Moving::Folder(from) = what {
            all.retain(|to| to != from && !to.starts_with(&format!("{from}/")));
            all.retain(|to| depth(to) < OWN);
        }
        let mut chosen = None;
        eframe::egui::ScrollArea::vertical()
            .id_salt("folders")
            .max_height(360.0)
            .show(ui, |ui| {
                if menu_item(ui, Some(ICON_DOWNLOAD), "Downloads", &pal) {
                    chosen = Some(String::new());
                }
                for to in all {
                    let name = to.replace('/', " › ");
                    if menu_item(ui, Some(ICON_FOLDER.outlined()), &name, &pal) {
                        chosen = Some(to);
                    }
                }
            });
        if menu_item(
            ui,
            Some(ICON_CREATE_NEW_FOLDER.outlined()),
            "New folder",
            &pal,
        ) {
            self.ask.text.clear();
            self.ask.dialog = Some(Dialog::NewFolder(String::new(), Some(what.clone())));
            return Then::Close;
        }
        if let Some(to) = chosen {
            self.put(what, &to);
            return Then::Close;
        }
        ui.add_space(8.0);
        note(
            ui,
            "Where you stopped, playlists and notes stay with them.",
            &pal,
        );
        if super::one(ui, "Cancel", &pal) {
            return Then::Close;
        }
        Then::Stay
    }
}
