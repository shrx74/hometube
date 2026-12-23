//! Settings UI with left category rail, elevated cards, native-feeling controls,
//! 16 color themes, isolated Profile Manager, keyboard shortcuts page, and DeArrow diagnostics.

mod advanced;
mod appearance;
mod find;
mod focus;
mod general;
mod playback;
mod privacy;
mod profiles;
mod shortcuts;
mod sponsor;

use crate::app::App;
use crate::motion;
use crate::store::Settings;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Rect, Sense, Stroke, Ui, UiBuilder};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;
pub use find::Find;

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
}
