//! What happens while a video plays: pausing, seeking, speed, sound, livestreams and skipped parts.

use super::captions::show_subtitles;
use super::opening::{goes_on_at, RENEW_AGAIN};
use super::queue::UP_NEXT_SECONDS;
use super::{Held, PendingCaption, Sleep, SPEEDS};
use crate::api::*;
use crate::app::App;
use crate::chat::LiveChat;
use crate::mpv::Status;
use crate::sponsor::{Action, SKIP};
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, Rect, TextureOptions};
use egui_material_icons::icons::*;

/// Seconds until a press counts as holding.
const HOLD: f64 = 0.35;

const FAST: f32 = 2.0;

impl App {
    pub fn status(&self) -> Status {
        self.playing
            .engine
            .as_ref()
            .map(|e| e.status())
            .unwrap_or_default()
    }

    pub fn render_gl_frame(&mut self, frame: &mut eframe::Frame) {
        if let Some(e) = &mut self.playing.engine {
            if e.is_gl() {
                self.playing.screen.gl_tex = e.render_gl(frame);
            }
        }
    }

    pub fn take_video_screenshot(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.playing.watch else { return };
        let Some(e) = &self.playing.engine else {
            return;
        };
        let dir = {
            let custom = self.store.data.settings.screenshot_dir.trim();
            if custom.is_empty() {
                crate::store::default_screenshot_dir(self.store.dir())
            } else {
                std::path::PathBuf::from(custom)
            }
        };
        let pos = e.status().pos as u64;
        let yt_id = self.downloads.library.yt_id_for(&w.video.id);
        let id = yt_id.as_deref().unwrap_or("file");
        let file = dir.join(format!("hometube-{id}-{pos}s-{}.png", now()));
        match e.screenshot_to(&file) {
            Ok(()) => {
                if self.store.data.settings.screenshot_copy && self.opts.screenshot.is_none() {
                    ctx.copy_text(file.to_string_lossy().into_owned());
                }
                self.toast(&format!(
                    "Saved screenshot to {}",
                    file.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("folder")
                ));
            }
            Err(err) => self.toast(&err),
        }
    }

    pub fn jump_to_live(&mut self) {
        let now = self.clock();
        let (Some(w), Some(e)) = (&mut self.playing.watch, &self.playing.engine) else {
            return;
        };
        match w.live.place(now) {
            Some(to) => {
                e.seek(to);
                w.live.went(now, to);
                w.live.following = true;
                e.set_paused(false);
            }
            None => w.live.reopen = true,
        }
    }

    /// A livestream's bar: the oldest moment that is still there, the newest, and the one playing.
    /// Someone who follows is at the very end, although the player needs a few seconds' lead.
    pub(super) fn live_span(&self, s: &Status) -> Option<(f64, f64, f64)> {
        let w = self.playing.watch.as_ref().filter(|w| w.video.live)?;
        let hi = w.live.edge(self.clock());
        let lo = s.cached_from.unwrap_or(s.pos).min(s.pos).min(hi - 1.0);
        Some((lo, hi, if w.live.following { hi } else { s.pos }))
    }

    /// Keeps a livestream live, and opens it again when it broke off.
    fn tend_live(&mut self, ctx: &egui::Context, s: &Status, now: f64) {
        let chosen = self.store.data.settings.speed;
        let (Some(w), Some(e)) = (&mut self.playing.watch, &self.playing.engine) else {
            return;
        };
        if !w.video.live || !w.started || w.problem.is_some() {
            return;
        }
        if (s.ended || s.error.is_some()) && w.live.age(now) > 30.0 {
            // The address runs out after some hours, or the connection was gone for long.
            if let Some(w) = self.playing.watch.take() {
                self.open_video(ctx, w.video, w.queue, w.queue_title, Some(0.0));
                if let Some(w) = &mut self.playing.watch {
                    w.rejoined = true;
                }
            }
            return;
        }
        if std::mem::take(&mut w.live.reopen) {
            w.tried.clear();
            self.start_stream(ctx, 0.0);
            return;
        }
        let want = w.live.look(now, s, chosen);
        if want.speed != w.live.speed {
            w.live.speed = want.speed;
            e.set_speed(want.speed);
        }
        if want.jump {
            self.jump_to_live();
        }
    }

