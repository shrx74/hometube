//! Opening a video: where it comes from, starting the stream, and renewing addresses that run out.

use super::captions::{caption_to_show, own_file};
use super::player::SUB_MARGIN;
use super::{Screen, Watch, NOT_FROM_YOUTUBE};
use crate::api::*;
use crate::app::App;
use crate::downloads;
use crate::live::Live;
use crate::mpv::{Player, Status};
use crate::net::{self, Beyond, Rule};
use crate::store::Settings;
use crate::util::*;
use eframe::egui::{self};

/// How long after new addresses were asked for that may happen again, in seconds.
pub(super) const RENEW_AGAIN: f64 = 60.0;

/// The next video is asked about this many seconds before the end.
const LOOK_AHEAD: f64 = 40.0;

impl App {
    /// Opens a video: asks the server about it and starts playing when it answers.
    pub fn open_video(
        &mut self,
        ctx: &egui::Context,
        mut video: Video,
        queue: Vec<Video>,
        title: String,
        start: Option<f64>,
    ) {
        if !self.tabs.behind {
            self.preview.stop();
        }
        self.hold_others();
        // The server takes a moment to answer as well.
        crate::mpv::get_ready();
        // What the last video needed is free now.
        crate::util::give_back_memory();
        self.playing.video_asked = self.opts.timings.then(std::time::Instant::now);
        if self.store.data.alerts.open(&video.id) {
            self.store.save_alerts();
        }
        if let Some(e) = &self.playing.engine {
            e.stop();
        }
        self.playing.screen.tex = None;
        self.playing.screen.gl_tex = None;
        self.playing.screen.menu = None;
        self.playing.screen.drag = None;
        self.playing.caption_due = None;
        if self.playing.screen.sponsor_muted {
            self.playing.screen.sponsor_muted = false;
            if let Some(e) = &self.playing.engine {
                e.set_mute_only(self.store.data.settings.muted);
            }
        }
        let id = video.id.clone();
        // A file on this computer plays by itself, with what was written down when it was saved.
        let files = self.downloads.library.items();
        let local_path = downloads::local_path(&video.id).map(|p| p.to_path_buf());
        let local = local_path.is_some();
        let local_allowed = local_path
            .as_deref()
            .is_some_and(|p| downloads::path_inside(&self.download_root(), p).is_some());
        let item = files
            .iter()
            .find(|i| local && local_allowed && i.video.id == video.id);
        if let Some(i) = item {
            video = i.video.clone();
        }
        let st = &self.store.data.settings;
        // Segment times don't fit a file that parts were cut from.
        let marks = self
            .downloads
            .library
            .yt_id_for(&video.id)
            .filter(|_| !item.is_some_and(|i| i.cut));
        let sponsor_allowed = self.store.is_sponsor_allowed(&video.author_id);
        let segments = if !local && st.sponsor_block && !sponsor_allowed {
            if let Some(yt) = marks {
                let (api, id, at) = (self.api.clone(), yt, st.sponsor_server.clone());
                Load::start(ctx, move || api.segments(&at, &id))
            } else {
                Load::Idle
            }
        } else {
            Load::Idle
        };
        let queue_at = queue.iter().position(|v| v.id == id).unwrap_or(0);
        let start = start.unwrap_or_else(|| self.store.resume_at(&video));
        let mut guessed = false;
        // Said once, it counts for as long as this video stays open.
        let agreed = self
            .playing
            .watch
            .as_ref()
            .is_some_and(|w| w.agreed && w.video.id == id);
        let (details, is_local) = if local {
            if !local_allowed {
                (
                    Load::Failed("Refused to open a file outside your download folder.".into()),
                    false,
                )
            } else {
                // What comes after it in the folder is up next, then the rest.
                let at = files.iter().position(|i| i.video.id == id);
                let (before, after) = match at {
                    Some(n) => (&files[..n], &files[n + 1..]),
                    None => (&files[..0], &files[..]),
                };
                let related: Vec<Video> = after
                    .iter()
                    .chain(before)
                    .take(40)
                    .map(|i| i.card())
                    .collect();
                let (item, v) = (item.cloned(), video.clone());
                (
                    Load::start(ctx, move || {
                        downloads::local_details(item.as_ref(), &v, related)
                    }),
                    true,
                )
            }
        } else if let Some(d) = self.playing.ahead.take(&id) {
            guessed = true;
            (d, false)
        } else {
            (self.look_up(ctx, &id, video.live, agreed), false)
        };
        self.playing.watch = Some(Watch {
            details,
            is_local,
            video,
            queue,
            queue_title: title,
            queue_at,
            start,
            segments,
            asked_at: now(),
            guessed,
            agreed,
            ..Default::default()
        });
    }

