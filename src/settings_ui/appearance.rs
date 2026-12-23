//! Settings › Appearance.

use crate::app::App;
use crate::rows::*;
use crate::store::Settings;
use crate::theme;
use eframe::egui::{self, Color32, Ui};

impl App {
    pub(super) fn tab_appearance(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Theme", "tab-theme", |ui| {
            // Light, dark, or whatever the computer uses.
            let mode_on = if s.follow_system {
                2
            } else {
                usize::from(s.dark)
            };
            if let Some(i) = segmented_row(
                ui,
                "color-mode",
                "Mode",
                "",
                &["Light", "Dark", "System"],
                mode_on,
                &pal,
            ) {
                s.follow_system = i == 2;
                let dark = match i {
                    0 => false,
                    1 => true,
                    _ => ui
                        .ctx()
                        .system_theme()
                        .map_or(s.dark, |t| t == egui::Theme::Dark),
                };
                let id = theme::counterpart(s.resolved_theme_id(), dark);
                s.theme = id.into();
                s.dark = dark;
            }
            let cur_id = self
                .opts
                .theme
                .as_deref()
                .unwrap_or_else(|| s.resolved_theme_id())
                .to_string();
            ui.add_space(8.0);
            if let Some(i) = theme_tiles(ui, &cur_id, s.dark, s.accent, &pal) {
                let preset = &theme::THEMES[i];
                s.theme = preset.id.into();
                s.dark = preset.dark;
            }
            let accents: Vec<(&str, Option<Color32>)> = theme::ACCENTS
                .iter()
                .map(|a| {
                    if a.1.is_none() {
                        ("Match the theme", None)
                    } else {
                        *a
                    }
                })
                .collect();
            let own = theme::THEMES
                .iter()
                .find(|t| t.id == cur_id)
                .map_or(pal.red, |t| t.pal.red);
            let on = s.accent.min(accents.len() - 1);
            if let Some(i) = swatch_row(ui, "accent-pick", "Accent color", &accents, own, on, &pal)
            {
                s.accent = i;
            }
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "Layout", "tab-layout", |ui| {
            // Buttons, not a slider: the size changes only on a click, so nothing
            // moves under the pointer while it is being dragged.
            let cur = ui.ctx().zoom_factor();
            let about = if self.opts.zoom.is_some() {
                "Set when the app was started; changes here last until you close it".to_string()
            } else {
                "Ctrl + and Ctrl − work anywhere".to_string()
            };
            if let Some(z) = stepper_row(ui, "zoom", "Interface size", &about, cur, &pal) {
                if self.opts.zoom.is_none() {
                    s.zoom = z;
                }
                self.set_zoom(ui.ctx(), z, false);
                let now = ui.input(|i| i.time);
                self.prefs.hold = Some((self.prefs.wide, now + 4.0));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f32(4.1));
            }

            let density = ["Bigger", "Normal", "Smaller"];
            if let Some(i) = segmented_row(
                ui,
                "grid-density",
                "Video size",
                "How many videos fit in a row",
                &density,
                s.grid_density.min(2),
                &pal,
            ) {
                s.grid_density = i;
            }
            ui.add_space(6.0);
            let mut show_logo = !s.hide_logo;
            toggle_grid(
                ui,
                &pal,
                &mut [
                    ("Logo in the top bar", "", &mut show_logo),
                    ("Channel pictures on videos", "", &mut s.card_faces),
                    ("Rounded corners", "", &mut s.round_corners),
                    ("Previews when hovering", "", &mut s.hover_previews),
                    (
                        "Less motion",
                        "Turns off fades and slides",
                        &mut s.less_motion,
                    ),
                ],
            );
            s.hide_logo = !show_logo;
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "Side menu", "tab-guide", |ui| {
            let topics = crate::pages::TOPICS.iter().map(|t| (t.name, t.name));
            let mut on: Vec<(&str, &str, bool)> = crate::app::GUIDE
                .into_iter()
                .chain(topics)
                .filter(|(id, _)| *id != "shorts" || !s.no_shorts)
                .map(|(id, label)| (id, label, !s.guide_hide.iter().any(|h| h == id)))
                .collect();
            let cut = on.len() - crate::pages::TOPICS.len();
            let (pages, topics) = on.split_at_mut(cut);
            let grid = |ui: &mut Ui, part: &mut [(&str, &str, bool)]| {
                let mut items: Vec<(&str, &str, &mut bool)> =
                    part.iter_mut().map(|(_, l, v)| (*l, "", v)).collect();
                toggle_grid(ui, &pal, &mut items);
            };
            grid(ui, pages);
            let mut explore = !s.hide_explore;
            toggle_row(
                ui,
                "Explore",
                "Topics such as music and gaming",
                &mut explore,
                &pal,
            );
            s.hide_explore = !explore;
            if explore {
                grid(ui, topics);
            }
            let hide: Vec<String> = on
                .iter()
                .filter(|(_, _, v)| !v)
                .map(|(id, _, _)| id.to_string())
                .collect();
            if hide != s.guide_hide {
                s.guide_hide = hide;
            }
        });
    }
}
