//! Settings › Advanced.

use super::{button_row, word_row};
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

/// The players that need no more than their name.
const PLAYERS: [&str; 2] = ["mpv", "vlc"];

/// Which of the choices is on; the last one is for any other player.
fn player_choice(player: &str) -> usize {
    let known = PLAYERS.iter().position(|p| *p == player);
    known.unwrap_or(PLAYERS.len())
}

/// The address of a server as it is kept. Emptied means back to the usual one, and nothing comes
/// back for something that isn't an address.
fn address(typed: &str, usual: &str) -> Option<String> {
    let typed = typed.trim().trim_end_matches('/');
    let next = if typed.is_empty() { usual } else { typed };
    let web = next.starts_with("https://") || next.starts_with("http://");
    web.then(|| next.to_string())
}

impl App {
    pub(super) fn tab_advanced(&mut self, ui: &mut Ui, s: &mut Settings) {
        self.servers_card(ui, s);
        ui.add_space(16.0);
        self.ext_player_card(ui, s);
        ui.add_space(16.0);
        self.tools_card(ui, s);
    }

    fn servers_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;

        panel_card(ui, &pal, "Servers", "tab-adv-server", |ui| {
            let manage = (Some(ICON_DNS.outlined()), "Manage", Tone::Soft);
            let direct = "None. Videos come from YouTube";
            let now = if s.direct() { direct } else { &s.server };
            if button_row(ui, "Video server", now, manage, &pal) {
                self.acts.push(Act::Go(Route::Server));
            }
            toggle_row(
                ui,
                "Faster subscriptions",
                "Asks for each channel's feed, which is shorter than its page",
                &mut s.rss_feeds,
                &pal,
            );

            let mut bad = false;
            let mut server =
                |ui: &mut Ui, label: &str, usual: &str, input: &mut String, saved: &mut String| {
                    if !saved_field_row(ui, label, "", usual, input, saved, &pal) {
                        return;
                    }
                    match address(input, usual) {
                        Some(next) => {
                            *input = next.clone();
                            *saved = next;
                        }
                        None => bad = true,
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
                "The proxy covers this app and the programs it starts. A server on this computer doesn't use it and asks YouTube from your own address. Discord and links that open in your browser don't use it either.",
                &pal,
            );
        });
    }

    /// Which other program a video can be opened in.
    fn ext_player_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "External player", "tab-adv-ext", |ui| {
            let on = player_choice(&s.ext_player);
            if let Some(i) = segmented_row(
                ui,
                "ext-player",
                "Open videos in",
                "From a video's menu",
                &["mpv", "VLC", "Other"],
                on,
                &pal,
            ) {
                s.ext_player = PLAYERS.get(i).copied().unwrap_or("").into();
                self.prefs.player = s.ext_player.clone();
            }
            if on == PLAYERS.len() {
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
                if !PLAYERS.contains(&typed) {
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
    }

    /// The programs downloads need, and where pictures of videos go.
    fn tools_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Tools & screenshots", "tab-adv-tools", |ui| {
            word_row(
                ui,
                "dl-browser",
                "Browser sign-in",
                "For downloads that need an account",
                &BROWSERS,
                &mut s.dl_browser,
                &pal,
            );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_emptied_server_is_the_usual_one() {
        let usual = "https://usual.example";
        let kept = |typed| address(typed, usual);
        assert_eq!(kept("  ").as_deref(), Some(usual));
        assert_eq!(kept("/").as_deref(), Some(usual));
        assert_eq!(
            kept(" http://a.example// ").as_deref(),
            Some("http://a.example")
        );
        assert_eq!(kept("a.example"), None);
        assert_eq!(kept("file:///etc"), None);
    }

    #[test]
    fn any_other_player_can_be_typed() {
        assert_eq!(player_choice("mpv"), 0);
        assert_eq!(player_choice("vlc"), 1);
        assert_eq!(player_choice("mpvnet"), 2);
        assert_eq!(player_choice(""), 2);
    }
}
