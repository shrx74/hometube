//! Settings › Network.

use super::button_row;
use crate::app::App;
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::Ui;
use egui_material_icons::icons::*;

/// The address of a server as it is kept. Emptied means back to the usual one, and nothing comes
/// back for something that isn't an address.
fn address(typed: &str, usual: &str) -> Option<String> {
    let typed = typed.trim().trim_end_matches('/');
    let next = if typed.is_empty() { usual } else { typed };
    let web = next.starts_with("https://") || next.starts_with("http://");
    web.then(|| next.to_string())
}

impl App {
    pub(super) fn tab_network(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        section(ui, &pal, "", "tab-network", |ui| {
            let manage = (Some(ICON_DNS.outlined()), "Manage", Tone::Soft);
            let now = if s.direct() { "Not used" } else { &s.server };
            if button_row(ui, "Video server", About::Now(now), manage, &pal) {
                self.acts.push(Act::Go(Route::Server));
            }
            self.proxy_row(ui, s);
            toggle_row(
                ui,
                "Faster subscriptions",
                "Asks for each channel's feed, which is shorter than its page",
                &mut s.rss_feeds,
                &pal,
            );
        });
    }

    fn proxy_row(&mut self, ui: &mut Ui, s: &mut Settings) {
        let mut typed = std::mem::take(&mut self.prefs.proxy);
        let save = saved_field_row(
            ui,
            "Proxy",
            "HTTP, SOCKS5 or Tor. A server on this computer, Discord, and links that open in your browser don't use it.",
            "socks5h://127.0.0.1:9050",
            &mut typed,
            &s.proxy,
            &self.pal,
        );
        self.prefs.proxy = typed;
        if !save {
            return;
        }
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

    /// The address of a server that says something about videos.
    pub(super) fn server_row(
        &mut self,
        ui: &mut Ui,
        label: &str,
        usual: &str,
        input: fn(&mut crate::app::Prefs) -> &mut String,
        saved: &mut String,
    ) {
        let typed = input(&mut self.prefs);
        if !saved_field_row(ui, label, "", usual, typed, saved, &self.pal) {
            return;
        }
        match address(typed, usual) {
            Some(next) => {
                *typed = next.clone();
                *saved = next;
            }
            None => self.toast("A server address starts with https:// or http://"),
        }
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
}
