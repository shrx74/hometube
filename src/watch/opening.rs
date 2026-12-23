//! Opening a video: where it comes from, starting the stream, and renewing addresses that run out.

use super::captions::preferred_caption;
use super::{PendingCaption, Screen, Watch, NOT_FROM_YOUTUBE};
use crate::api::*;
use crate::app::App;
use crate::downloads;
use crate::live::Live;
use crate::mpv::{Player, Status};
use crate::net::{self, Beyond, Rule};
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
        if self.downloads.allowed {
            Beyond::of(&self.store.data.settings, agreed)
        } else {
            Beyond::Never
        }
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
            e.set_sub_margin(22);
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
        p.set_sub_margin(22);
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
            // Without it, subtitles still show, in a font the computer has.
            let _ = crate::theme::share_fonts(&fonts);
            match Player::new(ctx, self.opts.silent, self.playing.gl_init.as_ref(), &fonts) {
                Ok(p) => {
                    self.tune(&p);
                    p.set_shown(!self.tabs.behind);
                    self.playing.screen.sub_margin = 22;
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
        let audio_only = self.store.data.settings.audio_only;
        let audio_lang = self.store.data.settings.audio_lang.clone();
        let cap_lang = self.store.data.settings.caption_lang.clone();
        let captions_on = self.store.data.settings.captions;
        let auto_subs = self.store.data.settings.auto_subtitles;
        let limit = self.store.data.settings.quality;
        let strict_server_only = self.store.data.settings.strict_server_only;
        let allow_ytdlp = self.may_ask_youtube();
        let rule = rule_for(self.playing.watch.as_ref(), &self.store.data.settings);
        let speed = self.speed_now();
        let sub_cache = self.sub_cache_dir();
        let mut sub_request: Option<(String, bool)> = None;
        {
            let (Some(w), Some(engine)) = (&mut self.playing.watch, &self.playing.engine) else {
                return;
            };
            let Some(d) = w.details.ready() else { return };
            w.started = true;
            w.start = at;
            w.ended_at = None;
            engine.set_loop(self.playing.screen.looping && !d.video.live);
            engine.set_live(d.video.live);
            engine.set_rule(&rule);
            engine.set_speed(if d.video.live { 1.0 } else { speed });
            w.live = Live::default();
            w.playing.clear();
            let start_at = if d.video.live { 0.0 } else { at };

            if !w.is_local && w.audio_track.is_none() && !d.audio_tracks.is_empty() {
                w.audio_track = select_audio_track(&d.audio_tracks, &audio_lang);
            }
            let chosen_audio = w
                .audio_track
                .and_then(|i| d.audio_tracks.get(i))
                .map(|t| t.url.clone())
                .or_else(|| d.audio.clone());

            let mut loaded_stream = false;
            if w.is_local {
                if let Some(q) = d
                    .qualities
                    .iter()
                    .find(|q| !w.tried.contains(&q.url))
                    .cloned()
                {
                    w.tried.push(q.url.clone());
                    engine.load_file(std::path::Path::new(&q.url), start_at, audio_only);
                    w.current = Some(q);
                    loaded_stream = true;
                }
            } else {
                if audio_only {
                    if let Some(aurl) = chosen_audio.clone().filter(|u| !w.tried.contains(u)) {
                        w.tried.push(aurl.clone());
                        engine.load(&aurl, None, start_at, true);
                        w.playing = vec![aurl];
                        loaded_stream = true;
                    }
                }
                if !loaded_stream {
                    let wanted = w
                        .current
                        .as_ref()
                        .filter(|q| !w.tried.contains(&q.url))
                        .cloned()
                        .or_else(|| {
                            let left = d.qualities.iter().filter(|q| !w.tried.contains(&q.url));
                            fitting(left, limit).cloned()
                        });
                    if let Some(q) = wanted {
                        w.tried.push(q.url.clone());
                        let audio = if q.has_audio { None } else { chosen_audio };
                        engine.load(&q.url, audio.as_deref(), start_at, audio_only);
                        w.playing = std::iter::once(q.url.clone()).chain(audio).collect();
                        w.current = Some(q);
                        loaded_stream = true;
                    } else if let Some(url) = d.hls.clone().filter(|u| !w.tried.contains(u)) {
                        w.current = None;
                        w.tried.push(url.clone());
                        engine.load(&url, None, 0.0, audio_only);
                        loaded_stream = true;
                    } else if let Some(url) = d.dash.clone().filter(|u| !w.tried.contains(u)) {
                        w.current = None;
                        w.tried.push(url.clone());
                        engine.load(&url, None, start_at, audio_only);
                        loaded_stream = true;
                    }
                }
            }

            if !loaded_stream {
                // Why the last address was refused says more than the guesses below.
                let refusal = engine.status();
                let refusal = refusal
                    .error
                    .filter(|_| refusal.refused && !w.tried.is_empty());
                w.problem = Some(match d.problem.as_ref().or(refusal.as_ref()) {
                    Some(p) => p.clone(),
                    None if w.is_local => {
                        "This file couldn't be played. It may be damaged or still being copied."
                            .into()
                    }
                    None if d.video.upcoming => "This video hasn't started yet.".into(),
                    None if strict_server_only => {
                        NOT_FROM_YOUTUBE.into()
                    }
                    None if d.video.live => {
                        "This livestream couldn't be opened. It may have ended, be private, or need a newer yt-dlp.".into()
                    }
                    None => {
                        "This video couldn't be played right now. It may be unavailable, private, or region-locked.".into()
                    }
                });
                return;
            }

            if w.begin_paused {
                engine.set_paused(true);
            }

            if w.is_local {
                if captions_on && !d.captions.is_empty() {
                    let i = w
                        .caption
                        .unwrap_or_else(|| preferred_caption(&d.captions, &cap_lang));
                    w.caption = Some(i);
                    w.sub_wanted = true;
                }
                if let Some(c) = w.caption.and_then(|i| d.captions.get(i)) {
                    self.playing.caption_due = Some(PendingCaption(
                        std::path::PathBuf::from(&c.url),
                        c.label.clone(),
                    ));
                }
            } else if captions_on {
                let norm = crate::subtitles::clean_lang(&cap_lang);
                let cached =
                    crate::subtitles::cached_path(&sub_cache, &w.video.id, &norm).is_some();
                if cached || auto_subs {
                    if cached || !w.sub_attempted.contains(&norm) {
                        sub_request = Some((norm, auto_subs && allow_ytdlp));
                    }
                } else if !d.captions.is_empty() {
                    let i = w
                        .caption
                        .unwrap_or_else(|| preferred_caption(&d.captions, &cap_lang));
                    w.caption = Some(i);
                    let lang = crate::subtitles::clean_lang(&d.captions[i].lang);
                    sub_request = Some((lang, false));
                }
            }
        }
        if let Some((lang, allow_ytdlp)) = sub_request {
            // Those already here cost nothing. Others wait, so the video has the line to itself.
            let id = self
                .playing
                .watch
                .as_ref()
                .map(|w| w.video.id.clone())
                .unwrap_or_default();
            if crate::subtitles::cached_path(&sub_cache, &id, &lang).is_some() {
                self.request_subtitles_with(ctx, &lang, allow_ytdlp);
            } else if let Some(w) = &mut self.playing.watch {
                w.sub_later = Some((lang, allow_ytdlp));
            }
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
        if self.playing.ahead.over(ctx, v.as_deref(), pressed) {
            if let Some(id) = v {
                self.playing.ahead.ask(ctx, &self.api, &id, via);
                if pressed || hover {
                    self.open_early(&id);
                }
            }
        }
        let s = self.status();
        let ending = s.loaded && !s.paused && s.dur > 0.0 && s.dur - s.pos < LOOK_AHEAD;
        let plays_on = self.store.data.settings.autoplay
            || self
                .playing
                .watch
                .as_ref()
                .is_some_and(|w| !w.queue.is_empty());
        if ending && plays_on && self.playing.watch.as_ref().is_some_and(|w| !w.video.live) {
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
        if let (Ok(new), Load::Ready(d)) = (got, &mut w.details) {
            if !new.qualities.is_empty() {
                let label = w.current.take().map(|q| q.label);
                w.current = new
                    .qualities
                    .iter()
                    .find(|q| Some(&q.label) == label.as_ref())
                    .cloned();
                if new.audio_tracks.len() != d.audio_tracks.len() {
                    w.audio_track = None;
                }
                (d.qualities, d.audio, d.audio_tracks) =
                    (new.qualities, new.audio, new.audio_tracks);
                d.dash = new.dash;
                w.tried.clear();
                w.asked_at = now();
            }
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
                if e.contains("no answer") {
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
}
