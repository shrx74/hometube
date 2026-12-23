//! The menu for quality, speed, subtitles and the sleep timer.

use super::player::WHITE;
use super::{Menu, Sleep, SPEEDS};
use crate::app::App;
use crate::motion;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Rect, Sense, Ui, UiBuilder};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

const SLEEP_MINUTES: [u32; 6] = [15, 30, 45, 60, 90, 120];

impl App {
    /// `autoplay`: its switch had no room in the bar, so it is here.
    pub(super) fn settings_menu(
        &mut self,
        ui: &mut Ui,
        screen: Rect,
        corner: egui::Pos2,
        autoplay: bool,
    ) {
        let Some(menu) = self.playing.screen.menu else {
            return;
        };
        let ctx = ui.ctx().clone();
        ui.multiply_opacity(motion::appear(&ctx, ui.scope_id().with("gear-in"), 0.12));
        let (captions, qualities, audio_tracks) = self
            .playing
            .watch
            .as_ref()
            .and_then(|w| w.details.ready())
            .map(|d| {
                (
                    d.captions.clone(),
                    d.qualities.clone(),
                    d.audio_tracks.clone(),
                )
            })
            .unwrap_or_default();
        let current = self.playing.watch.as_ref().and_then(|w| w.current.clone());
        let audio_idx = self.playing.watch.as_ref().and_then(|w| w.audio_track);
        let caption = self.playing.watch.as_ref().and_then(|w| w.caption);
        let speed = self.store.data.settings.speed;
        let audio_only = self.store.data.settings.audio_only;
        let speed_name = |s: f32| {
            if (s - 1.0).abs() < 0.005 {
                "Normal".to_string()
            } else {
                format!("{s:.2}")
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_string()
                    + "x"
            }
        };
        let is_local = self.playing.watch.as_ref().is_some_and(|w| w.is_local);
        let sub_loading = self
            .playing
            .watch
            .as_ref()
            .is_some_and(|w| w.sub_job.is_some());
        let sub_wanted = self.playing.watch.as_ref().is_some_and(|w| w.sub_wanted);
        let sub_active = self
            .playing
            .watch
            .as_ref()
            .and_then(|w| w.sub_active.clone());
        let pref_lang = crate::subtitles::clean_lang(&self.store.data.settings.caption_lang);
        let show_pref = !is_local
            && !captions
                .iter()
                .any(|c| crate::subtitles::clean_lang(&c.lang) == pref_lang);
        let has_cc_menu = !is_local || !captions.is_empty();
        let rows = match menu {
            Menu::Main => {
                6 + usize::from(has_cc_menu)
                    + usize::from(audio_tracks.len() > 1)
                    + usize::from(autoplay)
            }
            Menu::Sleep => SLEEP_MINUTES.len() + 3,
            Menu::Speed => SPEEDS.len() + 1,
            Menu::Quality => qualities.len() + 1,
            Menu::Audio => audio_tracks.len() + 1,
            Menu::Captions => captions.len() + usize::from(show_pref) + 4,
        };
        let width = 270.0f32.min(screen.width() - 24.0);
        let height = (rows as f32 * 40.0 + 16.0).min(corner.y - screen.top() - 12.0);
        let area = Rect::from_min_size(
            pos2(corner.x - width, corner.y - height),
            vec2(width, height),
        );
        // Swallow presses that land between rows.
        ui.interact(area, ui.scope_id().with("menu-back"), Sense::click());
        ui.painter()
            .rect_filled(area, round(12.0), Color32::from_black_alpha(215));
        let mut m = ui.new_child(
            UiBuilder::new()
                .max_rect(area.shrink2(vec2(0.0, 8.0)))
                .id_salt("menu-ui"),
        );
        m.shrink_clip_rect(area);

        let row = |ui: &mut Ui, ic: Option<MaterialIcon>, label: &str, value: &str| -> bool {
            let (r, resp) = ui.allocate_exact_size(vec2(width, 40.0), Sense::click());
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
            {
                let t = motion::hover(ui, resp.id, resp.hovered());
                ui.painter().rect_filled(
                    r.shrink2(vec2(6.0, 0.0)),
                    round(8.0),
                    Color32::from_white_alpha(28).gamma_multiply(t),
                );
            }
            let p = ui.painter();
            if let Some(ic) = ic {
                icon(p, pos2(r.left() + 26.0, r.center().y), ic, 22.0, WHITE);
            }
            text(
                p,
                pos2(r.left() + 50.0, r.center().y - 10.0),
                label,
                spec(medium(13.0), WHITE, width - 60.0, 1, 20.0),
            );
            if !value.is_empty() {
                let g = galley(
                    p,
                    value,
                    &spec(regular(13.0), Color32::from_gray(210), 120.0, 1, 20.0),
                );
                p.galley(
                    pos2(r.right() - 36.0 - g.size().x, r.center().y - 10.0),
                    g,
                    WHITE,
                );
                icon(
                    p,
                    pos2(r.right() - 20.0, r.center().y),
                    ICON_CHEVRON_RIGHT,
                    20.0,
                    WHITE,
                );
            }
            resp.clicked()
        };
        let tick = |on: bool| on.then_some(ICON_CHECK);
        let mut next = Some(menu);
        let clock_now = self.clock();
        let sleep = self.playing.sleep;
        let sleep_value = match sleep {
            None => "Off".to_string(),
            Some(Sleep::EndOfVideo) => "End of video".to_string(),
            Some(Sleep::At(t)) => minutes_label(((t - clock_now) / 60.0).ceil().max(1.0) as u32),
        };
        let popped = self.playing.popout.is_some();
        egui::ScrollArea::vertical()
            .id_salt("menu-scroll")
            .auto_shrink(false)
            .show(&mut m, |ui| match menu {
                Menu::Main => {
                    if has_cc_menu {
                        let v = if sub_loading {
                            "Loading…".into()
                        } else if sub_wanted || caption.is_some() {
                            caption
                                .and_then(|i| captions.get(i))
                                .map(|c| c.label.clone())
                                .or_else(|| sub_active.as_ref().map(|s| s.label.clone()))
                                .unwrap_or_else(|| pref_lang.to_uppercase())
                        } else {
                            "Off".into()
                        };
                        if row(ui, Some(ICON_CLOSED_CAPTION.outlined()), "Subtitles/CC", &v) {
                            next = Some(Menu::Captions);
                        }
                    }
                    if row(
                        ui,
                        Some(ICON_SPEED.outlined()),
                        "Playback speed",
                        &speed_name(speed),
                    ) {
                        next = Some(Menu::Speed);
                    }
                    let v = current
                        .as_ref()
                        .map(|q| q.label.clone())
                        .unwrap_or("Auto".into());
                    if row(ui, Some(ICON_TUNE.outlined()), "Quality", &v) {
                        next = Some(Menu::Quality);
                    }
                    if audio_tracks.len() > 1 {
                        let av = audio_idx
                            .and_then(|i| audio_tracks.get(i))
                            .map(|t| t.label.clone())
                            .unwrap_or_else(|| "Original".into());
                        if row(ui, Some(ICON_AUDIOTRACK), "Audio track", &av) {
                            next = Some(Menu::Audio);
                        }
                    }
                    if row(
                        ui,
                        Some(ICON_HEADPHONES),
                        if audio_only {
                            "Audio-only: on"
                        } else {
                            "Audio-only: off"
                        },
                        "",
                    ) {
                        self.toggle_audio_only(&ctx);
                        next = None;
                    }
                    if autoplay {
                        let on = &mut self.store.data.settings.autoplay;
                        let label = if *on { "Autoplay: on" } else { "Autoplay: off" };
                        if row(ui, Some(ICON_PLAY_ARROW), label, "") {
                            *on = !*on;
                            self.store.touch();
                        }
                    }
                    if row(
                        ui,
                        Some(ICON_REPEAT),
                        if self.playing.screen.looping {
                            "Loop: on"
                        } else {
                            "Loop: off"
                        },
                        "",
                    ) {
                        self.playing.screen.looping = !self.playing.screen.looping;
                        if let Some(e) = &self.playing.engine {
                            e.set_loop(self.playing.screen.looping);
                        }
                    }
                    if row(
                        ui,
                        Some(ICON_BEDTIME.outlined()),
                        "Sleep timer",
                        &sleep_value,
                    ) {
                        next = Some(Menu::Sleep);
                    }
                    if row(
                        ui,
                        Some(ICON_PICTURE_IN_PICTURE_ALT),
                        if popped {
                            "Back to the full window"
                        } else {
                            "Small window on top"
                        },
                        "",
                    ) {
                        self.acts.push(Act::PopOut);
                        next = None;
                    }
                }
                Menu::Sleep => {
                    if row(ui, Some(ICON_CHEVRON_LEFT), "Sleep timer", "") {
                        next = Some(Menu::Main);
                    }
                    if row(ui, tick(sleep.is_none()), "Off", "") {
                        if sleep.is_some() {
                            self.toast("Sleep timer off");
                        }
                        self.playing.sleep = None;
                        next = None;
                    }
                    for m in SLEEP_MINUTES {
                        if row(ui, None, &minutes_label(m), "") {
                            self.playing.sleep = Some(Sleep::At(clock_now + m as f64 * 60.0));
                            self.toast(&format!("Pausing in {}", minutes_label(m)));
                            next = None;
                        }
                    }
                    if row(
                        ui,
                        tick(sleep == Some(Sleep::EndOfVideo)),
                        "End of video",
                        "",
                    ) {
                        self.playing.sleep = Some(Sleep::EndOfVideo);
                        self.toast("Stopping when this video ends");
                        next = None;
                    }
                }
                Menu::Audio => {
                    if row(ui, Some(ICON_CHEVRON_LEFT), "Audio track", "") {
                        next = Some(Menu::Main);
                    }
                    for (i, t) in audio_tracks.iter().enumerate() {
                        let on = audio_idx == Some(i);
                        if row(ui, tick(on), &t.display_label(), "") {
                            if !on {
                                self.choose_audio_track(&ctx, i);
                            }
                            next = None;
                        }
                    }
                }
                Menu::Speed => {
                    if row(ui, Some(ICON_CHEVRON_LEFT), "Playback speed", "") {
                        next = Some(Menu::Main);
                    }
                    for s in SPEEDS {
                        if row(ui, tick((s - speed).abs() < 0.01), &speed_name(s), "") {
                            self.set_speed(s);
                            next = None;
                        }
                    }
                }
                Menu::Quality => {
                    if row(ui, Some(ICON_CHEVRON_LEFT), "Quality", "") {
                        next = Some(Menu::Main);
                    }
                    for q in &qualities {
                        let on = current.as_ref().is_some_and(|c| c.label == q.label);
                        if row(ui, tick(on), &q.label, "") {
                            if !on {
                                self.choose_quality(&ctx, q.clone());
                            }
                            next = None;
                        }
                    }
                }
                Menu::Captions => {
                    if row(ui, Some(ICON_CHEVRON_LEFT), "Subtitles/CC", "") {
                        next = Some(Menu::Main);
                    }
                    if row(ui, tick(caption.is_none() && !sub_wanted), "Off", "") {
                        self.choose_caption(&ctx, None);
                        next = None;
                    }
                    for (i, c) in captions.iter().enumerate() {
                        let on = caption == Some(i)
                            || (sub_wanted
                                && sub_active.as_ref().is_some_and(|s| {
                                    s.lang == crate::subtitles::clean_lang(&c.lang)
                                }));
                        if row(ui, tick(on), &c.label, "") {
                            self.choose_caption(&ctx, Some(i));
                            next = None;
                        }
                    }
                    if show_pref {
                        let on =
                            sub_wanted && sub_active.as_ref().is_some_and(|s| s.lang == pref_lang);
                        if row(ui, tick(on), &pref_lang.to_uppercase(), "") {
                            self.store.data.settings.captions = true;
                            self.store.touch();
                            self.request_subtitles(&ctx, &pref_lang);
                            next = None;
                        }
                    }
                    if row(
                        ui,
                        Some(ICON_SUBTITLES.outlined()),
                        "Save subtitles (.srt)",
                        "",
                    ) {
                        self.acts.push(Act::SaveSubtitles);
                        next = None;
                    }
                    if row(ui, Some(ICON_FORMAT_SIZE), "Subtitle style", "") {
                        self.prefs.tab = 2;
                        self.acts.push(Act::Go(Route::Settings));
                        next = None;
                    }
                }
            });
        self.playing.screen.menu = next;
    }
}

fn minutes_label(m: u32) -> String {
    if m >= 60 && m.is_multiple_of(60) {
        format!("{} hour{}", m / 60, if m == 60 { "" } else { "s" })
    } else if m > 60 {
        format!("{}h {:02} min", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}
