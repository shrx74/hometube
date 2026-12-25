//! Doing something with the folders in Downloads.

use super::*;
use crate::app::Dialog;
use crate::downloads::{last, local_path, Finder};
use std::path::Path;

/// What to say before a folder goes with all that is in it.
fn delete_words(name: &str, videos: usize, size: u64) -> String {
    match videos {
        0 => format!("There are no videos in \"{name}\"."),
        n => format!(
            "\"{name}\" has {} in it ({}). {} removed from your computer for good.",
            count(n, "video"),
            bytes_text(size),
            if n == 1 { "It is" } else { "They are" }
        ),
    }
}

impl App {
    pub fn tidy(&mut self, ctx: &egui::Context, what: Tidy) {
        match what {
            Tidy::New(at) => {
                self.ask.text.clear();
                self.ask.dialog = Some(Dialog::NewFolder(at, None));
            }
            Tidy::Rename(at) => {
                self.ask.text = last(&at).into();
                self.ask.dialog = Some(Dialog::RenameFolder(at));
            }
            Tidy::Delete(at) => {
                let items = self.downloads.library.items();
                let all = downloads::below(&items, &at);
                let size = all.iter().fold(0u64, |s, i| s.saturating_add(i.size));
                let ask = delete_words(last(&at), all.len(), size);
                self.ask.dialog = Some(Dialog::DeleteFolder(at, ask));
            }
            Tidy::Missing(at) => self.get_missing(&at),
            Tidy::Move(what) => self.ask.dialog = Some(Dialog::Move(what)),
            Tidy::Put(what, to) => self.put(&what, &to),
        }
        ctx.request_repaint();
    }

    fn get_missing(&mut self, at: &str) {
        let folders = self.downloads.library.folders();
        let Some(f) = folders.iter().find(|f| f.path == at) else {
            return;
        };
        if !self.downloads.allowed {
            self.toast("Downloads are off during a check");
            return;
        }
        let (opts, root) = (self.store.data.settings.dl.clone(), self.download_root());
        let s = self.downloads.add_missing(f, opts, root);
        self.toast(&queued_words(last(at), s));
    }

    /// What is on its way into a folder would come to where that isn't any more.
    fn still_coming(&mut self, at: &str) -> bool {
        let busy = self.downloads.busy_in(&self.download_root(), at);
        if busy {
            self.toast("Something is still downloading into this folder");
        }
        busy
    }

    /// Moves files or a folder, and lets the library know.
    pub fn put(&mut self, what: &Moving, to: &str) {
        let root = self.download_root();
        let place = if to.is_empty() { "Downloads" } else { last(to) };
        match what {
            Moving::Folder(at) => {
                let go = |root: &Path| downloads::move_folder(root, at, to);
                self.change_folder(at, go, &format!("Moved to {place}:"));
            }
            Moving::Files(all) => {
                let mut gone = 0;
                let mut problem = None;
                for f in all {
                    match downloads::move_video(&root, f, to) {
                        Ok(()) => gone += 1,
                        Err(e) => problem = Some(e),
                    }
                }
                match problem {
                    Some(e) if gone == 0 => self.toast(&e),
                    Some(e) => self.toast(&format!("Moved {gone} of {}. {e}", all.len())),
                    None => self.toast(&format!("Moved {} to {place}", count(gone, "video"))),
                }
                self.saving.picked = None;
                self.follow_moved();
                self.downloads.library.look(&root, 0);
            }
        }
    }

    /// Renames or moves a folder, and goes along if it is the one that is open. Says whether it
    /// worked.
    pub fn change_folder(
        &mut self,
        at: &str,
        change: impl FnOnce(&Path) -> Result<String, String>,
        words: &str,
    ) -> bool {
        if self.still_coming(at) {
            return false;
        }
        let root = self.download_root();
        let new = match change(&root) {
            Ok(new) => new,
            Err(e) => {
                self.toast(&e);
                return false;
            }
        };
        self.toast(&format!("{words} \"{}\"", last(&new)));
        // Downloads that go there from now on go to where it is.
        let into = &mut self.store.data.settings.dl.into;
        if let Some(rest) = into
            .strip_prefix(at)
            .filter(|r| r.is_empty() || r.starts_with('/'))
        {
            *into = format!("{new}{rest}");
            self.store.touch();
        }
        self.each_window(|app| {
            let tabs = app.tabs.all.iter_mut().map(|t| &mut t.now);
            for e in tabs.chain([&mut app.tabs.now]) {
                if e.route == Some(Route::Folder(at.into())) {
                    e.route = Some(Route::Folder(new.clone()));
                }
            }
        });
        self.follow_moved();
        self.downloads.library.look(&root, 0);
        true
    }

    pub fn delete_folder(&mut self, ctx: &egui::Context, at: &str) {
        if self.still_coming(at) {
            return;
        }
        let root = self.download_root();
        let items = self.downloads.library.items();
        let all = downloads::below(&items, at);
        // What is playing is let go first.
        for i in &all {
            self.close_everywhere(ctx, &i.video.id);
        }
        let files: Vec<PathBuf> = all.iter().map(|i| i.path.clone()).collect();
        match downloads::delete_folder(&root, at, &files) {
            Ok(true) => self.toast("Folder deleted"),
            Ok(false) => {
                self.toast("The videos are deleted. The folder has other files in it, so it stays")
            }
            Err(e) => self.toast(&e),
        }
        if self.route() == Route::Folder(at.into()) {
            let up = downloads::parent(at);
            self.acts.push(Act::Go(folder_route(up)));
        }
        self.downloads.library.look(&root, 0);
    }

    /// Lets the history, playlists and notes know where files went that were moved, by this
    /// profile or another one.
    pub fn follow_moved(&mut self) {
        let find = Finder::new(&self.download_root());
        self.store.follow_moved(|id| find.now(id));
    }

    /// If this is a file that was moved, says where it is now, and returns true.
    pub fn find_moved(&mut self, video: &mut Video) -> bool {
        if local_path(&video.id).is_none() {
            return false;
        }
        let Some(id) = Finder::new(&self.download_root()).now(&video.id) else {
            return false;
        };
        video.id = id;
        self.follow_moved();
        true
    }
}

pub fn folder_route(at: &str) -> Route {
    match at {
        "" => Route::Downloads,
        _ => Route::Folder(at.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_a_folder_says_how_much_goes() {
        assert!(delete_words("A", 0, 0).contains("no videos"));
        let one = delete_words("A", 1, 2_000_000);
        assert!(
            one.contains("1 video in it (2.0 MB). It is removed"),
            "{one}"
        );
        assert!(delete_words("A", 3, 5).contains("3 videos in it"));
    }
}
