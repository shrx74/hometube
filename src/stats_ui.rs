//! Counting what is watched, the Stats page, and the limits and breaks people set themselves.

use crate::api::Video;
use crate::app::{cx, App, Dialog};
use crate::limits;
use crate::lock::Since;
use crate::motion;
use crate::rows::*;
use crate::stats::{self, Tally};
use crate::theme::*;

use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, Rect, Sense, Stroke, Ui};
use egui_material_icons::icons::*;
use std::time::{Duration, Instant};

/// Watching stops counting as one stretch after this long without any.
const REST: Duration = Duration::from_secs(5 * 60);
/// What one press of "15 more minutes" gives.
const MORE: f64 = 15.0 * 60.0;
const TILE_GAP: f32 = 12.0;

pub struct Usage {
    tally: Tally,
    seen: Option<Instant>,
    flushed: Instant,
    /// The video being counted, how long it has played, and whether it counts as started yet.
    video: String,
    played: f64,
    counted: bool,
    /// Where the page was scrolled to when last looked at.
    scroll: Option<(u64, f32)>,
    /// Seconds watched since the last break, and when that last grew.
    stretch: f64,
    played_at: Option<Since>,
    pub range: usize,
}

impl Default for Usage {
    fn default() -> Self {
        Self {
            tally: Tally::default(),
            seen: None,
            flushed: Instant::now(),
            video: String::new(),
            played: 0.0,
            counted: false,
            scroll: None,
            stretch: 0.0,
            played_at: None,
            range: 1,
        }
    }
}

impl Usage {
    /// Begins a new stretch if the last one was long enough ago.
    fn rest(&mut self) {
        if self.played_at.is_some_and(|t| t.passed() > REST) {
            self.stretch = 0.0;
        }
    }
}

/// The colours of videos and of Shorts; told apart by people who see colours differently too.
pub fn series(pal: &Pal) -> [Color32; 2] {
    if pal.dark {
        [
            Color32::from_rgb(0x33, 0x8c, 0xed),
            Color32::from_rgb(0xe7, 0x66, 0x24),
        ]
    } else {
        [
            Color32::from_rgb(0x25, 0x7d, 0xe0),
            Color32::from_rgb(0xf4, 0x72, 0x30),
        ]
    }
}

/// Lines across the chart: how far apart, in seconds, so that there are at most four.
fn grid(most: f64) -> f64 {
    const STEPS: [f64; 13] = [
        60.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 10800.0, 21600.0, 43200.0, 86400.0,
        172800.0, 604800.0,
    ];
    STEPS
        .into_iter()
        .find(|s| most / s <= 4.0)
        .unwrap_or_else(|| (most / 4.0 / 604800.0).ceil() * 604800.0)
}

/// The first day of what the page shows: today, 7 days, 30 days, or since counting began.
fn first_day(range: usize, began: i64, today: i64) -> i64 {
    match range {
        0 => today,
        1 => today - 6,
        2 => today - 29,
        _ => began.min(today),
    }
}

/// How many days one bar covers, so that the bars for `days` fit into this width; and what the
/// chart is called then.
fn bar_days(days: i64, width: f32) -> (i64, &'static str) {
    let fit = ((width - 100.0) / 11.0).clamp(7.0, 60.0) as i64;
    let sizes = [
        (1, "Per day"),
        (7, "Per week"),
        (30, "Per month"),
        (90, "Over time"),
    ];
    let small = sizes.into_iter().find(|(each, _)| days / each <= fit);
    small.unwrap_or((365, "Over time"))
}

/// A bar of the chart of days; `few` when there is one per day for a week at most.
fn day_column(b: &stats::Bar, today: i64, few: bool) -> Column {
    let now = b.to == today;
    let when = match (b.from == b.to, now) {
        (true, true) => "Today".to_string(),
        (true, _) => format!("{}, {}", weekday(b.to), short_date(b.to)),
        _ => format!("{} to {}", short_date(b.from), short_date(b.to)),
    };
    let mut tip = format!("{when}\nVideos {}", stats::span(b.long));
    if b.short > 0.0 {
        tip += &format!("\nShorts {}", stats::span(b.short));
    }
    Column {
        label: match (few, now) {
            (true, true) => "Today".into(),
            (true, _) => weekday(b.to).into(),
            _ => short_date(b.to),
        },
        tip,
        long: b.long,
        short: b.short,
    }
}

