//! What happens while a video plays: pausing, seeking, speed, sound, livestreams and skipped parts.

use super::captions::caption_in;
use super::opening::{goes_on_at, RENEW_AGAIN};
use super::queue::UP_NEXT_SECONDS;
use super::{Held, PendingCaption, Sleep, Watch, SPEEDS};
use crate::api::*;
use crate::app::App;
use crate::chat::LiveChat;
use crate::mpv::{Player, Status};
use crate::sponsor::{Action, Segment, SKIP};
use crate::util::*;
use eframe::egui::{self, Rect, Vec2};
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

    /// Tells the window system about the picture of a new player. Only the first window can.
    pub fn know_picture(&mut self, frame: &mut eframe::Frame) {
        if let Some(e) = &mut self.playing.engine {
            e.know_picture(frame);
        }
    }

    /// Has the player draw its newest picture, before the window that shows it is drawn.
    pub fn draw_picture(&mut self) {
        if let Some(e) = &mut self.playing.engine {
            // A player can go from one window to another with its tab.
            e.set_window(crate::windows::viewport(self.window));
            if e.is_gl() {
                self.playing.screen.gl_tex = e.render_gl();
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
        Some(bar_of(s, w.live.edge(self.clock()), w.live.following))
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
        let others = self.others.iter();
        for w in others.clone() {
            if let Some(e) = &w.playing.engine {
                e.set_volume(volume, muted || w.playing.screen.sponsor_muted);
            }
        }
        for t in self.tabs.all.iter().chain(others.flat_map(|w| &w.tabs.all)) {
            if let Some(e) = &t.engine {
                e.set_volume(volume, muted || t.screen.sponsor_muted);
            }
        }
        self.store.touch();
    }

    pub fn set_speed(&mut self, speed: f32) {
        self.store.data.settings.speed = even_speed(speed);
        self.store.touch();
        self.usual_speed();
    }

    /// How fast the video goes right now.
    pub(super) fn speed_now(&self) -> f32 {
        let fast = self.playing.held.is_some_and(|h| h.fast);
        speed_of(self.store.data.settings.speed, fast)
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
        let others = self.others.iter();
        for w in others.clone() {
            let live = w.playing.watch.as_ref().is_some_and(|w| w.video.live);
            if let Some(e) = w.playing.engine.as_ref().filter(|_| !live) {
                e.set_speed(clamped);
            }
        }
        for t in self.tabs.all.iter().chain(others.flat_map(|w| &w.tabs.all)) {
            let live = t.watch.as_ref().is_some_and(|w| w.video.live);
            if let Some(e) = t.engine.as_ref().filter(|_| !live) {
                e.set_speed(clamped);
            }
        }
    }

    pub fn nudge_speed(&mut self, delta: f32) {
        let next = even_speed(self.store.data.settings.speed + delta);
        self.set_speed(next);
        self.toast(&format!("Speed {next:.2}x"));
    }

    pub fn step_speed(&mut self, by: i32) {
        let s = speed_beside(self.store.data.settings.speed, by);
        self.set_speed(s);
        self.toast(&format!("Speed {s}x"));
    }

    /// Everything about the current video that moves on by itself.
    pub fn tick_video(&mut self, ctx: &egui::Context) {
        self.ask_the_long_way(ctx);
        self.ask_until_ready(ctx);
        self.take_renewal(ctx);
        let begin = self.meet_details();
        let subtitles = self.take_subtitles();
        if let Some(w) = &mut self.playing.watch {
            w.previews.poll();
            w.segments.poll();
            if let Some(chat) = w.chat.as_mut().filter(|c| c.supported) {
                chat.poll(ctx, &self.api);
            }
        }
        if let Some(at) = begin {
            self.start_stream(ctx, at);
        }

        let now = self.clock();
        let s = self.status();
        self.tend_live(ctx, &s, now);
        let s = self.status();
        self.fetch_what_waited(ctx, &s);
        match subtitles {
            Some(Ok(sub)) => self.show_when_loaded(s.loaded, sub),
            Some(Err(e)) => self.toast(&e),
            None => {}
        }
        if s.loaded {
            if let Some(sub) = self.playing.caption_due.take() {
                self.show_when_loaded(true, sub);
            }
        }

        let (aid, mut next) = self.tend_stream(ctx, &s, now);
        // Whoever sleeps by the end of this video doesn't want another one.
        next &= !self.tend_sleep(ctx, &s, now);
        let from = self.playing.watch.as_ref().map_or(0.0, |w| w.start);
        match aid {
            Aid::Renew => self.renew(ctx, goes_on_at(&s, from)),
            Aid::Retry => self.start_stream(ctx, goes_on_at(&s, from)),
            Aid::None | Aid::GiveUp(_) => {}
        }
        self.skip_segments(ctx, &s, now);
        if next {
            if let Some(w) = &mut self.playing.watch {
                w.stay = true;
            }
            self.play_next();
        }
    }

    /// The server alone was asked before the video was opened. If its answer is no use, asks again
    /// with everything that is allowed.
    fn ask_the_long_way(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let useless = w.guessed
            && w.details.poll()
            && w.details.ready().is_none_or(|d| d.qualities.is_empty());
        if !useless {
            return;
        }
        w.guessed = false;
        let (id, on_air) = (w.video.id.clone(), w.video.live);
        let again = self.look_up(ctx, &id, on_air, false);
        if let Some(w) = &mut self.playing.watch {
            w.details = again;
        }
    }

    /// A server that was just started can't give videos yet, and without internet nobody can. Asks
    /// again now and then, and takes the answer as soon as it is another one.
    fn ask_until_ready(&mut self, ctx: &egui::Context) {
        let now = self.clock();
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let waits = w.problem.as_deref().is_some_and(not_ready);
        if !waits {
            w.ask_again = None;
            return;
        }
        let (due, answer) = w
            .ask_again
            .get_or_insert_with(|| (now + ASK_AGAIN, Load::Idle));
        if answer.poll() {
            let same = match answer {
                Load::Ready(d) => d.problem.as_deref().is_some_and(not_ready),
                Load::Failed(e) => not_ready(e),
                Load::Idle | Load::Busy(_) => true,
            };
            if !same {
                w.details = std::mem::take(answer);
                (w.problem, w.met, w.guessed, w.ask_again) = (None, false, false, None);
                w.asked_at = crate::util::now();
                return;
            }
            (*due, *answer) = (now + ASK_AGAIN, Load::Idle);
        }
        if matches!(answer, Load::Busy(_)) {
            return;
        }
        if now < *due {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(*due - now));
            return;
        }
        let (id, on_air, agreed) = (w.video.id.clone(), w.video.live, w.agreed);
        let again = self.look_up(ctx, &id, on_air, agreed);
        if let Some(w) = &mut self.playing.watch {
            w.ask_again = Some((now, again));
        }
    }

    /// Does once what follows from the answer about the video. Gives the place to begin at, if it
    /// can be played.
    fn meet_details(&mut self) -> Option<f64> {
        let w = self.playing.watch.as_mut()?;
        w.details.poll();
        // Also when the answer was there from the start.
        if w.met || matches!(w.details, Load::Idle | Load::Busy(_)) {
            return None;
        }
        w.met = true;
        let d = match &w.details {
            Load::Ready(d) => d,
            Load::Failed(e) => {
                w.problem = Some(e.clone());
                return None;
            }
            _ => return None,
        };
        w.video = completed(d.video.clone(), std::mem::take(&mut w.video));
        // Fill in names for queue entries that only had an address.
        if let Some(q) = w.queue.get_mut(w.queue_at) {
            if q.id == w.video.id && q.title.is_empty() {
                *q = w.video.clone();
            }
        }
        w.previews_later = d.storyboard.clone();
        if !d.previews.is_empty() {
            w.previews = Load::Ready(d.previews.clone());
        }
        self.store.saw(&w.video, w.start);
        if w.video.live && w.chat.is_none() {
            w.chat = Some(LiveChat::new(&w.video.id));
        }
        if !w.video.author_id.is_empty() && !w.video.avatar.is_empty() {
            self.store
                .update_sub_meta(&w.video.author_id, &w.video.author, &w.video.avatar);
        }
        if w.rejoined && !w.video.live {
            // What is left is the recording, which would start from the beginning.
            w.problem = Some("This livestream has ended.".into());
            return None;
        }
        Some(w.start)
    }

    /// Subtitles that were fetched, or why there are none, if they are still wanted.
    fn take_subtitles(&mut self) -> Option<Result<PendingCaption, String>> {
        let w = self.playing.watch.as_mut()?;
        let got = w.sub_job.as_ref()?.take()?;
        w.sub_job = None;
        match got {
            Ok(sub) => {
                w.sub_active = Some(sub.clone());
                if !w.sub_wanted {
                    return None;
                }
                let lang = crate::subtitles::clean_lang(&sub.lang);
                w.caption = w
                    .details
                    .ready()
                    .and_then(|d| caption_in(&d.captions, &lang));
                Some(Ok(PendingCaption(sub.path, sub.label)))
            }
            Err(e) => {
                if !std::mem::take(&mut w.sub_wanted) {
                    return None;
                }
                w.caption = None;
                Some(Err(e))
            }
        }
    }

    /// The video comes first. What only goes with it waits until it plays, or can't.
    fn fetch_what_waited(&mut self, ctx: &egui::Context, s: &Status) {
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        if !s.loaded && w.problem.is_none() {
            return;
        }
        w.begin_paused = false;
        if let Some(url) = w.previews_later.take() {
            let api = self.api.clone();
            w.previews = Load::start(ctx, move || api.previews(&url));
        }
        if let Some((lang, allow_ytdlp)) = w.sub_later.take() {
            self.request_subtitles_with(ctx, &lang, allow_ytdlp);
        }
    }

    /// Notices when the stream is in trouble or over, and remembers the place. Says what the stream
    /// needs, and whether the next video begins now.
    fn tend_stream(&mut self, ctx: &egui::Context, s: &Status, now: f64) -> (Aid, bool) {
        let Some(w) = &mut self.playing.watch else {
            return (Aid::None, false);
        };
        let order = self.playing.engine.as_ref().map(Player::order);
        let lost = |url: &String| order.as_ref().is_some_and(|o| o.lost(url));
        let turned_away = |url: &String| order.as_ref().is_some_and(|o| o.refused(url));
        let cut = !w.video.live && broke_off(s, || w.playing.iter().any(lost));
        if !cut {
            w.moved = None;
        }
        let mut aid = Aid::None;
        if w.renewal.is_none() && w.started && w.problem.is_none() {
            aid = aid_for(
                s,
                &Stream {
                    cut,
                    renewable: w.may_renew(now),
                    refused: s.error.is_some() && w.playing.iter().any(turned_away),
                    tried: w.tried.len(),
                    local: w.is_local,
                    live: w.video.live,
                },
            );
            // Without its sound it is no use, but else what is here already can still be watched.
            // New addresses are asked for at once, but not a second time before that is over.
            let silent = w.playing.get(1).is_some_and(lost);
            let last = aid != Aid::Renew || w.renewed.is_some();
            if cut && !silent && last && w.goes_on(now, s) {
                aid = Aid::None;
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
            if let Aid::GiveUp(why) = &aid {
                w.problem = Some(why.clone());
                if cut {
                    // "Try again" goes on from here.
                    w.start = goes_on_at(s, w.start);
                    // It would play on behind the message for as far as it was loaded.
                    if let Some(e) = &self.playing.engine {
                        e.stop();
                    }
                }
            }
        }
        if let Some(pos) = place_to_keep(s, cut || w.problem.is_some()) {
            if !w.video.live {
                self.store.set_pos(&w.video.id, pos);
            }
        }
        let halted = self.playing.screen.looping || cut;
        let over = w.over_for(now, s.ended, halted, self.store.data.settings.autoplay);
        if over.is_some() {
            ctx.request_repaint();
        }
        (aid, over.is_some_and(|t| t > UP_NEXT_SECONDS))
    }

    /// The sleep timer. True if it has just stopped at the end of the video.
    fn tend_sleep(&mut self, ctx: &egui::Context, s: &Status, now: f64) -> bool {
        // It is for the video that is playing, whichever tab it is in.
        let Some(timer) = self.playing.sleep.filter(|_| self.on_stage()) else {
            return false;
        };
        match timer.due(now, s.ended && !self.playing.screen.looping) {
            Due::Later(after) => {
                if let Some(secs) = after {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(secs));
                }
                false
            }
            Due::Pause => {
                self.playing.sleep = None;
                if s.loaded && !s.paused && !s.ended {
                    self.toggle_pause();
                }
                self.toast("Sleep timer: paused");
                false
            }
            Due::Stay => {
                self.playing.sleep = None;
                if let Some(w) = &mut self.playing.watch {
                    w.stay = true;
                }
                self.toast("Sleep timer: stopped at the end");
                true
            }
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

        let counts = |i: usize| {
            all[i].kind.is_some_and(|k| st.sponsor_mode(k) == SKIP) && !w.kept.contains(&i)
        };
        // Handle `mute` segments without altering saved `settings.muted`.
        let should_mute = muted_at(all, s.pos, counts);
        if should_mute != self.playing.screen.sponsor_muted {
            self.playing.screen.sponsor_muted = should_mute;
            if let Some(e) = &self.playing.engine {
                e.set_mute_only(user_muted || should_mute);
            }
        }

        if self.playing.screen.drag.is_some() || w.skipped.is_some_and(|(_, at)| now - at < 0.7) {
            return;
        }
        let here = part_to_skip(all, s.pos, counts);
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
            if let Some(d) = until_next_skip(all, s.pos, counts).map(|d| d / speed) {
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
        let [w, h] = pixels_to_draw(px, s.height as f32);
        e.want_size(w, h);
        if let Some(frame) = e.new_frame() {
            crate::mpv::show_frame(&mut self.playing.screen.tex, frame, ctx, "video");
        }
    }
}

impl Watch {
    /// New addresses can be asked for, but not again and again.
    fn may_renew(&self, now: f64) -> bool {
        !self.is_local
            && !self.video.live
            && self
                .details
                .ready()
                .is_some_and(|d| !d.qualities.is_empty())
            && self.renewed.is_none_or(|t| now - t > RENEW_AGAIN)
    }

    /// For how many seconds the video has been over, if another one comes after it. `halted` says
    /// that this isn't the end, whatever it looks like.
    fn over_for(&mut self, now: f64, ended: bool, halted: bool, autoplay: bool) -> Option<f64> {
        if !ended {
            self.ended_at = None;
            return None;
        }
        if self.stay || halted {
            return None;
        }
        let began = *self.ended_at.get_or_insert(now);
        self.plays_on(autoplay).then_some(now - began)
    }
}

/// What the sleep timer does now.
#[derive(Debug, PartialEq)]
enum Due {
    /// Nothing yet, but in so many seconds there may be something.
    Later(Option<f64>),
    Pause,
    /// The video is over, and no other one follows.
    Stay,
}

impl Sleep {
    fn due(self, now: f64, over: bool) -> Due {
        match self {
            Self::At(at) if now >= at => Due::Pause,
            Self::At(at) => Due::Later(Some((at - now).max(0.5))),
            Self::EndOfVideo if over => Due::Stay,
            Self::EndOfVideo => Due::Later(None),
        }
    }
}

/// How many seconds pass before something that will come by itself is asked for again.
const ASK_AGAIN: f64 = if cfg!(test) { 0.1 } else { 5.0 };

fn not_ready(problem: &str) -> bool {
    problem.starts_with(crate::api::GETTING_READY) || problem == crate::downloads::OFFLINE
}

/// What a stream needs.
#[derive(Debug, PartialEq)]
enum Aid {
    None,
    /// Another address of those that are known.
    Retry,
    /// New addresses.
    Renew,
    /// Nothing helps, and this is what the person is told.
    GiveUp(String),
}

/// What there is to know about a stream that may be in trouble.
struct Stream {
    /// The rest of it isn't coming any more.
    cut: bool,
    /// New addresses can be asked for.
    renewable: bool,
    /// The server turned an address away.
    refused: bool,
    /// How many addresses were tried.
    tried: usize,
    local: bool,
    live: bool,
}

/// After this many addresses that don't work, others of the same answer won't either.
const TRIES: usize = 4;

fn aid_for(s: &Status, of: &Stream) -> Aid {
    if of.cut {
        return if of.renewable {
            Aid::Renew
        } else {
            Aid::GiveUp("The connection to this video was lost. Try again in a moment.".into())
        };
    }
    let Some(error) = &s.error else {
        return Aid::None;
    };
    if of.renewable && (of.refused || of.tried >= TRIES) {
        return Aid::Renew;
    }
    if of.tried < TRIES || of.local {
        return Aid::Retry;
    }
    Aid::GiveUp(if s.refused {
        error.clone()
    } else if of.live {
        "This livestream couldn't be played. It may have ended or lost its connection.".into()
    } else {
        "This video stream couldn't be played right now. Try again, or pick another quality.".into()
    })
}

/// The answer about a video, with what it leaves out taken from what was known before.
fn completed(mut answer: Video, before: Video) -> Video {
    if answer.title.is_empty() {
        answer.title = before.title;
        answer.author = before.author;
        answer.author_id = before.author_id;
    }
    if answer.length <= 0 {
        answer.length = before.length;
    }
    if answer.id.is_empty() {
        answer.id = before.id;
    }
    answer
}

/// Whether one of the marked parts mutes the video here. `counts` says which of them matter.
fn muted_at(all: &[Segment], pos: f64, counts: impl Fn(usize) -> bool) -> bool {
    all.iter()
        .enumerate()
        .any(|(i, seg)| seg.action == Action::Mute && pos >= seg.from && pos < seg.to && counts(i))
}

/// The part to jump over now. One that is nearly over isn't worth a jump.
fn part_to_skip(all: &[Segment], pos: f64, counts: impl Fn(usize) -> bool) -> Option<usize> {
    all.iter().enumerate().position(|(i, seg)| {
        seg.action == Action::Skip && pos >= seg.from - 0.02 && pos < seg.to - 0.5 && counts(i)
    })
}

/// Seconds of the video until the next part to jump over.
fn until_next_skip(all: &[Segment], pos: f64, counts: impl Fn(usize) -> bool) -> Option<f64> {
    all.iter()
        .enumerate()
        .filter(|(i, seg)| seg.action == Action::Skip && seg.from > pos && counts(*i))
        .map(|(_, seg)| seg.from - pos)
        .reduce(f64::min)
}

/// A livestream's bar: its oldest moment, its newest (`edge`), and the one playing.
fn bar_of(s: &Status, edge: f64, following: bool) -> (f64, f64, f64) {
    let oldest = s.cached_from.unwrap_or(s.pos).min(s.pos).min(edge - 1.0);
    (oldest, edge, if following { edge } else { s.pos })
}

/// How large to draw a video that covers `px` pixels: never with more lines than it has, except
/// that captions stay sharp at 720.
fn pixels_to_draw(px: Vec2, lines: f32) -> [usize; 2] {
    let scale = (lines.max(720.0) / px.y).min(1.0);
    [px.x, px.y].map(|n| (n * scale).round() as usize)
}

/// A speed that can be chosen: in steps of 0.05.
fn even_speed(speed: f32) -> f32 {
    (speed.clamp(0.25, 4.0) * 20.0).round() / 20.0
}

/// The speed so many places further in the list, from the one closest to this.
fn speed_beside(speed: f32, by: i32) -> f32 {
    let at = SPEEDS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - speed).abs().total_cmp(&(*b - speed).abs()))
        .map_or(3, |(i, _)| i as i32);
    SPEEDS[(at + by).clamp(0, SPEEDS.len() as i32 - 1) as usize]
}

