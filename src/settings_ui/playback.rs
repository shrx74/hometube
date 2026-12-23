//! Settings › Playback.

use crate::app::App;
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::{Color32, Ui};
use egui_material_icons::icons::*;

impl App {
    pub(super) fn tab_playback(
        &mut self,
        ui: &mut Ui,
        s: &mut Settings,
        speed_pick: &mut Option<f32>,
    ) {
        let pal = self.pal;
        panel_card(ui, &pal, "Video & audio", "tab-player", |ui| {
            let sizes = [2160, 1440, 1080, 720, 480, 360];
            let qlabels = ["4K", "1440p", "1080p", "720p", "480p", "360p"];
            let on = sizes.iter().position(|q| *q == s.quality).unwrap_or(2);
            if let Some(i) = dropdown_row(ui, "quality", "Default quality", "", &qlabels, on, &pal)
            {
                s.quality = sizes[i];
            }

            let slabels_owned: Vec<String> = crate::watch::SPEEDS
                .iter()
                .map(|v| format!("{v}x"))
                .collect();
            let slabels: Vec<&str> = slabels_owned.iter().map(|s| s.as_str()).collect();
            let son = crate::watch::SPEEDS
                .iter()
                .position(|v| (v - s.speed).abs() < 0.01)
                .unwrap_or(usize::MAX);
            if let Some(i) = dropdown_row(ui, "speed", "Default speed", "", &slabels, son, &pal) {
                *speed_pick = Some(crate::watch::SPEEDS[i]);
            }

            language_row(
                ui,
                "audio-lang",
                "Audio language",
                "For videos dubbed in several languages",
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
                    ("Mini-player when browsing", "", &mut s.corner),
                    ("Audio only", "", &mut s.audio_only),
                    ("Volume boost", "Up to 200%", &mut s.volume_boost),
                    ("Normalize loudness", "", &mut s.normalize_audio),
                ],
            );
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "Subtitles", "tab-subs", |ui| {
            toggle_grid(
                ui,
                &pal,
                &mut [
                    ("Turn on by default", "", &mut s.captions),
                    (
                        "Fetch automatically",
                        "Download missing subtitles in the background",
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
                "One line at a time is calmer to read",
                &["One", "As written"],
                usize::from(s.sub_style.as_written),
                &pal,
            ) {
                s.sub_style.as_written = i == 1;
            }
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "Subtitle style", "tab-sub-style", |ui| {
            use crate::substyle::{COLORS, EDGES, FONTS, POSITIONS};
            sub_preview(ui, s, &pal);
            ui.add_space(8.0);
            let mut cap_size = (s.caption_size as f32).clamp(24.0, 64.0);
            let pct = (s.caption_size as f32 / 40.0 * 100.0).round() as i32;
            let cap_size_text = format!("{pct}%");
            if slider_row(
                ui,
                "cap-size",
                "Text size",
                "",
                &mut cap_size,
                24.0,
                64.0,
                2.0,
                &cap_size_text,
                &pal,
            ) {
                s.caption_size = cap_size.round() as u32;
            }
            let mut cap_bg = (s.caption_bg as f32).clamp(0.0, 100.0);
            let cap_bg_text = if s.caption_bg == 0 {
                "Off".to_string()
            } else {
                format!("{}%", s.caption_bg)
            };
            if slider_row(
                ui,
                "cap-bg",
                "Background opacity",
                "",
                &mut cap_bg,
                0.0,
                100.0,
                5.0,
                &cap_bg_text,
                &pal,
            ) {
                s.caption_bg = cap_bg.round() as u8;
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
                .map(|c| (c.0, Some(Color32::from_rgb(c.1[0], c.1[1], c.1[2]))))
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
            let mut opacity = st.text_opacity.clamp(25, 100) as f32;
            let shown = format!("{}%", opacity as u8);
            if slider_row(
                ui,
                "sub-opacity",
                "Text opacity",
                "",
                &mut opacity,
                25.0,
                100.0,
                5.0,
                &shown,
                &pal,
            ) {
                st.text_opacity = opacity.round() as u8;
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
            let plain = crate::substyle::SubStyle {
                as_written: st.as_written,
                ..Default::default()
            };
            // Only offered when there is something to undo.
            if (*st != plain || s.caption_size != 40 || s.caption_bg != 75)
                && action_row(
                    ui,
                    "Usual style",
                    "White on a dark box",
                    &[(Some(ICON_RESTART_ALT), "Reset", Tone::Soft)],
                    &pal,
                )[0]
                .clicked()
            {
                s.sub_style = plain;
                s.caption_size = 40;
                s.caption_bg = 75;
            }
        });
    }
}
