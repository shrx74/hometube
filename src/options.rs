//! The options after the program's name, and what they come to.

use crate::app::Options;
use std::ffi::OsString;
use std::path::PathBuf;

pub const HELP: &str = "HomeTube, a video front end for your own Invidious server

  hometube [video address]

  --open PAGE         open a page: home, history, settings, search:WORDS, or a video address
  --server ADDRESS    use this server for this run only
  --data-dir FOLDER   keep the library in another folder
  --download-dir FOLDER  save and look for downloads there, for this run only
  --screenshot FILE   save a picture of the window as a PNG and exit
  --size WxH          window size
  --frames N          how many frames to draw before the picture (default 120)
  --scroll N          scroll the page down by N before the picture
  --zoom N            draw everything N times as large
  --light             use the light theme for this run
  --theme ID          use a theme preset for this run (e.g. catppuccin-mocha, nord)
  --renderer NAME     draw with gl or wgpu instead of choosing by itself
  --timings           say how fast the window and a video came, and how evenly the frames
  --visible           with --screenshot: keep the window visible (e.g. for scroll smoothness)
  --controls          keep the player's buttons visible
  --server-files      write the server's Docker setup file, say which folder it is in, and exit";

/// How many frames a check draws before its picture, unless it says otherwise.
const FRAMES: u64 = 120;

/// What the options ask for.
#[derive(Default)]
pub struct Start {
    pub opts: Options,
    pub size: Option<[f32; 2]>,
    pub renderer: Option<String>,
    /// Only write the server's files, for install.sh, which starts the server before the app is
    /// first opened.
    pub server_files: bool,
    /// Started only to open something, not to try another setting.
    pub plain: bool,
}

/// Why nothing is opened.
#[derive(Debug, PartialEq)]
pub enum Stop {
    Help,
    Unknown(String),
}

impl Start {
    pub fn dir(&self) -> PathBuf {
        let own = self.opts.data_dir.clone();
        own.unwrap_or_else(crate::store::default_dir)
    }
}

/// Folders and files are taken as they are: their names needn't be proper text. In everything else
/// what isn't text is replaced.
pub fn read(mut args: impl Iterator<Item = OsString>) -> Result<Start, Stop> {
    let mut start = Start {
        plain: true,
        ..Default::default()
    };
    let opts = &mut start.opts;
    opts.frames = FRAMES;
    let text = |a: OsString| a.to_string_lossy().into_owned();
    while let Some(a) = args.next().map(text) {
        if crate::util::is_from_browser(&a) {
            // It comes from a web page. Whatever a page got in behind it doesn't count.
            opts.open = Some(a);
            break;
        }
        start.plain &= matches!(a.as_str(), "--open" | "--data-dir") || !a.starts_with("--");
        match a.as_str() {
            "--help" | "-h" => return Err(Stop::Help),
            "--screenshot" => opts.screenshot = args.next().map(Into::into),
            "--open" => opts.open = args.next().map(text),
            "--server" => opts.server = args.next().map(text),
            "--data-dir" => opts.data_dir = args.next().map(Into::into),
            "--download-dir" => opts.download_dir = args.next().map(Into::into),
            "--frames" => opts.frames = number(args.next().map(text)).unwrap_or(FRAMES),
            "--scroll" => opts.scroll = real(args.next().map(text)).unwrap_or(0.0),
            "--zoom" => opts.zoom = real(args.next().map(text)),
            "--steps" => opts
                .steps
                .extend(steps(&args.next().map(text).unwrap_or_default())),
            "--renderer" => start.renderer = args.next().map(text),
            "--timings" => opts.timings = true,
            "--visible" => opts.visible = true,
            // For checks: with a --data-dir of their own they may write to it.
            "--writes" => opts.writes = true,
            "--server-files" => start.server_files = true,
            // For checks: shows the server page as it looks at that step.
            "--setup" => opts.setup = args.next().map(text),
            "--light" => opts.light = true,
            "--theme" => opts.theme = args.next().map(text),
            "--controls" => opts.show_controls = true,
            // One that can't be read leaves the size as it was.
            "--size" => start.size = args.next().and_then(|s| size(&text(s))).or(start.size),
            other if !other.starts_with("--") => opts.open = Some(other.into()),
            other => return Err(Stop::Unknown(other.into())),
        }
    }
    opts.steps.sort_by_key(|s| s.0);
    opts.silent = opts.screenshot.is_some();
    Ok(start)
}

fn number<T: std::str::FromStr>(text: Option<String>) -> Option<T> {
    text?.parse().ok()
}

/// "nan" and "inf" are numbers too, but nothing can be drawn with them.
fn real(text: Option<String>) -> Option<f32> {
    number(text).filter(|n: &f32| n.is_finite())
}

/// "1440x900".
fn size(text: &str) -> Option<[f32; 2]> {
    let (w, h) = text.split_once('x')?;
    Some([w, h].map(|n| real(Some(n.into())).filter(|n| *n > 0.0)))
        .and_then(|[w, h]| Some([w?, h?]))
}

