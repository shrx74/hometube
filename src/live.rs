//! Keeps a livestream live. The player only knows how much it has loaded; this works out where
//! "now" is, notices when playback has slipped behind, and says how to get back.

use crate::mpv::Status;

/// Playback this much faster is not noticeable, and wins back 6 seconds a minute.
const CATCH_UP: f32 = 1.1;

pub struct Live {
    /// Watching what happens now, not something from a moment ago.
    pub following: bool,
    /// The speed the player was last given.
    pub speed: f32,
    /// Set when the stream has to be opened anew to get back to now.
    pub reopen: bool,
    /// How far the stream's end is ahead of the clock: the best of now and of a while ago.
    best: [Option<f64>; 2],
    turned: f64,
    /// Where the loaded part ends, and when that last changed.
    end: f64,
    grew: f64,
    /// When the last piece began to arrive, and how many seconds pieces are apart.
    piece: f64,
    apart: f64,
    began: Option<f64>,
    /// More distance to now, on connections that stutter without it.
    extra: f64,
    stalled: bool,
    moved: f64,
    catching: bool,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            following: true,
            speed: 1.0,
            reopen: false,
            best: [None; 2],
            turned: 0.0,
            end: 0.0,
            grew: 0.0,
            piece: 0.0,
            apart: 5.0,
            began: None,
            extra: 0.0,
            stalled: false,
            moved: 0.0,
            catching: false,
        }
    }
}

/// What to do now.
#[derive(Debug, PartialEq)]
pub struct Want {
    pub speed: f32,
    pub jump: bool,
}

impl Live {
    /// The newest moment there is, in the player's time.
    pub fn edge(&self, now: f64) -> f64 {
        self.best
            .iter()
            .flatten()
            .copied()
            .reduce(f64::max)
            .map_or(self.end, |b| b + now)
    }

    /// The distance to the newest moment that playback needs to run smoothly: about two pieces.
    pub fn home(&self) -> f64 {
        (2.0 * self.apart + 1.0).max(4.0) + self.extra
    }

    /// Seconds behind what a viewer who follows would see.
    pub fn behind(&self, now: f64, pos: f64) -> f64 {
        if self.following {
            0.0
        } else {
            (self.edge(now) - pos - self.home() + 1.0).max(0.0)
        }
    }

    /// Where to go to be live again; nothing if that part isn't loaded.
    pub fn place(&self, now: f64) -> Option<f64> {
        let edge = self.edge(now);
        (edge - self.end <= 2.0 * self.apart + 4.0)
            .then(|| (edge - self.home() + 1.0).min(self.end - 0.5))
    }

    /// How long this stream has been playing.
    pub fn age(&self, now: f64) -> f64 {
        self.began.map_or(0.0, |b| now - b)
    }

    /// The person went to another moment.
    pub fn went(&mut self, now: f64, to: f64) {
        self.following = self.edge(now) - to <= self.home() + 0.5;
        self.moved = now;
        self.catching = false;
    }

    /// Call often. `chosen` is the speed the person picked, used only away from now.
    pub fn look(&mut self, now: f64, s: &Status, chosen: f32) -> Want {
        let mut want = Want {
            speed: 1.0,
            jump: false,
        };
        if !s.loaded || s.cached_to <= 0.0 {
            return want;
        }
        let began = *self.began.get_or_insert(now);
        self.note_growth(now, began, s);

        let gap = self.edge(now) - s.pos;
        let stalled = s.buffering && !s.paused && now - self.moved > 3.0 && now - began > 3.0;
        if stalled && !self.stalled {
            self.extra = (self.extra + 1.5).min(9.0);
        }
        self.stalled = stalled;

        if self.following {
            if s.paused && gap > self.home() + 3.0 {
                self.following = false;
            }
        } else if !s.paused && gap <= self.home() {
            self.following = true;
        }
        if !self.following {
            self.catching = false;
            want.speed = chosen;
            return want;
        }
        // Not at once: the first pieces only just came in.
        if gap > self.home() + 2.0 && now - began > 4.0 {
            self.catching = true;
        } else if gap <= self.home() {
            self.catching = false;
        }
        if self.catching && !s.paused {
            want.speed = CATCH_UP;
            want.jump = gap > self.home() + 20.0 && self.end - s.pos > 15.0;
        }
        want
    }