    pub fn toggle_pause(&mut self) {
        let s = self.status();
        if s.paused || s.ended {
            self.hold_others();
        }
        let Some(e) = &self.playing.engine else {
            return;
        };
        if s.ended && self.playing.watch.as_ref().is_some_and(|w| w.video.live) {
            if let Some(w) = &mut self.playing.watch {
                w.live.reopen = true;
            }
        } else if s.ended {
            e.seek(0.0);
            e.set_paused(false);
            if let Some(w) = &mut self.playing.watch {
                w.ended_at = None;
                w.stay = false;
            }
        } else {
            e.set_paused(!s.paused);
            self.playing.screen.flash = Some((
                if s.paused {
                    ICON_PLAY_ARROW
                } else {
                    ICON_PAUSE
                },
                self.clock(),
            ));
        }
    }

    pub fn seek_by(&mut self, by: f64) {
        let s = self.status();
        let is_live = self.playing.watch.as_ref().is_some_and(|w| w.video.live);
        // There is nothing after now.
        if by > 0.0
            && is_live
            && self
                .playing
                .watch
                .as_ref()
                .is_some_and(|w| w.live.following)
        {
            return;
        }
        if self.playing.engine.is_some() && s.dur > 0.0 {
            let to = s.pos + by;
            self.seek_to(if is_live {
                to
            } else {
                to.clamp(0.0, (s.dur - 0.2).max(0.0))
            });
            // With the pointer on the video, the bar comes up and shows where it went.
            self.playing.screen.moved = self.clock();
        }
    }

    pub fn seek_to(&mut self, to: f64) {
        let now = self.clock();
        let span = self.live_span(&self.status());
        let (Some(w), Some(e)) = (&mut self.playing.watch, &self.playing.engine) else {
            return;
        };
        let Some((lo, hi, _)) = span else {
            e.seek(to);
            return;
        };
        if to >= hi - w.live.home() {
            self.jump_to_live();
        } else {
            let to = to.max(lo);
            e.seek(to);
            w.live.went(now, to);
        }
    }

    /// Goes to a tenth of the video, counted from its start.
    pub fn seek_to_part(&mut self, part: f64) {
        let s = self.status();
        let (lo, hi) = self
            .live_span(&s)
            .map_or((0.0, s.dur), |(lo, hi, _)| (lo, hi));
        if hi > lo {
            self.seek_to(lo + (hi - lo) * part);
        }
    }

    pub fn set_volume(&mut self, volume: f32, muted: bool) {
        let s = &mut self.store.data.settings;
        s.volume = volume.clamp(0.0, s.max_volume());
        s.muted = muted;
        let (volume, muted) = (s.volume, s.muted);
        if let Some(e) = &self.playing.engine {
            e.set_volume(volume, muted || self.playing.screen.sponsor_muted);
        }
        for t in &self.tabs.all {
            if let Some(e) = &t.engine {
                e.set_volume(volume, muted || t.screen.sponsor_muted);
            }
        }
        self.store.touch();
    }

    pub fn set_speed(&mut self, speed: f32) {
        let clamped = ((speed.clamp(0.25, 4.0)) * 20.0).round() / 20.0;
        self.store.data.settings.speed = clamped;
        self.store.touch();
        self.usual_speed();
    }

    /// How fast the video goes right now.
    pub(super) fn speed_now(&self) -> f32 {
        let usual = self.store.data.settings.speed.max(0.1);
        if self.playing.held.is_some_and(|h| h.fast) {
            usual.max(FAST)
        } else {
            usual
        }
    }

    /// Space goes down: let go soon, it is play or pause; held, the video goes faster meanwhile.
    pub fn hold_down(&mut self) {
        if self.playing.held.is_none() {
            self.playing.held = Some(Held {
                since: self.clock(),
                fast: false,
                paused: false,
            });
        }
    }

