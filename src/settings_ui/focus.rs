//! Settings › Focus.

use super::{amount_row, button_row, Amount};
use crate::app::{App, Dialog};
use crate::limits;
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::{Key, Ui};
use egui_material_icons::icons::*;

/// A limit of some minutes; none is "Off".
fn limit<'a>(
    id: &'a str,
    label: &'a str,
    about: &'a str,
    steps: &'a [u32],
    now: u32,
) -> Amount<'a> {
    let shown = match now {
        0 => "Off".to_string(),
        m => crate::stats::span(m as f64 * 60.0),
    };
    Amount {
        id,
        label,
        about,
        steps,
        shown,
    }
}

/// What stands below a daily limit; `counts` is the one of today.
fn limit_about(counts: u32, waits: bool, strict: bool) -> String {
    if waits {
        let today = crate::stats::span(counts as f64 * 60.0);
        format!("From tomorrow. Today it stays at {today}.")
    } else if counts == 0 || !strict {
        "The video pauses then and you're asked".into()
    } else {
        "A stricter limit counts at once, a looser one from tomorrow".into()
    }
}

fn counted(rows: &[crate::stats::Row]) -> String {
    match rows.chunk_by(|a, b| a.day == b.day).count() {
        0 => "Nothing counted yet".into(),
        days => format!("{} counted", crate::util::count(days, "day")),
    }
}

impl App {
    pub(super) fn tab_focus(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Calm mode", "tab-calm", |ui| {
            let mut on = s.calm;
            toggle_row(
                ui,
                "Only what I chose",
                "Begins with your subscriptions. Home, related videos, Shorts, previews and view counts are hidden, and no video starts by itself. Turning it off brings everything back.",
                &mut on,
                &pal,
            );
            crate::calm::set(s, on);
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "Hide", "tab-df", |ui| {
            toggle_grid(
                ui,
                &pal,
                &mut [
                    (
                        "Home",
                        "HomeTube begins with Subscriptions",
                        &mut s.hide_home,
                    ),
                    ("Related videos", "", &mut s.hide_related),
                    ("Comments", "", &mut s.hide_comments),
                    ("Live chat", "", &mut s.hide_chat),
                    ("View counts", "", &mut s.hide_views),
                    ("Like counts", "", &mut s.hide_likes),
                    ("Subscriber counts", "", &mut s.hide_subs),
                ],
            );
        });

        ui.add_space(16.0);
        self.limits_cards(ui, s);

