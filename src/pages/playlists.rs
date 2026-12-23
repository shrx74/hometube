//! All playlists.

use crate::api::*;
use crate::app::{cx, App};
use crate::widgets::*;
use eframe::egui::{vec2, Rect, Sense, Ui};
use egui_material_icons::icons::*;

impl App {
    /// The person's own playlists as cards; `limit` keeps it to one row.
    pub(super) fn list_cards(&mut self, ui: &mut Ui, limit: usize) {
        let gap = 16.0;
        let min_cols = if ui.available_width() < 460.0 { 1 } else { 2 };
        let n = ((ui.available_width() / 260.0) as usize).max(min_cols);
        let w = (ui.available_width() - gap * (n - 1) as f32) / n as f32;
        let h = w * 9.0 / 16.0 + 90.0;
        let lists: Vec<_> = self.store.data.lists.iter().take(limit).cloned().collect();
        ui.add_space(8.0);
        let (r, _) = ui.allocate_exact_size(
            vec2(
                ui.available_width(),
                lists.len().div_ceil(n) as f32 * (h + 8.0),
            ),
            Sense::hover(),
        );
        for (i, l) in lists.iter().enumerate() {
            let c = Rect::from_min_size(
                r.min + vec2((i % n) as f32 * (w + gap), (i / n) as f32 * (h + 8.0)),
                vec2(w, h - 8.0),
            );
            let pic = l
                .videos
                .first()
                .map(|v| thumb_url(&self.api.base(), &v.id))
                .unwrap_or_default();
            let r = playlist_card(
                ui,
                &mut cx!(self),
                c,
                &l.name,
                &pic,
                l.videos.len() as i64,
                "View full playlist",
            );
            link(&r, &self.pal, &mut self.acts, &l.name, || {
                Act::Go(Route::List(l.id.clone()))
            });
        }
    }

    pub(super) fn playlists(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            app.page_title(ui, None, "Playlists");
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            if pill(
                ui,
                r.min,
                Some(ICON_ADD),
                "New playlist",
                Tone::Soft,
                &app.pal,
            )
            .clicked()
            {
                app.acts.push(Act::NewList);
            }
            if app.store.data.lists.is_empty() {
                notice(
                    ui,
                    &cx!(app),
                    ICON_PLAYLIST_PLAY,
                    "No playlists yet",
                    "Make one here, or use \"Save\" under any video.",
                    None,
                );
            } else {
                app.list_cards(ui, usize::MAX);
            }
        });
    }
}
