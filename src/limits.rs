//! Daily limits. Whoever wants them to hold makes them strict: then a looser one counts from
//! tomorrow, and extra time is given once a day.

use crate::store::Settings;
use serde::{Deserialize, Serialize};

/// What is known about the two limits besides themselves. Everything first, then Shorts alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// A looser limit, and the day it counts from.
    next: [Option<(i64, u32)>; 2],
    /// Seconds allowed on top of the limits, and the day that is for.
    extra: [f64; 2],
    extra_day: i64,
}

fn minutes(s: &mut Settings, shorts: bool) -> &mut u32 {
    if shorts {
        &mut s.limit_shorts
    } else {
        &mut s.limit_day
    }
}

/// Zero is no limit, so nothing is looser.
fn looser(than: u32, new: u32) -> bool {
    than != 0 && (new == 0 || new > than)
}

/// Chooses a limit. `was` is the one that counted before the person began to change it, so that a
/// slider can be put right again after it went too far.
pub fn choose(s: &mut Settings, shorts: bool, new: u32, was: u32, today: i64) {
    let i = usize::from(shorts);
    if s.limit_strict && looser(was, new) {
        *minutes(s, shorts) = was;
        s.limits.next[i] = Some((today + 1, new));
    } else {
        *minutes(s, shorts) = new;
        s.limits.next[i] = None;
    }
}

/// Lets a looser limit count when its day has come, or when limits aren't strict any more. True
/// when something changed.
pub fn settle(s: &mut Settings, today: i64) -> bool {
    let mut changed = false;
    for shorts in [false, true] {
        let i = usize::from(shorts);
        let Some((from, new)) = s.limits.next[i] else {
            continue;
        };
        if today >= from || !s.limit_strict {
            *minutes(s, shorts) = new;
            s.limits.next[i] = None;
            changed = true;
        } else if from > today + 1 {
            // Chosen while the clock was wrong; it never means longer than until tomorrow.
            s.limits.next[i] = Some((today + 1, new));
            changed = true;
        }
    }
    changed
}

/// The limit that was chosen, whether it counts already or not.
pub fn chosen(s: &Settings, shorts: bool) -> u32 {
    let now = if shorts { s.limit_shorts } else { s.limit_day };
    s.limits.next[usize::from(shorts)].map_or(now, |(_, new)| new)
}

/// Whether what was chosen counts only from tomorrow.
pub fn waits(s: &Settings, shorts: bool) -> bool {
    s.limits.next[usize::from(shorts)].is_some()
}

/// Seconds allowed today on top of the limit.
pub fn extra(s: &Settings, shorts: bool, today: i64) -> f64 {
    if s.limits.extra_day == today {
        s.limits.extra[usize::from(shorts)]
    } else {
        0.0
    }
}

/// Whether today's extra time was taken, and there is no more.
pub fn no_more(s: &Settings, shorts: bool, today: i64) -> bool {
    s.limit_strict && extra(s, shorts, today) > 0.0
}

/// Allows more for today; only once when limits are strict.
pub fn allow(s: &mut Settings, shorts: bool, seconds: f64, today: i64) {
    if no_more(s, shorts, today) {
        return;
    }
    if s.limits.extra_day != today {
        s.limits.extra = [0.0; 2];
        s.limits.extra_day = today;
    }
    s.limits.extra[usize::from(shorts)] = seconds;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(limit_day: u32) -> Settings {
        Settings {
            limit_day,
            limit_strict: true,
            ..Default::default()
        }
    }

    #[test]
    fn stricter_counts_now_and_looser_tomorrow() {
        let mut s = with(60);
        choose(&mut s, false, 30, 60, 5);
        assert_eq!((s.limit_day, chosen(&s, false)), (30, 30));
        for new in [90, 0] {
            choose(&mut s, false, new, 30, 5);
            assert_eq!((s.limit_day, chosen(&s, false)), (30, new));
            assert!(waits(&s, false) && !waits(&s, true));
        }
        assert!(!settle(&mut s, 5));
        assert_eq!(s.limit_day, 30, "still the same day");
        assert!(settle(&mut s, 6));
        assert_eq!((s.limit_day, waits(&s, false)), (0, false));
        // From none at all, any limit is stricter.
        choose(&mut s, false, 15, 0, 6);
        assert_eq!(s.limit_day, 15);
    }

    #[test]
    fn nothing_waits_unless_limits_are_strict() {
        let mut s = with(60);
        choose(&mut s, false, 90, 60, 5);
        assert_eq!(s.limit_day, 60);
        s.limit_strict = false;
        assert!(settle(&mut s, 5));
        assert_eq!((s.limit_day, waits(&s, false)), (90, false));
        choose(&mut s, false, 0, 90, 5);
        assert_eq!((s.limit_day, waits(&s, false)), (0, false));
        allow(&mut s, false, 900.0, 5);
        allow(&mut s, false, 1800.0, 5);
        assert_eq!(extra(&s, false, 5), 1800.0);
        assert!(!no_more(&s, false, 5));
    }

    #[test]
    fn a_slider_that_went_too_far_can_be_put_back() {
        let mut s = with(60);
        choose(&mut s, false, 15, 60, 5);
        choose(&mut s, false, 45, 60, 5);
        assert_eq!((s.limit_day, waits(&s, false)), (45, false));
        choose(&mut s, false, 90, 60, 5);
        assert_eq!((s.limit_day, chosen(&s, false)), (60, 90));
        choose(&mut s, false, 60, 60, 5);
        assert_eq!((s.limit_day, waits(&s, false)), (60, false));
    }

    #[test]
    fn a_wrong_clock_puts_nothing_off_for_years() {
        let mut s = with(60);
        choose(&mut s, false, 90, 60, 90_000);
        assert!(settle(&mut s, 5));
        assert_eq!(s.limit_day, 60);
        assert!(settle(&mut s, 6));
        assert_eq!(s.limit_day, 90);
    }

    #[test]
    fn extra_time_is_given_once_a_day() {
        let mut s = with(60);
        allow(&mut s, false, 900.0, 5);
        allow(&mut s, false, 5000.0, 5);
        assert_eq!(extra(&s, false, 5), 900.0);
        assert_eq!(extra(&s, true, 5), 0.0, "Shorts have their own");
        assert_eq!(extra(&s, false, 6), 0.0);
        allow(&mut s, true, 60.0, 6);
        assert_eq!((extra(&s, false, 6), extra(&s, true, 6)), (0.0, 60.0));
    }
}
