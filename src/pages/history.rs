//! History.

use crate::app::{cx, text_field, App, Dialog};
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{vec2, Rect, Sense, Ui, UiBuilder};
use egui_material_icons::icons::*;

impl App {
    pub(super) fn history(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let width = ui.available_width().min(1200.0);
            app.page_title(ui, None, "Watch history");
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
            {
                let mut c = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(r.min, vec2(300.0, 44.0)))
                        .id_salt("find"),
                );
                text_field(
                    &mut c,
                    &mut app.entry_mut().text,
                    "Search watch history",
                    300.0,
                    &pal,
                );
            }
            if pill(
                ui,
                r.min + vec2(316.0, 4.0),
                Some(ICON_DELETE.outlined()),
                "Clear",
                Tone::Plain,
                &pal,
            )
            .clicked()
            {
                app.ask.dialog = Some(Dialog::ClearHistory);
            }
            let keeping = app.store.data.settings.keep_history;
            let label = if keeping { "Pause" } else { "Turn on" };
            if pill(
                ui,
                r.min + vec2(316.0 + pill_width(ui, true, "Clear") + 8.0, 4.0),
                Some(if keeping { ICON_PAUSE } else { ICON_PLAY_ARROW }),
                label,
                Tone::Plain,
                &pal,
            )
            .clicked()
            {
                app.store.data.settings.keep_history = !keeping;
                app.store.touch();
            }
            let find = app.entry_mut().text.to_lowercase();
            let list: Vec<_> = app
                .store
                .data
                .history
                .iter()
                .filter(|h| {
                    find.is_empty()
                        || h.video.title.to_lowercase().contains(&find)
                        || h.video.author.to_lowercase().contains(&find)
                })
                .cloned()
                .collect();
            if list.is_empty() {
                notice(
                    ui,
                    &cx!(app),
                    ICON_HISTORY,
                    if find.is_empty() {
                        "This list has no videos"
                    } else {
                        "Nothing in your history matches"
                    },
                    "",
                    None,
                );
            }
            let today = local(now()).div_euclid(86_400);
            let mut day = String::new();
            for h in &list {
                let at = local(h.at);
                let name = match today - at.div_euclid(86_400) {
                    0 => "Today".to_string(),
                    1 => "Yesterday".into(),
                    _ => date(at),
                };
                if name != day {
                    let (r, _) = ui.allocate_exact_size(vec2(width, 56.0), Sense::hover());
                    text(
                        ui.painter(),
                        r.min + vec2(0.0, 14.0),
                        &name,
                        spec(bold(20.0), pal.text, 400.0, 1, 28.0),
                    );
                    day = name;
                }
                ui.scope(|ui| {
                    ui.set_max_width(width);
                    let cx = &mut cx!(app);
                    let r = video_row(ui, cx, &h.video, 246.0, Some("history"), true);
                    link(&r, &pal, cx.acts, &h.video.title, || play(&h.video));
                });
            }
        });
    }
}
