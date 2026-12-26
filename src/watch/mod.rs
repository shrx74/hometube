//! The video player and the page around it.

mod captions;
mod comments;
mod controls;
mod menus;
mod nerds;
mod opening;
mod page;
mod player;
mod playing;
mod queue;
mod seek_bar;
mod shorts;

use crate::api::*;
use crate::chat::LiveChat;
use crate::live::Live;
use crate::mpv::{Player, Status};
use crate::sponsor::Segment;
use eframe::egui::{TextureHandle, TextureId};
use egui_material_icons::MaterialIcon;
use std::collections::HashMap;

pub const SPEEDS: [f32; 11] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0];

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

#[derive(Default)]
pub struct Replies {
    open: bool,
    list: Vec<Comment>,
    next: Option<String>,
    busy: Option<Fetch<CommentPage>>,
    failed: bool,
}

/// Subtitles that wait until the video has loaded: the file, and what to call them.
#[derive(Clone, Debug)]
pub struct PendingCaption(pub std::path::PathBuf, pub String);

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
    /// While the server is getting ready: when to ask it again, and its answer on the way.
    ask_again: Option<(f64, Load<Details>)>,
    /// When a video that broke off was last seen moving, and where.
    moved: Option<(f64, f64)>,
    /// Subtitles to fetch once the video itself has begun: (language, may use yt-dlp).
    sub_later: Option<(String, bool)>,
    /// The little pictures above the seek bar, also fetched after that.
    previews_later: Option<String>,
    /// When its addresses were asked for (seconds since 1970); they run out after some hours.
    asked_at: i64,
}

const FROM_YOUTUBE: &str = "Get it from YouTube";

const NOT_FROM_YOUTUBE: &str = "This stream isn't available from your server, and Privacy settings say never to contact YouTube directly.";

impl Watch {
    /// Whether a video whose rest isn't coming still plays what was loaded before.
    fn goes_on(&mut self, now: f64, s: &Status) -> bool {
        let (since, at) = self.moved.unwrap_or((now, s.pos));
        // Beyond what is here of the picture, only the sound goes on. The engine tells a little
        // late what has come, so that has to stay so for a moment.
        let past = s.cached_to > 0.0 && s.pos > s.cached_to + 0.5;
        let since = if s.paused || (s.pos > at && !past) {
            now
        } else {
            since
        };
        let on = !s.ended && now - since < 3.0;
        self.moved = on.then_some((since, s.pos));
        on
    }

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

    /// Whether another video follows by itself. A queue does so also without autoplay.
    fn plays_on(&self, autoplay: bool) -> bool {
        autoplay || !self.queue.is_empty()
    }

    pub fn failed(&self) -> bool {
        self.problem.is_some()
    }

    /// As if nothing could be found out about the video.
    #[cfg(test)]
    pub fn fail(&mut self, why: &str) {
        self.details = Load::Failed(why.into());
        (self.problem, self.met) = (None, false);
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
    /// "Stats for nerds" is open, and when its numbers were last asked for.
    pub nerds: bool,
    nerds_at: f64,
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
        self.sub_margin = player::SUB_MARGIN;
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
            nerds: false,
            nerds_at: -10.0,
            sponsor_muted: false,
            sub_margin: player::SUB_MARGIN,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn playing(from: f64) -> Watch {
        Watch {
            start: from,
            started: true,
            ..Default::default()
        }
    }

    fn at(pos: f64) -> Status {
        Status {
            loaded: true,
            pos,
            ..Default::default()
        }
    }

    #[test]
    fn a_tab_that_gives_its_player_away_goes_on_where_it_was() {
        let mut w = playing(5.0);
        w.doze(&at(42.0));
        assert_eq!(w.place(None), 42.0);
        // What the player shows now belongs to another tab.
        w.doze(&at(7.0));
        assert_eq!(w.place(None), 42.0);

        // It hadn't loaded yet, so the player's place says nothing.
        let mut w = playing(5.0);
        w.doze(&Status::default());
        assert_eq!(w.place(None), 5.0);

        // It never began, or can't be played: there is nothing to go on with.
        let mut w = Watch::default();
        w.doze(&at(42.0));
        assert!(w.asleep.is_none());
        let mut w = playing(5.0);
        w.problem = Some("no".into());
        w.doze(&at(42.0));
        assert!(w.asleep.is_none());
    }

    #[test]
    fn what_was_loaded_before_a_video_broke_off_can_be_watched() {
        let mut w = playing(0.0);
        let here = |pos| Status {
            cached_to: 60.0,
            ..at(pos)
        };
        for s in 0..60 {
            assert!(w.goes_on(f64::from(s), &here(f64::from(s))), "{s}");
        }
        // It stands still because the person paused it, for as long as they like.
        let paused = Status {
            paused: true,
            ..here(59.0)
        };
        assert!(w.goes_on(100.0, &paused) && w.goes_on(900.0, &paused));
        // Because there is no more.
        assert!(w.goes_on(901.0, &here(59.0)));
        assert!(!w.goes_on(904.0, &here(59.0)));
        // Only the sound has more, or the engine has stopped by itself.
        let mut w = playing(0.0);
        assert!(w.goes_on(0.0, &here(61.0)));
        assert!(!w.goes_on(3.0, &here(64.0)));
        let ended = Status {
            ended: true,
            ..here(59.0)
        };
        assert!(!playing(0.0).goes_on(0.0, &ended));
    }

    #[test]
    fn only_a_video_that_another_tab_stopped_goes_on_by_itself() {
        let mut w = playing(0.0);
        w.held = true;
        w.doze(&at(42.0));
        assert_eq!(w.asleep, Some((42.0, true)));
        assert!(!w.held);

        // The person paused it.
        let mut w = playing(0.0);
        w.doze(&at(42.0));
        assert_eq!(w.asleep, Some((42.0, false)));

        // One that is over begins again, but not unasked.
        let mut w = playing(0.0);
        w.held = true;
        w.doze(&Status {
            ended: true,
            ..at(42.0)
        });
        assert_eq!(w.asleep, Some((0.0, false)));
    }

    #[test]
    fn a_video_that_has_not_begun_waits_for_its_tab() {
        let mut w = Watch::default();
        w.hold(None);
        assert!(w.held);
        let mut w = Watch {
            problem: Some("no".into()),
            ..Default::default()
        };
        w.hold(None);
        assert!(!w.held);
    }

    #[test]
    fn youtube_is_offered_once_and_only_if_it_may_have_the_video() {
        let mut w = Watch::default();
        assert!(!w.asks(), "no answer yet");
        w.details = Load::Ready(Details {
            ask: true,
            ..Default::default()
        });
        assert!(w.asks());
        w.agreed = true;
        assert!(!w.asks());
    }
}
