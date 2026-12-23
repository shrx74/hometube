//! What the Stats page counts, kept per day in the library and nowhere else.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Seconds spent on ordinary videos, Shorts, livestreams and own files, per channel.
pub const VIDEO: &str = "video";
pub const SHORT: &str = "short";
pub const LIVE: &str = "live";
pub const FILE: &str = "file";
pub const WATCHING: [&str; 4] = [VIDEO, SHORT, LIVE, FILE];
/// Videos and Shorts started.
pub const VIDEOS: &str = "videos";
pub const SHORTS: &str = "shorts";
/// Seconds watched in each hour of the day; the key is "0" to "23".
pub const HOUR: &str = "hour";
/// How far pages were scrolled, in points (96 to an inch).
pub const SCROLL: &str = "scroll";
/// Seconds with HomeTube in front.
pub const OPEN: &str = "open";
/// Seconds of sponsors skipped.
pub const SKIPPED: &str = "skipped";

const POINTS_PER_METRE: f64 = 96.0 / 0.0254;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    /// Days since 1970 in local time.
    pub day: i64,
    pub kind: String,
    pub key: String,
    pub name: String,
    pub amount: f64,
}

pub fn day_of(local_seconds: i64) -> i64 {
    local_seconds.div_euclid(86400)
}

pub fn today() -> i64 {
    day_of(crate::util::local(crate::util::now()))
}

/// Counts in memory and hands over sums now and then, so the disk isn't written all the time.
#[derive(Default)]
pub struct Tally {
    parts: HashMap<(i64, &'static str, String), (String, f64)>,
}

impl Tally {
    pub fn add(&mut self, day: i64, kind: &'static str, key: &str, name: &str, amount: f64) {
        if !(amount.is_finite() && amount > 0.0) {
            return;
        }
        let e = self
            .parts
            .entry((day, kind, key.into()))
            .or_insert_with(|| (name.into(), 0.0));
        e.1 += amount;
        if !name.is_empty() {
            e.0 = name.into();
        }
    }

    pub fn sum(&self, kinds: &[&str], day: i64) -> f64 {
        self.parts
            .iter()
            .filter(|((d, kind, _), _)| *d == day && kinds.contains(kind))
            .map(|(_, (_, n))| n)
            .sum()
    }

    pub fn take(&mut self) -> Vec<Row> {
        self.parts
            .drain()
            .map(|((day, kind, key), (name, amount))| Row {
                day,
                kind: kind.into(),
                key,
                name,
                amount,
            })
            .collect()
    }
}

/// Adds a row to those in memory.
pub fn merge(rows: &mut Vec<Row>, new: Row) {
    // Rows are in order of day, so today's are at the end.
    let same = rows
        .iter_mut()
        .rev()
        .take_while(|r| r.day >= new.day)
        .find(|r| r.day == new.day && r.kind == new.kind && r.key == new.key);
    match same {
        Some(r) => {
            r.amount += new.amount;
            if !new.name.is_empty() {
                r.name = new.name;
            }
        }
        None => {
            let at = rows.partition_point(|r| r.day <= new.day);
            rows.insert(at, new);
        }
    }
}

/// Like `sum` for one of the last days, without walking through everything before it.
pub fn sum_day(rows: &[Row], kinds: &[&str], day: i64) -> f64 {
    rows.iter()
        .rev()
        .take_while(|r| r.day >= day)
        .filter(|r| r.day == day && kinds.contains(&r.kind.as_str()))
        .map(|r| r.amount)
        .sum()
}

/// The rows of these days. They are in order of day, so years of others needn't be looked at.
fn between(rows: &[Row], from: i64, to: i64) -> &[Row] {
    let rows = &rows[rows.partition_point(|r| r.day < from)..];
    &rows[..rows.partition_point(|r| r.day <= to)]
}

pub fn sum(rows: &[Row], kinds: &[&str], from: i64, to: i64) -> f64 {
    between(rows, from, to)
        .iter()
        .filter(|r| kinds.contains(&r.kind.as_str()))
        .map(|r| r.amount)
        .sum()
}

/// A bar of the chart: the days it covers, seconds of videos, seconds of Shorts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub from: i64,
    pub to: i64,
    pub long: f64,
    pub short: f64,
}

pub fn bars(rows: &[Row], from: i64, to: i64, each: i64) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::new();
    // Counted back from the end, so the last bar is always a full one.
    let mut end = to;
    while end >= from {
        let start = (end - each + 1).max(from);
        out.push(Bar {
            from: start,
            to: end,
            long: 0.0,
            short: 0.0,
        });
        end = start - 1;
    }
    out.reverse();
    for r in between(rows, from, to) {
        if !WATCHING.contains(&r.kind.as_str()) {
            continue;
        }
        if let Some(b) = out.iter_mut().find(|b| r.day <= b.to) {
            if r.kind == SHORT {
                b.short += r.amount;
            } else {
                b.long += r.amount;
            }
        }
    }
    out
}

/// Channels by time watched: id, name, seconds, of which Shorts.
pub fn channels(rows: &[Row], from: i64, to: i64) -> Vec<(String, String, f64, f64)> {
    let mut by: HashMap<&str, (String, f64, f64)> = HashMap::new();
    for r in between(rows, from, to)
        .iter()
        .filter(|r| !r.key.is_empty() && WATCHING.contains(&r.kind.as_str()))
    {
        let e = by.entry(&r.key).or_default();
        if !r.name.is_empty() {
            e.0 = r.name.clone();
        }
        e.1 += r.amount;
        if r.kind == SHORT {
            e.2 += r.amount;
        }
    }
    let mut out: Vec<_> = by
        .into_iter()
        .map(|(id, (name, all, short))| (id.to_string(), name, all, short))
        .collect();
    out.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    out
}

