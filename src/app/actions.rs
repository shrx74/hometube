//! Carrying out what the pages ask for.

use super::App;
use super::{Conn, Dialog, Entry};
use crate::api::*;
use crate::downloads::{self};
use crate::net::Rule;
use crate::subtitles::{clean_lang, fetch_subtitle};
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self};
use std::path::PathBuf;

impl App {
    pub fn toast(&mut self, text: &str) {
        self.said.undo = None;
        self.said.toast = Some((text.into(), -1.0));
    }

    /// After something was taken off Watch later, says so and offers to put it back.
    pub(super) fn offer_undo(&mut self) {
        let Some(r) = self.store.removed.take() else {
            return;
        };
        let msg = match (&r.video, r.notes.len()) {
            (None, _) => "Note deleted".to_string(),
            (_, 0) => "Removed from Watch later".to_string(),
            (_, n) => format!("Removed from Watch later, with {}", count(n, "note")),
        };
        self.toast(&msg);
        self.said.undo = Some(r);
    }

    /// Not while something is being brought already.
    fn ask_what_to_bring(&mut self) {
        if self.import_job.is_none() {
            self.ask.dialog = Some(Dialog::Bring(crate::bring::freetube()));
        }
    }

    pub fn carry_out(&mut self, ctx: &egui::Context) {
        for act in std::mem::take(&mut self.acts) {
            match act {
                act @ (Act::InTab(..)
                | Act::InNewTab(_)
                | Act::NewTab
                | Act::InWindow(_)
                | Act::TabToWindow(_)
                | Act::ShowTab(_)
                | Act::CloseTab(_)
                | Act::RefreshTab(_)
                | Act::PinTab(_)) => self.tab_act(ctx, act),
                Act::Go(r) => self.go(ctx, r),
                Act::PopOut => self.toggle_popout(ctx),
                Act::LookAround => self.ask_look_around(),
                Act::Import => self.ask_what_to_bring(),
                Act::Transcript => self.toggle_transcript(ctx),
                Act::Play {
                    video,
                    queue,
                    title,
                    start,
                } => self.play(ctx, video, queue, title, start),
                Act::Enqueue(v) => self.enqueue(v),
                Act::Subscribe(s) => {
                    let name = s.name.clone();
                    let how = if self.store.toggle_sub(s) {
                        "Subscribed to"
                    } else {
                        "Unsubscribed from"
                    };
                    self.toast(&format!("{how} {name}"));
                }
                Act::Like(v) => {
                    let on = self.store.toggle_liked(&v);
                    self.toast(if on {
                        "Added to Liked videos"
                    } else {
                        "Removed from Liked videos"
                    });
                }
                // Taking it off is said with an "Undo", see `offer_undo`.
                Act::Later(v) => {
                    if self.store.toggle_later(&v) {
                        self.toast("Saved to Watch later");
                    }
                }
                Act::Note(v) => self.write_note(v),
                Act::SaveTo(v) => {
                    self.ask.new_list = false;
                    self.ask.text.clear();
                    self.ask.dialog = Some(Dialog::SaveTo(v));
                }
                Act::Copy(t) => {
                    // A check run leaves the person's clipboard alone.
                    if self.opts.screenshot.is_none() {
                        ctx.copy_text(t);
                    }
                    self.toast("Copied");
                }
                Act::Browser(u) => ctx.open_url(egui::OpenUrl::new_tab(u)),
                Act::Resolve(u) => {
                    let api = self.api.clone();
                    let tab = self.tabs.all[self.tabs.here].id;
                    let job = Fetch::run(ctx, move || api.resolve_channel(&u));
                    self.search.resolving = Some((tab, job));
                }
                Act::ForgetSeen(id) => {
                    self.store.forget_seen(&id);
                }
                Act::RemoveFrom(list, id) => {
                    self.store.remove_from_saved(&list, &id);
                }
                Act::NewList => {
                    self.ask.text.clear();
                    self.ask.dialog = Some(Dialog::NewList(None));
                }
                Act::RenameList(id, current) => {
                    self.ask.text = current;
                    self.ask.dialog = Some(Dialog::RenameList(id));
                }
                Act::DeleteList(id) => self.ask.dialog = Some(Dialog::DeleteList(id)),
                Act::ReorderInList(list_id, from, to) => {
                    self.store.reorder_in_list(&list_id, from, to);
                }
                Act::SaveRemotePlaylist(name, videos) => {
                    let name = match name.trim() {
                        "" => "Saved playlist",
                        name => name,
                    };
                    let (_, new, merged) = self.store.save_remote_playlist(name, videos);
                    self.toast(&playlist_saved(name, new, merged));
                }
                Act::SaveQueueAsPlaylist(name, videos) => {
                    let name = queue_name(name, videos.len());
                    self.store.new_list_with_videos(&name, videos);
                    self.toast(&format!("Saved queue as \"{name}\""));
                }
                Act::MarkWatched(v, watched) => {
                    self.store.set_watched(&v, watched);
                    self.toast(if watched {
                        "Marked as watched"
                    } else {
                        "Marked as unwatched"
                    });
                }
                Act::HideChannel(id, name) => {
                    self.store.block_channel(&id, &name);
                    self.toast(&format!("Hid channel {name}"));
                }
                Act::OpenExternal { url, title, pos } => self.open_elsewhere(&url, &title, pos),
                Act::ToggleSponsorAllow(id, name) => {
                    let on = self.store.toggle_sponsor_allow(&id, &name);
                    self.toast(&if on {
                        format!("Sponsor parts from {name} are no longer skipped")
                    } else {
                        format!("Sponsor parts from {name} are skipped again")
                    });
                }
                Act::SwitchProfile(pid) => {
                    self.store.data.settings.active_profile = pid;
                    self.store.touch();
                    self.feed.videos = Load::Idle;
                    self.feed.refresh = None;
                    self.feed.cached.clear();
                }
                Act::SwitchAccount(aid) => self.switch_account(ctx, &aid),
                Act::OpenSettingsTab(tab) => {
                    self.prefs.tab = tab;
                    if tab == 4 {
                        self.refresh_account_counts();
                    }
                    self.go(ctx, Route::Settings);
                }
                Act::ScreenshotVideo => self.take_video_screenshot(ctx),
                Act::SaveSubtitles => self.save_subtitles(ctx),
                Act::Reload => self.reload(),
                Act::Seek(t) => self.seek_to(t),
                Act::Download(videos, title) => self.ask_download(ctx, videos, title),
                Act::Reveal(path) => self.reveal(&path),
                Act::GetExtension => self.get_extension(),
                Act::Tidy(t) => self.tidy(ctx, t),
                Act::DeleteFile(path) => {
                    let ask = downloads::delete_question(&self.download_root(), &path);
                    self.ask.dialog = Some(Dialog::DeleteFile(path, ask));
                }
            }
        }
    }