fn hour_column(hour: usize, seconds: f64) -> Column {
    Column {
        label: format!("{hour}:00"),
        tip: format!("{hour}:00 to {}:00\n{}", hour + 1, stats::span(seconds)),
        long: seconds,
        short: 0.0,
    }
}

/// How many of `n` tiles stand beside each other, with no lonely one in the last line.
fn tiles_beside(width: f32, n: usize) -> usize {
    let per = (((width + TILE_GAP) / (168.0 + TILE_GAP)) as usize).clamp(1, n);
    if n % per == 1 && per > 2 {
        per - 1
    } else {
        per
    }
}

/// What watching this counts as.
fn kind_of(v: &Video, shorts_page: bool) -> &'static str {
    if shorts_page || crate::api::is_short(v) {
        stats::SHORT
    } else if v.live {
        stats::LIVE
    } else if crate::downloads::real_id(&v.id).is_none() {
        stats::FILE
    } else {
        stats::VIDEO
    }
}

/// Whether a limit of so many minutes is used up; 0 is no limit. `more` seconds were allowed on
/// top of it.
fn used_up(limit: u32, more: f64, used: f64) -> bool {
    limit > 0 && used >= limit as f64 * 60.0 + more
}

struct Column {
    label: String,
    tip: String,
    long: f64,
    short: f64,
}

fn weekday(day: i64) -> &'static str {
    ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][(day + 3).rem_euclid(7) as usize]
}

/// "Dec 21"
fn short_date(day: i64) -> String {
    let d = crate::util::date(day * 86400);
    d.split(',').next().unwrap_or_default().to_string()
}

fn columns(ui: &mut Ui, cols: &[Column], pal: &Pal, salt: &str) {
    const FOOT: f32 = 26.0;
    const GUTTER: f32 = 52.0;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 200.0), Sense::hover());
    if cols.is_empty() || !ui.is_rect_visible(r) {
        return;
    }
    let most = cols
        .iter()
        .map(|c| c.long + c.short)
        .fold(0.0, f64::max)
        .max(60.0);
    let step = grid(most);
    let top = (most / step).ceil() * step;
    let plot = Rect::from_min_max(r.min + vec2(GUTTER, 8.0), r.max - vec2(0.0, FOOT));
    let p = ui.painter().clone();
    let mut v = 0.0;
    while v <= top + 1.0 {
        let y = plot.bottom() - (v / top) as f32 * plot.height();
        p.hline(plot.x_range(), y, Stroke::new(1.0, pal.line));
        let label = if v == 0.0 {
            "0".to_string()
        } else {
            stats::span(v)
        };
        p.text(
            pos2(plot.left() - 8.0, y),
            Align2::RIGHT_CENTER,
            label,
            regular(11.0),
            pal.sub,
        );
        v += step;
    }
    let slot = plot.width() / cols.len() as f32;
    let bar_w = (slot * 0.62).clamp(2.0, 24.0);
    // As many labels below as fit without touching.
    let each = (54.0 / slot).ceil().max(1.0) as usize;
    let grow = motion::appear(ui.ctx(), ui.scope_id().with((salt, "grow")), 0.45);
    let [blue, orange] = series(pal);
    for (i, c) in cols.iter().enumerate() {
        let x = plot.left() + slot * (i as f32 + 0.5);
        let hot = Rect::from_min_max(
            pos2(x - slot / 2.0, plot.top() - 8.0),
            pos2(x + slot / 2.0, r.bottom()),
        );
        let resp = ui.interact(hot, ui.scope_id().with((salt, i)), Sense::hover());
        let t = motion::hover(ui, resp.id, resp.hovered());
        if t > 0.0 {
            p.rect_filled(
                Rect::from_min_max(hot.min, pos2(hot.right(), plot.bottom())),
                round(4.0),
                pal.fill_hover.gamma_multiply(t * 0.7),
            );
        }
        let tall =
            |s: f64| ((s / top) as f32 * plot.height() * grow).max(if s > 0.0 { 2.0 } else { 0.0 });
        let (long, short) = (tall(c.long), tall(c.short));
        let bar = |from: f32, h: f32, end: bool, color: Color32| {
            let rect = Rect::from_min_max(
                pos2(x - bar_w / 2.0, plot.bottom() - from - h),
                pos2(x + bar_w / 2.0, plot.bottom() - from),
            );
            // Round where the bar ends, square where it stands.
            let c = if end { 4.min((h / 2.0) as u8) } else { 0 };
            p.rect_filled(
                rect,
                CornerRadius {
                    nw: c,
                    ne: c,
                    sw: 0,
                    se: 0,
                },
                color,
            );
        };
        if long > 0.0 {
            bar(0.0, long, short == 0.0, blue);
        }
        if short > 0.0 {
            let gap = if long > 0.0 { 2.0 } else { 0.0 };
            bar(long + gap, short, true, orange);
        }
        if (cols.len() - 1 - i).is_multiple_of(each) {
            p.text(
                pos2(x, plot.bottom() + 14.0),
                Align2::CENTER_CENTER,
                &c.label,
                regular(11.0),
                pal.sub,
            );
        }
        resp.on_hover_text_at_pointer(&c.tip);
    }
}

