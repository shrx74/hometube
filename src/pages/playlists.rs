//! All playlists.

use crate::api::*;
use crate::app::{cx, App};
use crate::widgets::*;
use eframe::egui::{vec2, Rect, Sense, Ui};
use egui_material_icons::icons::*;

/// Between two cards.
pub(super) const GAP: f32 = 16.0;

/// How many cards fit beside each other in this width, and how wide they are then.
pub(super) fn cards_in(width: f32) -> (usize, f32) {
    let least = if width < 460.0 { 1 } else { 2 };
    let n = ((width / 260.0) as usize).max(least);
    (n, (width - GAP * (n - 1) as f32) / n as f32)
}

impl App {
    /// The person's own playlists as cards; `limit` keeps it to one row.
    pub(super) fn list_cards(&mut self, ui: &mut Ui, limit: usize) {
        let (n, w) = cards_in(ui.available_width());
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
                r.min + vec2((i % n) as f32 * (w + GAP), (i / n) as f32 * (h + 8.0)),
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
            app.page_title(ui, ICON_PLAYLIST_PLAY, "Playlists");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fill_the_row_and_no_more() {
        for (width, cards) in [
            (0.0, 1),
            (459.0, 1),
            (460.0, 2),
            (779.0, 2),
            (780.0, 3),
            (2600.0, 10),
        ] {
            let (n, w) = cards_in(width);
            assert_eq!(n, cards, "{width}");
            let filled = n as f32 * w + (n - 1) as f32 * GAP;
            assert!((filled - width).abs() < 0.01, "{width}");
        }
    }
}
