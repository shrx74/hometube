//! Settings › General, with Discord.

use crate::app::App;
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::Ui;
use egui_material_icons::icons::*;

impl App {
    pub(super) fn tab_general(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "General", "tab-general", |ui| {
            let speed_labels = ["Slow", "Normal", "Fast", "Fastest"];
            let mut scroll_val = s.scroll_speed.min(3) as f32;
            if slider_row(
                ui,
                "scroll-speed",
                "Scrolling speed",
                "",
                &mut scroll_val,
                0.0,
                3.0,
                1.0,
                speed_labels[s.scroll_speed.min(3)],
                &pal,
            ) {
                s.scroll_speed = (scroll_val.round() as usize).min(3);
            }

            let landing_labels: Vec<&str> =
                crate::store::LANDINGS.iter().map(|(_, l)| *l).collect();
            let landing_on = crate::store::LANDINGS
                .iter()
                .position(|(k, _)| *k == s.landing)
                .unwrap_or(0);
            if let Some(i) = dropdown_row(
                ui,
                "landing",
                "Start page",
                "",
                &landing_labels,
                landing_on,
                &pal,
            ) {
                s.landing = crate::store::LANDINGS[i].0.into();
            }

            ui.add_space(6.0);
            toggle_grid(
                ui,
                &pal,
                &mut [
                    ("Reopen tabs from last time", "", &mut s.keep_tabs),
                    ("Block Shorts", "", &mut s.no_shorts),
                    ("Suggest from watch history", "", &mut s.home_history),
                    ("Notifications for new videos", "", &mut s.notify_new),
                    ("Tell me about new versions", "", &mut s.update_check),
                ],
            );
        });
        ui.add_space(16.0);
        self.discord_card(ui, s);
        // A newer HomeTube was found at start: say so where people look for it.
        if let Some(v) = self.new_version.clone() {
            ui.add_space(16.0);
            let mut get = false;
            panel_card(ui, &pal, "New version", "tab-new-version", |ui| {
                get = action_row(
                    ui,
                    &format!("HomeTube {v} is out"),
                    &format!("You have {}", env!("CARGO_PKG_VERSION")),
                    &[(Some(ICON_OPEN_IN_NEW), "Get it", Tone::Strong)],
                    &pal,
                )[0]
                .clicked();
            });
            if get {
                self.acts
                    .push(Act::Browser(crate::updates::RELEASES.to_string()));
            }
        }
    }

    pub(super) fn discord_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        use crate::discord::{app_id, is_app_id, State, PORTAL};
        let pal = self.pal;
        panel_card(ui, &pal, "Discord", "tab-discord", |ui| {
            let ready = is_app_id(app_id(&s.discord_app));
            let state = self.discord.state();
            let about = match &state {
                _ if !s.discord || !ready => {
                    "Your profile says \u{201c}Watching\u{201d} and the title of the video".into()
                }
                State::On(name) if !s.discord_title => {
                    format!("Connected as {name}. It says that you watch, not what.")
                }
                State::Waiting => "Shows once a video plays".into(),
                State::NoDiscord => "Discord isn't running. HomeTube keeps looking.".into(),
                State::On(name) => format!("Connected as {name}"),
                State::Refused(why) => format!("Discord said: {why}"),
            };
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
            if action_row(
                ui,
                "One step is left, once",
                "Press New Application there, call it HomeTube, and copy the Application ID it shows",
                &[(Some(ICON_OPEN_IN_NEW), "Open Discord's page", Tone::Soft)],
                &pal,
            )[0]
                .clicked()
            {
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
