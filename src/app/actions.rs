//! Carrying out what the pages ask for.

use super::App;
use super::{Conn, Dialog, Entry};
use crate::api::*;
use crate::downloads::{self};
use crate::net::Rule;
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

    pub fn carry_out(&mut self, ctx: &egui::Context) {
        for act in std::mem::take(&mut self.acts) {
            match act {
                Act::Go(r) => self.go(ctx, r),
                Act::PopOut => self.toggle_popout(ctx),
                Act::InTab(act, name) => self.open_behind(ctx, *act, name),
                Act::NewTab => self.new_tab(ctx),
                Act::ShowTab(id) => self.select_tab(ctx, id),
                Act::CloseTab(id) => self.close_tab(ctx, id),
                Act::RefreshTab(id) => self.refresh_tab(ctx, id),
                Act::PinTab(id) => self.pin_tab(id),
                Act::Transcript => self.toggle_transcript(ctx),
                Act::Play {
                    mut video,
                    queue,
                    title,
                    start,
                } => {
                    // Without the server, a downloaded copy is as good as the original.
                    if matches!(self.server.conn, Conn::Down(_)) {
                        if let Some(i) = self.downloads.library.find(&video.id) {
                            if downloads::local_path(&video.id).is_none() {
                                video = i.video;
                            }
                        }
                    }
                    let same = self
                        .playing
                        .watch
                        .as_ref()
                        .is_some_and(|w| w.video.id == video.id && queue.is_empty());
                    let id = video.id.clone();
                    if same {
                        if let Some(t) = start {
                            self.seek_to(t);
                        }
                    } else {
                        self.open_video(ctx, video, queue, title, start);
                    }
                    self.go(ctx, Route::Watch(id));
                }
                Act::Enqueue(v) => self.enqueue(v),
                Act::Subscribe(s) => {
                    let name = s.name.clone();
                    let on = self.store.toggle_sub(s);
                    self.toast(&if on {
                        format!("Subscribed to {name}")
                    } else {
                        format!("Unsubscribed from {name}")
                    });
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
                    self.search.resolving = Some(Fetch::run(ctx, move || api.resolve_channel(&u)));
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
                    let label = if name.trim().is_empty() {
                        "Saved playlist".to_string()
                    } else {
                        name.trim().to_string()
                    };
                    let (_, n, merged) = self.store.save_remote_playlist(&label, videos);
                    self.toast(&if merged && n > 0 {
                        format!("Added {n} new videos to \"{label}\"")
                    } else if merged {
                        format!("\"{label}\" is already up to date")
                    } else {
                        format!("Saved \"{label}\" ({n} videos)")
                    });
                }
                Act::SaveQueueAsPlaylist(name, videos) => {
                    let count = videos.len();
                    let label = if name.trim().is_empty() || name == "Queue" {
                        format!("Queue ({count})")
                    } else {
                        name
                    };
                    self.store.new_list_with_videos(&label, videos);
                    self.toast(&format!("Saved queue as \"{label}\""));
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
                Act::OpenExternal { url, title, pos } => {
                    let cmd = self.store.data.settings.ext_player.clone();
                    let args = self.store.data.settings.ext_player_args.clone();
                    let is_local = std::path::Path::new(&url).is_absolute()
                        || self
                            .playing
                            .watch
                            .as_ref()
                            .is_some_and(|w| downloads::local_path(&w.video.id).is_some());
                    let dl_root = self.download_root();
                    let allow_local_root = is_local.then_some(dl_root.as_path());
                    // Opening it there is a choice of its own, like a download.
                    let rule = Rule::agreed(&self.store.data.settings);
                    match crate::mpv::launch_external(
                        &cmd,
                        &args,
                        &url,
                        &title,
                        pos,
                        allow_local_root,
                        &rule,
                    ) {
                        Ok(()) => {
                            if let Some(e) = &self.playing.engine {
                                e.set_paused(true);
                            }
                            self.toast(&format!("Opened in {cmd}"));
                        }
                        Err(e) => self.toast(&e),
                    }
                }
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
                Act::SwitchAccount(aid) => {
                    self.switch_account(ctx, &aid);
                }
                Act::OpenSettingsTab(tab) => {
                    self.prefs.tab = tab;
                    if tab == 4 {
                        self.refresh_account_counts();
                    }
                    self.go(ctx, Route::Settings);
                }
                Act::ScreenshotVideo => {
                    self.take_video_screenshot(ctx);
                }
                Act::SaveSubtitles => {
                    if self.import_job.is_some() {
                        self.toast("A file dialog is already open");
                    } else if let Some(w) = &self.playing.watch {
                        let title = if w.video.title.is_empty() {
                            "subtitles"
                        } else {
                            &w.video.title
                        };
                        let clean_title = downloads::clean_name(title);
                        let pref_lang =
                            crate::subtitles::clean_lang(&self.store.data.settings.caption_lang);
                        if let Some(res) = w.sub_active.clone() {
                            let lang = crate::subtitles::clean_lang(&res.lang);
                            let file_name = format!("{clean_title}.{lang}.srt");
                            self.import_job = Some(Fetch::run(ctx, move || {
                                let srt = crate::subtitles::read_as_srt(&res.path)?;
                                crate::import::pick_save_text(
                                    "Save subtitles",
                                    &file_name,
                                    "SubRip subtitles",
                                    "srt",
                                    srt,
                                    "Subtitles saved",
                                )
                            }));
                        } else if w.is_local {
                            let sidecar = w
                                .caption
                                .and_then(|i| w.details.ready()?.captions.get(i).cloned())
                                .or_else(|| w.details.ready()?.captions.first().cloned());
                            match sidecar {
                                Some(cap) => {
                                    let lang = crate::subtitles::clean_lang(&cap.lang);
                                    let file_name = format!("{clean_title}.{lang}.srt");
                                    let path = PathBuf::from(cap.url);
                                    self.import_job = Some(Fetch::run(ctx, move || {
                                        let srt = crate::subtitles::read_as_srt(&path)?;
                                        crate::import::pick_save_text(
                                            "Save subtitles",
                                            &file_name,
                                            "SubRip subtitles",
                                            "srt",
                                            srt,
                                            "Subtitles saved",
                                        )
                                    }));
                                }
                                None => self.toast("This video has no subtitles"),
                            }
                        } else {
                            let id = w.video.id.clone();
                            let lang = w
                                .caption
                                .and_then(|i| {
                                    w.details.ready()?.captions.get(i).map(|c| c.lang.clone())
                                })
                                .map(|l| crate::subtitles::clean_lang(&l))
                                .unwrap_or(pref_lang);
                            let file_name = format!("{clean_title}.{lang}.srt");
                            let api = self.api.clone();
                            let dl = self.downloads.clone();
                            let allow_ytdlp = self.downloads.allowed && self.may_ask_youtube();
                            let cache = self.sub_cache_dir();
                            let caps = w
                                .details
                                .ready()
                                .map(|d| d.captions.clone())
                                .unwrap_or_default();
                            self.toast("Fetching subtitles…");
                            self.import_job = Some(Fetch::run(ctx, move || {
                                let res = crate::subtitles::fetch_subtitle(
                                    &api,
                                    &dl,
                                    &cache,
                                    &id,
                                    &lang,
                                    &caps,
                                    allow_ytdlp,
                                )?;
                                let srt = crate::subtitles::read_as_srt(&res.path)?;
                                crate::import::pick_save_text(
                                    "Save subtitles",
                                    &file_name,
                                    "SubRip subtitles",
                                    "srt",
                                    srt,
                                    "Subtitles saved",
                                )
                            }));
                        }
                    }
                }
                Act::Reload => {
                    let route = self.route();
                    let (tab, sort, filters) = (
                        self.tabs.now.tab,
                        self.tabs.now.sort,
                        self.tabs.now.filters.clone(),
                    );
                    self.tabs.next_key += 1;
                    let mut e = Entry {
                        key: self.tabs.next_key,
                        route: Some(route),
                        tab,
                        sort,
                        filters,
                        ..Default::default()
                    };
                    self.fill(&mut e);
                    self.tabs.now = e;
                }
                Act::Seek(t) => self.seek_to(t),
                Act::Download(videos, title) => self.ask_download(ctx, videos, title),
                Act::Reveal(path) => {
                    if self.opts.screenshot.is_none() {
                        if let Err(e) = downloads::reveal(&path) {
                            self.toast(&e);
                        }
                    }
                }
                Act::DeleteFile(path) => {
                    let ask = downloads::delete_question(&self.download_root(), &path);
                    self.ask.dialog = Some(Dialog::DeleteFile(path, ask));
                }
            }
        }
    }
}