/// For checks: "40 click 200 300; 80 key F" presses at those frames. A click is the mouse coming,
/// pressing and letting go, a little apart, as "middle-click 5 5" and "ctrl-click 5 5" are.
fn steps(text: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    for step in text.split(';') {
        let Some((n, what)) = step.trim().split_once(' ') else {
            continue;
        };
        let Ok(n) = n.parse::<u64>() else { continue };
        match what.split_once("click ") {
            Some((how, at)) => out.extend([
                (n, format!("move {at}")),
                (n.saturating_add(2), format!("{how}down {at}")),
                (n.saturating_add(4), format!("{how}up {at}")),
            ]),
            None => out.push((n, what.into())),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(args: &[&str]) -> Result<Start, Stop> {
        read(args.iter().map(OsString::from))
    }

    fn start(args: &[&str]) -> Start {
        given(args).unwrap_or_else(|s| panic!("{s:?}"))
    }

    #[test]
    fn a_start_only_to_open_something_goes_to_the_window_that_is_there() {
        for args in [
            &[][..],
            &["https://youtu.be/abc"],
            &["--open", "history"],
            &["--data-dir", "/tmp/x", "--open", "search:--light"],
        ] {
            assert!(start(args).plain, "{args:?}");
        }
        // These are about this run alone, so they need a window of their own.
        for args in [
            &["--light"][..],
            &["--server", "a"],
            &["history", "--zoom", "2"],
        ] {
            assert!(!start(args).plain, "{args:?}");
        }
    }

    #[test]
    fn an_address_is_opened_with_or_without_open() {
        let open = |args: &[&str]| start(args).opts.open;
        assert_eq!(open(&["history"]).as_deref(), Some("history"));
        assert_eq!(open(&["--open", "history"]).as_deref(), Some("history"));
        // What follows an option belongs to it, whatever it looks like.
        assert_eq!(open(&["--open", "--light"]).as_deref(), Some("--light"));
        assert_eq!(open(&["--server", "127.0.0.1:3000"]), None);
        assert_eq!(open(&["--open"]), None);
    }

    #[test]
    fn nothing_behind_a_link_from_a_web_page_counts() {
        let s = start(&[
            "hometube://youtu.be/x",
            "--data-dir",
            "/tmp/x",
            "--server",
            "evil",
        ]);
        assert_eq!(s.opts.open.as_deref(), Some("hometube://youtu.be/x"));
        assert_eq!(
            (s.opts.data_dir, s.opts.server, s.plain),
            (None, None, true)
        );
    }

    #[test]
    fn an_unknown_option_opens_nothing() {
        assert_eq!(
            given(&["--lihgt"]).err(),
            Some(Stop::Unknown("--lihgt".into()))
        );
        assert_eq!(given(&["-h"]).err(), Some(Stop::Help));
        assert_eq!(given(&["--light", "--help", "--x"]).err(), Some(Stop::Help));
    }

    #[test]
    fn a_missing_or_wrong_value_changes_nothing() {
        let s = start(&[
            "--frames", "many", "--zoom", "big", "--size", "wide", "--scroll",
        ]);
        assert_eq!((s.opts.frames, s.opts.zoom), (FRAMES, None));
        assert_eq!((s.size, s.opts.scroll), (None, 0.0));
        let s = start(&["--size", "800x600", "--size", "800"]);
        assert_eq!(s.size, Some([800.0, 600.0]));
    }

    #[test]
    fn only_a_picture_makes_a_check() {
        assert!(!start(&["--timings"]).opts.silent);
        assert!(start(&["--screenshot", "a.png"]).opts.silent);
    }

    #[test]
    fn steps_come_in_the_order_of_their_frames() {
        let s = start(&[
            "--steps",
            "80 key F; 40 ctrl-click 5 6",
            "--steps",
            "41 type a b",
        ]);
        let steps: Vec<_> = s.opts.steps.iter().map(|(n, w)| (*n, w.as_str())).collect();
        assert_eq!(
            steps,
            [
                (40, "move 5 6"),
                (41, "type a b"),
                (42, "ctrl-down 5 6"),
                (44, "ctrl-up 5 6"),
                (80, "key F")
            ]
        );
    }

    #[test]
    fn steps_that_make_no_sense_are_left_out() {
        assert_eq!(steps("; click 5 5;x key F; 7;"), []);
        assert_eq!(steps("3 click 1 2").len(), 3);
        assert_eq!(steps(&format!("{} click 1 2", u64::MAX)).len(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn names_that_are_no_proper_text_are_no_trouble() {
        use std::os::unix::ffi::OsStringExt;
        let odd = || OsString::from_vec(b"caf\xe9".to_vec());
        let args = ["--data-dir".into(), odd(), odd()];
        let s = read(args.into_iter()).unwrap_or_else(|s| panic!("{s:?}"));
        assert_eq!(s.opts.data_dir, Some(PathBuf::from(odd())));
        assert_eq!(s.opts.open.as_deref(), Some("caf\u{fffd}"));
    }

    #[test]
    fn numbers_are_taken_as_they_are_given() {
        let s = start(&["--frames", "120", "--scroll", "300.5", "--zoom", "1.5"]);
        assert_eq!(
            (s.opts.frames, s.opts.scroll, s.opts.zoom),
            (120, 300.5, Some(1.5))
        );
        let s = start(&["--scroll", "inf", "--zoom", "nan", "--size", "infxinf"]);
        assert_eq!((s.opts.scroll, s.opts.zoom, s.size), (0.0, None, None));
        assert_eq!(start(&["--size", "0x-5"]).size, None);
    }
}
