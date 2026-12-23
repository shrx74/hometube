//! History.

use super::{field_in, holds};
use crate::app::{cx, App, Dialog};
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

impl App {
    pub(super) fn history(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let width = ui.available_width().min(1200.0);
            app.page_title(ui, None, "Watch history");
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
            if pill(
                ui,
                r.min + vec2(316.0, 4.0),
                Some(ICON_DELETE.outlined()),
                "Clear",
                Tone::Plain,
                &pal,
            )
            .clicked()
            {
                app.ask.dialog = Some(Dialog::ClearHistory);
            }
            let keeping = app.store.data.settings.keep_history;
            let label = if keeping { "Pause" } else { "Turn on" };
            if pill(
                ui,
                r.min + vec2(316.0 + pill_width(ui, true, "Clear") + 8.0, 4.0),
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
            let find = app.entry_mut().text.to_lowercase();
            let list: Vec<_> = app
                .store
                .data
                .history
                .iter()
                .filter(|h| holds(&h.video, &find))
                .cloned()
                .collect();
            if list.is_empty() {
                notice(
                    ui,
                    &cx!(app),
                    ICON_HISTORY,
                    if find.is_empty() {
                        "This list has no videos"
                    } else {
                        "Nothing in your history matches"
                    },
                    "",
                    None,
                );
            }
            let today = local(now());
            let mut day = String::new();
            for h in &list {
                let name = day_name(local(h.at), today);
                if name != day {
                    let (r, _) = ui.allocate_exact_size(vec2(width, 56.0), Sense::hover());
                    text(
                        ui.painter(),
                        r.min + vec2(0.0, 14.0),
                        &name,
                        spec(bold(20.0), pal.text, 400.0, 1, 28.0),
                    );
                    day = name;
                }
                ui.scope(|ui| {
                    ui.set_max_width(width);
                    let cx = &mut cx!(app);
                    let r = video_row(ui, cx, &h.video, 246.0, Some("history"), true);
                    link(&r, &pal, cx.acts, &h.video.title, || play(&h.video));
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