pub fn hours(rows: &[Row], from: i64, to: i64) -> [f64; 24] {
    let mut out = [0.0; 24];
    for r in between(rows, from, to).iter().filter(|r| r.kind == HOUR) {
        if let Some(h) = r.key.parse::<usize>().ok().and_then(|h| out.get_mut(h)) {
            *h += r.amount;
        }
    }
    out
}

/// Days in a row with something watched, up to today (which may still be empty).
pub fn streak(rows: &[Row], today: i64) -> i64 {
    let watched = |d: i64| sum(rows, &WATCHING, d, d) >= 60.0;
    let mut d = if watched(today) { today } else { today - 1 };
    let start = d;
    while watched(d) {
        d -= 1;
    }
    start - d
}

/// "2 h 5 min", "12 min", "40 s".
pub fn span(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as i64;
    match (s / 3600, s / 60 % 60) {
        (0, 0) => format!("{s} s"),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// How far that is on a real page.
pub fn distance(points: f64) -> String {
    // A sum of nothing is "minus zero".
    let m = points.abs() / POINTS_PER_METRE;
    if m >= 1000.0 {
        format!("{:.1} km", m / 1000.0)
    } else if m >= 10.0 {
        format!("{m:.0} m")
    } else {
        format!("{m:.1} m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(day: i64, kind: &str, key: &str, amount: f64) -> Row {
        Row {
            day,
            kind: kind.into(),
            key: key.into(),
            name: key.to_uppercase(),
            amount,
        }
    }

    #[test]
    fn adds_up_per_day_and_channel() {
        let mut t = Tally::default();
        t.add(5, VIDEO, "a", "A", 30.0);
        t.add(5, VIDEO, "a", "A", 30.0);
        t.add(5, SHORT, "a", "A", 15.0);
        t.add(5, VIDEO, "b", "B", f64::NAN);
        t.add(5, VIDEO, "b", "B", -4.0);
        let mut rows = vec![row(7, VIDEO, "a", 1.0), row(9, VIDEO, "b", 100.0)];
        for r in t.take() {
            merge(&mut rows, r);
        }
        assert!(t.take().is_empty());
        merge(&mut rows, row(9, VIDEO, "b", 50.0));
        assert!(rows.is_sorted_by_key(|r| r.day));
        assert_eq!(sum(&rows, &WATCHING, 5, 5), 75.0);
        assert_eq!(sum(&rows, &[SHORT], 0, 100), 15.0);
        assert_eq!(sum_day(&rows, &WATCHING, 5), 75.0);
        let top = channels(&rows, 5, 9);
        assert_eq!((top[0].1.as_str(), top[0].2), ("B", 150.0));
        assert_eq!((top[1].2, top[1].3), (76.0, 15.0));
    }

    #[test]
    fn every_day_is_in_exactly_one_bar() {
        let rows: Vec<Row> = (0..90).map(|d| row(d, VIDEO, "a", 1.0)).collect();
        let b = bars(&rows, 0, 89, 7);
        assert_eq!(b.iter().map(|b| b.long).sum::<f64>(), 90.0);
        assert_eq!((b[0].from, b.last().unwrap().to), (0, 89));
        assert!(b.windows(2).all(|w| w[0].to + 1 == w[1].from));
        assert_eq!(b.last().unwrap().long, 7.0);
        assert_eq!(bars(&rows, 3, 3, 1).len(), 1);
    }

    #[test]
    fn bars_and_hours_leave_out_what_isnt_watching() {
        let rows = [
            row(1, VIDEO, "a", 10.0),
            row(1, SHORT, "a", 5.0),
            row(1, OPEN, "", 99.0),
            row(1, HOUR, "23", 15.0),
            row(1, HOUR, "24", 7.0),
            row(1, HOUR, "noon", 7.0),
            row(2, HOUR, "23", 1.0),
        ];
        let b = bars(&rows, 1, 1, 1);
        assert_eq!((b[0].long, b[0].short), (10.0, 5.0));
        let h = hours(&rows, 1, 1);
        assert_eq!((h[23], h.iter().sum::<f64>()), (15.0, 15.0));
    }

    #[test]
    fn streaks_forgive_a_day_that_has_just_begun() {
        let rows = vec![
            row(1, VIDEO, "a", 90.0),
            row(3, SHORT, "a", 90.0),
            row(4, VIDEO, "a", 90.0),
        ];
        assert_eq!(streak(&rows, 4), 2);
        assert_eq!(streak(&rows, 5), 2);
        assert_eq!(streak(&rows, 6), 0);
        assert_eq!(streak(&[], 6), 0);
    }

    #[test]
    fn only_the_days_asked_for_are_looked_at() {
        let rows = [1, 3, 3, 4, 9].map(|day| row(day, VIDEO, "a", 1.0));
        let days = |from, to| -> Vec<i64> {
            let there = between(&rows, from, to).iter();
            there.map(|r| r.day).collect()
        };
        assert_eq!(days(3, 4), [3, 3, 4]);
        assert_eq!(days(0, 1), [1]);
        assert_eq!(days(2, 100), [3, 3, 4, 9]);
        for (from, to) in [(5, 8), (10, 12), (-3, 0), (4, 3)] {
            assert!(days(from, to).is_empty());
        }
    }

    #[test]
    fn says_amounts_plainly() {
        assert_eq!(span(42.0), "42 s");
        assert_eq!(span(3600.0), "1 h");
        assert_eq!(span(7500.0), "2 h 5 min");
        assert_eq!(distance(96.0 / 0.0254 * 2.5), "2.5 m");
        assert_eq!(distance(96.0 / 0.0254 * 4200.0), "4.2 km");
        assert_eq!(day_of(-1), -1);
    }
}