    fn note_growth(&mut self, now: f64, began: f64, s: &Status) {
        if s.cached_to < self.end - 3.0 {
            // The stream's own clock started over.
            self.best = [None; 2];
            self.end = s.cached_to;
        }
        if s.cached_to <= self.end + 0.01 {
            return;
        }
        // Pieces arrive in bursts; the time between them tells how long they are.
        if now - self.grew > 0.7 {
            if now - began > 8.0 && self.piece > began && !s.paused {
                self.apart += 0.3 * ((now - self.piece).clamp(1.0, 10.0) - self.apart);
            }
            self.piece = now;
        } else if now - self.piece > 8.0 {
            self.apart = 1.0;
        }
        self.end = s.cached_to;
        self.grew = now;
        // When the streamer's own connection drops, "now" falls back for good, so old values are
        // forgotten after a while. Not when much is loaded: then the player itself reads late.
        if now - self.turned > 20.0 && self.end - s.pos < 30.0 {
            self.best = [None, self.best[0]];
            self.turned = now;
        }
        let lead = self.end - now;
        self.best[0] = Some(self.best[0].map_or(lead, |b| b.max(lead)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stream in pieces of `len` seconds, watched from two pieces before its end.
    struct Tv {
        live: Live,
        s: Status,
        t: f64,
        len: f64,
        /// The streamer's lost time.
        lost: f64,
    }

    impl Tv {
        fn new(len: f64) -> Self {
            let s = Status {
                loaded: true,
                pos: 100.0 - 2.0 * len,
                cached_to: 100.0,
                ..Default::default()
            };
            Tv {
                live: Live::default(),
                s,
                t: 0.0,
                len,
                lost: 0.0,
            }
        }

        fn run(&mut self, secs: f64, chosen: f32) -> Want {
            let mut last = Want {
                speed: 1.0,
                jump: false,
            };
            for _ in 0..(secs * 10.0) as usize {
                self.t += 0.1;
                let made = 100.0 + ((self.t - self.lost) / self.len).floor() * self.len;
                self.s.cached_to = self.s.cached_to.max(made);
                let next = self.s.pos + 0.1 * last.speed as f64;
                self.s.buffering = next > self.s.cached_to;
                if !self.s.paused && !self.s.buffering {
                    self.s.pos = next;
                }
                last = self.live.look(self.t, &self.s, chosen);
            }
            last
        }

        fn gap(&self) -> f64 {
            self.live.edge(self.t) - self.s.pos
        }
    }

    #[test]
    fn a_smooth_stream_is_live_and_left_alone() {
        for len in [1.0, 2.0, 5.0] {
            let mut tv = Tv::new(len);
            let w = tv.run(120.0, 2.0);
            assert!(tv.live.following, "{len}");
            assert_eq!(
                w,
                Want {
                    speed: 1.0,
                    jump: false
                },
                "{len}"
            );
            assert_eq!(tv.live.behind(tv.t, tv.s.pos), 0.0);
            assert!((tv.gap() - 2.0 * len).abs() < 0.3, "{len}: {}", tv.gap());
        }
    }

    #[test]
    fn slipping_behind_is_caught_up() {
        let mut tv = Tv::new(5.0);
        tv.run(30.0, 1.0);
        tv.s.pos -= 6.0;
        assert_eq!(tv.run(1.0, 1.0).speed, CATCH_UP);
        let w = tv.run(70.0, 1.0);
        assert_eq!(w.speed, 1.0);
        assert!(tv.gap() <= tv.live.home() + 0.2, "{}", tv.gap());
    }

    #[test]
    fn far_behind_jumps() {
        let mut tv = Tv::new(5.0);
        tv.run(30.0, 1.0);
        tv.s.pos -= 40.0;
        assert!(tv.run(0.2, 1.0).jump);
        assert!(tv.live.place(tv.t).is_some_and(|p| p > tv.s.pos + 35.0));
    }

    #[test]
    fn a_pause_or_a_step_back_is_respected() {
        let mut tv = Tv::new(5.0);
        tv.run(30.0, 1.0);
        tv.s.paused = true;
        tv.run(60.0, 1.0);
        tv.s.paused = false;
        let w = tv.run(5.0, 1.5);
        assert!(!tv.live.following && !w.jump);
        assert_eq!(w.speed, 1.5);
        let behind = tv.live.behind(tv.t, tv.s.pos);
        assert!((50.0..62.0).contains(&behind), "{behind}");
        // Back to now.
        let to = tv.live.place(tv.t).unwrap();
        tv.s.pos = to;
        tv.live.went(tv.t, to);
        assert!(tv.live.following);
        assert_eq!(tv.run(20.0, 1.5).speed, 1.0);
    }

    #[test]
    fn now_keeps_moving_while_nothing_loads() {
        let mut tv = Tv::new(5.0);
        tv.run(30.0, 1.0);
        let edge = tv.live.edge(tv.t);
        // The store of loaded video is full, so its end stands still.
        tv.s.paused = true;
        for _ in 0..600 {
            tv.t += 0.5;
            tv.live.look(tv.t, &tv.s, 1.0);
        }
        assert!((tv.live.edge(tv.t) - edge - 300.0).abs() < 0.01);
        assert_eq!(tv.live.place(tv.t), None);
    }

    #[test]
    fn a_streamer_who_drops_out_does_not_leave_us_behind() {
        let mut tv = Tv::new(5.0);
        tv.run(30.0, 1.0);
        tv.lost = 40.0;
        tv.run(140.0, 1.0);
        assert!(tv.live.following);
        assert!(
            tv.gap() < tv.live.home() + 2.5,
            "{} {}",
            tv.gap(),
            tv.live.home()
        );
    }

    /// Plays a real livestream for 50 seconds: joins, goes back, returns to now.
    /// `HT_LIVE_URL=https://….m3u8 cargo test real_live_stays -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_live_stays_live() {
        use std::time::{Duration, Instant};
        let url = std::env::var("HT_LIVE_URL").unwrap();
        let ctx = eframe::egui::Context::default();
        let p = crate::mpv::Player::new(&ctx, true, None, &std::env::temp_dir()).unwrap();
        p.set_live(true);
        p.load(&url, None, 0.0, false);
        let (t0, mut live, mut stalls, mut was, mut step) =
            (Instant::now(), Live::default(), 0, false, 0);
        let mut told = 0;
        while t0.elapsed() < Duration::from_secs(50) {
            std::thread::sleep(Duration::from_millis(50));
            let (now, s) = (t0.elapsed().as_secs_f64(), p.status());
            assert_eq!(s.error, None);
            let w = live.look(now, &s, 1.0);
            if w.speed != live.speed {
                live.speed = w.speed;
                p.set_speed(w.speed);
            }
            if s.buffering && !was && live.age(now) > 1.0 {
                stalls += 1;
            }
            was = s.buffering;
            if now as i32 / 4 > told {
                told = now as i32 / 4;
                println!(
                    "{now:4.0}s pos {:.1} from {:?} end {:.1} gap {:.1} home {:.1} live {} speed {} stops {stalls}",
                    s.pos, s.cached_from, s.cached_to, live.edge(now) - s.pos, live.home(), live.following, live.speed
                );
            }
            if step == 0 && now > 25.0 {
                step = 1;
                assert!(live.following && live.edge(now) - s.pos <= live.home() + 2.5);
                p.seek(s.pos - 10.0);
                live.went(now, s.pos - 10.0);
                assert!(!live.following);
            } else if step == 1 && now > 33.0 {
                step = 2;
                let to = live.place(now).unwrap();
                p.seek(to);
                live.went(now, to);
            }
        }
        assert!(live.following);
    }
}