/// Whether the rest of a video isn't coming any more. That can look as if it had ended; and when
/// only the picture or only the sound broke off, the other goes on without it.
fn broke_off(s: &crate::mpv::Status, lost: impl Fn() -> bool) -> bool {
    s.loaded && s.dur - s.pos > 3.0 && lost()
}

/// Where the video goes on another time. At the end that is the start, but not if it only looks
/// like the end because the rest didn't come.
fn place_to_keep(s: &crate::mpv::Status, broken: bool) -> Option<f64> {
    let begun = s.loaded && s.pos > 1.0;
    match (begun, s.ended) {
        (true, false) => Some(s.pos),
        (true, true) if !broken => Some(0.0),
        _ => None,
    }
}

/// The chosen speed, or a fast one while the picture is held. Never slower for being held.
fn speed_of(chosen: f32, held: bool) -> f32 {
    let usual = chosen.max(0.1);
    if held {
        usual.max(FAST)
    } else {
        usual
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_that_broke_off_keeps_its_place() {
        let at = |pos, ended| crate::mpv::Status {
            loaded: true,
            dur: 100.0,
            pos,
            ended,
            ..Default::default()
        };
        assert_eq!(place_to_keep(&at(0.5, false), false), None);
        assert_eq!(place_to_keep(&at(40.0, false), false), Some(40.0));
        assert_eq!(place_to_keep(&at(40.0, false), true), Some(40.0));
        assert_eq!(place_to_keep(&at(100.0, true), false), Some(0.0));
        assert_eq!(place_to_keep(&at(51.0, true), true), None);
    }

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
    fn failed(error: &str) -> Status {
        Status {
            error: Some(error.into()),
            ..Default::default()
        }
    }

    const FINE: Stream = Stream {
        cut: false,
        renewable: true,
        refused: false,
        tried: 1,
        local: false,
        live: false,
    };

    #[test]
    fn a_stream_that_fails_is_tried_elsewhere_then_renewed_then_given_up() {
        assert_eq!(aid_for(&Status::default(), &FINE), Aid::None);
        let s = failed("loading failed");
        assert_eq!(aid_for(&s, &FINE), Aid::Retry);
        // Addresses that were turned away have run out, and so have the others.
        let refused = Stream {
            refused: true,
            ..FINE
        };
        assert_eq!(aid_for(&s, &refused), Aid::Renew);
        let all_tried = Stream { tried: 4, ..FINE };
        assert_eq!(aid_for(&s, &all_tried), Aid::Renew);
        // It was renewed a moment ago.
        let again = Stream {
            renewable: false,
            ..refused
        };
        assert_eq!(aid_for(&s, &again), Aid::Retry);
        let last = Stream { tried: 4, ..again };
        assert!(matches!(aid_for(&s, &last), Aid::GiveUp(w) if w.contains("another quality")));
        // A file has no other address, and `start_stream` says so better.
        let file = Stream {
            local: true,
            ..last
        };
        assert_eq!(aid_for(&s, &file), Aid::Retry);
    }

    #[test]
    fn a_stream_that_broke_off_is_renewed_or_given_up_but_never_retried() {
        let cut = Stream { cut: true, ..FINE };
        // With or without a word from the engine.
        for s in [Status::default(), failed("x")] {
            assert_eq!(aid_for(&s, &cut), Aid::Renew);
            let late = Stream {
                renewable: false,
                ..cut
            };
            assert!(matches!(aid_for(&s, &late), Aid::GiveUp(w) if w.contains("was lost")));
        }
    }

    #[test]
    fn what_hometube_refused_itself_is_said_in_its_own_words() {
        let last = Stream {
            renewable: false,
            tried: 4,
            live: true,
            ..FINE
        };
        let mut s = failed("Your proxy can't be read.");
        assert!(matches!(aid_for(&s, &last), Aid::GiveUp(w) if w.contains("livestream")));
        s.refused = true;
        assert_eq!(aid_for(&s, &last), Aid::GiveUp(s.error.clone().unwrap()));
    }

    fn watch(qualities: usize) -> Watch {
        Watch {
            details: Load::Ready(Details {
                qualities: vec![Quality::file("x", 360); qualities],
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn new_addresses_are_asked_for_once_a_minute_at_most() {
        let mut w = watch(1);
        assert!(w.may_renew(5.0));
        w.renewed = Some(5.0);
        assert!(!w.may_renew(65.0));
        assert!(w.may_renew(65.1));
        w.is_local = true;
        assert!(!w.may_renew(99.0));
        assert!(!watch(0).may_renew(5.0), "the server never had any");
        assert!(!Watch::default().may_renew(5.0), "no answer yet");
    }

    #[test]
    fn the_next_video_counts_down_from_the_end_of_this_one() {
        let mut w = watch(1);
        assert_eq!(w.over_for(10.0, false, false, true), None);
        assert_eq!(w.over_for(20.0, true, false, true), Some(0.0));
        assert_eq!(w.over_for(26.5, true, false, true), Some(6.5));
        // Someone went back into it: the next end counts anew.
        assert_eq!(w.over_for(27.0, false, false, true), None);
        assert_eq!(w.over_for(40.0, true, false, true), Some(0.0));
        // Without autoplay only a queue goes on by itself.
        assert_eq!(w.over_for(41.0, true, false, false), None);
        w.queue = vec![Video::default()];
        assert_eq!(w.over_for(42.0, true, false, false), Some(2.0));
        // It repeats, or only looks as if it had ended.
        assert_eq!(w.over_for(43.0, true, true, true), None);
        w.stay = true;
        assert_eq!(w.over_for(44.0, true, false, true), None);
    }

    #[test]
    fn the_sleep_timer_waits_for_its_moment() {
        assert_eq!(Sleep::At(100.0).due(40.0, true), Due::Later(Some(60.0)));
        assert_eq!(Sleep::At(100.0).due(99.9, false), Due::Later(Some(0.5)));
        assert_eq!(Sleep::At(100.0).due(100.0, false), Due::Pause);
        assert_eq!(Sleep::EndOfVideo.due(1e9, false), Due::Later(None));
        assert_eq!(Sleep::EndOfVideo.due(0.0, true), Due::Stay);
    }

    #[test]
    fn what_an_answer_leaves_out_stays_known() {
        let before = Video {
            id: "a".into(),
            title: "Old".into(),
            author: "Someone".into(),
            author_id: "UC1".into(),
            length: 60,
            ..Default::default()
        };
        assert_eq!(completed(Video::default(), before.clone()), before);
        let answer = Video {
            id: "a".into(),
            title: "New".into(),
            length: 61,
            ..Default::default()
        };
        // An answer that names the video is right about who made it, too.
        assert_eq!(completed(answer.clone(), before), answer);
    }

    fn part(action: Action, from: f64, to: f64) -> Segment {
        Segment {
            action,
            kind: Some(0),
            from,
            to,
            description: String::new(),
        }
    }

    #[test]
    fn marked_parts_are_skipped_or_muted_only_where_they_are() {
        let all = [
            part(Action::Mute, 5.0, 8.0),
            part(Action::Skip, 10.0, 20.0),
            part(Action::Skip, 30.0, 40.0),
            part(Action::Poi, 25.0, 25.0),
        ];
        let any = |_: usize| true;
        assert!(muted_at(&all, 5.0, any) && !muted_at(&all, 8.0, any));
        assert!(!muted_at(&all, 12.0, any));
        assert_eq!(part_to_skip(&all, 6.0, any), None);
        assert_eq!(part_to_skip(&all, 10.0, any), Some(1));
        assert_eq!(part_to_skip(&all, 19.6, any), None);
        assert_eq!(until_next_skip(&all, 12.0, any), Some(18.0));
        assert_eq!(until_next_skip(&all, 30.0, any), None);
        // "Undo" was pressed for the first one.
        let not_first = |i: usize| i != 1;
        assert_eq!(part_to_skip(&all, 12.0, not_first), None);
        assert_eq!(until_next_skip(&all, 6.0, not_first), Some(24.0));
    }

    #[test]
    fn the_bar_of_a_livestream_never_ends_before_it_begins() {
        let mut s = Status {
            pos: 90.0,
            cached_from: Some(40.0),
            ..Default::default()
        };
        assert_eq!(bar_of(&s, 100.0, true), (40.0, 100.0, 100.0));
        assert_eq!(bar_of(&s, 100.0, false), (40.0, 100.0, 90.0));
        // Nothing is known yet, or the player is ahead of what is known.
        s.cached_from = None;
        assert_eq!(bar_of(&s, 90.0, false), (89.0, 90.0, 90.0));
        assert_eq!(bar_of(&s, 0.0, true), (-1.0, 0.0, 0.0));
    }

    #[test]
    fn no_more_is_drawn_than_the_video_has() {
        let draw = |w: f32, h: f32, lines| pixels_to_draw(Vec2::new(w, h), lines);
        assert_eq!(draw(3840.0, 2160.0, 1080.0), [1920, 1080]);
        assert_eq!(draw(3840.0, 2160.0, 360.0), [1280, 720]);
        assert_eq!(draw(640.0, 360.0, 1080.0), [640, 360]);
        assert_eq!(draw(0.0, 0.0, 1080.0), [0, 0]);
    }

    #[test]
    fn speeds_go_step_by_step_and_stay_within_reach() {
        assert_eq!(speed_beside(1.0, 1), 1.25);
        assert_eq!(speed_beside(1.05, -1), 0.75);
        assert_eq!(speed_beside(4.0, 1), 4.0);
        assert_eq!(speed_beside(0.25, -1), 0.25);
        assert_eq!(even_speed(1.03), 1.05);
        assert_eq!((even_speed(0.0), even_speed(99.0)), (0.25, 4.0));
    }

    #[test]
    fn holding_the_picture_only_ever_makes_it_faster() {
        assert_eq!(speed_of(1.25, false), 1.25);
        assert_eq!(speed_of(1.25, true), FAST);
        assert_eq!(speed_of(FAST + 1.0, true), FAST + 1.0);
        // A library that was changed by hand can't stop the video.
        assert_eq!(speed_of(0.0, false), 0.1);
    }
}
