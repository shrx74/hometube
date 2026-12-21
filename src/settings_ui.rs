//! FreeTube-inspired Settings UI with left category rail, elevated cards, 2-column toggles,
//! 16 popular color themes, full isolated Profile Manager, and DeArrow live diagnostics.

use crate::api::Fetch;
use crate::app::{note, text_field, App, Dialog};
use crate::sponsor::KINDS as MARKS;
use crate::store::Settings;
use crate::theme::{self, *};
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Key, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

struct TabDef {
    id: usize,
    label: &'static str,
    icon: MaterialIcon,
}

const TABS: [TabDef; 10] = [
    TabDef {
        id: 0,
        label: "General",
        icon: ICON_TUNE,
    },
    TabDef {
        id: 1,
        label: "Theme",
        icon: ICON_PALETTE,
    },
    TabDef {
        id: 2,
        label: "Player",
        icon: ICON_PLAY_CIRCLE,
    },
    TabDef {
        id: 9,
        label: "Downloads",
        icon: ICON_DOWNLOAD,
    },
    TabDef {
        id: 3,
        label: "External Player",
        icon: ICON_OPEN_IN_NEW,
    },
    TabDef {
        id: 4,
        label: "Profiles",
        icon: ICON_GROUP,
    },
    TabDef {
        id: 5,
        label: "Distraction Free",
        icon: ICON_VISIBILITY_OFF,
    },
    TabDef {
        id: 6,
        label: "Privacy & Data",
        icon: ICON_STORAGE,
    },
    TabDef {
        id: 7,
        label: "Proxy & Network",
        icon: ICON_HUB,
    },
    TabDef {
        id: 8,
        label: "SponsorBlock & DeArrow",
        icon: ICON_SHIELD,
    },
];

