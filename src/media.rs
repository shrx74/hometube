//! Media keys and the desktop's own playback controls (MPRIS on Linux): play/pause, next,
//! previous and seeking from the keyboard, headphones or the panel's media widget.
//! On other systems this does nothing yet.

#[cfg(target_os = "linux")]
use crate::util::MayFail;
use eframe::egui;
use std::sync::mpsc::{channel, Receiver, Sender};

#[cfg(target_os = "linux")]
type Controls = souvlaki::MediaControls;
/// The other systems have none so far.
#[cfg(not(target_os = "linux"))]
type Controls = ();

#[cfg_attr(
    not(target_os = "linux"),
    expect(dead_code, reason = "only Linux has controls that send these so far")
)]
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Previous,
    SeekBy(f64),
    /// The usual big jump, forward or back.
    Jump(f64),
    SetPos(f64),
    Raise,
}

/// What the desktop is told about the current video.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub length: f64,
    /// None when nothing plays; Some(true) while playing.
    pub playing: Option<bool>,
}

pub struct Media {
    rx: Receiver<Cmd>,
    controls: Option<Controls>,
    shown: NowPlaying,
    shown_pos: f64,
    shown_at: f64,
}

impl Media {
    /// `enabled` is false for check runs, which must not appear on the desktop.
    pub fn new(ctx: &egui::Context, enabled: bool) -> Self {
        let (tx, rx) = channel();
        Self {
            rx,
            controls: enabled.then(|| start(ctx.clone(), tx)).flatten(),
            shown: NowPlaying::default(),
            shown_pos: 0.0,
            shown_at: 0.0,
        }
    }

    /// One whose keys a test presses.
    #[cfg(test)]
    pub fn fed(ctx: &egui::Context) -> (Sender<Cmd>, Self) {
        let (tx, rx) = channel();
        let media = Self::new(ctx, false);
        (tx, Self { rx, ..media })
    }

    pub fn commands(&self) -> Vec<Cmd> {
        self.rx.try_iter().collect()
    }

    /// Tells the desktop what plays, only when something changed (or the position jumped).
    pub fn show(&mut self, now: NowPlaying, pos: f64, clock: f64) {
        if now == self.shown && !self.jumped(pos, clock) {
            return;
        }
        if let Some(c) = &mut self.controls {
            let other = now.id != self.shown.id
                || now.title != self.shown.title
                || now.length != self.shown.length;
            tell(c, &now, pos, other);
        }
        self.shown = now;
        self.shown_pos = pos;
        self.shown_at = clock;
    }

    /// Whether the video is somewhere else than the desktop thinks by now.
    fn jumped(&self, pos: f64, clock: f64) -> bool {
        let expected = if self.shown.playing == Some(true) {
            self.shown_pos + (clock - self.shown_at)
        } else {
            self.shown_pos
        };
        (pos - expected).abs() > 3.0
    }
}

/// A place in a video or its length, as the desktop is told it. The part that talks to the desktop
/// can't count further than some thousand years, and a server can say anything.
#[cfg(any(target_os = "linux", test))]
fn span(seconds: f64) -> std::time::Duration {
    const LONGEST: f64 = 1e9;
    let known = if seconds > 0.0 { seconds } else { 0.0 };
    std::time::Duration::from_secs_f64(known.min(LONGEST))
}

#[cfg(target_os = "linux")]
fn tell(c: &mut Controls, now: &NowPlaying, pos: f64, other: bool) {
    use souvlaki::{MediaMetadata, MediaPlayback, MediaPosition};
    if other {
        c.set_metadata(MediaMetadata {
            title: Some(&now.title),
            artist: Some(&now.artist),
            duration: (now.length > 0.0).then(|| span(now.length)),
            ..Default::default()
        })
        .may_fail("only the desktop's own display would be out of date");
    }
    let progress = Some(MediaPosition(span(pos)));
    c.set_playback(match now.playing {
        None => MediaPlayback::Stopped,
        Some(true) => MediaPlayback::Playing { progress },
        Some(false) => MediaPlayback::Paused { progress },
    })
    .may_fail("only the desktop's own display would be out of date");
}

#[cfg(not(target_os = "linux"))]
fn tell(_controls: &mut Controls, _now: &NowPlaying, _pos: f64, _other: bool) {}

#[cfg(target_os = "linux")]
fn start(ctx: egui::Context, tx: Sender<Cmd>) -> Option<Controls> {
    use souvlaki::{MediaControlEvent as E, MediaControls, PlatformConfig, SeekDirection};
    let mut c = MediaControls::new(PlatformConfig {
        display_name: "HomeTube",
        dbus_name: "hometube",
        hwnd: None,
    })
    .ok()?;
    let sign = |d: SeekDirection| match d {
        SeekDirection::Forward => 1.0,
        SeekDirection::Backward => -1.0,
    };
    c.attach(move |e: E| {
        let cmd = match e {
            E::Play => Cmd::Play,
            E::Pause => Cmd::Pause,
            E::Toggle => Cmd::Toggle,
            E::Stop => Cmd::Stop,
            E::Next => Cmd::Next,
            E::Previous => Cmd::Previous,
            E::Seek(d) => Cmd::Jump(sign(d)),
            E::SeekBy(d, by) => Cmd::SeekBy(sign(d) * by.as_secs_f64()),
            E::SetPosition(p) => Cmd::SetPos(p.0.as_secs_f64()),
            E::Raise => Cmd::Raise,
            _ => return,
        };
        tx.send(cmd)
            .may_fail("the app is closing and listens no more");
        crate::windows::wake(&ctx);
    })
    .ok()?;
    Some(c)
}

#[cfg(not(target_os = "linux"))]
fn start(_ctx: egui::Context, _tx: Sender<Cmd>) -> Option<Controls> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_is_told_again_only_after_a_jump() {
        let mut m = Media::new(&egui::Context::default(), false);
        let playing = |on| NowPlaying {
            id: "a".into(),
            playing: Some(on),
            ..Default::default()
        };
        m.show(playing(true), 10.0, 100.0);
        // It counts on by itself, also over a long time.
        assert!(!m.jumped(70.0, 160.0));
        assert!(!m.jumped(68.0, 160.0));
        assert!(m.jumped(64.0, 160.0));
        assert!(m.jumped(10.0, 160.0));
        // While paused, it stays where it was.
        m.show(playing(false), 70.0, 160.0);
        assert!(!m.jumped(70.0, 900.0));
        assert!(m.jumped(80.0, 900.0));
    }

    #[test]
    fn a_length_or_place_that_makes_no_sense_can_be_told() {
        // A server says how long a video is, and can say anything.
        for s in [f64::NAN, -5.0, 0.0, 61.5, i64::MAX as f64, f64::INFINITY] {
            // The desktop counts in millionths of a second.
            assert!(i64::try_from(span(s).as_micros()).is_ok(), "{s}");
        }
        assert_eq!(span(61.5).as_micros(), 61_500_000);
    }

    /// `cargo test real_media_keys -- --ignored`
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "Needs a desktop session"]
    fn real_media_keys_appear_on_the_session_bus() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut c = start(egui::Context::default(), tx).expect("session bus");
        let _ = c.set_metadata(souvlaki::MediaMetadata {
            title: Some("Test"),
            ..Default::default()
        });
        std::thread::sleep(std::time::Duration::from_millis(500));
        let out = std::process::Command::new("busctl")
            .args(["--user", "list", "--no-pager"])
            .output()
            .expect("busctl");
        let names = String::from_utf8_lossy(&out.stdout);
        assert!(names.contains("org.mpris.MediaPlayer2.hometube"), "{names}");
    }
}
