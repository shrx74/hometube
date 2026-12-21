//! Smooth scrolling. Mouse wheel notches become one continuous glide, and a flick on the
//! touchpad keeps rolling after the fingers lift, which Linux leaves to each program.

use eframe::egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2};
use std::collections::VecDeque;

/// How far one notch of the wheel moves the page, as in web browsers.
const NOTCH: f32 = 120.0;
/// Wayland reports the fingers' own movement; browsers on Linux move the page 3.5 times that.
const TOUCHPAD: f32 = 3.5;
/// How briskly the glide catches up with the wheel.
const SPRING: f32 = 34.0;
/// How long a flick rolls, in seconds until about a third of the speed is left.
const ROLL: f32 = 0.45;

pub struct Scroller {
    /// The person's own setting: 1 is normal.
    pub pace: f32,
    last: Option<f64>,
    /// What the wheel asked for and the page hasn't covered yet, and how fast it is moving.
    left: Vec2,
    speed: Vec2,
    /// Speed of a flick after the fingers have lifted.
    fling: Vec2,
    recent: VecDeque<(f64, Vec2)>,
    touching: bool,
    open: bool,
}

impl Default for Scroller {
    fn default() -> Self {
        Self {
            pace: 1.0,
            last: None,
            left: Vec2::ZERO,
            speed: Vec2::ZERO,
            fling: Vec2::ZERO,
            recent: VecDeque::new(),
            touching: false,
            open: false,
        }
    }
}

impl Scroller {
    /// True while the page is still moving by itself.
    pub fn moving(&self) -> bool {
        self.left != Vec2::ZERO || self.fling != Vec2::ZERO || self.open && !self.touching
    }

    fn stop(&mut self) {
        self.left = Vec2::ZERO;
        self.speed = Vec2::ZERO;
        self.fling = Vec2::ZERO;
    }

    /// The speed of the fingers just before they lifted.
    fn flick(&self, now: f64) -> Vec2 {
        let near = |t: f64| now - t < 0.1;
        let Some(first) = self.recent.iter().find(|(t, _)| near(*t)) else {
            return Vec2::ZERO;
        };
        let sum = self
            .recent
            .iter()
            .filter(|(t, _)| near(*t))
            .fold(Vec2::ZERO, |a, (_, d)| a + *d);
        let mut v = sum / ((now - first.0) as f32).max(0.03);
        // A mostly straight flick rolls straight.
        if v.y.abs() > v.x.abs() * 2.0 {
            v.x = 0.0;
        } else if v.x.abs() > v.y.abs() * 2.0 {
            v.y = 0.0;
        }
        if v.length() < 90.0 {
            Vec2::ZERO
        } else {
            v.clamp(Vec2::splat(-14000.0), Vec2::splat(14000.0))
        }
    }