        ui.add_space(16.0);
        self.filters_card(ui);
    }

    /// Words and channels that are hidden everywhere.
    fn filters_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        panel_card(ui, &pal, "Filters", "tab-filters", |ui| {
            let mut words = std::mem::take(&mut self.prefs.keyword);
            let r = field_row(
                ui,
                "Blocked words",
                "Videos with these in the title are hidden. Enter adds one.",
                "Add a word",
                &mut words,
                &pal,
            );
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if enter && !words.trim().is_empty() {
                let kw = words.trim().to_string();
                if self.store.add_blocked_keyword(&kw) {
                    self.toast(&format!("Hiding titles with \"{kw}\""));
                }
                words.clear();
                // Ready for the next word.
                r.request_focus();
            }
            self.prefs.keyword = words;
            let kws = self.store.data.blocked_keywords.clone();
            if !kws.is_empty() {
                ui.add_space(6.0);
                if let Some(i) = tags(ui, &kws, "Allow again", &pal) {
                    self.store.remove_blocked_keyword(&kws[i]);
                }
            }
            let blocked_chs = self.store.data.blocked_channels.clone();
            if !blocked_chs.is_empty() {
                ui.add_space(8.0);
                sub_heading(ui, "Hidden channels", &pal);
                for ch in &blocked_chs {
                    if button_row(ui, &ch.name, "", (None, "Unhide", Tone::Soft), &pal) {
                        self.store.unblock_channel(&ch.id);
                    }
                }
            }
        });
    }

    /// A daily limit. A looser one says that it counts from tomorrow.
    fn limit_row(
        &mut self,
        ui: &mut Ui,
        s: &mut Settings,
        shorts: bool,
        (id, label, steps): (&str, &str, &[u32]),
    ) {
        let counts = if shorts { s.limit_shorts } else { s.limit_day };
        let about = limit_about(counts, limits::waits(s, shorts), s.limit_strict);
        let before = limits::chosen(s, shorts);
        let mut new = before;
        let row = limit(id, label, &about, steps, before);
        amount_row(ui, &row, &mut new, &self.pal);
        if new == before {
            return;
        }
        let now = ui.input(|i| i.time);
        let held = &mut self.prefs.limits_were[usize::from(shorts)];
        let was = held.filter(|(_, until)| now < *until);
        let was = was.map_or(counts, |(was, _)| was);
        *held = Some((was, now + 60.0));
        limits::choose(s, shorts, new, was, crate::stats::today());
    }

    /// Settings › Focus: limits, breaks, and whether to count at all.
    fn limits_cards(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Time limits & breaks", "tab-limits", |ui| {
            const DAY: [u32; 11] = [0, 15, 30, 45, 60, 90, 120, 180, 240, 300, 360];
            const SHORTS: [u32; 9] = [0, 5, 10, 15, 20, 30, 45, 60, 90];
            const BREAK: [u32; 9] = [5, 10, 15, 20, 30, 45, 60, 90, 120];
            self.limit_row(ui, s, false, ("limit-day", "Watching per day", &DAY));
            if !s.no_shorts {
                self.limit_row(ui, s, true, ("limit-shorts", "Shorts per day", &SHORTS));
            }
            if s.limit_day > 0 || s.limit_shorts > 0 {
                toggle_row(
                    ui,
                    "Strict limits",
                    "A looser limit counts from tomorrow, and there are 15 more minutes only once a day",
                    &mut s.limit_strict,
                    &pal,
                );
            }
            toggle_row(
                ui,
                "Break reminder",
                "After watching for a while without a rest",
                &mut s.break_on,
                &pal,
            );
            if s.break_on {
                amount_row(
                    ui,
                    &limit("break-every", "Remind me every", "", &BREAK, s.break_every),
                    &mut s.break_every,
                    &pal,
                );
                toggle_row(
                    ui,
                    "Pause the video for a break",
                    "",
                    &mut s.break_pause,
                    &pal,
                );
            }
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Stats", "tab-stats", |ui| {
            toggle_row(
                ui,
                "Count what I watch",
                "Time, channels, Shorts and scrolling. Kept only on this computer.",
                &mut s.stats,
                &pal,
            );
            let b = action_row(
                ui,
                "Your stats",
                &counted(&self.store.data.stats),
                &[
                    (Some(ICON_BAR_CHART), "Open", Tone::Soft),
                    (Some(ICON_DELETE.outlined()), "Delete", Tone::Danger),
                ],
                &pal,
            );
            if b[0].clicked() {
                self.acts.push(Act::Go(Route::Stats));
            }
            if b[1].clicked() {
                self.ask.dialog = Some(Dialog::ClearStats);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_limit_is_off_and_not_zero_minutes() {
        let shown = |now| limit("", "", "", &[0, 90], now).shown;
        assert_eq!(shown(0), "Off");
        assert_eq!(shown(45), "45 min");
        assert_eq!(shown(90), "1 h 30 min");
    }

    #[test]
    fn stats_are_counted_in_days() {
        let row = |day| crate::stats::Row {
            day,
            ..Default::default()
        };
        assert_eq!(counted(&[]), "Nothing counted yet");
        assert_eq!(counted(&[row(5), row(5)]), "1 day counted");
        assert_eq!(counted(&[row(5), row(5), row(9)]), "2 days counted");
    }
}