    /// Asks the server about a video, and yt-dlp if the server has no stream and that is allowed.
    pub(super) fn look_up(
        &self,
        ctx: &egui::Context,
        id: &str,
        on_air: bool,
        agreed: bool,
    ) -> Load<Details> {
        let s = &self.store.data.settings;
        let (api, id, via) = (self.api.clone(), id.to_string(), net::via_server(s));
        let dl = self.downloads.clone();
        let beyond = if self.downloads.allowed {
            Beyond::of(s, agreed)
        } else {
            Beyond::Never
        };
        let (strict, proxy) = (s.strict_server_only, !s.proxy.trim().is_empty());
        if s.direct() {
            return Load::start(ctx, move || api.details(&id, false));
        }
        Load::start(ctx, move || {
            // The server has no addresses for livestreams, so both are asked at once.
            let early = (on_air && beyond == Beyond::Fetch).then(|| {
                let (dl, id) = (dl.clone(), id.clone());
                std::thread::spawn(move || dl.fetch_ytdlp_details(&id))
            });
            let answer = api.details(&id, via);
            let mut d = settle(answer, beyond, strict, proxy, || {
                early
                    .and_then(|t| t.join().ok())
                    .unwrap_or_else(|| dl.fetch_ytdlp_details(&id))
            })?;
            if d.ask && d.video.id.is_empty() {
                (d.video.id, d.video.live) = (id, on_air);
            }
            Ok(d)
        })
    }

    /// What may be done when the server has nothing for the video on screen.
    fn beyond(&self) -> Beyond {
        let agreed = self.playing.watch.as_ref().is_some_and(|w| w.agreed);
        beyond_for(&self.store.data.settings, agreed, self.downloads.allowed)
    }

    pub fn may_ask_youtube(&self) -> bool {
        self.beyond() == Beyond::Fetch
    }

    /// The person wants this one video from YouTube itself.
    pub(super) fn agree_to_youtube(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        w.agreed = true;
        (w.problem, w.met, w.started, w.guessed) = (None, false, false, false);
        w.tried.clear();
        let (id, on_air) = (w.video.id.clone(), w.video.live);
        let details = self.look_up(ctx, &id, on_air, true);
        if let Some(w) = &mut self.playing.watch {
            w.details = details;
        }
    }

    /// Tells every player, and everything it is fetching, by which rule to do that.
    pub fn follow_rules(&self) {
        let s = &self.store.data.settings;
        let behind = self
            .tabs
            .all
            .iter()
            .filter_map(|t| Some((t.watch.as_ref(), t.engine.as_ref()?)));
        let here = self
            .playing
            .engine
            .iter()
            .map(|e| (self.playing.watch.as_ref(), e));
        for (w, e) in here.chain(behind) {
            e.set_rule(&rule_for(w, s));
        }
        for e in &self.tabs.spare {
            e.set_rule(&Rule::of(s));
        }
    }

    /// Goes on with this tab's video now that the tab is looked at again.
    pub fn pick_up_video(&mut self, ctx: &egui::Context) {
        if self.playing.watch.as_ref().is_none_or(Watch::failed) {
            return;
        }
        self.hold_others();
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let held = std::mem::take(&mut w.held);
        if held {
            // The countdown to the next video starts over.
            w.ended_at = None;
        }
        let Some((at, go_on)) = w.asleep.take() else {
            let s = self.status();
            if let Some(e) = self.playing.engine.as_ref().filter(|_| held && !s.ended) {
                e.set_paused(false);
            }
            return;
        };
        if now() - w.asked_at > ADDRESS_GOOD_FOR && !w.is_local {
            if let Some(w) = &self.playing.watch {
                let (v, q, t) = (w.video.clone(), w.queue.clone(), w.queue_title.clone());
                self.open_video(ctx, v, q, t, Some(at));
            }
            return;
        }
        w.tried.clear();
        self.start_stream(ctx, at);
        if let Some(e) = self.playing.engine.as_ref().filter(|_| !go_on) {
            e.set_paused(true);
        }
    }

    pub fn close_video(&mut self) {
        if !self.tabs.behind {
            self.preview.stop();
        }
        if let Some(e) = &self.playing.engine {
            e.stop();
            e.set_sub_margin(SUB_MARGIN);
        }
        self.playing.caption_due = None;
        self.playing.watch = None;
        self.playing.screen = Screen {
            looping: self.playing.screen.looping,
            ..Default::default()
        };
    }

