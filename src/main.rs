#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ahead;
mod alerts;
mod api;
mod app;
mod backups;
mod bidi;
mod bridge;
mod careful;
mod chat;
mod db;
mod dearrow;
mod discord;
mod downloads;
mod downloads_ui;
mod focus;
#[cfg(test)]
mod fuzz;
mod images;
mod import;
mod kept;
mod keys;
#[cfg(test)]
mod killed;
mod live;
mod lock;
mod locks;
mod media;
mod motion;
mod mpv;
mod net;
mod notes;
mod one;
mod pages;
mod preview;
mod profile;
mod rows;
mod rss;
mod scroll;
mod server;
mod settings_ui;
mod sponsor;
mod stats;
mod stats_ui;
mod store;
mod stream;
mod substyle;
mod subtitles;
mod tabs;
mod theme;
mod updates;
mod util;
mod vault;
mod watch;
mod widgets;
mod window;

use app::{Options, NAME};
use eframe::{egui, Renderer};
use lock::Root;

const HELP: &str = "HomeTube, a video front end for your own Invidious server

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

fn main() -> eframe::Result {
    net::drop_exceptions();
    let _ = app::LAUNCHED.set(std::time::Instant::now());
    let mut opts = Options {
        frames: 120,
        ..Default::default()
    };
    let mut size = [1440.0, 900.0];
    let mut size_given = false;
    let mut renderer: Option<String> = None;
    let mut server_files = false;
    let mut args = std::env::args().skip(1);
    // Started only to open something, not to try another setting.
    let mut plain = true;
    while let Some(a) = args.next() {
        plain &= matches!(a.as_str(), "--open" | "--data-dir") || !a.starts_with("--");
        match a.as_str() {
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            "--screenshot" => opts.screenshot = args.next().map(Into::into),
            "--open" => opts.open = args.next(),
            "--server" => opts.server = args.next(),
            "--data-dir" => opts.data_dir = args.next().map(Into::into),
            "--download-dir" => opts.download_dir = args.next().map(Into::into),
            "--frames" => opts.frames = args.next().and_then(|n| n.parse().ok()).unwrap_or(120),
            "--scroll" => opts.scroll = args.next().and_then(|n| n.parse().ok()).unwrap_or(0.0),
            "--zoom" => opts.zoom = args.next().and_then(|n| n.parse().ok()),
            // For checks: "40 click 200 300; 80 key F" presses at those frames.
            "--steps" => {
                for step in args.next().unwrap_or_default().split(';') {
                    let Some((n, what)) = step.trim().split_once(' ') else {
                        continue;
                    };
                    let Ok(n) = n.parse::<u64>() else { continue };
                    match what.strip_prefix("click ") {
                        Some(at) => opts.steps.extend([
                            (n, format!("move {at}")),
                            (n + 2, format!("down {at}")),
                            (n + 4, format!("up {at}")),
                        ]),
                        // "middle-click 5 5", "ctrl-click 5 5", "drag 5 5 90 5".
                        None => match what.split_once("click ") {
                            Some((how, at)) => opts.steps.extend([
                                (n, format!("move {at}")),
                                (n + 2, format!("{how}down {at}")),
                                (n + 4, format!("{how}up {at}")),
                            ]),
                            None => opts.steps.push((n, what.into())),
                        },
                    }
                }
            }
            "--renderer" => renderer = args.next(),
            "--timings" => opts.timings = true,
            "--visible" => opts.visible = true,
            // For checks: with a --data-dir of their own they may write to it.
            "--writes" => opts.writes = true,
            // For install.sh, which starts the server before the app is first opened.
            "--server-files" => server_files = true,
            // For checks: shows the server page as it looks at that step.
            "--setup" => opts.setup = args.next(),
            "--light" => opts.light = true,
            "--theme" => opts.theme = args.next(),
            "--controls" => opts.show_controls = true,
            "--size" => {
                if let Some((w, h)) = args.next().and_then(|s| {
                    let (w, h) = s.split_once('x')?;
                    Some((w.parse().ok()?, h.parse().ok()?))
                }) {
                    size = [w, h];
                    size_given = true;
                }
            }
            other if !other.starts_with("--") => opts.open = Some(other.into()),
            other => {
                eprintln!("Unknown option {other}\n\n{HELP}");
                std::process::exit(2);
            }
        }
    }
    if server_files {
        let dir = opts.data_dir.unwrap_or_else(store::default_dir);
        let helper = server::Helper::new(&dir);
        if let Err(e) = helper.write_files() {
            eprintln!("The setup file couldn't be saved: {e}");
            std::process::exit(1);
        }
        println!("{}", helper.dir.display());
        return Ok(());
    }
    opts.steps.sort_by_key(|s| s.0);
    let checking = opts.screenshot.is_some();
    opts.silent = checking;
    let dir = opts.data_dir.clone().unwrap_or_else(store::default_dir);
    if plain {
        if one::start(&dir, opts.open.as_deref()) {
            return Ok(());
        }
    } else if !opts.read_only() {
        one::start_beside(&dir);
    }

    // Open at the size it had last time, unless told otherwise.
    let mut maximized = false;
    if !size_given && !checking {
        if let Some(g) = window::load(&dir) {
            size = [g.w, g.h];
            maximized = g.maximized;
        }
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(NAME)
        .with_app_id("hometube")
        .with_inner_size(size)
        .with_min_inner_size([560f32.min(size[0]), 420f32.min(size[1])])
        .with_maximized(maximized)
        .with_icon(icon());
    if checking && !opts.visible {
        viewport = viewport.with_active(false);
        if cfg!(windows) {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let run = |renderer| {
        #[cfg_attr(
            not(target_os = "macos"),
            expect(unused_mut, reason = "only macOS changes it")
        )]
        let mut native = eframe::NativeOptions {
            viewport: viewport.clone(),
            renderer,
            ..Default::default()
        };
        #[cfg(target_os = "macos")]
        if checking {
            native.event_loop_builder = Some(Box::new(|b| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                b.with_activate_ignoring_other_apps(false);
            }));
        }
        let opts = opts.clone();
        eframe::run_native(
            NAME,
            native,
            Box::new(move |cc| Ok(Box::new(Root::new(cc, opts)))),
        )
    };
    // On Linux, OpenGL runs on the graphics chip the desktop itself uses and never waits for a
    // window that isn't on screen, such as one on another workspace.
    let first = match renderer.as_deref() {
        Some("gl") => Renderer::Glow,
        Some("wgpu") => Renderer::Wgpu,
        _ if cfg!(target_os = "linux") => Renderer::Glow,
        _ => Renderer::Wgpu,
    };
    let result = run(first);
    match result {
        Err(e) if renderer.is_none() => {
            eprintln!("Couldn't draw with {first}: {e}. Trying another way.");
            run(match first {
                Renderer::Glow => Renderer::Wgpu,
                Renderer::Wgpu => Renderer::Glow,
            })
        }
        r => r,
    }
}

