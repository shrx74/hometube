//! The Downloads tab, the window that asks how to save a video, and its part of the settings.

mod choices;
mod folders;
mod jobs;
mod page;
mod settings;
mod sheet;

use crate::api::*;
use crate::app::{cx, note, text_field, App};
use crate::downloads::{
    self, bytes_text, Batch, BatchSummary, DlOptions, Job, News, Probe, Rules, State,
};
use crate::rows::*;
use crate::store::Settings;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Id, Rect, Sense, Stroke, Ui, UiBuilder};
use egui_material_icons::{icons::*, MaterialIcon};
use std::collections::HashSet;
use std::path::PathBuf;

use choices::{options_form, Row};
pub use folders::folder_route;
pub use sheet::Sheet;

fn can_be_saved(v: &Video) -> bool {
    is_id(&v.id) && !v.live && !v.upcoming
}

/// What to say once a playlist is in the queue.
fn queued_words(title: &str, s: BatchSummary) -> String {
    let queued = count(s.queued, "video");
    match (s.queued, s.skipped) {
        (0, _) => format!("Everything in \"{title}\" is already downloaded or in the list."),
        (_, 0) => format!("Queued {queued}"),
        (_, skipped) => format!("Queued {queued} ({skipped} already saved or in the list)"),
    }
}

impl App {
    pub fn download_root(&self) -> PathBuf {
        crate::app::chosen_download_root(&self.opts, &self.store.data.settings)
    }

    /// Opens the download window, or starts at once if the person prefers that.
    pub fn ask_download(&mut self, ctx: &egui::Context, videos: Vec<Video>, title: String) {
        let videos: Vec<Video> = videos
            .iter()
            .map(downloads::online)
            .filter(can_be_saved)
            .collect();
        if videos.is_empty() {
            self.toast("Live and upcoming videos can't be downloaded yet");
            return;
        }
        let mut opts = self.store.data.settings.dl.clone();
        if !self
            .download_root()
            .join(downloads::clean_folder(&opts.into))
            .is_dir()
        {
            opts.into.clear();
        }
        if !self.store.data.settings.dl_ask {
            self.start_downloads(videos, opts, &title, true);
            return;
        }
        let probe = if videos.len() == 1 && self.downloads.allowed {
            let (d, id) = (self.downloads.clone(), videos[0].id.clone());
            Load::start(ctx, move || d.probe(&id))
        } else {
            Load::Idle
        };
        self.saving.sheet = Some(Sheet {
            videos,
            title,
            opts,
            probe,
            more: false,
            remember: false,
            skip_existing: true,
            problem: String::new(),
            new_folder: None,
        });
    }

    fn start_downloads(
        &mut self,
        videos: Vec<Video>,
        opts: DlOptions,
        title: &str,
        skip_existing: bool,
    ) {
        if !self.downloads.allowed {
            self.toast("Downloads are off during a check");
            return;
        }
        let root = self.download_root();
        if videos.len() > 1 {
            let added = self
                .downloads
                .add_batch(videos, opts, root, title, skip_existing);
            match added {
                Ok(s) => self.toast(&queued_words(title, s)),
                Err(e) => self.toast(&e),
            }
            return;
        }
        let Some(v) = videos.into_iter().next() else {
            return;
        };
        let into = opts.into.clone();
        match self.downloads.add(v, opts, root, &into) {
            Ok(()) => self.toast("Download started. See it in Downloads"),
            Err(e) => self.toast(&e),
        }
    }

    /// Once per frame: takes in what the background work has to say.
    pub fn tick_downloads(&mut self) {
        let rules = Rules::of(&self.store.data.settings);
        if self.saving.rules != rules {
            self.saving.rules = rules.clone();
            self.downloads.set_rules(rules);
        }
        let root = self.download_root();
        while let Some(n) = self.downloads.news() {
            match n {
                News::Done(title) => {
                    self.downloads.library.look(&root, 0);
                    self.toast(&format!("Downloaded {title}"));
                }
                News::Failed(title) => {
                    let name = if title.is_empty() { "A video" } else { &title };
                    self.toast(&format!("{name} didn't download. See Downloads"));
                }
            }
        }
        // Files may have been moved while another profile was open.
        let items = self.downloads.library.items();
        if !std::sync::Arc::ptr_eq(&items, &self.saving.followed) {
            let there: HashSet<&str> = items.iter().map(|i| &*i.video.id).collect();
            let gone = self.store.files().any(|id| !there.contains(id));
            if gone {
                self.follow_moved();
            }
            self.saving.followed = items;
        }
        if let Some(r) = self.saving.pick.as_ref().and_then(|p| p.take()) {
            self.saving.pick = None;
            match r {
                Ok(p) => {
                    self.store.data.settings.download_dir = p.to_string_lossy().into_owned();
                    self.store.touch();
                    self.downloads.library.look(&p, 0);
                    self.toast("Downloads go to the new folder from now on");
                }
                Err(e) if !e.is_empty() => self.toast(&e),
                Err(_) => {}
            }
        }
        if let Some(r) = self.saving.update.as_ref().and_then(|p| p.take()) {
            self.saving.update = None;
            match r {
                Ok(v) => self.toast(&format!("The downloader is up to date ({v})")),
                Err(e) => self.toast(&e),
            }
        }
        if let Some(r) = self.saving.list.as_ref().and_then(|p| p.take()) {
            self.saving.list = None;
            match r {
                Ok(p) => self.acts.push(Act::Download(p.videos, p.title)),
                Err(e) => self.toast(&e),
            }
        }
        if let Some(s) = &mut self.saving.sheet {
            s.probe.poll();
        }
    }

    pub fn change_download_folder(&mut self, ctx: &egui::Context) {
        if self.saving.pick.is_none() {
            let now = self.download_root();
            self.saving.pick = Some(Fetch::run(ctx, move || downloads::choose_folder(&now)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_and_upcoming_videos_are_not_downloaded() {
        let v = Video {
            id: "jNQXAC9IVRw".into(),
            ..Default::default()
        };
        assert!(can_be_saved(&v));
        let live = true;
        assert!(!can_be_saved(&Video { live, ..v.clone() }));
        let upcoming = true;
        assert!(!can_be_saved(&Video { upcoming, ..v }));
        assert!(!can_be_saved(&Video::default()));
    }

    #[test]
    fn a_queued_playlist_says_what_was_left_out() {
        let words = |queued, skipped| queued_words("List", BatchSummary { queued, skipped });
        assert_eq!(words(2, 0), "Queued 2 videos");
        assert_eq!(
            words(1, 3),
            "Queued 1 video (3 already saved or in the list)"
        );
        assert_eq!(
            words(0, 3),
            "Everything in \"List\" is already downloaded or in the list."
        );
    }
}
