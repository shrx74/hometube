//! History.

use super::{field_in, holds};
use crate::app::{cx, note, App, Dialog};
use crate::store::Seen;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{vec2, Sense, Ui};
use egui_material_icons::icons::*;

/// What the day of `at` is called, seen from `now`; both in the person's own time.
fn day_name(at: i64, now: i64) -> String {
    match now.div_euclid(86_400) - at.div_euclid(86_400) {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => date(at),
    }
}

/// What stands below each other in the history.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    /// A new day begins, with a video from this time.
    Day(i64),
    /// The one at this place in the history.
    Video(usize),
}

impl Line {
    fn height(self) -> f32 {
        match self {
            Self::Day(_) => 56.0,
            Self::Video(_) => row_height(PICTURE),
        }
    }
}

/// How wide the pictures are.
const PICTURE: f32 = 246.0;

/// The videos with `find` in them, each day under its own heading. `local` gives the person's own
/// time.
fn lines(history: &[Seen], find: &str, local: impl Fn(i64) -> i64) -> Vec<Line> {
    let mut out = Vec::with_capacity(history.len() + 64);
    let mut day = None;
    for (i, h) in history.iter().enumerate() {
        if !holds(&h.video, find) {
            continue;
        }
        let at = local(h.at);
        let this = at.div_euclid(86_400);
        if day != Some(this) {
            out.push(Line::Day(at));
            day = Some(this);
        }
        out.push(Line::Video(i));
    }
    out
}

/// What an empty page says. `any`: there are videos, but none with what is searched for.
fn when_empty(any: bool, keeping: bool) -> (&'static str, &'static str) {
    match (any, keeping) {
        (true, _) => ("Nothing in your history matches", "Try other words."),
        (_, true) => (
            "Nothing watched yet",
            "Videos you watch show up here. The list stays on this computer.",
        ),
        (_, false) => (
            "Your history is paused",
            "What you watch isn't kept. Turn it on to find videos again later.",
        ),
    }
}

impl App {
    pub(super) fn history(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let width = ui.available_width().min(1200.0);
            app.page_title(ui, ICON_HISTORY, "Watch history");
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
            let typed = &mut app.entry_mut().text;
            field_in(
                ui,
                r.min,
                300.0,
                "find",
                "Search watch history",
                typed,
                &pal,
            );
            let mut at = r.min + vec2(316.0, 4.0);
            let any = !app.store.data.history.is_empty();
            if any
                && pill(
                    ui,
                    at,
                    Some(ICON_DELETE.outlined()),
                    "Clear",
                    Tone::Plain,
                    &pal,
                )
                .clicked()
            {
                app.ask.dialog = Some(Dialog::ClearHistory);
            }
            if any {
                at.x += pill_width(ui, true, "Clear") + 8.0;
            }
            let keeping = app.store.data.settings.keep_history;
            let label = if keeping { "Pause" } else { "Turn on" };
            if pill(
                ui,
                at,
                Some(if keeping { ICON_PAUSE } else { ICON_PLAY_ARROW }),
                label,
                Tone::Plain,
                &pal,
            )
            .clicked()
            {
                app.store.data.settings.keep_history = !keeping;
                app.store.touch();
            }
            if !keeping && any {
                note(
                    ui,
                    "Your history is paused. What you watch now isn't added to it.",
                    &pal,
                );
                ui.add_space(8.0);
            }
            let find = app.entry_mut().text.to_lowercase();
            let list = lines(&app.store.data.history, &find, local);
            if list.is_empty() {
                let (title, hint) = when_empty(any, keeping);
                notice(ui, &cx!(app), ICON_HISTORY, title, hint, None);
            }
            let today = local(now());
            let heights: Vec<f32> = list.iter().map(|l| l.height()).collect();
            long_list(ui, &heights, |ui, n| match list[n] {
                Line::Day(at) => {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(width, list[n].height()), Sense::hover());
                    text(
                        ui.painter(),
                        r.min + vec2(0.0, 14.0),
                        &day_name(at, today),
                        spec(bold(20.0), pal.text, 400.0, 1, 28.0),
                    );
                    None
                }
                Line::Video(i) => {
                    let v = app.store.data.history.get(i)?.video.clone();
                    let shown = ui.scope(|ui| {
                        ui.set_max_width(width);
                        let cx = &mut cx!(app);
                        let r = video_row(ui, cx, &v, PICTURE, Some("history"), true);
                        link(&r, &pal, cx.acts, &v.title, || play(&v));
                        r
                    });
                    Some(shown.inner)
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_day_has_its_heading_also_while_searching() {
        const DAY: i64 = 86_400;
        let seen = |title: &str, at| Seen {
            video: crate::api::Video {
                title: title.into(),
                ..Default::default()
            },
            at,
            ..Default::default()
        };
        let all = [
            seen("Tides", 9 * DAY + 5),
            seen("Bread", 9 * DAY),
            seen("Bread again", 9 * DAY - 1),
            seen("Tides too", 7 * DAY),
        ];
        use Line::{Day, Video};
        let utc = |t| t;
        assert_eq!(
            lines(&all, "", utc),
            [
                Day(9 * DAY + 5),
                Video(0),
                Video(1),
                Day(9 * DAY - 1),
                Video(2),
                Day(7 * DAY),
                Video(3)
            ]
        );
        assert_eq!(
            lines(&all, "tides", utc),
            [Day(9 * DAY + 5), Video(0), Day(7 * DAY), Video(3)]
        );
        // Days begin at the person's own midnight.
        let west = |t| t - 10;
        assert_eq!(
            lines(&all[1..3], "", west),
            [Day(9 * DAY - 10), Video(0), Video(1)]
        );
        assert!(lines(&all, "nothing", utc).is_empty());
    }

    #[test]
    fn days_are_counted_from_midnight() {
        const HOUR: i64 = 3600;
        // Half past midnight on 2 January 1970.
        let now = 24 * HOUR + HOUR / 2;
        assert_eq!(day_name(now, now), "Today");
        assert_eq!(day_name(24 * HOUR, now), "Today");
        assert_eq!(day_name(24 * HOUR - 1, now), "Yesterday", "an hour ago");
        assert_eq!(day_name(0, now), "Yesterday");
        assert_eq!(day_name(-1, now), "Dec 31, 1969");
        // A clock that was wrong once.
        assert_eq!(day_name(3 * 24 * HOUR, now), "Jan 4, 1970");
    }
}