fn legend(ui: &mut Ui, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let mut x = r.left();
    for (name, color) in ["Videos", "Shorts"].into_iter().zip(series(pal)) {
        ui.painter().rect_filled(
            Rect::from_center_size(pos2(x + 6.0, r.top() + 9.0), vec2(12.0, 12.0)),
            round(3.0),
            color,
        );
        x += 20.0;
        x += text(
            ui.painter(),
            pos2(x, r.top()),
            name,
            spec(regular(12.5), pal.sub, 100.0, 1, 18.0),
        )
        .x + 20.0;
    }
}

/// Numbers with what they are, as many beside each other as fit.
fn tiles(ui: &mut Ui, items: &[(&str, String, String)], pal: &Pal) {
    let w = ui.available_width();
    let gap = TILE_GAP;
    let per = tiles_beside(w, items.len());
    let lines = items.len().div_ceil(per);
    let th = 100.0;
    let (r, _) = ui.allocate_exact_size(
        vec2(w, lines as f32 * th + (lines - 1) as f32 * gap),
        Sense::hover(),
    );
    for (i, (name, value, about)) in items.iter().enumerate() {
        // The last line has fewer, so they are wider there.
        let here = per.min(items.len() - i / per * per);
        let tw = (w - gap * (here - 1) as f32) / here as f32;
        let at = r.min + vec2((i % per) as f32 * (tw + gap), (i / per) as f32 * (th + gap));
        let t = Rect::from_min_size(at, vec2(tw, th));
        let edge = if pal.dark {
            Stroke::NONE
        } else {
            Stroke::new(1.0, pal.line)
        };
        ui.painter()
            .rect(t, round(14.0), pal.card, edge, egui::StrokeKind::Inside);
        let inner = tw - 32.0;
        let line = |y: f32, s: &str, font: egui::FontId, color: Color32, h: f32| {
            text(
                ui.painter(),
                t.min + vec2(16.0, y),
                s,
                spec(font, color, inner, 1, h),
            );
        };
        line(12.0, name, regular(12.5), pal.sub, 18.0);
        line(32.0, value, bold(24.0), pal.text, 32.0);
        line(68.0, about, regular(12.0), pal.sub, 17.0);
    }
}

