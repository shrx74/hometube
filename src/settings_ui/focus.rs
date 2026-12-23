//! Settings › Focus.

use crate::app::App;
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::{Key, Ui};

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
}
