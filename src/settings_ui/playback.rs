//! Settings › Player.

use super::button_row;
use crate::app::App;
use crate::rows::*;
use crate::store::Settings;
use crate::substyle::{SubStyle, COLORS, EDGES, FONTS, POSITIONS};
use crate::watch::SPEEDS;
use crate::widgets::*;
use eframe::egui::{Color32, Ui};
use egui_material_icons::icons::*;

/// The players that need no more than their name.
const PLAYERS: [&str; 2] = ["mpv", "vlc"];

/// Which of the choices is on; the last one is for any other player.
fn player_choice(player: &str) -> usize {
    let known = PLAYERS.iter().position(|p| *p == player);
    known.unwrap_or(PLAYERS.len())
}

const USUAL_SIZE: u32 = 40;
const USUAL_BOX: u8 = 75;

fn size_words(size: u32) -> String {
    let share = (size as f32 / USUAL_SIZE as f32 * 100.0).round();
    format!("{}%", share as i32)
}

/// The looks everybody starts with. How many lines show at once has a row of its own.
fn usual_look(s: &Settings) -> SubStyle {
    SubStyle {
        as_written: s.sub_style.as_written,
        ..Default::default()
    }
}

fn is_usual(s: &Settings) -> bool {
    s.sub_style == usual_look(s) && s.caption_size == USUAL_SIZE && s.caption_bg == USUAL_BOX
}

fn usual_style(s: &mut Settings) {
    s.sub_style = usual_look(s);
    s.caption_size = USUAL_SIZE;
    s.caption_bg = USUAL_BOX;
}

impl App {
    pub(super) fn tab_playback(
        &mut self,
        ui: &mut Ui,
        s: &mut Settings,
        speed_pick: &mut Option<f32>,
    ) {
        self.player_card(ui, s, speed_pick);
        self.subtitles_card(ui, s);
        self.subtitle_style_card(ui, s);
        self.screenshot_part(ui, s);
        self.ext_player_part(ui, s);
    }

    fn player_card(&mut self, ui: &mut Ui, s: &mut Settings, speed_pick: &mut Option<f32>) {
        let pal = self.pal;
        section(ui, &pal, "", "tab-player", |ui| {
            let sizes = [2160, 1440, 1080, 720, 480, 360];
            let qlabels = ["4K", "1440p", "1080p", "720p", "480p", "360p"];
            let on = sizes.iter().position(|q| *q == s.quality).unwrap_or(2);
            if let Some(i) = dropdown_row(ui, "quality", "Default quality", "", &qlabels, on, &pal)
            {
                s.quality = sizes[i];
            }

            let names = SPEEDS.map(|v| format!("{v}x"));
            let names = names.each_ref().map(String::as_str);
            let on = SPEEDS.iter().position(|v| (v - s.speed).abs() < 0.01);
            // A speed that isn't in the list shows as "Custom".
            let on = on.unwrap_or(usize::MAX);
            if let Some(i) = dropdown_row(ui, "speed", "Default speed", "", &names, on, &pal) {
                *speed_pick = Some(SPEEDS[i]);
            }

            language_row(
                ui,
                "audio-lang",
                "Audio language",
                "",
                Some("Original"),
                &mut s.audio_lang,
                &pal,
            );

            ui.add_space(6.0);
            toggle_grid(
                ui,
                &pal,
                &mut [
                    ("Autoplay", "", &mut s.autoplay),
                    (
                        "Mini-player",
                        "Keeps the video in a corner while you browse",
                        &mut s.corner,
                    ),
                    ("Audio only", "", &mut s.audio_only),
                    ("Volume boost", "Up to 200%", &mut s.volume_boost),
                    (
                        "Even volume",
                        "Makes all videos about as loud",
                        &mut s.normalize_audio,
                    ),
                ],
            );
        });
    }

