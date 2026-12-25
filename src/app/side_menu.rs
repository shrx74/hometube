//! The menu on the left, wide, narrow or as a drawer.

use super::{cx, tint_color, App};
use crate::motion;
use crate::store::{Settings, Sub};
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

/// Channels shown until "Show more" is pressed.
const FEW: usize = 7;

impl App {
    pub(super) fn guide_width(&self, window: f32) -> f32 {
        let on_watch = matches!(self.route(), Route::Watch(_));
        width_in(window, on_watch, self.store.data.settings.guide_open)
    }

    fn in_guide(&self, id: &str) -> bool {
        listed(&self.store.data.settings, id)
    }

    pub(super) fn mini_guide(&mut self, ui: &mut Ui, area: Rect) {
        let pal = self.pal;
        ui.painter().rect_filled(area, 0, pal.bg);
        let route = self.route();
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
            Route::Home => self.home_open(),
            Route::Shorts => self.in_guide("shorts"),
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
        ui.painter().rect_filled(area, 0, self.pal.bg);
        let mut c = ui.new_child(UiBuilder::new().max_rect(area).id_salt("guide"));
        c.set_clip_rect(area.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt("guide-scroll")
            .auto_shrink(false)
            .show(&mut c, |ui| self.guide_entries(ui));
    }

    fn guide_entries(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        crate::focus::follow(ui);
        let mut go = Vec::new();
        ui.add_space(12.0);
        if self.home_open() {
            self.guide_row(ui, &mut go, ICON_HOME, "Home", Route::Home);
        }
        if self.in_guide("shorts") {
            self.guide_row(ui, &mut go, ICON_BOLT, "Shorts", Route::Shorts);
        }
        let mut jump = None;
        if self.in_guide("subscriptions") {
            if self.home_open() || self.in_guide("shorts") {
                line(ui, &pal);
            }
            jump = heading(ui, "Subscriptions", Some(Route::Subscriptions), &pal);
            if !self.store.data.profiles.is_empty() {
                self.group_switch(ui);
            }
            self.guide_subs(ui);
        }
        line(ui, &pal);
        jump = heading(ui, "You", Some(Route::You), &pal).or(jump);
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
                self.guide_row(ui, &mut go, ic, label, to);
            }
        }
        let topics: Vec<_> = crate::pages::TOPICS
            .iter()
            .enumerate()
            .filter(|(_, t)| self.in_guide(t.name))
            .collect();
        if !self.store.data.settings.hide_explore && !topics.is_empty() {
            line(ui, &pal);
            heading(ui, "Explore", None, &pal);
            for (i, t) in topics {
                self.guide_row(ui, &mut go, t.icon, t.name, Route::Topic(i));
            }
        }
        line(ui, &pal);
        self.guide_row(ui, &mut go, ICON_SETTINGS, "Settings", Route::Settings);
        if self.in_guide("server") {
            self.guide_row(ui, &mut go, ICON_DNS, "Video server", Route::Server);
        }
        if !self.home_open() {
            self.guide_line(
                ui,
                &mut go,
                ICON_EXPLORE,
                "Look around",
                false,
                Act::LookAround,
            );
        }
        ui.add_space(24.0);
        self.acts.append(&mut go);
        self.acts.extend(jump.map(Act::Go));
    }

    fn guide_row(&self, ui: &mut Ui, go: &mut Vec<Act>, ic: MaterialIcon, label: &str, to: Route) {
        let on = self.tabs.now.route.as_ref() == Some(&to);
        self.guide_line(ui, go, ic, label, on, Act::Go(to));
    }

    fn guide_line(
        &self,
        ui: &mut Ui,
        go: &mut Vec<Act>,
        ic: MaterialIcon,
        label: &str,
        on: bool,
        act: Act,
    ) {
        let pal = self.pal;
        let r = place(ui);
        let resp = hit(ui, r, ("guide", label));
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
        link(&resp, &pal, go, label, || act);
    }

    /// Shows which group of channels is chosen, and lets another one be chosen.
    fn group_switch(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let chosen = self.store.active_profile();
        let name = chosen.map_or("All subscriptions", |p| p.name.as_str());
        let tint = chosen.map(|p| tint_color(p.color_idx));
        let (r, _) = ui.allocate_exact_size(vec2(240.0, 36.0), Sense::hover());
        let r = Rect::from_min_size(r.min + vec2(12.0, 2.0), vec2(208.0, 32.0));
        let resp = hit(ui, r, "guide-profile").button(&format!("Group: {name}"));
        ui.painter().rect_filled(
            r,
            round(8.0),
            mix(
                pal.fill,
                pal.fill_hover,
                motion::hover(ui, resp.id, resp.hovered()),
            ),
        );
        let at = pos2(r.left() + 16.0, r.center().y);
        match tint {
            Some(col) => {
                ui.painter().circle_filled(at, 5.0, col);
            }
            None => icon(ui.painter(), at, ICON_GROUP.outlined(), 16.0, pal.sub),
        }
        text(
            ui.painter(),
            pos2(r.left() + 30.0, r.center().y - 9.0),
            name,
            spec(medium(13.0), pal.text, 150.0, 1, 18.0),
        );
        icon(
            ui.painter(),
            pos2(r.right() - 16.0, r.center().y),
            ICON_ARROW_DROP_DOWN,
            18.0,
            pal.sub,
        );
        let mut picked = None;
        dropdown(&resp, 210.0, &pal, |ui| {
            let data = &self.store.data;
            let active = data.settings.active_profile.as_str();
            let groups = data.profiles.iter().map(|p| (&*p.id, &*p.name));
            for (id, name) in std::iter::once(("", "All subscriptions")).chain(groups) {
                if menu_item(ui, (active == id).then_some(ICON_CHECK), name, &pal) {
                    picked = Some(id.to_string());
                }
            }
        });
        self.acts.extend(picked.map(Act::SwitchProfile));
    }

    /// The channels, or what to do when there are none.
    fn guide_subs(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let subs = self.store.active_subs();
        for s in subs
            .iter()
            .take(shown_subs(subs.len(), self.menu.more_subs))
        {
            let to = Route::Channel(s.id.clone());
            let on = self.tabs.now.route.as_ref() == Some(&to);
            let resp = sub_row(ui, &mut cx!(self), s, on);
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
        if subs.len() > FEW {
            self.more_subs(ui);
        }
    }

    fn more_subs(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let (ic, label) = if self.menu.more_subs {
            (ICON_KEYBOARD_ARROW_UP, "Show less")
        } else {
            (ICON_KEYBOARD_ARROW_DOWN, "Show more")
        };
        let r = place(ui);
        let resp = hit(ui, r, "more-subs").button(label);
        let t = motion::hover(ui, resp.id, resp.hovered());
        ui.painter()
            .rect_filled(r, round(10.0), pal.fill_hover.gamma_multiply(t));
        icon(
            ui.painter(),
            pos2(r.left() + 24.0, r.center().y),
            ic,
            24.0,
            pal.text,
        );
        text(
            ui.painter(),
            pos2(r.left() + 60.0, r.center().y - 10.0),
            label,
            spec(regular(14.0), pal.text, 140.0, 1, 20.0),
        );
        if resp.clicked() {
            self.menu.more_subs = !self.menu.more_subs;
        }
    }

    pub(super) fn show_drawer(&mut self, ctx: &egui::Context, all: Rect) {
        egui::Area::new(Id::unique("drawer"))
            .order(Order::Foreground)
            .fixed_pos(all.min)
            .show(ctx, |ui| {
                ui.set_clip_rect(all);
                let t = motion::appear(ui.ctx(), Id::unique("drawer-in"), 0.2);
                let back = ui.allocate_rect(all, Sense::CLICK);
                ui.painter()
                    .rect_filled(all, 0, Color32::from_black_alpha((128.0 * t) as u8));
                let panel = Rect::from_min_size(
                    all.min - vec2(240.0 * (1.0 - t), 0.0),
                    vec2(240.0, all.height()),
                );
                ui.interact(panel, ui.scope_id().with("drawer-panel"), Sense::CLICK);
                ui.painter().rect_filled(panel, 0, self.pal.bg);
                let top = pos2(panel.left() + 36.0, panel.top() + 28.0);
                if icon_button(ui, top, ICON_MENU, &self.pal, "Close menu").clicked()
                    || back.clicked()
                {
                    self.menu.drawer = false;
                }
                if self.logo(ui, pos2(panel.left() + 72.0, panel.top() + 28.0), false) {
                    self.acts.push(Act::Go(self.landing()));
                }
                let mut list = panel;
                list.min.y += 56.0;
                self.guide(ui, list);
            });
    }
}

