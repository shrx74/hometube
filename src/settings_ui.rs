//! Settings UI with left category rail, elevated cards, native-feeling controls,
//! 16 color themes, isolated Profile Manager, keyboard shortcuts page, and DeArrow diagnostics.

use crate::api::Fetch;
use crate::app::{note, App, Dialog};
use crate::motion;
use crate::rows::*;
use crate::sponsor::KINDS as MARKS;
use crate::store::Settings;
use crate::theme::{self, *};
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Key, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};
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
        label: "Appearance",
        icon: ICON_PALETTE,
    },
    TabDef {
        id: 2,
        label: "Playback",
        icon: ICON_PLAY_CIRCLE,
    },
    TabDef {
        id: 9,
        label: "Downloads",
        icon: ICON_DOWNLOAD,
    },
    TabDef {
        id: 4,
        label: "Profiles",
        icon: ICON_PERSON,
    },
    TabDef {
        id: 5,
        label: "Focus",
        icon: ICON_VISIBILITY_OFF,
    },
    TabDef {
        id: 6,
        label: "Privacy",
        icon: ICON_LOCK,
    },
    TabDef {
        id: 8,
        label: "SponsorBlock & DeArrow",
        icon: ICON_SHIELD,
    },
    TabDef {
        id: 10,
        label: "Shortcuts",
        icon: ICON_KEYBOARD,
    },
    TabDef {
        id: 3,
        label: "Advanced",
        icon: ICON_SETTINGS,
    },
];

const BROWSERS: [(&str, &str); 8] = [
    ("", "None"),
    ("firefox", "Firefox"),
    ("chrome", "Chrome"),
    ("chromium", "Chromium"),
    ("brave", "Brave"),
    ("edge", "Edge"),
    ("vivaldi", "Vivaldi"),
    ("opera", "Opera"),
];

/// A file to save: dialog title, file name, kind, ending, content and what to say after.
type Save = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Result<String, String>,
    &'static str,
);

/// The search in the settings.
#[derive(Default)]
pub struct Find {
    pub text: String,
    /// Every row there is, learned when something is typed.
    rows: Vec<Found>,
}

/// Other words people use for the same thing.
const ALSO: [(&str, &str); 22] = [
    ("Mode", "dark light night theme colour color"),
    ("Interface size", "zoom scale bigger smaller text dpi"),
    ("Accent color", "colour theme"),
    ("Less motion", "animations reduce effects"),
    ("Language", "captions cc subtitles"),
    ("Turn on by default", "captions cc subtitles"),
    ("Lines", "captions two lines subtitles"),
    ("Text size", "captions font bigger"),
    ("Default quality", "resolution 4k hd 1080p"),
    ("Ask for a password", "lock pin protect encrypt security"),
    ("Password", "lock pin protect encrypt security"),
    ("Lock by itself", "auto idle timeout password"),
    (
        "Show what I watch on Discord",
        "rpc rich presence vesktop vencord status",
    ),
    ("Watching per day", "limit timer screen time wellbeing"),
    ("Shorts per day", "limit timer screen time wellbeing"),
    ("Break reminder", "rest pause wellbeing timer"),
    ("Count what I watch", "statistics tracking usage"),
    ("Proxy", "tor vpn socks"),
    ("Small jump", "seek skip seconds arrow"),
    ("Big jump", "seek skip seconds"),
    ("Volume steps", "sound louder"),
    ("Explore", "sidebar side menu topics hide"),
];

/// How well a row fits what is typed; nothing if it doesn't.
fn fits(row: &Found, tab: &str, words: &[String]) -> Option<u8> {
    let label = row.label.to_lowercase();
    let also = ALSO
        .iter()
        .find(|(l, _)| *l == row.label)
        .map_or("", |(_, w)| *w);
    let rest = format!("{} {} {tab} {also}", row.about, row.card).to_lowercase();
    let mut worst = 0;
    for w in words {
        let here = if label.starts_with(w.as_str()) {
            0
        } else if label.split_whitespace().any(|l| l.starts_with(w.as_str())) {
            1
        } else if label.contains(w.as_str()) {
            2
        } else if rest.split_whitespace().any(|l| l.starts_with(w.as_str())) {
            3
        } else {
            return None;
        };
        worst = worst.max(here);
    }
    Some(worst)
}