/// The numbers at the top, for the days `from` to `to`: `watched` seconds in all, and what to say
/// about that.
fn number_tiles(
    ui: &mut Ui,
    rows: &[stats::Row],
    (from, to): (i64, i64),
    (watched, about): (f64, String),
    pal: &Pal,
) {
    let sum = |kind: &str| stats::sum(rows, &[kind], from, to);
    let n = |kind: &str| (sum(kind).round() as usize).to_string();
    let time = |kind: &str| stats::span(sum(kind));
    let shorts = sum(stats::SHORT);
    let share = if watched > 0.0 {
        shorts / watched * 100.0
    } else {
        0.0
    };
    let streak = stats::streak(rows, to);
    let going = match streak {
        0 => "nothing watched yet today",
        1 => "and counting",
        _ => "with something watched",
    };
    let shorts = if shorts > 0.0 {
        format!("{} ({share:.0}%)", stats::span(shorts))
    } else {
        "started".into()
    };
    let far = stats::distance(sum(stats::SCROLL));
    tiles(
        ui,
        &[
            ("Watched", stats::span(watched), about),
            ("Videos", n(stats::VIDEOS), "started".into()),
            ("Shorts", n(stats::SHORTS), shorts),
            ("Scrolled", far, "through pages".into()),
            (
                "Sponsors skipped",
                time(stats::SKIPPED),
                "you didn't watch".into(),
            ),
            ("HomeTube open", time(stats::OPEN), "in front of you".into()),
            ("Days in a row", streak.to_string(), going.into()),
        ],
        pal,
    );
}

fn days_chart(ui: &mut Ui, rows: &[stats::Row], (from, to): (i64, i64), salt: &str, pal: &Pal) {
    let days = to - from + 1;
    let (each, title) = bar_days(days, ui.available_width());
    let cols: Vec<Column> = stats::bars(rows, from, to, each)
        .iter()
        .map(|b| day_column(b, to, days <= 7))
        .collect();
    panel_card(ui, pal, title, "stats-days", |ui| {
        legend(ui, pal);
        columns(ui, &cols, pal, salt);
    });
}

impl App {
    /// Runs all the time, also with the window in the background: counts, and looks at limits.
    pub fn count_usage(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let dt = self
            .usage
            .seen
            .replace(now)
            .map_or(0.0, |t| (now - t).as_secs_f64());
        // A long gap means the computer slept, not that something was watched.
        let dt = if dt > 30.0 { 0.0 } else { dt };
        let local = crate::util::local(crate::util::now());
        let day = stats::day_of(local);
        if limits::settle(&mut self.store.data.settings, day) {
            self.store.touch();
        }
        let st = &self.store.data.settings;
        let (on, limits) = (st.stats, st.limit_day > 0 || st.limit_shorts > 0);
        // A paused history leaves no trace of what was watched here either.
        let named = on && st.keep_history;
        let break_on = st.break_on;
        let s = self.status();
        let shorts_page = self.route() == Route::Shorts;
        let u = &mut self.usage;
        // `raw`: while the window can't be seen, only that is up to date.
        let other = self.focus_in.is_some_and(|w| w != crate::windows::FIRST);
        if on && (other || ctx.input(|i| i.raw.focused)) {
            u.tally.add(day, stats::OPEN, "", "", dt);
            // Reading without touching anything counts as well.
            ctx.request_repaint_after(Duration::from_secs(10));
        }
        let playing = s.loaded && !s.paused && !s.ended && !s.buffering && s.error.is_none();
        let mut kind = stats::VIDEO;
        if let Some(w) = self.playing.watch.as_ref().filter(|_| playing) {
            let v = &w.video;
            if u.video != v.id {
                u.video = v.id.clone();
                (u.played, u.counted) = (0.0, false);
            }
            u.played += dt;
            // Also time asleep, which has to be looked at before this moment takes its place.
            u.rest();
            u.stretch += dt;
            u.played_at = Some(Since::now());
            kind = kind_of(v, shorts_page);
            if on || limits {
                let (id, name) = if named {
                    (&*v.author_id, &*v.author)
                } else {
                    ("", "")
                };
                u.tally.add(day, kind, id, name, dt);
            }
            if on {
                let hour = (local.rem_euclid(86400) / 3600).to_string();
                u.tally.add(day, stats::HOUR, &hour, "", dt);
                // Glanced at isn't watched.
                let short = kind == stats::SHORT;
                if !u.counted && u.played >= if short { 2.0 } else { 10.0 } {
                    u.counted = true;
                    let what = if short { stats::SHORTS } else { stats::VIDEOS };
                    u.tally.add(day, what, "", "", 1.0);
                }
            }
            ctx.request_repaint_after(Duration::from_secs(5));
        }
        u.rest();
        if now - u.flushed > Duration::from_secs(15) {
            self.keep_usage();
        }
        if playing && self.ask.dialog.is_none() && (limits || break_on) {
            self.look_at_limits(ctx, day, kind == stats::SHORT);
        }
    }

