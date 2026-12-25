//! Settings › Appearance.

use crate::app::App;
use crate::rows::*;
use crate::store::Settings;
use crate::theme;
use eframe::egui::{self, Ui};

/// Light, dark, or whatever the computer uses (`system` says whether that is dark, if it is known).
/// The theme changes to its light or dark sister.
fn set_mode(s: &mut Settings, mode: usize, system: Option<bool>) {
    s.follow_system = mode == 2;
    let dark = match mode {
        0 => false,
        1 => true,
        _ => system.unwrap_or(s.dark),
    };
    s.theme = theme::counterpart(s.resolved_theme_id(), dark).into();
    s.dark = dark;
}

impl App {
    pub(super) fn tab_appearance(&mut self, ui: &mut Ui, s: &mut Settings) {
        self.theme_card(ui, s);
        ui.add_space(16.0);
        self.layout_card(ui, s);
    }

    fn theme_card(&mut self, ui: &mut Ui, s: &mut Settings) {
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
                let system = ui.ctx().system_theme().map(|t| t == egui::Theme::Dark);
                set_mode(s, i, system);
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
            // Without a colour of its own, an accent is the theme's.
            let accents = theme::ACCENTS.map(|a| match a.1 {
                None => ("Match the theme", None),
                Some(_) => a,
            });
            let own = theme::THEMES
                .iter()
                .find(|t| t.id == cur_id)
                .map_or(pal.link, |t| t.pal.link);
            let on = s.accent.min(accents.len() - 1);
            if let Some(i) = swatch_row(ui, "accent-pick", "Accent color", &accents, own, on, &pal)
            {
                s.accent = i;
            }
        });
    }

    /// Sizes, and what is drawn around the videos.
    fn layout_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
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
            toggle_grid(
                ui,
                &pal,
                &mut [
                    ("Rounded corners", "", &mut s.round_corners),
                    ("Previews when hovering", "", &mut s.hover_previews),
                    (
                        "Less motion",
                        "Turns off fades and slides",
                        &mut s.less_motion,
                    ),
                ],
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_brings_a_theme_that_fits_it() {
        let mut s = Settings {
            theme: "catppuccin-mocha".into(),
            dark: true,
            ..Default::default()
        };
        set_mode(&mut s, 0, Some(true));
        assert_eq!(
            (s.theme.as_str(), s.dark, s.follow_system),
            ("catppuccin-latte", false, false)
        );
        set_mode(&mut s, 2, Some(true));
        assert!(s.dark && s.follow_system);
        for t in &theme::THEMES {
            for mode in [0, 1] {
                (s.theme, s.dark) = (t.id.into(), t.dark);
                set_mode(&mut s, mode, None);
                let now = theme::THEMES.iter().find(|x| x.id == s.theme).unwrap();
                assert_eq!((now.dark, s.dark), (mode == 1, mode == 1), "{}", t.id);
            }
        }
    }

    #[test]
    fn a_computer_that_says_nothing_changes_nothing() {
        for dark in [true, false] {
            let mut s = Settings {
                dark,
                ..Default::default()
            };
            s.theme.clear();
            set_mode(&mut s, 2, None);
            assert_eq!(s.dark, dark);
        }
    }
}
