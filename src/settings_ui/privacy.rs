//! Settings › Privacy.

use crate::app::App;
use crate::rows::*;
use crate::store::Settings;
use crate::theme::Pal;
use eframe::egui::Ui;

const YOUTUBE: &str = "youtube";
const SERVER: &str = "server";

/// Who learns what, with the choice of where videos come from.
fn source_note(direct: bool, proxy: bool) -> &'static str {
    match (direct, proxy) {
        (true, false) => "YouTube sees your internet address and what you search and watch, but no account.",
        (true, true) => "YouTube sees your proxy's address and what is searched and watched, but no account.",
        (false, _) => "Your Invidious server asks YouTube. One on this computer uses your own internet address.",
    }
}

/// What a server may leave to YouTube.
fn server_rows(ui: &mut Ui, s: &mut Settings, pal: &Pal) {
    toggle_row(
        ui,
        "Stream through server",
        "Your server gets the videos, not this app. If it can't, you are asked first.",
        &mut s.through_server,
        pal,
    );
    toggle_row(
        ui,
        "Never contact YouTube directly",
        "What your server can't give doesn't play. Downloads still go to YouTube.",
        &mut s.strict_server_only,
        pal,
    );
}

impl App {
    pub(super) fn tab_privacy(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        section(ui, &pal, "", "tab-privacy", |ui| {
            let mut from = if s.direct() { YOUTUBE } else { SERVER }.to_string();
            word_row(
                ui,
                "source",
                "Get videos from",
                source_note(s.direct(), !s.proxy.trim().is_empty()),
                &[(YOUTUBE, "YouTube"), (SERVER, "Own server")],
                &mut from,
                &pal,
            );
            if (from == YOUTUBE) != s.direct() {
                s.come_from_youtube(from == YOUTUBE);
            }
            if !s.direct() {
                server_rows(ui, s, &pal);
            }
            toggle_row(
                ui,
                "Save history",
                "What you watch and search, kept only on this computer",
                &mut s.keep_history,
                &pal,
            );
            toggle_row(
                ui,
                "Search suggestions",
                if s.direct() {
                    "Sends what you type to YouTube while you type"
                } else {
                    "Sends what you type to your server while you type"
                },
                &mut s.search_suggestions,
                &pal,
            );
        });

        self.password_card(ui, s);
    }
}
