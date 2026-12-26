//! Settings › SponsorBlock & DeArrow.

use super::button_row;
use crate::api::Fetch;
use crate::app::{note, App};
use crate::rows::*;
use crate::sponsor::KINDS as MARKS;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::Ui;
use egui_material_icons::icons::*;

impl App {
    pub(super) fn tab_sponsor_dearrow(&mut self, ui: &mut Ui, s: &mut Settings) {
        self.sponsor_card(ui, s);
        self.dearrow_card(ui, s);
    }

    fn dearrow_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        section(ui, &pal, "DeArrow", "tab-dearrow", |ui| {
            toggle_row(
                ui,
                "Use DeArrow",
                "Asks the DeArrow server for better titles and pictures, but not by a video's full ID",
                &mut s.dearrow,
                &pal,
            );
            if !s.dearrow {
                return;
            }
            toggle_grid(
                ui,
                &pal,
                &mut [
                    ("Clean titles", "", &mut s.dearrow_titles),
                    ("Title Case", "", &mut s.dearrow_title_case),
                    (
                        "Clean thumbnails",
                        "Sends the full video ID to the thumbnail service",
                        &mut s.dearrow_thumbs,
                    ),
                ],
            );
            self.server_row(
                ui,
                "DeArrow server",
                "https://sponsor.ajay.app",
                |p| &mut p.dearrow_server,
                &mut s.dearrow_server,
            );
            let (checked, improved) = self.dearrow.stats();
            let status = self
                .prefs
                .dearrow_said
                .clone()
                .unwrap_or_else(|| format!("{checked} titles checked, {improved} improved"));
            let testing = self.prefs.dearrow_test.is_some();
            let b = action_row(
                ui,
                "Connection",
                About::Now(&status),
                &[
                    (Some(ICON_REFRESH), "Clear cache", Tone::Soft),
                    (
                        Some(ICON_CHECK_CIRCLE.outlined()),
                        if testing { "Testing…" } else { "Test" },
                        Tone::Soft,
                    ),
                ],
                &pal,
            );
            if b[0].clicked() {
                self.dearrow.clear();
                self.prefs.dearrow_said = None;
                self.toast("DeArrow cache cleared");
            }
            if b[1].clicked() && !testing {
                let api = self.api.clone();
                let srv = s.dearrow_server.clone();
                self.prefs.dearrow_test = Some(Fetch::run(ui.ctx(), move || {
                    crate::dearrow::test_connection(&api, &srv)
                }));
            }
        });
    }

    /// Which parts of a video are skipped, and on which channels none are.
    fn sponsor_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        section(ui, &pal, "", "tab-sb", |ui| {
            toggle_row(
                ui,
                "Use SponsorBlock",
                "Asks the SponsorBlock server about each video, but not by its full ID",
                &mut s.sponsor_block,
                &pal,
            );
            if s.sponsor_block {
                toggle_row(ui, "Skip silently", "", &mut s.sponsor_quiet, &pal);
                toggle_row(
                    ui,
                    "Show highlights",
                    "Marks the best part of a video, with a button that jumps to it",
                    &mut s.highlights,
                    &pal,
                );
                for (i, mark) in MARKS.iter().enumerate() {
                    if let Some(m) = kind_row(ui, i, s.sponsor_mode(i), &pal) {
                        s.sponsor.insert(mark.key.into(), m);
                    }
                }
                self.server_row(
                    ui,
                    "SponsorBlock server",
                    crate::sponsor::SERVER,
                    |p| &mut p.sponsor_server,
                    &mut s.sponsor_server,
                );
                let allow = self.store.data.sponsor_allowlist.clone();
                if !allow.is_empty() {
                    ui.add_space(12.0);
                    sub_heading(ui, "Never skip on", &pal);
                    for ch in &allow {
                        if button_row(ui, &ch.name, "", (None, "Remove", Tone::Soft), &pal) {
                            self.store.toggle_sponsor_allow(&ch.id, &ch.name);
                        }
                    }
                }
                ui.add_space(8.0);
                note(
                    ui,
                    "Powered by the SponsorBlock community (sponsor.ajay.app), CC BY-NC-SA 4.0.",
                    &pal,
                );
            }
        });
    }
}