    fn play(
        &mut self,
        ctx: &egui::Context,
        mut video: Video,
        queue: Vec<Video>,
        title: String,
        start: Option<f64>,
    ) {
        self.find_moved(&mut video);
        // Without the server, a downloaded copy is as good as the original.
        if matches!(self.server.conn, Conn::Down(_)) {
            if let Some(i) = self.downloads.library.find(&video.id) {
                if downloads::local_path(&video.id).is_none() {
                    video = i.video;
                }
            }
        }
        let id = video.id.clone();
        let open = self.playing.watch.as_ref().map(|w| &w.video.id);
        if open == Some(&id) && queue.is_empty() {
            if let Some(t) = start {
                self.seek_to(t);
            }
        } else {
            self.open_video(ctx, video, queue, title, start);
        }
        self.go(ctx, Route::Watch(id));
    }

    fn reveal(&mut self, path: &std::path::Path) {
        if self.opts.screenshot.is_none() {
            if let Err(e) = downloads::reveal(path) {
                self.toast(&e);
            }
        }
    }

    /// Saves the browser extension and says what to do with it.
    fn get_extension(&mut self) {
        // A run that was told where downloads go puts nothing anywhere else.
        let told = self.opts.download_dir.clone();
        match crate::extension::save(&told.unwrap_or_else(downloads::downloads_folder)) {
            Ok(path) => self.ask.dialog = Some(Dialog::Extension(path)),
            Err(e) => self.toast(&e),
        }
    }

    /// Opens a video in the player the person set up for that.
    fn open_elsewhere(&mut self, url: &str, title: &str, pos: f64) {
        let st = &self.store.data.settings;
        let player = st.ext_player.clone();
        let open = self.playing.watch.as_ref().map(|w| &w.video.id);
        let is_local = std::path::Path::new(url).is_absolute()
            || open.is_some_and(|id| downloads::local_path(id).is_some());
        let root = self.download_root();
        // Opening it there is a choice of its own, like a download.
        let rule = Rule::agreed(st);
        let done = crate::mpv::launch_external(
            &player,
            &st.ext_player_args,
            url,
            title,
            pos,
            is_local.then_some(root.as_path()),
            &rule,
        );
        match done {
            Ok(()) => {
                if let Some(e) = &self.playing.engine {
                    e.set_paused(true);
                }
                self.toast(&format!("Opened in {player}"));
            }
            Err(e) => self.toast(&e),
        }
    }

