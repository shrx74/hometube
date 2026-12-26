//! "Stats for nerds": what the video engine says about the video that plays, over the picture.

use super::player::WHITE;
use super::Mode;
use crate::app::App;
use crate::mpv::Facts;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Role, Sense, Ui, Vec2};
use egui_material_icons::icons::*;
use std::time::Duration;

/// How often the numbers change. Faster than this nobody can read them.
const EVERY: Duration = Duration::from_millis(500);
const LINE: f32 = 20.0;
const NAMES: f32 = 128.0;

/// What HomeTube knows itself, besides what the engine says.
struct Known<'a> {
    id: &'a str,
    from: &'a str,
    /// How many pixels of the screen the picture covers.
    room: Vec2,
    speed: f32,
    volume: f32,
}

/// The lines, with a name and what it is. What isn't known has none.
fn lines(known: &Known<'_>, f: &Facts) -> Vec<(&'static str, String)> {
    let word = |name: &str| f.get(name).map(String::as_str).filter(|v| !v.is_empty());
    let number = |name: &str| {
        let n = word(name)?.parse::<f64>().ok()?;
        (n.is_finite() && n > 0.0).then_some(n)
    };
    let count = |name: &str| number(name).unwrap_or(0.0) as u64;
    let both = |a: Option<String>, b: Option<String>| match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} / {b}")),
        (a, b) => a.or(b),
    };
    let rate = |name: &str| number(name).map(bits);

    let size = number("video-params/w").zip(number("video-params/h"));
    let size = size.map(|(w, h)| match number("container-fps") {
        Some(fps) => format!("{w:.0}×{h:.0} @ {:.0} fps", fps),
        None => format!("{w:.0}×{h:.0}"),
    });
    let sound = number("audio-params/samplerate").map(|hz| {
        let channels = word("audio-params/hr-channels").unwrap_or_default();
        format!("{:.1} kHz {channels}", hz / 1000.0)
            .trim_end()
            .into()
    });
    let decoder = size.as_ref().map(|_| match word("hwdec-current") {
        None | Some("no") => "Software".into(),
        Some(how) => format!("Hardware ({how})"),
    });
    let color = both(
        word("video-params/colormatrix").map(Into::into),
        word("video-params/gamma").map(Into::into),
    );
    let all = [
        ("Video ID", Some(known.id.to_string())),
        ("Source", Some(known.from.to_string())),
        (
            "Viewport",
            Some(format!("{:.0}×{:.0}", known.room.x, known.room.y)),
        ),
        ("Resolution", size.clone()),
        (
            "Codecs",
            both(
                word("video-format").map(Into::into),
                word("audio-codec-name").map(Into::into),
            ),
        ),
        (
            "Bitrate",
            both(rate("video-bitrate"), rate("audio-bitrate")),
        ),
        ("Decoder", decoder),
        (
            "Dropped frames",
            size.map(|_| {
                let dropped = count("frame-drop-count") + count("decoder-frame-drop-count");
                dropped.to_string()
            }),
        ),
        ("Color", color),
        ("Audio", sound),
        (
            "Volume / speed",
            Some(format!("{:.0}% / {}x", known.volume * 100.0, known.speed)),
        ),
        (
            "Connection speed",
            number("cache-speed").map(|b| bits(b * 8.0)),
        ),
        (
            "Buffer",
            number("demuxer-cache-duration").map(|s| format!("{s:.1} s")),
        ),
    ];
    all.into_iter()
        .filter_map(|(name, what)| Some((name, what?)))
        .collect()
}

fn bits(n: f64) -> String {
    if n >= 1e6 {
        format!("{:.1} Mbps", n / 1e6)
    } else {
        format!("{:.0} kbps", n / 1e3)
    }
}

impl App {
    /// The right mouse button on the picture. Returns whether its menu is open.
    pub(super) fn picture_menu(&mut self, surface: &egui::Response) -> bool {
        let pal = self.pal;
        let on = self.playing.screen.nerds;
        let menu = egui::Popup::context_menu(surface)
            .frame(menu_frame(&pal))
            .width(220.0);
        let open = menu.is_open();
        menu.show(|ui| {
            ui.set_width(220.0);
            if check_line(ui, "Stats for nerds", None, on, &pal) {
                self.playing.screen.nerds = !on;
                ui.close();
            }
        });
        open
    }