/// How wide the menu is, as on the web: 240 open, 72 narrow, none on the watch page.
fn width_in(window: f32, on_watch: bool, open: bool) -> f32 {
    if on_watch || window < 700.0 {
        0.0
    } else if open && window >= 1000.0 {
        240.0
    } else {
        72.0
    }
}

/// Whether an entry of the side menu is shown; see `GUIDE`.
fn listed(st: &Settings, id: &str) -> bool {
    !(st.no_shorts && id == "shorts") && !st.guide_hide.iter().any(|h| h == id)
}

/// How many of the channels are shown.
fn shown_subs(count: usize, all: bool) -> usize {
    if all {
        count
    } else {
        count.min(FEW)
    }
}

/// Room for the next entry of the menu.
fn place(ui: &mut Ui) -> Rect {
    let (r, _) = ui.allocate_exact_size(vec2(240.0, 40.0), Sense::hover());
    Rect::from_min_size(r.min + vec2(12.0, 0.0), vec2(208.0, 40.0))
}

fn line(ui: &mut Ui, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(240.0, 25.0), Sense::hover());
    ui.painter().hline(
        r.left()..=r.right() - 8.0,
        r.center().y,
        Stroke::new(1.0, pal.line),
    );
}

/// The name of a part of the menu. With a page behind it, it answers with that when pressed.
fn heading(ui: &mut Ui, label: &str, to: Option<Route>, pal: &Pal) -> Option<Route> {
    let r = place(ui);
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
    let r = hit(ui, r, ("guide-h", label)).link_to(label);
    r.clicked().then_some(to)
}

