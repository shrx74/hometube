//! Settings › Profiles, with the groups of channels.

use crate::api::Fetch;
use crate::app::{App, Dialog};
use crate::rows::*;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Stroke, Ui, Vec2};
use egui_material_icons::icons::*;

impl App {
    pub(super) fn tab_profiles(&mut self, ui: &mut Ui) {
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
}
