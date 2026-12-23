//! The menu on the left, wide, narrow or as a drawer.

use super::{cx, App};
use crate::motion;
use crate::store::Sub;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Id, Order, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

/// Entries of the side menu that can be left out: name in the settings file, and label.
pub const GUIDE: [(&str, &str); 9] = [
    ("shorts", "Shorts"),
    ("subscriptions", "Subscriptions"),
    ("history", "History"),
    ("playlists", "Playlists"),
    ("later", "Watch later"),
    ("liked", "Liked videos"),
    ("downloads", "Downloads"),
    ("stats", "Stats"),
    ("server", "Video server"),
];

impl App {
    /// 240 open, 72 narrow, 0 on the watch page, as on the web.
    pub(super) fn guide_width(&self, window: f32) -> f32 {
        if matches!(self.route(), Route::Watch(_)) || window < 700.0 {
            0.0
        } else if self.store.data.settings.guide_open && window >= 1000.0 {
            240.0
        } else {
            72.0
        }
    }

    /// Whether an entry of the side menu is shown; see `GUIDE`.
    fn in_guide(&self, id: &str) -> bool {
        !self.store.data.settings.guide_hide.iter().any(|h| h == id)
    }

    pub(super) fn mini_guide(&mut self, ui: &mut Ui, area: Rect) {
        let pal = self.pal;
        ui.painter().rect_filled(area, 0, pal.bg);
        let route = self.route();
        let no_shorts = self.no_shorts();
        for (i, (full, line, label, to)) in [
            (ICON_HOME, ICON_HOME.outlined(), "Home", Route::Home),
            (ICON_BOLT, ICON_BOLT.outlined(), "Shorts", Route::Shorts),
            (
                ICON_SUBSCRIPTIONS,
                ICON_SUBSCRIPTIONS.outlined(),
                "Subscriptions",
                Route::Subscriptions,
            ),
            (
                ICON_ACCOUNT_CIRCLE,
                ICON_ACCOUNT_CIRCLE.outlined(),
                "You",
                Route::You,
            ),
            (
                ICON_DOWNLOAD,
                ICON_DOWNLOAD.outlined(),
                "Downloads",
                Route::Downloads,
            ),
            (
                ICON_BAR_CHART,
                ICON_BAR_CHART.outlined(),
                "Stats",
                Route::Stats,
            ),
        ]
        .into_iter()
        .filter(|row| match row.3 {
            Route::Shorts => !no_shorts && self.in_guide("shorts"),
            Route::Subscriptions => self.in_guide("subscriptions"),
            Route::Downloads => self.in_guide("downloads"),
            Route::Stats => self.in_guide("stats"),
            _ => true,
        })
        .collect::<Vec<_>>()
        .into_iter()
        .enumerate()
        {
            let r = Rect::from_min_size(
                area.min + vec2(4.0, 4.0 + 74.0 * i as f32),
                vec2(64.0, 74.0),
            );
            let resp = hit(ui, r, ("mini", i));
            let on = route == to;
            let t = motion::hover(ui, resp.id, resp.hovered());
            let lit = motion::hover(ui, resp.id.with("on"), on);
            ui.painter().rect_filled(
                r,
                round(10.0),
                mix(pal.fill.gamma_multiply(lit), pal.fill_hover, t),
            );
            icon(
                ui.painter(),
                pos2(r.center().x, r.top() + 28.0),
                if on { full } else { line },
                24.0,
                pal.text,
            );
            ui.painter().text(
                pos2(r.center().x, r.top() + 53.0),
                Align2::CENTER_CENTER,
                label,
                regular(10.0),
                pal.text,
            );
            link(&resp, &pal, &mut self.acts, label, || Act::Go(to));
        }
    }

