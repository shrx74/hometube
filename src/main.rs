#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![cfg_attr(
    test,
    allow(
        clippy::let_underscore_must_use,
        reason = "clearing up after a test may fail; the app itself is still checked without tests"
    )
)]

mod ahead;
mod alerts;
mod api;
mod app;
mod backups;
mod bidi;
mod bridge;
mod bring;
mod careful;
mod chat;
mod db;
mod dearrow;
mod discord;
mod downloads;
mod downloads_ui;
mod extension;
mod focus;
#[cfg(test)]
mod fuzz;
mod images;
mod import;
mod kept;
mod keys;
#[cfg(test)]
mod killed;
mod limits;
mod live;
mod lock;
mod locks;
mod media;
mod motion;
mod mpv;
mod names;
mod net;
mod notes;
mod one;
mod options;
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
mod tray;
mod updates;
mod util;
mod vault;
mod watch;
#[cfg(target_os = "linux")]
mod wayland;
mod widgets;
mod window;
mod windows;

use app::{Options, NAME};
use eframe::{egui, Renderer};
use lock::Root;
use options::{Start, Stop, HELP};
use std::path::Path;
use util::MayFail;

fn main() -> eframe::Result {
    net::drop_exceptions();
    app::LAUNCHED
        .set(std::time::Instant::now())
        .may_fail("nobody else sets it");
    let start = match options::read(std::env::args_os().skip(1)) {
        Ok(start) => start,
        Err(Stop::Help) => {
            println!("{HELP}");
            return Ok(());
        }
        Err(Stop::Unknown(what)) => {
            eprintln!("Unknown option {what}\n\n{HELP}");
            std::process::exit(2);
        }
    };
    let dir = start.dir();
    if start.server_files {
        write_server_files(&dir);
        return Ok(());
    }
    if start.plain {
        if one::start(&dir, start.opts.open.as_deref()) {
            return Ok(());
        }
    } else if !start.opts.read_only() {
        one::start_beside(&dir);
    }

    let viewport = || viewport(&start, &dir);
    let first = first_renderer(start.renderer.as_deref(), cfg!(target_os = "linux"));
    match open(&start.opts, viewport, first) {
        Err(e) if start.renderer.is_none() => {
            eprintln!("Couldn't draw with {first}: {e}. Trying another way.");
            open(&start.opts, viewport, other_renderer(first))
        }
        r => r,
    }
}

/// Writes the server's Docker setup and says where it is. Ends the program if that fails.
fn write_server_files(dir: &Path) {
    let helper = server::Helper::new(dir);
    if let Err(e) = helper.write_files() {
        eprintln!("The setup file couldn't be saved: {e}");
        std::process::exit(1);
    }
    println!("{}", helper.dir.display());
}

/// How big the window is at first, and whether it fills the screen: as last time, unless this
/// start said otherwise.
fn first_size(given: Option<[f32; 2]>, last: Option<window::Geometry>) -> ([f32; 2], bool) {
    match (given, last) {
        (Some(size), _) => (size, false),
        (None, Some(g)) => ([g.w, g.h], g.maximized),
        (None, None) => ([1440.0, 900.0], false),
    }
}

fn viewport(start: &Start, dir: &Path) -> egui::ViewportBuilder {
    let checking = start.opts.screenshot.is_some();
    // A check always gets the same size.
    let last = (!checking).then(|| window::load(dir)).flatten();
    let (size, maximized) = first_size(start.size, last);
    let viewport = egui::ViewportBuilder::default()
        .with_title(NAME)
        .with_app_id("hometube")
        .with_inner_size(size)
        .with_min_inner_size([560f32.min(size[0]), 420f32.min(size[1])])
        .with_maximized(maximized)
        .with_icon(icon());
    if !checking || start.opts.visible {
        return viewport;
    }
    let viewport = viewport.with_active(false);
    if cfg!(windows) {
        viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom)
    } else {
        viewport
    }
}

/// On Linux, OpenGL runs on the graphics chip the desktop itself uses and never waits for a
/// window that isn't on screen, such as one on another workspace.
fn first_renderer(wanted: Option<&str>, linux: bool) -> Renderer {
    match wanted {
        Some("gl") => Renderer::Glow,
        Some("wgpu") => Renderer::Wgpu,
        _ if linux => Renderer::Glow,
        _ => Renderer::Wgpu,
    }
}

fn other_renderer(first: Renderer) -> Renderer {
    match first {
        Renderer::Glow => Renderer::Wgpu,
        Renderer::Wgpu => Renderer::Glow,
    }
}

/// Opens the window and stays until it is closed. Closed to the tray, it can be opened again.
fn open(
    opts: &Options,
    viewport: impl Fn() -> egui::ViewportBuilder,
    renderer: Renderer,
) -> eframe::Result {
    let slot = tray::Slot::default();
    let mut ctx = None;
    loop {
        let native = native_options(opts, viewport(), renderer);
        let (opts, mine) = (opts.clone(), slot.clone());
        let done = eframe::run_native_ext(
            NAME,
            native,
            ctx.take(),
            Box::new(move |cc| {
                let root = mine.fill(cc, || Root::new(cc, opts));
                Ok(Box::new(windows::Program::new(root)))
            }),
        );
        if done.is_err() {
            slot.give_up();
            return done;
        }
        ctx = slot.rest();
        if ctx.is_none() {
            return Ok(());
        }
    }
}

fn native_options(
    #[cfg_attr(
        not(target_os = "macos"),
        expect(unused_variables, reason = "only macOS asks")
    )]
    opts: &Options,
    viewport: egui::ViewportBuilder,
    renderer: Renderer,
) -> eframe::NativeOptions {
    #[cfg_attr(
        not(target_os = "macos"),
        expect(unused_mut, reason = "only macOS changes it")
    )]
    let mut native = eframe::NativeOptions {
        viewport,
        renderer,
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    if opts.screenshot.is_some() {
        native.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }
    native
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
    use super::*;

    #[test]
    fn a_window_opens_as_it_was_left_unless_told_otherwise() {
        let last = Some(window::Geometry {
            w: 1200.0,
            h: 800.0,
            maximized: true,
        });
        assert_eq!(first_size(None, last), ([1200.0, 800.0], true));
        assert_eq!(
            first_size(Some([700.0, 500.0]), last),
            ([700.0, 500.0], false)
        );
        assert_eq!(first_size(None, None), ([1440.0, 900.0], false));
    }

    #[test]
    fn there_is_always_another_way_to_draw() {
        assert_eq!(first_renderer(None, true), Renderer::Glow);
        assert_eq!(first_renderer(None, false), Renderer::Wgpu);
        assert_eq!(first_renderer(Some("wgpu"), true), Renderer::Wgpu);
        assert_eq!(first_renderer(Some("nonsense"), true), Renderer::Glow);
        for r in [Renderer::Glow, Renderer::Wgpu] {
            assert_ne!(other_renderer(r), r);
        }
    }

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
            // The release itself, and the two that a signed proof of where it was built needs.
            let may: Vec<&str> = (publish.lines().map(str::trim))
                .filter(|l| l.ends_with(": write"))
                .collect();
            let all = ["contents: write", "id-token: write", "attestations: write"];
            assert_eq!(
                may,
                if publish.is_empty() {
                    &[][..]
                } else {
                    &all[..]
                }
            );
            assert!(publish.is_empty() || publish.contains("if: github.ref_type == 'tag'"));
            assert!(text.contains("\npermissions:"), "{f:?}");
        }
        assert!(seen > 0);
    }
}
