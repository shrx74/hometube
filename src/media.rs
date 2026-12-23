//! Media keys and the desktop's own playback controls (MPRIS on Linux): play/pause, next,
//! previous and seeking from the keyboard, headphones or the panel's media widget.
//! On other systems this does nothing yet.

use eframe::egui;
use std::sync::mpsc::{channel, Receiver};

// Only the Linux part sends these so far.
#[cfg_attr(not(target_os = "linux"), expect(dead_code))]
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
    #[cfg(target_os = "linux")]
    controls: Option<souvlaki::MediaControls>,
    shown: NowPlaying,
    shown_pos: f64,
    shown_at: f64,
}

impl Media {
    /// `enabled` is false for check runs, which must not appear on the desktop.
    pub fn new(ctx: &egui::Context, enabled: bool) -> Self {
        #[cfg_attr(
            not(target_os = "linux"),
            allow(unused_variables, reason = "only Linux has these controls so far")
        )]
        let (tx, rx) = channel();
        #[cfg(target_os = "linux")]
        let controls = enabled.then(|| start(ctx.clone(), tx)).flatten();
        #[cfg(not(target_os = "linux"))]
        let _ = (ctx, enabled);
        Self {
            rx,
            #[cfg(target_os = "linux")]
            controls,
            shown: NowPlaying::default(),
            shown_pos: 0.0,
            shown_at: 0.0,
        }
    }

    pub fn commands(&self) -> Vec<Cmd> {
        self.rx.try_iter().collect()
    }

    /// Tells the desktop what plays, only when something changed (or the position jumped).
    #[cfg_attr(
        not(target_os = "linux"),
        allow(unused_variables, reason = "only Linux has these controls so far")
    )]
    pub fn show(&mut self, now: NowPlaying, pos: f64, clock: f64) {
        let expected = if self.shown.playing == Some(true) {
            self.shown_pos + (clock - self.shown_at)
        } else {
            self.shown_pos
        };
        let jumped = (pos - expected).abs() > 3.0;
        if now == self.shown && !jumped {
            return;
        }
        #[cfg(target_os = "linux")]
        if let Some(c) = &mut self.controls {
            use souvlaki::{MediaMetadata, MediaPlayback, MediaPosition};
            use std::time::Duration;
            if now.id != self.shown.id
                || now.title != self.shown.title
                || now.length != self.shown.length
            {
                let _ = c.set_metadata(MediaMetadata {
                    title: Some(&now.title),
                    artist: Some(&now.artist),
                    duration: (now.length > 0.0).then(|| Duration::from_secs_f64(now.length)),
                    ..Default::default()
                });
            }
            let progress = Some(MediaPosition(Duration::from_secs_f64(pos.max(0.0))));
            let _ = c.set_playback(match now.playing {
                None => MediaPlayback::Stopped,
                Some(true) => MediaPlayback::Playing { progress },
                Some(false) => MediaPlayback::Paused { progress },
            });
        }
        self.shown = now;
        self.shown_pos = pos;
        self.shown_at = clock;
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    /// Needs a desktop session bus: `cargo test real_media_keys -- --ignored`.
    #[test]
    #[ignore]
    fn real_media_keys_appear_on_the_session_bus() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut c = super::start(eframe::egui::Context::default(), tx).expect("session bus");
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

#[cfg(target_os = "linux")]
fn start(ctx: egui::Context, tx: std::sync::mpsc::Sender<Cmd>) -> Option<souvlaki::MediaControls> {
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
        let _ = tx.send(cmd);
        ctx.request_repaint();
    })
    .ok()?;
    Some(c)
}
