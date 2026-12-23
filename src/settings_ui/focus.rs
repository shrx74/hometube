//! Settings › Focus.

use crate::app::{App, Dialog};
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::{Key, Ui};
use egui_material_icons::icons::*;

impl App {
    pub(super) fn tab_focus(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Hide", "tab-df", |ui| {
            toggle_grid(
                ui,
                &pal,
                &mut [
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
                    if action_row(ui, &ch.name, "", &[(None, "Unhide", Tone::Soft)], &pal)[0]
                        .clicked()
                    {
                        self.store.unblock_channel(&ch.id);
                    }
                }
            }
        });
    }

    /// Settings › Focus: limits, breaks, and whether to count at all.
    fn limits_cards(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Time limits & breaks", "tab-limits", |ui| {
            const DAY: [u32; 11] = [0, 15, 30, 45, 60, 90, 120, 180, 240, 300, 360];
            const SHORTS: [u32; 9] = [0, 5, 10, 15, 20, 30, 45, 60, 90];
            const BREAK: [u32; 9] = [5, 10, 15, 20, 30, 45, 60, 90, 120];
            let pick = |ui: &mut Ui,
                        id: &str,
                        label: &str,
                        about: &str,
                        steps: &[u32],
                        value: &mut u32| {
                let at = steps.iter().rposition(|m| m <= value).unwrap_or(0);
                let mut x = at as f32;
                let shown = match *value {
                    0 => "Off".to_string(),
                    m => crate::stats::span(m as f64 * 60.0),
                };
                let last = (steps.len() - 1) as f32;
                if slider_row(ui, id, label, about, &mut x, 0.0, last, 1.0, &shown, &pal) {
                    *value = steps[(x.round() as usize).min(steps.len() - 1)];
                }
            };
            pick(
                ui,
                "limit-day",
                "Watching per day",
                "The video pauses and you're asked",
                &DAY,
                &mut s.limit_day,
            );
            if !s.no_shorts {
                pick(
                    ui,
                    "limit-shorts",
                    "Shorts per day",
                    "",
                    &SHORTS,
                    &mut s.limit_shorts,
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
                pick(
                    ui,
                    "break-every",
                    "Remind me every",
                    "",
                    &BREAK,
                    &mut s.break_every,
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
                &if self.store.data.stats.is_empty() {
                    "Nothing counted yet".to_string()
                } else {
                    let days = self
                        .store
                        .data
                        .stats
                        .chunk_by(|a, b| a.day == b.day)
                        .count();
                    format!("{} counted", crate::util::count(days, "day"))
                },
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