fn sub_row(ui: &mut Ui, cx: &mut Cx, s: &Sub, on: bool) -> egui::Response {
    let r = place(ui);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_makes_way_in_a_narrow_window_and_for_a_video() {
        assert_eq!(width_in(1440.0, false, true), 240.0);
        assert_eq!(width_in(1440.0, false, false), 72.0);
        assert_eq!(width_in(999.0, false, true), 72.0);
        assert_eq!(width_in(699.0, false, true), 0.0);
        assert_eq!(width_in(1440.0, true, true), 0.0);
    }

    #[test]
    fn entries_can_be_left_out() {
        let mut st = Settings {
            no_shorts: false,
            guide_hide: vec!["stats".into(), "Music".into()],
            ..Default::default()
        };
        assert!(listed(&st, "shorts") && listed(&st, "history"));
        assert!(!listed(&st, "stats") && !listed(&st, "Music"));
        // Without Shorts there is no way to them either, whatever the menu's own setting says.
        st.no_shorts = true;
        assert!(!listed(&st, "shorts") && listed(&st, "history"));
    }

    #[test]
    fn a_few_channels_are_shown_until_more_are_wanted() {
        assert_eq!(shown_subs(3, false), 3);
        assert_eq!(shown_subs(500, false), FEW);
        assert_eq!(shown_subs(500, true), 500);
    }
}
