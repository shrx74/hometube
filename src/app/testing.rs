//! For trying the app out: pictures, made-up key presses and timings.

use super::App;
use super::{Options, LAUNCHED};
use crate::locks::Mutex;
use crate::util::MayFail;
use eframe::egui::{self, pos2, vec2, Key};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The picture a check asked for.
#[derive(Default)]
pub struct Shot {
    asked: bool,
    done: Arc<Mutex<Option<bool>>>,
}

impl Shot {
    /// Takes it once `frame` is late enough, then closes the window. True when it is saved.
    pub fn take(&mut self, ctx: &egui::Context, opts: &Options, frame: u64) -> bool {
        let Some(path) = opts.screenshot.clone() else {
            return false;
        };
        ctx.request_repaint();
        if frame >= opts.frames && !self.asked {
            self.asked = true;
            let done = self.done.clone();
            ctx.request_screenshot(move |img| {
                let [w, h] = img.resolution();
                let bytes: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
                if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                    std::fs::create_dir_all(dir)
                        .may_fail("saving the picture then says what is wrong");
                }
                let ok = image::save_buffer(
                    &path,
                    &bytes,
                    w as u32,
                    h as u32,
                    image::ExtendedColorType::Rgba8,
                );
                if let Err(e) = &ok {
                    eprintln!("The picture couldn't be saved: {e}");
                }
                *done.lock() = Some(ok.is_ok());
            });
        }
        let saved = self.done.lock().is_some();
        if saved {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        saved
    }
}

impl App {
    /// Remembers how long this frame took, and says when the first one and a video came.
    pub(super) fn note_timings(&mut self, began: Instant) {
        if self.trial.beats.is_empty() {
            if let Some(start) = LAUNCHED.get() {
                let ms = start.elapsed().as_millis();
                eprintln!("timings: first frame after {ms} ms");
            }
        }
        self.trial.beats.push((began, began.elapsed()));
        if let Some(asked) = self.playing.video_asked {
            let s = self.status();
            if s.loaded && s.pos > 0.0 {
                let ms = asked.elapsed().as_millis();
                eprintln!("timings: video plays after {ms} ms");
                self.playing.video_asked = None;
            }
        }
    }

    /// Prints how evenly the last frames came, leaving out the first second when enough remain.
    pub(super) fn say_timings(&self) {
        let from = self
            .trial
            .beats
            .first()
            .map(|b| b.0 + Duration::from_secs(1));
        let warm: Vec<_> = self
            .trial
            .beats
            .iter()
            .filter(|b| Some(b.0) >= from)
            .copied()
            .collect();
        let beats: &[(Instant, Duration)] = if warm.len() >= 2 {
            &warm
        } else {
            &self.trial.beats
        };
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let intervals_ms: Vec<f64> = beats.windows(2).map(|w| ms(w[1].0 - w[0].0)).collect();
        let draw_ms: Vec<f64> = beats.iter().map(|b| ms(b.1)).collect();
        eprintln!("{}", timing_summary(&intervals_ms, &draw_ms));
        if intervals_ms.is_empty() {
            return;
        }
        let mut worst: Vec<_> = beats
            .windows(2)
            .map(|w| (ms(w[1].0 - w[0].0), ms(w[0].1), ms(w[0].0 - beats[0].0)))
            .collect();
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (gap, own, when) in worst.iter().take(6) {
            eprintln!(
                "  {gap:.1} ms gap, {own:.1} ms ui draw, at {:.2} s",
                when / 1000.0
            );
        }
    }

    pub(super) fn take_shot(&mut self, ctx: &egui::Context) {
        if self.trial.shot.take(ctx, &self.opts, self.frame)
            && self.opts.timings
            && !self.trial.beats.is_empty()
        {
            self.say_timings();
            self.trial.beats.clear();
        }
    }
}