    /// Saves the subtitles of the open video into a file the person chooses: those on screen,
    /// else the chosen ones, else some that are there.
    fn save_subtitles(&mut self, ctx: &egui::Context) {
        if self.import_job.is_some() {
            self.toast("A file dialog is already open");
            return;
        }
        let Some(w) = &self.playing.watch else {
            return;
        };
        let title = match w.video.title.as_str() {
            "" => "subtitles",
            title => title,
        };
        let name = downloads::clean_name(title);
        if let Some(shown) = &w.sub_active {
            let (path, lang) = (shown.path.clone(), clean_lang(&shown.lang));
            self.write_subtitles(ctx, &name, &lang, move || Ok(path));
            return;
        }
        let there = w.details.ready().map_or(&[][..], |d| &d.captions);
        let chosen = w.caption.and_then(|i| there.get(i));
        if w.is_local {
            let Some(c) = chosen.or(there.first()) else {
                self.toast("This video has no subtitles");
                return;
            };
            let (path, lang) = (PathBuf::from(&c.url), clean_lang(&c.lang));
            self.write_subtitles(ctx, &name, &lang, move || Ok(path));
            return;
        }
        let lang = clean_lang(match chosen {
            Some(c) => &c.lang,
            None => &self.store.data.settings.caption_lang,
        });
        let (id, there) = (w.video.id.clone(), there.to_vec());
        let (api, dl) = (self.api.clone(), self.downloads.clone());
        let allow_ytdlp = self.downloads.allowed && self.may_ask_youtube();
        let cache = self.sub_cache_dir();
        self.toast("Fetching subtitles…");
        let wanted = lang.clone();
        self.write_subtitles(ctx, &name, &lang, move || {
            fetch_subtitle(&api, &dl, &cache, &id, &wanted, &there, allow_ytdlp).map(|r| r.path)
        });
    }

    /// Asks where to, once `find` has come up with the subtitles.
    fn write_subtitles(
        &mut self,
        ctx: &egui::Context,
        name: &str,
        lang: &str,
        find: impl FnOnce() -> Result<PathBuf, String> + Send + 'static,
    ) {
        let file = format!("{name}.{lang}.srt");
        self.import_job = Some(Fetch::run(ctx, move || {
            let srt = crate::subtitles::read_as_srt(&find()?)?;
            crate::import::pick_save_text(
                "Save subtitles",
                &file,
                "SubRip subtitles",
                "srt",
                srt,
                "Subtitles saved",
            )
        }));
    }

    /// Asks for the page again; what was chosen on it stays.
    fn reload(&mut self) {
        self.tabs.next_key += 1;
        let mut e = Entry {
            key: self.tabs.next_key,
            route: Some(self.route()),
            tab: self.tabs.now.tab,
            sort: self.tabs.now.sort,
            filters: self.tabs.now.filters.clone(),
            ..Default::default()
        };
        self.fill(&mut e);
        self.tabs.now = e;
    }
}

/// What to say after somebody else's playlist was saved. `merged` is when it was here already.
fn playlist_saved(name: &str, new: usize, merged: bool) -> String {
    match (merged, new) {
        (true, 0) => format!("\"{name}\" is already up to date"),
        (true, n) => format!("Added {n} new videos to \"{name}\""),
        (false, n) => format!("Saved \"{name}\" ({n} videos)"),
    }
}

/// What a queue is called as a playlist: its own name if it has one.
fn queue_name(name: String, videos: usize) -> String {
    if name.trim().is_empty() || name == "Queue" {
        format!("Queue ({videos})")
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_a_playlist_again_says_what_is_new() {
        assert_eq!(playlist_saved("A", 3, false), "Saved \"A\" (3 videos)");
        assert_eq!(playlist_saved("A", 2, true), "Added 2 new videos to \"A\"");
        assert_eq!(playlist_saved("A", 0, true), "\"A\" is already up to date");
        // An empty playlist that is new is still new.
        assert_eq!(playlist_saved("A", 0, false), "Saved \"A\" (0 videos)");
    }

    #[test]
    fn a_queue_without_a_name_says_how_long_it_is() {
        assert_eq!(queue_name("Queue".into(), 4), "Queue (4)");
        assert_eq!(queue_name("  ".into(), 1), "Queue (1)");
        assert_eq!(queue_name("Rainy days".into(), 4), "Rainy days");
    }
}