    /// Moves what was counted into the library.
    pub fn keep_usage(&mut self) {
        self.usage.flushed = Instant::now();
        let rows = self.usage.tally.take();
        if !rows.is_empty() {
            self.store.count(rows);
        }
    }

    /// What was counted but not written down yet belongs to a profile that is gone.
    pub fn drop_counted(&mut self) {
        self.usage.tally.take();
    }

    pub fn forget_usage(&mut self) {
        self.usage.tally.take();
        self.store.clear_stats();
    }

    /// Called with how far the page is scrolled, every frame it is shown.
    pub fn note_scroll(&mut self, page: u64, at: f32) {
        if !self.store.data.settings.stats {
            return;
        }
        if let Some((p, before)) = self.usage.scroll.replace((page, at)) {
            if p == page {
                let far = (at - before).abs() as f64;
                self.usage
                    .tally
                    .add(stats::today(), stats::SCROLL, "", "", far);
            }
        }
    }

    pub fn note_skip(&mut self, seconds: f64) {
        if self.store.data.settings.stats {
            self.usage
                .tally
                .add(stats::today(), stats::SKIPPED, "", "", seconds);
        }
    }

    /// Seconds watched today: everything, or Shorts alone.
    fn watched_today(&self, shorts: bool) -> f64 {
        let kinds: &[&str] = if shorts {
            &[stats::SHORT]
        } else {
            &stats::WATCHING
        };
        let day = stats::today();
        stats::sum_day(&self.store.data.stats, kinds, day) + self.usage.tally.sum(kinds, day)
    }

    fn look_at_limits(&mut self, ctx: &egui::Context, day: i64, short: bool) {
        let st = &self.store.data.settings;
        let more = [false, true].map(|shorts| limits::extra(st, shorts, day));
        let (all, shorts, every) = (st.limit_day, st.limit_shorts, st.break_every.max(1));
        let (break_on, pause) = (st.break_on, st.break_pause);
        let (dialog, summary) = if used_up(all, more[0], self.watched_today(false)) {
            (Dialog::Limit(false), "That's your limit for today")
        } else if short && used_up(shorts, more[1], self.watched_today(true)) {
            (Dialog::Limit(true), "That's your limit for Shorts today")
        } else if break_on && self.usage.stretch >= every as f64 * 60.0 {
            let watched = self.usage.stretch;
            self.usage.stretch = 0.0;
            (Dialog::Break(watched, pause), "Time for a break")
        } else {
            return;
        };
        if pause || matches!(dialog, Dialog::Limit(_)) {
            self.toggle_pause();
        }
        self.ask.dialog = Some(dialog);
        if !ctx.input(|i| i.raw.focused) && self.opts.screenshot.is_none() {
            crate::updates::notify(summary, "Open HomeTube to go on watching.");
        }
        ctx.request_repaint();
    }

    /// A quarter of an hour on top of what was watched so far today. Only once a day.
    pub fn allow_more(&mut self, shorts: bool) {
        let st = &self.store.data.settings;
        let limit = if shorts {
            st.limit_shorts
        } else {
            st.limit_day
        } as f64
            * 60.0;
        let used = self.watched_today(shorts);
        let more = (used - limit).max(0.0) + MORE;
        limits::allow(&mut self.store.data.settings, shorts, more, stats::today());
        self.store.touch();
    }

