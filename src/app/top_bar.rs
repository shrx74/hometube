//! The bar at the top.

use super::App;
use super::NAME;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, Rect, Sense, Stroke, Ui, Vec2};
use egui_material_icons::icons::*;

impl App {
    pub(super) fn masthead(&mut self, ui: &mut Ui, bar: Rect) {
        let pal = self.pal;
        ui.painter().rect_filled(bar, 0, pal.bg);
        let mid = bar.center().y;
        if icon_button(ui, pos2(bar.left() + 36.0, mid), ICON_MENU, &pal, "Menu").clicked() {
            if self.guide_width(bar.width()) == 0.0 || bar.width() < 1000.0 {
                self.menu.drawer = !self.menu.drawer;
            } else {
                let s = &mut self.store.data.settings;
                s.guide_open = !s.guide_open;
                self.store.touch();
            }
        }
        let hide_logo = self.store.data.settings.hide_logo;
        let compact_logo = bar.width() < 560.0;
        if !hide_logo && self.logo(ui, pos2(bar.left() + 72.0, mid), compact_logo) {
            self.acts.push(Act::Go(Route::Home));
        }

        // Right side: create, notifications, account.
        let right = bar.right() - 16.0;
        let who = pos2(right - 20.0, mid);
        let r = hit(
            ui,
            Rect::from_center_size(who, Vec2::splat(40.0)),
            "account",
        )
        .button("Profile and settings");
        self.my_face(ui, who, 32.0);
        let dark = pal.dark;
        let mut theme_change = false;
        let accounts_snap = self.store.accounts.clone();
        let active_acct = self.store.active_account_id.clone();
        let mut switch_acct: Option<String> = None;
        dropdown(&r, 270.0, &pal, |ui| {
            let (h, resp) = ui.allocate_exact_size(vec2(270.0, 64.0), Sense::click());
            let resp = resp.button("Manage profiles");
            self.my_face(ui, pos2(h.left() + 36.0, h.center().y), 40.0);
            let name = self.store.data.settings.name.trim().to_string();
            let fallback_name = self
                .store
                .active_account()
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "Your profile".into());
            text(
                ui.painter(),
                h.min + vec2(68.0, 12.0),
                if name.is_empty() {
                    &fallback_name
                } else {
                    &name
                },
                spec(medium(16.0), pal.text, 186.0, 1, 22.0),
            );
            text(
                ui.painter(),
                h.min + vec2(68.0, 33.0),
                "Manage profiles",
                spec(regular(13.0), pal.link, 186.0, 1, 20.0),
            );
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.acts.push(Act::OpenSettingsTab(4));
                ui.close();
            }
            if accounts_snap.len() > 1 {
                let (sep, _) = ui.allocate_exact_size(vec2(270.0, 9.0), Sense::hover());
                ui.painter()
                    .hline(sep.x_range(), sep.center().y, Stroke::new(1.0, pal.line));
                for acct in &accounts_snap {
                    let on = acct.id == active_acct;
                    if menu_item(
                        ui,
                        Some(if on {
                            ICON_CHECK
                        } else {
                            ICON_PERSON.outlined()
                        }),
                        &acct.name,
                        &pal,
                    ) && !on
                    {
                        switch_acct = Some(acct.id.clone());
                    }
                }
            }
            let (sep, _) = ui.allocate_exact_size(vec2(270.0, 9.0), Sense::hover());
            ui.painter()
                .hline(sep.x_range(), sep.center().y, Stroke::new(1.0, pal.line));
            if menu_item(ui, Some(ICON_GROUP.outlined()), "Profile manager", &pal) {
                self.acts.push(Act::OpenSettingsTab(4));
            }
            if menu_item(ui, Some(ICON_PALETTE.outlined()), "Themes", &pal) {
                self.acts.push(Act::OpenSettingsTab(1));
            }
            for (ic, label, route) in [
                (ICON_ACCOUNT_CIRCLE.outlined(), "Your library", Route::You),
                (ICON_HISTORY, "History", Route::History),
                (ICON_DNS.outlined(), "Video server", Route::Server),
                (ICON_SETTINGS.outlined(), "Settings", Route::Settings),
            ] {
                if menu_item(ui, Some(ic), label, &pal) {
                    self.acts.push(Act::Go(route));
                }
            }
            let (ic, label) = if dark {
                (ICON_LIGHT_MODE.outlined(), "Quick switch: Light")
            } else {
                (ICON_DARK_MODE.outlined(), "Quick switch: Dark")
            };
            theme_change = menu_item(ui, Some(ic), label, &pal);
        });
        if let Some(id) = switch_acct {
            self.acts.push(Act::SwitchAccount(id));
        }
        if theme_change {
            self.set_dark(ui.ctx(), !dark);
        }
        self.bell(ui, pos2(right - 72.0, mid));

        // Search, centred like the web page's.
        let lo = if hide_logo {
            68.0
        } else if compact_logo {
            108.0
        } else {
            220.0
        };
        self.search_box(ui, search_place(bar, bar.left() + lo, right - 108.0));
    }

    pub(super) fn logo(&self, ui: &Ui, at: egui::Pos2, compact: bool) -> bool {
        let p = ui.painter();
        house(p, at + vec2(13.0, 0.0), 1.0, self.pal.red);
        let w = if compact {
            0.0
        } else {
            let g = galley(p, NAME, &spec(bold(20.0), self.pal.text, 200.0, 1, 24.0));
            let w = g.size().x;
            p.galley(at + vec2(32.0, -12.0), g, self.pal.text);
            w
        };
        hit(
            ui,
            Rect::from_min_size(at - vec2(4.0, 20.0), vec2(w + 36.0, 40.0)),
            "logo",
        )
        .link_to("Home")
        .clicked()
    }
}

/// Our own mark: a little house with a play sign in it.
pub fn house(p: &egui::Painter, c: egui::Pos2, size: f32, red: Color32) {
    let at = |x: f32, y: f32| c + vec2(x, y) * size;
    let roof = vec![at(-13.0, -2.0), at(0.0, -13.0), at(13.0, -2.0)];
    p.add(egui::Shape::convex_polygon(roof, red, Stroke::NONE));
    p.rect_filled(
        Rect::from_min_max(at(-10.0, -4.0), at(10.0, 11.0)),
        round(3.0 * size),
        red,
    );
    p.add(egui::Shape::convex_polygon(
        vec![at(-3.5, -3.5), at(5.5, 2.0), at(-3.5, 7.5)],
        Color32::WHITE,
        Stroke::NONE,
    ));
}

/// The search box goes in the middle of the bar, as far as what is left and right of it allows.
fn search_place(bar: Rect, from: f32, to: f32) -> Rect {
    let w = (to - from).clamp(80.0, 600.0);
    let x = (bar.center().x - w / 2.0).clamp(from, (to - w).max(from));
    Rect::from_min_size(pos2(x, bar.center().y - 20.0), vec2(w, 40.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_box_keeps_clear_of_what_is_beside_it() {
        let bar = |w: f32| Rect::from_min_size(pos2(0.0, 40.0), vec2(w, 56.0));
        let r = search_place(bar(1440.0), 220.0, 1316.0);
        assert_eq!((r.center(), r.width()), (pos2(720.0, 68.0), 600.0));
        // Not in the middle any more, but not over the logo either.
        let r = search_place(bar(800.0), 220.0, 676.0);
        assert_eq!((r.left(), r.right()), (220.0, 676.0));
        // Too narrow for everything: it stays big enough to use.
        let r = search_place(bar(200.0), 108.0, 76.0);
        assert_eq!((r.left(), r.width()), (108.0, 80.0));
    }
}