    /// Gives a player everything that is chosen in Settings.
    fn tune(&self, p: &Player) {
        let s = &self.store.data.settings;
        p.set_volume_max(if s.volume_boost { 200 } else { 100 });
        p.set_volume(s.volume, s.muted);
        p.set_speed(self.speed_now());
        p.set_normalize(s.normalize_audio);
        p.set_subtitle_style(s.caption_size, s.caption_bg, &s.sub_style);
        p.set_sub_margin(SUB_MARGIN);
        p.set_rule(&rule_for(self.playing.watch.as_ref(), s));
    }

    fn ensure_engine(&mut self, ctx: &egui::Context) -> bool {
        if self.playing.engine.is_none() {
            if let Some(p) = self.free_player() {
                self.tune(&p);
                p.set_shown(!self.tabs.behind);
                self.playing.screen.blank();
                self.playing.engine = Some(p);
                return true;
            }
            let fonts = self.sub_cache_dir().with_file_name("fonts");
            crate::theme::share_fonts(&fonts)
                .may_fail("subtitles then show in a font the computer has");
            match Player::new(ctx, self.opts.silent, self.playing.gl_init.as_ref(), &fonts) {
                Ok(p) => {
                    self.tune(&p);
                    p.set_shown(!self.tabs.behind);
                    p.set_window(crate::windows::viewport(self.window));
                    self.playing.screen.sub_margin = SUB_MARGIN;
                    self.playing.engine = Some(p);
                }
                Err(e) => {
                    if let Some(w) = &mut self.playing.watch {
                        w.problem = Some(e);
                    }
                    return false;
                }
            }
        }
        true
    }

    /// The person chose another quality or sound: the same video from the same place, and still
    /// paused if it was.
    fn start_stream_again(&mut self, ctx: &egui::Context) {
        let s = self.status();
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        w.tried.clear();
        w.problem = None;
        let at = goes_on_at(&s, w.start);
        self.start_stream(ctx, at);
        if let Some(e) = self
            .playing
            .engine
            .as_ref()
            .filter(|_| s.paused && !s.ended)
        {
            e.set_paused(true);
        }
    }

    /// Starts the best stream that hasn't failed yet, from `at` seconds.
    pub(super) fn start_stream(&mut self, ctx: &egui::Context, at: f64) {
        self.hold_others();
        if !self.ensure_engine(ctx) {
            return;
        }
        let speed = self.speed_now();
        let st = &self.store.data.settings;
        let rule = rule_for(self.playing.watch.as_ref(), st);
        let (Some(w), Some(engine)) = (&mut self.playing.watch, &self.playing.engine) else {
            return;
        };
        let Some(d) = w.details.ready() else { return };
        let live = d.video.live;
        w.started = true;
        w.start = at;
        w.ended_at = None;
        engine.set_loop(self.playing.screen.looping && !live);
        engine.set_live(live);
        engine.set_rule(&rule);
        engine.set_speed(if live { 1.0 } else { speed });
        w.live = Live::default();
        w.playing.clear();
        let at = if live { 0.0 } else { at };

        if !w.is_local && w.audio_track.is_none() {
            w.audio_track = select_audio_track(&d.audio_tracks, &st.audio_lang);
        }
        let Some(pick) = pick(d, w, st.quality, st.audio_only) else {
            // Why the last address was refused says more than the guesses in `why_not`.
            let last = engine.status();
            let refusal = last.error.filter(|_| last.refused && !w.tried.is_empty());
            w.problem = Some(why_not(d, refusal, w.is_local, st.strict_server_only));
            // Behind the message, nothing plays on.
            engine.stop();
            return;
        };
        w.tried.push(pick.url().to_string());
        match pick {
            Pick::Quality(q, _) if w.is_local => {
                engine.load_file(std::path::Path::new(&q.url), at, st.audio_only);
                w.current = Some(q);
            }
            Pick::Quality(q, sound) => {
                engine.load(&q.url, sound.as_deref(), at, st.audio_only);
                w.playing = std::iter::once(q.url.clone()).chain(sound).collect();
                w.current = Some(q);
            }
            Pick::Sound(url) => {
                engine.load(&url, None, at, true);
                w.playing = vec![url];
            }
            Pick::Hls(url) => {
                engine.load(&url, None, 0.0, st.audio_only);
                w.current = None;
            }
            Pick::Dash(url) => {
                engine.load(&url, None, at, st.audio_only);
                w.current = None;
            }
        }
        if w.begin_paused {
            engine.set_paused(true);
        }
        self.subtitles_from_start(ctx);
    }