impl App {
    pub fn settings_view(&mut self, ui: &mut Ui) {
        let view = ui.max_rect();
        let pal = self.pal;
        let wide = view.width() >= 760.0;

        let mut order: Vec<usize> = (0..TABS.len()).collect();
        if self.settings_sort_az {
            order.sort_by_key(|&i| TABS[i].label);
        }

        let body = if wide {
            let rail = Rect::from_min_size(view.min, vec2(236.0, view.height()));
            self.settings_rail(ui, rail, &order);
            ui.painter()
                .vline(rail.right(), view.y_range(), Stroke::new(1.0, pal.line));
            Rect::from_min_max(pos2(rail.right() + 1.0, view.top()), view.max)
        } else {
            let bar = Rect::from_min_size(view.min, vec2(view.width(), 56.0));
            self.settings_top_tabs(ui, bar, &order);
            ui.painter()
                .hline(view.x_range(), bar.bottom(), Stroke::new(1.0, pal.line));
            Rect::from_min_max(pos2(view.left(), bar.bottom() + 1.0), view.max)
        };

        let mut c = ui.new_child(UiBuilder::new().max_rect(body).id_salt("settings-body"));
        c.set_clip_rect(body.intersect(ui.clip_rect()));

        let mut area = egui::ScrollArea::vertical()
            .id_salt(("settings-scroll", self.settings_tab))
            .auto_shrink(false);
        if self.opts.scroll > 0.0 {
            area = area.vertical_scroll_offset(self.opts.scroll);
        }
        area.show(&mut c, |ui| {
            self.nudge_page(ui, body.height());
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(24, 20))
                .show(ui, |ui| {
                    let avail = (body.width() - 48.0).max(260.0);
                    let content_w = avail.min(960.0);
                    ui.set_width(content_w);

                    // Top toolbar: "Show keyboard shortcuts" button + "Sort Settings Sections (A-Z)"
                    self.settings_toolbar(ui, content_w);
                    ui.add_space(16.0);

                    let before = self.store.data.settings.clone();
                    let mut s = before.clone();
                    let mut speed_pick = None;

                    match self.settings_tab {
                        0 => self.tab_general(ui, &mut s),
                        1 => self.tab_theme(ui, &mut s),
                        2 => self.tab_player(ui, &mut s, &mut speed_pick),
                        3 => self.tab_external_player(ui, &mut s),
                        4 => self.tab_profiles(ui),
                        5 => self.tab_distraction_free(ui, &mut s),
                        6 => self.tab_privacy_data(ui, &mut s),
                        7 => self.tab_proxy_network(ui, &mut s),
                        8 => self.tab_sponsor_dearrow(ui, &mut s),
                        9 => self.tab_downloads(ui, &mut s),
                        _ => self.tab_general(ui, &mut s),
                    }

                    if s != before {
                        let theme_changed =
                            s.theme != before.theme || s.accent != before.accent || s.dark != before.dark;
                        self.store.data.settings = s.clone();
                        self.store.touch();
                        if theme_changed {
                            self.set_theme(ui.ctx(), s.resolved_theme_id(), s.accent, false);
                        }
                        self.settings_changed(&before);
                    }
                    if let Some(v) = speed_pick {
                        self.set_speed(v);
                    }
                    ui.add_space(40.0);
                });
        });
    }

    fn settings_rail(&mut self, ui: &mut Ui, rail: Rect, order: &[usize]) {
        let pal = self.pal;
        ui.painter().rect_filled(rail, 0, pal.bg);
        let mut c = ui.new_child(UiBuilder::new().max_rect(rail).id_salt("settings-rail"));
        c.set_clip_rect(rail.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt("settings-rail-scroll")
            .auto_shrink(false)
            .show(&mut c, |ui| {
                ui.add_space(18.0);
                let (hr, _) = ui.allocate_exact_size(vec2(rail.width(), 40.0), Sense::hover());
                text(
                    ui.painter(),
                    pos2(hr.left() + 22.0, hr.center().y - 13.0),
                    "Settings",
                    spec(bold(22.0), pal.text, rail.width() - 32.0, 1, 26.0),
                );
                ui.add_space(8.0);
                for &idx in order {
                    let tab = &TABS[idx];
                    let active = self.settings_tab == tab.id;
                    let (r, _) =
                        ui.allocate_exact_size(vec2(rail.width(), 42.0), Sense::hover());
                    let hit_r = Rect::from_min_size(
                        r.min + vec2(10.0, 1.0),
                        vec2(rail.width() - 20.0, 40.0),
                    );
                    let resp = hit(ui, hit_r, ("stab", tab.id));
                    if resp.hovered() || active {
                        ui.painter().rect_filled(
                            hit_r,
                            round(10.0),
                            if resp.hovered() {
                                pal.fill_hover
                            } else {
                                pal.fill
                            },
                        );
                    }
                    icon(
                        ui.painter(),
                        pos2(hit_r.left() + 18.0, hit_r.center().y),
                        if active { tab.icon } else { tab.icon.outlined() },
                        20.0,
                        if active { pal.text } else { pal.sub },
                    );
                    text(
                        ui.painter(),
                        pos2(hit_r.left() + 40.0, hit_r.center().y - 10.0),
                        tab.label,
                        spec(
                            if active { medium(14.0) } else { regular(14.0) },
                            if active { pal.text } else { pal.sub },
                            hit_r.width() - 46.0,
                            1,
                            20.0,
                        ),
                    );
                    if resp.clicked() {
                        self.settings_tab = tab.id;
                        if tab.id == 4 {
                            self.refresh_account_counts();
                        }
                    }
                }
                ui.add_space(24.0);
            });
    }

    fn settings_top_tabs(&mut self, ui: &mut Ui, bar: Rect, order: &[usize]) {
        let pal = self.pal;
        let mut c = ui.new_child(UiBuilder::new().max_rect(bar).id_salt("settings-top-tabs"));
        c.set_clip_rect(bar.intersect(ui.clip_rect()));
        egui::ScrollArea::horizontal()
            .id_salt("settings-top-scroll")
            .auto_shrink(false)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(&mut c, |ui| {
                let total: f32 = order
                    .iter()
                    .map(|&i| chip_width(ui, TABS[i].label) + 8.0)
                    .sum::<f32>()
                    + 32.0;
                let (r, _) = ui.allocate_exact_size(vec2(total, 56.0), Sense::hover());
                let mut x = r.left() + 16.0;
                for &idx in order {
                    let tab = &TABS[idx];
                    if chip(
                        ui,
                        pos2(x, r.top() + 12.0),
                        tab.label,
                        self.settings_tab == tab.id,
                        &pal,
                    )
                    .clicked()
                    {
                        self.settings_tab = tab.id;
                        if tab.id == 4 {
                            self.refresh_account_counts();
                        }
                    }
                    x += chip_width(ui, tab.label) + 8.0;
                }
            });
    }

    fn settings_toolbar(&mut self, ui: &mut Ui, width: f32) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
        let btn = pill(
            ui,
            r.min,
            Some(ICON_KEYBOARD.outlined()),
            "Keyboard shortcuts",
            Tone::Soft,
            &pal,
        );
        if btn.clicked() {
            self.dialog = Some(Dialog::KeyboardShortcuts);
        }

        let sort_label = "Sort sections A–Z";
        let sx = btn.rect.right() + 20.0;
        if sx + 180.0 <= r.right() {
            inline_switch(
                ui,
                pos2(sx, r.top() + 7.0),
                sort_label,
                &mut self.settings_sort_az,
                &pal,
            );
        }
    }

    // ------------------------------------------------------------ tab 0: General

    fn tab_general(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "General", "tab-general", |ui| {
            let zoom_labels: Vec<String> = crate::store::ZOOM_CHOICES
                .iter()
                .map(|z| format!("{:.0}%", z * 100.0))
                .collect();
            let cur_zoom = ui.ctx().zoom_factor();
            let on_zoom = crate::store::ZOOM_CHOICES
                .iter()
                .position(|z| (z - cur_zoom).abs() < 0.02)
                .unwrap_or(usize::MAX);
            let native =
                (ui.ctx().native_pixels_per_point().unwrap_or(1.0) * 100.0).round() as i32;
            let zoom_about = if on_zoom == usize::MAX {
                format!(
                    "Now {:.0}% · screen scaling {native}% (Ctrl + / - / 0).",
                    cur_zoom * 100.0
                )
            } else {
                format!("Works with your screen's {native}% scaling (Ctrl + / - / 0).")
            };
            if let Some(i) = choice_row(
                ui,
                "Interface size",
                &zoom_about,
                &zoom_labels,
                on_zoom,
                &pal,
            ) {
                s.zoom = crate::store::ZOOM_CHOICES[i];
                self.set_zoom(ui.ctx(), s.zoom, self.opts.zoom.is_none());
            }

            let labels = ["Slow", "Normal", "Fast", "Fastest"].map(String::from);
            if let Some(i) = choice_row(
                ui,
                "Scrolling speed",
                "For the mouse wheel and touchpad.",
                &labels,
                s.scroll_speed.min(3),
                &pal,
            ) {
                s.scroll_speed = i;
            }

            let landing_labels: Vec<String> = crate::store::LANDINGS
                .iter()
                .map(|(_, l)| (*l).to_string())
                .collect();
            let landing_on = crate::store::LANDINGS
                .iter()
                .position(|(k, _)| *k == s.landing)
                .unwrap_or(0);
            if let Some(i) = choice_row(
                ui,
                "Default landing page",
                "Which page opens when HomeTube starts.",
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
                    (
                        "Block Shorts",
                        "Hides Shorts from Home, search, channels and menus.",
                        &mut s.no_shorts,
                    ),
                    (
                        "Suggest from watch history",
                        "Home follows on from videos you opened. Off stays neutral.",
                        &mut s.home_history,
                    ),
                    (
                        "Fast RSS subscription feeds",
                        "Fetches Atom feeds with ETag caching for instant loading.",
                        &mut s.rss_feeds,
                    ),
                    (
                        "Stream through my server",
                        "Routes video streams through your Invidious instance.",
                        &mut s.through_server,
                    ),
                ],
            );

            ui.add_space(12.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            if pill(
                ui,
                r.min,
                Some(ICON_DNS.outlined()),
                "Open video server settings",
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                self.acts.push(Act::Go(Route::Server));
            }
        });
    }

    // ------------------------------------------------------------ tab 1: Theme

    fn tab_theme(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Theme", "tab-theme", |ui| {
            note(
                ui,
                "Pick any color theme below — including Catppuccin, Dracula, Nord, Tokyo Night, Gruvbox, Rosé Pine, and AMOLED Black.",
                &pal,
            );
            ui.add_space(16.0);

            let cur_id = self
                .opts
                .theme
                .as_deref()
                .unwrap_or_else(|| s.resolved_theme_id())
                .to_string();
            let avail = ui.available_width();
            let cols = if avail >= 640.0 {
                3
            } else if avail >= 380.0 {
                2
            } else {
                1
            };
            let gap = 12.0;
            let cw = (avail - gap * (cols - 1) as f32) / cols as f32;
            let ch = 92.0;
            let rows = theme::THEMES.len().div_ceil(cols);
            let (area, _) =
                ui.allocate_exact_size(vec2(avail, rows as f32 * (ch + gap)), Sense::hover());

            for (i, preset) in theme::THEMES.iter().enumerate() {
                let col = i % cols;
                let row = i / cols;
                let rect = Rect::from_min_size(
                    area.min + vec2(col as f32 * (cw + gap), row as f32 * (ch + gap)),
                    vec2(cw, ch),
                );
                let active = preset.id == cur_id;
                let resp = hit(ui, rect, ("theme-card", preset.id));

                // Theme card background uses the preset's own real background color!
                let border = if active {
                    Stroke::new(2.0, pal.text)
                } else if resp.hovered() {
                    Stroke::new(1.5, pal.sub)
                } else {
                    Stroke::new(1.0, pal.line)
                };
                ui.painter().rect(
                    rect,
                    round(12.0),
                    preset.pal.bg,
                    border,
                    egui::StrokeKind::Inside,
                );

                // Theme name & Dark/Light tag rendered in the theme's own text colors!
                text(
                    ui.painter(),
                    pos2(rect.left() + 14.0, rect.top() + 12.0),
                    preset.name,
                    spec(medium(14.0), preset.pal.text, cw - 44.0, 1, 20.0),
                );
                text(
                    ui.painter(),
                    pos2(rect.left() + 14.0, rect.top() + 34.0),
                    if preset.dark { "Dark theme" } else { "Light theme" },
                    spec(regular(12.0), preset.pal.sub, cw - 28.0, 1, 18.0),
                );

                // Mini swatch pill on bottom-left of the card.
                let mini = Rect::from_min_size(pos2(rect.left() + 14.0, rect.bottom() - 32.0), vec2(66.0, 22.0));
                ui.painter().rect_filled(mini, round(6.0), preset.pal.card);
                for (di, col_dot) in [preset.pal.red, preset.pal.link, preset.pal.text, preset.pal.sub]
                    .into_iter()
                    .enumerate()
                {
                    ui.painter().circle_filled(
                        pos2(mini.left() + 11.0 + di as f32 * 14.0, mini.center().y),
                        4.2,
                        col_dot,
                    );
                }

                if active {
                    icon(
                        ui.painter(),
                        pos2(rect.right() - 20.0, rect.top() + 21.0),
                        ICON_CHECK_CIRCLE,
                        18.0,
                        preset.pal.text,
                    );
                }

                if resp.clicked() {
                    s.theme = preset.id.into();
                    s.dark = preset.dark;
                }
            }

            ui.add_space(16.0);
            sub_heading(ui, "Accent color", &pal);
            note(
                ui,
                "Highlight color for switches, active tabs, and links. Choose Theme to follow the preset.",
                &pal,
            );
            ui.add_space(10.0);
            let (ar, _) = ui.allocate_exact_size(vec2(avail, 40.0), Sense::hover());
            let mut ax = ar.left();
            for (i, (name, col)) in theme::ACCENTS.iter().enumerate() {
                let on = s.accent == i;
                let w = chip_width(ui, name) + if col.is_some() { 18.0 } else { 0.0 };
                let r = Rect::from_min_size(pos2(ax, ar.top() + 4.0), vec2(w, 32.0));
                let resp = hit(ui, r, ("accent-pick", i));
                ui.painter().rect(
                    r,
                    round(8.0),
                    if on {
                        pal.strong
                    } else if resp.hovered() {
                        pal.fill_hover
                    } else {
                        pal.fill
                    },
                    Stroke::NONE,
                    egui::StrokeKind::Inside,
                );
                let mut tx = r.left() + 12.0;
                if let Some(c) = col {
                    ui.painter()
                        .circle_filled(pos2(tx + 5.0, r.center().y), 6.0, *c);
                    tx += 18.0;
                }
                text(
                    ui.painter(),
                    pos2(tx, r.center().y - 10.0),
                    name,
                    spec(
                        medium(13.0),
                        if on { pal.on_strong } else { pal.text },
                        w,
                        1,
                        20.0,
                    ),
                );
                if resp.clicked() {
                    s.accent = i;
                }
                ax += w + 8.0;
                if ax + 80.0 > ar.right() {
                    break;
                }
            }
        });
    }

    // ------------------------------------------------------------ tab 2: Player

    fn tab_player(&mut self, ui: &mut Ui, s: &mut Settings, speed_pick: &mut Option<f32>) {
        let pal = self.pal;
        panel_card(ui, &pal, "Player & Audio", "tab-player", |ui| {
            let sizes = [2160, 1440, 1080, 720, 480, 360];
            let qlabels: Vec<String> = sizes
                .iter()
                .map(|q| match q {
                    2160 => "4K".into(),
                    q => format!("{q}p"),
                })
                .collect();
            let on = sizes.iter().position(|q| *q == s.quality).unwrap_or(2);
            if let Some(i) = choice_row(
                ui,
                "Preferred quality",
                "Videos start at this quality, or the best available below it.",
                &qlabels,
                on,
                &pal,
            ) {
                s.quality = sizes[i];
            }

            let slabels: Vec<String> = crate::watch::SPEEDS
                .iter()
                .map(|v| format!("{v}x"))
                .collect();
            let son = crate::watch::SPEEDS
                .iter()
                .position(|v| (v - s.speed).abs() < 0.01)
                .unwrap_or(usize::MAX);
            if let Some(i) = choice_row(
                ui,
                "Default speed",
                "Up to 4x. Press [ or ] while watching for fine 0.05x steps.",
                &slabels,
                son,
                &pal,
            ) {
                *speed_pick = Some(crate::watch::SPEEDS[i]);
            }

            let alangs: [(&str, &str); 6] = [
                ("", "Original"),
                ("en", "English"),
                ("es", "Spanish"),
                ("fr", "French"),
                ("de", "German"),
                ("ja", "Japanese"),
            ];
            let alabels: Vec<String> = alangs.iter().map(|(_, l)| (*l).to_string()).collect();
            let aon = alangs
                .iter()
                .position(|(c, _)| *c == s.audio_lang)
                .unwrap_or(0);
            if let Some(i) = choice_row(
                ui,
                "Preferred audio track",
                "Prefers this language when multiple tracks exist (non-DRC by default).",
                &alabels,
                aon,
                &pal,
            ) {
                s.audio_lang = alangs[i].0.into();
            }

            toggle_grid(
                ui,
                &pal,
                &mut [
                    (
                        "Audio-only mode",
                        "Streams audio only and shows cover art.",
                        &mut s.audio_only,
                    ),
                    (
                        "Volume boost (up to 200%)",
                        "Raises maximum volume for quiet videos.",
                        &mut s.volume_boost,
                    ),
                    (
                        "Normalize loudness",
                        "Balances quiet and loud parts automatically.",
                        &mut s.normalize_audio,
                    ),
                    (
                        "Autoplay",
                        "Plays the next video when the current one ends.",
                        &mut s.autoplay,
                    ),
                    (
                        "Keep playing in corner",
                        "Continues in miniplayer when navigating away.",
                        &mut s.corner,
                    ),
                    (
                        "Captions on by default",
                        "Turns on subtitles whenever available.",
                        &mut s.captions,
                    ),
                ],
            );
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "Subtitles & Video Screenshots", "tab-subs-shot", |ui| {
            let clangs: [(&str, &str); 6] = [
                ("en", "English"),
                ("es", "Spanish"),
                ("fr", "French"),
                ("de", "German"),
                ("ja", "Japanese"),
                ("pt", "Portuguese"),
            ];
            let clabels: Vec<String> = clangs.iter().map(|(_, l)| (*l).to_string()).collect();
            let con = clangs
                .iter()
                .position(|(c, _)| *c == s.caption_lang)
                .unwrap_or(0);
            if let Some(i) = choice_row(
                ui,
                "Preferred caption language",
                "Chosen automatically when captions are turned on.",
                &clabels,
                con,
                &pal,
            ) {
                s.caption_lang = clangs[i].0.into();
            }
            let csizes = [30u32, 36, 40, 48, 56];
            let cslabels: Vec<String> = ["Small", "Medium", "Normal", "Large", "Huge"]
                .map(String::from)
                .to_vec();
            let cson = csizes
                .iter()
                .position(|sz| *sz == s.caption_size)
                .unwrap_or(2);
            if let Some(i) = choice_row(ui, "Caption size", "", &cslabels, cson, &pal) {
                s.caption_size = csizes[i];
            }
            let cbgs = [0u8, 40, 75, 100];
            let cbglabels: Vec<String> = ["None", "Light", "Medium", "Solid"]
                .map(String::from)
                .to_vec();
            let cbgon = cbgs.iter().position(|o| *o == s.caption_bg).unwrap_or(2);
            if let Some(i) = choice_row(ui, "Caption background", "", &cbglabels, cbgon, &pal) {
                s.caption_bg = cbgs[i];
            }

            ui.add_space(8.0);
            note(
                ui,
                "Video screenshots folder (press S while watching; leave blank for Pictures/HomeTube):",
                &pal,
            );
            ui.add_space(6.0);
            let w = ui.available_width();
            let mut sdir = std::mem::take(&mut self.screenshot_dir_input);
            text_field(
                ui,
                &mut sdir,
                &crate::store::default_screenshot_dir(self.store.dir()).to_string_lossy(),
                w.min(480.0),
                &pal,
            );
            if sdir != s.screenshot_dir {
                s.screenshot_dir = sdir.clone();
            }
            self.screenshot_dir_input = sdir;
            ui.add_space(6.0);
            toggle_row(
                ui,
                "Copy saved screenshot path to clipboard",
                "Makes it quick to paste or locate after pressing S.",
                &mut s.screenshot_copy,
                &pal,
            );
        });
    }

    // ------------------------------------------------------------ tab 3: External Player

    fn tab_external_player(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "External Player", "tab-ext-player", |ui| {
            let ep_presets = ["mpv", "vlc"];
            let ep_labels = ["mpv", "vlc", "Custom"].map(String::from);
            let ep_on = ep_presets
                .iter()
                .position(|p| *p == s.ext_player)
                .unwrap_or(2);
            if let Some(i) = choice_row(
                ui,
                "Player preset",
                "Used when you pick \"Open in external player\" on any video.",
                &ep_labels,
                ep_on,
                &pal,
            ) {
                if i < ep_presets.len() {
                    s.ext_player = ep_presets[i].into();
                    self.ext_player_input = s.ext_player.clone();
                }
            }
            let w = ui.available_width();
            note(ui, "Player executable or command:", &pal);
            ui.add_space(4.0);
            let mut ep_cmd = std::mem::take(&mut self.ext_player_input);
            text_field(
                ui,
                &mut ep_cmd,
                "Player command (e.g. mpv or vlc)",
                w.min(420.0),
                &pal,
            );
            if ep_cmd != s.ext_player {
                s.ext_player = ep_cmd.clone();
            }
            self.ext_player_input = ep_cmd;
            ui.add_space(10.0);
            note(ui, "Optional extra command-line arguments:", &pal);
            ui.add_space(4.0);
            let mut ep_args = std::mem::take(&mut self.ext_args_input);
            text_field(
                ui,
                &mut ep_args,
                "Extra arguments (e.g. --fs)",
                w.min(520.0),
                &pal,
            );
            if ep_args != s.ext_player_args {
                s.ext_player_args = ep_args.clone();
            }
            self.ext_args_input = ep_args;
        });
    }

    // ------------------------------------------------------------ tab 4: Profile Manager

    fn tab_profiles(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        if self.account_counts_cache.is_empty() {
            self.refresh_account_counts();
        }
        panel_card(ui, &pal, "Profile Manager", "tab-accounts", |ui| {
            let avail = ui.available_width();
            note(
                ui,
                "Create separate profiles for different moods or people. Each profile keeps its own subscriptions, watch history, playlists, Watch later, Liked videos, and preferences.",
                &pal,
            );
            ui.add_space(12.0);
            let (tr, _) = ui.allocate_exact_size(vec2(avail, 44.0), Sense::hover());
            if pill(
                ui,
                tr.min,
                Some(ICON_PERSON_ADD.outlined()),
                "New profile",
                Tone::Strong,
                &pal,
            )
            .clicked()
            {
                self.dialog_text.clear();
                self.dialog_bio.clear();
                self.dialog_tint = self.store.accounts.len() % crate::profile::TINTS.len();
                self.dialog = Some(Dialog::NewAccount);
            }
            ui.add_space(12.0);

            let accounts = self.store.accounts.clone();
            let active_id = self.store.active_account_id.clone();
            let mut do_switch = None;
            let mut do_edit = None;
            let mut do_delete = None;
            let mut do_pic = None;
            let mut do_clear_pic = None;

            for acct in &accounts {
                let is_active = acct.id == active_id;
                let (subs_n, lists_n, hist_n) = self
                    .account_counts_cache
                    .get(&acct.id)
                    .copied()
                    .unwrap_or((0, 0, 0));
                let has_pic = self.account_avatar(ui.ctx(), &acct.id).is_some();

                let card_h = 112.0;
                let (r, _) = ui.allocate_exact_size(vec2(avail, card_h), Sense::hover());
                let border = if is_active {
                    Stroke::new(1.5, pal.sub)
                } else {
                    Stroke::new(1.0, pal.line)
                };
                ui.painter().rect(
                    r,
                    round(12.0),
                    pal.bg,
                    border,
                    egui::StrokeKind::Inside,
                );

                // Profile avatar / letter circle
                self.draw_account_face(
                    ui,
                    &acct.id,
                    &acct.name,
                    acct.tint,
                    pos2(r.left() + 44.0, r.center().y),
                    56.0,
                );

                let tx = r.left() + 86.0;
                let name_w = text(
                    ui.painter(),
                    pos2(tx, r.top() + 14.0),
                    &acct.name,
                    spec(bold(16.0), pal.text, (avail - 260.0).max(120.0), 1, 22.0),
                )
                .x;
                if is_active {
                    let badge = Rect::from_min_size(pos2(tx + name_w + 10.0, r.top() + 15.0), vec2(54.0, 20.0));
                    ui.painter().rect_filled(badge, round(10.0), pal.strong);
                    ui.painter().text(
                        badge.center(),
                        Align2::CENTER_CENTER,
                        "Active",
                        medium(11.0),
                        pal.on_strong,
                    );
                }

                let stats = format!(
                    "{subs_n} sub{} · {lists_n} playlist{} · {hist_n} watched",
                    if subs_n == 1 { "" } else { "s" },
                    if lists_n == 1 { "" } else { "s" }
                );
                let line2 = if acct.bio.is_empty() {
                    stats
                } else {
                    format!("{} · {stats}", acct.bio)
                };
                text(
                    ui.painter(),
                    pos2(tx, r.top() + 40.0),
                    &line2,
                    spec(regular(13.0), pal.sub, (avail - 104.0).max(140.0), 1, 18.0),
                );

                // Action pills along the bottom of the profile card
                let by = r.top() + 66.0;
                let mut bx = tx;
                if !is_active {
                    let b = pill(
                        ui,
                        pos2(bx, by),
                        Some(ICON_SWAP_HORIZ),
                        "Switch",
                        Tone::Strong,
                        &pal,
                    );
                    if b.clicked() {
                        do_switch = Some(acct.id.clone());
                    }
                    bx = b.rect.right() + 8.0;
                }
                let b_edit = pill(
                    ui,
                    pos2(bx, by),
                    Some(ICON_EDIT.outlined()),
                    "Customize",
                    Tone::Soft,
                    &pal,
                );
                if b_edit.clicked() {
                    do_edit = Some(acct.clone());
                }
                bx = b_edit.rect.right() + 8.0;

                let b_pic = pill(
                    ui,
                    pos2(bx, by),
                    Some(ICON_ADD_A_PHOTO.outlined()),
                    if has_pic { "Change photo" } else { "Photo" },
                    Tone::Soft,
                    &pal,
                );
                if b_pic.clicked() && self.choosing.is_none() {
                    do_pic = Some(acct.id.clone());
                }
                bx = b_pic.rect.right() + 8.0;

                if has_pic && bx + 100.0 <= r.right() {
                    let b_clr = pill(ui, pos2(bx, by), None, "Use letter", Tone::Plain, &pal);
                    if b_clr.clicked() {
                        do_clear_pic = Some(acct.id.clone());
                    }
                    bx = b_clr.rect.right() + 8.0;
                }

                if acct.id != "default" && accounts.len() > 1 {
                    let dw = pill_width(ui, true, "Delete");
                    let dx = (r.right() - dw - 12.0).max(bx);
                    if dx + dw <= r.right() - 4.0
                        && pill(
                            ui,
                            pos2(dx, by),
                            Some(ICON_DELETE.outlined()),
                            "Delete",
                            Tone::Plain,
                            &pal,
                        )
                        .clicked()
                    {
                        do_delete = Some(acct.id.clone());
                    }
                }
                ui.add_space(10.0);
            }

            if let Some(id) = do_switch {
                self.acts.push(Act::SwitchAccount(id));
            }
            if let Some(acct) = do_edit {
                self.dialog_text = acct.name;
                self.dialog_bio = acct.bio;
                self.dialog_tint = acct.tint;
                self.dialog = Some(Dialog::EditAccount(acct.id));
            }
            if let Some(id) = do_pic {
                let dir = self.store.account_dir_for(&id);
                self.choosing_for = Some(id);
                self.choosing = Some(Fetch::run(ui.ctx(), move || crate::profile::choose(&dir)));
            }
            if let Some(id) = do_clear_pic {
                let dir = self.store.account_dir_for(&id);
                crate::profile::clear(&dir);
                if id == self.store.active_account_id {
                    self.me = None;
                }
                self.account_avatars.remove(&id);
            }
            if let Some(id) = do_delete {
                self.dialog = Some(Dialog::DeleteAccount(id));
            }
        });

        ui.add_space(16.0);
        panel_card(
            ui,
            &pal,
            "Channel Groups (inside active profile)",
            "tab-sub-groups",
            |ui| {
                note(
                    ui,
                    "Optional channel groups to filter the Subscriptions page within the current profile.",
                    &pal,
                );
                ui.add_space(8.0);
                let profiles = self.store.data.profiles.clone();
                for p in &profiles {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
                    let [a, g, bl] =
                        crate::profile::TINTS[p.color_idx % crate::profile::TINTS.len()];
                    let dot = pos2(r.left() + 12.0, r.center().y);
                    if hit(
                        ui,
                        Rect::from_center_size(dot, Vec2::splat(24.0)),
                        ("pcol", &p.id),
                    )
                    .on_hover_text("Change color")
                    .clicked()
                    {
                        self.store
                            .recolor_profile(&p.id, (p.color_idx + 1) % crate::profile::TINTS.len());
                    }
                    ui.painter()
                        .circle_filled(dot, 8.0, Color32::from_rgb(a, g, bl));
                    text(
                        ui.painter(),
                        pos2(r.left() + 30.0, r.top() + 11.0),
                        &format!("{} ({} channels)", p.name, p.channels.len()),
                        spec(medium(14.0), pal.text, r.width() - 200.0, 1, 20.0),
                    );
                    let dw = pill_width(ui, false, "Delete");
                    let rw = pill_width(ui, false, "Rename");
                    if pill(
                        ui,
                        pos2(r.right() - dw - rw - 8.0, r.top() + 3.0),
                        None,
                        "Rename",
                        Tone::Plain,
                        &pal,
                    )
                    .clicked()
                    {
                        self.dialog_text = p.name.clone();
                        self.dialog = Some(Dialog::RenameProfile(p.id.clone()));
                    }
                    if pill(
                        ui,
                        pos2(r.right() - dw, r.top() + 3.0),
                        None,
                        "Delete",
                        Tone::Plain,
                        &pal,
                    )
                    .clicked()
                    {
                        self.store.delete_profile(&p.id);
                        self.sub_feed = crate::api::Load::Idle;
                    }
                }
                let (pr, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
                if pill(
                    ui,
                    pr.min + vec2(0.0, 4.0),
                    Some(ICON_ADD),
                    "New channel group",
                    Tone::Soft,
                    &pal,
                )
                .clicked()
                {
                    self.dialog_text.clear();
                    self.dialog = Some(Dialog::NewProfile);
                }
            },
        );
    }

    // ------------------------------------------------------------ tab 5: Distraction Free

    fn tab_distraction_free(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Distraction Free", "tab-df", |ui| {
            toggle_grid(
                ui,
                &pal,
                &mut [
                    (
                        "Hide related videos",
                        "Hides recommended sidebar on the watch page.",
                        &mut s.hide_related,
                    ),
                    (
                        "Hide comments",
                        "Removes the comments section under videos.",
                        &mut s.hide_comments,
                    ),
                    (
                        "Hide live chat",
                        "Hides the live chat panel on live streams.",
                        &mut s.hide_chat,
                    ),
                    (
                        "Hide view counts",
                        "Hides view numbers across cards and watch pages.",
                        &mut s.hide_views,
                    ),
                    (
                        "Hide like counts",
                        "Keeps the Like button without showing the count.",
                        &mut s.hide_likes,
                    ),
                    (
                        "Hide subscriber counts",
                        "Hides subscriber numbers under channel names.",
                        &mut s.hide_subs,
                    ),
                    (
                        "Hide Explore in sidebar",
                        "Removes the Explore topics section from the guide.",
                        &mut s.hide_explore,
                    ),
                ],
            );
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "Content Filters", "tab-filters", |ui| {
            note(
                ui,
                "Hide videos from specific channels or matching words in the title across Home, Search, and Related.",
                &pal,
            );
            ui.add_space(10.0);
            let fw = ui.available_width();
            let aw = pill_width(ui, false, "Add");
            let mut kw_in = std::mem::take(&mut self.keyword_input);
            let kf = text_field(
                ui,
                &mut kw_in,
                "Add a title keyword to block…",
                (fw - aw - 16.0).max(160.0),
                &pal,
            );
            let kat = kf.rect.right_center();
            self.keyword_input = kw_in;
            let kenter = kf.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if pill(
                ui,
                pos2(kat.x + 24.0, kat.y - 18.0),
                None,
                "Add",
                Tone::Soft,
                &pal,
            )
            .clicked()
                || kenter
            {
                let kw = std::mem::take(&mut self.keyword_input);
                if self.store.add_blocked_keyword(&kw) {
                    self.toast(&format!("Filtering titles containing \"{kw}\""));
                }
            }
            let kws = self.store.data.blocked_keywords.clone();
            if !kws.is_empty() {
                ui.add_space(10.0);
                let labels: Vec<String> = kws.iter().map(|k| format!("{k}  ×")).collect();
                let (press, h) = ui
                    .push_id("blocked-kws", |ui| {
                        chips(
                            ui,
                            ui.cursor().min,
                            ui.available_width(),
                            &labels,
                            usize::MAX,
                            &pal,
                        )
                    })
                    .inner;
                ui.add_space(h + 8.0);
                if let Some(i) = press {
                    self.store.remove_blocked_keyword(&kws[i]);
                }
            }
            let blocked_chs = self.store.data.blocked_channels.clone();
            if !blocked_chs.is_empty() {
                ui.add_space(8.0);
                note(ui, "Hidden channels:", &pal);
                for ch in &blocked_chs {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
                    text(
                        ui.painter(),
                        r.min + vec2(0.0, 9.0),
                        &ch.name,
                        spec(regular(14.0), pal.text, r.width() - 100.0, 1, 20.0),
                    );
                    let uw = pill_width(ui, false, "Unhide");
                    if pill(
                        ui,
                        pos2(r.right() - uw, r.top() + 1.0),
                        None,
                        "Unhide",
                        Tone::Plain,
                        &pal,
                    )
                    .clicked()
                    {
                        self.store.unblock_channel(&ch.id);
                    }
                }
            }
        });
    }

    // ------------------------------------------------------------ tab 6: Privacy & Data

    fn tab_privacy_data(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Privacy & Data", "tab-data", |ui| {
            note(
                ui,
                "All subscriptions, history, playlists, and preferences for the active profile are kept locally in SQLite on this computer.",
                &pal,
            );
            ui.add_space(8.0);
            toggle_row(
                ui,
                "Keep watch history",
                "Also remembers where you stopped in each video.",
                &mut s.keep_history,
                &pal,
            );
            ui.add_space(8.0);
            let busy_imp = self.import_job.is_some();
            let (r1, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
            let mut ix = r1.left();
            let b_imp = pill(
                ui,
                pos2(ix, r1.top()),
                Some(ICON_UPLOAD_FILE.outlined()),
                if busy_imp {
                    "Working…"
                } else {
                    "Import subscriptions"
                },
                Tone::Strong,
                &pal,
            );
            if b_imp.clicked() && !busy_imp {
                self.import_job = Some(Fetch::run(ui.ctx(), crate::import::pick_import_subs));
            }
            ix = b_imp.rect.right() + 8.0;
            let b_opml = pill(
                ui,
                pos2(ix, r1.top()),
                Some(ICON_DOWNLOAD),
                "Export OPML",
                Tone::Soft,
                &pal,
            );
            if b_opml.clicked() && !busy_imp {
                let xml = crate::import::export_opml(&self.store.data.subs);
                self.import_job = Some(Fetch::run(ui.ctx(), move || {
                    crate::import::pick_save_text(
                        "Export subscriptions (OPML)",
                        "hometube-subscriptions.opml",
                        "OPML",
                        "opml",
                        xml,
                        "Subscriptions exported as OPML",
                    )
                }));
            }
            ix = b_opml.rect.right() + 8.0;
            if pill(
                ui,
                pos2(ix, r1.top()),
                Some(ICON_DOWNLOAD),
                "Export subs JSON",
                Tone::Soft,
                &pal,
            )
            .clicked()
                && !busy_imp
            {
                if let Ok(json) = crate::import::export_subs_json(&self.store.data.subs) {
                    self.import_job = Some(Fetch::run(ui.ctx(), move || {
                        crate::import::pick_save_text(
                            "Export subscriptions (JSON)",
                            "hometube-subscriptions.json",
                            "JSON",
                            "json",
                            json,
                            "Subscriptions exported as JSON",
                        )
                    }));
                }
            }

            let (r2, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
            let mut bx = r2.left();
            let b_pl = pill(
                ui,
                pos2(bx, r2.top() + 4.0),
                Some(ICON_PLAYLIST_PLAY),
                "Export playlists",
                Tone::Soft,
                &pal,
            );
            if b_pl.clicked() && !busy_imp {
                if let Ok(json) = crate::import::export_playlists_json(&self.store.data.lists) {
                    self.import_job = Some(Fetch::run(ui.ctx(), move || {
                        crate::import::pick_save_text(
                            "Export playlists (JSON)",
                            "hometube-playlists.json",
                            "JSON",
                            "json",
                            json,
                            "Playlists exported",
                        )
                    }));
                }
            }
            bx = b_pl.rect.right() + 8.0;
            let b_bak = pill(
                ui,
                pos2(bx, r2.top() + 4.0),
                Some(ICON_SAVE.outlined()),
                "Backup profile",
                Tone::Soft,
                &pal,
            );
            if b_bak.clicked() && !busy_imp {
                if let Ok(json) = crate::import::export_backup_json(&self.store.data) {
                    self.import_job = Some(Fetch::run(ui.ctx(), move || {
                        crate::import::pick_save_text(
                            "Backup HomeTube profile",
                            "hometube-backup.json",
                            "JSON",
                            "json",
                            json,
                            "Profile backup saved",
                        )
                    }));
                }
            }
            bx = b_bak.rect.right() + 8.0;
            if pill(
                ui,
                pos2(bx, r2.top() + 4.0),
                Some(ICON_RESTORE),
                "Restore backup",
                Tone::Soft,
                &pal,
            )
            .clicked()
                && !busy_imp
            {
                self.import_job = Some(Fetch::run(ui.ctx(), crate::import::pick_restore_backup));
            }

            ui.add_space(8.0);
            let (r3, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
            if pill(
                ui,
                r3.min,
                Some(ICON_DELETE.outlined()),
                "Clear watch history",
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                self.dialog = Some(Dialog::ClearHistory);
            }
        });
    }

    // ------------------------------------------------------------ tab 7: Proxy & Network

    fn tab_proxy_network(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Proxy & Network", "tab-proxy", |ui| {
            note(
                ui,
                "Optional HTTP, SOCKS5, or Tor proxy (for example: socks5h://127.0.0.1:9050). Applied to API requests and direct streams.",
                &pal,
            );
            ui.add_space(10.0);
            let w = ui.available_width();
            let pw = pill_width(ui, false, "Apply");
            let mut p_in = std::mem::take(&mut self.proxy_input);
            let pf = text_field(
                ui,
                &mut p_in,
                "No proxy (direct)",
                (w - pw - 16.0).max(160.0),
                &pal,
            );
            let pat = pf.rect.right_center();
            self.proxy_input = p_in;
            let penter = pf.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if pill(
                ui,
                pos2(pat.x + 24.0, pat.y - 18.0),
                None,
                "Apply",
                Tone::Strong,
                &pal,
            )
            .clicked()
                || penter
            {
                let trimmed = self.proxy_input.trim().to_string();
                match crate::api::validate_proxy(&trimmed) {
                    Ok(_) => {
                        s.proxy = trimmed;
                        self.toast(if s.proxy.is_empty() {
                            "Proxy cleared"
                        } else {
                            "Proxy saved"
                        });
                    }
                    Err(e) => self.toast(&e),
                }
            }
            ui.add_space(16.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
            if pill(
                ui,
                r.min,
                Some(ICON_DNS.outlined()),
                "Manage primary & backup Invidious servers",
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                self.acts.push(Act::Go(Route::Server));
            }
        });
    }

    // ------------------------------------------------------------ tab 8: SponsorBlock & DeArrow

    fn tab_sponsor_dearrow(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "DeArrow (Cleaner Titles & Thumbnails)", "tab-dearrow", |ui| {
            let w = ui.available_width();
            toggle_row(
                ui,
                "Enable DeArrow",
                "Replaces clickbait titles and thumbnails using private 4-character hash lookups.",
                &mut s.dearrow,
                &pal,
            );
            if s.dearrow {
                toggle_grid(
                    ui,
                    &pal,
                    &mut [
                        (
                            "Replace video titles",
                            "Shows crowdsourced non-clickbait titles with a toggle for the original.",
                            &mut s.dearrow_titles,
                        ),
                        (
                            "Format titles in Title Case",
                            "Also cleans up ALL-CAPS clickbait titles automatically.",
                            &mut s.dearrow_title_case,
                        ),
                        (
                            "Replace thumbnails",
                            "Uses community-chosen or unedited video frames instead of clickbait art.",
                            &mut s.dearrow_thumbs,
                        ),
                    ],
                );
                ui.add_space(8.0);
                note(ui, "DeArrow server:", &pal);
                ui.add_space(4.0);
                let mut da_srv = std::mem::take(&mut self.dearrow_server_input);
                text_field(
                    ui,
                    &mut da_srv,
                    "https://sponsor.ajay.app (DeArrow)",
                    w.min(460.0),
                    &pal,
                );
                if da_srv.trim() != s.dearrow_server && !da_srv.trim().is_empty() {
                    s.dearrow_server = da_srv.trim().into();
                }
                self.dearrow_server_input = da_srv;
            }
            ui.add_space(10.0);
            let (checked, improved) = self.dearrow.stats();
            let status_txt = if let Some(msg) = &self.dearrow_test_msg {
                msg.clone()
            } else if s.dearrow {
                format!("Session stats: {checked} videos checked, {improved} improved.")
            } else {
                "Turn on Enable DeArrow above, then refresh (Ctrl + R) to see cleaner titles and thumbnails.".into()
            };
            note(ui, &status_txt, &pal);
            ui.add_space(8.0);
            let (br, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
            let testing = self.dearrow_test.is_some();
            let bt = pill(
                ui,
                br.min,
                Some(ICON_CHECK_CIRCLE.outlined()),
                if testing { "Testing…" } else { "Test DeArrow connection" },
                Tone::Soft,
                &pal,
            );
            if bt.clicked() && !testing {
                let api = self.api.clone();
                let srv = s.dearrow_server.clone();
                self.dearrow_test = Some(Fetch::run(ui.ctx(), move || {
                    crate::dearrow::test_connection(&api, &srv)
                }));
            }
            if pill(
                ui,
                pos2(bt.rect.right() + 8.0, br.top()),
                Some(ICON_REFRESH),
                "Clear DeArrow cache",
                Tone::Plain,
                &pal,
            )
            .clicked()
            {
                self.dearrow.clear();
                self.dearrow_test_msg = None;
                self.toast("DeArrow cache cleared");
            }
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "SponsorBlock", "tab-sb", |ui| {
            let w = ui.available_width();
            toggle_row(
                ui,
                "Skip and mute marked segments",
                "Supports skip, mute, highlight jump, full-video labels, and community chapters.",
                &mut s.sponsor_block,
                &pal,
            );
            if s.sponsor_block {
                for (i, mark) in MARKS.iter().enumerate() {
                    if let Some(m) = kind_row(ui, i, s.sponsor_mode(i), &pal) {
                        s.sponsor.insert(mark.key.into(), m);
                    }
                }
                ui.add_space(10.0);
                note(ui, "SponsorBlock server:", &pal);
                ui.add_space(4.0);
                let mut sb_srv = std::mem::take(&mut self.sponsor_server_input);
                text_field(
                    ui,
                    &mut sb_srv,
                    crate::sponsor::SERVER,
                    w.min(460.0),
                    &pal,
                );
                if sb_srv.trim() != s.sponsor_server && !sb_srv.trim().is_empty() {
                    s.sponsor_server = sb_srv.trim().into();
                }
                self.sponsor_server_input = sb_srv;
                let allow = self.store.data.sponsor_allowlist.clone();
                if !allow.is_empty() {
                    ui.add_space(10.0);
                    note(ui, "Allowlisted channels (SponsorBlock paused):", &pal);
                    for ch in &allow {
                        let (r, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
                        text(
                            ui.painter(),
                            r.min + vec2(0.0, 9.0),
                            &ch.name,
                            spec(regular(14.0), pal.text, r.width() - 100.0, 1, 20.0),
                        );
                        let rw = pill_width(ui, false, "Remove");
                        if pill(
                            ui,
                            pos2(r.right() - rw, r.top() + 1.0),
                            None,
                            "Remove",
                            Tone::Plain,
                            &pal,
                        )
                        .clicked()
                        {
                            self.store.toggle_sponsor_allow(&ch.id, &ch.name);
                        }
                    }
                }
                ui.add_space(8.0);
                note(
                    ui,
                    "Made by the SponsorBlock community (sponsor.ajay.app), shared under CC BY-NC-SA 4.0.",
                    &pal,
                );
            }
        });
    }
}

// ------------------------------------------------------------ local UI helpers

pub fn panel_card(
    ui: &mut Ui,
    pal: &Pal,
    title: &str,
    salt: &str,
    body: impl FnOnce(&mut Ui),
) {
    ui.push_id(salt, |ui| {
        let stroke = if pal.dark {
            Stroke::NONE
        } else {
            Stroke::new(1.0, pal.line)
        };
        egui::Frame::new()
            .fill(pal.card)
            .stroke(stroke)
            .corner_radius(16)
            .inner_margin(24)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (hr, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
                text(
                    ui.painter(),
                    hr.min,
                    title,
                    spec(bold(18.0), pal.text, hr.width(), 1, 24.0),
                );
                ui.painter().hline(
                    hr.x_range(),
                    hr.bottom() - 2.0,
                    Stroke::new(1.0, pal.line),
                );
                ui.add_space(12.0);
                body(ui);
            });
    });
}

