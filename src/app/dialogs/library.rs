//! Windows about the library as a whole: damage, backups, imports and deleting.

use super::{either, note, note_of, one, text_field, title, two, App, Dialog, Then, WIDE};
use crate::api::Load;
use crate::db::Trouble;
use crate::downloads;
use crate::import::Sifted;
use crate::store::{Data, Sub};
use crate::theme::*;
use crate::util::*;
use eframe::egui::{self, Ui};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

impl App {
    /// The library can't be used. `copy` is the newest backup and its day.
    pub(super) fn tell_closed(
        &mut self,
        ui: &mut Ui,
        why: &Trouble,
        copy: Option<&(PathBuf, String)>,
    ) -> Then {
        let pal = self.pal;
        let (heading, words) = closed_words(why, &self.store.data);
        title(ui, heading, &pal);
        note(ui, &words, &pal);
        if self.store.proxy_lost() {
            ui.add_space(8.0);
            note(ui, "Your settings can't be read either, so HomeTube connects to nothing until you have checked the proxy in Settings.", &pal);
        }
        let Some(go_on) = way_on(why) else {
            return if one(ui, "OK", &pal) {
                Then::Close
            } else {
                Then::Stay
            };
        };
        let mut then = Then::Stay;
        if let Some((path, day)) = copy {
            if one(ui, &format!("Use the backup from {day}"), &pal) {
                then = Then::Mend(Some(path.clone()));
            }
        }
        match either(ui, "Not now", go_on, &pal) {
            Some(true) => Then::Mend(None),
            Some(false) if matches!(then, Then::Stay) => Then::Close,
            _ => then,
        }
    }

    pub(super) fn ask_restore(&mut self, ui: &mut Ui, data: &Data, sifted: &Sifted) -> Then {
        let pal = self.pal;
        title(ui, "Replace your library?", &pal);
        for line in restore_words(&self.store.data, data, sifted) {
            note(ui, &line, &pal);
            ui.add_space(8.0);
        }
        note(
            ui,
            "All of it is replaced, and most settings too. A copy of what you have now goes into the \"backups\" folder in HomeTube's folder. It can be restored like this one.",
            &pal,
        );
        match two(ui, "Replace", true, &pal) {
            Some(true) => Then::Restore(Box::new(data.clone()), sifted.kept.join(", ")),
            Some(false) => Then::Close,
            None => Then::Stay,
        }
    }

    pub(super) fn ask_import(&mut self, ui: &mut Ui, subs: &[Sub]) -> Then {
        let pal = self.pal;
        let channels = count(subs.len(), "channel");
        title(ui, &format!("Import {channels}"), &pal);
        note(
            ui,
            "They are added to your subscriptions. Type a name to put them in a new group as well.",
            &pal,
        );
        ui.add_space(10.0);
        let hint = "New group (optional)";
        text_field(ui, &mut self.ask.text, hint, WIDE, &pal);
        let Some(yes) = two(ui, "Import", true, &pal) else {
            return Then::Stay;
        };
        if yes {
            let name = self.ask.text.trim().to_string();
            let group = if name.is_empty() {
                // The one that is chosen, if there is one.
                Some(self.store.data.settings.active_profile.clone()).filter(|id| !id.is_empty())
            } else {
                Some(self.make_group(&name))
            };
            let added = self
                .store
                .merge_imported_subs(subs.to_vec(), group.as_deref());
            self.feed.videos = Load::Idle;
            self.toast(&format!("Added {}", count(added, "new subscription")));
        }
        Then::Close
    }

    pub(super) fn ask_clear_history(&mut self, ui: &mut Ui) -> Then {
        let pal = self.pal;
        title(ui, "Clear history?", &pal);
        note(
            ui,
            "This removes every watched video, where you stopped in it, and your past searches.",
            &pal,
        );
        let Some(yes) = two(ui, "Clear history", true, &pal) else {
            return Then::Stay;
        };
        if yes {
            self.store.clear_history();
            self.img.clear_cache();
            if !crate::subtitles::clear_cache(&self.sub_cache_dir()) {
                self.toast(crate::subtitles::NOT_CLEARED);
            }
        }
        Then::Close
    }

    pub(super) fn ask_delete_file(&mut self, ui: &mut Ui, path: &Path, ask: &str) -> Then {
        let pal = self.pal;
        title(ui, "Delete this file?", &pal);
        // It names every file that goes, so it is never cut off early.
        note_of(ui, ask, 24, &pal);
        let Some(yes) = two(ui, "Delete file", true, &pal) else {
            return Then::Stay;
        };
        if yes {
            let root = self.download_root();
            // A file that is playing is let go first.
            let id = format!("{}{}", downloads::FILE, path.display());
            self.close_everywhere(ui.ctx(), &id);
            match downloads::delete(&root, path) {
                Ok(()) => self.toast("File deleted"),
                Err(e) => self.toast(&e),
            }
            self.downloads.library.look(&root, 0);
        }
        Then::Close
    }

    /// Says so if the library that was just opened can't be used.
    pub(in crate::app) fn look_at_library(&mut self) {
        if let Some(why) = self.store.closed() {
            self.ask.dialog = Some(Dialog::Closed(why.clone(), self.store.newest_copy()));
        }
    }