    /// The subtitles for a video that was just started, if any are wanted.
    fn subtitles_from_start(&mut self, ctx: &egui::Context) {
        let allow_ytdlp = self.may_ask_youtube();
        let cache = self.sub_cache_dir();
        let st = &self.store.data.settings;
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let Some(d) = w.details.ready() else { return };
        if w.is_local {
            if st.captions && !d.captions.is_empty() {
                w.caption = Some(caption_to_show(w.caption, &d.captions, &st.caption_lang));
                w.sub_wanted = true;
            }
            if let Some(c) = w.caption.and_then(|i| d.captions.get(i)) {
                self.playing.caption_due = Some(own_file(c));
            }
            return;
        }
        if !st.captions {
            return;
        }
        let here = |lang: &str| crate::subtitles::cached_path(&cache, &w.video.id, lang).is_some();
        let usual = crate::subtitles::clean_lang(&st.caption_lang);
        let cached = here(&usual);
        let (lang, allow_ytdlp) = if cached || st.auto_subtitles {
            if !cached && w.sub_attempted.contains(&usual) {
                return;
            }
            (usual, st.auto_subtitles && allow_ytdlp)
        } else if !d.captions.is_empty() {
            let i = caption_to_show(w.caption, &d.captions, &st.caption_lang);
            w.caption = Some(i);
            (crate::subtitles::clean_lang(&d.captions[i].lang), false)
        } else {
            return;
        };
        // Those already here cost nothing. Others wait, so the video has the line to itself.
        if here(&lang) {
            self.request_subtitles_with(ctx, &lang, allow_ytdlp);
        } else {
            w.sub_later = Some((lang, allow_ytdlp));
        }
    }

    /// What will be useful in a moment is fetched now: the video under the pointer, and the one
    /// that plays after this.
    pub fn look_ahead(&mut self, ctx: &egui::Context) {
        self.playing.ahead.poll();
        let (via, hover) = {
            let s = &self.store.data.settings;
            (net::via_server(s), s.hover_previews)
        };
        let v = self
            .preview
            .pointed_at()
            .filter(|_| {
                !self.moves.scroller.moving()
                    && !self.moves.swipe.active()
                    && self.ask.dialog.is_none()
            })
            .map(|v| v.id.clone());
        let pressed = ctx.input(|i| i.pointer.primary_down());
        let direct = self.api.is_direct();
        if self.playing.ahead.over(ctx, v.as_deref(), pressed, direct) {
            if let Some(id) = v {
                self.playing.ahead.ask(ctx, &self.api, &id, via);
                if pressed || hover {
                    self.open_early(&id);
                }
            }
        }
        let s = self.status();
        let ending = s.loaded && !s.paused && s.dur > 0.0 && s.dur - s.pos < LOOK_AHEAD;
        let autoplay = self.store.data.settings.autoplay;
        let w = self.playing.watch.as_ref();
        if ending && w.is_some_and(|w| w.plays_on(autoplay) && !w.video.live) {
            if let Some(next) = self.up_next() {
                self.playing.ahead.ask(ctx, &self.api, &next.id, via);
                if s.dur - s.pos < 8.0 {
                    self.open_early(&next.id);
                }
            }
        }
    }

    /// Fetches the beginning of the streams that would be played if this video were opened.
    fn open_early(&self, id: &str) {
        let s = &self.store.data.settings;
        let Some(d) = self.playing.ahead.known(id).filter(|d| !d.video.live) else {
            return;
        };
        let sound = select_audio_track(&d.audio_tracks, &s.audio_lang)
            .and_then(|i| d.audio_tracks.get(i))
            .map(|t| &t.url)
            .or(d.audio.as_ref());
        let picture = fitting(d.qualities.iter(), s.quality).filter(|_| !s.audio_only);
        let whole = picture.is_some_and(|q| q.has_audio);
        for url in picture
            .map(|q| &q.url)
            .into_iter()
            .chain(sound.filter(|_| !whole))
        {
            crate::stream::early(url, &Rule::of(s));
        }
    }

    /// Asks for new addresses because these don't work (any more), to go on at `at`.
    pub(super) fn renew(&mut self, ctx: &egui::Context, at: f64) {
        let via = net::via_server(&self.store.data.settings);
        let now = self.clock();
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        self.playing.ahead.forget(&w.video.id);
        let (api, id) = (self.api.clone(), w.video.id.clone());
        w.renewed = Some(now);
        w.renewal = Some((Fetch::run(ctx, move || api.details_anew(&id, via)), at));
    }