    /// Replaces the scroll events of this frame with this frame's share of the movement.
    pub fn frame(&mut self, now: f64, events: &mut Vec<Event>) {
        let resting = !self.moving();
        let gap = self.last.map_or(0.0, |l| (now - l) as f32);
        self.last = Some(now);
        // After a rest the time since the last frame says nothing about the movement.
        let dt = if resting {
            1.0 / 120.0
        } else {
            gap.clamp(0.0, 0.05)
        };

        let mut out = Vec2::ZERO;
        events.retain(|e| {
            let (unit, mut delta, phase, m) = match e {
                // Already smooth: our own from a frame that wasn't drawn because the window was
                // hidden, or from a system that does all this itself.
                Event::MouseWheel {
                    source: MouseWheelSource::Trackpad | MouseWheelSource::Momentum,
                    ..
                } => return true,
                Event::MouseWheel {
                    unit,
                    delta,
                    phase,
                    modifiers,
                    ..
                } => (*unit, *delta, *phase, *modifiers),
                Event::PointerButton { pressed: true, .. } | Event::Key { pressed: true, .. } => {
                    self.stop();
                    return true;
                }
                _ => return true,
            };
            if m.ctrl || m.command {
                return true;
            }
            if m.shift && delta.x == 0.0 {
                delta = Vec2::new(delta.y, 0.0);
            }
            if unit == MouseWheelUnit::Point {
                delta *= TOUCHPAD * self.pace;
                self.left = Vec2::ZERO;
                self.speed = Vec2::ZERO;
                match phase {
                    TouchPhase::Start => {
                        self.fling = Vec2::ZERO;
                        self.recent.clear();
                        self.touching = true;
                    }
                    TouchPhase::Move => self.fling = Vec2::ZERO,
                    TouchPhase::End => {
                        self.touching = false;
                        self.fling = self.flick(now);
                        self.recent.clear();
                    }
                    TouchPhase::Cancel => {
                        self.touching = false;
                        self.recent.clear();
                    }
                }
                if delta != Vec2::ZERO && phase != TouchPhase::End {
                    self.recent.push_back((now, delta));
                    if self.recent.len() > 64 {
                        self.recent.pop_front();
                    }
                }
                out += delta;
            } else {
                self.fling = Vec2::ZERO;
                self.touching = false;
                let step = delta
                    * if unit == MouseWheelUnit::Page {
                        600.0
                    } else {
                        NOTCH
                    };
                for d in 0..2 {
                    // Turning the wheel the other way answers at once.
                    if step[d] * self.left[d] < 0.0 {
                        self.left[d] = 0.0;
                        self.speed[d] = 0.0;
                    }
                    // Spinning the wheel fast covers more ground per notch.
                    let hurry = 1.0 + (self.left[d].abs() / NOTCH * 0.3).min(2.0);
                    self.left[d] += step[d] * self.pace * hurry;
                }
            }
            false
        });

        for d in 0..2 {
            if self.left[d] != 0.0 {
                // A critically damped spring: starts gently, never overshoots.
                let (x, v) = (-self.left[d], self.speed[d]);
                let k = v + SPRING * x;
                let e = (-SPRING * dt).exp();
                let to = (x + k * dt) * e;
                self.speed[d] = (v - SPRING * k * dt) * e;
                if to.abs() < 0.25 && self.speed[d].abs() < 12.0 || to * x < 0.0 {
                    out[d] += self.left[d];
                    self.left[d] = 0.0;
                    self.speed[d] = 0.0;
                } else {
                    out[d] += to - x;
                    self.left[d] = -to;
                }
            }
        }
        if self.fling != Vec2::ZERO {
            let keep = (-dt / ROLL).exp();
            out += self.fling * ROLL * (1.0 - keep);
            self.fling *= keep;
            if self.fling.length() < 12.0 {
                self.fling = Vec2::ZERO;
            }
        }

        let mut send = |phase, delta| {
            events.push(Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta,
                phase,
                source: MouseWheelSource::Trackpad,
                modifiers: Modifiers::NONE,
            })
        };
        let coasting = self.left != Vec2::ZERO || self.fling != Vec2::ZERO;
        if out != Vec2::ZERO {
            if !self.open {
                self.open = true;
                send(TouchPhase::Start, Vec2::ZERO);
            }
            send(TouchPhase::Move, out);
        } else if self.open && !self.touching && !coasting {
            self.open = false;
            send(TouchPhase::End, Vec2::ZERO);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wheel(unit: MouseWheelUnit, y: f32, phase: TouchPhase) -> Event {
        Event::MouseWheel {
            unit,
            delta: Vec2::new(0.0, y),
            phase,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        }
    }

    /// Runs frames until the page rests and returns each frame's movement.
    fn run(s: &mut Scroller, t: &mut f64, first: Event, hz: f64) -> Vec<f32> {
        let mut moves = Vec::new();
        let mut events = vec![first];
        for _ in 0..2000 {
            s.frame(*t, &mut events);
            *t += 1.0 / hz;
            moves.push(
                events
                    .drain(..)
                    .map(|e| match e {
                        Event::MouseWheel { delta, .. } => delta.y,
                        _ => 0.0,
                    })
                    .sum(),
            );
            if !s.moving() {
                break;
            }
        }
        moves
    }

    #[test]
    fn a_notch_glides_the_whole_way_at_any_refresh_rate() {
        for hz in [60.0, 144.0, 240.0] {
            let (mut s, mut t) = (Scroller::default(), 5.0);
            let notch = wheel(MouseWheelUnit::Line, -1.0, TouchPhase::Move);
            let m = run(&mut s, &mut t, notch, hz);
            assert!((m.iter().sum::<f32>() + NOTCH).abs() < 0.1, "{hz}: {m:?}");
            assert!(m.iter().all(|d| *d <= 0.0), "never goes back");
            assert!(m.iter().all(|d| d.abs() < NOTCH * 0.4), "never jumps");
            assert!(t - 5.0 < 0.6, "settles quickly");
        }
    }

    #[test]
    fn a_flick_rolls_on_and_a_rested_finger_does_not() {
        for (pause, rolls) in [(0.008, true), (0.3, false)] {
            let (mut s, mut t) = (Scroller::default(), 5.0);
            for i in 0..10 {
                let phase = if i == 0 {
                    TouchPhase::Start
                } else {
                    TouchPhase::Move
                };
                s.frame(t, &mut vec![wheel(MouseWheelUnit::Point, -10.0, phase)]);
                t += 0.008;
            }
            t += pause;
            let lift = wheel(MouseWheelUnit::Point, 0.0, TouchPhase::End);
            let m = run(&mut s, &mut t, lift, 240.0);
            let far = -m.iter().sum::<f32>();
            assert_eq!(far > 150.0, rolls, "{far}");
            assert!(!s.moving());
        }
    }

    #[test]
    fn events_kept_from_a_hidden_window_dont_grow() {
        let mut s = Scroller::default();
        let mut kept = vec![wheel(MouseWheelUnit::Point, -10.0, TouchPhase::Move)];
        s.frame(1.0, &mut kept);
        let once = kept.clone();
        s.touching = true;
        s.frame(1.25, &mut kept);
        assert_eq!(kept, once);
    }

    #[test]
    fn a_press_stops_the_roll() {
        let mut s = Scroller {
            fling: Vec2::new(0.0, -3000.0),
            ..Default::default()
        };
        s.frame(
            1.0,
            &mut vec![Event::PointerButton {
                pos: Default::default(),
                button: eframe::egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!s.moving());
    }
}