/// Turns one rehearsed step into the events a mouse or keyboard would make.
pub fn rehearse(step: &str) -> Vec<egui::Event> {
    let mut words = step.split_whitespace();
    let what = words.next().unwrap_or("");
    let rest: Vec<&str> = words.collect();
    let at = || {
        let n = |i: usize| rest.get(i).and_then(|w| w.parse().ok()).unwrap_or(0.0);
        pos2(n(0), n(1))
    };
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    let button = |pressed| egui::Event::PointerButton {
        pos: at(),
        button: if what.starts_with("middle-") {
            egui::PointerButton::Middle
        } else if what.starts_with("right-") {
            egui::PointerButton::Secondary
        } else {
            egui::PointerButton::Primary
        },
        pressed,
        modifiers: if what.starts_with("ctrl-") {
            ctrl
        } else {
            Default::default()
        },
    };
    // Ctrl stays down until the next step that goes without it.
    let mods = egui::Event::ModifiersChanged(if what.starts_with("ctrl-") {
        ctrl
    } else {
        Default::default()
    });
    match what {
        "move" => vec![mods, egui::Event::PointerMoved(at())],
        "down" | "middle-down" | "ctrl-down" | "right-down" => {
            vec![mods, egui::Event::PointerMoved(at()), button(true)]
        }
        "up" | "middle-up" | "ctrl-up" | "right-up" => {
            vec![mods, egui::Event::PointerMoved(at()), button(false)]
        }
        "type" => vec![egui::Event::Text(rest.join(" "))],
        // "wheel -1" is one notch down; "pan -20" moves two fingers, "swipe 40" sideways; "land"
        // and "lift" are the fingers coming and going.
        "wheel" | "pan" | "swipe" | "land" | "lift" => vec![egui::Event::MouseWheel {
            unit: if what == "wheel" {
                egui::MouseWheelUnit::Line
            } else {
                egui::MouseWheelUnit::Point
            },
            delta: if what == "swipe" {
                vec2(at().x, 0.0)
            } else {
                vec2(0.0, at().x)
            },
            phase: match what {
                "land" => egui::TouchPhase::Start,
                "lift" => egui::TouchPhase::End,
                _ => egui::TouchPhase::Move,
            },
            source: egui::MouseWheelSource::Unknown,
            modifiers: Default::default(),
        }],
        // "hold Space" and "release Space"; holding it again is the keyboard repeating it.
        "key" | "shift" | "ctrl" | "ctrl-shift" | "hold" | "release" => rest
            .first()
            .and_then(|k| Key::from_name(k))
            .map(|key| {
                let modifiers = if what == "shift" {
                    egui::Modifiers::SHIFT
                } else if what == "ctrl" {
                    ctrl
                } else if what == "ctrl-shift" {
                    ctrl | egui::Modifiers::SHIFT
                } else {
                    egui::Modifiers::NONE
                };
                [true, false]
                    .into_iter()
                    .filter(|down| what != if *down { "release" } else { "hold" })
                    .map(|pressed| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Formats frame-interval percentiles, dropped-frame counts, and UI draw durations.
fn timing_summary(intervals_ms: &[f64], draw_ms: &[f64]) -> String {
    let frames = draw_ms.len().max(if intervals_ms.is_empty() {
        0
    } else {
        intervals_ms.len() + 1
    });
    if intervals_ms.is_empty() || frames < 2 {
        return format!("timings: {frames} frames (need at least 2 frames for intervals)");
    }
    let mut sorted_intervals = intervals_ms.to_vec();
    sorted_intervals.sort_by(f64::total_cmp);
    let pct = |sorted: &[f64], p: f64| {
        sorted[((sorted.len() - 1) as f64 * p).clamp(0.0, (sorted.len() - 1) as f64) as usize]
    };
    let p50 = pct(&sorted_intervals, 0.50);
    let p95 = pct(&sorted_intervals, 0.95);
    let p99 = pct(&sorted_intervals, 0.99);
    let max = pct(&sorted_intervals, 1.00);
    let dropped_60 = intervals_ms.iter().filter(|&&ms| ms > 16.7).count();
    let dropped_30 = intervals_ms.iter().filter(|&&ms| ms > 33.3).count();

    let (draw_mean, draw_p95, draw_p99) = if draw_ms.is_empty() {
        (0.0, 0.0, 0.0)
    } else {
        let mut sorted_draw = draw_ms.to_vec();
        sorted_draw.sort_by(f64::total_cmp);
        let mean = sorted_draw.iter().sum::<f64>() / sorted_draw.len() as f64;
        (mean, pct(&sorted_draw, 0.95), pct(&sorted_draw, 0.99))
    };

    format!(
        "timings: {frames} frames | interval p50 {p50:.2} ms, p95 {p95:.2} ms, p99 {p99:.2} ms, max {max:.2} ms | dropped >16.7ms (60 fps): {dropped_60}, >33.3ms (30 fps): {dropped_30} | ui draw mean {draw_mean:.2} ms, p95 {draw_p95:.2} ms, p99 {draw_p99:.2} ms"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing_summary_handles_fewer_than_two_frames() {
        let empty = timing_summary(&[], &[]);
        assert!(empty.contains("0 frames"), "got: {empty}");
        assert!(empty.contains("at least 2 frames"), "got: {empty}");

        let one = timing_summary(&[], &[4.2]);
        assert!(one.contains("1 frames"), "got: {one}");
        assert!(one.contains("at least 2 frames"), "got: {one}");
    }

    #[test]
    fn timing_summary_formats_percentiles_drops_and_draw_times() {
        // 100 intervals (101 frames): 1..=100 ms, so p50=50, p95=95, p99=99, max=100.
        // >16.7ms: 17..=100 => 84 dropped; >33.3ms: 34..=100 => 67 dropped.
        let intervals: Vec<f64> = (1..=100).map(f64::from).collect();
        // 101 draw durations: 0..=10.0 ms in 0.1 ms steps => mean=5.00, p95=9.50.
        let draws: Vec<f64> = (0..=100).map(|i| i as f64 * 0.1).collect();
        let s = timing_summary(&intervals, &draws);
        assert!(s.contains("101 frames"), "got: {s}");
        assert!(
            s.contains("p50 50.00 ms, p95 95.00 ms, p99 99.00 ms, max 100.00 ms"),
            "got: {s}"
        );
        assert!(
            s.contains("dropped >16.7ms (60 fps): 84, >33.3ms (30 fps): 67"),
            "got: {s}"
        );
        assert!(s.contains("ui draw mean 5.00 ms, p95 9.50 ms"), "got: {s}");
    }
}
