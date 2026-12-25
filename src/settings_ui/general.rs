//! Settings › General, with Discord.

use super::button_row;
use crate::app::App;
use crate::discord::State;
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use crate::windows::Place;
use eframe::egui::Ui;
use egui_material_icons::icons::*;

/// What Discord shows at this moment. `on` when it is wanted and set up, `title` when it may say
/// which video it is.
fn discord_words(on: bool, state: &State, title: bool) -> String {
    match state {
        _ if !on => String::new(),
        State::On(name) if !title => {
            format!("Connected as {name}. It says that you watch, not what.")
        }
        State::Waiting => "Shows once a video plays".into(),
        State::NoDiscord => "Discord isn't running. HomeTube keeps looking.".into(),
        State::On(name) => format!("Connected as {name}"),
        State::Refused(why) => format!("Discord said: {why}"),
    }
}

impl App {
    pub(super) fn tab_general(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        // Without tabs "tab" isn't there to choose, but it is kept for when they are back.
        let place = |ui: &mut Ui, id: &str, label: &str, tabs: bool, saved: &mut String| {
            let choices = Place::choices(tabs);
            let known = choices.iter().any(|(id, _)| id == saved);
            let shown = if known { saved.as_str() } else { "here" };
            let mut picked = shown.to_string();
            word_row(ui, id, label, "", choices, &mut picked, &pal);
            if picked != shown {
                *saved = picked;
            }
        };
        section(ui, &pal, "", "tab-general", |ui| {
            let pages = crate::store::landings(s.hide_home);
            let shown = match &*s.landing {
                "home" if s.hide_home => "subscriptions",
                chosen => chosen,
            };
            let mut first = shown.to_string();
            word_row(ui, "landing", "Start page", "", pages, &mut first, &pal);
            if first != shown {
                s.landing = first;
            }
            place(ui, "videos-in", "Open videos in", s.tabs, &mut s.videos_in);
            place(ui, "links-in", "Open links in", s.tabs, &mut s.links_in);
            let often = match (s.notify_new, s.notify_daily) {
                (false, _) => 2,
                (true, daily) => usize::from(daily),
            };
            if let Some(i) = dropdown_row(
                ui,
                "notify",
                "Notify about new videos",
                "",
                &["At once", "Daily at 18:00", "Never"],
                often,
                &pal,
            ) {
                s.notify_new = i < 2;
                s.notify_daily = i == 1;
            }
            let pace = s.scroll_speed.min(3);
            let mut picked = pace as f32;
            if slider_row(
                ui,
                "scroll-speed",
                "Scroll speed",
                "",
                &mut picked,
                0.0,
                3.0,
                1.0,
                ["Slow", "Normal", "Fast", "Fastest"][pace],
                &pal,
            ) {
                s.scroll_speed = (picked.round() as usize).min(3);
            }
            toggle_grid(
                ui,
                &pal,
                &mut [
                    ("Tabs", "", &mut s.tabs),
                    ("Restore tabs", "", &mut s.keep_tabs),
                    (
                        "Suggest from history",
                        "Home also shows videos like those you watched",
                        &mut s.home_history,
                    ),
                    (
                        "Check for updates",
                        "Asks GitHub each time HomeTube starts",
                        &mut s.update_check,
                    ),
                ],
            );
            if crate::tray::KNOWN {
                let about = if s.tray && self.prefs.no_tray {
                    About::Now("No tray found. Closing the window quits HomeTube.")
                } else {
                    About::Tip("Closing the window keeps HomeTube running in the system tray")
                };
                toggle_row(ui, "Close to tray", about, &mut s.tray, &pal);
            }
        });
        let mut extension = false;
        section(ui, &pal, "", "tab-browser", |ui| {
            extension = button_row(
                ui,
                "Browser extension",
                "Opens YouTube videos from Firefox in HomeTube",
                (Some(ICON_DOWNLOAD), "Download extension", Tone::Soft),
                &pal,
            );
        });
        if extension {
            self.acts.push(Act::GetExtension);
        }
        self.discord_card(ui, s);
        // A newer HomeTube was found at start: say so where people look for it.
        if let Some(v) = self.new_version.clone() {
            let mut get = false;
            section(ui, &pal, "New version", "tab-new-version", |ui| {
                get = button_row(
                    ui,
                    &format!("HomeTube {v} is out"),
                    About::Now(&format!("You have {}", env!("CARGO_PKG_VERSION"))),
                    (Some(ICON_OPEN_IN_NEW), "Get it", Tone::Strong),
                    &pal,
                );
            });
            if get {
                self.acts
                    .push(Act::Browser(crate::updates::RELEASES.to_string()));
            }
        }
    }

    pub(super) fn discord_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        use crate::discord::{app_id, is_app_id, PORTAL};
        let pal = self.pal;
        section(ui, &pal, "Discord", "tab-discord", |ui| {
            let ready = is_app_id(app_id(&s.discord_app));
            let state = self.discord.state();
            let about = discord_words(s.discord && ready, &state, s.discord_title);
            toggle_row(
                ui,
                "Show what I watch",
                About::Now(&about),
                &mut s.discord,
                &pal,
            );
            if !s.discord {
                return;
            }
            if ready && !matches!(state, State::Refused(_)) {
                let mut parts = vec![(
                    "Title",
                    "Without it, only that you are watching",
                    &mut s.discord_title,
                )];
                // These would say what it is without the title too.
                if *parts[0].2 {
                    parts.extend([
                        ("Thumbnail", "", &mut s.discord_picture),
                        ("Channel", "", &mut s.discord_channel),
                        (
                            "Link",
                            "A button that opens the video on Invidious",
                            &mut s.discord_link,
                        ),
                    ]);
                }
                parts.push(("Time", "", &mut s.discord_time));
                toggle_grid(ui, &pal, &mut parts);
                return;
            }
            // Discord shows nothing from an app it doesn't know, so that is needed once.
            if button_row(
                ui,
                "One step is left",
                About::Now(
                    "Press New Application there, call it HomeTube, and copy its Application ID",
                ),
                (Some(ICON_OPEN_IN_NEW), "Open Discord's page", Tone::Soft),
                &pal,
            ) {
                self.acts.push(Act::Browser(PORTAL.to_string()));
            }
            let mut typed = std::mem::take(&mut self.prefs.discord_app);
            if saved_field_row(
                ui,
                "Application ID",
                "",
                "18 or 19 digits",
                &mut typed,
                &s.discord_app,
                &pal,
            ) {
                let id = typed.trim().to_string();
                if id.is_empty() || is_app_id(&id) {
                    s.discord_app = id;
                } else {
                    self.toast("An application ID is a long number, 18 or 19 digits");
                }
            }
            self.prefs.discord_app = typed;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_never_claims_to_show_a_title_it_hides() {
        let on = State::On("sam".into());
        assert_eq!(discord_words(true, &on, true), "Connected as sam");
        assert!(discord_words(true, &on, false).ends_with("not what."));
        // Switched off, or not set up: nothing, whatever Discord says.
        assert_eq!(discord_words(false, &on, true), "");
        let refused = State::Refused("no".into());
        assert_eq!(discord_words(true, &refused, false), "Discord said: no");
    }
}
