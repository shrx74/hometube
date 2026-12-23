//! The video player and the page around it.

use crate::api::*;
use crate::app::{cx, App};
use crate::chat::LiveChat;
use crate::downloads;
use crate::live::Live;
use crate::motion;
use crate::mpv::{Player, Status};
use crate::net::{self, Beyond, Rule};
use crate::sponsor::{community_chapters, full_labels, highlight_time, Action, Segment, SKIP};
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, Rect, Sense, Stroke, TextureHandle, TextureId,
    TextureOptions, Ui, UiBuilder, Vec2,
};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;
use std::collections::HashMap;

pub const SPEEDS: [f32; 11] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0];
const UP_NEXT_SECONDS: f64 = 6.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Page,
    Theater,
    Full,
    Mini,
    Short,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Menu {
    Main,
    Speed,
    Quality,
    Audio,
    Captions,
    Sleep,
}

/// The sleep timer: pause at a moment (app clock seconds), or when this video ends.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sleep {
    At(f64),
    EndOfVideo,
}

const SLEEP_MINUTES: [u32; 6] = [15, 30, 45, 60, 90, 120];

fn minutes_label(m: u32) -> String {
    if m >= 60 && m.is_multiple_of(60) {
        format!("{} hour{}", m / 60, if m == 60 { "" } else { "s" })
    } else if m > 60 {
        format!("{}h {:02} min", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

#[derive(Default)]
pub struct Replies {
    open: bool,
    list: Vec<Comment>,
    next: Option<String>,
    busy: Option<Fetch<CommentPage>>,
    failed: bool,
}

#[derive(Clone, Debug)]
pub enum PendingCaption {
    #[allow(dead_code)]
    Url(String, String),
    File(std::path::PathBuf, String),
}

#[derive(Default)]
pub struct Watch {
    pub video: Video,
    pub details: Load<Details>,
    pub queue: Vec<Video>,
    pub queue_title: String,
    pub queue_at: usize,
    start: f64,
    started: bool,
    current: Option<Quality>,
    audio_track: Option<usize>,
    tried: Vec<String>,
    pub caption: Option<usize>,
    pub is_local: bool,
    pub sub_job: Option<Fetch<crate::subtitles::SubFetchResult>>,
    pub sub_active: Option<crate::subtitles::SubFetchResult>,
    pub sub_attempted: std::collections::HashSet<String>,
    pub sub_wanted: bool,
    /// The transcript panel, when open: (start seconds, line).
    pub transcript: Option<Load<Vec<(f64, String)>>>,
    previews: Load<Vec<Preview>>,
    comments: Vec<Comment>,
    comment_total: Option<i64>,
    comment_next: Option<String>,
    comment_busy: Option<Fetch<CommentPage>>,
    comment_error: Option<String>,
    comments_asked: bool,
    newest: bool,
    replies: HashMap<String, Replies>,
    open_comments: std::collections::HashSet<usize>,
    desc_open: bool,
    related_filter: usize,
    problem: Option<String>,
    ended_at: Option<f64>,
    stay: bool,
    segments: Load<Vec<Segment>>,
    /// Segments the person asked to see after all.
    kept: std::collections::HashSet<usize>,
    /// The last segment that was jumped over, and when.
    skipped: Option<(usize, f64)>,
    /// User toggled "Show original title/thumbnail" for DeArrow on this watch page.
    show_original_branding: bool,
    chat: Option<LiveChat>,
    live: Live,
    /// Opened again by itself because the livestream broke off.
    rejoined: bool,
    /// Paused because a video in another tab took over; goes on when its tab is looked at.
    pub held: bool,
    /// Its player went to another tab: where it was, and whether it goes on by itself.
    asleep: Option<(f64, bool)>,
    /// Waits for the person once it has loaded.
    pub begin_paused: bool,
    /// The answer about the video has been looked at, and what follows from it was done.
    met: bool,
    /// The answer was asked for before the video was opened, from the server alone.
    guessed: bool,
    /// The person said that YouTube itself may be asked for this one.
    agreed: bool,
    /// The addresses being played: the picture (or everything) and the sound.
    playing: Vec<String>,
    /// New addresses on their way because the old ones were turned away, the place to go on
    /// from, and when that last happened.
    renewal: Option<(Fetch<Details>, f64)>,
    renewed: Option<f64>,
    /// Subtitles to fetch once the video itself has begun: (language, may use yt-dlp).
    sub_later: Option<(String, bool)>,
    /// The little pictures above the seek bar, also fetched after that.
    previews_later: Option<String>,
    /// When its addresses were asked for (seconds since 1970); they run out after some hours.
    asked_at: i64,
}

/// How long after new addresses were asked for that may happen again, in seconds.
const RENEW_AGAIN: f64 = 60.0;
/// The next video is asked about this many seconds before the end.
const LOOK_AHEAD: f64 = 40.0;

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

const FROM_YOUTUBE: &str = "Get it from YouTube";
const NOT_FROM_YOUTUBE: &str = "This stream isn't available from your server, and Privacy settings say never to contact YouTube directly.";

impl Watch {
    /// Pauses for another tab. Something the person paused stays theirs to start again.
    pub fn hold(&mut self, player: Option<&Player>) {
        if self.held || self.asleep.is_some() || self.problem.is_some() {
            return;
        }
        let Some(e) = player.filter(|_| self.started) else {
            // Not begun yet: that then waits until its tab is looked at.
            self.held = true;
            return;
        };
        let s = e.status();
        if s.ended || !s.paused {
            e.set_paused(true);
            self.held = true;
        }
    }

    /// Remembers its place, so its player can go to another tab.
    pub fn doze(&mut self, s: &Status) {
        if self.started && self.asleep.is_none() && self.problem.is_none() {
            let at = if s.ended {
                0.0
            } else if s.loaded {
                s.pos
            } else {
                self.start
            };
            self.asleep = Some((at, std::mem::take(&mut self.held) && !s.ended));
        }
    }

    /// Where it is, or where it will go on.
    pub fn place(&self, player: Option<&Player>) -> f64 {
        if let Some((at, _)) = self.asleep {
            return at;
        }
        match player.map(|p| p.status()) {
            Some(s) if self.started && s.ended => 0.0,
            Some(s) if self.started && s.loaded => s.pos,
            _ => self.start,
        }
    }

    pub fn failed(&self) -> bool {
        self.problem.is_some()
    }

    /// Whether the way out is to get it from YouTube, and that wasn't tried yet.
    fn asks(&self) -> bool {
        !self.agreed && self.details.ready().is_some_and(|d| d.ask)
    }
}

pub struct Screen {
    tex: Option<TextureHandle>,
    gl_tex: Option<(TextureId, [usize; 2])>,
    moved: f64,
    pub menu: Option<Menu>,
    pub drag: Option<f64>,
    flash: Option<(MaterialIcon, f64)>,
    pub looping: bool,
    sponsor_muted: bool,
    /// The subtitles' bottom margin last given to the player (raised above the controls).
    sub_margin: i32,
}

impl Screen {
    /// Lets go of the picture when its player goes to another tab.
    pub fn blank(&mut self) {
        self.tex = None;
        self.gl_tex = None;
        self.menu = None;
        self.drag = None;
        self.sponsor_muted = false;
        self.sub_margin = 22;
    }
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            tex: None,
            gl_tex: None,
            moved: -10.0,
            menu: None,
            drag: None,
            flash: None,
            looping: false,
            sponsor_muted: false,
            sub_margin: 22,
        }
    }
}

/// Space is held down.
#[derive(Clone, Copy)]
pub struct Held {
    since: f64,
    /// Long enough for the video to go faster.
    fast: bool,
    /// It was paused before, and will be again.
    paused: bool,
}

/// Seconds until a press counts as holding.
const HOLD: f64 = 0.35;
const FAST: f32 = 2.0;

const WHITE: Color32 = Color32::WHITE;

/// Where a video goes on when its stream is started again. One that never began has no place yet,
/// except where it was meant to begin.
fn goes_on_at(s: &Status, start: f64) -> f64 {
    if s.loaded {
        s.pos
    } else {
        start
    }
}

/// Where the middle of the preview above the seek bar goes: over the pointer, but inside the
/// picture. A Short in a low window is narrower than the preview itself.
fn preview_middle(pointer: f32, wide: f32, screen: Rect) -> f32 {
    let edge = wide / 2.0 + 12.0;
    between(pointer, screen.left() + edge, screen.right() - edge)
}

/// Whether the rest of a video isn't coming any more. That can look as if it had ended; and when
/// only the picture or only the sound broke off, the other goes on without it.
fn broke_off(s: &crate::mpv::Status, lost: impl Fn() -> bool) -> bool {
    s.loaded && s.dur - s.pos > 3.0 && lost()
}

/// The buttons under the picture that there is room for. Playing and the settings always stay.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bar {
    previous: bool,
    next: bool,
    volume: bool,
    /// Where it is and how long it takes; or only where it is.
    whole_time: bool,
    time: bool,
    /// The group on the right, which a Short doesn't have.
    group: bool,
    autoplay: bool,
    shot: bool,
    cc: bool,
    mini: bool,
    theater: bool,
    full: bool,
}

impl Bar {
    /// `whole` and `brief` are how wide the two ways to show the time are.
    fn wide(&self, whole: f32, brief: f32) -> f32 {
        let many = |all: &[bool]| all.iter().filter(|b| **b).count() as f32;
        let time = match (self.time, self.whole_time) {
            (true, true) => whole + 8.0,
            (true, false) => brief + 8.0,
            _ => 0.0,
        };
        let left = 48.0 * many(&[true, self.previous, self.next, self.volume]) + time;
        if !self.group {
            return left - 8.0;
        }
        left + self.group_wide()
    }

    fn group_wide(&self) -> f32 {
        let all = [true, self.shot, self.cc, self.mini, self.theater, self.full];
        let many = all.iter().filter(|b| **b).count() as f32;
        self.autoplay_wide() + 42.0 * many + 8.0
    }

    fn autoplay_wide(&self) -> f32 {
        if self.autoplay {
            60.0
        } else {
            8.0
        }
    }

    /// Leaves out what matters least until the rest fits. All of it is in the settings menu or
    /// has a key of its own.
    fn fit(mut self, room: f32, whole: f32, brief: f32) -> Self {
        let least_first: [fn(&mut Self) -> &mut bool; 11] = [
            |b| &mut b.autoplay,
            |b| &mut b.shot,
            |b| &mut b.mini,
            |b| &mut b.theater,
            |b| &mut b.previous,
            |b| &mut b.whole_time,
            |b| &mut b.next,
            |b| &mut b.cc,
            |b| &mut b.volume,
            |b| &mut b.full,
            |b| &mut b.time,
        ];
        // A Short is so narrow that the sound would always lose to the time.
        let short: [fn(&mut Self) -> &mut bool; 3] =
            [|b| &mut b.whole_time, |b| &mut b.time, |b| &mut b.volume];
        let order = if self.group { &least_first[..] } else { &short };
        for one in order {
            if self.wide(whole, brief) <= room {
                break;
            }
            *one(&mut self) = false;
        }
        self
    }
}

fn glass(ui: &Ui, rect: Rect, strong: bool) {
    ui.painter().rect_filled(
        rect,
        round(rect.height() / 2.0),
        Color32::from_black_alpha(if strong { 150 } else { 95 }),
    );
}

/// Hands a subtitle file to the player, one line at a time unless asked for as written.
fn show_subtitles(
    e: &Player,
    st: &crate::store::Settings,
    short: bool,
    path: &std::path::Path,
    label: &str,
) {
    if !st.sub_style.as_written {
        if let Ok(srt) = crate::subtitles::read_as_srt(path) {
            let room = crate::subtitles::line_room(
                st.caption_size,
                st.sub_style.font == crate::substyle::MONOSPACE,
                short,
            );
            let lines = crate::subtitles::one_line(&srt, room);
            if !lines.is_empty() {
                e.set_caption_text(&lines, label);
                return;
            }
        }
    }
    e.set_caption_file(path, label);
}

/// Whether a line of the transcript has these words, also when they go on into the next line.
fn heard(lines: &[(f64, String)], i: usize, needle: &str) -> bool {
    let here = lines[i].1.to_lowercase();
    if here.contains(needle) {
        return true;
    }
    let Some(next) = lines.get(i + 1) else {
        return false;
    };
    let next = next.1.to_lowercase();
    !next.contains(needle) && format!("{here} {next}").contains(needle)
}

/// Lights up the words that were searched for.
fn mark_words(
    p: &egui::Painter,
    at: egui::Pos2,
    g: &egui::Galley,
    line: &str,
    needle: &str,
    color: Color32,
) {
    if needle.is_empty() {
        return;
    }
    let letters: Vec<char> = line.chars().collect();
    let want: Vec<char> = needle.chars().collect();
    let same = |a: char, b: char| a.to_lowercase().eq(b.to_lowercase());
    let mut i = 0;
    while i + want.len() <= letters.len() {
        if !(0..want.len()).all(|k| same(letters[i + k], want[k])) {
            i += 1;
            continue;
        }
        let place = |n: usize| g.pos_from_cursor(egui::text::CCursor::new(n));
        let (a, b) = (place(i), place(i + want.len()));
        // Words cut by a line break are marked up to the end of the first line.
        let right = if (a.top() - b.top()).abs() < 1.0 {
            b.left()
        } else {
            g.size().x
        };
        p.rect_filled(
            Rect::from_min_max(pos2(a.left() - 1.0, a.top()), pos2(right + 1.0, a.bottom()))
                .translate(at.to_vec2()),
            round(3.0),
            color,
        );
        i += want.len();
    }
}

impl App {
    /// Gives the player the current subtitles again after their size or layout changed.
    pub fn reshow_subtitles(&mut self) {
        let short = self.route() == Route::Shorts;
        let (Some(w), Some(e)) = (&self.watch, &self.engine) else {
            return;
        };
        if !e.status().loaded || !(w.sub_wanted || w.caption.is_some()) {
            return;
        }
        let shown = if w.is_local {
            w.caption
                .and_then(|i| w.details.ready()?.captions.get(i))
                .map(|c| (std::path::PathBuf::from(&c.url), c.label.clone()))
        } else {
            w.sub_active
                .as_ref()
                .map(|s| (s.path.clone(), s.label.clone()))
        };
        if let Some((path, label)) = shown {
            show_subtitles(e, &self.store.data.settings, short, &path, &label);
        }
    }