    pub fn tend_hold(&mut self, ctx: &egui::Context, elsewhere: bool) {
        let Some(h) = self.playing.held else { return };
        let (down, here) = ctx.input(|i| (i.key_down(egui::Key::Space), i.focused));
        let gone = elsewhere || !here || self.playing.watch.is_none();
        if gone || !down {
            self.playing.held = None;
            if h.fast {
                self.usual_speed();
                if let Some(e) = self.playing.engine.as_ref().filter(|_| h.paused) {
                    e.set_paused(true);
                }
            } else if !gone {
                self.toggle_pause();
            }
            return;
        }
        if h.fast {
            return;
        }
        let left = HOLD - (self.clock() - h.since);
        if left > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
            return;
        }
        let s = self.status();
        // There is nothing to hurry to in a livestream.
        let live = self.playing.watch.as_ref().is_some_and(|w| w.video.live);
        if live || !s.loaded || s.ended {
            return;
        }
        if s.paused {
            self.hold_others();
        }
        self.playing.held = Some(Held {
            fast: true,
            paused: s.paused,
            ..h
        });
        if let Some(e) = &self.playing.engine {
            e.set_speed(self.speed_now());
            e.set_paused(false);
        }
        ctx.request_repaint();
    }

    /// Gives every player the chosen speed.
    fn usual_speed(&self) {
        let clamped = self.store.data.settings.speed;
        // For a livestream, `tend_live` decides when it counts.
        let live = self.playing.watch.as_ref().is_some_and(|w| w.video.live);
        if let Some(e) = self.playing.engine.as_ref().filter(|_| !live) {
            e.set_speed(clamped);
        }
        for t in &self.tabs.all {
            let live = t.watch.as_ref().is_some_and(|w| w.video.live);
            if let Some(e) = t.engine.as_ref().filter(|_| !live) {
                e.set_speed(clamped);
            }
        }
    }

    pub fn nudge_speed(&mut self, delta: f32) {
        let next =
            ((self.store.data.settings.speed + delta).clamp(0.25, 4.0) * 20.0).round() / 20.0;
        self.set_speed(next);
        self.toast(&format!("Speed {next:.2}x"));
    }

    pub fn step_speed(&mut self, by: i32) {
        let now = self.store.data.settings.speed;
        let at = SPEEDS
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (*a - now).abs().total_cmp(&(*b - now).abs()))
            .map(|(i, _)| i as i32)
            .unwrap_or(3);
        let s = SPEEDS[(at + by).clamp(0, SPEEDS.len() as i32 - 1) as usize];
        self.set_speed(s);
        self.toast(&format!("Speed {s}x"));
    }

    /// Everything about the current video that moves on by itself.
    pub fn tick_video(&mut self, ctx: &egui::Context) {
        let mut begin = None;
        let mut apply_sub: Option<(std::path::PathBuf, String)> = None;
        let mut sub_err: Option<String> = None;
        // An answer from the server alone that is no use: ask the long way round.
        if let Some(w) = &mut self.playing.watch {
            if w.guessed
                && w.details.poll()
                && w.details.ready().is_none_or(|d| d.qualities.is_empty())
            {
                let (id, on_air) = (w.video.id.clone(), w.video.live);
                w.guessed = false;
                let again = self.look_up(ctx, &id, on_air, false);
                if let Some(w) = &mut self.playing.watch {
                    w.details = again;
                }
            }
        }
        self.take_renewal(ctx);
        if let Some(w) = &mut self.playing.watch {
            w.details.poll();
            // Also when the answer was there from the start.
            if !w.met && !matches!(w.details, Load::Idle | Load::Busy(_)) {
                w.met = true;
                match &w.details {
                    Load::Ready(d) => {
                        let old = std::mem::take(&mut w.video);
                        w.video = d.video.clone();
                        if w.video.title.is_empty() {
                            w.video.title = old.title;
                            w.video.author = old.author;
                            w.video.author_id = old.author_id;
                        }
                        if w.video.length <= 0 {
                            w.video.length = old.length;
                        }
                        if w.video.id.is_empty() {
                            w.video.id = old.id;
                        }
                        if w.rejoined && !w.video.live {
                            // What is left is the recording, which would start from the beginning.
                            w.problem = Some("This livestream has ended.".into());
                        } else {
                            begin = Some(w.start);
                        }
                        // Fill in names for queue entries that only had an address.
                        if let Some(q) = w.queue.get_mut(w.queue_at) {
                            if q.id == w.video.id && q.title.is_empty() {
                                *q = w.video.clone();
                            }
                        }
                        w.previews_later = d.storyboard.clone();
                        self.store.saw(&w.video, w.start);
                        if w.video.live && w.chat.is_none() {
                            w.chat = Some(LiveChat::new(&w.video.id));
                        }
                        if !w.video.author_id.is_empty() && !w.video.avatar.is_empty() {
                            self.store.update_sub_meta(
                                &w.video.author_id,
                                &w.video.author,
                                &w.video.avatar,
                            );
                        }
                    }
                    Load::Failed(e) => w.problem = Some(e.clone()),
                    _ => {}
                }
            }
            if let Some(res) = w.sub_job.as_ref().and_then(|j| j.take()) {
                w.sub_job = None;
                match res {
                    Ok(sub) => {
                        let norm = crate::subtitles::clean_lang(&sub.lang);
                        let match_idx = w.details.ready().and_then(|d| {
                            d.captions
                                .iter()
                                .position(|c| crate::subtitles::clean_lang(&c.lang) == norm)
                        });
                        w.sub_active = Some(sub.clone());
                        if w.sub_wanted {
                            w.caption = match_idx;
                            apply_sub = Some((sub.path, sub.label));
                        }
                    }
                    Err(e) => {
                        if w.sub_wanted {
                            w.sub_wanted = false;
                            w.caption = None;
                            sub_err = Some(e);
                        }
                    }
                }
            }
            w.previews.poll();
            w.segments.poll();
            if let Some(chat) = &mut w.chat {
                if chat.supported {
                    chat.poll(ctx, &self.api);
                }
            }
        }
        if let Some(at) = begin {
            self.start_stream(ctx, at);
        }

        let now = self.clock();
        let s = self.status();
        self.tend_live(ctx, &s, now);
        let s = self.status();
        // The video comes first. What only goes with it waits until it plays, or can't.
        let mut subs = None;
        if let Some(w) = self
            .playing
            .watch
            .as_mut()
            .filter(|w| s.loaded || w.problem.is_some())
        {
            w.begin_paused = false;
            if let Some(url) = w.previews_later.take() {
                let api = self.api.clone();
                w.previews = Load::start(ctx, move || api.previews(&url));
            }
            subs = w.sub_later.take();
        }
        if let Some((lang, allow_ytdlp)) = subs {
            self.request_subtitles_with(ctx, &lang, allow_ytdlp);
        }
        let short = self.route() == Route::Shorts;
        if let Some((path, label)) = apply_sub {
            if s.loaded {
                if let Some(e) = &self.playing.engine {
                    show_subtitles(e, &self.store.data.settings, short, &path, &label);
                }
            } else {
                self.playing.caption_due = Some(PendingCaption(path, label));
            }
        }
        if let Some(e) = sub_err {
            self.toast(&e);
        }
        if s.loaded {
            if let (Some(PendingCaption(path, label)), Some(e)) =
                (self.playing.caption_due.take(), &self.playing.engine)
            {
                show_subtitles(e, &self.store.data.settings, short, &path, &label);
            }
        }
        let mut retry = false;
        let mut next = false;
        let mut renew = false;
        if let Some(w) = &mut self.playing.watch {
            let lost = || w.playing.iter().any(|u| crate::stream::lost(u));
            let cut = !w.video.live && broke_off(&s, lost);
            let may = !w.is_local
                && !w.video.live
                && w.details.ready().is_some_and(|d| !d.qualities.is_empty())
                && w.renewed.is_none_or(|t| now - t > RENEW_AGAIN);
            if w.renewal.is_some() {
            } else if cut && w.started && w.problem.is_none() {
                if may {
                    renew = true;
                } else {
                    w.problem = Some(
                        "The connection to this video was lost. Try again in a moment.".into(),
                    );
                }
            } else if w.started && s.error.is_some() && w.problem.is_none() {
                let refused = w.playing.iter().any(|u| crate::stream::refused(u));
                if may && (refused || w.tried.len() >= 4) {
                    renew = true;
                } else if w.tried.len() < 4 || w.is_local {
                    retry = true;
                } else {
                    let why = s.error.clone().filter(|_| s.refused);
                    w.problem = Some(if let Some(why) = why {
                        why
                    } else if w.video.live {
                        "This livestream couldn't be played. It may have ended or lost its connection.".into()
                    } else {
                        "This video stream couldn't be played right now. Try again, or pick another quality.".into()
                    });
                }
            }
            if s.loaded && s.pos > 1.0 && !w.video.live {
                let pos = if s.ended { 0.0 } else { s.pos };
                self.store.set_pos(&w.video.id, pos);
            }
            if s.ended && !w.stay && !self.playing.screen.looping && !cut {
                let began = *w.ended_at.get_or_insert(now);
                if self.store.data.settings.autoplay || !w.queue.is_empty() {
                    ctx.request_repaint();
                    next = now - began > UP_NEXT_SECONDS;
                }
            } else if !s.ended {
                w.ended_at = None;
            }
        }
        // The timer is for the video that is playing, whichever tab it is in.
        match self.playing.sleep.filter(|_| self.on_stage()) {
            Some(Sleep::At(at)) if now >= at => {
                self.playing.sleep = None;
                if s.loaded && !s.paused && !s.ended {
                    self.toggle_pause();
                }
                self.toast("Sleep timer: paused");
            }
            Some(Sleep::At(at)) => {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64((at - now).max(0.5)));
            }
            Some(Sleep::EndOfVideo) if s.ended && !self.playing.screen.looping => {
                self.playing.sleep = None;
                next = false;
                if let Some(w) = &mut self.playing.watch {
                    w.stay = true;
                }
                self.toast("Sleep timer: stopped at the end");
            }
            _ => {}
        }
        if renew || retry {
            let from = self.playing.watch.as_ref().map_or(0.0, |w| w.start);
            let at = goes_on_at(&s, from);
            if renew {
                self.renew(ctx, at);
            } else {
                self.start_stream(ctx, at);
            }
        }
        self.skip_segments(ctx, &s, now);
        if next {
            if let Some(w) = &mut self.playing.watch {
                w.stay = true;
            }
            self.play_next();
        }
    }

    /// Jumps over skipped segments and temporarily mutes `mute` segments (respecting channel allowlist).
    fn skip_segments(&mut self, ctx: &egui::Context, s: &Status, now: f64) {
        let allowlisted = self
            .playing
            .watch
            .as_ref()
            .is_some_and(|w| self.store.is_sponsor_allowed(&w.video.author_id));
        let speed = self.speed_now() as f64;
        let st = &self.store.data.settings;
        let user_muted = st.muted;
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        if !st.sponsor_block || allowlisted || !s.loaded || s.ended || w.video.live || s.dur <= 0.0
        {
            if self.playing.screen.sponsor_muted {
                self.playing.screen.sponsor_muted = false;
                if let Some(e) = &self.playing.engine {
                    e.set_mute_only(user_muted);
                }
            }
            return;
        }
        let Some(all) = w.segments.ready() else {
            return;
        };

        // Handle `mute` segments without altering saved `settings.muted`.
        let should_mute = (0..all.len()).any(|i| {
            let seg = &all[i];
            seg.action == Action::Mute
                && seg.kind.is_some_and(|k| st.sponsor_mode(k) == SKIP)
                && !w.kept.contains(&i)
                && s.pos >= seg.from
                && s.pos < seg.to
        });
        if should_mute != self.playing.screen.sponsor_muted {
            self.playing.screen.sponsor_muted = should_mute;
            if let Some(e) = &self.playing.engine {
                e.set_mute_only(user_muted || should_mute);
            }
        }

        if self.playing.screen.drag.is_some() || w.skipped.is_some_and(|(_, at)| now - at < 0.7) {
            return;
        }
        let wanted = |i: usize| {
            all[i].action == Action::Skip
                && all[i].kind.is_some_and(|k| st.sponsor_mode(k) == SKIP)
                && !w.kept.contains(&i)
        };
        let here = (0..all.len())
            .find(|&i| wanted(i) && s.pos >= all[i].from - 0.02 && s.pos < all[i].to - 0.5);
        if let Some(i) = here {
            let to = all[i].to.min(s.dur - 0.2);
            w.skipped = Some((i, now));
            if to > s.pos {
                self.seek_to(to);
                self.note_skip(to - s.pos);
            }
            ctx.request_repaint();
        } else if !s.paused {
            // Wake up right when the next one begins.
            let next = (0..all.len())
                .filter(|&i| wanted(i) && all[i].from > s.pos)
                .map(|i| all[i].from - s.pos)
                .reduce(f64::min);
            if let Some(d) = next.map(|d| d / speed) {
                if d < 1.0 {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(d));
                }
            }
        }
    }

    pub(super) fn take_picture(&mut self, ctx: &egui::Context, rect: Rect, s: &Status) {
        let Some(e) = &mut self.playing.engine else {
            return;
        };
        let px = rect.size() * ctx.pixels_per_point();
        // Never draw more lines than the video has, except that captions stay sharp at 720.
        let scale = ((s.height as f32).max(720.0) / px.y).min(1.0);
        e.want_size(
            (px.x * scale).round() as usize,
            (px.y * scale).round() as usize,
        );
        if let Some(frame) = e.new_frame() {
            match (frame, &mut self.playing.screen.tex) {
                (Some(img), Some(t)) => t.set(img, TextureOptions::LINEAR),
                (Some(img), none) => {
                    *none = Some(ctx.load_texture("video", img, TextureOptions::LINEAR))
                }
                (None, t) => *t = None,
            }
        }
    }
}

/// Whether the rest of a video isn't coming any more. That can look as if it had ended; and when
/// only the picture or only the sound broke off, the other goes on without it.
fn broke_off(s: &crate::mpv::Status, lost: impl Fn() -> bool) -> bool {
    s.loaded && s.dur - s.pos > 3.0 && lost()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_broke_off_is_noticed_while_the_sound_goes_on() {
        let mut s = crate::mpv::Status {
            loaded: true,
            dur: 100.0,
            pos: 40.0,
            ..Default::default()
        };
        assert!(broke_off(&s, || true));
        assert!(!broke_off(&s, || false));
        s.ended = true;
        assert!(broke_off(&s, || true), "it looks like the end");
        s.pos = 98.0;
        assert!(!broke_off(&s, || true), "it is the end");
        s = Default::default();
        assert!(!broke_off(&s, || true), "the next one hasn't begun");
    }
}