fn sub_heading(ui: &mut Ui, title: &str, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    text(
        ui.painter(),
        r.min + vec2(0.0, 2.0),
        title,
        spec(medium(15.0), pal.text, r.width(), 1, 22.0),
    );
}

fn draw_switch(
    ui: &Ui,
    pos: egui::Pos2,
    on: bool,
    pal: &Pal,
    id: impl std::hash::Hash + std::fmt::Debug,
) -> bool {
    let r = Rect::from_min_size(pos, vec2(40.0, 22.0));
    switch(ui, r, on, ui.scope_id().with(("sw", id)), pal).clicked()
}

fn inline_switch(ui: &Ui, pos: egui::Pos2, label: &str, value: &mut bool, pal: &Pal) {
    if draw_switch(ui, pos, *value, pal, label) {
        *value = !*value;
    }
    text(
        ui.painter(),
        pos + vec2(50.0, 1.0),
        label,
        spec(regular(14.0), pal.sub, 240.0, 1, 20.0),
    );
}

pub fn toggle_row(ui: &mut Ui, label: &str, about: &str, value: &mut bool, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    let tw = (r.width() - 60.0).max(100.0);
    text(
        ui.painter(),
        pos2(r.left(), r.top() + 7.0),
        label,
        spec(medium(14.5), pal.text, tw, 1, 20.0),
    );
    text(
        ui.painter(),
        pos2(r.left(), r.top() + 29.0),
        about,
        spec(regular(12.5), pal.sub, tw, 1, 18.0),
    );
    let sw = pos2(r.right() - 40.0, r.center().y - 11.0);
    if draw_switch(ui, sw, *value, pal, label) {
        *value = !*value;
    }
}