    /// Says when saving stops working, now and then while it doesn't, and when it does again.
    pub(in crate::app) fn tell_saving(&mut self) {
        if let Some(why) = self.store.lost() {
            self.toast(&format!("Something couldn't be saved: {why}"));
        }
        match (self.store.trouble(), self.said.told_unsaved) {
            (Some(why), told) => {
                if told.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
                    self.said.told_unsaved = Some(Instant::now());
                    self.toast(&format!(
                        "HomeTube can't save at the moment: {why}. It keeps trying, so leave it open."
                    ));
                }
            }
            (None, Some(_)) => {
                self.said.told_unsaved = None;
                self.toast("Everything is saved again");
            }
            (None, None) => {}
        }
    }

    /// Puts a backup in the library's place. `kept` names the settings that didn't change.
    pub(super) fn restore(&mut self, ctx: &egui::Context, data: Data, kept: &str) {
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

    /// Saves again after the library couldn't be used: into a copy, or with what is left.
    pub(super) fn mend(&mut self, ctx: &egui::Context, copy: Option<&Path>) {
        let before = self.store.data.settings.clone();
        let done = self.store.mend(copy);
        self.keep_tabs_again();
        self.adopt_settings(ctx, &before);
        match done {
            Ok(()) => self.toast("Your library is saved again"),
            Err(e) => self.toast(&e),
        }
    }
}

/// What happened to the library. It stays until it is closed.
pub(super) fn tell_notes(ui: &mut Ui, notes: &[String], pal: &Pal) -> Then {
    title(ui, "About your library", pal);
    for n in notes {
        note(ui, n, pal);
        ui.add_space(8.0);
    }
    if one(ui, "OK", pal) {
        Then::Close
    } else {
        Then::Stay
    }
}

/// What is the matter with a library that can't be used, and what can be done.
fn closed_words(why: &Trouble, data: &Data) -> (&'static str, String) {
    match why {
        Trouble::Blocked(e) => (
            "Your library can't be opened",
            format!("Nothing is saved this time, because {e}. Check that the disk isn't full or read-only, then restart HomeTube."),
        ),
        Trouble::NoLock => (
            "Your library can't be opened",
            "It is encrypted, but \"lock.json\" is missing from HomeTube's folder. Without that file no password opens it. Put it back if you have a copy, then restart HomeTube. Nothing is saved this time.".into(),
        ),
        Trouble::Newer => (
            "This library is from a newer HomeTube",
            "This version would damage it, so it only shows what it can read, and nothing is saved. Get the newest HomeTube to go on.".into(),
        ),
        Trouble::Missing => (
            "Your library is gone",
            "Its file isn't in HomeTube's folder any more, but there are backups. You can use the newest one or begin with an empty library. Until you choose, nothing is saved.".into(),
        ),
        Trouble::Damaged => {
            let left = crate::import::contents(data);
            (
                "Your library is damaged",
                format!("Its file can't be read completely. What is left: {left}. You can go on with that. The damaged file is kept in the \"backups\" folder in HomeTube's folder. Until you choose, nothing is saved."),
            )
        }
    }
}

/// The button that saves again without a backup. Only where that can't destroy a library that is
/// still good.
fn way_on(why: &Trouble) -> Option<&'static str> {
    match why {
        Trouble::Damaged => Some("Keep what's left"),
        Trouble::Missing => Some("Begin empty"),
        Trouble::Blocked(_) | Trouble::NoLock | Trouble::Newer => None,
    }
}

/// What there is now, what comes instead, and what of the backup stays out.
fn restore_words(now: &Data, new: &Data, sifted: &Sifted) -> Vec<String> {
    let mut out = vec![
        format!("What you have now: {}.", crate::import::contents(now)),
        format!("What the backup has: {}.", crate::import::contents(new)),
    ];
    if sifted.unread > 0 {
        let n = count(sifted.unread, "thing");
        out.push(format!("Left out: {n} in it that can't be read."));
    }
    if sifted.left_out > 0 {
        let n = count(sifted.left_out, "file");
        out.push(format!("Left out: {n} outside your download folder."));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_that_is_still_good_is_never_written_over() {
        for why in [
            Trouble::Blocked("the disk is full".into()),
            Trouble::NoLock,
            Trouble::Newer,
        ] {
            assert_eq!(way_on(&why), None, "{why:?}");
            let (_, words) = closed_words(&why, &Data::default());
            assert!(words.contains("othing is saved"), "{words}");
        }
        assert!(way_on(&Trouble::Missing).is_some() && way_on(&Trouble::Damaged).is_some());
    }

    #[test]
    fn a_restore_says_what_stays_out() {
        let (now, new) = (Data::default(), Data::default());
        let words = |unread, left_out| {
            let kept = Vec::new();
            restore_words(
                &now,
                &new,
                &Sifted {
                    kept,
                    left_out,
                    unread,
                },
            )
            .split_off(2)
        };
        assert!(words(0, 0).is_empty());
        assert_eq!(words(1, 0), ["Left out: 1 thing in it that can't be read."]);
        assert_eq!(
            words(0, 2),
            ["Left out: 2 files outside your download folder."]
        );
        assert_eq!(words(3, 1).len(), 2);
    }
}