    /// Puts new addresses in place of the old ones, once they are here.
    pub(super) fn take_renewal(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let Some((got, at)) = w
            .renewal
            .as_ref()
            .and_then(|(f, at)| Some((f.take()?, *at)))
        else {
            return;
        };
        w.renewal = None;
        if let Ok(new) = got {
            w.take_addresses(new);
        }
        self.start_stream(ctx, at);
    }

    pub fn choose_audio_track(&mut self, ctx: &egui::Context, idx: usize) {
        if let Some(w) = &mut self.playing.watch {
            w.audio_track = Some(idx);
        }
        self.start_stream_again(ctx);
    }

    pub fn toggle_audio_only(&mut self, ctx: &egui::Context) {
        let on = !self.store.data.settings.audio_only;
        self.store.data.settings.audio_only = on;
        self.store.touch();
        self.start_stream_again(ctx);
        self.toast(if on {
            "Audio-only mode on"
        } else {
            "Audio-only mode off"
        });
    }

    pub fn choose_quality(&mut self, ctx: &egui::Context, q: Quality) {
        if let Some(w) = &mut self.playing.watch {
            w.current = Some(q);
        }
        self.start_stream_again(ctx);
    }
}

impl Watch {
    /// Goes on with the addresses of a new answer, in the same quality and sound if it has them.
    fn take_addresses(&mut self, new: Details) {
        let Load::Ready(d) = &mut self.details else {
            return;
        };
        if new.qualities.is_empty() {
            return;
        }
        let label = self.current.take().map(|q| q.label);
        self.current = new
            .qualities
            .iter()
            .find(|q| Some(&q.label) == label.as_ref())
            .cloned();
        if new.audio_tracks.len() != d.audio_tracks.len() {
            self.audio_track = None;
        }
        (d.qualities, d.audio, d.audio_tracks) = (new.qualities, new.audio, new.audio_tracks);
        d.dash = new.dash;
        self.tried.clear();
        self.asked_at = now();
    }
}

/// What to play, by its address.
#[derive(Debug, PartialEq)]
enum Pick {
    /// A picture, with its sound if that comes from elsewhere.
    Quality(Quality, Option<String>),
    /// Only the sound.
    Sound(String),
    /// A list of pieces, as livestreams have.
    Hls(String),
    Dash(String),
}

impl Pick {
    fn url(&self) -> &str {
        match self {
            Self::Quality(q, _) => &q.url,
            Self::Sound(url) | Self::Hls(url) | Self::Dash(url) => url,
        }
    }
}

/// The best thing to play that wasn't tried yet: the chosen quality, else the best one up to
/// `limit` lines, else a list of pieces.
fn pick(d: &Details, w: &Watch, limit: i64, audio_only: bool) -> Option<Pick> {
    let fresh = |url: &String| !w.tried.contains(url);
    let mut left = d.qualities.iter().filter(|q| fresh(&q.url));
    if w.is_local {
        return left.next().map(|q| Pick::Quality(q.clone(), None));
    }
    let sound = w
        .audio_track
        .and_then(|i| d.audio_tracks.get(i))
        .map(|t| &t.url)
        .or(d.audio.as_ref());
    if let Some(url) = sound.filter(|u| audio_only && fresh(u)) {
        return Some(Pick::Sound(url.clone()));
    }
    let chosen = w.current.as_ref().filter(|q| fresh(&q.url));
    if let Some(q) = chosen.or_else(|| fitting(left, limit)) {
        let sound = sound.filter(|_| !q.has_audio);
        return Some(Pick::Quality(q.clone(), sound.cloned()));
    }
    let list = |url: &Option<String>| url.clone().filter(fresh);
    list(&d.hls)
        .map(Pick::Hls)
        .or_else(|| list(&d.dash).map(Pick::Dash))
}

/// What the person is told when nothing is left to play. `refusal` is why HomeTube itself refused
/// the last address.
fn why_not(d: &Details, refusal: Option<String>, is_local: bool, strict: bool) -> String {
    if let Some(known) = d.problem.clone().or(refusal) {
        return known;
    }
    if is_local {
        "This file couldn't be played. It may be damaged or still being copied."
    } else if d.video.upcoming {
        "This video hasn't started yet."
    } else if strict {
        NOT_FROM_YOUTUBE
    } else if d.video.live {
        "This livestream couldn't be opened. It may have ended, be private, or need a newer yt-dlp."
    } else {
        "This video couldn't be played right now. It may be unavailable, private, or region-locked."
    }
    .into()
}