/// Responsive 2-column toggle grid on wide views, collapsing cleanly to 1 column when narrow.
fn toggle_grid(ui: &mut Ui, pal: &Pal, items: &mut [(&str, &str, &mut bool)]) {
    let avail = ui.available_width();
    if avail < 560.0 {
        for (label, about, val) in items.iter_mut() {
            toggle_row(ui, label, about, val, pal);
        }
        return;
    }
    let gap = 28.0;
    let col_w = (avail - gap) / 2.0;
    for pair in items.chunks_mut(2) {
        let (r, _) = ui.allocate_exact_size(vec2(avail, 62.0), Sense::hover());
        for (ci, (label, about, val)) in pair.iter_mut().enumerate() {
            let x0 = r.left() + ci as f32 * (col_w + gap);
            let tw = (col_w - 56.0).max(80.0);
            text(
                ui.painter(),
                pos2(x0, r.top() + 6.0),
                label,
                spec(medium(14.5), pal.text, tw, 1, 20.0),
            );
            text(
                ui.painter(),
                pos2(x0, r.top() + 28.0),
                about,
                spec(regular(12.0), pal.sub, tw, 2, 16.0),
            );
            let sw = pos2(x0 + col_w - 40.0, r.top() + 14.0);
            if draw_switch(ui, sw, **val, pal, *label) {
                **val = !**val;
            }
        }
    }
}

