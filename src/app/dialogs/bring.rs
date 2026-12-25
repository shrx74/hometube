//! The windows for bringing things from YouTube, FreeTube and others.

use super::{either, note, one, text_field, title, two, App, Then, WIDE};
use crate::api::{Fetch, Load};
use crate::bring::{Added, Brought, Picks};
use crate::import::ImportOutcome;
use crate::util::count;
use crate::widgets::*;
use eframe::egui::Ui;
use egui_material_icons::icons::*;
use std::path::Path;

const TAKEOUT: &str = "https://takeout.google.com/takeout/custom/youtube";

impl App {
    /// The browser extension was saved: how it gets into Firefox.
    pub(super) fn tell_extension(&mut self, ui: &mut Ui, path: &Path) -> Then {
        let pal = self.pal;
        title(ui, "Extension downloaded", &pal);
        let steps = format!(
            "Open Firefox, press {}+O and choose this file. Then press Add.",
            if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Ctrl"
            }
        );
        note(ui, &steps, &pal);
        ui.add_space(8.0);
        note(ui, &path.display().to_string(), &pal);
        match either(ui, "Show in folder", "Done", &pal) {
            None => Then::Stay,
            Some(done) => {
                if !done {
                    self.acts.push(Act::Reveal(path.to_path_buf()));
                }
                Then::Close
            }
        }
    }

    /// Where to bring things from.
    pub(super) fn ask_bring(&mut self, ui: &mut Ui, freetube: Option<&Path>) -> Then {
        let pal = self.pal;
        title(ui, "Bring your things", &pal);
        note(
            ui,
            "Channels, groups, playlists and watch history are added to this profile. Nothing you have here is replaced.",
            &pal,
        );
        ui.add_space(8.0);
        let mut then = Then::Stay;
        if let Some(dir) = freetube {
            if menu_item(
                ui,
                Some(ICON_COMPUTER.outlined()),
                "FreeTube on this computer",
                &pal,
            ) {
                let dir = dir.to_path_buf();
                self.import_job = Some(Fetch::run(ui.ctx(), move || {
                    let all = crate::bring::read_freetube(&dir)?;
                    Ok(ImportOutcome::Brought(Box::new(all)))
                }));
                then = Then::Close;
            }
        }
        for (ic, label, folder) in [
            (ICON_UPLOAD_FILE.outlined(), "Choose files", false),
            (ICON_FOLDER_OPEN.outlined(), "Choose a folder", true),
        ] {
            if menu_item(ui, Some(ic), label, &pal) {
                self.import_job = Some(Fetch::run(ui.ctx(), move || {
                    crate::import::pick_things(folder)
                }));
                then = Then::Close;
            }
        }
        ui.add_space(8.0);
        note(
            ui,
            "From YouTube: ask Google Takeout for your data, with the history as JSON. Unpack the ZIP file that comes by mail, then choose its folder here.",
            &pal,
        );
        if menu_item(ui, Some(ICON_OPEN_IN_NEW), "Open Google Takeout", &pal) {
            self.acts.push(Act::Browser(TAKEOUT.into()));
        }
        if one(ui, "Close", &pal) {
            return Then::Close;
        }
        then
    }

    /// What was found, and what of it to add.
    pub(super) fn ask_brought(&mut self, ui: &mut Ui, all: &Brought) -> Then {
        let pal = self.pal;
        title(ui, "Add these?", &pal);
        let p = &mut self.ask.picks;
        for (n, what, on) in found(all, p) {
            if n > 0 && check_line(ui, &count(n, what), None, *on, &pal) {
                *on = !*on;
            }
        }
        let named = all.groups.is_empty() && !all.subs.is_empty() && self.ask.picks.channels;
        if named {
            ui.add_space(8.0);
            let hint = "Put the channels in a group (optional)";
            text_field(ui, &mut self.ask.text, hint, WIDE, &pal);
        }
        for line in remarks(all) {
            ui.add_space(8.0);
            note(ui, &line, &pal);
        }
        ui.add_space(8.0);
        note(
            ui,
            "What you have already stays as it is. A copy of your library is kept from before.",
            &pal,
        );
        let Some(yes) = two(ui, "Add", picked(all, &self.ask.picks), &pal) else {
            return Then::Stay;
        };
        if yes {
            let typed = self.ask.text.trim().to_string();
            let group = if !named {
                None
            } else if typed.is_empty() {
                // The one that is chosen, if there is one.
                self.store.active_profile().map(|p| p.name.clone())
            } else {
                Some(typed)
            };
            match self.store.bring(all, self.ask.picks, group.as_deref()) {
                Ok(added) => {
                    self.keep_tabs_again();
                    self.feed.videos = Load::Idle;
                    self.toast(&said(&added));
                }
                Err(e) => self.toast(&e),
            }
        }
        Then::Close
    }
}

/// Each kind of thing: how many, what it is called, and whether it is picked.
fn found<'a>(all: &Brought, p: &'a mut Picks) -> [(usize, &'static str, &'a mut bool); 4] {
    let lists = all.lists.len() + usize::from(!all.later.is_empty());
    // Groups are made of channels.
    let groups = if p.channels { all.groups.len() } else { 0 };
    [
        (all.subs.len(), "channel", &mut p.channels),
        (groups, "group", &mut p.groups),
        (lists, "playlist", &mut p.lists),
        (all.history.len(), "watched video", &mut p.history),
    ]
}

fn picked(all: &Brought, p: &Picks) -> bool {
    found(all, &mut p.clone())
        .iter()
        .any(|(n, _, on)| *n > 0 && **on)
}

fn remarks(all: &Brought) -> Vec<String> {
    let mut out = all.notes.clone();
    if all.unread > 0 {
        out.push(format!("{} couldn't be read.", count(all.unread, "thing")));
    }
    let nameless = |v: &crate::api::Video| v.title.is_empty();
    if all.lists.iter().any(|l| l.videos.iter().any(nameless)) {
        out.push("Google gives no titles for the videos in playlists. HomeTube looks them up when you open one.".into());
    }
    out
}

fn said(added: &Added) -> String {
    match added.words() {
        w if w.is_empty() => "All of it was here already".into(),
        w => format!("Added {w}"),
    }
}