    /// Opens a video: asks the server about it and starts playing when it answers.
    pub fn open_video(
        &mut self,
        ctx: &egui::Context,
        mut video: Video,
        queue: Vec<Video>,
        title: String,
        start: Option<f64>,
    ) {
        if !self.behind {
            self.preview.stop();
        }
        self.hold_others();
        self.video_asked = self.opts.timings.then(std::time::Instant::now);
        if self.store.data.alerts.open(&video.id) {
            self.store.save_alerts();
        }
        if let Some(e) = &self.engine {
            e.stop();
        }
        self.screen.tex = None;
        self.screen.gl_tex = None;
        self.screen.menu = None;
        self.screen.drag = None;
        self.caption_due = None;
        if self.screen.sponsor_muted {
            self.screen.sponsor_muted = false;
            if let Some(e) = &self.engine {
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
        } else if let Some(d) = self.ahead.take(&id) {
            guessed = true;
            (d, false)
        } else {
            (self.look_up(ctx, &id, video.live, agreed), false)
        };
        self.watch = Some(Watch {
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
    fn look_up(&self, ctx: &egui::Context, id: &str, on_air: bool, agreed: bool) -> Load<Details> {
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
        let agreed = self.watch.as_ref().is_some_and(|w| w.agreed);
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
    fn agree_to_youtube(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.watch else { return };
        w.agreed = true;
        (w.problem, w.met, w.started, w.guessed) = (None, false, false, false);
        w.tried.clear();
        let (id, on_air) = (w.video.id.clone(), w.video.live);
        let details = self.look_up(ctx, &id, on_air, true);
        if let Some(w) = &mut self.watch {
            w.details = details;
        }
    }

    /// Tells every player, and everything it is fetching, by which rule to do that.
    pub fn follow_rules(&self) {
        let s = &self.store.data.settings;
        let behind = self
            .tabs
            .iter()
            .filter_map(|t| Some((t.watch.as_ref(), t.engine.as_ref()?)));
        let here = self.engine.iter().map(|e| (self.watch.as_ref(), e));
        for (w, e) in here.chain(behind) {
            e.set_rule(&rule_for(w, s));
        }
        for e in &self.spare {
            e.set_rule(&Rule::of(s));
        }
    }

    /// Goes on with this tab's video now that the tab is looked at again.
    pub fn pick_up_video(&mut self, ctx: &egui::Context) {
        if self.watch.as_ref().is_none_or(Watch::failed) {
            return;
        }
        self.hold_others();
        let Some(w) = &mut self.watch else { return };
        let held = std::mem::take(&mut w.held);
        if held {
            // The countdown to the next video starts over.
            w.ended_at = None;
        }
        let Some((at, go_on)) = w.asleep.take() else {
            let s = self.status();
            if let Some(e) = self.engine.as_ref().filter(|_| held && !s.ended) {
                e.set_paused(false);
            }
            return;
        };
        if now() - w.asked_at > ADDRESS_GOOD_FOR && !w.is_local {
            if let Some(w) = &self.watch {
                let (v, q, t) = (w.video.clone(), w.queue.clone(), w.queue_title.clone());
                self.open_video(ctx, v, q, t, Some(at));
            }
            return;
        }
        w.tried.clear();
        self.start_stream(ctx, at);
        if let Some(e) = self.engine.as_ref().filter(|_| !go_on) {
            e.set_paused(true);
        }
    }

    pub fn close_video(&mut self) {
        if !self.behind {
            self.preview.stop();
        }
        if let Some(e) = &self.engine {
            e.stop();
            e.set_sub_margin(22);
        }
        self.caption_due = None;
        self.watch = None;
        self.screen = Screen {
            looping: self.screen.looping,
            ..Default::default()
        };
    }

    pub fn status(&self) -> Status {
        self.engine.as_ref().map(|e| e.status()).unwrap_or_default()
    }

    pub fn render_gl_frame(&mut self, frame: &mut eframe::Frame) {
        if let Some(e) = &mut self.engine {
            if e.is_gl() {
                self.screen.gl_tex = e.render_gl(frame);
            }
        }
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
        p.set_rule(&rule_for(self.watch.as_ref(), s));
    }

    fn ensure_engine(&mut self, ctx: &egui::Context) -> bool {
        if self.engine.is_none() {
            if let Some(p) = self.free_player() {
                self.tune(&p);
                p.set_shown(!self.behind);
                self.screen.blank();
                self.engine = Some(p);
                return true;
            }
            let fonts = self.sub_cache_dir().with_file_name("fonts");
            // Without it, subtitles still show, in a font the computer has.
            let _ = crate::theme::share_fonts(&fonts);
            match Player::new(ctx, self.opts.silent, self.gl_init.as_ref(), &fonts) {
                Ok(p) => {
                    self.tune(&p);
                    p.set_shown(!self.behind);
                    self.screen.sub_margin = 22;
                    self.engine = Some(p);
                }
                Err(e) => {
                    if let Some(w) = &mut self.watch {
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
        let Some(w) = &mut self.watch else { return };
        w.tried.clear();
        w.problem = None;
        let at = goes_on_at(&s, w.start);
        self.start_stream(ctx, at);
        if let Some(e) = self.engine.as_ref().filter(|_| s.paused && !s.ended) {
            e.set_paused(true);
        }
    }

    /// Starts the best stream that hasn't failed yet, from `at` seconds.
    fn start_stream(&mut self, ctx: &egui::Context, at: f64) {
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
        let rule = rule_for(self.watch.as_ref(), &self.store.data.settings);
        let speed = self.speed_now();
        let sub_cache = self.sub_cache_dir();
        let mut sub_request: Option<(String, bool)> = None;
        {
            let (Some(w), Some(engine)) = (&mut self.watch, &self.engine) else {
                return;
            };
            let Some(d) = w.details.ready() else { return };
            w.started = true;
            w.start = at;
            w.ended_at = None;
            engine.set_loop(self.screen.looping && !d.video.live);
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
                    self.caption_due = Some(PendingCaption::File(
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
                .watch
                .as_ref()
                .map(|w| w.video.id.clone())
                .unwrap_or_default();
            if crate::subtitles::cached_path(&sub_cache, &id, &lang).is_some() {
                self.request_subtitles_with(ctx, &lang, allow_ytdlp);
            } else if let Some(w) = &mut self.watch {
                w.sub_later = Some((lang, allow_ytdlp));
            }
        }
    }

    /// What will be useful in a moment is fetched now: the video under the pointer, and the one
    /// that plays after this.
    pub fn look_ahead(&mut self, ctx: &egui::Context) {
        self.ahead.poll();
        let (via, hover) = {
            let s = &self.store.data.settings;
            (net::via_server(s), s.hover_previews)
        };
        let v = self
            .preview
            .pointed_at()
            .filter(|_| !self.scroller.moving() && !self.swipe.active() && self.dialog.is_none())
            .map(|v| v.id.clone());
        let pressed = ctx.input(|i| i.pointer.primary_down());
        if self.ahead.over(ctx, v.as_deref(), pressed) {
            if let Some(id) = v {
                self.ahead.ask(ctx, &self.api, &id, via);
                if pressed || hover {
                    self.open_early(&id);
                }
            }
        }
        let s = self.status();
        let ending = s.loaded && !s.paused && s.dur > 0.0 && s.dur - s.pos < LOOK_AHEAD;
        let plays_on = self.store.data.settings.autoplay
            || self.watch.as_ref().is_some_and(|w| !w.queue.is_empty());
        if ending && plays_on && self.watch.as_ref().is_some_and(|w| !w.video.live) {
            if let Some(next) = self.up_next() {
                self.ahead.ask(ctx, &self.api, &next.id, via);
                if s.dur - s.pos < 8.0 {
                    self.open_early(&next.id);
                }
            }
        }
    }

    /// Fetches the beginning of the streams that would be played if this video were opened.
    fn open_early(&self, id: &str) {
        let s = &self.store.data.settings;
        let Some(d) = self.ahead.known(id).filter(|d| !d.video.live) else {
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
    fn renew(&mut self, ctx: &egui::Context, at: f64) {
        let via = net::via_server(&self.store.data.settings);
        let now = self.clock();
        let Some(w) = &mut self.watch else { return };
        self.ahead.forget(&w.video.id);
        let (api, id) = (self.api.clone(), w.video.id.clone());
        w.renewed = Some(now);
        w.renewal = Some((Fetch::run(ctx, move || api.details_anew(&id, via)), at));
    }

    /// Puts new addresses in place of the old ones, once they are here.
    fn take_renewal(&mut self, ctx: &egui::Context) {
        let Some(w) = &mut self.watch else { return };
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

    /// Opens the transcript beside the video (reading the subtitles already here, or fetching
    /// one language once), or closes it.
    pub fn toggle_transcript(&mut self, ctx: &egui::Context) {
        let pref = crate::subtitles::clean_lang(&self.store.data.settings.caption_lang);
        let api = self.api.clone();
        let dl = self.downloads.clone();
        let allow_ytdlp = self.may_ask_youtube();
        let cache = self.sub_cache_dir();
        let Some(w) = &mut self.watch else { return };
        if w.transcript.take().is_some() {
            return;
        }
        let caps = w
            .details
            .ready()
            .map(|d| d.captions.clone())
            .unwrap_or_default();
        let read = |path: std::path::PathBuf| {
            move || -> Result<Vec<(f64, String)>, String> {
                let lines = crate::subtitles::cues(&crate::subtitles::read_as_srt(&path)?);
                if lines.is_empty() {
                    Err("This video's subtitles have no text.".into())
                } else {
                    Ok(lines)
                }
            }
        };
        let job = if let Some(res) = &w.sub_active {
            Load::start(ctx, read(res.path.clone()))
        } else if w.is_local {
            let cap = w
                .caption
                .and_then(|i| caps.get(i).cloned())
                .or_else(|| caps.first().cloned());
            match cap {
                Some(c) => Load::start(ctx, read(std::path::PathBuf::from(c.url))),
                None => {
                    Load::Failed("This video has no subtitles, so there is no transcript.".into())
                }
            }
        } else {
            let id = w.video.id.clone();
            let lang = w
                .caption
                .and_then(|i| caps.get(i).map(|c| crate::subtitles::clean_lang(&c.lang)))
                .unwrap_or(pref);
            // One language, one try: the same safeguards as turning subtitles on.
            w.sub_attempted.insert(lang.clone());
            Load::start(ctx, move || {
                let res = crate::subtitles::fetch_subtitle(
                    &api,
                    &dl,
                    &cache,
                    &id,
                    &lang,
                    &caps,
                    allow_ytdlp,
                )?;
                read(res.path)()
            })
        };
        w.transcript = Some(job);
    }

    fn transcript_panel(&mut self, ui: &mut Ui) {
        let pos = self.engine.as_ref().map(|e| e.status().pos);
        let mut wanted = std::mem::take(&mut self.transcript_find);
        let Some(w) = &mut self.watch else { return };
        let Some(t) = &mut w.transcript else { return };
        t.poll();
        let pal = self.pal;
        let width = ui.available_width();
        let list_h = match &*t {
            Load::Ready(lines) => (lines.len() as f32 * 44.0 + 16.0).clamp(80.0, 380.0),
            _ => 80.0,
        };
        let head = if t.ready().is_some() { 108.0 } else { 64.0 };
        let (area, _) = ui.allocate_exact_size(vec2(width, head + list_h), Sense::hover());
        ui.painter().rect(
            area,
            round(12.0),
            pal.bg,
            Stroke::new(1.0, pal.line),
            egui::StrokeKind::Inside,
        );
        text(
            ui.painter(),
            area.min + vec2(16.0, 18.0),
            "Transcript",
            spec(bold(18.0), pal.text, width - 80.0, 1, 24.0),
        );
        let mut close = false;
        if icon_button(
            ui,
            pos2(area.right() - 32.0, area.top() + 30.0),
            ICON_CLOSE,
            &pal,
            "Close transcript",
        )
        .clicked()
        {
            close = true;
        }
        ui.painter().hline(
            area.x_range(),
            area.top() + head - 4.0,
            Stroke::new(1.0, pal.line),
        );
        let list = Rect::from_min_max(
            pos2(area.left() + 1.0, area.top() + head - 3.0),
            area.max - vec2(1.0, 8.0),
        );
        let mut jump = false;
        if t.ready().is_some() {
            let r = Rect::from_min_size(area.min + vec2(16.0, 58.0), vec2(width - 32.0, 36.0));
            let f = crate::rows::field_at(
                ui,
                r,
                "transcript-find",
                "Search in this video",
                &mut wanted,
                &pal,
            );
            jump = f.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        }
        let needle = wanted.trim().to_lowercase();
        self.no_swipe_rects.push(list);
        let mut seek = None;
        match &*t {
            Load::Ready(lines) => {
                let now = pos.unwrap_or(-1.0);
                let current = lines.iter().rposition(|(s, _)| *s <= now);
                let hits: Vec<usize> = (0..lines.len())
                    .filter(|i| needle.is_empty() || heard(lines, *i, &needle))
                    .collect();
                if jump && !needle.is_empty() {
                    // The next place after now, so Enter again goes on to the one after.
                    let next = hits
                        .iter()
                        .find(|i| lines[**i].0 > now + 0.5)
                        .or(hits.first());
                    seek = next.map(|i| lines[*i].0);
                }
                if hits.is_empty() {
                    text(
                        ui.painter(),
                        list.min + vec2(16.0, 16.0),
                        "Nobody says that in this video.",
                        spec(regular(14.0), pal.sub, width - 32.0, 1, 20.0),
                    );
                }
                let mut c = ui.new_child(UiBuilder::new().max_rect(list).id_salt("transcript"));
                c.set_clip_rect(list.intersect(ui.clip_rect()));
                egui::ScrollArea::vertical()
                    .id_salt("transcript-scroll")
                    .auto_shrink(false)
                    .show(&mut c, |ui| {
                        for i in hits {
                            let (start, line) = &lines[i];
                            let g = galley(
                                ui.painter(),
                                line,
                                &spec(regular(14.0), pal.text, width - 104.0, 4, 20.0),
                            );
                            let h = g.size().y + 16.0;
                            let (r, resp) =
                                ui.allocate_exact_size(vec2(width - 2.0, h), Sense::click());
                            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                            if Some(i) == current {
                                ui.painter().rect_filled(
                                    r.shrink2(vec2(8.0, 0.0)),
                                    round(8.0),
                                    pal.fill,
                                );
                            } else if resp.hovered() {
                                ui.painter().rect_filled(
                                    r.shrink2(vec2(8.0, 0.0)),
                                    round(8.0),
                                    pal.fill_hover,
                                );
                            }
                            let stamp = crate::util::clock(*start);
                            let sg = galley(
                                ui.painter(),
                                &stamp,
                                &spec(medium(12.0), pal.text, 64.0, 1, 20.0),
                            );
                            let pill_r = Rect::from_min_size(
                                pos2(r.left() + 16.0, r.top() + 8.0),
                                vec2(sg.size().x + 12.0, 20.0),
                            );
                            ui.painter().rect_filled(pill_r, round(4.0), pal.fill_hover);
                            ui.painter()
                                .galley(pill_r.min + vec2(6.0, 0.0), sg, pal.text);
                            let at = pos2(r.left() + 88.0, r.top() + 8.0);
                            mark_words(
                                ui.painter(),
                                at,
                                &g,
                                line,
                                &needle,
                                pal.link.gamma_multiply(0.3),
                            );
                            ui.painter().galley(at, g, pal.text);
                            if resp.clicked() {
                                seek = Some(*start);
                            }
                        }
                    });
            }
            Load::Failed(e) => {
                text(
                    ui.painter(),
                    list.min + vec2(16.0, 16.0),
                    e,
                    spec(regular(14.0), pal.sub, width - 32.0, 4, 20.0),
                );
            }
            _ => {
                text(
                    ui.painter(),
                    list.min + vec2(16.0, 16.0),
                    "Getting the transcript…",
                    spec(regular(14.0), pal.sub, width - 32.0, 1, 20.0),
                );
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        if close {
            w.transcript = None;
            wanted.clear();
        }
        self.transcript_find = wanted;
        ui.add_space(16.0);
        if let Some(s) = seek {
            self.seek_to(s);
        }
    }

    pub fn request_subtitles(&mut self, ctx: &egui::Context, lang: &str) {
        let allow_ytdlp = self.may_ask_youtube();
        self.request_subtitles_with(ctx, lang, allow_ytdlp);
    }

    fn request_subtitles_with(&mut self, ctx: &egui::Context, lang: &str, allow_ytdlp: bool) {
        let loaded = self.status().loaded;
        let short = self.route() == Route::Shorts;
        let sub_cache = self.sub_cache_dir();
        let api = self.api.clone();
        let dl = self.downloads.clone();
        let mut toast_msg: Option<String> = None;
        {
            let Some(w) = &mut self.watch else { return };
            let norm = crate::subtitles::clean_lang(lang);
            if w.is_local {
                let Some(d) = w.details.ready() else { return };
                if d.captions.is_empty() {
                    toast_msg = Some("This video has no subtitles".into());
                } else {
                    let idx = d
                        .captions
                        .iter()
                        .position(|c| crate::subtitles::clean_lang(&c.lang) == norm)
                        .unwrap_or_else(|| preferred_caption(&d.captions, lang));
                    let cap = d.captions[idx].clone();
                    w.caption = Some(idx);
                    w.sub_wanted = true;
                    let path = std::path::PathBuf::from(&cap.url);
                    if loaded {
                        if let Some(e) = &self.engine {
                            show_subtitles(e, &self.store.data.settings, short, &path, &cap.label);
                        }
                    } else {
                        self.caption_due = Some(PendingCaption::File(path, cap.label));
                    }
                }
            } else {
                let id = w.video.id.clone();
                let server_caps = w
                    .details
                    .ready()
                    .map(|d| d.captions.clone())
                    .unwrap_or_default();
                let match_idx = server_caps
                    .iter()
                    .position(|c| crate::subtitles::clean_lang(&c.lang) == norm);
                if let Some(path) = crate::subtitles::cached_path(&sub_cache, &id, &norm) {
                    let label = match_idx
                        .and_then(|i| server_caps.get(i))
                        .map(|c| c.label.clone())
                        .unwrap_or_else(|| norm.to_uppercase());
                    w.sub_active = Some(crate::subtitles::SubFetchResult {
                        path: path.clone(),
                        lang: norm.clone(),
                        label: label.clone(),
                        source: crate::subtitles::SubSource::Cache,
                    });
                    w.sub_wanted = true;
                    w.caption = match_idx;
                    if loaded {
                        if let Some(e) = &self.engine {
                            show_subtitles(e, &self.store.data.settings, short, &path, &label);
                        }
                    } else {
                        self.caption_due = Some(PendingCaption::File(path, label));
                    }
                } else if allow_ytdlp
                    && w.sub_attempted.contains(&norm)
                    && w.sub_active.as_ref().map(|s| s.lang.as_str()) != Some(norm.as_str())
                {
                    toast_msg =
                        Some("Subtitles couldn't be fetched for this language earlier.".into());
                } else {
                    if allow_ytdlp {
                        w.sub_attempted.insert(norm.clone());
                    }
                    w.sub_wanted = true;
                    w.caption = match_idx;
                    let cache = sub_cache;
                    w.sub_job = Some(Fetch::run(ctx, move || {
                        crate::subtitles::fetch_subtitle(
                            &api,
                            &dl,
                            &cache,
                            &id,
                            &norm,
                            &server_caps,
                            allow_ytdlp,
                        )
                    }));
                }
            }
        }
        if let Some(msg) = toast_msg {
            self.toast(&msg);
        }
    }

    pub fn choose_audio_track(&mut self, ctx: &egui::Context, idx: usize) {
        if let Some(w) = &mut self.watch {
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

    pub fn take_video_screenshot(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.watch else { return };
        let Some(e) = &self.engine else { return };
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

    pub fn choose_quality(&mut self, ctx: &egui::Context, q: Quality) {
        if let Some(w) = &mut self.watch {
            w.current = Some(q);
        }
        self.start_stream_again(ctx);
    }

    pub fn choose_caption(&mut self, ctx: &egui::Context, which: Option<usize>) {
        let cap_lang = self.store.data.settings.caption_lang.clone();
        let loaded = self.status().loaded;
        let short = self.route() == Route::Shorts;
        let req_lang: Option<String>;
        {
            let Some(w) = &mut self.watch else { return };
            match which {
                None => {
                    w.sub_wanted = false;
                    w.caption = None;
                    self.caption_due = None;
                    self.store.data.settings.captions = false;
                    self.store.touch();
                    if let Some(e) = &self.engine {
                        e.set_caption(None);
                    }
                    return;
                }
                Some(i) => {
                    self.store.data.settings.captions = true;
                    self.store.touch();
                    if w.is_local {
                        w.caption = Some(i);
                        w.sub_wanted = true;
                        let track = w.details.ready().and_then(|d| d.captions.get(i).cloned());
                        if let Some(c) = track {
                            let path = std::path::PathBuf::from(&c.url);
                            if loaded {
                                if let Some(e) = &self.engine {
                                    show_subtitles(
                                        e,
                                        &self.store.data.settings,
                                        short,
                                        &path,
                                        &c.label,
                                    );
                                }
                            } else {
                                self.caption_due = Some(PendingCaption::File(path, c.label));
                            }
                        }
                        return;
                    }
                    w.caption = Some(i);
                    req_lang = Some(
                        w.details
                            .ready()
                            .and_then(|d| d.captions.get(i).map(|c| c.lang.clone()))
                            .unwrap_or(cap_lang),
                    );
                }
            }
        }
        if let Some(lang) = req_lang {
            self.request_subtitles(ctx, &lang);
        }
    }

    pub fn toggle_captions(&mut self, ctx: &egui::Context) {
        let cap_lang = self.store.data.settings.caption_lang.clone();
        let (is_on, is_local, local_empty, req_lang, local_idx) = {
            let Some(w) = &self.watch else { return };
            let is_on = w.sub_wanted || w.caption.is_some();
            if is_on {
                (true, w.is_local, false, None, None)
            } else if w.is_local {
                let Some(d) = w.details.ready() else { return };
                if d.captions.is_empty() {
                    (false, true, true, None, None)
                } else {
                    (
                        false,
                        true,
                        false,
                        None,
                        Some(preferred_caption(&d.captions, &cap_lang)),
                    )
                }
            } else {
                let lang = w
                    .details
                    .ready()
                    .filter(|d| !d.captions.is_empty())
                    .map(|d| {
                        d.captions[preferred_caption(&d.captions, &cap_lang)]
                            .lang
                            .clone()
                    })
                    .unwrap_or(cap_lang);
                (false, false, false, Some(lang), None)
            }
        };
        if is_on {
            self.choose_caption(ctx, None);
        } else if is_local {
            if local_empty {
                self.toast("This video has no subtitles");
            } else if let Some(i) = local_idx {
                self.choose_caption(ctx, Some(i));
            }
        } else if let Some(lang) = req_lang {
            self.store.data.settings.captions = true;
            self.store.touch();
            self.request_subtitles(ctx, &lang);
        }
    }

    pub fn jump_to_live(&mut self) {
        let now = self.clock();
        let (Some(w), Some(e)) = (&mut self.watch, &self.engine) else {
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
    fn live_span(&self, s: &Status) -> Option<(f64, f64, f64)> {
        let w = self.watch.as_ref().filter(|w| w.video.live)?;
        let hi = w.live.edge(self.clock());
        let lo = s.cached_from.unwrap_or(s.pos).min(s.pos).min(hi - 1.0);
        Some((lo, hi, if w.live.following { hi } else { s.pos }))
    }

    /// Keeps a livestream live, and opens it again when it broke off.
    fn tend_live(&mut self, ctx: &egui::Context, s: &Status, now: f64) {
        let chosen = self.store.data.settings.speed;
        let (Some(w), Some(e)) = (&mut self.watch, &self.engine) else {
            return;
        };
        if !w.video.live || !w.started || w.problem.is_some() {
            return;
        }
        if (s.ended || s.error.is_some()) && w.live.age(now) > 30.0 {
            // The address runs out after some hours, or the connection was gone for long.
            if let Some(w) = self.watch.take() {
                self.open_video(ctx, w.video, w.queue, w.queue_title, Some(0.0));
                if let Some(w) = &mut self.watch {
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
        let Some(e) = &self.engine else { return };
        if s.ended && self.watch.as_ref().is_some_and(|w| w.video.live) {
            if let Some(w) = &mut self.watch {
                w.live.reopen = true;
            }
        } else if s.ended {
            e.seek(0.0);
            e.set_paused(false);
            if let Some(w) = &mut self.watch {
                w.ended_at = None;
                w.stay = false;
            }
        } else {
            e.set_paused(!s.paused);
            self.screen.flash = Some((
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
        let is_live = self.watch.as_ref().is_some_and(|w| w.video.live);
        // There is nothing after now.
        if by > 0.0 && is_live && self.watch.as_ref().is_some_and(|w| w.live.following) {
            return;
        }
        if self.engine.is_some() && s.dur > 0.0 {
            let to = s.pos + by;
            self.seek_to(if is_live {
                to
            } else {
                to.clamp(0.0, (s.dur - 0.2).max(0.0))
            });
            // With the pointer on the video, the bar comes up and shows where it went.
            self.screen.moved = self.clock();
        }
    }

    pub fn seek_to(&mut self, to: f64) {
        let now = self.clock();
        let span = self.live_span(&self.status());
        let (Some(w), Some(e)) = (&mut self.watch, &self.engine) else {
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
        if let Some(e) = &self.engine {
            e.set_volume(volume, muted || self.screen.sponsor_muted);
        }
        for t in &self.tabs {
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
    fn speed_now(&self) -> f32 {
        let usual = self.store.data.settings.speed.max(0.1);
        if self.held.is_some_and(|h| h.fast) {
            usual.max(FAST)
        } else {
            usual
        }
    }

    /// Space goes down: let go soon, it is play or pause; held, the video goes faster meanwhile.
    pub fn hold_down(&mut self) {
        if self.held.is_none() {
            self.held = Some(Held {
                since: self.clock(),
                fast: false,
                paused: false,
            });
        }
    }

    pub fn tend_hold(&mut self, ctx: &egui::Context, elsewhere: bool) {
        let Some(h) = self.held else { return };
        let (down, here) = ctx.input(|i| (i.key_down(egui::Key::Space), i.focused));
        let gone = elsewhere || !here || self.watch.is_none();
        if gone || !down {
            self.held = None;
            if h.fast {
                self.usual_speed();
                if let Some(e) = self.engine.as_ref().filter(|_| h.paused) {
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
        let live = self.watch.as_ref().is_some_and(|w| w.video.live);
        if live || !s.loaded || s.ended {
            return;
        }
        if s.paused {
            self.hold_others();
        }
        self.held = Some(Held {
            fast: true,
            paused: s.paused,
            ..h
        });
        if let Some(e) = &self.engine {
            e.set_speed(self.speed_now());
            e.set_paused(false);
        }
        ctx.request_repaint();
    }

    /// Gives every player the chosen speed.
    fn usual_speed(&self) {
        let clamped = self.store.data.settings.speed;
        // For a livestream, `tend_live` decides when it counts.
        let live = self.watch.as_ref().is_some_and(|w| w.video.live);
        if let Some(e) = self.engine.as_ref().filter(|_| !live) {
            e.set_speed(clamped);
        }
        for t in &self.tabs {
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

    fn up_next(&self) -> Option<Video> {
        let w = self.watch.as_ref()?;
        if !w.queue.is_empty() {
            return w.queue.get(w.queue_at + 1).cloned();
        }
        // Autoplay leaves out what the person asked not to see.
        w.details
            .ready()?
            .related
            .iter()
            .find(|v| !self.store.is_blocked_video(v))
            .cloned()
    }

    pub fn play_next(&mut self) {
        let Some(next) = self.up_next() else { return };
        self.play_from_queue(next);
    }

    fn play_from_queue(&mut self, video: Video) {
        let (queue, title) = match &self.watch {
            Some(w) if w.queue.iter().any(|v| v.id == video.id) => {
                (w.queue.clone(), w.queue_title.clone())
            }
            _ => (Vec::new(), String::new()),
        };
        self.acts.push(Act::Play {
            video,
            queue,
            title,
            start: None,
        });
    }

    pub fn play_previous(&mut self) {
        if let Some(w) = &self.watch {
            if w.queue_at > 0 {
                if let Some(v) = w.queue.get(w.queue_at - 1).cloned() {
                    self.play_from_queue(v);
                }
            }
        }
    }

    pub fn enqueue(&mut self, v: Video) {
        match &mut self.watch {
            Some(w) => {
                if w.queue.is_empty() {
                    w.queue = vec![w.video.clone()];
                    w.queue_title = "Queue".into();
                    w.queue_at = 0;
                }
                if !w.queue.iter().any(|x| x.id == v.id) {
                    w.queue.push(v);
                }
                self.toast("Added to queue");
            }
            None => self.acts.push(play(&v)),
        }
    }

    /// Everything about the current video that moves on by itself.
    pub fn tick_video(&mut self, ctx: &egui::Context) {
        let mut begin = None;
        let mut apply_sub: Option<(std::path::PathBuf, String)> = None;
        let mut sub_err: Option<String> = None;
        // An answer from the server alone that is no use: ask the long way round.
        if let Some(w) = &mut self.watch {
            if w.guessed
                && w.details.poll()
                && w.details.ready().is_none_or(|d| d.qualities.is_empty())
            {
                let (id, on_air) = (w.video.id.clone(), w.video.live);
                w.guessed = false;
                let again = self.look_up(ctx, &id, on_air, false);
                if let Some(w) = &mut self.watch {
                    w.details = again;
                }
            }
        }
        self.take_renewal(ctx);
        if let Some(w) = &mut self.watch {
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
                if let Some(e) = &self.engine {
                    show_subtitles(e, &self.store.data.settings, short, &path, &label);
                }
            } else {
                self.caption_due = Some(PendingCaption::File(path, label));
            }
        }
        if let Some(e) = sub_err {
            self.toast(&e);
        }
        if s.loaded {
            if let (Some(pending), Some(e)) = (self.caption_due.take(), &self.engine) {
                match pending {
                    PendingCaption::Url(url, label) => e.set_caption(Some((&url, &label))),
                    PendingCaption::File(path, label) => {
                        show_subtitles(e, &self.store.data.settings, short, &path, &label)
                    }
                }
            }
        }
        let mut retry = false;
        let mut next = false;
        let mut renew = false;
        if let Some(w) = &mut self.watch {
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
            if s.ended && !w.stay && !self.screen.looping && !cut {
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
        match self.sleep.filter(|_| self.on_stage()) {
            Some(Sleep::At(at)) if now >= at => {
                self.sleep = None;
                if s.loaded && !s.paused && !s.ended {
                    self.toggle_pause();
                }
                self.toast("Sleep timer: paused");
            }
            Some(Sleep::At(at)) => {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64((at - now).max(0.5)));
            }
            Some(Sleep::EndOfVideo) if s.ended && !self.screen.looping => {
                self.sleep = None;
                next = false;
                if let Some(w) = &mut self.watch {
                    w.stay = true;
                }
                self.toast("Sleep timer: stopped at the end");
            }
            _ => {}
        }
        if renew || retry {
            let from = self.watch.as_ref().map_or(0.0, |w| w.start);
            let at = goes_on_at(&s, from);
            if renew {
                self.renew(ctx, at);
            } else {
                self.start_stream(ctx, at);
            }
        }
        self.skip_segments(ctx, &s, now);
        if next {
            if let Some(w) = &mut self.watch {
                w.stay = true;
            }
            self.play_next();
        }
    }

    /// Jumps over skipped segments and temporarily mutes `mute` segments (respecting channel allowlist).
    fn skip_segments(&mut self, ctx: &egui::Context, s: &Status, now: f64) {
        let allowlisted = self
            .watch
            .as_ref()
            .is_some_and(|w| self.store.is_sponsor_allowed(&w.video.author_id));
        let speed = self.speed_now() as f64;
        let st = &self.store.data.settings;
        let user_muted = st.muted;
        let Some(w) = &mut self.watch else { return };
        if !st.sponsor_block || allowlisted || !s.loaded || s.ended || w.video.live || s.dur <= 0.0
        {
            if self.screen.sponsor_muted {
                self.screen.sponsor_muted = false;
                if let Some(e) = &self.engine {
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
        if should_mute != self.screen.sponsor_muted {
            self.screen.sponsor_muted = should_mute;
            if let Some(e) = &self.engine {
                e.set_mute_only(user_muted || should_mute);
            }
        }

        if self.screen.drag.is_some() || w.skipped.is_some_and(|(_, at)| now - at < 0.7) {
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

    /// "Sponsor skipped", with a way back, or "Jump to highlight" when a POI marker exists.
    fn skip_note(&mut self, ui: &mut Ui, rect: Rect, now: f64) {
        let pos = self.status().pos;
        let sb_on = self.store.data.settings.sponsor_block;
        let sb_quiet = self.store.data.settings.sponsor_quiet;
        let Some(w) = &mut self.watch else { return };
        let Some(all) = w.segments.ready() else {
            return;
        };
        let dark = Pal::new(true);

        if !sb_quiet {
            if let Some((i, at)) = w.skipped {
                let left = 5.0 - (now - at);
                if let Some(seg) = all.get(i).filter(|_| left > 0.0 && !w.kept.contains(&i)) {
                    let from = seg.from;
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs_f64(left + 0.02));
                    let g = galley(
                        ui.painter(),
                        &format!("{} skipped", seg.label()),
                        &spec(medium(14.0), WHITE, 240.0, 1, 20.0),
                    );
                    let bw = pill_width(ui, false, "Undo");
                    let size = vec2(g.size().x + bw + 48.0, 48.0);
                    let r =
                        Rect::from_min_size(rect.right_bottom() - vec2(size.x + 16.0, 126.0), size);
                    ui.interact(r, ui.scope_id().with("skip-note"), Sense::click());
                    ui.painter()
                        .rect_filled(r, round(24.0), Color32::from_black_alpha(200));
                    ui.painter().circle_filled(
                        pos2(r.left() + 20.0, r.center().y),
                        5.0,
                        seg.color(),
                    );
                    ui.painter()
                        .galley(pos2(r.left() + 34.0, r.center().y - 10.0), g, WHITE);
                    let at = pos2(r.right() - bw - 6.0, r.center().y - 18.0);
                    if pill(ui, at, None, "Undo", Tone::Strong, &dark).clicked() {
                        w.kept.insert(i);
                        self.seek_to(from);
                    }
                    return;
                }
            }
        }

        // Show "Jump to highlight" pill before the POI timestamp when SponsorBlock has one.
        if sb_on {
            if let Some(poi) = highlight_time(all).filter(|&t| t > pos + 2.0) {
                let label = format!("Jump to highlight ({})", clock(poi));
                let bw = pill_width(ui, true, &label);
                let at = pos2(rect.right() - bw - 16.0, rect.bottom() - 120.0);
                if pill(ui, at, Some(ICON_STAR), &label, Tone::Soft, &dark).clicked() {
                    self.seek_to(poi);
                }
            }
        }
    }

    fn take_picture(&mut self, ctx: &egui::Context, rect: Rect, s: &Status) {
        let Some(e) = &mut self.engine else { return };
        let px = rect.size() * ctx.pixels_per_point();
        // Never draw more lines than the video has, except that captions stay sharp at 720.
        let scale = ((s.height as f32).max(720.0) / px.y).min(1.0);
        e.want_size(
            (px.x * scale).round() as usize,
            (px.y * scale).round() as usize,
        );
        if let Some(frame) = e.new_frame() {
            match (frame, &mut self.screen.tex) {
                (Some(img), Some(t)) => t.set(img, TextureOptions::LINEAR),
                (Some(img), none) => {
                    *none = Some(ctx.load_texture("video", img, TextureOptions::LINEAR))
                }
                (None, t) => *t = None,
            }
        }
    }

    pub fn player(&mut self, ui: &mut Ui, rect: Rect, mode: Mode) {
        let ctx = ui.ctx().clone();
        let now = self.clock();
        let s = self.status();
        self.take_picture(&ctx, rect, &s);
        let radius = match mode {
            Mode::Page | Mode::Mini | Mode::Short => 12.0,
            _ => 0.0,
        };
        ui.painter()
            .rect_filled(rect, round(radius), Color32::BLACK);
        let Some(w) = &self.watch else { return };
        let audio_only = self.store.data.settings.audio_only;
        if audio_only {
            let max_w = if ctx.pixels_per_point() > 1.25 {
                1280
            } else {
                720
            };
            if let Some(t) = self
                .img
                .get(&thumb_url(&self.api.base(), &w.video.id), max_w)
            {
                picture(ui, rect, &t, round(radius));
            }
            ui.painter()
                .rect_filled(rect, round(radius), Color32::from_black_alpha(150));
            // Subtle cover art / audio-only badge and animated bars.
            let c = rect.center();
            ui.painter()
                .circle_filled(c, 34.0, Color32::from_black_alpha(160));
            icon(ui.painter(), c, ICON_HEADPHONES, 34.0, WHITE);
            if !s.paused && s.loaded {
                let t = now as f32;
                for i in -3i32..=3 {
                    let phase = t * 5.0 + i as f32 * 0.85;
                    let bh = 8.0 + ((phase.sin() * 0.5 + 0.5) * 20.0);
                    let bx = c.x + i as f32 * 10.0;
                    let bar_r = Rect::from_center_size(pos2(bx, c.y + 52.0), vec2(5.0, bh));
                    ui.painter().rect_filled(bar_r, round(2.0), WHITE);
                }
                ctx.request_repaint();
            }
        } else if let Some((tex_id, [tw, th])) = self.screen.gl_tex {
            picture_id(ui, rect, tex_id, vec2(tw as f32, th as f32), round(radius));
        } else if let Some(t) = &self.screen.tex {
            picture(ui, rect, t, round(radius));
        } else if w.problem.is_none() {
            let max_w = if ctx.pixels_per_point() > 1.25 {
                1280
            } else {
                720
            };
            if let Some(t) = self
                .img
                .get(&thumb_url(&self.api.base(), &w.video.id), max_w)
            {
                picture(ui, rect, &t, round(radius));
                ui.painter()
                    .rect_filled(rect, round(radius), Color32::from_black_alpha(90));
            }
        }

        let surface = ui.interact(rect, ui.scope_id().with("video"), Sense::click());
        if surface.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
            self.screen.moved = now;
        }
        if surface.clicked() {
            if self.screen.menu.is_some() {
                self.screen.menu = None;
            } else if mode == Mode::Mini {
                self.acts.push(Act::Go(Route::Watch(w.video.id.clone())));
            } else {
                self.toggle_pause();
            }
        }
        if surface.double_clicked() && !matches!(mode, Mode::Mini | Mode::Short) {
            self.toggle_fullscreen(&ctx);
        }

        if let Some(problem) = self.watch.as_ref().and_then(|w| w.problem.clone()) {
            self.player_problem(ui, rect, &problem);
            return;
        }
        let Some(w) = &self.watch else { return };
        let waiting = !s.loaded || s.buffering;
        if waiting {
            spinner(ui, rect.center(), 26.0, WHITE);
        }
        if let Some((ic, at)) = self.screen.flash {
            let t = ((now - at) / 0.5) as f32;
            if t < 1.0 {
                let a = 1.0 - t;
                let r = 30.0 + 14.0 * t;
                ui.painter().circle_filled(
                    rect.center(),
                    r,
                    Color32::from_black_alpha((130.0 * a) as u8),
                );
                icon(
                    ui.painter(),
                    rect.center(),
                    ic,
                    36.0,
                    Color32::from_white_alpha((255.0 * a) as u8),
                );
                ctx.request_repaint();
            } else {
                self.screen.flash = None;
            }
        }
        if self.held.is_some_and(|h| h.fast) && mode != Mode::Mini {
            // Small and out of the way, for as long as the key is down.
            let note =
                Rect::from_center_size(rect.center_top() + vec2(0.0, 32.0), vec2(62.0, 28.0));
            ui.painter()
                .rect_filled(note, round(14.0), Color32::from_black_alpha(150));
            let mid = note.center();
            ui.painter().text(
                mid - vec2(9.0, 0.0),
                Align2::CENTER_CENTER,
                "2x",
                medium(13.0),
                WHITE,
            );
            icon(
                ui.painter(),
                mid + vec2(12.0, 0.0),
                ICON_FAST_FORWARD,
                17.0,
                WHITE,
            );
        }
        if w.ended_at.is_some() && !w.stay && mode != Mode::Short {
            self.up_next_card(ui, rect, now, mode);
        } else if mode != Mode::Mini {
            self.skip_note(ui, rect, now);
        }

        let inside = ui
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| rect.contains(p) && ui.clip_rect().contains(p));
        let show = self.opts.show_controls
            || s.paused
            || self.screen.menu.is_some()
            || self.screen.drag.is_some()
            || (inside && now - self.screen.moved < 2.5);
        if inside && now - self.screen.moved < 2.6 {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        if mode == Mode::Full && !show && inside {
            ctx.set_cursor_icon(CursorIcon::None);
        }
        // Like YouTube, subtitles move up while the controls are showing, so they never overlap.
        let margin = if show && !matches!(mode, Mode::Mini | Mode::Short) && rect.height() > 0.0 {
            22 + ((if mode == Mode::Full { 88.0 } else { 70.0 }) / rect.height() * 720.0) as i32
        } else {
            22
        };
        if margin != self.screen.sub_margin {
            if let Some(e) = &self.engine {
                e.set_sub_margin(margin);
                self.screen.sub_margin = margin;
            }
        }
        let a = ctx.animate_bool(ui.scope_id().with("controls"), show);
        let mut c = ui.new_child(UiBuilder::new().max_rect(rect).id_salt("controls-ui"));
        c.set_clip_rect(rect.intersect(ui.clip_rect()));
        c.multiply_opacity(a);
        if mode == Mode::Mini {
            self.mini_controls(&mut c, rect, &s, a);
        } else if a > 0.01 {
            self.controls(&mut c, rect, &s, mode);
        }
    }

    fn player_problem(&mut self, ui: &mut Ui, rect: Rect, problem: &str) {
        let c = rect.center();
        icon(
            ui.painter(),
            c - vec2(0.0, 60.0),
            ICON_ERROR.outlined(),
            48.0,
            WHITE,
        );
        let g = galley(
            ui.painter(),
            problem,
            &spec(regular(16.0), WHITE, rect.width() * 0.8, 4, 24.0),
        );
        let size = g.size();
        ui.painter()
            .galley(pos2(c.x - size.x / 2.0, c.y - 24.0), g, WHITE);
        let dark = Pal::new(true);
        let bw = pill_width(ui, false, "Try again");
        let y = c.y - 8.0 + size.y;
        let mut x = c.x - bw / 2.0;
        if self.watch.as_ref().is_some_and(Watch::asks) {
            let get = pill_width(ui, false, FROM_YOUTUBE);
            x -= (get + 12.0) / 2.0;
            if pill(
                ui,
                pos2(x + bw + 12.0, y),
                None,
                FROM_YOUTUBE,
                Tone::Soft,
                &dark,
            )
            .clicked()
            {
                let ctx = ui.ctx().clone();
                return self.agree_to_youtube(&ctx);
            }
        }
        if pill(ui, pos2(x, y), None, "Try again", Tone::Strong, &dark).clicked() {
            if let Some(w) = &self.watch {
                let ctx = ui.ctx().clone();
                let (v, q, t) = (w.video.clone(), w.queue.clone(), w.queue_title.clone());
                let at = w.start;
                self.open_video(&ctx, v, q, t, Some(at));
            }
        }
    }

    fn up_next_card(&mut self, ui: &mut Ui, rect: Rect, now: f64, mode: Mode) {
        let auto = self.store.data.settings.autoplay
            || self.watch.as_ref().is_some_and(|w| !w.queue.is_empty());
        if !auto || mode == Mode::Mini {
            return;
        }
        let Some(next) = self.up_next() else { return };
        let began = self.watch.as_ref().and_then(|w| w.ended_at).unwrap_or(now);
        let corners = round(if mode == Mode::Full { 0.0 } else { 12.0 });
        ui.painter()
            .rect_filled(rect, corners, Color32::from_black_alpha(200));
        let left = (UP_NEXT_SECONDS - (now - began)).ceil().max(0.0);
        let c = rect.center();
        ui.painter().text(
            c - vec2(0.0, 116.0),
            Align2::CENTER_CENTER,
            format!("Up next in {left:.0}"),
            regular(16.0),
            Color32::from_gray(200),
        );
        let pic = Rect::from_center_size(c - vec2(0.0, 32.0), vec2(214.0, 120.0));
        thumb(ui, &mut cx!(self), pic, &next, 8.0);
        let g = galley(
            ui.painter(),
            &next.title,
            &spec(medium(16.0), WHITE, rect.width() * 0.7, 1, 22.0),
        );
        ui.painter()
            .galley(pos2(c.x - g.size().x / 2.0, c.y + 40.0), g, WHITE);
        let dark = Pal::new(true);
        let (a, b) = (
            pill_width(ui, false, "Cancel"),
            pill_width(ui, false, "Play now"),
        );
        let x = c.x - (a + b + 12.0) / 2.0;
        if pill(ui, pos2(x, c.y + 76.0), None, "Cancel", Tone::Soft, &dark).clicked() {
            if let Some(w) = &mut self.watch {
                w.stay = true;
            }
        }
        if pill(
            ui,
            pos2(x + a + 12.0, c.y + 76.0),
            None,
            "Play now",
            Tone::Strong,
            &dark,
        )
        .clicked()
        {
            self.play_from_queue(next);
        }
    }

    fn mini_controls(&mut self, ui: &mut Ui, rect: Rect, s: &Status, a: f32) {
        let done = if let Some((lo, hi, pos)) = self.live_span(s) {
            ((pos - lo) / (hi - lo)) as f32
        } else if s.dur > 0.0 {
            (s.pos / s.dur) as f32
        } else {
            0.0
        };
        if a > 0.01 {
            ui.painter()
                .rect_filled(rect, round(12.0), Color32::from_black_alpha(120));
            let c = rect.center();
            let ic = if s.ended {
                ICON_REPLAY
            } else if s.paused {
                ICON_PLAY_ARROW
            } else {
                ICON_PAUSE
            };
            for (dx, ic, what) in [
                (-64.0, ICON_SKIP_PREVIOUS, 0),
                (0.0, ic, 1),
                (64.0, ICON_SKIP_NEXT, 2),
            ] {
                let at = c + vec2(dx, 0.0);
                let r = hit(
                    ui,
                    Rect::from_center_size(at, Vec2::splat(48.0)),
                    ("mini", what),
                );
                icon(
                    ui.painter(),
                    at,
                    ic,
                    if what == 1 { 40.0 } else { 28.0 },
                    WHITE,
                );
                if r.clicked() {
                    match what {
                        0 => self.play_previous(),
                        1 => self.toggle_pause(),
                        _ => self.play_next(),
                    }
                }
            }
            let x = pos2(rect.right() - 24.0, rect.top() + 24.0);
            if hit(ui, Rect::from_center_size(x, Vec2::splat(40.0)), "mini-x").clicked() {
                if self.popout.is_some() {
                    self.acts.push(Act::PopOut);
                }
                self.close_video();
            }
            icon(ui.painter(), x, ICON_CLOSE, 24.0, WHITE);
            let e = pos2(rect.left() + 24.0, rect.top() + 24.0);
            if hit(
                ui,
                Rect::from_center_size(e, Vec2::splat(40.0)),
                "mini-open",
            )
            .clicked()
            {
                if self.popout.is_some() {
                    self.acts.push(Act::PopOut);
                } else if let Some(w) = &self.watch {
                    self.acts.push(Act::Go(Route::Watch(w.video.id.clone())));
                }
            }
            icon(ui.painter(), e, ICON_OPEN_IN_FULL, 20.0, WHITE);
        }
        // The thin progress line shows even while the buttons are hidden.
        let mut p = ui.painter().clone();
        p.set_opacity(1.0);
        let line = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), rect.right_bottom());
        p.rect_filled(line, 0, Color32::from_white_alpha(60));
        let mut part = line;
        part.set_width(line.width() * done);
        p.rect_filled(part, 0, self.pal.red);
    }

    fn controls(&mut self, ui: &mut Ui, rect: Rect, s: &Status, mode: Mode) {
        let ctx = ui.ctx().clone();
        let short = mode == Mode::Short;
        let big = mode == Mode::Full;
        // Shade at the bottom so white buttons read on bright pictures.
        let shade = Rect::from_min_max(
            pos2(rect.left(), rect.bottom() - 120.0),
            rect.right_bottom(),
        );
        self.no_swipe_rects.push(shade);
        let mut mesh = egui::Mesh::default();
        let (top, low) = (Color32::TRANSPARENT, Color32::from_black_alpha(150));
        let a = ui.painter().opacity();
        let low = low.gamma_multiply(a);
        for (p, c) in [
            (shade.left_top(), top),
            (shade.right_top(), top),
            (shade.right_bottom() - vec2(0.0, 12.0), low),
            (shade.left_bottom() - vec2(0.0, 12.0), low),
        ] {
            mesh.colored_vertex(p, c);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(egui::Shape::mesh(mesh));
        let foot = if matches!(mode, Mode::Page | Mode::Short) {
            12
        } else {
            0
        };
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(rect.left(), rect.bottom() - 12.0), rect.right_bottom()),
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: foot,
                se: foot,
            },
            Color32::from_black_alpha(150),
        );

        let pad = if big { 24.0 } else { 12.0 };
        let bar_y = rect.bottom() - if big { 72.0 } else { 58.0 };
        if s.dur > 0.0 {
            let bar = Rect::from_min_max(
                pos2(rect.left() + pad, bar_y - 2.0),
                pos2(rect.right() - pad, bar_y + 1.0),
            );
            self.seek_bar(ui, rect, bar, s);
        }

        // The time, or how far behind a livestream is; the short way for when there is no room.
        let live = self.watch.as_ref().is_some_and(|w| w.video.live);
        let is_behind = live && self.watch.as_ref().is_some_and(|w| !w.live.following);
        let times = if !live {
            let now = clock(s.pos);
            [format!("{now} / {}", clock(s.dur)), now]
        } else if is_behind {
            let w = self.watch.as_ref();
            let behind = w.map_or(0.0, |w| w.live.behind(self.clock(), s.pos));
            [format!("Live  -{}", clock(behind)), "Live".into()]
        } else {
            ["Live".into(), "Live".into()]
        };
        let around = if live { 38.0 } else { 24.0 };
        let look = spec(medium(13.0), WHITE, 200.0, 1, 20.0);
        let times = times.map(|t| galley(ui.painter(), &t, &look));
        // As wide as it gets, so that no button comes or goes while the video plays.
        let most = |t: &str| galley(ui.painter(), t, &look).size().x + around;
        let end = clock(s.dur.max(s.pos));
        let [whole, brief] = if live {
            [0, 1].map(|i: usize| times[i].size().x + around)
        } else {
            [most(&format!("{end} / {}", clock(s.dur))), most(&end)]
        };

        let is_local = self.watch.as_ref().is_some_and(|w| w.is_local);
        let has_cc = !is_local
            || self
                .watch
                .as_ref()
                .and_then(|w| w.details.ready())
                .is_some_and(|d| !d.captions.is_empty());
        let fits = Bar {
            previous: !short && self.watch.as_ref().is_some_and(|w| w.queue_at > 0),
            next: !short,
            volume: true,
            whole_time: true,
            time: true,
            group: !short,
            autoplay: !short,
            shot: !short,
            cc: !short && has_cc,
            mini: !short && !big,
            theater: !short && !big,
            full: !short,
        }
        .fit(rect.width() - 2.0 * pad, whole, brief);
        let mid = rect.bottom() - if big { 38.0 } else { 28.0 };
        // Where the left half has to end.
        let limit = rect.right() - pad - if short { 0.0 } else { fits.group_wide() + 8.0 };
        let mut x = rect.left() + pad;
        let round_button = |ui: &mut Ui, x: f32, ic, tip: &str| {
            let at = pos2(x + 20.0, mid);
            let area = Rect::from_center_size(at, Vec2::splat(40.0));
            // Not by its name: "Pause" turns into "Play" when it is pressed, and stays chosen.
            let r = hit(ui, area, ("ctl", (x - rect.left()) as i32));
            glass(ui, area, r.hovered());
            icon(ui.painter(), at, ic, 26.0, WHITE);
            r.on_hover_text(tip)
        };

        let (ic, tip) = if s.ended {
            (ICON_REPLAY, "Replay")
        } else if s.paused {
            (ICON_PLAY_ARROW, "Play (k)")
        } else {
            (ICON_PAUSE, "Pause (k)")
        };
        if round_button(ui, x, ic, tip).clicked() {
            self.toggle_pause();
        }
        x += 48.0;
        if fits.previous {
            if round_button(ui, x, ICON_SKIP_PREVIOUS, "Previous").clicked() {
                self.play_previous();
            }
            x += 48.0;
        }
        if fits.next {
            if round_button(ui, x, ICON_SKIP_NEXT, "Next (Shift+N)").clicked() {
                self.play_next();
            }
            x += 48.0;
        }

        // Volume: a button that grows a slider when pointed at.
        if fits.volume {
            let (volume, muted, max_vol) = {
                let st = &self.store.data.settings;
                (st.volume, st.muted, st.max_volume())
            };
            let vid = ui.scope_id().with("volume");
            let was: f32 = ctx.animate_bool(vid, ctx.data(|d| d.get_temp(vid)).unwrap_or(false));
            // Open, it may take the place of the time.
            let grown = (limit - x - 40.0).clamp(20.0, 76.0);
            let area = Rect::from_min_size(pos2(x, mid - 20.0), vec2(40.0 + grown * was, 40.0));
            let over = ui.rect_contains_pointer(area);
            let slide = Rect::from_min_size(
                pos2(x + 40.0, mid - 20.0),
                vec2(((grown - 12.0) * was).max(1.0), 40.0),
            );
            let dragging = if was > 0.5 {
                let r = ui.interact(slide, vid.with("slide"), Sense::click_and_drag());
                if let Some(p) = r
                    .interact_pointer_pos()
                    .filter(|_| r.is_pointer_button_down_on())
                {
                    let v = ((p.x - slide.left()) / slide.width()).clamp(0.0, 1.0) * max_vol;
                    self.set_volume(v, v == 0.0);
                }
                r.dragged()
            } else {
                false
            };
            ctx.data_mut(|d| d.insert_temp(vid, over || dragging));
            glass(ui, area, over);
            let vic = if muted || volume == 0.0 {
                ICON_VOLUME_OFF
            } else if volume < 0.5 {
                ICON_VOLUME_DOWN
            } else {
                ICON_VOLUME_UP
            };
            let vat = Rect::from_min_size(area.min, Vec2::splat(40.0));
            if hit(ui, vat, "mute").on_hover_text("Mute (m)").clicked() {
                self.set_volume(volume, !muted);
            }
            icon(ui.painter(), vat.center(), vic, 24.0, WHITE);
            if was > 0.05 {
                let level = if muted {
                    0.0
                } else {
                    (volume / max_vol).clamp(0.0, 1.0)
                };
                let (l, r) = (slide.left(), slide.left() + (grown - 16.0) * was);
                let kx = egui::lerp(l..=r, level);
                ui.painter().line_segment(
                    [pos2(l, mid), pos2(r, mid)],
                    Stroke::new(3.0, Color32::from_white_alpha(80)),
                );
                ui.painter()
                    .line_segment([pos2(l, mid), pos2(kx, mid)], Stroke::new(3.0, WHITE));
                ui.painter().circle_filled(pos2(kx, mid), 6.0 * was, WHITE);
            }
            x += area.width() + 8.0;
        }

        // Time, and the chapter being played.
        let time = [(fits.whole_time, whole), (true, brief)]
            .into_iter()
            .zip(times)
            .find(|((may, wide), _)| fits.time && *may && x + wide <= limit + 0.5);
        if let Some((_, g)) = time {
            let tw = g.size().x + around;
            let trect = Rect::from_min_size(pos2(x, mid - 20.0), vec2(tw, 40.0));
            if live {
                let tip = if is_behind {
                    "Jump to live"
                } else {
                    "You're watching live"
                };
                let resp = hit(ui, trect, "live-pill").on_hover_text(tip);
                glass(ui, trect, resp.hovered());
                let dot_color = if is_behind {
                    Color32::from_gray(160)
                } else {
                    Color32::from_rgb(0xff, 0x22, 0x22)
                };
                ui.painter()
                    .circle_filled(pos2(x + 16.0, mid), 4.5, dot_color);
                if resp.clicked() {
                    self.jump_to_live();
                }
            } else {
                glass(ui, trect, false);
            }
            let left = if live { 26.0 } else { 12.0 };
            ui.painter()
                .galley(pos2(x + left, mid - g.size().y / 2.0), g, WHITE);
            x += tw + 8.0;
        }

        if short {
            return;
        }

        // The group on the right.
        let cc_on = self
            .watch
            .as_ref()
            .is_some_and(|w| w.caption.is_some() || w.sub_wanted);
        let mut group: Vec<(&str, MaterialIcon, &str)> = Vec::new();
        if fits.shot {
            group.push(("shot", ICON_PHOTO_CAMERA.outlined(), "Save screenshot (s)"));
        }
        if fits.cc {
            group.push(("cc", ICON_CLOSED_CAPTION, "Subtitles/captions (c)"));
        }
        group.push(("gear", ICON_SETTINGS, "Settings"));
        if fits.mini {
            group.push((
                "mini",
                ICON_PICTURE_IN_PICTURE_ALT.outlined(),
                "Miniplayer (i)",
            ));
        }
        if fits.theater {
            let (ic, tip) = if mode == Mode::Theater {
                (ICON_CROP_7_5.outlined(), "Default view (t)")
            } else {
                (ICON_CROP_16_9.outlined(), "Theater mode (t)")
            };
            group.push(("theater", ic, tip));
        }
        if fits.full {
            group.push((
                "full",
                if big {
                    ICON_FULLSCREEN_EXIT
                } else {
                    ICON_FULLSCREEN
                },
                "Full screen (f)",
            ));
        }
        let gw = fits.group_wide();
        let grect = Rect::from_min_max(
            pos2(rect.right() - pad - gw, mid - 20.0),
            pos2(rect.right() - pad, mid + 20.0),
        );
        glass(ui, grect, false);

        if let Some(ch) = self.chapter_at(s.pos) {
            let room = grect.left() - x - 12.0;
            if room > 80.0 {
                let g = galley(
                    ui.painter(),
                    &ch,
                    &spec(medium(13.0), WHITE, room - 24.0, 1, 20.0),
                );
                let r = Rect::from_min_size(pos2(x, mid - 20.0), vec2(g.size().x + 24.0, 40.0));
                glass(ui, r, false);
                ui.painter()
                    .galley(pos2(x + 12.0, mid - g.size().y / 2.0), g, WHITE);
            }
        }

        // Autoplay switch.
        if fits.autoplay {
            let auto = self.store.data.settings.autoplay;
            let sw = Rect::from_center_size(pos2(grect.left() + 32.0, mid), vec2(36.0, 20.0));
            let r = hit(ui, sw.expand(4.0), "autoplay").on_hover_text(if auto {
                "Autoplay is on"
            } else {
                "Autoplay is off"
            });
            let t = ctx.animate_bool(ui.scope_id().with("auto-t"), auto);
            ui.painter().rect_filled(
                Rect::from_center_size(sw.center(), vec2(34.0, 14.0)),
                round(7.0),
                Color32::from_white_alpha(90),
            );
            let kx = egui::lerp((sw.left() + 10.0)..=(sw.right() - 10.0), t);
            ui.painter()
                .circle_filled(pos2(kx, mid), 10.0, mix(Color32::from_gray(150), WHITE, t));
            icon(
                ui.painter(),
                pos2(kx, mid),
                if auto { ICON_PLAY_ARROW } else { ICON_PAUSE },
                14.0,
                Color32::from_gray(20),
            );
            if r.clicked() {
                self.store.data.settings.autoplay = !auto;
                self.store.touch();
            }
        }

        let mut gx = grect.left() + fits.autoplay_wide() + 21.0;
        for (what, ic, tip) in group {
            let at = pos2(gx, mid);
            let area = Rect::from_center_size(at, vec2(42.0, 40.0));
            let r = hit(ui, area, ("grp", what)).on_hover_text(tip);
            {
                let t = motion::hover(ui, r.id, r.hovered());
                ui.painter().rect_filled(
                    area.shrink(3.0),
                    round(17.0),
                    Color32::from_white_alpha(35).gamma_multiply(t),
                );
            }
            icon(ui.painter(), at, ic, 24.0, WHITE);
            if what == "cc" && cc_on {
                ui.painter().line_segment(
                    [at + vec2(-9.0, 13.0), at + vec2(9.0, 13.0)],
                    Stroke::new(3.0, self.pal.red),
                );
            }
            if r.clicked() {
                match what {
                    "shot" => self.take_video_screenshot(&ctx),
                    "cc" => self.toggle_captions(&ctx),
                    "gear" => {
                        self.screen.menu = match self.screen.menu {
                            Some(_) => None,
                            None => Some(Menu::Main),
                        }
                    }
                    "mini" => self.leave_watch(),
                    "theater" => {
                        let st = &mut self.store.data.settings;
                        st.theater = !st.theater;
                        self.store.touch();
                    }
                    _ => self.toggle_fullscreen(&ctx),
                }
            }
            gx += 42.0;
        }
        if self.screen.menu.is_some() {
            self.settings_menu(ui, rect, pos2(grect.right(), bar_y - 12.0), !fits.autoplay);
        }
    }

    fn effective_chapters(&self) -> Vec<(f64, String)> {
        let Some(w) = &self.watch else {
            return Vec::new();
        };
        if let Some(d) = w.details.ready() {
            if !d.chapters.is_empty() {
                return d.chapters.clone();
            }
        }
        if self.store.data.settings.sponsor_block {
            if let Some(segs) = w.segments.ready() {
                return community_chapters(segs);
            }
        }
        Vec::new()
    }

    fn chapter_at(&self, pos: f64) -> Option<String> {
        let chs = self.effective_chapters();
        chs.iter().rev().find(|c| c.0 <= pos).map(|c| c.1.clone())
    }

    fn seek_bar(&mut self, ui: &mut Ui, screen: Rect, bar: Rect, s: &Status) {
        let area = bar.expand2(vec2(0.0, 8.0));
        let r = ui
            .interact(area, ui.scope_id().with("seek"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        let span = self.live_span(s);
        let is_live = span.is_some();
        let (lo, hi, playing) = span.unwrap_or((0.0, s.dur, s.pos));
        let at = |x: f32| lo + ((x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64 * (hi - lo);
        if r.is_pointer_button_down_on() {
            if let Some(p) = r.interact_pointer_pos() {
                self.screen.drag = Some(at(p.x));
            }
        } else if let Some(to) = self.screen.drag.take() {
            self.seek_to(to);
        }
        let pos = self.screen.drag.unwrap_or(playing);
        let hover = r.hover_pos().map(|p| at(p.x)).or(self.screen.drag);
        let grow = ui
            .ctx()
            .animate_bool(ui.scope_id().with("seek-grow"), hover.is_some());

        let chapters = if is_live {
            Vec::new()
        } else {
            self.effective_chapters()
        };
        let x_of =
            |t: f64| bar.left() + bar.width() * ((t - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
        let mut cuts: Vec<f64> = if chapters.is_empty() {
            vec![lo]
        } else {
            chapters.iter().map(|c| c.0).collect()
        };
        cuts.push(hi);
        for seg in cuts.windows(2) {
            let inside = hover.is_some_and(|h| h >= seg[0] && h < seg[1]);
            let half = 1.5
                + grow
                    * if inside && chapters.len() > 1 {
                        2.0
                    } else {
                        1.0
                    };
            let right = x_of(seg[1]) - if seg[1] < hi { 2.0 } else { 0.0 };
            let part = |to: f64, color: Color32| {
                let x1 = x_of(to).min(right);
                if x1 > x_of(seg[0]) {
                    ui.painter().rect_filled(
                        Rect::from_min_max(
                            pos2(x_of(seg[0]), bar.center().y - half),
                            pos2(x1, bar.center().y + half),
                        ),
                        0,
                        color,
                    );
                }
            };
            part(seg[1], Color32::from_white_alpha(60));
            part(s.cached_to, Color32::from_white_alpha(80));
            if let Some(h) = hover {
                part(h, Color32::from_white_alpha(90));
            }
            part(pos, self.pal.red);
        }
        let st = &self.store.data.settings;
        let marked = self
            .watch
            .as_ref()
            .filter(|_| st.sponsor_block && !is_live)
            .and_then(|w| w.segments.ready());
        for seg in marked.into_iter().flatten() {
            match seg.action {
                Action::Skip | Action::Mute => {
                    if seg.kind.is_some_and(|k| st.sponsor_mode(k) > 0) {
                        let x0 = x_of(seg.from);
                        ui.painter().rect_filled(
                            Rect::from_min_max(
                                pos2(x0, bar.center().y - 1.5 - grow),
                                pos2(x_of(seg.to).max(x0 + 2.0), bar.center().y + 1.5 + grow),
                            ),
                            0,
                            seg.color(),
                        );
                    }
                }
                Action::Poi => {
                    let cx = x_of(seg.from);
                    ui.painter().circle_filled(
                        pos2(cx, bar.center().y),
                        4.5 + grow * 1.5,
                        seg.color(),
                    );
                }
                _ => {}
            }
        }
        // Moments with a note.
        let notes = self
            .watch
            .as_ref()
            .filter(|_| !is_live)
            .map(|w| self.store.notes_of(&downloads::online(&w.video).id))
            .unwrap_or_default();
        for n in notes.iter().filter(|n| n.at >= 0.0) {
            let c = pos2(x_of(n.at), bar.center().y);
            ui.painter()
                .circle_filled(c, 4.5 + grow, Color32::from_black_alpha(150));
            ui.painter().circle_filled(c, 3.0 + grow, WHITE);
        }
        ui.painter().circle_filled(
            pos2(x_of(pos), bar.center().y),
            6.5 * grow.max(if self.screen.drag.is_some() { 1.0 } else { 0.0 }),
            self.pal.red,
        );

        // The preview above the pointer.
        let Some(h) = hover else { return };
        let title = if is_live { None } else { self.chapter_at(h) };
        let shot = self
            .watch
            .as_ref()
            .and_then(|w| w.previews.ready())
            .and_then(|p| p.iter().find(|p| h >= p.from && h < p.to).cloned())
            .filter(|p| p.rect.iter().all(|n| n.is_finite()));
        let size = shot
            .as_ref()
            .map(|p| vec2(p.rect[2], p.rect[3]) * (176.0 / p.rect[2].max(1.0)))
            .unwrap_or(vec2(60.0, 0.0));
        let cx = preview_middle(x_of(h), size.x, screen);
        let mut y = bar.top() - 34.0;
        let line = |text: &str, y: f32, bold: bool| {
            let g = galley(
                ui.painter(),
                text,
                &spec(
                    if bold { medium(13.0) } else { medium(12.0) },
                    WHITE,
                    240.0,
                    1,
                    18.0,
                ),
            );
            let r = Rect::from_center_size(pos2(cx, y + 9.0), g.size() + vec2(12.0, 4.0));
            ui.painter()
                .rect_filled(r, round(4.0), Color32::from_black_alpha(170));
            ui.painter().galley(r.min + vec2(6.0, 2.0), g, WHITE);
        };
        let lead = self.watch.as_ref().map_or(0.0, |w| w.live.home());
        let time_label = if is_live {
            if hi - h <= lead {
                "Live".to_string()
            } else {
                format!("-{}", clock(hi - h - lead + 1.0))
            }
        } else {
            clock(h)
        };
        line(&time_label, y, false);
        if let Some(t) = title {
            y -= 24.0;
            line(&t, y, true);
        }
        // Close to a note, its words show too.
        let near = 6.0 / bar.width().max(1.0) as f64 * s.dur;
        if let Some(n) = notes
            .iter()
            .find(|n| n.at >= 0.0 && (n.at - h).abs() <= near && !n.text.is_empty())
        {
            y -= 24.0;
            line(&n.text, y, false);
        }
        if let Some(p) = shot {
            if let Some(tex) = self.img.get(&p.sheet, 4096) {
                let full = tex.resolution_vec2();
                let uv = Rect::from_min_size(
                    pos2(p.rect[0] / full.x, p.rect[1] / full.y),
                    vec2(p.rect[2] / full.x, p.rect[3] / full.y),
                );
                let pic = Rect::from_min_size(pos2(cx - size.x / 2.0, y - size.y - 8.0), size);
                ui.painter().rect_filled(pic.expand(2.0), round(9.0), WHITE);
                ui.painter().add(egui::Shape::Rect(
                    egui::epaint::RectShape::filled(pic, round(8.0), WHITE)
                        .with_texture(tex.id(), uv),
                ));
            }
        }
    }

    /// `autoplay`: its switch had no room in the bar, so it is here.
    fn settings_menu(&mut self, ui: &mut Ui, screen: Rect, corner: egui::Pos2, autoplay: bool) {
        let Some(menu) = self.screen.menu else { return };
        let ctx = ui.ctx().clone();
        ui.multiply_opacity(motion::appear(&ctx, ui.scope_id().with("gear-in"), 0.12));
        let (captions, qualities, audio_tracks) = self
            .watch
            .as_ref()
            .and_then(|w| w.details.ready())
            .map(|d| {
                (
                    d.captions.clone(),
                    d.qualities.clone(),
                    d.audio_tracks.clone(),
                )
            })
            .unwrap_or_default();
        let current = self.watch.as_ref().and_then(|w| w.current.clone());
        let audio_idx = self.watch.as_ref().and_then(|w| w.audio_track);
        let caption = self.watch.as_ref().and_then(|w| w.caption);
        let speed = self.store.data.settings.speed;
        let audio_only = self.store.data.settings.audio_only;
        let speed_name = |s: f32| {
            if (s - 1.0).abs() < 0.005 {
                "Normal".to_string()
            } else {
                format!("{s:.2}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_string()
                    + "x"
            }
        };
        let is_local = self.watch.as_ref().is_some_and(|w| w.is_local);
        let sub_loading = self.watch.as_ref().is_some_and(|w| w.sub_job.is_some());
        let sub_wanted = self.watch.as_ref().is_some_and(|w| w.sub_wanted);
        let sub_active = self.watch.as_ref().and_then(|w| w.sub_active.clone());
        let pref_lang = crate::subtitles::clean_lang(&self.store.data.settings.caption_lang);
        let show_pref = !is_local
            && !captions
                .iter()
                .any(|c| crate::subtitles::clean_lang(&c.lang) == pref_lang);
        let has_cc_menu = !is_local || !captions.is_empty();
        let rows = match menu {
            Menu::Main => {
                6 + usize::from(has_cc_menu)
                    + usize::from(audio_tracks.len() > 1)
                    + usize::from(autoplay)
            }
            Menu::Sleep => SLEEP_MINUTES.len() + 3,
            Menu::Speed => SPEEDS.len() + 1,
            Menu::Quality => qualities.len() + 1,
            Menu::Audio => audio_tracks.len() + 1,
            Menu::Captions => captions.len() + usize::from(show_pref) + 4,
        };
        let width = 270.0f32.min(screen.width() - 24.0);
        let height = (rows as f32 * 40.0 + 16.0).min(corner.y - screen.top() - 12.0);
        let area = Rect::from_min_size(
            pos2(corner.x - width, corner.y - height),
            vec2(width, height),
        );
        // Swallow presses that land between rows.
        ui.interact(area, ui.scope_id().with("menu-back"), Sense::click());
        ui.painter()
            .rect_filled(area, round(12.0), Color32::from_black_alpha(215));
        let mut m = ui.new_child(
            UiBuilder::new()
                .max_rect(area.shrink2(vec2(0.0, 8.0)))
                .id_salt("menu-ui"),
        );
        m.shrink_clip_rect(area);

        let row = |ui: &mut Ui, ic: Option<MaterialIcon>, label: &str, value: &str| -> bool {
            let (r, resp) = ui.allocate_exact_size(vec2(width, 40.0), Sense::click());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            {
                let t = motion::hover(ui, resp.id, resp.hovered());
                ui.painter().rect_filled(
                    r.shrink2(vec2(6.0, 0.0)),
                    round(8.0),
                    Color32::from_white_alpha(28).gamma_multiply(t),
                );
            }
            let p = ui.painter();
            if let Some(ic) = ic {
                icon(p, pos2(r.left() + 26.0, r.center().y), ic, 22.0, WHITE);
            }
            text(
                p,
                pos2(r.left() + 50.0, r.center().y - 10.0),
                label,
                spec(medium(13.0), WHITE, width - 60.0, 1, 20.0),
            );
            if !value.is_empty() {
                let g = galley(
                    p,
                    value,
                    &spec(regular(13.0), Color32::from_gray(210), 120.0, 1, 20.0),
                );
                p.galley(
                    pos2(r.right() - 36.0 - g.size().x, r.center().y - 10.0),
                    g,
                    WHITE,
                );
                icon(
                    p,
                    pos2(r.right() - 20.0, r.center().y),
                    ICON_CHEVRON_RIGHT,
                    20.0,
                    WHITE,
                );
            }
            resp.clicked()
        };
        let tick = |on: bool| on.then_some(ICON_CHECK);
        let mut next = Some(menu);
        let clock_now = self.clock();
        let sleep = self.sleep;
        let sleep_value = match sleep {
            None => "Off".to_string(),
            Some(Sleep::EndOfVideo) => "End of video".to_string(),
            Some(Sleep::At(t)) => minutes_label(((t - clock_now) / 60.0).ceil().max(1.0) as u32),
        };
        let popped = self.popout.is_some();
        egui::ScrollArea::vertical()
            .id_salt("menu-scroll")
            .auto_shrink(false)
            .show(&mut m, |ui| match menu {
                Menu::Main => {
                    if has_cc_menu {
                        let v = if sub_loading {
                            "Loading…".into()
                        } else if sub_wanted || caption.is_some() {
                            caption
                                .and_then(|i| captions.get(i))
                                .map(|c| c.label.clone())
                                .or_else(|| sub_active.as_ref().map(|s| s.label.clone()))
                                .unwrap_or_else(|| pref_lang.to_uppercase())
                        } else {
                            "Off".into()
                        };
                        if row(ui, Some(ICON_CLOSED_CAPTION.outlined()), "Subtitles/CC", &v) {
                            next = Some(Menu::Captions);
                        }
                    }
                    if row(
                        ui,
                        Some(ICON_SPEED.outlined()),
                        "Playback speed",
                        &speed_name(speed),
                    ) {
                        next = Some(Menu::Speed);
                    }
                    let v = current
                        .as_ref()
                        .map(|q| q.label.clone())
                        .unwrap_or("Auto".into());
                    if row(ui, Some(ICON_TUNE.outlined()), "Quality", &v) {
                        next = Some(Menu::Quality);
                    }
                    if audio_tracks.len() > 1 {
                        let av = audio_idx
                            .and_then(|i| audio_tracks.get(i))
                            .map(|t| t.label.clone())
                            .unwrap_or_else(|| "Original".into());
                        if row(ui, Some(ICON_AUDIOTRACK), "Audio track", &av) {
                            next = Some(Menu::Audio);
                        }
                    }
                    if row(
                        ui,
                        Some(ICON_HEADPHONES),
                        if audio_only {
                            "Audio-only: on"
                        } else {
                            "Audio-only: off"
                        },
                        "",
                    ) {
                        self.toggle_audio_only(&ctx);
                        next = None;
                    }
                    if autoplay {
                        let on = &mut self.store.data.settings.autoplay;
                        let label = if *on { "Autoplay: on" } else { "Autoplay: off" };
                        if row(ui, Some(ICON_PLAY_ARROW), label, "") {
                            *on = !*on;
                            self.store.touch();
                        }
                    }
                    if row(
                        ui,
                        Some(ICON_REPEAT),
                        if self.screen.looping {
                            "Loop: on"
                        } else {
                            "Loop: off"
                        },
                        "",
                    ) {
                        self.screen.looping = !self.screen.looping;
                        if let Some(e) = &self.engine {
                            e.set_loop(self.screen.looping);
                        }
                    }
                    if row(
                        ui,
                        Some(ICON_BEDTIME.outlined()),
                        "Sleep timer",
                        &sleep_value,
                    ) {
                        next = Some(Menu::Sleep);
                    }
                    if row(
                        ui,
                        Some(ICON_PICTURE_IN_PICTURE_ALT),
                        if popped {
                            "Back to the full window"
                        } else {
                            "Small window on top"
                        },
                        "",
                    ) {
                        self.acts.push(Act::PopOut);
                        next = None;
                    }
                }
                Menu::Sleep => {
                    if row(ui, Some(ICON_CHEVRON_LEFT), "Sleep timer", "") {
                        next = Some(Menu::Main);
                    }
                    if row(ui, tick(sleep.is_none()), "Off", "") {
                        if sleep.is_some() {
                            self.toast("Sleep timer off");
                        }
                        self.sleep = None;
                        next = None;
                    }
                    for m in SLEEP_MINUTES {
                        if row(ui, None, &minutes_label(m), "") {
                            self.sleep = Some(Sleep::At(clock_now + m as f64 * 60.0));
                            self.toast(&format!("Pausing in {}", minutes_label(m)));
                            next = None;
                        }
                    }
                    if row(
                        ui,
                        tick(sleep == Some(Sleep::EndOfVideo)),
                        "End of video",
                        "",
                    ) {
                        self.sleep = Some(Sleep::EndOfVideo);
                        self.toast("Stopping when this video ends");
                        next = None;
                    }
                }
                Menu::Audio => {
                    if row(ui, Some(ICON_CHEVRON_LEFT), "Audio track", "") {
                        next = Some(Menu::Main);
                    }
                    for (i, t) in audio_tracks.iter().enumerate() {
                        let on = audio_idx == Some(i);
                        if row(ui, tick(on), &t.display_label(), "") {
                            if !on {
                                self.choose_audio_track(&ctx, i);
                            }
                            next = None;
                        }
                    }
                }
                Menu::Speed => {
                    if row(ui, Some(ICON_CHEVRON_LEFT), "Playback speed", "") {
                        next = Some(Menu::Main);
                    }
                    for s in SPEEDS {
                        if row(ui, tick((s - speed).abs() < 0.01), &speed_name(s), "") {
                            self.set_speed(s);
                            next = None;
                        }
                    }
                }
                Menu::Quality => {
                    if row(ui, Some(ICON_CHEVRON_LEFT), "Quality", "") {
                        next = Some(Menu::Main);
                    }
                    for q in &qualities {
                        let on = current.as_ref().is_some_and(|c| c.label == q.label);
                        if row(ui, tick(on), &q.label, "") {
                            if !on {
                                self.choose_quality(&ctx, q.clone());
                            }
                            next = None;
                        }
                    }
                }
                Menu::Captions => {
                    if row(ui, Some(ICON_CHEVRON_LEFT), "Subtitles/CC", "") {
                        next = Some(Menu::Main);
                    }
                    if row(ui, tick(caption.is_none() && !sub_wanted), "Off", "") {
                        self.choose_caption(&ctx, None);
                        next = None;
                    }
                    for (i, c) in captions.iter().enumerate() {
                        let on = caption == Some(i)
                            || (sub_wanted
                                && sub_active.as_ref().is_some_and(|s| {
                                    s.lang == crate::subtitles::clean_lang(&c.lang)
                                }));
                        if row(ui, tick(on), &c.label, "") {
                            self.choose_caption(&ctx, Some(i));
                            next = None;
                        }
                    }
                    if show_pref {
                        let on =
                            sub_wanted && sub_active.as_ref().is_some_and(|s| s.lang == pref_lang);
                        if row(ui, tick(on), &pref_lang.to_uppercase(), "") {
                            self.store.data.settings.captions = true;
                            self.store.touch();
                            self.request_subtitles(&ctx, &pref_lang);
                            next = None;
                        }
                    }
                    if row(
                        ui,
                        Some(ICON_SUBTITLES.outlined()),
                        "Save subtitles (.srt)",
                        "",
                    ) {
                        self.acts.push(Act::SaveSubtitles);
                        next = None;
                    }
                    if row(ui, Some(ICON_FORMAT_SIZE), "Subtitle style", "") {
                        self.settings_tab = 2;
                        self.acts.push(Act::Go(Route::Settings));
                        next = None;
                    }
                }
            });
        self.screen.menu = next;
    }

    // ------------------------------------------------------------ the page

    pub fn watch_page(&mut self, ui: &mut Ui) {
        let view = ui.max_rect();
        let theater = self.store.data.settings.theater;
        let has_aside = !self.store.data.settings.hide_related
            || self.watch.as_ref().is_some_and(|w| {
                w.queue.len() >= 2
                    || (w.video.live
                        && !self.store.data.settings.hide_chat
                        && w.chat.as_ref().is_some_and(|c| c.is_visible()))
            });
        let wide = view.width() >= 1000.0 && has_aside;
        let key = self
            .watch
            .as_ref()
            .map(|w| w.video.id.clone())
            .unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt(("watch", key))
            .auto_shrink(false)
            .show(ui, |ui| {
                self.nudge_page(ui, view.height());
                crate::focus::follow(ui);
                ui.set_width(view.width());
                let left = ui.min_rect().left();
                let mut y = ui.cursor().top();
                if theater {
                    let h = (view.width() * 9.0 / 16.0)
                        .min(view.height() - 113.0)
                        .max(240.0);
                    let r = Rect::from_min_size(pos2(left, y), vec2(view.width(), h));
                    self.player(ui, r, Mode::Theater);
                    y = r.bottom();
                }
                let pad = 24.0;
                let side = if wide { 402.0 } else { 0.0 };
                let max_h = view.height() - 160.0;
                let mut main_w = view.width() - pad * 2.0 - if wide { side + pad } else { 0.0 };
                if !theater {
                    main_w = main_w.min((max_h.max(270.0)) * 16.0 / 9.0);
                }
                let total = main_w + if wide { side + pad } else { 0.0 };
                let x0 = left + ((view.width() - total) / 2.0).max(pad);
                y += pad;
                let top = y;
                if !theater {
                    let r = Rect::from_min_size(pos2(x0, y), vec2(main_w, main_w * 9.0 / 16.0));
                    self.player(ui, r, Mode::Page);
                    y = r.bottom() + 12.0;
                }
                let mut main = ui.new_child(
                    UiBuilder::new()
                        .id_salt("main")
                        .max_rect(Rect::from_min_size(
                            pos2(x0, y),
                            vec2(main_w, f32::INFINITY),
                        ))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                self.about(&mut main);
                self.notes_panel(&mut main);
                if !wide {
                    main.add_space(24.0);
                    self.beside(&mut main);
                }
                self.comments(&mut main);
                let mut bottom = main.min_rect().bottom();
                if wide {
                    let mut aside = ui.new_child(
                        UiBuilder::new()
                            .id_salt("aside")
                            .max_rect(Rect::from_min_size(
                                pos2(x0 + main_w + pad, top),
                                vec2(side, f32::INFINITY),
                            ))
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    self.beside(&mut aside);
                    bottom = bottom.max(aside.min_rect().bottom());
                }
                let r = ui.min_rect();
                ui.allocate_rect(
                    Rect::from_min_max(r.min, pos2(r.right(), bottom + 40.0)),
                    Sense::hover(),
                );
            });
    }

    fn about(&mut self, ui: &mut Ui) {
        let chapters = self.effective_chapters();
        let full_badges = self
            .watch
            .as_ref()
            .filter(|_| self.store.data.settings.sponsor_block)
            .and_then(|w| w.segments.ready())
            .map(|s| full_labels(s))
            .unwrap_or_default();
        let Some(w) = &mut self.watch else { return };
        let cx = &mut cx!(self);
        let pal = cx.pal;
        let width = ui.available_width();
        let v = w.video.clone();
        let d = w.details.ready();

        // Full-video SponsorBlock labels banner if present.
        if !full_badges.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
            let mut bx = r.left();
            for (label, color) in &full_badges {
                let text_str = format!("SponsorBlock: {label} (full video)");
                let g = galley(
                    ui.painter(),
                    &text_str,
                    &spec(medium(12.0), pal.text, width - 24.0, 1, 18.0),
                );
                let br = Rect::from_min_size(pos2(bx, r.top() + 2.0), g.size() + vec2(26.0, 6.0));
                ui.painter().rect_filled(br, round(12.0), pal.fill);
                ui.painter()
                    .circle_filled(pos2(br.left() + 11.0, br.center().y), 4.0, *color);
                ui.painter()
                    .galley(pos2(br.left() + 20.0, br.top() + 3.0), g, pal.text);
                bx = br.right() + 8.0;
            }
        }

        // Apply DeArrow title on Watch page unless the user toggled "Show original".
        let dearrow_title =
            if cx.store.data.settings.dearrow && cx.store.data.settings.dearrow_titles {
                let tc = cx.store.data.settings.dearrow_title_case;
                let server = cx.store.data.settings.dearrow_server.clone();
                cx.dearrow
                    .get(ui.ctx(), cx.api, &server, &v.id)
                    .and_then(|b| b.display_title(tc))
            } else {
                None
            };
        let shown_title = if !w.show_original_branding {
            dearrow_title.clone().unwrap_or_else(|| v.title.clone())
        } else {
            v.title.clone()
        };
        let title = if shown_title.is_empty() {
            " "
        } else {
            &shown_title
        };
        let g = galley(
            ui.painter(),
            title,
            &spec(bold(20.0), pal.text, width, 2, 28.0),
        );
        let (r, _) = ui.allocate_exact_size(vec2(width, g.size().y.max(28.0)), Sense::hover());
        ui.painter().galley(r.min, g, pal.text);
        if dearrow_title.is_some() {
            let (dr, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
            let label = if w.show_original_branding {
                "Showing original title · Use DeArrow"
            } else {
                "DeArrow title · Show original"
            };
            let dg = galley(
                ui.painter(),
                label,
                &spec(medium(12.0), pal.link, width, 1, 18.0),
            );
            let hr = Rect::from_min_size(dr.min + vec2(0.0, 4.0), dg.size());
            ui.painter().galley(hr.min, dg, pal.link);
            if hit(ui, hr.expand(4.0), "dearrow-toggle").clicked() {
                w.show_original_branding = !w.show_original_branding;
            }
        }
        ui.add_space(12.0);

        // Channel on the left, buttons on the right; two lines when narrow.
        let likes = d.map(|d| d.likes).unwrap_or(0);
        let like_label = if likes > 0 && !cx.store.data.settings.hide_likes {
            short(likes)
        } else {
            "Like".into()
        };
        let like_w = pill_width(ui, true, &like_label);
        let share_w = pill_width(ui, true, "Share");
        let save_w = pill_width(ui, true, "Save");
        let file = downloads::local_path(&v.id).map(|p| p.to_path_buf());
        // Playlists and links are about the video itself, also when this is the file of it.
        let own = downloads::online(&v);
        let copy = if file.is_some() {
            None
        } else {
            cx.dl.library.find(&v.id)
        };
        let job = cx.dl.job_for(&v.id);
        let dl_label: String = match &job {
            Some(j) => match (j.state, j.part()) {
                (downloads::State::Failed, _) => "Download failed".into(),
                (downloads::State::Paused, _) => "Paused".into(),
                (_, Some(p)) => format!("{:.0}%", p * 100.0),
                _ => "Starting…".into(),
            },
            None if copy.is_some() || file.is_some() => "Downloaded".into(),
            None => "Download".into(),
        };
        let show_dl = file.is_some() || (!v.live && !v.upcoming);
        let dl_w = if show_dl {
            pill_width(ui, true, &dl_label) + 8.0
        } else {
            0.0
        };
        let right_w = like_w + 8.0 + share_w + 8.0 + dl_w + save_w + 8.0 + 36.0;
        let two_lines = width < right_w + 380.0;
        let (area, _) = ui.allocate_exact_size(
            vec2(width, if two_lines { 88.0 } else { 40.0 }),
            Sense::hover(),
        );
        let at = Rect::from_min_size(area.min, Vec2::splat(40.0));
        if file.is_some() && v.author.is_empty() {
            ui.painter().circle_filled(at.center(), 20.0, pal.fill);
            icon(
                ui.painter(),
                at.center(),
                ICON_FOLDER.outlined(),
                22.0,
                pal.sub,
            );
        } else {
            let known = face_of(cx, &v);
            face(ui, cx, at, &known, &v.author);
        }
        let name_w = if two_lines {
            width - 200.0
        } else {
            width - right_w - 200.0
        };
        let by = if file.is_some() && v.author.is_empty() {
            "Your file"
        } else {
            &v.author
        };
        let g = galley(
            ui.painter(),
            by,
            &spec(medium(16.0), pal.text, name_w.max(60.0), 1, 22.0),
        );
        let subs = if cx.store.data.settings.hide_subs {
            String::new()
        } else {
            d.map(|d| d.sub_text.clone())
                .filter(|s| !s.is_empty())
                .map(|s| {
                    if s.contains("subscriber") {
                        s
                    } else {
                        format!("{s} subscribers")
                    }
                })
                .unwrap_or_default()
        };
        let sg = galley(
            ui.painter(),
            &subs,
            &spec(regular(12.0), pal.sub, name_w.max(60.0), 1, 18.0),
        );
        let nx = at.right() + 12.0;
        let nw = g.size().x + if v.verified { 20.0 } else { 0.0 };
        let block = nw.max(sg.size().x);
        let who = Rect::from_min_size(area.min, vec2(52.0 + block, 40.0));
        if !v.author_id.is_empty() {
            link(&hit(ui, who, "owner"), &pal, cx.acts, &v.author, || {
                Act::Go(Route::Channel(v.author_id.clone()))
            });
        }
        if v.verified {
            verified(ui, pos2(nx + g.size().x + 11.0, area.top() + 11.0), pal.sub);
        }
        ui.painter().galley(pos2(nx, area.top()), g, pal.text);
        ui.painter()
            .galley(pos2(nx, area.top() + 22.0), sg, pal.sub);
        if !v.author_id.is_empty() {
            subscribe_button(
                ui,
                cx,
                pos2(who.right() + 24.0, area.top() + 2.0),
                sub_of(&v),
            );
        }

        let mut x = if two_lines {
            area.left()
        } else {
            area.right() - right_w
        };
        let y = if two_lines {
            area.top() + 50.0
        } else {
            area.top() + 2.0
        };
        let liked = cx.store.is_liked(&own.id);
        let ic = if liked {
            ICON_THUMB_UP
        } else {
            ICON_THUMB_UP.outlined()
        };
        if pill(ui, pos2(x, y), Some(ic), &like_label, Tone::Soft, &pal)
            .on_hover_text(if liked {
                "Remove from Liked videos"
            } else {
                "I like this"
            })
            .clicked()
        {
            cx.acts.push(Act::Like(own.clone()));
        }
        x += like_w + 8.0;
        let r = pill(
            ui,
            pos2(x, y),
            Some(ICON_SHARE.outlined()),
            "Share",
            Tone::Soft,
            &pal,
        );
        let at = self
            .engine
            .as_ref()
            .filter(|_| !v.live)
            .map(|e| e.status().pos);
        crate::widgets::share_menu(&r, &v.id, at, &pal, cx.acts);
        x += share_w + 8.0;
        if show_dl {
            let at = file.clone().or(copy.as_ref().map(|c| c.path.clone()));
            let ic = if job.is_none() && at.is_some() {
                ICON_DOWNLOAD_DONE
            } else {
                ICON_DOWNLOAD
            };
            let r = pill(ui, pos2(x, y), Some(ic), &dl_label, Tone::Soft, &pal);
            if job.is_some() {
                if r.clicked() {
                    cx.acts.push(Act::Go(Route::Downloads));
                }
            } else if let Some(path) = at {
                let known = file.is_none() || own.id != v.id;
                dropdown(&r, 260.0, &pal, |ui| {
                    if let Some(c) = &copy {
                        if menu_item(ui, Some(ICON_PLAY_ARROW), "Play the downloaded copy", &pal) {
                            cx.acts.push(play(&c.video));
                        }
                    } else if known && menu_item(ui, Some(ICON_PUBLIC), "Watch online", &pal) {
                        cx.acts.push(play(&own));
                    }
                    if known && menu_item(ui, Some(ICON_DOWNLOAD), "Download again", &pal) {
                        cx.acts
                            .push(Act::Download(vec![own.clone()], String::new()));
                    }
                    if menu_item(
                        ui,
                        Some(ICON_FOLDER_OPEN.outlined()),
                        "Show in folder",
                        &pal,
                    ) {
                        cx.acts.push(Act::Reveal(path.clone()));
                    }
                    if menu_item(ui, Some(ICON_DELETE.outlined()), "Delete file", &pal) {
                        cx.acts.push(Act::DeleteFile(path.clone()));
                    }
                });
            } else if r.clicked() {
                cx.acts.push(Act::Download(vec![v.clone()], String::new()));
            }
            x += dl_w;
        }
        let saved = cx.store.is_saved_anywhere(&own.id);
        let save_ic = if saved {
            ICON_BOOKMARK
        } else {
            ICON_BOOKMARK.outlined()
        };
        let r = pill(ui, pos2(x, y), Some(save_ic), "Save", Tone::Soft, &pal);
        crate::widgets::save_to_menu(&r, cx, &own);
        x += save_w + 8.0;
        let r = pill(ui, pos2(x, y), Some(ICON_MORE_HORIZ), "", Tone::Soft, &pal);
        let cur_pos = self.engine.as_ref().map(|e| e.status().pos).unwrap_or(0.0);
        let stream_url = w
            .current
            .as_ref()
            .map(|q| q.url.clone())
            .unwrap_or_else(|| format!("https://youtu.be/{}", v.id));
        dropdown(&r, 270.0, &pal, |ui| {
            let label = if cx.store.is_later(&own.id) {
                "Remove from Watch later"
            } else {
                "Save to Watch later"
            };
            if menu_item(ui, Some(ICON_SCHEDULE.outlined()), label, &pal) {
                cx.acts.push(Act::Later(own.clone()));
            }
            let watched = cx.store.is_watched(&v.id);
            if menu_item(
                ui,
                Some(if watched {
                    ICON_VISIBILITY_OFF.outlined()
                } else {
                    ICON_CHECK_CIRCLE.outlined()
                }),
                if watched {
                    "Mark as unwatched"
                } else {
                    "Mark as watched"
                },
                &pal,
            ) {
                cx.acts.push(Act::MarkWatched(v.clone(), !watched));
            }
            if menu_item(ui, Some(ICON_OPEN_IN_NEW), "Open in external player", &pal) {
                cx.acts.push(Act::OpenExternal {
                    url: stream_url.clone(),
                    title: v.title.clone(),
                    pos: cur_pos,
                });
            }
            if menu_item(
                ui,
                Some(ICON_PHOTO_CAMERA.outlined()),
                "Save video screenshot",
                &pal,
            ) {
                cx.acts.push(Act::ScreenshotVideo);
            }
            let shown = w.transcript.is_some();
            if menu_item(
                ui,
                Some(ICON_NOTES),
                if shown {
                    "Hide transcript"
                } else {
                    "Show transcript"
                },
                &pal,
            ) {
                cx.acts.push(Act::Transcript);
            }
            if menu_item(ui, Some(ICON_SUBTITLES.outlined()), "Save subtitles", &pal) {
                cx.acts.push(Act::SaveSubtitles);
            }
            if !v.author_id.is_empty() && cx.store.data.settings.sponsor_block {
                let allowed = cx.store.is_sponsor_allowed(&v.author_id);
                if menu_item(
                    ui,
                    Some(ICON_SHIELD.outlined()),
                    if allowed {
                        "Enable SponsorBlock on channel"
                    } else {
                        "Allowlist channel in SponsorBlock"
                    },
                    &pal,
                ) {
                    cx.acts.push(Act::ToggleSponsorAllow(
                        v.author_id.clone(),
                        v.author.clone(),
                    ));
                }
            }
            if !v.author_id.is_empty()
                && !cx.store.is_blocked_channel(&v.author_id)
                && menu_item(ui, Some(ICON_BLOCK), "Hide channel", &pal)
            {
                cx.acts
                    .push(Act::HideChannel(v.author_id.clone(), v.author.clone()));
            }
            if (file.is_none() || own.id != v.id)
                && menu_item(ui, Some(ICON_PUBLIC), "Open on my server's page", &pal)
            {
                cx.acts
                    .push(Act::Browser(format!("{}/watch?v={}", cx.base, own.id)));
            }
        });
        ui.add_space(12.0);

        // Description box.
        let Some(d) = d else {
            let (r, _) = ui.allocate_exact_size(vec2(width, 100.0), Sense::hover());
            if w.problem.is_none() {
                ui.painter().rect_filled(r, round(12.0), pal.skeleton);
            }
            return;
        };
        let open = w.desc_open;
        let mut head = vec![];
        if !cx.store.data.settings.hide_views {
            if let Some(n) = v.views.filter(|n| *n > 0) {
                head.push(if v.live {
                    format!("{} watching now", commas(n))
                } else if open {
                    format!("{} views", commas(n))
                } else {
                    format!("{} views", short(n))
                });
            }
        }
        head.push(if open && v.published > 0 {
            date(v.published)
        } else {
            when(&v)
        });
        let head = head
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("  ");
        if head.is_empty() && d.desc.trim().is_empty() && chapters.is_empty() {
            ui.add_space(12.0);
            return;
        }
        // The box is painted behind its text once its height is known.
        let slot = ui.painter().add(egui::Shape::Noop);
        let hot = ui.painter().add(egui::Shape::Noop);
        let _ = hot;
        let o = ui.cursor().min;
        let inner = width - 24.0;
        let id = ui.scope_id().with("desc-h");
        let last_h: f32 = ui.data(|m| m.get_temp(id)).unwrap_or(100.0);
        let whole = Rect::from_min_size(o, vec2(width, last_h));
        let back = ui.interact(whole, ui.scope_id().with("desc"), Sense::click());
        let mut y = o.y + 12.0;
        y += text(
            ui.painter(),
            pos2(o.x + 12.0, y),
            &head,
            spec(medium(14.0), pal.text, inner, 1, 20.0),
        )
        .y;
        let rows = if open { usize::MAX } else { 3 };
        let (h, cut) = if d.desc.trim().is_empty() {
            (0.0, false)
        } else {
            rich(
                ui,
                cx,
                pos2(o.x + 12.0, y),
                d.desc.trim(),
                regular(14.0),
                inner,
                rows,
                "desc-text",
            )
        };
        y += h;
        if open && !chapters.is_empty() {
            y += 16.0;
            y += text(
                ui.painter(),
                pos2(o.x + 12.0, y),
                "Chapters",
                spec(medium(16.0), pal.text, inner, 1, 24.0),
            )
            .y;
            for (i, (t, name)) in chapters.iter().enumerate() {
                let r = Rect::from_min_size(pos2(o.x + 4.0, y), vec2(inner + 16.0, 28.0));
                let resp = hit(ui, r, ("chapter", i));
                {
                    let t = motion::hover(ui, resp.id, resp.hovered());
                    ui.painter()
                        .rect_filled(r, round(6.0), pal.fill_hover.gamma_multiply(t));
                }
                text(
                    ui.painter(),
                    pos2(o.x + 12.0, y + 4.0),
                    &clock(*t),
                    spec(medium(14.0), pal.link, 80.0, 1, 20.0),
                );
                text(
                    ui.painter(),
                    pos2(o.x + 84.0, y + 4.0),
                    name,
                    spec(regular(14.0), pal.text, inner - 90.0, 1, 20.0),
                );
                if resp.clicked() {
                    cx.acts.push(Act::Seek(*t));
                }
                y += 28.0;
            }
        }
        let mut toggle = false;
        if cut || open {
            if open {
                y += 12.0;
            }
            let label = if open { "Show less" } else { "...more" };
            let g = galley(
                ui.painter(),
                label,
                &spec(medium(14.0), pal.text, inner, 1, 20.0),
            );
            let r = Rect::from_min_size(pos2(o.x + 12.0, y), g.size());
            ui.painter().galley(r.min, g, pal.text);
            toggle = hit(ui, r.expand(4.0), "desc-more").clicked();
            y += 20.0;
        }
        let height = y + 12.0 - o.y;
        ui.data_mut(|m| m.insert_temp(id, height));
        let whole = Rect::from_min_size(o, vec2(width, height));
        let fill = if back.hovered() && !open {
            pal.fill_hover
        } else {
            pal.fill
        };
        ui.painter()
            .set(slot, egui::Shape::rect_filled(whole, round(12.0), fill));
        ui.advance_cursor_after_rect(whole);
        if toggle || (back.clicked() && !open && cut) {
            w.desc_open = !open;
        }
        ui.add_space(24.0);
    }

    fn beside(&mut self, ui: &mut Ui) {
        // Collapsible Live Chat panel on live streams.
        let show_chat = self.watch.as_ref().is_some_and(|w| {
            w.video.live
                && !self.store.data.settings.hide_chat
                && w.chat.as_ref().is_some_and(|c| c.is_visible())
        });
        if show_chat {
            let mut chat = self.watch.as_mut().and_then(|w| w.chat.take());
            if let Some(c) = &mut chat {
                c.ui(ui, &mut cx!(self), 460.0);
            }
            if let Some(w) = &mut self.watch {
                w.chat = chat;
            }
        }
        self.transcript_panel(ui);
        self.queue_panel(ui);
        if self.store.data.settings.hide_related {
            return;
        }
        let Some(w) = &mut self.watch else { return };
        let cx = &mut cx!(self);
        let width = ui.available_width();
        let Some(d) = w.details.ready() else {
            if matches!(w.details, Load::Failed(_)) {
                return;
            }
            for _ in 0..8 {
                let (r, _) = ui.allocate_exact_size(vec2(width, 102.0), Sense::hover());
                let c = cx.pal.skeleton;
                let p = ui.painter();
                p.rect_filled(Rect::from_min_size(r.min, vec2(168.0, 94.0)), round(8.0), c);
                for (i, f) in [(0.0, 0.9), (28.0, 0.6)] {
                    p.rect_filled(
                        Rect::from_min_size(
                            r.min + vec2(176.0, i),
                            vec2((width - 176.0) * f, 18.0),
                        ),
                        round(4.0),
                        c,
                    );
                }
            }
            return;
        };
        let related: Vec<Video> = d
            .related
            .iter()
            .filter(|v| !cx.store.is_blocked_video(v))
            .cloned()
            .collect();
        if related.is_empty() {
            return;
        }
        let who = w.video.author.clone();
        let from_who = related.iter().filter(|v| v.author == who).count();
        if from_who > 0 && from_who < related.len() {
            let short_name: String = who.chars().take(24).collect();
            let labels = ["All".to_string(), format!("From {short_name}")];
            let (press, h) = chips(
                ui,
                ui.cursor().min,
                width,
                &labels,
                w.related_filter,
                &cx.pal,
            );
            if let Some(i) = press {
                w.related_filter = i;
            }
            ui.add_space(h + 16.0);
        }
        let mut clicked = Vec::new();
        let pal = cx.pal;
        for v in related
            .iter()
            .filter(|v| w.related_filter == 0 || v.author == who)
        {
            link(&side_row(ui, cx, v), &pal, &mut clicked, &v.title, || {
                play(v)
            });
        }
        cx.acts.extend(clicked);
    }

    fn queue_panel(&mut self, ui: &mut Ui) {
        let Some(w) = &mut self.watch else { return };
        if w.queue.len() < 2 {
            return;
        }
        let cx = &mut cx!(self);
        let pal = cx.pal;
        let width = ui.available_width();
        let list_h = (w.queue.len() as f32 * 64.0).min(380.0);
        let (area, _) = ui.allocate_exact_size(vec2(width, 72.0 + list_h), Sense::hover());
        ui.painter().rect(
            area,
            round(12.0),
            pal.bg,
            Stroke::new(1.0, pal.line),
            egui::StrokeKind::Inside,
        );
        let mut top = area;
        top.set_height(64.0);
        ui.painter().rect_filled(
            top.shrink(1.0),
            egui::CornerRadius {
                nw: 12,
                ne: 12,
                sw: 0,
                se: 0,
            },
            pal.fill,
        );
        text(
            ui.painter(),
            area.min + vec2(16.0, 10.0),
            &w.queue_title,
            spec(bold(18.0), pal.text, width - 148.0, 1, 24.0),
        );
        text(
            ui.painter(),
            area.min + vec2(16.0, 36.0),
            &format!("{} / {}", w.queue_at + 1, w.queue.len()),
            spec(regular(12.0), pal.sub, width - 148.0, 1, 18.0),
        );
        if icon_button(
            ui,
            pos2(area.right() - 108.0, area.top() + 32.0),
            ICON_SHUFFLE,
            &pal,
            "Shuffle remaining",
        )
        .clicked()
        {
            let start = (w.queue_at + 1).min(w.queue.len());
            if w.queue.len() > start + 1 {
                let mut s = now_ms() as u64 | 1;
                for i in (start + 1..w.queue.len()).rev() {
                    s ^= s << 13;
                    s ^= s >> 7;
                    s ^= s << 17;
                    let j = start + (s as usize % (i - start + 1));
                    w.queue.swap(i, j);
                }
            }
        }
        if icon_button(
            ui,
            pos2(area.right() - 68.0, area.top() + 32.0),
            ICON_PLAYLIST_ADD.outlined(),
            &pal,
            "Save queue as playlist",
        )
        .clicked()
        {
            cx.acts.push(Act::SaveQueueAsPlaylist(
                w.queue_title.clone(),
                w.queue.clone(),
            ));
        }
        if icon_button(
            ui,
            pos2(area.right() - 28.0, area.top() + 32.0),
            ICON_CLOSE,
            &pal,
            "Close the queue",
        )
        .clicked()
        {
            w.queue.clear();
            w.queue_at = 0;
            return;
        }
        let list = Rect::from_min_max(
            pos2(area.left() + 1.0, area.top() + 68.0),
            pos2(area.right() - 1.0, area.bottom() - 4.0),
        );
        let mut c = ui.new_child(UiBuilder::new().max_rect(list).id_salt("queue"));
        let mut chosen = None;
        let mut remove_idx: Option<usize> = None;
        let mut swap_pair: Option<(usize, usize)> = None;
        let qlen = w.queue.len();
        egui::ScrollArea::vertical()
            .id_salt("queue-scroll")
            .auto_shrink(false)
            .show(&mut c, |ui| {
                for (i, v) in w.queue.iter().enumerate() {
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(list.width(), 64.0), Sense::click());
                    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let on = i == w.queue_at;
                    let over = r.contains(ui.ctx().pointer_hover_pos().unwrap_or(pos2(-1.0, -1.0)));
                    if on || over {
                        ui.painter()
                            .rect_filled(r, 0, if on { pal.fill } else { pal.fill_hover });
                    }
                    let c = pos2(r.left() + 16.0, r.center().y);
                    if on {
                        icon(ui.painter(), c, ICON_PLAY_ARROW, 14.0, pal.text);
                    } else {
                        ui.painter()
                            .text(c, Align2::CENTER_CENTER, i + 1, regular(12.0), pal.sub);
                    }
                    let pic = Rect::from_min_size(
                        pos2(r.left() + 32.0, r.top() + 4.0),
                        vec2(100.0, 56.0),
                    );
                    thumb(ui, cx, pic, v, 8.0);
                    let x = pic.right() + 8.0;
                    let right_pad = if over { 74.0 } else { 10.0 };
                    let text_w = (r.right() - x - right_pad).max(40.0);
                    let h = text(
                        ui.painter(),
                        pos2(x, r.top() + 4.0),
                        &v.title,
                        spec(medium(14.0), pal.text, text_w, 2, 18.0),
                    )
                    .y;
                    if h < 20.0 {
                        text(
                            ui.painter(),
                            pos2(x, r.top() + 26.0),
                            &v.author,
                            spec(regular(12.0), pal.sub, text_w, 1, 18.0),
                        );
                    }
                    let mut btn_hit = false;
                    if over {
                        let small_btn = |ui: &Ui,
                                         center: egui::Pos2,
                                         ic: MaterialIcon,
                                         salt: (&str, usize),
                                         tip: &str|
                         -> bool {
                            let br = Rect::from_center_size(center, Vec2::splat(22.0));
                            let hr = hit(ui, br, salt).on_hover_text(tip);
                            {
                                let t = motion::hover(ui, hr.id, hr.hovered());
                                ui.painter().circle_filled(
                                    center,
                                    11.0,
                                    pal.fill.gamma_multiply(t),
                                );
                            }
                            icon(ui.painter(), center, ic, 16.0, pal.text);
                            hr.clicked()
                        };
                        if i > 0
                            && small_btn(
                                ui,
                                pos2(r.right() - 56.0, r.center().y),
                                ICON_ARROW_UPWARD,
                                ("qup", i),
                                "Move up",
                            )
                        {
                            swap_pair = Some((i, i - 1));
                            btn_hit = true;
                        }
                        if i + 1 < qlen
                            && small_btn(
                                ui,
                                pos2(r.right() - 36.0, r.center().y),
                                ICON_ARROW_DOWNWARD,
                                ("qdn", i),
                                "Move down",
                            )
                        {
                            swap_pair = Some((i, i + 1));
                            btn_hit = true;
                        }
                        // What is playing stays, or "next" would skip the video after it.
                        if !on
                            && small_btn(
                                ui,
                                pos2(r.right() - 16.0, r.center().y),
                                ICON_CLOSE,
                                ("qrm", i),
                                "Remove from queue",
                            )
                        {
                            remove_idx = Some(i);
                            btn_hit = true;
                        }
                    }
                    if resp.middle_clicked() {
                        let act = Act::Play {
                            video: v.clone(),
                            queue: w.queue.clone(),
                            title: w.queue_title.clone(),
                            start: None,
                        };
                        cx.acts.push(Act::InTab(Box::new(act), v.title.clone()));
                    } else if resp.clicked() && !btn_hit {
                        chosen = Some(v.clone());
                    }
                }
            });
        if let Some((a, b)) = swap_pair {
            w.queue.swap(a, b);
            if w.queue_at == a {
                w.queue_at = b;
            } else if w.queue_at == b {
                w.queue_at = a;
            }
        }
        if let Some(idx) = remove_idx {
            w.queue.remove(idx);
            if idx < w.queue_at {
                w.queue_at = w.queue_at.saturating_sub(1);
            } else if w.queue_at >= w.queue.len() && !w.queue.is_empty() {
                w.queue_at = w.queue.len() - 1;
            }
        }
        ui.add_space(24.0);
        if let Some(v) = chosen {
            self.play_from_queue(v);
        }
    }

    fn comments(&mut self, ui: &mut Ui) {
        if self.store.data.settings.hide_comments {
            return;
        }
        let ctx = ui.ctx().clone();
        let api = self.api.clone();
        let Some(w) = &mut self.watch else { return };
        if w.details.ready().is_none() || w.video.live {
            return;
        }
        // A downloaded video has its comments too, as long as there is a server to ask.
        let local = downloads::local_path(&w.video.id).is_some();
        if local && !matches!(self.conn, crate::app::Conn::Up(_)) {
            return;
        }
        let Some(id) = self.downloads.library.yt_id_for(&w.video.id) else {
            return;
        };
        let newest = w.newest;
        let ask = {
            let (api, id, ctx) = (api.clone(), id.clone(), ctx.clone());
            move |token: Option<String>| {
                let (api, id) = (api.clone(), id.clone());
                Fetch::run(&ctx, move || api.comments(&id, newest, token.as_deref()))
            }
        };
        let begun = self.engine.as_ref().is_none_or(|e| e.status().loaded);
        if !w.comments_asked && (begun || w.problem.is_some()) {
            w.comments_asked = true;
            w.comment_busy = Some(ask(None));
        }
        if let Some(result) = w.comment_busy.as_ref().and_then(|b| b.take()) {
            w.comment_busy = None;
            match result {
                Ok(p) => {
                    w.comment_total = w.comment_total.or(p.total);
                    w.comment_next = p.next.filter(|_| !p.comments.is_empty());
                    w.comments.extend(p.comments);
                }
                Err(e) => w.comment_error = Some(e),
            }
        }
        let cx = &mut cx!(self);
        let pal = cx.pal;
        let width = ui.available_width();
        let (head, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
        let title = match w.comment_total {
            Some(1) => "1 Comment".into(),
            Some(n) => format!("{} Comments", commas(n)),
            None => "Comments".into(),
        };
        let tw = text(
            ui.painter(),
            head.min + vec2(0.0, 4.0),
            &title,
            spec(bold(20.0), pal.text, width - 140.0, 1, 28.0),
        )
        .x;
        let mut resort = None;
        if !w.comments.is_empty() {
            let r = pill(
                ui,
                pos2(head.left() + tw + 20.0, head.top()),
                Some(ICON_SORT),
                "Sort by",
                Tone::Plain,
                &pal,
            );
            dropdown(&r, 200.0, &pal, |ui| {
                for (label, new) in [("Top comments", false), ("Newest first", true)] {
                    if menu_item(ui, (new == newest).then_some(ICON_CHECK), label, &pal) {
                        resort = Some(new);
                    }
                }
            });
        }
        ui.add_space(20.0);

        for (i, c) in w.comments.iter().enumerate() {
            let open = w.open_comments.contains(&i);
            if comment_row(ui, cx, c, 40.0, open, i as u64) {
                if open {
                    w.open_comments.remove(&i);
                } else {
                    w.open_comments.insert(i);
                }
            }
            if c.replies > 0 && !c.replies_token.is_empty() {
                let reps = w.replies.entry(c.replies_token.clone()).or_default();
                if let Some(result) = reps.busy.as_ref().and_then(|b| b.take()) {
                    reps.busy = None;
                    match result {
                        Ok(p) => {
                            reps.next = p.next;
                            reps.list.extend(p.comments);
                        }
                        Err(_) => reps.failed = true,
                    }
                }
                let label = format!(
                    "{} repl{}",
                    c.replies,
                    if c.replies == 1 { "y" } else { "ies" }
                );
                let (r, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
                let press = link_pill(
                    ui,
                    pos2(r.left() + 40.0, r.top() + 2.0),
                    if reps.open {
                        ICON_KEYBOARD_ARROW_UP
                    } else {
                        ICON_KEYBOARD_ARROW_DOWN
                    },
                    &label,
                    &pal,
                    i,
                );
                if press {
                    reps.open = !reps.open;
                    if reps.open && reps.list.is_empty() && reps.busy.is_none() {
                        reps.failed = false;
                        reps.busy = Some(ask(Some(c.replies_token.clone())));
                    }
                }
                if reps.open {
                    ui.horizontal(|ui| {
                        ui.add_space(56.0);
                        ui.vertical(|ui| {
                            ui.set_width(width - 56.0);
                            for (j, rc) in reps.list.iter().enumerate() {
                                comment_row(
                                    ui,
                                    cx,
                                    rc,
                                    24.0,
                                    true,
                                    (i as u64) << 20 | (j as u64 + 1),
                                );
                            }
                            let (r, _) =
                                ui.allocate_exact_size(vec2(width - 56.0, 40.0), Sense::hover());
                            if reps.busy.is_some() {
                                spinner(ui, pos2(r.left() + 20.0, r.center().y), 9.0, pal.sub);
                            } else if reps.failed {
                                text(
                                    ui.painter(),
                                    r.min + vec2(0.0, 10.0),
                                    "The replies didn't load.",
                                    spec(regular(14.0), pal.sub, 400.0, 1, 20.0),
                                );
                            } else if let Some(n) = reps.next.clone() {
                                if link_pill(
                                    ui,
                                    r.min,
                                    ICON_SUBDIRECTORY_ARROW_RIGHT,
                                    "Show more replies",
                                    &pal,
                                    i + 100_000,
                                ) {
                                    reps.next = None;
                                    reps.busy = Some(ask(Some(n)));
                                }
                            }
                        });
                    });
                }
            }
            ui.add_space(16.0);
        }

        let (end, _) = ui.allocate_exact_size(vec2(width, 60.0), Sense::hover());
        if w.comment_busy.is_some() || !w.comments_asked {
            spinner(ui, end.center(), 14.0, pal.sub);
        } else if w.comments.is_empty() {
            let msg = w
                .comment_error
                .clone()
                .unwrap_or("No comments to show for this video.".into());
            text(
                ui.painter(),
                end.min,
                &msg,
                spec(regular(14.0), pal.sub, width, 2, 20.0),
            );
        } else if w.comment_next.is_some() && ui.clip_rect().expand(500.0).intersects(end) {
            w.comment_busy = Some(ask(w.comment_next.take()));
        }
        if let Some(new) = resort {
            w.newest = new;
            w.comments.clear();
            w.replies.clear();
            w.open_comments.clear();
            w.comment_next = None;
            w.comment_busy = None;
            w.comment_error = None;
            w.comments_asked = false;
        }
    }

    // ------------------------------------------------------------ shorts

    pub fn shorts_page(&mut self, ui: &mut Ui) {
        let view = ui.max_rect();
        let ctx = ui.ctx().clone();
        let pal = self.pal;
        let entry = self.entry_mut();
        let list: Vec<Video> = entry
            .feed
            .as_ref()
            .map(|f| {
                f.items
                    .iter()
                    .filter_map(|i| match i {
                        Item::Video(v) => Some(v.clone()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(f) = &mut entry.feed {
            if entry.tab + 4 > list.len() && !f.finished() {
                f.more(&ctx);
            }
        }
        let at = entry.tab;
        let Some(v) = list.get(at).cloned() else {
            let (error, done) = entry
                .feed
                .as_ref()
                .map(|f| (f.error.clone(), f.finished()))
                .unwrap_or((None, false));
            let mut c = ui.new_child(
                UiBuilder::new().max_rect(view.shrink2(vec2(24.0, view.height() * 0.2))),
            );
            if error.is_some() || done {
                let body = error.unwrap_or_default();
                if notice(
                    &mut c,
                    &cx!(self),
                    ICON_BOLT.outlined(),
                    "No short videos right now",
                    &body,
                    Some("Try again"),
                ) {
                    self.acts.push(Act::Reload);
                }
            } else {
                spinner(ui, view.center(), 26.0, pal.sub);
            }
            return;
        };
        if self.watch.as_ref().is_none_or(|w| w.video.id != v.id) {
            self.open_video(&ctx, v.clone(), Vec::new(), String::new(), Some(0.0));
        }
        if self.status().ended {
            self.seek_to(0.0);
            if let Some(e) = &self.engine {
                e.set_paused(false);
            }
        }

        let h = (view.height() - 40.0).max(300.0);
        let w = (h * 9.0 / 16.0).min(view.width() - 170.0);
        let rect = Rect::from_center_size(view.center() - vec2(20.0, 0.0), vec2(w, h));
        self.player(ui, rect, Mode::Short);

        // Who made it, over the picture.
        let shown = self
            .watch
            .as_ref()
            .map(|w| w.video.clone())
            .unwrap_or(v.clone());
        let y = rect.bottom() - 150.0;
        {
            let cx = &mut cx!(self);
            let at = Rect::from_min_size(pos2(rect.left() + 16.0, y), Vec2::splat(32.0));
            let known = face_of(cx, &shown);
            face(ui, cx, at, &known, &shown.author);
            let nw = text(
                ui.painter(),
                pos2(at.right() + 8.0, y + 6.0),
                &shown.author,
                spec(medium(14.0), WHITE, w - 190.0, 1, 20.0),
            )
            .x;
            if hit(ui, at.expand2(vec2(nw, 0.0)), "short-by").clicked() {
                cx.acts
                    .push(Act::Go(Route::Channel(shown.author_id.clone())));
            }
            if !shown.author_id.is_empty() {
                subscribe_button(
                    ui,
                    cx,
                    pos2(at.right() + nw + 20.0, y - 2.0),
                    sub_of(&shown),
                );
            }
            text(
                ui.painter(),
                pos2(rect.left() + 16.0, y + 42.0),
                &shown.title,
                spec(regular(14.0), WHITE, w - 32.0, 2, 20.0),
            );
        }

        // The column of round buttons beside it.
        let bx = rect.right() + 40.0;
        let mut by = rect.bottom() - 28.0;
        let liked = self.store.is_liked(&shown.id);
        let likes = self
            .watch
            .as_ref()
            .and_then(|w| w.details.ready())
            .map(|d| d.likes)
            .unwrap_or(0);
        let saved = self.store.is_saved_anywhere(&shown.id);
        let buttons = [
            (ICON_OPEN_IN_FULL, "Full page".to_string(), 0),
            (ICON_SHARE.outlined(), "Share".into(), 1),
            (
                if saved {
                    ICON_BOOKMARK
                } else {
                    ICON_BOOKMARK.outlined()
                },
                "Save".into(),
                2,
            ),
            (
                if liked {
                    ICON_THUMB_UP
                } else {
                    ICON_THUMB_UP.outlined()
                },
                if likes > 0 && !self.store.data.settings.hide_likes {
                    short(likes)
                } else {
                    "Like".into()
                },
                3,
            ),
        ];
        for (ic, label, what) in buttons {
            let c = pos2(bx, by - 20.0);
            let r = hit(
                ui,
                Rect::from_center_size(c, Vec2::splat(48.0)),
                ("short-btn", what),
            );
            ui.painter().circle_filled(
                c,
                24.0,
                mix(
                    pal.fill,
                    pal.fill_hover,
                    motion::hover(ui, r.id, r.hovered()),
                ),
            );
            icon(ui.painter(), c, ic, 24.0, pal.text);
            ui.painter().text(
                c + vec2(0.0, 36.0),
                Align2::CENTER_CENTER,
                label,
                regular(12.0),
                pal.text,
            );
            if what == 1 {
                crate::widgets::share_menu(&r, &shown.id, None, &pal, &mut self.acts);
            } else if what == 2 {
                crate::widgets::save_to_menu(&r, &mut cx!(self), &shown);
            } else if r.clicked() {
                self.acts.push(match what {
                    0 => Act::Go(Route::Watch(shown.id.clone())),
                    _ => Act::Like(shown.clone()),
                });
            }
            by -= 84.0;
        }

        // Next and previous, by button, wheel or arrow keys.
        let mut step = 0i32;
        let nx = view.right() - 44.0;
        for (dy, ic, by) in [
            (-34.0, ICON_ARROW_UPWARD, -1),
            (34.0, ICON_ARROW_DOWNWARD, 1),
        ] {
            let c = pos2(nx, view.center().y + dy);
            let ok = by > 0 && at + 1 < list.len() || by < 0 && at > 0;
            if !ok {
                continue;
            }
            let r = hit(
                ui,
                Rect::from_center_size(c, Vec2::splat(56.0)),
                ("short-step", by),
            );
            ui.painter().circle_filled(
                c,
                28.0,
                mix(
                    pal.fill,
                    pal.fill_hover,
                    motion::hover(ui, r.id, r.hovered()),
                ),
            );
            icon(ui.painter(), c, ic, 24.0, pal.text);
            if r.clicked() {
                step = by;
            }
        }
        let now = self.clock();
        let wheel = ui.input(|i| i.smooth_scroll_delta().y);
        // One flick is one short: the roll has to die down before the next one counts.
        if wheel.abs() < 1.0 {
            self.flip_armed = true;
        } else if wheel.abs() > 3.0 && self.flip_armed && now - self.last_flip > 0.35 {
            self.flip_armed = false;
            step = if wheel < 0.0 { 1 } else { -1 };
        }
        if !ctx.text_edit_focused() {
            for (key, by) in [(egui::Key::ArrowDown, 1), (egui::Key::ArrowUp, -1)] {
                let taken = crate::focus::takes(&ctx, key, egui::Modifiers::NONE);
                if !taken && ui.input(|i| i.key_pressed(key)) {
                    step = by;
                }
            }
        }
        if step != 0 {
            self.last_flip = now;
            let to = at as i32 + step;
            if to >= 0 && (to as usize) < list.len() {
                self.entry_mut().tab = to as usize;
            }
        }
    }

    pub fn miniplayer(&mut self, ctx: &egui::Context, view: Rect) {
        let w = 400.0f32.min(view.width() * 0.45);
        let h = w * 9.0 / 16.0;
        let rect = Rect::from_min_size(
            view.right_bottom() - vec2(w + 24.0, h + 72.0 + 16.0),
            vec2(w, h + 72.0),
        );
        self.no_swipe_rects.push(rect);
        egui::Area::new(egui::Id::unique("miniplayer"))
            .order(egui::Order::Middle)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                ui.set_clip_rect(rect.expand(24.0));
                ui.allocate_rect(rect, Sense::hover());
                let pal = self.pal;
                ui.painter().add(
                    egui::Shadow {
                        offset: [0, 4],
                        blur: 24,
                        spread: 0,
                        color: Color32::from_black_alpha(140),
                    }
                    .as_shape(rect, round(12.0)),
                );
                ui.painter().rect_filled(rect, round(12.0), pal.menu);
                let pic = Rect::from_min_size(rect.min, vec2(w, h));
                self.player(ui, pic, Mode::Mini);
                let Some(watch) = &self.watch else { return };
                let v = watch.video.clone();
                text(
                    ui.painter(),
                    pic.left_bottom() + vec2(16.0, 12.0),
                    &v.title,
                    spec(medium(16.0), pal.text, w - 32.0, 1, 22.0),
                );
                text(
                    ui.painter(),
                    pic.left_bottom() + vec2(16.0, 36.0),
                    &v.author,
                    spec(regular(14.0), pal.sub, w - 32.0, 1, 20.0),
                );
            });
    }
}

fn preferred_caption(all: &[Caption], pref_lang: &str) -> usize {
    let pref = pref_lang.trim().to_lowercase();
    let pref = if pref.is_empty() { "en" } else { pref.as_str() };
    let auto = |c: &Caption| c.label.to_lowercase().contains("auto");
    let matches_lang = |c: &Caption| {
        let l = c.lang.to_lowercase();
        // "fi" is Finnish, not the start of "fil".
        l == pref || l.starts_with(&format!("{pref}-")) || l.starts_with(&format!("{pref}_"))
    };
    all.iter()
        .position(|c| matches_lang(c) && !auto(c))
        .or_else(|| all.iter().position(matches_lang))
        .or_else(|| all.iter().position(|c| !auto(c)))
        .unwrap_or(0)
}

fn link_pill(
    ui: &Ui,
    pos: egui::Pos2,
    ic: MaterialIcon,
    label: &str,
    pal: &Pal,
    salt: usize,
) -> bool {
    let g = galley(
        ui.painter(),
        label,
        &spec(medium(14.0), pal.link, 300.0, 1, 20.0),
    );
    let rect = Rect::from_min_size(pos, vec2(g.size().x + 58.0, 36.0));
    let r = hit(ui, rect, ("link-pill", salt));
    {
        let t = motion::hover(ui, r.id, r.hovered());
        ui.painter().rect_filled(
            rect,
            round(18.0),
            pal.link.gamma_multiply(0.2).gamma_multiply(t),
        );
    }
    icon(
        ui.painter(),
        pos2(rect.left() + 24.0, rect.center().y),
        ic,
        22.0,
        pal.link,
    );
    ui.painter().galley(
        pos2(rect.left() + 42.0, rect.center().y - 10.0),
        g,
        pal.link,
    );
    r.clicked()
}

/// One comment; true when "Read more" or "Show less" was pressed.
fn comment_row(
    ui: &mut Ui,
    cx: &mut Cx,
    c: &Comment,
    face_size: f32,
    open: bool,
    salt: u64,
) -> bool {
    let pal = cx.pal;
    let width = ui.available_width();
    let o = ui.cursor().min;
    // Off-screen comments keep the height they had when last drawn.
    let id = ui.scope_id().with(("comment", salt, open, width as i32));
    if let Some(h) = ui.data(|d| d.get_temp::<f32>(id)) {
        let r = Rect::from_min_size(o, vec2(width, h));
        if !ui.is_rect_visible(r.expand(50.0)) {
            ui.allocate_exact_size(vec2(width, h), Sense::hover());
            return false;
        }
    }
    let at = Rect::from_min_size(o, Vec2::splat(face_size));
    face(ui, cx, at, &c.avatar, &c.author);
    let x = o.x + face_size + 16.0;
    let w = width - face_size - 16.0;
    let mut y = o.y;
    if c.pinned {
        icon(
            ui.painter(),
            pos2(x + 7.0, y + 8.0),
            ICON_PUSH_PIN,
            13.0,
            pal.sub,
        );
        text(
            ui.painter(),
            pos2(x + 18.0, y),
            "Pinned",
            spec(regular(12.0), pal.sub, w, 1, 18.0),
        );
        y += 20.0;
    }
    let ink = if c.owner { pal.on_strong } else { pal.text };
    let g = galley(
        ui.painter(),
        &c.author,
        &spec(medium(13.0), ink, w * 0.7, 1, 18.0),
    );
    let mut name = Rect::from_min_size(pos2(x, y), g.size());
    if c.owner {
        name = Rect::from_min_size(name.min, name.size() + vec2(12.0, 0.0));
        ui.painter().rect_filled(name, round(9.0), pal.sub);
        ui.painter().galley(name.min + vec2(6.0, 0.0), g, ink);
    } else {
        ui.painter().galley(name.min, g, ink);
    }
    if !c.author_id.is_empty() {
        link(
            &hit(ui, name.union(at), ("by", salt)),
            &pal,
            cx.acts,
            &c.author,
            || Act::Go(Route::Channel(c.author_id.clone())),
        );
    }
    let mut nx = name.right() + 6.0;
    if c.verified {
        verified(ui, pos2(nx + 6.0, y + 9.0), pal.sub);
        nx += 18.0;
    }
    text(
        ui.painter(),
        pos2(nx, y),
        &c.when,
        spec(regular(12.0), pal.sub, 200.0, 1, 18.0),
    );
    y += 20.0;
    let rows = if open { usize::MAX } else { 4 };
    let (h, cut) = rich(ui, cx, pos2(x, y), &c.text, regular(14.0), w, rows, salt);
    y += h;
    let mut toggled = false;
    let long = c.text.lines().count() > 4 || c.text.chars().count() as f32 * 6.5 > w * 4.0;
    if cut || (open && long && face_size > 30.0) {
        let g = galley(
            ui.painter(),
            if open { "Show less" } else { "Read more" },
            &spec(medium(14.0), pal.sub, w, 1, 20.0),
        );
        let r = Rect::from_min_size(pos2(x, y + 4.0), g.size());
        ui.painter().galley(r.min, g, pal.sub);
        toggled = hit(ui, r, ("more", salt)).clicked();
        y += 24.0;
    }
    y += 8.0;
    icon(
        ui.painter(),
        pos2(x + 8.0, y + 10.0),
        ICON_THUMB_UP.outlined(),
        16.0,
        pal.sub,
    );
    let mut lx = x + 22.0;
    if c.likes > 0 {
        lx += text(
            ui.painter(),
            pos2(lx, y + 1.0),
            &short(c.likes),
            spec(regular(12.0), pal.sub, 80.0, 1, 18.0),
        )
        .x + 14.0;
    }
    if c.hearted {
        icon(
            ui.painter(),
            pos2(lx + 8.0, y + 10.0),
            ICON_FAVORITE,
            14.0,
            pal.red,
        );
    }
    y += 24.0;
    let height = y - o.y;
    ui.data_mut(|d| d.insert_temp(id, height));
    ui.allocate_exact_size(vec2(width, height), Sense::hover());
    toggled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_fits_over_a_narrow_short() {
        let at = |w: f32| Rect::from_min_size(pos2(175.0, 40.0), vec2(w, 300.0));
        // A Short in the lowest window: 169 wide, and the preview is 176.
        assert_eq!(preview_middle(200.0, 176.0, at(168.75)), 259.375);
        // Enough room: over the pointer, and never past the edges.
        assert_eq!(preview_middle(400.0, 176.0, at(500.0)), 400.0);
        assert_eq!(preview_middle(180.0, 176.0, at(500.0)), 275.0);
        assert_eq!(preview_middle(660.0, 176.0, at(500.0)), 575.0);
        // A preview list full of nonsense.
        preview_middle(400.0, f32::NAN, at(500.0));
        preview_middle(f32::NAN, 176.0, at(500.0));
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

    #[test]
    fn the_buttons_fit_under_a_narrow_picture() {
        let all = Bar {
            previous: true,
            next: true,
            volume: true,
            whole_time: true,
            time: true,
            group: true,
            autoplay: true,
            shot: true,
            cc: true,
            mini: true,
            theater: true,
            full: true,
        };
        // "1:23:45 / 1:59:59" and "1:23:45", in the narrowest window with everything twice as big.
        let (whole, brief) = (130.0, 73.0);
        for room in 208..1400 {
            let b = all.fit(room as f32, whole, brief);
            assert!(b.wide(whole, brief) <= room as f32, "{room}: {b:?}");
        }
        // What matters most stays longest, and nothing goes without need.
        let least = all.fit(208.0, whole, brief);
        assert!(least.time || least.full, "{least:?}");
        let needs = all.wide(whole, brief);
        assert_eq!(all.fit(needs, whole, brief), all);
        let one_less = all.fit(needs - 1.0, whole, brief);
        assert_eq!(
            one_less,
            Bar {
                autoplay: false,
                ..all
            }
        );
        // A Short has only the left half.
        let short = Bar {
            previous: false,
            next: false,
            group: false,
            ..all
        };
        assert!(short.fit(145.0, whole, brief).volume);
        for room in 40..400 {
            let b = short.fit(room as f32, whole, brief);
            assert!(b.wide(whole, brief) <= room as f32, "{room}: {b:?}");
        }
    }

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