impl App {
    pub fn settings_view(&mut self, ui: &mut Ui) {
        let view = ui.max_rect();
        let pal = self.pal;
        // Right after a size click the layout stays as it was (if it still fits),
        // so the buttons don't jump away from the pointer between clicks.
        let now = ui.input(|i| i.time);
        let wide = match self.prefs.hold {
            Some((held, until)) if now < until && (!held || view.width() >= 560.0) => held,
            _ => view.width() >= 760.0,
        };
        self.prefs.wide = wide;

        let body = if wide {
            let rail = Rect::from_min_size(view.min, vec2(236.0, view.height()));
            self.settings_rail(ui, rail);
            ui.painter()
                .vline(rail.right(), view.y_range(), Stroke::new(1.0, pal.line));
            Rect::from_min_max(pos2(rail.right() + 1.0, view.top()), view.max)
        } else {
            let bar = Rect::from_min_size(view.min, vec2(view.width(), 56.0));
            self.settings_top_tabs(ui, bar);
            ui.painter()
                .hline(view.x_range(), bar.bottom(), Stroke::new(1.0, pal.line));
            Rect::from_min_max(pos2(view.left(), bar.bottom() + 1.0), view.max)
        };

        let mut c = ui.new_child(UiBuilder::new().max_rect(body).id_salt("settings-body"));
        c.set_clip_rect(body.intersect(ui.clip_rect()));

        let mut area = egui::ScrollArea::vertical()
            .id_salt(("settings-scroll", self.prefs.tab))
            .auto_shrink(false);
        if self.opts.scroll > 0.0 {
            area = area.vertical_scroll_offset(self.opts.scroll);
        }
        area.show(&mut c, |ui| {
            self.nudge_page(ui, body.height());
            crate::focus::follow(ui);
            if !self.prefs.find.text.trim().is_empty() {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(24, 24))
                    .show(ui, |ui| {
                        ui.set_width((body.width() - 48.0).clamp(260.0, 960.0));
                        self.settings_results(ui);
                    });
                return;
            }
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(24, 24))
                .show(ui, |ui| {
                    let t = motion::appear(
                        ui.ctx(),
                        egui::Id::unique(("settings-page", self.prefs.tab)),
                        0.18,
                    );
                    ui.set_opacity(t);
                    let avail = (body.width() - 48.0).max(260.0);
                    let content_w = avail.min(960.0);
                    ui.set_width(content_w);

                    let before = self.store.data.settings.clone();
                    let mut s = before.clone();
                    let mut speed_pick = None;

                    self.settings_page(ui, self.prefs.tab, &mut s, &mut speed_pick);

                    if s != before {
                        let theme_changed = s.theme != before.theme
                            || s.accent != before.accent
                            || s.dark != before.dark;
                        self.store.data.settings = s.clone();
                        self.store.touch();
                        if theme_changed {
                            self.set_theme(ui.ctx(), s.resolved_theme_id(), s.accent, false);
                        }
                        self.settings_changed(ui.ctx(), &before);
                    }
                    if let Some(v) = speed_pick {
                        self.set_speed(v);
                    }
                    ui.add_space(40.0);
                });
        });
    }

    fn settings_page(
        &mut self,
        ui: &mut Ui,
        tab: usize,
        s: &mut Settings,
        speed: &mut Option<f32>,
    ) {
        match tab {
            1 => self.tab_appearance(ui, s),
            2 => self.tab_playback(ui, s, speed),
            3 | 7 => self.tab_advanced(ui, s),
            4 => self.tab_profiles(ui),
            5 => self.tab_focus(ui, s),
            6 => self.tab_privacy(ui, s),
            8 => self.tab_sponsor_dearrow(ui, s),
            9 => self.tab_downloads(ui, s),
            10 => self.tab_shortcuts(ui, s),
            _ => self.tab_general(ui, s),
        }
    }

    /// Draws every page once, unseen and untouchable, to learn what is on it.
    fn learn_settings(&mut self, ui: &mut Ui) {
        let mut s = self.store.data.settings.clone();
        // Rows that only show once something is on can be found too.
        (s.sponsor_block, s.dearrow, s.break_on, s.discord) = (true, true, true, true);
        let mut all = Vec::new();
        for tab in &TABS {
            let room = Rect::from_min_size(ui.max_rect().min, vec2(700.0, 4000.0));
            let mut c = ui.new_child(
                UiBuilder::new()
                    .max_rect(room)
                    .id_salt(("learn", tab.id))
                    .invisible(),
            );
            let mut trial = s.clone();
            all.extend(learn(tab.id, || {
                self.settings_page(&mut c, tab.id, &mut trial, &mut None)
            }));
        }
        self.prefs.find.rows = all;
    }

    fn settings_search(&mut self, ui: &mut Ui, r: Rect) {
        let pal = self.pal;
        let mut typed = std::mem::take(&mut self.prefs.find.text);
        let was_empty = typed.trim().is_empty();
        let mut field = r;
        let resp = field_at(
            ui,
            field,
            "find-setting",
            "Search settings",
            &mut typed,
            &pal,
        );
        field.min.x = field.max.x - 34.0;
        if typed.is_empty() {
            icon(ui.painter(), field.center(), ICON_SEARCH, 18.0, pal.sub);
        } else {
            let b = hit(ui, field, "find-clear");
            let t = motion::hover(ui, b.id, b.hovered());
            icon(
                ui.painter(),
                field.center(),
                ICON_CLOSE,
                18.0,
                mix(pal.sub, pal.text, t),
            );
            if b.clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape))) {
                typed.clear();
            }
        }
        if was_empty && !typed.trim().is_empty() {
            self.learn_settings(ui);
        }
        self.prefs.find.text = typed;
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Some(f) = self.settings_found().into_iter().next() {
                self.open_setting(ui, &f);
            }
        }
    }

    fn settings_found(&self) -> Vec<Found> {
        let words: Vec<String> = self
            .prefs
            .find
            .text
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<(u8, &Found)> = self
            .prefs
            .find
            .rows
            .iter()
            .filter_map(|f| {
                let tab = TABS.iter().find(|t| t.id == f.tab).map_or("", |t| t.label);
                fits(f, tab, &words).map(|n| (n, f))
            })
            .collect();
        out.sort_by_key(|(n, _)| *n);
        let mut found: Vec<Found> = Vec::new();
        for (_, f) in out {
            if !found.iter().any(|x| x.tab == f.tab && x.label == f.label) {
                found.push(f.clone());
            }
        }
        found.truncate(30);
        found
    }

    fn open_setting(&mut self, ui: &Ui, f: &Found) {
        self.prefs.find.text.clear();
        self.prefs.tab = f.tab;
        if f.tab == 4 {
            self.refresh_account_counts();
        }
        show_row(&f.label);
        ui.ctx().request_repaint();
    }

    fn settings_results(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let found = self.settings_found();
        let mut open = None;
        let title = if found.is_empty() {
            "Nothing found"
        } else {
            "Results"
        };
        panel_card(ui, &pal, title, "find-results", |ui| {
            if found.is_empty() {
                note(
                    ui,
                    "Try another word, such as \"subtitles\", \"password\" or \"theme\".",
                    &pal,
                );
            }
            for (i, f) in found.iter().enumerate() {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
                let resp = hit(ui, r, ("found", f.tab, &f.label));
                let t = motion::hover(ui, resp.id, resp.hovered());
                ui.painter().rect_filled(
                    r.expand2(vec2(12.0, 0.0)),
                    round(10.0),
                    mix(pal.card, pal.fill_hover, 0.6 * t),
                );
                let tab = TABS.iter().find(|x| x.id == f.tab);
                if let Some(tab) = tab {
                    icon(
                        ui.painter(),
                        pos2(r.left() + 12.0, r.center().y),
                        tab.icon.outlined(),
                        20.0,
                        pal.sub,
                    );
                }
                let w = r.width() - 80.0;
                text(
                    ui.painter(),
                    pos2(r.left() + 38.0, r.top() + 8.0),
                    &f.label,
                    spec(medium(14.5), pal.text, w, 1, 20.0),
                );
                let place = match tab.map_or("", |t| t.label) {
                    t if t == f.card => t.to_string(),
                    t => format!("{t} › {}", f.card),
                };
                text(
                    ui.painter(),
                    pos2(r.left() + 38.0, r.top() + 29.0),
                    &place,
                    spec(regular(12.5), pal.sub, w, 1, 17.0),
                );
                icon(
                    ui.painter(),
                    pos2(r.right() - 14.0 + 3.0 * t, r.center().y),
                    ICON_CHEVRON_RIGHT,
                    20.0,
                    pal.sub.gamma_multiply(if i == 0 { 1.0 } else { t }),
                );
                if resp.clicked() {
                    open = Some(f.clone());
                }
            }
        });
        if let Some(f) = open {
            self.open_setting(ui, &f);
        }
    }

    fn settings_rail(&mut self, ui: &mut Ui, rail: Rect) {
        let pal = self.pal;
        ui.painter().rect_filled(rail, 0, pal.bg);
        let mut c = ui.new_child(UiBuilder::new().max_rect(rail).id_salt("settings-rail"));
        c.set_clip_rect(rail.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt("settings-rail-scroll")
            .auto_shrink(false)
            .show(&mut c, |ui| {
                crate::focus::follow(ui);
                ui.add_space(18.0);
                let (hr, _) = ui.allocate_exact_size(vec2(rail.width(), 40.0), Sense::hover());
                text(
                    ui.painter(),
                    pos2(hr.left() + 22.0, hr.center().y - 13.0),
                    "Settings",
                    spec(bold(22.0), pal.text, rail.width() - 32.0, 1, 26.0),
                );
                let (sr, _) = ui.allocate_exact_size(vec2(rail.width(), 52.0), Sense::hover());
                self.settings_search(
                    ui,
                    Rect::from_min_size(sr.min + vec2(12.0, 6.0), vec2(rail.width() - 24.0, 36.0)),
                );
                let at = TABS
                    .iter()
                    .position(|t| t.id == self.prefs.tab || (self.prefs.tab == 7 && t.id == 3))
                    .unwrap_or(0);
                let y = motion::glide(ui.ctx(), ui.scope_id().with("rail"), at as f32);
                let top = ui.cursor().min;
                let step = 42.0 + ui.spacing().item_spacing.y;
                ui.painter().rect_filled(
                    Rect::from_min_size(
                        top + vec2(10.0, 1.0 + y * step),
                        vec2(rail.width() - 20.0, 40.0),
                    ),
                    round(10.0),
                    pal.fill,
                );
                for tab in &TABS {
                    let on = self.prefs.tab == tab.id || (self.prefs.tab == 7 && tab.id == 3);
                    let (r, _) = ui.allocate_exact_size(vec2(rail.width(), 42.0), Sense::hover());
                    let hit_r = Rect::from_min_size(
                        r.min + vec2(10.0, 1.0),
                        vec2(rail.width() - 20.0, 40.0),
                    );
                    let resp = hit(ui, hit_r, ("stab", tab.id));
                    let t = motion::hover(ui, resp.id, resp.hovered() && !on);
                    if t > 0.0 {
                        ui.painter().rect_filled(
                            hit_r,
                            round(10.0),
                            pal.fill_hover.gamma_multiply(t * 0.7),
                        );
                    }
                    icon(
                        ui.painter(),
                        pos2(hit_r.left() + 18.0, hit_r.center().y),
                        if on { tab.icon } else { tab.icon.outlined() },
                        20.0,
                        if on { pal.text } else { pal.sub },
                    );
                    text(
                        ui.painter(),
                        pos2(hit_r.left() + 40.0, hit_r.center().y - 10.0),
                        tab.label,
                        spec(
                            if on { medium(14.0) } else { regular(14.0) },
                            if on { pal.text } else { pal.sub },
                            hit_r.width() - 46.0,
                            1,
                            20.0,
                        ),
                    );
                    if resp.clicked() {
                        self.prefs.find.text.clear();
                        self.prefs.tab = tab.id;
                        if tab.id == 4 {
                            self.refresh_account_counts();
                        }
                    }
                }
                ui.add_space(24.0);
            });
    }

    fn settings_top_tabs(&mut self, ui: &mut Ui, bar: Rect) {
        let pal = self.pal;
        let find = Rect::from_min_size(bar.min + vec2(16.0, 10.0), vec2(168.0, 36.0));
        self.settings_search(ui, find);
        let mut bar = bar;
        bar.min.x = find.right();
        let mut c = ui.new_child(UiBuilder::new().max_rect(bar).id_salt("settings-top-tabs"));
        c.set_clip_rect(bar.intersect(ui.clip_rect()));
        let out = egui::ScrollArea::horizontal()
            .id_salt("settings-top-scroll")
            .auto_shrink(false)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(&mut c, |ui| {
                crate::focus::follow_sideways(ui);
                let total: f32 = TABS
                    .iter()
                    .map(|t| pill_width(ui, true, t.label) + 8.0)
                    .sum::<f32>()
                    + 24.0;
                let (r, _) = ui.allocate_exact_size(vec2(total, 56.0), Sense::hover());
                let mut x = r.left() + 16.0;
                for tab in &TABS {
                    let on = self.prefs.tab == tab.id || (self.prefs.tab == 7 && tab.id == 3);
                    let w = pill_width(ui, true, tab.label);
                    // Bring the chosen one into view, once per change.
                    let seen = ui.scope_id().with("tab-seen");
                    if on && ui.data(|d| d.get_temp::<usize>(seen)) != Some(tab.id) {
                        ui.data_mut(|d| d.insert_temp(seen, tab.id));
                        let r = Rect::from_min_size(pos2(x, r.top()), vec2(w, 56.0));
                        ui.scroll_to_rect(r, Some(egui::Align::Center));
                    }
                    if pill_shaped(
                        ui,
                        pos2(x, r.top() + 10.0),
                        Some(if on { tab.icon } else { tab.icon.outlined() }),
                        tab.label,
                        if on { Tone::Strong } else { Tone::Soft },
                        &pal,
                        round(8.0),
                    )
                    .clicked()
                    {
                        self.prefs.find.text.clear();
                        self.prefs.tab = tab.id;
                        if tab.id == 4 {
                            self.refresh_account_counts();
                        }
                    }
                    x += w + 8.0;
                }
            });
        self.moves.no_swipe_rects.push(out.inner_rect);
    }

    // ------------------------------------------------------------ tab 0: General

    fn tab_general(&mut self, ui: &mut Ui, s: &mut Settings) {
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

    fn discord_card(&mut self, ui: &mut Ui, s: &mut Settings) {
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

    // ------------------------------------------------------------ tab 1: Appearance

    fn tab_appearance(&mut self, ui: &mut Ui, s: &mut Settings) {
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

    // ------------------------------------------------------------ tab 2: Playback

    fn tab_playback(&mut self, ui: &mut Ui, s: &mut Settings, speed_pick: &mut Option<f32>) {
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

    // ------------------------------------------------------------ tab 4: Profiles

    fn tab_profiles(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        if self.faces.counts.is_empty() {
            self.refresh_account_counts();
        }
        panel_card(ui, &pal, "Profiles", "tab-accounts", |ui| {
            let avail = ui.available_width();
            if action_row(
                ui,
                "Separate people or moods",
                "Each profile has its own subscriptions, history, playlists and settings",
                &[(
                    Some(ICON_PERSON_ADD.outlined()),
                    "New profile",
                    Tone::Strong,
                )],
                &pal,
            )[0]
            .clicked()
            {
                self.ask.text.clear();
                self.ask.bio.clear();
                self.ask.tint = self.store.accounts.len() % crate::profile::TINTS.len();
                self.ask.dialog = Some(Dialog::NewAccount);
            }
            ui.add_space(8.0);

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
                    .faces
                    .counts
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
                ui.painter()
                    .rect(r, round(12.0), pal.bg, border, egui::StrokeKind::Inside);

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
                    let badge = Rect::from_min_size(
                        pos2(tx + name_w + 10.0, r.top() + 15.0),
                        vec2(54.0, 20.0),
                    );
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
                    "Edit",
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
                if b_pic.clicked() && self.faces.choosing.is_none() {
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
                self.ask.text = acct.name;
                self.ask.bio = acct.bio;
                self.ask.tint = acct.tint;
                self.ask.dialog = Some(Dialog::EditAccount(acct.id));
            }
            if let Some(id) = do_pic {
                let dir = self.store.account_dir_for(&id);
                self.faces.choosing_for = Some(id);
                self.faces.choosing =
                    Some(Fetch::run(ui.ctx(), move || crate::profile::choose(&dir)));
            }
            if let Some(id) = do_clear_pic {
                let dir = self.store.account_dir_for(&id);
                crate::profile::clear(&dir);
                if id == self.store.active_account_id {
                    self.faces.own = None;
                }
                self.faces.others.remove(&id);
            }
            if let Some(id) = do_delete {
                self.ask.dialog = Some(Dialog::DeleteAccount(id));
            }
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "Channel groups", "tab-sub-groups", |ui| {
            if action_row(
                ui,
                "Sort your subscriptions",
                "Groups show as filters on the Subscriptions page",
                &[(Some(ICON_ADD), "New group", Tone::Soft)],
                &pal,
            )[0]
            .clicked()
            {
                self.ask.text.clear();
                self.ask.dialog = Some(Dialog::NewProfile);
            }
            let profiles = self.store.data.profiles.clone();
            for p in &profiles {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
                let [a, g, bl] = crate::profile::TINTS[p.color_idx % crate::profile::TINTS.len()];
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
                    &format!(
                        "{} · {}",
                        p.name,
                        crate::util::count(p.channels.len(), "channel")
                    ),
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
                    self.ask.text = p.name.clone();
                    self.ask.dialog = Some(Dialog::RenameProfile(p.id.clone()));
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
                    self.ask.dialog = Some(Dialog::DeleteGroup(p.id.clone()));
                }
            }
        });
    }

    // ------------------------------------------------------------ tab 5: Focus

    fn tab_focus(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Hide", "tab-df", |ui| {
            toggle_grid(
                ui,
                &pal,
                &mut [
                    ("Related videos", "", &mut s.hide_related),
                    ("Comments", "", &mut s.hide_comments),
                    ("Live chat", "", &mut s.hide_chat),
                    ("View counts", "", &mut s.hide_views),
                    ("Like counts", "", &mut s.hide_likes),
                    ("Subscriber counts", "", &mut s.hide_subs),
                ],
            );
        });

        ui.add_space(16.0);
        self.limits_cards(ui, s);

        ui.add_space(16.0);
        panel_card(ui, &pal, "Filters", "tab-filters", |ui| {
            let mut words = std::mem::take(&mut self.prefs.keyword);
            let r = field_row(
                ui,
                "Blocked words",
                "Videos with these in the title are hidden. Enter adds one.",
                "Add a word",
                &mut words,
                &pal,
            );
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if enter && !words.trim().is_empty() {
                let kw = words.trim().to_string();
                if self.store.add_blocked_keyword(&kw) {
                    self.toast(&format!("Hiding titles with \"{kw}\""));
                }
                words.clear();
                // Ready for the next word.
                r.request_focus();
            }
            self.prefs.keyword = words;
            let kws = self.store.data.blocked_keywords.clone();
            if !kws.is_empty() {
                ui.add_space(6.0);
                if let Some(i) = tags(ui, &kws, "Allow again", &pal) {
                    self.store.remove_blocked_keyword(&kws[i]);
                }
            }
            let blocked_chs = self.store.data.blocked_channels.clone();
            if !blocked_chs.is_empty() {
                ui.add_space(8.0);
                sub_heading(ui, "Hidden channels", &pal);
                for ch in &blocked_chs {
                    if action_row(ui, &ch.name, "", &[(None, "Unhide", Tone::Soft)], &pal)[0]
                        .clicked()
                    {
                        self.store.unblock_channel(&ch.id);
                    }
                }
            }
        });
    }

    // ------------------------------------------------------------ tab 6: Privacy

    fn tab_privacy(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Privacy", "tab-privacy", |ui| {
            toggle_row(
                ui,
                "Stream through your server",
                "Videos come from your server. If it can't give one, you are asked before YouTube is",
                &mut s.through_server,
                &pal,
            );
            toggle_row(
                ui,
                "Never contact YouTube directly",
                "Only what your server can give, without asking. Downloads still come from YouTube",
                &mut s.strict_server_only,
                &pal,
            );
            toggle_row(
                ui,
                "Save watch and search history",
                "",
                &mut s.keep_history,
                &pal,
            );
            toggle_row(
                ui,
                "Search suggestions",
                "Show suggestions while typing",
                &mut s.search_suggestions,
                &pal,
            );
        });

        ui.add_space(16.0);
        self.password_card(ui, s);

        ui.add_space(16.0);
        panel_card(ui, &pal, "Your data", "tab-data", |ui| {
            let busy = self.import_job.is_some();
            let subs = self.store.data.subs.len();
            let lists = self.store.data.lists.len();
            let mut job: Option<Save> = None;

            let b = action_row(
                ui,
                "Subscriptions",
                &if busy {
                    "Working…".to_string()
                } else {
                    crate::util::count(subs, "channel")
                },
                &[
                    (Some(ICON_UPLOAD_FILE.outlined()), "Import", Tone::Soft),
                    (Some(ICON_DOWNLOAD), "Export", Tone::Soft),
                ],
                &pal,
            );
            if b[0].clicked() && !busy {
                self.import_job = Some(Fetch::run(ui.ctx(), crate::import::pick_import_subs));
            }
            dropdown(&b[1], 260.0, &pal, |ui| {
                if menu_item(ui, None, "For other apps (OPML)", &pal) {
                    job = Some((
                        "Export subscriptions (OPML)",
                        "hometube-subscriptions.opml",
                        "OPML",
                        "opml",
                        Ok(crate::import::export_opml(&self.store.data.subs)),
                        "Subscriptions exported as OPML",
                    ));
                }
                if menu_item(ui, None, "For HomeTube (JSON)", &pal) {
                    job = Some((
                        "Export subscriptions (JSON)",
                        "hometube-subscriptions.json",
                        "JSON",
                        "json",
                        crate::import::export_subs_json(&self.store.data.subs),
                        "Subscriptions exported as JSON",
                    ));
                }
            });
            if action_row(
                ui,
                "Playlists",
                &crate::util::count(lists, "playlist"),
                &[(Some(ICON_DOWNLOAD), "Export", Tone::Soft)],
                &pal,
            )[0]
            .clicked()
            {
                job = Some((
                    "Export playlists (JSON)",
                    "hometube-playlists.json",
                    "JSON",
                    "json",
                    crate::import::export_playlists_json(&self.store.data.lists),
                    "Playlists exported",
                ));
            }
            let b = action_row(
                ui,
                "Backup",
                "Everything in this profile, in one file",
                &[
                    (Some(ICON_RESTORE), "Restore", Tone::Soft),
                    (Some(ICON_SAVE.outlined()), "Back up", Tone::Soft),
                ],
                &pal,
            );
            if b[0].clicked() && !busy {
                let key = self.store.key();
                self.import_job = Some(Fetch::run(ui.ctx(), move || {
                    crate::import::pick_restore_backup(key)
                }));
            }
            if b[1].clicked() {
                job = Some((
                    "Backup HomeTube profile",
                    "hometube-backup.json",
                    "JSON",
                    "json",
                    crate::import::export_backup_json(&self.store.data),
                    "Profile backup saved",
                ));
            }
            if action_row(
                ui,
                "Watch and search history",
                "Kept only on this computer",
                &[(Some(ICON_DELETE.outlined()), "Clear", Tone::Danger)],
                &pal,
            )[0]
            .clicked()
            {
                self.ask.dialog = Some(Dialog::ClearHistory);
            }

            if let Some((title, file, kind, ext, content, done)) = job.filter(|_| !busy) {
                match content {
                    Ok(content) => {
                        self.import_job = Some(Fetch::run(ui.ctx(), move || {
                            crate::import::pick_save_text(title, file, kind, ext, content, done)
                        }));
                    }
                    Err(e) => self.toast(&e),
                }
            }
        });
    }

    // ------------------------------------------------------------ tab 8: SponsorBlock & DeArrow

    fn tab_sponsor_dearrow(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "DeArrow", "tab-dearrow", |ui| {
            toggle_row(
                ui,
                "Use DeArrow",
                "Cleaner titles and thumbnails",
                &mut s.dearrow,
                &pal,
            );
            if s.dearrow {
                toggle_grid(
                    ui,
                    &pal,
                    &mut [
                        ("Clean titles", "", &mut s.dearrow_titles),
                        ("Title Case", "", &mut s.dearrow_title_case),
                        (
                            "Clean thumbnails",
                            "Sends video IDs to the thumbnail service",
                            &mut s.dearrow_thumbs,
                        ),
                    ],
                );
            }
            if s.dearrow {
                let (checked, improved) = self.dearrow.stats();
                let status = self.prefs.dearrow_said.clone().unwrap_or_else(|| {
                    format!("{checked} titles checked, {improved} improved since the start")
                });
                let testing = self.prefs.dearrow_test.is_some();
                let b = action_row(
                    ui,
                    "Connection",
                    &status,
                    &[
                        (Some(ICON_REFRESH), "Clear cache", Tone::Soft),
                        (
                            Some(ICON_CHECK_CIRCLE.outlined()),
                            if testing { "Testing…" } else { "Test" },
                            Tone::Soft,
                        ),
                    ],
                    &pal,
                );
                if b[0].clicked() {
                    self.dearrow.clear();
                    self.prefs.dearrow_said = None;
                    self.toast("DeArrow cache cleared");
                }
                if b[1].clicked() && !testing {
                    let api = self.api.clone();
                    let srv = s.dearrow_server.clone();
                    self.prefs.dearrow_test = Some(Fetch::run(ui.ctx(), move || {
                        crate::dearrow::test_connection(&api, &srv)
                    }));
                }
            }
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "SponsorBlock", "tab-sb", |ui| {
            toggle_row(ui, "Skip marked segments", "", &mut s.sponsor_block, &pal);
            if s.sponsor_block {
                toggle_row(
                    ui,
                    "Quiet skips",
                    "Skip without showing a message",
                    &mut s.sponsor_quiet,
                    &pal,
                );
                ui.add_space(4.0);
                for (i, mark) in MARKS.iter().enumerate() {
                    if let Some(m) = kind_row(ui, i, s.sponsor_mode(i), &pal) {
                        s.sponsor.insert(mark.key.into(), m);
                    }
                }
                let allow = self.store.data.sponsor_allowlist.clone();
                if !allow.is_empty() {
                    ui.add_space(12.0);
                    sub_heading(ui, "Channels you never skip on", &pal);
                    for ch in &allow {
                        if action_row(ui, &ch.name, "", &[(None, "Remove", Tone::Soft)], &pal)[0]
                            .clicked()
                        {
                            self.store.toggle_sponsor_allow(&ch.id, &ch.name);
                        }
                    }
                }
                ui.add_space(8.0);
                note(
                    ui,
                    "Powered by the SponsorBlock community (sponsor.ajay.app), CC BY-NC-SA 4.0.",
                    &pal,
                );
            }
        });
    }

    // ------------------------------------------------------------ tab 10: Shortcuts

    fn tab_shortcuts(&mut self, ui: &mut Ui, s: &mut Settings) {
        use crate::keys::{self, Do};
        let pal = self.pal;
        panel_card(ui, &pal, "Steps", "sc-steps", |ui| {
            let mut pick =
                |label: &str, about: &str, unit: &str, steps: &[u32], value: &mut u32| {
                    let at = steps.iter().rposition(|n| n <= value).unwrap_or(0);
                    let mut x = at as f32;
                    let last = (steps.len() - 1) as f32;
                    let shown = format!("{value}{unit}");
                    if slider_row(
                        ui, label, label, about, &mut x, 0.0, last, 1.0, &shown, &pal,
                    ) {
                        *value = steps[(x.round() as usize).min(steps.len() - 1)];
                    }
                };
            const JUMPS: [u32; 14] = [1, 2, 3, 5, 7, 10, 15, 20, 25, 30, 45, 60, 90, 120];
            pick(
                "Small jump",
                "How far the arrow keys go",
                " s",
                &JUMPS,
                &mut s.seek_small,
            );
            pick(
                "Big jump",
                "How far J, L and media keys go",
                " s",
                &JUMPS,
                &mut s.seek_big,
            );
            pick(
                "Volume steps",
                "",
                "%",
                &[1, 2, 5, 10, 15, 20, 25],
                &mut s.volume_step,
            );
        });
        ui.add_space(16.0);
        let mut touched = false;
        for (g, group) in keys::GROUPS.into_iter().enumerate() {
            panel_card(ui, &pal, group, group, |ui| {
                if g == 0 {
                    note(
                        ui,
                        "Click a key to change it. Right-click takes it away.",
                        &pal,
                    );
                    ui.add_space(6.0);
                }
                for d in keys::ALL.iter().filter(|d| d.group == group) {
                    let label = match d.does {
                        Do::BackSmall => format!("Back {} s", s.seek_small),
                        Do::ForwardSmall => format!("Forward {} s", s.seek_small),
                        Do::BackBig => format!("Back {} s", s.seek_big),
                        Do::ForwardBig => format!("Forward {} s", s.seek_big),
                        Do::Lock if !self.store.has_password() => {
                            "Lock HomeTube (needs a password)".into()
                        }
                        _ => d.label.to_string(),
                    };
                    // Both jumps may be the same length; the rows still need names of their own.
                    let press = ui
                        .push_id(d.id, |ui| {
                            let waiting = self
                                .prefs
                                .recording
                                .as_ref()
                                .filter(|(id, _)| *id == d.id)
                                .map(|(_, old)| old.as_deref());
                            let changed = s.keys.contains_key(d.id);
                            keys_row(ui, &label, &keys::of(&s.keys, d), waiting, changed, &pal)
                        })
                        .inner;
                    match press {
                        Some(KeyPress::Change(old)) => {
                            self.prefs.recording = Some((d.id, Some(old)))
                        }
                        Some(KeyPress::Add) => self.prefs.recording = Some((d.id, None)),
                        Some(KeyPress::Remove(k)) => keys::take_away(&mut s.keys, d.id, &k),
                        Some(KeyPress::Reset) => {
                            // Another thing may have been given these keys meanwhile.
                            s.keys.insert(d.id.into(), Vec::new());
                            for k in d.usual {
                                keys::assign(&mut s.keys, d.id, None, k);
                            }
                        }
                        None => continue,
                    }
                    touched = true;
                }
            });
            ui.add_space(16.0);
        }
        // A click anywhere else means "never mind".
        if !touched && ui.is_visible() && ui.input(|i| i.pointer.any_click()) {
            self.prefs.recording = None;
        }
        panel_card(ui, &pal, "Always the same", "sc-fixed", |ui| {
            shortcut_row(ui, "Close a menu, leave full screen", &[&["Esc"]], &pal);
            shortcut_row(ui, "Jump to 0% to 90%", &[&["0"], &["9"]], &pal);
            shortcut_row(ui, "Scroll the page", &[&["PageUp"], &["PageDown"]], &pal);
            shortcut_row(
                ui,
                "Interface size",
                &[&["Ctrl", "+"], &["Ctrl", "−"], &["Ctrl", "0"]],
                &pal,
            );
            if !s.keys.is_empty()
                && action_row(
                    ui,
                    "Usual shortcuts",
                    "Brings back every key you changed",
                    &[(Some(ICON_RESTART_ALT), "Reset all", Tone::Soft)],
                    &pal,
                )[0]
                .clicked()
            {
                s.keys.clear();
            }
        });
    }

    // ------------------------------------------------------------ tab 3: Advanced

    fn tab_advanced(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;

        panel_card(ui, &pal, "Servers", "tab-adv-server", |ui| {
            if action_row(
                ui,
                "Video server",
                &s.server,
                &[(Some(ICON_DNS.outlined()), "Manage", Tone::Soft)],
                &pal,
            )[0]
            .clicked()
            {
                self.acts.push(Act::Go(Route::Server));
            }
            toggle_row(
                ui,
                "Faster subscriptions",
                "Reads each channel's feed instead of asking the server for everything",
                &mut s.rss_feeds,
                &pal,
            );

            let mut bad = false;
            let mut server =
                |ui: &mut Ui, label: &str, usual: &str, input: &mut String, saved: &mut String| {
                    if !saved_field_row(ui, label, "", usual, input, saved, &pal) {
                        return;
                    }
                    let typed = input.trim().trim_end_matches('/').to_string();
                    // Emptied means back to the usual one.
                    let next = if typed.is_empty() {
                        usual.to_string()
                    } else {
                        typed
                    };
                    if next.starts_with("https://") || next.starts_with("http://") {
                        *input = next.clone();
                        *saved = next;
                    } else {
                        bad = true;
                    }
                };
            server(
                ui,
                "SponsorBlock server",
                crate::sponsor::SERVER,
                &mut self.prefs.sponsor_server,
                &mut s.sponsor_server,
            );
            server(
                ui,
                "DeArrow server",
                "https://sponsor.ajay.app",
                &mut self.prefs.dearrow_server,
                &mut s.dearrow_server,
            );
            if bad {
                self.toast("A server address starts with https:// or http://");
            }

            let mut typed = std::mem::take(&mut self.prefs.proxy);
            let save = saved_field_row(
                ui,
                "Proxy",
                "HTTP, SOCKS5 or Tor, like socks5h://127.0.0.1:9050",
                "None",
                &mut typed,
                &s.proxy,
                &pal,
            );
            self.prefs.proxy = typed;
            if save {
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
            note(
                ui,
                "The proxy covers this app. A server on this computer doesn't use it: that asks YouTube from your own address.",
                &pal,
            );
        });

        ui.add_space(16.0);
        panel_card(ui, &pal, "External player", "tab-adv-ext", |ui| {
            let known = ["mpv", "vlc"];
            let on = known.iter().position(|p| *p == s.ext_player).unwrap_or(2);
            if let Some(i) = segmented_row(
                ui,
                "ext-player",
                "Open videos in",
                "From a video's menu",
                &["mpv", "VLC", "Other"],
                on,
                &pal,
            ) {
                s.ext_player = known.get(i).copied().unwrap_or("").into();
                self.prefs.player = s.ext_player.clone();
            }
            if on == 2 {
                field_row(
                    ui,
                    "Command",
                    "Its name, or the full path to it",
                    "celluloid",
                    &mut self.prefs.player,
                    &pal,
                );
                // Typing "mpv" is not finished typing "mpvnet": only leave this choice by a press.
                let typed = self.prefs.player.trim();
                if !known.contains(&typed) {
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

        ui.add_space(16.0);
        panel_card(ui, &pal, "Tools & screenshots", "tab-adv-tools", |ui| {
            let blabels: Vec<&str> = BROWSERS.iter().map(|(_, l)| *l).collect();
            let bon = BROWSERS
                .iter()
                .position(|(k, _)| *k == s.dl_browser)
                .unwrap_or(0);
            if let Some(i) = dropdown_row(
                ui,
                "dl-browser",
                "Browser sign-in",
                "For downloads that need an account",
                &blabels,
                bon,
                &pal,
            ) {
                s.dl_browser = BROWSERS[i].0.into();
            }

            toggle_row(
                ui,
                "Check for yt-dlp updates automatically",
                "Checks GitHub once a week",
                &mut s.auto_update_tools,
                &pal,
            );

            let usual = crate::store::default_screenshot_dir(self.store.dir());
            field_row(
                ui,
                "Screenshots folder",
                "Empty is the usual one",
                &usual.to_string_lossy(),
                &mut self.prefs.screenshot_dir,
                &pal,
            );
            s.screenshot_dir = self.prefs.screenshot_dir.clone();
            toggle_row(
                ui,
                "Copy screenshot path",
                "So it can be pasted elsewhere",
                &mut s.screenshot_copy,
                &pal,
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_found_by_other_words_too() {
        let row = |label: &str, about: &str| Found {
            tab: 6,
            card: "Password".into(),
            label: label.into(),
            about: about.into(),
        };
        let words = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        let lock = row("Ask for a password", "Before HomeTube opens");
        assert_eq!(fits(&lock, "Privacy", &words("ask")), Some(0));
        assert_eq!(fits(&lock, "Privacy", &words("pass")), Some(1));
        assert_eq!(fits(&lock, "Privacy", &words("encrypt")), Some(3));
        assert_eq!(fits(&lock, "Privacy", &words("password privacy")), Some(3));
        assert_eq!(fits(&lock, "Privacy", &words("password volume")), None);
    }
}