    /// Whether today's extra time was taken already.
    pub fn had_more(&self, shorts: bool) -> bool {
        limits::extra(&self.store.data.settings, shorts, stats::today()) > 0.0
    }

    pub fn limit_words(&self, shorts: bool) -> String {
        let said = format!(
            "You've watched {} of {} today.",
            stats::span(self.watched_today(shorts)),
            if shorts { "Shorts" } else { "videos" }
        );
        if self.had_more(shorts) {
            said + " The extra 15 minutes are in there."
        } else {
            said
        }
    }

    /// Two numbers for the You page.
    pub fn stats_glance(&mut self, ui: &mut Ui) {
        let to = stats::today();
        let week = stats::sum(&self.store.data.stats, &stats::WATCHING, to - 6, to);
        let words = format!(
            "{} watched today, {} in the last 7 days.",
            stats::span(self.watched_today(false)),
            stats::span(week)
        );
        crate::app::note(ui, &words, &self.pal);
        ui.add_space(24.0);
    }

    pub fn stats_page(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            app.page_title(ui, ICON_BAR_CHART, "Stats");
            // What is on screen should be what was watched, up to now.
            app.keep_usage();
            let names: Vec<String> = ["Today", "7 days", "30 days", "All time"]
                .map(String::from)
                .into();
            let (pressed, h) = chips(
                ui,
                ui.cursor().min,
                ui.available_width(),
                &names,
                app.usage.range,
                &pal,
            );
            ui.add_space(h + 16.0);
            if let Some(i) = pressed {
                app.usage.range = i;
            }
            let on = app.store.data.settings.stats;
            if !on {
                panel_card(ui, &pal, "Counting is off", "stats-off", |ui| {
                    if button_row(
                        ui,
                        "Nothing new is counted",
                        "Turn it on to see where your time goes. It stays on this computer.",
                        (None, "Turn on", Tone::Strong),
                        &pal,
                    ) {
                        app.store.data.settings.stats = true;
                        app.store.touch();
                    }
                });
                ui.add_space(16.0);
            }
            let rows = std::mem::take(&mut app.store.data.stats);
            app.stats_body(ui, &rows);
            app.store.data.stats = rows;
        });
    }

    fn stats_body(&mut self, ui: &mut Ui, rows: &[stats::Row]) {
        let pal = self.pal;
        let range = self.usage.range;
        let to = stats::today();
        let began = rows.first().map_or(to, |r| r.day);
        let from = first_day(range, began, to);
        let watched = stats::sum(rows, &stats::WATCHING, from, to);
        let about = if range == 0 {
            "so far today".into()
        } else {
            // Days before counting began don't pull the average down.
            let days = (to - from.max(began) + 1).max(1) as f64;
            format!("{} a day", stats::span(watched / days))
        };
        number_tiles(ui, rows, (from, to), (watched, about), &pal);
        ui.add_space(16.0);
        if watched <= 0.0 {
            crate::app::note(
                ui,
                "Nothing watched in this time yet. Come back after a video or two.",
                &pal,
            );
        } else {
            if range > 0 {
                days_chart(ui, rows, (from, to), &format!("days{range}"), &pal);
                ui.add_space(16.0);
            }
            panel_card(ui, &pal, "Time of day", "stats-hours", |ui| {
                let hours = stats::hours(rows, from, to).into_iter().enumerate();
                let cols: Vec<Column> = hours.map(|(h, s)| hour_column(h, s)).collect();
                columns(ui, &cols, &pal, &format!("hours{range}"));
            });
            ui.add_space(16.0);
            self.top_channels(ui, &stats::channels(rows, from, to), range);
        }
        ui.add_space(16.0);
        self.manage_card(ui);
    }

    fn manage_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        panel_card(ui, &pal, "Manage", "stats-manage", |ui| {
            if button_row(
                ui,
                "Limits and breaks",
                "Decide how much is enough",
                (Some(ICON_TIMER.outlined()), "Set up", Tone::Soft),
                &pal,
            ) {
                self.acts.push(Act::OpenSettingsTab(5));
            }
            if button_row(
                ui,
                "Delete stats",
                "Everything counted so far. Your history and playlists stay.",
                (Some(ICON_DELETE.outlined()), "Delete", Tone::Danger),
                &pal,
            ) {
                self.ask.dialog = Some(Dialog::ClearStats);
            }
        });
    }

    fn top_channels(&mut self, ui: &mut Ui, all: &[(String, String, f64, f64)], range: usize) {
        if all.is_empty() {
            return;
        }
        let pal = self.pal;
        let most = all[0].2.max(1.0);
        let [blue, orange] = series(&pal);
        panel_card(
            ui,
            &pal,
            "Channels you watch most",
            "stats-channels",
            |ui| {
                if all.iter().any(|c| c.3 > 0.0) {
                    legend(ui, &pal);
                }
                let grow = motion::appear(ui.ctx(), ui.scope_id().with(("grow", range)), 0.45);
                for (id, name, secs, short) in all.iter().take(10) {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
                    let resp = hit(ui, r, ("top", id)).link_to(name);
                    let t = motion::hover(ui, resp.id, resp.hovered());
                    ui.painter().rect_filled(
                        r.expand2(vec2(12.0, 0.0)),
                        round(10.0),
                        pal.fill_hover.gamma_multiply(t * 0.6),
                    );
                    let at = Rect::from_center_size(
                        pos2(r.left() + 18.0, r.center().y),
                        vec2(36.0, 36.0),
                    );
                    let url = face_key(&self.store.known_avatar(id), id);
                    face(ui, &mut cx!(self), at, &url, name);
                    let x = r.left() + 50.0;
                    let time = galley(
                        ui.painter(),
                        &stats::span(*secs),
                        &spec(medium(13.0), pal.text, 110.0, 1, 18.0),
                    );
                    let w = r.right() - x;
                    ui.painter().galley(
                        pos2(r.right() - time.size().x, r.top() + 8.0),
                        time.clone(),
                        pal.text,
                    );
                    text(
                        ui.painter(),
                        pos2(x, r.top() + 7.0),
                        if name.is_empty() { "A channel" } else { name },
                        spec(medium(14.0), pal.text, w - time.size().x - 16.0, 1, 20.0),
                    );
                    let bar = |from: f32, len: f32, end: bool, color: Color32| {
                        let c = if end { 4 } else { 0 };
                        ui.painter().rect_filled(
                            Rect::from_min_size(
                                pos2(x + from, r.top() + 32.0),
                                vec2(len.max(2.0), 8.0),
                            ),
                            CornerRadius {
                                nw: 0,
                                sw: 0,
                                ne: c,
                                se: c,
                            },
                            color,
                        );
                    };
                    let long = secs - short;
                    let wide = |s: f64| (s / most) as f32 * w * grow;
                    if long > 0.0 {
                        bar(0.0, wide(long), *short <= 0.0, blue);
                    }
                    if *short > 0.0 {
                        let gap = if long > 0.0 { 2.0 } else { 0.0 };
                        bar(wide(long) + gap, wide(*short) - gap, true, orange);
                    }
                    link(&resp, &pal, &mut self.acts, name, || {
                        Act::Go(Route::Channel(id.clone()))
                    });
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_night_asleep_is_a_break() {
        let mut u = Usage {
            stretch: 2400.0,
            played_at: Some(Since::now()),
            ..Default::default()
        };
        u.rest();
        assert_eq!(u.stretch, 2400.0);
        u.played_at = u.played_at.map(|t| t.after_sleeping(8.0 * 3600.0));
        u.rest();
        assert_eq!(u.stretch, 0.0);
    }

    #[test]
    fn the_chart_never_has_too_many_lines() {
        for minutes in [1, 4, 9, 45, 61, 300, 1440, 9000, 90000, 5_000_000] {
            let most = minutes as f64 * 60.0;
            let step = grid(most);
            assert!(step > 0.0 && most / step <= 4.0, "{minutes}");
        }
        assert_eq!(grid(3600.0), 900.0);
    }

    #[test]
    fn days_have_their_names() {
        // 1 January 1970 was a Thursday.
        assert_eq!(weekday(0), "Thu");
        assert_eq!(weekday(4), "Mon");
        assert_eq!(short_date(0), "Jan 1");
    }

    #[test]
    fn a_range_ends_today_and_counts_it() {
        assert_eq!(first_day(0, 5, 100), 100);
        assert_eq!(first_day(1, 5, 100), 94);
        assert_eq!(first_day(2, 5, 100), 71);
        assert_eq!(first_day(3, 5, 100), 5);
        assert_eq!(first_day(3, 200, 100), 100, "a clock that was ahead");
    }

    #[test]
    fn bars_always_fit_the_chart() {
        assert_eq!(bar_days(7, 300.0), (1, "Per day"));
        assert_eq!(bar_days(30, 900.0), (1, "Per day"));
        assert_eq!(bar_days(30, 200.0), (7, "Per week"));
        assert_eq!(bar_days(200, 200.0), (30, "Per month"));
        assert_eq!(bar_days(400, 200.0), (90, "Over time"));
        assert_eq!(bar_days(20_000, 200.0), (365, "Over time"));
    }

    #[test]
    fn a_bar_says_which_days_it_is_for() {
        let bar = |from, to, short| stats::Bar {
            from,
            to,
            long: 60.0,
            short,
        };
        // Day 4 of 1970 was a Monday, 5 January.
        let c = day_column(&bar(4, 4, 0.0), 5, true);
        assert_eq!((&*c.label, &*c.tip), ("Mon", "Mon, Jan 5\nVideos 1 min"));
        let c = day_column(&bar(5, 5, 30.0), 5, true);
        assert_eq!(
            (&*c.label, &*c.tip),
            ("Today", "Today\nVideos 1 min\nShorts 30 s")
        );
        let c = day_column(&bar(0, 5, 0.0), 5, false);
        assert_eq!(
            (&*c.label, &*c.tip),
            ("Jan 6", "Jan 1 to Jan 6\nVideos 1 min")
        );
        assert!(hour_column(23, 0.0).tip.starts_with("23:00 to 24:00"));
    }

    #[test]
    fn no_tile_stands_alone_in_the_last_line() {
        assert_eq!(tiles_beside(2000.0, 7), 7);
        assert_eq!(tiles_beside(1068.0, 7), 5, "6 would leave one over");
        assert_eq!(tiles_beside(528.0, 7), 2, "3 would leave one over");
        assert_eq!(tiles_beside(360.0, 7), 2, "with two it can't be helped");
        assert_eq!(tiles_beside(0.0, 7), 1);
    }

    #[test]
    fn time_counts_as_what_was_watched() {
        let mut v = Video {
            id: "aaaaaaaaaaa".into(),
            length: 600,
            ..Default::default()
        };
        assert_eq!(kind_of(&v, false), stats::VIDEO);
        assert_eq!(kind_of(&v, true), stats::SHORT, "on the page for Shorts");
        v.length = 30;
        assert_eq!(kind_of(&v, false), stats::SHORT);
        (v.length, v.live) = (0, true);
        assert_eq!(kind_of(&v, false), stats::LIVE);
        (v.length, v.live) = (600, false);
        v.id = "file:/tmp/film.mp4".into();
        assert_eq!(kind_of(&v, false), stats::FILE);
    }

    #[test]
    fn a_limit_is_used_up_to_the_minute() {
        assert!(!used_up(0, 0.0, 1e9), "no limit");
        assert!(!used_up(30, 0.0, 1799.0));
        assert!(used_up(30, 0.0, 1800.0));
        assert!(!used_up(30, MORE, 1800.0));
        assert!(used_up(30, MORE, 2700.0));
    }
}