/// The window icon: the same little house as in the top bar.
fn icon() -> egui::IconData {
    let n = 64i32;
    let mut rgba = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 - 31.5, y as f32 - 31.5);
            let roof = (-28.0..=-2.0).contains(&fy) && fx.abs() <= (fy + 28.0) * 1.12;
            let wall = (-4.0..=26.0).contains(&fy) && fx.abs() <= 22.0;
            let sign = (-8.0..=13.0).contains(&fx) && (fy - 6.0).abs() <= (13.0 - fx) * 0.62;
            rgba.extend(if sign && (roof || wall) {
                [255, 255, 255, 255]
            } else if roof || wall {
                [255, 0, 51, 255]
            } else {
                [0, 0, 0, 0]
            });
        }
    }
    egui::IconData {
        rgba,
        width: n as u32,
        height: n as u32,
    }
}

#[cfg(test)]
mod tests {
    /// A tag can be moved to other code by whoever owns it, an exact commit can't.
    #[test]
    fn releases_are_built_with_exact_versions_and_few_rights() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/.github/workflows");
        let mut seen = 0;
        for f in std::fs::read_dir(dir).unwrap() {
            let f = f.unwrap().path();
            let text = std::fs::read_to_string(&f).unwrap();
            for line in text.lines() {
                let line = line.trim().trim_start_matches("- ");
                if let Some(what) = line.strip_prefix("uses: ") {
                    let (_, version) = what.split_once('@').unwrap();
                    let (commit, name) = version.split_once(" # ").unwrap_or((version, ""));
                    let exact = commit.len() == 40 && commit.chars().all(|c| c.is_ascii_hexdigit());
                    assert!(exact && name.starts_with('v'), "{f:?}: {what}");
                    seen += 1;
                }
            }
            // Only the job that publishes may write, and it runs only for a version's tag.
            let (before, publish) = text.split_once("\n  publish:").unwrap_or((&text, ""));
            assert!(!before.contains(": write"), "{f:?}");
            assert_eq!(
                publish.matches(": write").count(),
                usize::from(!publish.is_empty())
            );
            assert!(publish.is_empty() || publish.contains("if: github.ref_type == 'tag'"));
            assert!(text.contains("\npermissions:"), "{f:?}");
        }
        assert!(seen > 0);
    }
}
