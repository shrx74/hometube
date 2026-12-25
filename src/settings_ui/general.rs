//! Settings › General, with Discord.

use super::{button_row, word_row};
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
        _ if !on => "Your profile says \u{201c}Watching\u{201d} and the title of the video".into(),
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
        let mut extension = false;
        panel_card(ui, &pal, "General", "tab-general", |ui| {
            let pace = s.scroll_speed.min(3);
            let mut picked = pace as f32;
            if slider_row(
                ui,
                "scroll-speed",
                "Scrolling speed",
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
            let often = match (s.notify_new, s.notify_daily) {
                (false, _) => 2,
                (true, daily) => usize::from(daily),
            };
            if let Some(i) = dropdown_row(
                ui,
                "notify",
                "Notifications for new videos",
                "",
                &["At once", "Once a day, at 18:00", "Never"],
                often,
                &pal,
            ) {
                s.notify_new = i < 2;
                s.notify_daily = i == 1;
            }
            for (id, label, saved) in [
                ("videos-in", "Open videos in", &mut s.videos_in),
                (
                    "links-in",
                    "Open links from the browser in",
                    &mut s.links_in,
                ),
            ] {
                // Without tabs "tab" isn't there to choose, but it is kept for when they are back.
                let choices = Place::choices(s.tabs);
                let known = choices.iter().any(|(id, _)| id == saved);
                let shown = if known { saved.as_str() } else { "here" };
                let mut picked = shown.to_string();
                word_row(ui, id, label, "", choices, &mut picked, &pal);
                if picked != shown {
                    *saved = picked;
                }
            }
            extension = button_row(
                ui,
                "Browser extension",
                "Sends videos from Firefox here",
                (Some(ICON_DOWNLOAD), "Download extension", Tone::Soft),
                &pal,
            );
            ui.add_space(6.0);
            toggle_grid(
                ui,
                &pal,
                &mut [
                    ("Tabs", "", &mut s.tabs),
                    ("Reopen tabs from last time", "", &mut s.keep_tabs),
                    ("Block Shorts", "", &mut s.no_shorts),
                    ("Suggest from watch history", "", &mut s.home_history),
                    (
                        "Tell me about new versions",
                        "Asks GitHub each time HomeTube starts",
                        &mut s.update_check,
                    ),
                ],
            );
        });
        if extension {
            self.acts.push(Act::GetExtension);
        }
        ui.add_space(16.0);
        self.discord_card(ui, s);
        // A newer HomeTube was found at start: say so where people look for it.
        if let Some(v) = self.new_version.clone() {
            ui.add_space(16.0);
            let mut get = false;
            panel_card(ui, &pal, "New version", "tab-new-version", |ui| {
                get = button_row(
                    ui,
                    &format!("HomeTube {v} is out"),
                    &format!("You have {}", env!("CARGO_PKG_VERSION")),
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
        panel_card(ui, &pal, "Discord", "tab-discord", |ui| {
            let ready = is_app_id(app_id(&s.discord_app));
            let state = self.discord.state();
            let about = discord_words(s.discord && ready, &state, s.discord_title);
            toggle_row(
                ui,
                "Show what I watch on Discord",
                &about,
                &mut s.discord,
                &pal,
            );
            if !s.discord {
                return;
            }
            if ready && !matches!(state, State::Refused(_)) {
                let mut parts = vec![(
                    "Title",
                    "Otherwise only that you're watching",
                    &mut s.discord_title,
                )];
                // These would say what it is without the title too.
                if *parts[0].2 {
                    parts.extend([
                        (
                            "Thumbnail",
                            "The picture of the video",
                            &mut s.discord_picture,
                        ),
                        ("Channel", "Its name and picture", &mut s.discord_channel),
                        (
                            "Invidious links",
                            "A button that opens the video there",
                            &mut s.discord_link,
                        ),
                    ]);
                }
                parts.push(("Time", "How far the video is", &mut s.discord_time));
                toggle_grid(ui, &pal, &mut parts);
                return;
            }
            // Discord shows nothing from an app it doesn't know, so that is needed once.
            if button_row(
                ui,
                "One step is left, once",
                "Press New Application there, call it HomeTube, and copy the Application ID it shows",
                (Some(ICON_OPEN_IN_NEW), "Open Discord's page", Tone::Soft),
                &pal,
            ) {
                self.acts.push(Act::Browser(PORTAL.to_string()));
            }
            let mut typed = std::mem::take(&mut self.prefs.discord_app);
            if saved_field_row(
                ui,
                "Application ID",
                "Paste it here",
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
        // Switched off, or not set up: what it would do, whatever Discord says.
        assert!(discord_words(false, &on, true).starts_with("Your profile says"));
        let refused = State::Refused("no".into());
        assert_eq!(discord_words(true, &refused, false), "Discord said: no");
    }
}
