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
use crate::rows::*;
use crate::store::Settings;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Rect, Sense, Stroke, Ui, UiBuilder};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;
pub use find::Find;

/// The part of Settings with the shortcuts.
pub const SHORTCUTS: usize = 10;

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

/// Two parts of Settings became one, and links to the older one still open it.
fn moved(tab: usize) -> usize {
    match tab {
        7 => 3,
        tab => tab,
    }
}

/// The parts of Settings stand beside the page when there is room. Right after a size click the
/// layout stays as it was (if it still fits), so the buttons don't jump away from the pointer
/// between clicks; `hold` says which one and until when.
fn beside(width: f32, hold: Option<(bool, f64)>, now: f64) -> bool {
    match hold {
        Some((held, until)) if now < until && (!held || width >= 560.0) => held,
        _ => width >= 760.0,
    }
}

/// A row for a choice that is kept as a short word: `options` are (word, what people see).
/// Something unknown shows as the first of them.
fn word_row(
    ui: &mut Ui,
    id: &str,
    label: &str,
    about: &str,
    options: &[(&str, &str)],
    value: &mut String,
    pal: &Pal,
) {
    let labels: Vec<&str> = options.iter().map(|(_, l)| *l).collect();
    let on = options.iter().position(|(word, _)| word == value);
    if let Some(i) = dropdown_row(ui, id, label, about, &labels, on.unwrap_or(0), pal) {
        *value = options[i].0.into();
    }
}

/// An amount chosen from steps that aren't evenly far apart.
struct Amount<'a> {
    id: &'a str,
    label: &'a str,
    about: &'a str,
    steps: &'a [u32],
    /// What the slider says beside it.
    shown: String,
}

/// The step the slider stands on: the last one that isn't more than the value.
fn step_of(steps: &[u32], value: u32) -> usize {
    steps.iter().rposition(|n| *n <= value).unwrap_or(0)
}

fn amount_row(ui: &mut Ui, a: &Amount, value: &mut u32, pal: &Pal) {
    let last = a.steps.len() - 1;
    let mut x = step_of(a.steps, *value) as f32;
    if slider_row(
        ui,
        a.id,
        a.label,
        a.about,
        &mut x,
        0.0,
        last as f32,
        1.0,
        &a.shown,
        pal,
    ) {
        *value = a.steps[(x.round() as usize).min(last)];
    }
}

impl App {
    pub fn settings_view(&mut self, ui: &mut Ui) {
        let view = ui.max_rect();
        let pal = self.pal;
        let wide = beside(view.width(), self.prefs.hold, ui.input(|i| i.time));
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
                        egui::Id::unique(("settings-page", self.window, self.prefs.tab)),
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
        match moved(tab) {
            1 => self.tab_appearance(ui, s),
            2 => self.tab_playback(ui, s, speed),
            3 => self.tab_advanced(ui, s),
            4 => self.tab_profiles(ui),
            5 => self.tab_focus(ui, s),
            6 => self.tab_privacy(ui, s),
            8 => self.tab_sponsor_dearrow(ui, s),
            9 => self.tab_downloads(ui, s),
            SHORTCUTS => self.tab_shortcuts(ui, s),
            _ => self.tab_general(ui, s),
        }
    }

    fn open_settings_tab(&mut self, tab: usize) {
        self.prefs.find.text.clear();
        self.prefs.tab = tab;
        if tab == 4 {
            self.refresh_account_counts();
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
                let open = moved(self.prefs.tab);
                let at = TABS.iter().position(|t| t.id == open).unwrap_or(0);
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
                    let on = tab.id == moved(self.prefs.tab);
                    let (r, _) = ui.allocate_exact_size(vec2(rail.width(), 42.0), Sense::hover());
                    let hit_r = Rect::from_min_size(
                        r.min + vec2(10.0, 1.0),
                        vec2(rail.width() - 20.0, 40.0),
                    );
                    let resp = hit(ui, hit_r, ("stab", tab.id)).named(
                        egui::Role::Tab,
                        Some(on),
                        tab.label,
                    );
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
                        self.open_settings_tab(tab.id);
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
        bar.min.x = find.right() + 8.0;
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
                    + 8.0;
                let (r, _) = ui.allocate_exact_size(vec2(total, 56.0), Sense::hover());
                let mut x = r.left();
                for tab in &TABS {
                    let on = tab.id == moved(self.prefs.tab);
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
                        self.open_settings_tab(tab.id);
                    }
                    x += w + 8.0;
                }
            });
        self.moves.no_swipe_rects.push(out.inner_rect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_of_settings_can_be_reached() {
        for (i, t) in TABS.iter().enumerate() {
            assert!(TABS[..i].iter().all(|o| o.id != t.id && o.label != t.label));
            assert_eq!(moved(t.id), t.id, "{} opens another part", t.label);
        }
        assert!(TABS.iter().any(|t| t.id == moved(7)));
    }

    #[test]
    fn the_layout_waits_while_the_size_is_being_changed() {
        assert!(beside(760.0, None, 5.0) && !beside(759.0, None, 5.0));
        // Just changed: it stays, whichever it was.
        assert!(beside(600.0, Some((true, 9.0)), 5.0));
        assert!(!beside(1200.0, Some((false, 9.0)), 5.0));
        // Unless it doesn't fit any more, or the moment has passed.
        assert!(!beside(500.0, Some((true, 9.0)), 5.0));
        assert!(!beside(600.0, Some((true, 9.0)), 9.0));
    }

    #[test]
    fn sliders_stand_on_the_nearest_lower_step() {
        let steps = [5, 10, 30];
        assert_eq!(step_of(&steps, 10), 1);
        assert_eq!(step_of(&steps, 29), 1, "set by an older version");
        assert_eq!(step_of(&steps, 9000), 2);
        assert_eq!(step_of(&steps, 0), 0);
    }
}