pub fn choice_row(
    ui: &mut Ui,
    label: &str,
    about: &str,
    options: &[String],
    on: usize,
    pal: &Pal,
) -> Option<usize> {
    let top = if about.is_empty() { 32.0 } else { 52.0 };
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), top), Sense::hover());
    text(
        ui.painter(),
        r.min + vec2(0.0, 6.0),
        label,
        spec(medium(15.0), pal.text, r.width(), 1, 20.0),
    );
    if !about.is_empty() {
        text(
            ui.painter(),
            r.min + vec2(0.0, 28.0),
            about,
            spec(regular(12.5), pal.sub, r.width(), 1, 18.0),
        );
    }
    let (press, h) = ui
        .push_id(label, |ui| {
            chips(ui, ui.cursor().min, ui.available_width(), options, on, pal)
        })
        .inner;
    ui.add_space(h + 16.0);
    press
}

fn kind_row(ui: &mut Ui, i: usize, mode: u8, pal: &Pal) -> Option<u8> {
    let k = &MARKS[i];
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    ui.painter()
        .circle_filled(pos2(r.left() + 6.0, r.top() + 18.0), 5.0, k.color);
    let mut picked = None;
    ui.push_id(("sb-kind", i), |ui| {
        let labels = ["Skip", "Show", "Off"];
        let total: f32 = labels.iter().map(|l| chip_width(ui, l) + 8.0).sum();
        let tw = (r.width() - total - 28.0).max(80.0);
        text(
            ui.painter(),
            r.min + vec2(20.0, 8.0),
            k.label,
            spec(medium(14.0), pal.text, tw, 1, 20.0),
        );
        text(
            ui.painter(),
            r.min + vec2(20.0, 29.0),
            k.about,
            spec(regular(12.5), pal.sub, tw, 1, 18.0),
        );
        let mut x = r.right() - total + 8.0;
        for (j, l) in labels.iter().enumerate() {
            let m = 2 - j as u8;
            if chip(ui, pos2(x, r.top() + 11.0), l, m == mode, pal).clicked() {
                picked = Some(m);
            }
            x += chip_width(ui, l) + 8.0;
        }
    });
    picked
}