/// The best of these streams up to `limit` lines high, else the smallest.
fn fitting<'a>(all: impl Iterator<Item = &'a Quality>, limit: i64) -> Option<&'a Quality> {
    let mut last = None;
    for q in all {
        if q.height <= limit {
            return Some(q);
        }
        last = Some(q);
    }
    last
}

/// A stream's address is used again for this long. YouTube's last about six hours.
const ADDRESS_GOOD_FOR: i64 = 4 * 3600;

/// The rule for what this video is fetched with.
fn rule_for(w: Option<&Watch>, s: &crate::store::Settings) -> Rule {
    if w.is_some_and(|w| w.agreed) {
        Rule::agreed(s)
    } else {
        Rule::of(s)
    }
}

/// Makes the best of the server's answer. `fetch` asks YouTube directly, so it is only called
/// when that may be done without another word.
fn settle(
    answer: Result<Details, String>,
    beyond: Beyond,
    strict: bool,
    proxy: bool,
    fetch: impl FnOnce() -> Result<Details, String>,
) -> Result<Details, String> {
    let question = |live: bool, why: &str| {
        let who = if proxy { "your proxy's" } else { "your" };
        if why == GETTING_READY {
            return format!("{why}\nOr get it from YouTube directly. YouTube then sees {who} address and what you watch.");
        }
        let what = if live { "livestream" } else { "video" };
        format!(
            "Your server can't give this {what}{}\nIt can come from YouTube directly. YouTube then sees {who} address and what you watch.",
            if why.is_empty() { ".".into() } else { format!(": {why}") }
        )
    };
    match answer {
        Ok(mut d) => {
            let empty = d.qualities.is_empty() && d.hls.is_none() && d.dash.is_none();
            if d.video.upcoming || !(d.video.live || empty) {
                return Ok(d);
            }
            match beyond {
                Beyond::Fetch => match fetch() {
                    Ok(yt) => {
                        if yt.hls.is_some() {
                            d.hls = yt.hls;
                        }
                        if !yt.qualities.is_empty() {
                            d.qualities = yt.qualities;
                        }
                        if yt.audio.is_some() {
                            d.audio = yt.audio;
                        }
                        if !yt.audio_tracks.is_empty() {
                            d.audio_tracks = yt.audio_tracks;
                        }
                        if yt.video.live {
                            d.video.live = true;
                        }
                        if d.hls.is_some() || !d.qualities.is_empty() || d.dash.is_some() {
                            d.problem = None;
                        }
                    }
                    Err(e) => {
                        if d.video.live {
                            d.problem = Some(format!("Couldn't open this livestream: {e}"));
                        }
                    }
                },
                // Without a list of pieces the server can't pass a livestream on.
                Beyond::Ask if empty || d.hls.is_none() => {
                    d.problem = Some(question(d.video.live, d.problem.as_deref().unwrap_or("")));
                    d.ask = true;
                    (d.qualities, d.dash) = (Vec::new(), None);
                }
                Beyond::Never if strict && empty => {
                    d.problem = Some(NOT_FROM_YOUTUBE.into());
                }
                _ => {}
            }
            Ok(d)
        }
        Err(e) => match beyond {
            Beyond::Fetch => fetch().map_err(|yt| {
                // Not as the server says it: that would ask YouTube over and over.
                if e.contains("no answer") || e == GETTING_READY {
                    format!("Couldn't load this video from your server or yt-dlp: {yt}")
                } else {
                    e
                }
            }),
            Beyond::Ask => Ok(Details {
                problem: Some(question(false, &e)),
                ask: true,
                ..Default::default()
            }),
            Beyond::Never => Err(e),
        },
    }
}

/// Where a video goes on when its stream is started again. One that never began has no place yet,
/// except where it was meant to begin.
pub(super) fn goes_on_at(s: &Status, start: f64) -> f64 {
    if s.loaded {
        s.pos
    } else {
        start
    }
}