    pub(super) fn guide(&mut self, ui: &mut Ui, area: Rect) {
        let pal = self.pal;
        ui.painter().rect_filled(area, 0, pal.bg);
        let route = self.route();
        let mut c = ui.new_child(UiBuilder::new().max_rect(area).id_salt("guide"));
        c.set_clip_rect(area.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt("guide-scroll")
            .auto_shrink(false)
            .show(&mut c, |ui| {
                crate::focus::follow(ui);
                let mut go = Vec::new();
                let mut row = |ui: &mut Ui, ic: MaterialIcon, label: &str, to: Route| {
                    let (r, _) = ui.allocate_exact_size(vec2(240.0, 40.0), Sense::hover());
                    let r = Rect::from_min_size(r.min + vec2(12.0, 0.0), vec2(208.0, 40.0));
                    let resp = hit(ui, r, ("guide", label));
                    let on = route == to;
                    let t = motion::hover(ui, resp.id, resp.hovered());
                    let lit = motion::hover(ui, resp.id.with("on"), on);
                    ui.painter().rect_filled(
                        r,
                        round(10.0),
                        mix(pal.fill.gamma_multiply(lit), pal.fill_hover, t),
                    );
                    icon(
                        ui.painter(),
                        pos2(r.left() + 24.0, r.center().y),
                        if on { ic } else { ic.outlined() },
                        24.0,
                        pal.text,
                    );
                    text(
                        ui.painter(),
                        pos2(r.left() + 60.0, r.center().y - 10.0),
                        label,
                        spec(
                            if on { medium(14.0) } else { regular(14.0) },
                            pal.text,
                            140.0,
                            1,
                            20.0,
                        ),
                    );
                    link(&resp, &pal, &mut go, label, || Act::Go(to));
                };
                let line = |ui: &mut Ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(240.0, 25.0), Sense::hover());
                    ui.painter().hline(
                        r.left()..=r.right() - 8.0,
                        r.center().y,
                        Stroke::new(1.0, pal.line),
                    );
                };
                let heading = |ui: &mut Ui, label: &str, to: Option<Route>| {
                    let (r, _) = ui.allocate_exact_size(vec2(240.0, 40.0), Sense::hover());
                    let r = Rect::from_min_size(r.min + vec2(12.0, 0.0), vec2(208.0, 40.0));
                    let w = text(
                        ui.painter(),
                        pos2(r.left() + 12.0, r.center().y - 11.0),
                        label,
                        spec(bold(16.0), pal.text, 180.0, 1, 22.0),
                    )
                    .x;
                    let to = to?;
                    icon(
                        ui.painter(),
                        pos2(r.left() + 12.0 + w + 14.0, r.center().y),
                        ICON_CHEVRON_RIGHT,
                        18.0,
                        pal.text,
                    );
                    hit(ui, r, ("guide-h", label)).clicked().then_some(to)
                };
                ui.add_space(12.0);
                row(ui, ICON_HOME, "Home", Route::Home);
                if !self.store.data.settings.no_shorts && self.in_guide("shorts") {
                    row(ui, ICON_BOLT, "Shorts", Route::Shorts);
                }
                let mut jump = None;
                if self.in_guide("subscriptions") {
                    line(ui);
                    jump = heading(ui, "Subscriptions", Some(Route::Subscriptions));
                    // Profile switcher in the side guide when profiles exist.
                    if !self.store.data.profiles.is_empty() {
                        let active_id = self.store.data.settings.active_profile.clone();
                        let active_name = self
                            .store
                            .active_profile()
                            .map(|p| p.name.clone())
                            .unwrap_or_else(|| "All subscriptions".into());
                        let active_tint = self.store.active_profile().map(|p| {
                            let [r, g, b] =
                                crate::profile::TINTS[p.color_idx % crate::profile::TINTS.len()];
                            Color32::from_rgb(r, g, b)
                        });
                        let (r, _) = ui.allocate_exact_size(vec2(240.0, 36.0), Sense::hover());
                        let pill_r =
                            Rect::from_min_size(r.min + vec2(12.0, 2.0), vec2(208.0, 32.0));
                        let resp = hit(ui, pill_r, "guide-profile");
                        ui.painter().rect_filled(
                            pill_r,
                            round(8.0),
                            mix(
                                pal.fill,
                                pal.fill_hover,
                                motion::hover(ui, resp.id, resp.hovered()),
                            ),
                        );
                        if let Some(col) = active_tint {
                            ui.painter().circle_filled(
                                pos2(pill_r.left() + 16.0, pill_r.center().y),
                                5.0,
                                col,
                            );
                        } else {
                            icon(
                                ui.painter(),
                                pos2(pill_r.left() + 16.0, pill_r.center().y),
                                ICON_GROUP.outlined(),
                                16.0,
                                pal.sub,
                            );
                        }
                        text(
                            ui.painter(),
                            pos2(pill_r.left() + 30.0, pill_r.center().y - 9.0),
                            &active_name,
                            spec(medium(13.0), pal.text, 150.0, 1, 18.0),
                        );
                        icon(
                            ui.painter(),
                            pos2(pill_r.right() - 16.0, pill_r.center().y),
                            ICON_ARROW_DROP_DOWN,
                            18.0,
                            pal.sub,
                        );
                        let profiles: Vec<(String, String)> = self
                            .store
                            .data
                            .profiles
                            .iter()
                            .map(|p| (p.id.clone(), p.name.clone()))
                            .collect();
                        let mut picked_profile = None;
                        dropdown(&resp, 210.0, &pal, |ui| {
                            if menu_item(
                                ui,
                                active_id.is_empty().then_some(ICON_CHECK),
                                "All subscriptions",
                                &pal,
                            ) {
                                picked_profile = Some(String::new());
                            }
                            for (pid, pname) in &profiles {
                                if menu_item(
                                    ui,
                                    (active_id == *pid).then_some(ICON_CHECK),
                                    pname,
                                    &pal,
                                ) {
                                    picked_profile = Some(pid.clone());
                                }
                            }
                        });
                        if let Some(pid) = picked_profile {
                            self.acts.push(Act::SwitchProfile(pid));
                        }
                    }
                    let subs = self.store.active_subs();
                    let shown = if self.menu.more_subs {
                        subs.len()
                    } else {
                        subs.len().min(7)
                    };
                    for s in &subs[..shown] {
                        let to = Route::Channel(s.id.clone());
                        let resp = sub_row(
                            ui,
                            &mut cx!(self),
                            s,
                            self.tabs.now.route.as_ref() == Some(&to),
                        );
                        link(&resp, &pal, &mut self.acts, &s.name, || Act::Go(to));
                    }
                    if subs.is_empty() {
                        let (r, _) = ui.allocate_exact_size(vec2(240.0, 64.0), Sense::hover());
                        text(
                            ui.painter(),
                            r.min + vec2(24.0, 4.0),
                            "Channels you subscribe to appear here.",
                            spec(regular(13.0), pal.sub, 190.0, 3, 19.0),
                        );
                    }
                    if subs.len() > 7 {
                        let (r, _) = ui.allocate_exact_size(vec2(240.0, 40.0), Sense::hover());
                        let r = Rect::from_min_size(r.min + vec2(12.0, 0.0), vec2(208.0, 40.0));
                        let resp = hit(ui, r, "more-subs");
                        {
                            let t = motion::hover(ui, resp.id, resp.hovered());
                            ui.painter().rect_filled(
                                r,
                                round(10.0),
                                pal.fill_hover.gamma_multiply(t),
                            );
                        }
                        icon(
                            ui.painter(),
                            pos2(r.left() + 24.0, r.center().y),
                            if self.menu.more_subs {
                                ICON_KEYBOARD_ARROW_UP
                            } else {
                                ICON_KEYBOARD_ARROW_DOWN
                            },
                            24.0,
                            pal.text,
                        );
                        text(
                            ui.painter(),
                            pos2(r.left() + 60.0, r.center().y - 10.0),
                            if self.menu.more_subs {
                                "Show less"
                            } else {
                                "Show more"
                            },
                            spec(regular(14.0), pal.text, 140.0, 1, 20.0),
                        );
                        if resp.clicked() {
                            self.menu.more_subs = !self.menu.more_subs;
                        }
                    }
                }
                line(ui);
                jump = heading(ui, "You", Some(Route::You)).or(jump);
                for (id, ic, label, to) in [
                    ("history", ICON_HISTORY, "History", Route::History),
                    (
                        "playlists",
                        ICON_PLAYLIST_PLAY,
                        "Playlists",
                        Route::Playlists,
                    ),
                    ("later", ICON_SCHEDULE, "Watch later", Route::Later),
                    ("liked", ICON_THUMB_UP, "Liked videos", Route::Liked),
                    ("downloads", ICON_DOWNLOAD, "Downloads", Route::Downloads),
                    ("stats", ICON_BAR_CHART, "Stats", Route::Stats),
                ] {
                    if self.in_guide(id) {
                        row(ui, ic, label, to);
                    }
                }
                let topics: Vec<_> = crate::pages::TOPICS
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| self.in_guide(t.name))
                    .collect();
                if !self.store.data.settings.hide_explore && !topics.is_empty() {
                    line(ui);
                    heading(ui, "Explore", None);
                    for (i, t) in topics {
                        row(ui, t.icon, t.name, Route::Topic(i));
                    }
                }
                line(ui);
                row(ui, ICON_SETTINGS, "Settings", Route::Settings);
                if self.in_guide("server") {
                    row(ui, ICON_DNS, "Video server", Route::Server);
                }
                ui.add_space(24.0);
                self.acts.append(&mut go);
                self.acts.extend(jump.map(Act::Go));
            });
    }

    pub(super) fn show_drawer(&mut self, ctx: &egui::Context, all: Rect) {
        egui::Area::new(Id::unique("drawer"))
            .order(Order::Foreground)
            .fixed_pos(all.min)
            .show(ctx, |ui| {
                ui.set_clip_rect(all);
                let t = motion::appear(ui.ctx(), Id::unique("drawer-in"), 0.2);
                let back = ui.allocate_rect(all, Sense::click());
                ui.painter()
                    .rect_filled(all, 0, Color32::from_black_alpha((128.0 * t) as u8));
                let panel = Rect::from_min_size(
                    all.min - vec2(240.0 * (1.0 - t), 0.0),
                    vec2(240.0, all.height()),
                );
                ui.interact(panel, ui.scope_id().with("drawer-panel"), Sense::click());
                ui.painter().rect_filled(panel, 0, self.pal.bg);
                let top = pos2(panel.left() + 36.0, panel.top() + 28.0);
                if icon_button(ui, top, ICON_MENU, &self.pal, "Close menu").clicked()
                    || back.clicked()
                {
                    self.menu.drawer = false;
                }
                if self.logo(ui, pos2(panel.left() + 72.0, panel.top() + 28.0), false) {
                    self.acts.push(Act::Go(Route::Home));
                }
                let mut list = panel;
                list.min.y += 56.0;
                self.guide(ui, list);
            });
    }
}

fn sub_row(ui: &mut Ui, cx: &mut Cx, s: &Sub, on: bool) -> egui::Response {
    let (r, _) = ui.allocate_exact_size(vec2(240.0, 40.0), Sense::hover());
    let r = Rect::from_min_size(r.min + vec2(12.0, 0.0), vec2(208.0, 40.0));
    let resp = hit(ui, r, ("sub", &s.id));
    if on || resp.hovered() {
        ui.painter().rect_filled(r, round(10.0), cx.pal.fill_hover);
    }
    let f = Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), Vec2::splat(24.0));
    face(ui, cx, f, &face_key(&s.avatar, &s.id), &s.name);
    text(
        ui.painter(),
        pos2(r.left() + 60.0, r.center().y - 10.0),
        &s.name,
        spec(regular(14.0), cx.pal.text, 140.0, 1, 20.0),
    );
    resp
}
