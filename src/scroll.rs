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
/// Fingers report at their own pace, which isn't the screen's: some frames would get two
/// reports and others none. Each movement is spread over about this many seconds instead.
const EVEN: f32 = 0.011;

pub struct Scroller {
    /// The person's own setting: 1 is normal.
    pub pace: f32,
    last: Option<f64>,
    /// What the wheel asked for and the page hasn't covered yet, and how fast it is moving.
    left: Vec2,
    speed: Vec2,
    /// Movement of the fingers that the page hasn't made yet.
    finger: Vec2,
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
            finger: Vec2::ZERO,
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
        self.left != Vec2::ZERO
            || self.finger != Vec2::ZERO
            || self.fling != Vec2::ZERO
            || self.open && !self.touching
    }

    fn stop(&mut self) {
        self.left = Vec2::ZERO;
        self.speed = Vec2::ZERO;
        self.finger = Vec2::ZERO;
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
                        self.finger = Vec2::ZERO;
                        self.recent.clear();
                    }
                }
                if delta != Vec2::ZERO && phase != TouchPhase::End {
                    self.recent.push_back((now, delta));
                    if self.recent.len() > 64 {
                        self.recent.pop_front();
                    }
                }
                for d in 0..2 {
                    // Turning round answers at once.
                    if delta[d] * self.finger[d] < 0.0 {
                        self.finger[d] = 0.0;
                    }
                }
                self.finger += delta;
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
        if self.finger != Vec2::ZERO {
            let part = self.finger * (1.0 - (-dt / EVEN).exp());
            self.finger -= part;
            out += part;
            if self.finger.length() < 0.4 {
                out += std::mem::take(&mut self.finger);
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
        let coasting =
            self.left != Vec2::ZERO || self.finger != Vec2::ZERO || self.fling != Vec2::ZERO;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeDir {
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, Default)]
enum SwipeState {
    #[default]
    Idle,
    Pending {
        accum: Vec2,
        last: f64,
    },
    Tracking {
        dir: SwipeDir,
        offset: f32,
        last: f64,
    },
    SpringBack {
        dir: SwipeDir,
        offset: f32,
    },
    LockedOut {
        last: f64,
    },
}

/// Two-finger horizontal swipe navigation with axis lock, rubber-band drag, and spring-back.
#[derive(Default)]
pub struct SwipeNav {
    state: SwipeState,
    last_now: Option<f64>,
    /// The system says when fingers land and lift. Without that, a pause has to do for lifting.
    phased: bool,
}

impl SwipeNav {
    const LOCK_DIST: f32 = 14.0;
    const TRIGGER: f32 = 110.0;
    const MAX_PULL: f32 = 160.0;
    const IDLE_TIMEOUT: f64 = 0.22;
    const PENDING_TIMEOUT: f64 = 0.28;

    pub fn moving(&self) -> bool {
        matches!(
            self.state,
            SwipeState::Tracking { .. } | SwipeState::SpringBack { .. }
        )
    }

    pub fn active(&self) -> bool {
        matches!(self.state, SwipeState::Tracking { .. })
    }

    pub fn cancel(&mut self) {
        self.state = SwipeState::Idle;
    }

    pub fn indicator(&self) -> Option<(SwipeDir, f32, bool)> {
        match self.state {
            SwipeState::Tracking { dir, offset, .. } | SwipeState::SpringBack { dir, offset } => {
                Some((
                    dir,
                    (offset / Self::TRIGGER).clamp(0.0, 1.35),
                    offset >= Self::TRIGGER,
                ))
            }
            _ => None,
        }
    }

    pub fn frame(
        &mut self,
        now: f64,
        events: &mut Vec<Event>,
        allowed: bool,
        can_back: bool,
        can_forward: bool,
    ) -> Option<SwipeDir> {
        let dt = self
            .last_now
            .map_or(1.0 / 120.0, |l| (now - l) as f32)
            .clamp(0.0, 0.05);
        self.last_now = Some(now);

        if let SwipeState::SpringBack { dir, offset } = self.state {
            let next = offset * (-dt * 16.0).exp();
            self.state = if next < 1.0 {
                SwipeState::Idle
            } else {
                SwipeState::SpringBack { dir, offset: next }
            };
        }

        let mut triggered = None;
        match self.state {
            _ if self.phased => {}
            SwipeState::Tracking { dir, offset, last } if now - last > Self::IDLE_TIMEOUT => {
                if offset >= Self::TRIGGER {
                    triggered = Some(dir);
                    self.state = SwipeState::Idle;
                } else {
                    self.state = SwipeState::SpringBack { dir, offset };
                }
            }
            SwipeState::Pending { last, .. } | SwipeState::LockedOut { last }
                if now - last > Self::PENDING_TIMEOUT =>
            {
                self.state = SwipeState::Idle;
            }
            _ => {}
        }

        events.retain_mut(|e| {
            match e {
                // The pointer went elsewhere, and the news of the fingers with it.
                Event::PointerGone | Event::WindowFocused(false) => {
                    self.state = SwipeState::Idle;
                    self.phased = false;
                    true
                }
                Event::PointerButton { pressed: true, .. } | Event::Key { pressed: true, .. } => {
                    self.state = SwipeState::Idle;
                    true
                }
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta,
                    phase,
                    source,
                    modifiers,
                } if !modifiers.ctrl
                    && !modifiers.command
                    && !modifiers.shift
                    && *source != MouseWheelSource::Momentum =>
                {
                    let scale = if *source == MouseWheelSource::Trackpad {
                        1.0
                    } else {
                        2.2
                    };
                    match phase {
                        TouchPhase::Start => {
                            self.phased = true;
                            self.state = if allowed {
                                SwipeState::Pending {
                                    accum: Vec2::ZERO,
                                    last: now,
                                }
                            } else {
                                SwipeState::LockedOut { last: now }
                            };
                            true
                        }
                        TouchPhase::Move => {
                            if matches!(self.state, SwipeState::Idle) {
                                self.state = if allowed {
                                    SwipeState::Pending {
                                        accum: Vec2::ZERO,
                                        last: now,
                                    }
                                } else {
                                    SwipeState::LockedOut { last: now }
                                };
                            }
                            match self.state {
                                SwipeState::Pending { mut accum, .. } => {
                                    accum += *delta * scale;
                                    if accum.x.abs() >= Self::LOCK_DIST
                                        || accum.y.abs() >= Self::LOCK_DIST
                                    {
                                        if allowed && accum.x.abs() > accum.y.abs() * 1.8 {
                                            let dir = if accum.x > 0.0 {
                                                SwipeDir::Back
                                            } else {
                                                SwipeDir::Forward
                                            };
                                            let ok = (dir == SwipeDir::Back && can_back)
                                                || (dir == SwipeDir::Forward && can_forward);
                                            if ok {
                                                self.state = SwipeState::Tracking {
                                                    dir,
                                                    offset: accum.x.abs().min(Self::MAX_PULL),
                                                    last: now,
                                                };
                                                false
                                            } else {
                                                self.state = SwipeState::LockedOut { last: now };
                                                true
                                            }
                                        } else {
                                            self.state = SwipeState::LockedOut { last: now };
                                            true
                                        }
                                    } else {
                                        self.state = SwipeState::Pending { accum, last: now };
                                        true
                                    }
                                }
                                SwipeState::Tracking {
                                    dir, mut offset, ..
                                } => {
                                    let signed = if dir == SwipeDir::Back {
                                        delta.x
                                    } else {
                                        -delta.x
                                    } * scale;
                                    let step = if offset > Self::TRIGGER && signed > 0.0 {
                                        signed * 0.35
                                    } else {
                                        signed
                                    };
                                    offset = (offset + step).clamp(0.0, Self::MAX_PULL);
                                    self.state = SwipeState::Tracking {
                                        dir,
                                        offset,
                                        last: now,
                                    };
                                    false
                                }
                                SwipeState::LockedOut { .. } => {
                                    self.state = SwipeState::LockedOut { last: now };
                                    true
                                }
                                _ => true,
                            }
                        }
                        TouchPhase::End => match self.state {
                            SwipeState::Tracking { dir, offset, .. } => {
                                if offset >= Self::TRIGGER {
                                    triggered = Some(dir);
                                    self.state = SwipeState::Idle;
                                } else {
                                    self.state = SwipeState::SpringBack { dir, offset };
                                }
                                // The page hears that the fingers are gone, but doesn't roll.
                                *phase = TouchPhase::Cancel;
                                true
                            }
                            _ => {
                                self.state = SwipeState::Idle;
                                true
                            }
                        },
                        TouchPhase::Cancel => {
                            self.state = SwipeState::Idle;
                            true
                        }
                    }
                }
                _ => true,
            }
        });

        triggered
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
        s.touching = true;
        for i in 1..5 {
            s.frame(1.0 + i as f64 * 0.25, &mut kept);
        }
        let all: f32 = kept
            .iter()
            .map(|e| match e {
                Event::MouseWheel { delta, .. } => delta.y,
                _ => 0.0,
            })
            .sum();
        assert!((all + 10.0 * TOUCHPAD).abs() < 0.1, "{all}");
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

    fn tp_wheel(x: f32, y: f32, phase: TouchPhase) -> Event {
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: Vec2::new(x, y),
            phase,
            source: MouseWheelSource::Trackpad,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn swipe_right_past_threshold_triggers_back_and_consumes_tracking() {
        let mut nav = SwipeNav::default();
        let mut t = 1.0;

        let mut start = vec![tp_wheel(0.0, 0.0, TouchPhase::Start)];
        assert_eq!(nav.frame(t, &mut start, true, true, true), None);
        assert_eq!(start.len(), 1);
        t += 0.016;

        for _ in 0..4 {
            let mut ev = vec![tp_wheel(35.0, 0.0, TouchPhase::Move)];
            assert_eq!(nav.frame(t, &mut ev, true, true, true), None);
            assert!(ev.is_empty(), "tracking events should be consumed");
            assert!(nav.active());
            t += 0.016;
        }

        let (_, progress, ready) = nav.indicator().unwrap();
        assert!(ready && progress >= 1.0);

        let mut end = vec![tp_wheel(0.0, 0.0, TouchPhase::End)];
        assert_eq!(
            nav.frame(t, &mut end, true, true, true),
            Some(SwipeDir::Back)
        );
        assert_eq!(end, [tp_wheel(0.0, 0.0, TouchPhase::Cancel)]);
        assert!(!nav.moving());
    }

    #[test]
    fn swipe_left_past_threshold_triggers_forward() {
        let mut nav = SwipeNav::default();
        let mut t = 2.0;

        let mut events = vec![tp_wheel(0.0, 0.0, TouchPhase::Start)];
        assert_eq!(nav.frame(t, &mut events, true, true, true), None);
        t += 0.016;

        for _ in 0..4 {
            let mut ev = vec![tp_wheel(-35.0, 0.0, TouchPhase::Move)];
            assert_eq!(nav.frame(t, &mut ev, true, true, true), None);
            assert!(ev.is_empty());
            t += 0.016;
        }

        let mut end = vec![tp_wheel(0.0, 0.0, TouchPhase::End)];
        assert_eq!(
            nav.frame(t, &mut end, true, true, true),
            Some(SwipeDir::Forward)
        );
        assert_eq!(end, [tp_wheel(0.0, 0.0, TouchPhase::Cancel)]);
    }

    #[test]
    fn a_swipe_waits_for_the_fingers_to_lift() {
        for lands in [true, false] {
            let mut nav = SwipeNav::default();
            let mut t = 1.0;
            let mut ev = vec![tp_wheel(150.0, 0.0, TouchPhase::Move)];
            if lands {
                ev.insert(0, tp_wheel(0.0, 0.0, TouchPhase::Start));
            }
            assert_eq!(nav.frame(t, &mut ev, true, true, true), None);
            let mut went = None;
            for _ in 0..200 {
                t += 0.016;
                went = went.or(nav.frame(t, &mut Vec::new(), true, true, true));
            }
            // Where nobody says that fingers lift, resting them has to be enough.
            assert_eq!(went.is_none(), lands);
            if lands {
                // Going back before lifting calls it off.
                let mut back = vec![tp_wheel(-100.0, 0.0, TouchPhase::Move)];
                assert_eq!(nav.frame(t, &mut back, true, true, true), None);
                let mut end = vec![tp_wheel(0.0, 0.0, TouchPhase::End)];
                assert_eq!(nav.frame(t, &mut end, true, true, true), None);
            }
        }
    }

    #[test]
    fn uneven_reports_move_the_page_evenly() {
        // 120 reports a second on a screen that draws 165 times, as while a video plays.
        let (mut s, mut t, mut sent, mut seen) = (Scroller::default(), 5.0, 0.0, Vec::new());
        let start = wheel(MouseWheelUnit::Point, 0.0, TouchPhase::Start);
        s.frame(t, &mut vec![start]);
        for _ in 0..165 {
            t += 1.0 / 165.0;
            let mut ev = Vec::new();
            while 5.0 + (sent + 1.0) / 120.0 <= t {
                sent += 1.0;
                ev.push(wheel(MouseWheelUnit::Point, -5.0, TouchPhase::Move));
            }
            s.frame(t, &mut ev);
            seen.push(
                ev.iter()
                    .map(|e| match e {
                        Event::MouseWheel { delta, .. } => -delta.y,
                        _ => 0.0,
                    })
                    .sum::<f32>(),
            );
        }
        let far = sent as f32 * 5.0 * TOUCHPAD;
        assert!(
            far - seen.iter().sum::<f32>() < 45.0,
            "stays close to the fingers"
        );
        let usual = far / 165.0;
        assert!(
            seen[20..].iter().all(|d| (d / usual - 1.0).abs() < 0.5),
            "{seen:?}"
        );
    }

    #[test]
    fn short_swipe_springs_back_and_decays_to_idle() {
        let mut nav = SwipeNav::default();
        let mut t = 1.0;

        let mut ev = vec![
            tp_wheel(0.0, 0.0, TouchPhase::Start),
            tp_wheel(50.0, 0.0, TouchPhase::Move),
            tp_wheel(0.0, 0.0, TouchPhase::End),
        ];
        assert_eq!(nav.frame(t, &mut ev, true, true, true), None);
        assert!(nav.moving());
        assert!(!nav.active());
        assert!(matches!(nav.indicator(), Some((SwipeDir::Back, _, false))));

        for _ in 0..60 {
            t += 0.02;
            let mut none = Vec::new();
            assert_eq!(nav.frame(t, &mut none, true, true, true), None);
        }
        assert!(!nav.moving());
        assert!(nav.indicator().is_none());
    }

    #[test]
    fn vertical_scroll_does_not_trigger_and_passes_through() {
        let mut nav = SwipeNav::default();
        let mut t = 1.0;

        let mut ev = vec![
            tp_wheel(0.0, 0.0, TouchPhase::Start),
            tp_wheel(2.0, -40.0, TouchPhase::Move),
            tp_wheel(30.0, 0.0, TouchPhase::Move),
            tp_wheel(0.0, 0.0, TouchPhase::End),
        ];
        assert_eq!(nav.frame(t, &mut ev, true, true, true), None);
        assert_eq!(ev.len(), 4);
        assert!(!nav.moving());
        t += 0.016;
        let mut ev2 = vec![tp_wheel(0.0, -10.0, TouchPhase::Move)];
        assert_eq!(nav.frame(t, &mut ev2, true, true, true), None);
        assert_eq!(ev2.len(), 1);
    }

    #[test]
    fn disallowed_swipe_does_not_trigger_or_consume() {
        let mut nav = SwipeNav::default();
        let mut ev = vec![
            tp_wheel(0.0, 0.0, TouchPhase::Start),
            tp_wheel(150.0, 0.0, TouchPhase::Move),
            tp_wheel(0.0, 0.0, TouchPhase::End),
        ];
        assert_eq!(nav.frame(1.0, &mut ev, false, true, true), None);
        assert_eq!(ev.len(), 3);
        assert!(!nav.moving());
    }

    #[test]
    fn cannot_go_back_does_not_trigger_or_consume() {
        let mut nav = SwipeNav::default();
        let mut ev = vec![
            tp_wheel(0.0, 0.0, TouchPhase::Start),
            tp_wheel(150.0, 0.0, TouchPhase::Move),
            tp_wheel(0.0, 0.0, TouchPhase::End),
        ];
        assert_eq!(nav.frame(1.0, &mut ev, true, false, true), None);
        assert_eq!(ev.len(), 3);
        assert!(!nav.moving());
    }
}
