//! You: everything kept here, in short.

use crate::api::*;
use crate::app::{cx, note, App};
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Rect, Sense, Ui, UiBuilder};
use egui_material_icons::icons::*;

impl App {
    pub(super) fn you(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 152.0), Sense::hover());
            app.my_face(ui, pos2(r.left() + 60.0, r.center().y), 120.0);
            let name = app.store.data.settings.name.trim().to_string();
            text(
                ui.painter(),
                pos2(r.left() + 144.0, r.center().y - 46.0),
                if name.is_empty() {
                    "Your library"
                } else {
                    &name
                },
                spec(bold(36.0), pal.text, r.width() - 150.0, 1, 48.0),
            );
            if pill(
                ui,
                pos2(r.left() + 144.0, r.center().y + 10.0),
                Some(ICON_EDIT.outlined()),
                "Manage profiles",
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                app.acts.push(Act::OpenSettingsTab(4));
            }
            note(
                ui,
                "Everything here is kept on this computer. There is no account.",
                &pal,
            );
            ui.add_space(24.0);
            let history: Vec<Video> = app
                .store
                .data
                .history
                .iter()
                .take(12)
                .map(|h| h.video.clone())
                .collect();
            let later = app.store.data.later.clone();
            let liked = app.store.data.liked.clone();
            app.strip(ui, "History", Route::History, &history);
            app.list_strip(ui);
            app.strip(ui, "Watch later", Route::Later, &later);
            app.strip(ui, "Liked videos", Route::Liked, &liked);
            let files: Vec<Video> = app
                .downloads
                .library
                .items()
                .iter()
                .take(12)
                .map(|i| i.card())
                .collect();
            app.strip(ui, "Downloads", Route::Downloads, &files);
            if app.store.data.settings.stats {
                app.strip_head(ui, "Stats", Route::Stats);
                app.stats_glance(ui);
            }
        });
    }

    fn strip_head(&mut self, ui: &mut Ui, title: &str, to: Route) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
        let w = text(
            ui.painter(),
            r.min + vec2(0.0, 6.0),
            title,
            spec(bold(20.0), self.pal.text, 500.0, 1, 28.0),
        )
        .x;
        if hit(
            ui,
            Rect::from_min_size(r.min, vec2(w, 40.0)),
            ("strip", title),
        )
        .clicked()
        {
            self.acts.push(Act::Go(to.clone()));
        }
        let w = pill_width(ui, false, "View all");
        let c = ui.new_child(UiBuilder::new().max_rect(r).id_salt(("all", title)));
        if pill(
            &c,
            pos2(r.right() - w, r.top() + 2.0),
            None,
            "View all",
            Tone::Soft,
            &self.pal,
        )
        .clicked()
        {
            self.acts.push(Act::Go(to));
        }
    }

    fn strip(&mut self, ui: &mut Ui, title: &str, to: Route, videos: &[Video]) {
        self.strip_head(ui, title, to);
        if videos.is_empty() {
            note(ui, "Nothing here yet.", &self.pal);
            ui.add_space(32.0);
            return;
        }
        let gap = 16.0;
        let min_cols = if ui.available_width() < 460.0 { 1 } else { 2 };
        let n = ((ui.available_width() / 260.0) as usize).max(min_cols);
        let w = (ui.available_width() - gap * (n - 1) as f32) / n as f32;
        let (r, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), card_height(w) + 8.0),
            Sense::hover(),
        );
        ui.push_id(title, |ui| {
            for (i, v) in videos.iter().take(n).enumerate() {
                let c = Rect::from_min_size(
                    r.min + vec2(i as f32 * (w + gap), 0.0),
                    vec2(w, card_height(w)),
                );
                let mut plain = v.clone();
                plain.avatar.clear();
                video_card(ui, &mut cx!(self), c, &plain, false);
            }
        });
    }

    fn list_strip(&mut self, ui: &mut Ui) {
        self.strip_head(ui, "Playlists", Route::Playlists);
        if self.store.data.lists.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::hover());
            if pill(
                ui,
                r.min,
                Some(ICON_ADD),
                "New playlist",
                Tone::Soft,
                &self.pal,
            )
            .clicked()
            {
                self.acts.push(Act::NewList);
            }
            return;
        }
        let min_cols = if ui.available_width() < 460.0 { 1 } else { 2 };
        let n = ((ui.available_width() / 260.0) as usize).max(min_cols);
        self.list_cards(ui, n);
    }
}