    pub(super) fn nerd_stats(&mut self, ui: &mut Ui, rect: Rect, mode: Mode, now: f64) {
        if !self.playing.screen.nerds || matches!(mode, Mode::Mini | Mode::Short) {
            return;
        }
        let (Some(w), Some(e)) = (&self.playing.watch, &self.playing.engine) else {
            return;
        };
        if (now - self.playing.screen.nerds_at).abs() >= EVERY.as_secs_f64() {
            self.playing.screen.nerds_at = now;
            e.ask_facts();
        }
        ui.ctx().request_repaint_after(EVERY);
        let from = if w.is_local {
            "This computer"
        } else if w
            .current
            .as_ref()
            .is_some_and(|q| crate::net::is_youtube(&q.url))
        {
            "YouTube"
        } else {
            "Video server"
        };
        let s = &self.store.data.settings;
        let known = Known {
            id: &w.video.id,
            from,
            room: rect.size() * ui.ctx().pixels_per_point(),
            speed: s.speed,
            volume: if s.muted { 0.0 } else { s.volume },
        };
        let all = lines(&known, &e.facts());

        // As much as fits: the buttons at the bottom stay free.
        let fits = ((rect.height() - 24.0 - 96.0) / LINE).max(3.0) as usize;
        let all = &all[..all.len().min(fits)];
        let size = vec2(
            380.0_f32.min(rect.width() - 24.0),
            all.len() as f32 * LINE + 20.0,
        );
        let area = Rect::from_min_size(rect.min + vec2(12.0, 12.0), size);
        let said: Vec<String> = all.iter().map(|(n, v)| format!("{n}: {v}")).collect();
        ui.interact(area, ui.scope_id().with("nerds"), Sense::hover())
            .named(Role::Label, None, &said.join(", "));
        ui.painter()
            .rect_filled(area, round(8.0), Color32::from_black_alpha(190));
        let mut y = area.top() + 10.0;
        for (name, what) in all {
            let middle = y + LINE / 2.0;
            ui.painter().text(
                pos2(area.left() + NAMES - 8.0, middle),
                Align2::RIGHT_CENTER,
                name,
                medium(12.0),
                Color32::from_white_alpha(170),
            );
            let look = spec(regular(12.0), WHITE, size.x - NAMES - 40.0, 1, LINE);
            text(ui.painter(), pos2(area.left() + NAMES + 4.0, y), what, look);
            y += LINE;
        }
        let at = pos2(area.right() - 18.0, area.top() + 18.0);
        if icon_button(ui, at, ICON_CLOSE, &Pal::new(true), "Close stats").clicked() {
            self.playing.screen.nerds = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KNOWN: Known<'_> = Known {
        id: "demo0000001",
        from: "Video server",
        room: vec2(1280.0, 720.0),
        speed: 1.25,
        volume: 0.8,
    };

    #[test]
    fn what_the_engine_says_becomes_lines_people_can_read() {
        let said = [
            ("video-params/w", "1920"),
            ("video-params/h", "1080"),
            ("container-fps", "59.940060"),
            ("video-format", "vp9"),
            ("audio-codec-name", "opus"),
            ("video-bitrate", "2412000"),
            ("audio-bitrate", "128300"),
            ("hwdec-current", "vaapi"),
            ("frame-drop-count", "2"),
            ("decoder-frame-drop-count", "1"),
            ("cache-speed", "1000000"),
            ("demuxer-cache-duration", "24.31"),
        ];
        let f: Facts = said.map(|(n, v)| (n, v.to_string())).into_iter().collect();
        let all = lines(&KNOWN, &f);
        let get = |name: &str| all.iter().find(|l| l.0 == name).map(|l| l.1.as_str());
        assert_eq!(get("Resolution"), Some("1920×1080 @ 60 fps"));
        assert_eq!(get("Codecs"), Some("vp9 / opus"));
        assert_eq!(get("Bitrate"), Some("2.4 Mbps / 128 kbps"));
        assert_eq!(get("Decoder"), Some("Hardware (vaapi)"));
        assert_eq!(get("Dropped frames"), Some("3"));
        assert_eq!(get("Connection speed"), Some("8.0 Mbps"));
        assert_eq!(get("Buffer"), Some("24.3 s"));
        assert_eq!(get("Volume / speed"), Some("80% / 1.25x"));
    }

    #[test]
    fn what_is_not_known_yet_is_left_out() {
        let mut f = Facts::default();
        let names = |f: &Facts| -> Vec<&str> { lines(&KNOWN, f).iter().map(|l| l.0).collect() };
        let first = names(&f);
        assert_eq!(first, ["Video ID", "Source", "Viewport", "Volume / speed"]);
        f.insert("video-bitrate", "nan".into());
        f.insert("cache-speed", String::new());
        assert_eq!(names(&f), first);
    }

    #[test]
    fn it_opens_with_the_right_button_and_closes_again() {
        use crate::app::robot::{Mood, Robot};
        use crate::widgets::Route;
        let mut r = Robot::new(Mood::Fine);
        r.go(Route::Watch("demo0000001".into()));
        r.until("the video is there", |r| r.app.playing.watch.is_some());
        assert!(!r.app.playing.screen.nerds, "only for who asks");
        let at = r.find("The video: play or pause").unwrap().rect.center();
        let press = |r: &mut Robot, button| {
            for pressed in [true, false] {
                r.frame(vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
            r.frames(3);
        };
        press(&mut r, egui::PointerButton::Secondary);
        assert!(r.find("Stats for nerds").is_some());
        r.press("Stats for nerds");
        assert!(r.app.playing.screen.nerds && r.find("Stats for nerds").is_none());
    }
}