/// What may be got from YouTube itself. Where nothing may be downloaded, nothing at all.
fn beyond_for(s: &Settings, agreed: bool, downloads: bool) -> Beyond {
    if downloads {
        Beyond::of(s, agreed)
    } else {
        Beyond::Never
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_made_too_early_keeps_the_place() {
        let mut s = Status::default();
        assert_eq!(goes_on_at(&s, 754.0), 754.0);
        // Once it plays, its own place counts.
        s.loaded = true;
        s.pos = 760.5;
        assert_eq!(goes_on_at(&s, 754.0), 760.5);
    }

    fn with(n: usize, live: bool) -> Result<Details, String> {
        let mut d = Details {
            qualities: vec![Quality::file("http://127.0.0.1/v", 360); n],
            ..Default::default()
        };
        d.video.live = live;
        Ok(d)
    }

    #[test]
    fn youtube_is_only_asked_directly_when_that_was_said() {
        let asked = std::cell::Cell::new(0);
        let fetch = || {
            asked.set(asked.get() + 1);
            with(1, false)
        };
        // What the server has is played, whatever the switches say.
        for beyond in [Beyond::Fetch, Beyond::Ask, Beyond::Never] {
            assert!(
                !settle(with(3, false), beyond, false, false, fetch)
                    .unwrap()
                    .ask
            );
        }
        assert_eq!(asked.get(), 0);
        // What it hasn't is asked about first: videos, livestreams and those it gives an error for.
        for answer in [
            with(0, false),
            with(5, true),
            Err("Sign in to confirm".into()),
        ] {
            let d = settle(answer, Beyond::Ask, false, false, fetch).unwrap();
            assert!(d.ask && d.qualities.is_empty());
            assert!(d.problem.unwrap().contains("your address"));
        }
        let e = settle(Err("gone".into()), Beyond::Never, true, false, fetch);
        assert_eq!(e.unwrap_err(), "gone");
        let d = settle(with(0, false), Beyond::Never, true, false, fetch).unwrap();
        assert_eq!(
            (d.ask, d.problem.as_deref()),
            (false, Some(NOT_FROM_YOUTUBE))
        );
        assert_eq!(asked.get(), 0);
        for answer in [
            with(0, false),
            with(5, true),
            Err("Sign in to confirm".into()),
        ] {
            let d = settle(answer, Beyond::Fetch, false, false, fetch).unwrap();
            assert_eq!((d.ask, d.qualities.len()), (false, 1));
        }
        assert_eq!(asked.get(), 3);
    }

    #[test]
    fn a_question_about_a_video_with_a_proxy_names_the_right_address() {
        let d = settle(Err(String::new()), Beyond::Ask, false, true, || {
            with(1, false)
        })
        .unwrap();
        let said = d.problem.unwrap();
        assert!(
            said.starts_with("Your server can't give this video."),
            "{said}"
        );
        assert!(said.contains("your proxy's address"), "{said}");
    }

    #[test]
    fn a_server_that_is_getting_ready_is_not_one_that_says_no() {
        let not_yet = || Err(GETTING_READY.to_string());
        let d = settle(not_yet(), Beyond::Ask, false, false, || with(1, false)).unwrap();
        let said = d.problem.unwrap();
        assert!(d.ask && said.starts_with(GETTING_READY), "{said}");
        assert!(said.contains("your address"), "{said}");
        // Whoever goes to YouTube anyway isn't kept waiting for the server, and doesn't ask twice.
        let e = settle(not_yet(), Beyond::Fetch, false, false, || Err("no".into())).unwrap_err();
        assert!(!e.starts_with(GETTING_READY), "{e}");
    }

    /// 1080 and 360 lines without sound, 720 with it, and two sounds.
    fn choice() -> Details {
        let quality = |url: &str, height, has_audio| {
            let mut q = Quality::file(url, height);
            q.has_audio = has_audio;
            q
        };
        let sound = |url: &str| AudioTrack {
            url: url.into(),
            label: String::new(),
            lang: String::new(),
            codec: String::new(),
            bitrate: 0,
            is_original: false,
            is_drc: false,
        };
        Details {
            qualities: vec![
                quality("v1080", 1080, false),
                quality("v720", 720, true),
                quality("v360", 360, false),
            ],
            audio: Some("a".into()),
            audio_tracks: vec![sound("a-en"), sound("a-de")],
            hls: Some("list.m3u8".into()),
            dash: Some("list.mpd".into()),
            ..Default::default()
        }
    }

    fn picked(d: &Details, w: &Watch, limit: i64, audio_only: bool) -> String {
        match pick(d, w, limit, audio_only) {
            Some(Pick::Quality(q, Some(sound))) => format!("{} + {sound}", q.url),
            Some(p) => p.url().into(),
            None => "nothing".into(),
        }
    }

    #[test]
    fn the_best_stream_within_the_limit_is_played_then_the_next() {
        let (d, mut w) = (choice(), Watch::default());
        let mut order = Vec::new();
        while let Some(p) = pick(&d, &w, 720, false) {
            order.push(picked(&d, &w, 720, false));
            w.tried.push(p.url().into());
        }
        // Above the limit only when nothing else is left, and lists of pieces last.
        assert_eq!(
            order,
            ["v720", "v360 + a", "v1080 + a", "list.m3u8", "list.mpd"]
        );
    }

    #[test]
    fn a_chosen_quality_and_sound_count_until_they_fail() {
        let d = choice();
        let mut w = Watch {
            current: Some(d.qualities[0].clone()),
            audio_track: Some(1),
            ..Default::default()
        };
        assert_eq!(picked(&d, &w, 360, false), "v1080 + a-de");
        w.tried = vec!["v1080".into()];
        assert_eq!(picked(&d, &w, 360, false), "v360 + a-de");
        // A sound the new answer doesn't have.
        w.audio_track = Some(7);
        assert_eq!(picked(&d, &w, 360, false), "v360 + a");
    }

    #[test]
    fn only_the_sound_is_fetched_when_only_that_is_wanted() {
        let (mut d, mut w) = (choice(), Watch::default());
        assert_eq!(picked(&d, &w, 1080, true), "a");
        // It failed, or there is none by itself: better with a picture than not at all.
        w.tried = vec!["a".into()];
        assert_eq!(picked(&d, &w, 720, true), "v720");
        w.tried.clear();
        (d.audio, d.audio_tracks) = (None, Vec::new());
        assert_eq!(picked(&d, &w, 720, true), "v720");
    }

    #[test]
    fn a_file_is_played_whatever_the_limit_says_and_only_once() {
        let d = Details {
            qualities: vec![Quality::file("/a.mp4", 2160)],
            ..Default::default()
        };
        let mut w = Watch {
            is_local: true,
            ..Default::default()
        };
        assert_eq!(picked(&d, &w, 360, false), "/a.mp4");
        w.tried.push("/a.mp4".into());
        assert_eq!(picked(&d, &w, 360, false), "nothing");
    }

    #[test]
    fn what_is_known_about_a_failure_comes_before_guesses() {
        let mut d = Details::default();
        let refused = Some("Your proxy can't be read.".to_string());
        assert_eq!(
            why_not(&d, refused.clone(), false, true),
            refused.clone().unwrap()
        );
        assert_eq!(why_not(&d, None, false, true), NOT_FROM_YOUTUBE);
        assert!(why_not(&d, None, true, true).contains("file"));
        d.video.live = true;
        assert!(why_not(&d, None, false, false).contains("livestream"));
        d.video.upcoming = true;
        assert!(why_not(&d, None, false, true).contains("hasn't started"));
        d.problem = Some("This video is private".into());
        assert_eq!(why_not(&d, refused, false, true), "This video is private");
    }

    #[test]
    fn new_addresses_keep_the_quality_and_the_sound() {
        let old = choice();
        let mut w = Watch {
            current: Some(old.qualities[2].clone()),
            audio_track: Some(1),
            tried: vec!["v360".into()],
            details: Load::Ready(old),
            ..Default::default()
        };
        // An answer without streams is no help.
        w.take_addresses(Details::default());
        assert_eq!(w.tried.len(), 1);
        let mut new = choice();
        new.qualities[2].url = "v360-new".into();
        w.take_addresses(new.clone());
        assert_eq!(w.current.as_ref().unwrap().url, "v360-new");
        assert!(w.audio_track == Some(1) && w.tried.is_empty());
        // With another number of sounds, the second may be another one.
        new.audio_tracks.pop();
        new.qualities.pop();
        w.take_addresses(new);
        assert!(w.audio_track.is_none() && w.current.is_none());
    }

    #[test]
    fn a_stream_is_never_higher_than_wanted_unless_all_are() {
        let all = [1080, 720, 360].map(|h| Quality::file("x", h));
        let best = |limit| fitting(all.iter(), limit).map(|q| q.height);
        assert_eq!(
            (best(2160), best(719), best(144)),
            (Some(1080), Some(360), Some(360))
        );
        assert_eq!(fitting([].iter(), 720), None);
    }

    #[test]
    fn where_nothing_may_be_downloaded_youtube_is_never_asked() {
        let mut s = Settings::default();
        (s.strict_server_only, s.through_server) = (false, false);
        assert_eq!(beyond_for(&s, false, true), Beyond::Fetch);
        assert_eq!(beyond_for(&s, true, false), Beyond::Never);
        s.strict_server_only = true;
        assert_eq!(beyond_for(&s, true, true), Beyond::Never);
    }
}
