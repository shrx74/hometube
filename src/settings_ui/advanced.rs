//! Settings › Advanced.

use crate::app::{note, App};
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::Ui;
use egui_material_icons::icons::*;

const BROWSERS: [(&str, &str); 8] = [
    ("", "None"),
    ("firefox", "Firefox"),
    ("chrome", "Chrome"),
    ("chromium", "Chromium"),
    ("brave", "Brave"),
    ("edge", "Edge"),
    ("vivaldi", "Vivaldi"),
    ("opera", "Opera"),
];

impl App {
    pub(super) fn tab_advanced(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;

        panel_card(ui, &pal, "Servers", "tab-adv-server", |ui| {
            if action_row(
                ui,
                "Video server",
                &s.server,
                &[(Some(ICON_DNS.outlined()), "Manage", Tone::Soft)],
                &pal,
            )[0]
            .clicked()
            {
                self.acts.push(Act::Go(Route::Server));
            }
            toggle_row(
                ui,
                "Faster subscriptions",
                "Reads each channel's feed instead of asking the server for everything",
                &mut s.rss_feeds,
                &pal,
            );

            let mut bad = false;
            let mut server =
                |ui: &mut Ui, label: &str, usual: &str, input: &mut String, saved: &mut String| {
                    if !saved_field_row(ui, label, "", usual, input, saved, &pal) {
                        return;
                    }
                    let typed = input.trim().trim_end_matches('/').to_string();
                    // Emptied means back to the usual one.
                    let next = if typed.is_empty() {
                        usual.to_string()
                    } else {
                        typed
                    };
                    if next.starts_with("https://") || next.starts_with("http://") {
                        *input = next.clone();
                        *saved = next;
                    } else {
                        bad = true;
                    }
                };
            server(
                ui,
                "SponsorBlock server",
                crate::sponsor::SERVER,
                &mut self.prefs.sponsor_server,
                &mut s.sponsor_server,
            );
            server(
                ui,
                "DeArrow server",
                "https://sponsor.ajay.app",
                &mut self.prefs.dearrow_server,
                &mut s.dearrow_server,
            );
            if bad {
                self.toast("A server address starts with https:// or http://");
            }

            let mut typed = std::mem::take(&mut self.prefs.proxy);
            let save = saved_field_row(
                ui,
                "Proxy",
                "HTTP, SOCKS5 or Tor, like socks5h://127.0.0.1:9050",
                "None",
                &mut typed,
                &s.proxy,
                &pal,
            );
            self.prefs.proxy = typed;
            if save {
                let typed = self.prefs.proxy.trim().to_string();
                match crate::net::validate_proxy(&typed) {
                    Ok(_) => {
                        self.toast(if typed.is_empty() {
                            "Proxy removed"
                        } else {
                            "Proxy saved"
                        });
                        s.proxy = typed;
                    }
                    Err(e) => self.toast(&e),
                }
            }
            note(
                ui,
                "The proxy covers this app. A server on this computer doesn't use it: that asks YouTube from your own address.",
                &pal,
            );
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "External player", "tab-adv-ext", |ui| {
            let known = ["mpv", "vlc"];
            let on = known.iter().position(|p| *p == s.ext_player).unwrap_or(2);
            if let Some(i) = segmented_row(
                ui,
                "ext-player",
                "Open videos in",
                "From a video's menu",
                &["mpv", "VLC", "Other"],
                on,
                &pal,
            ) {
                s.ext_player = known.get(i).copied().unwrap_or("").into();
                self.prefs.player = s.ext_player.clone();
            }
            if on == 2 {
                field_row(
                    ui,
                    "Command",
                    "Its name, or the full path to it",
                    "celluloid",
                    &mut self.prefs.player,
                    &pal,
                );
                // Typing "mpv" is not finished typing "mpvnet": only leave this choice by a press.
                let typed = self.prefs.player.trim();
                if !known.contains(&typed) {
                    s.ext_player = typed.into();
                }
            }
            field_row(
                ui,
                "Extra arguments",
                "",
                "--fs",
                &mut self.prefs.player_args,
                &pal,
            );
            s.ext_player_args = self.prefs.player_args.clone();
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "Tools & screenshots", "tab-adv-tools", |ui| {
            let blabels: Vec<&str> = BROWSERS.iter().map(|(_, l)| *l).collect();
            let bon = BROWSERS
                .iter()
                .position(|(k, _)| *k == s.dl_browser)
                .unwrap_or(0);
            if let Some(i) = dropdown_row(
                ui,
                "dl-browser",
                "Browser sign-in",
                "For downloads that need an account",
                &blabels,
                bon,
                &pal,
            ) {
                s.dl_browser = BROWSERS[i].0.into();
            }

            toggle_row(
                ui,
                "Check for yt-dlp updates automatically",
                "Checks GitHub once a week",
                &mut s.auto_update_tools,
                &pal,
            );

            let usual = crate::store::default_screenshot_dir(self.store.dir());
            field_row(
                ui,
                "Screenshots folder",
                "Empty is the usual one",
                &usual.to_string_lossy(),
                &mut self.prefs.screenshot_dir,
                &pal,
            );
            s.screenshot_dir = self.prefs.screenshot_dir.clone();
            toggle_row(
                ui,
                "Copy screenshot path",
                "So it can be pasted elsewhere",
                &mut s.screenshot_copy,
                &pal,
            );
        });
    }
}