    /// Whether and how they show.
    fn subtitles_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        section(ui, &pal, "Subtitles", "tab-subs", |ui| {
            toggle_grid(
                ui,
                &pal,
                &mut [
                    ("Always on", "", &mut s.captions),
                    (
                        "Fetch automatically",
                        "Looks for subtitles when a video comes without them",
                        &mut s.auto_subtitles,
                    ),
                ],
            );
            ui.add_space(4.0);
            language_row(
                ui,
                "cap-lang",
                "Language",
                "",
                None,
                &mut s.caption_lang,
                &pal,
            );
            if let Some(i) = segmented_row(
                ui,
                "cap-lines",
                "Lines",
                "",
                &["One", "As written"],
                usize::from(s.sub_style.as_written),
                &pal,
            ) {
                s.sub_style.as_written = i == 1;
            }
        });
    }

    /// Their looks, with an example that changes along.
    fn subtitle_style_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        section(ui, &pal, "Subtitle style", "tab-sub-style", |ui| {
            sub_preview(ui, s, &pal);
            ui.add_space(8.0);
            // Between which amounts a slider goes, in which steps, and what it says.
            let slide = |ui: &mut Ui, id, label, value: u32, (from, to, step), shown: &str| {
                let mut x = (value as f32).clamp(from, to);
                slider_row(ui, id, label, "", &mut x, from, to, step, shown, &pal)
                    .then(|| x.round() as u32)
            };
            let range = (24.0, 64.0, 2.0);
            let shown = size_words(s.caption_size);
            if let Some(n) = slide(ui, "cap-size", "Text size", s.caption_size, range, &shown) {
                s.caption_size = n;
            }
            let bg = u32::from(s.caption_bg);
            let range = (0.0, 100.0, 5.0);
            let shown = match bg {
                0 => "Off".to_string(),
                n => format!("{n}%"),
            };
            if let Some(n) = slide(ui, "cap-bg", "Background opacity", bg, range, &shown) {
                s.caption_bg = n as u8;
            }
            let boxed = s.caption_bg > 0;
            let st = &mut s.sub_style;
            let fonts: Vec<&str> = FONTS.iter().map(|f| f.0).collect();
            if let Some(i) = dropdown_row(
                ui,
                "sub-font",
                "Font",
                "",
                &fonts,
                st.font.min(FONTS.len() - 1),
                &pal,
            ) {
                st.font = i;
            }
            let colors: Vec<(&str, Option<Color32>)> = COLORS
                .iter()
                .map(|(name, [r, g, b])| (*name, Some(Color32::from_rgb(*r, *g, *b))))
                .collect();
            let last = COLORS.len() - 1;
            if let Some(i) = swatch_row(
                ui,
                "sub-color",
                "Text color",
                &colors,
                pal.text,
                st.color.min(last),
                &pal,
            ) {
                st.color = i;
            }
            let opacity = u32::from(st.text_opacity.clamp(25, 100));
            let range = (25.0, 100.0, 5.0);
            let shown = format!("{opacity}%");
            if let Some(n) = slide(ui, "sub-opacity", "Text opacity", opacity, range, &shown) {
                st.text_opacity = n as u8;
            }
            if boxed {
                if let Some(i) = swatch_row(
                    ui,
                    "sub-bg-color",
                    "Background color",
                    &colors,
                    pal.text,
                    st.bg_color.min(last),
                    &pal,
                ) {
                    st.bg_color = i;
                }
            } else if let Some(i) = segmented_row(
                ui,
                "sub-edge",
                "Edges",
                "",
                &EDGES,
                st.edge.min(EDGES.len() - 1),
                &pal,
            ) {
                st.edge = i;
            }
            let pos: Vec<&str> = POSITIONS.iter().map(|p| p.0).collect();
            if let Some(i) = segmented_row(
                ui,
                "sub-pos",
                "Position",
                "",
                &pos,
                st.position.min(POSITIONS.len() - 1),
                &pal,
            ) {
                st.position = i;
            }
            toggle_row(ui, "Bold", "", &mut st.bold, &pal);
            // Only offered when there is something to undo.
            if !is_usual(s)
                && button_row(
                    ui,
                    "Default style",
                    "",
                    (Some(ICON_RESTART_ALT), "Reset", Tone::Soft),
                    &pal,
                )
            {
                usual_style(s);
            }
        });
    }

    fn screenshot_part(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        section(ui, &pal, "Screenshots", "tab-shots", |ui| {
            let usual = crate::store::default_screenshot_dir(self.store.dir());
            field_row(
                ui,
                "Folder",
                "",
                &crate::downloads::short_path(&usual),
                &mut self.prefs.screenshot_dir,
                &pal,
            );
            s.screenshot_dir = self.prefs.screenshot_dir.clone();
            toggle_row(ui, "Copy path", "", &mut s.screenshot_copy, &pal);
        });
    }

    /// Which other program a video can be opened in.
    fn ext_player_part(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        section(ui, &pal, "External player", "tab-ext", |ui| {
            let on = player_choice(&s.ext_player);
            if let Some(i) = segmented_row(
                ui,
                "ext-player",
                "Player",
                "Opens videos from their menu in another program",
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
                    "Its name or full path",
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reset_changes_the_looks_and_nothing_else() {
        let new = Settings::default();
        assert!(is_usual(&new), "nobody starts with something to undo");
        let mut s = Settings {
            caption_size: 64,
            speed: 2.0,
            ..Default::default()
        };
        s.sub_style.color = 3;
        s.sub_style.as_written = true;
        assert!(!is_usual(&s));
        usual_style(&mut s);
        assert!(is_usual(&s));
        assert!(
            s.sub_style.as_written,
            "how many lines show isn't about looks"
        );
        assert_eq!((s.caption_size, s.speed), (new.caption_size, 2.0));
    }

    #[test]
    fn sizes_are_said_beside_the_usual_one() {
        assert_eq!(size_words(40), "100%");
        assert_eq!(size_words(24), "60%");
        assert_eq!(size_words(0), "0%");
    }

    #[test]
    fn any_other_player_can_be_typed() {
        assert_eq!(player_choice("mpv"), 0);
        assert_eq!(player_choice("vlc"), 1);
        assert_eq!(player_choice("mpvnet"), 2);
        assert_eq!(player_choice(""), 2);
    }
}
