//! A playlist, from the server or the person's own.

use crate::api::*;
use crate::app::{cx, text_field, App};
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Rect, Sense, Stroke, Ui, UiBuilder};
use egui_material_icons::icons::*;

impl App {
    pub(super) fn remote_playlist(&mut self, ui: &mut Ui, id: &str) {
        let ctx = ui.ctx().clone();
        let api = self.api.clone();
        let entry = self.entry_mut();
        if matches!(entry.playlist, Load::Idle) {
            let id = id.to_string();
            entry.playlist = Load::start(&ctx, move || api.playlist(&id));
        }
        entry.playlist.poll();
        match &entry.playlist {
            Load::Ready(p) => {
                let p = p.clone();
                let facts = join_dots(&[
                    count(p.count.max(0) as usize, "video"),
                    if p.views > 0 {
                        format!("{} views", short(p.views))
                    } else {
                        String::new()
                    },
                ]);
                self.list_page(ui, &p.title, &p.author, &facts, &p.desc, None, &p.videos);
            }
            Load::Failed(e) => {
                let e = e.clone();
                self.scroll(ui, |app, ui| {
                    ui.add_space(60.0);
                    if notice(
                        ui,
                        &cx!(app),
                        ICON_ERROR.outlined(),
                        "This playlist didn't load",
                        &e,
                        Some("Try again"),
                    ) {
                        app.acts.push(Act::Reload);
                    }
                });
            }
            _ => spinner(ui, ui.max_rect().center(), 24.0, self.pal.sub),
        }
    }

    pub(super) fn saved_list(&mut self, ui: &mut Ui, title: &str, id: &str, videos: Vec<Video>) {
        let n = videos.len();
        let facts = count(n, "video");
        self.list_page(ui, title, "On this computer", &facts, "", Some(id), &videos);
    }

    /// A playlist: its cover on the left, its videos on the right.
    #[allow(clippy::too_many_arguments)]
    fn list_page(
        &mut self,
        ui: &mut Ui,
        title: &str,
        by: &str,
        facts: &str,
        desc: &str,
        mine: Option<&str>,
        videos: &[Video],
    ) {
        let view = ui.max_rect();
        let pal = self.pal;
        let wide = view.width() > 900.0;
        let play_all = |app: &mut App, shuffle: bool| {
            let mut queue = videos.to_vec();
            if shuffle {
                // Fisher-Yates with a small mixing generator seeded by the clock.
                let mut s = now_ms() as u64 | 1;
                for i in (1..queue.len()).rev() {
                    s ^= s << 13;
                    s ^= s >> 7;
                    s ^= s << 17;
                    queue.swap(i, (s % (i as u64 + 1)) as usize);
                }
            }
            if let Some(v) = queue.first().cloned() {
                app.acts.push(Act::Play {
                    video: v,
                    queue,
                    title: title.into(),
                    start: None,
                });
            }
        };
        let cover = |app: &mut App, ui: &mut Ui, r: Rect| {
            let first = videos
                .first()
                .map(|v| thumb_url(&app.api.base(), &v.id))
                .unwrap_or_default();
            ui.painter().rect_filled(r, round(16.0), pal.card);
            let inner = r.shrink(24.0);
            let small = r.height() < 300.0;
            let pw = if small {
                (inner.height() * 16.0 / 9.0).min(inner.width() * 0.45)
            } else {
                inner.width()
            };
            let pic = Rect::from_min_size(inner.min, vec2(pw, pw * 9.0 / 16.0));
            ui.painter().rect_filled(pic, round(12.0), pal.skeleton);
            if let Some(t) = app.img.get(&first, 720) {
                picture(ui, pic, &t, round(12.0));
            } else if videos.is_empty() {
                icon(
                    ui.painter(),
                    pic.center(),
                    ICON_PLAYLIST_PLAY,
                    48.0,
                    pal.sub,
                );
            }
            let (x, mut y) = if small {
                (pic.right() + 24.0, inner.top())
            } else {
                (inner.left(), pic.bottom() + 24.0)
            };
            let w = inner.right() - x;
            y += text(
                ui.painter(),
                pos2(x, y),
                title,
                spec(bold(28.0), pal.text, w, if small { 1 } else { 3 }, 38.0),
            )
            .y + 12.0;
            y += text(
                ui.painter(),
                pos2(x, y),
                by,
                spec(medium(14.0), pal.text, w, 1, 20.0),
            )
            .y + 4.0;
            y += text(
                ui.painter(),
                pos2(x, y),
                facts,
                spec(regular(12.0), pal.sub, w, 1, 18.0),
            )
            .y + 16.0;
            if !videos.is_empty() {
                let half = pill_width(ui, true, "Play all");
                if pill(
                    ui,
                    pos2(x, y),
                    Some(ICON_PLAY_ARROW),
                    "Play all",
                    Tone::Strong,
                    &pal,
                )
                .clicked()
                {
                    play_all(app, false);
                }
                if pill(
                    ui,
                    pos2(x + half + 8.0, y),
                    Some(ICON_SHUFFLE),
                    "Shuffle",
                    Tone::Soft,
                    &pal,
                )
                .clicked()
                {
                    play_all(app, true);
                }
                y += 48.0;
            }
            if !videos.is_empty() {
                let folder = crate::downloads::clean_name(title);
                let already = app.downloads.library.saved_in_folder(&folder, videos);
                let missing = videos.len().saturating_sub(already);
                let (ic, label) = if already == 0 {
                    (ICON_DOWNLOAD, "Download all".to_string())
                } else if missing > 0 {
                    (ICON_DOWNLOAD, format!("Download new ({missing})"))
                } else {
                    (ICON_DOWNLOAD_DONE, "Downloaded".to_string())
                };
                if pill(ui, pos2(x, y), Some(ic), &label, Tone::Soft, &pal).clicked() {
                    app.acts
                        .push(Act::Download(videos.to_vec(), title.to_string()));
                }
                y += 48.0;
            }
            if let Some(id) = mine.filter(|i| *i != "later" && *i != "liked") {
                let rw = pill_width(ui, true, "Rename");
                if pill(
                    ui,
                    pos2(x, y),
                    Some(ICON_EDIT.outlined()),
                    "Rename",
                    Tone::Soft,
                    &pal,
                )
                .clicked()
                {
                    app.acts.push(Act::RenameList(id.into(), title.into()));
                }
                if pill(
                    ui,
                    pos2(x + rw + 8.0, y),
                    Some(ICON_DELETE.outlined()),
                    "Delete",
                    Tone::Soft,
                    &pal,
                )
                .clicked()
                {
                    app.acts.push(Act::DeleteList(id.into()));
                }
                y += 48.0;
            } else if mine.is_none() && !videos.is_empty() {
                match app.store.find_list_by_name(title) {
                    None => {
                        if pill(
                            ui,
                            pos2(x, y),
                            Some(ICON_PLAYLIST_ADD.outlined()),
                            "Save to my playlists",
                            Tone::Soft,
                            &pal,
                        )
                        .clicked()
                        {
                            app.acts
                                .push(Act::SaveRemotePlaylist(title.into(), videos.to_vec()));
                        }
                    }
                    Some(existing) => {
                        let missing = videos
                            .iter()
                            .filter(|v| !existing.videos.iter().any(|x| x.id == v.id))
                            .count();
                        if missing > 0 {
                            let label = format!("Sync {missing} new");
                            if pill(
                                ui,
                                pos2(x, y),
                                Some(ICON_PLAYLIST_ADD.outlined()),
                                &label,
                                Tone::Soft,
                                &pal,
                            )
                            .clicked()
                            {
                                app.acts
                                    .push(Act::SaveRemotePlaylist(title.into(), videos.to_vec()));
                            }
                        } else if pill(
                            ui,
                            pos2(x, y),
                            Some(ICON_PLAYLIST_ADD_CHECK),
                            "Saved to playlists",
                            Tone::Soft,
                            &pal,
                        )
                        .clicked()
                        {
                            app.acts.push(Act::Go(Route::List(existing.id.clone())));
                        }
                    }
                }
                y += 48.0;
            }
            let rows = ((inner.bottom() - y) / 20.0).max(0.0) as usize;
            if rows > 0 && !desc.is_empty() {
                text(
                    ui.painter(),
                    pos2(x, y),
                    desc,
                    spec(regular(13.0), pal.sub, w, rows, 20.0),
                );
            }
        };
        let body = if wide {
            let r = Rect::from_min_max(
                view.min + vec2(24.0, 24.0),
                pos2(view.left() + 24.0 + 360.0, view.bottom() - 24.0),
            );
            cover(self, ui, r);
            Rect::from_min_max(pos2(r.right(), view.top()), view.max)
        } else {
            view
        };
        let mut c = ui.new_child(UiBuilder::new().max_rect(body).id_salt("list-body"));
        c.set_clip_rect(body.intersect(ui.clip_rect()));
        self.scroll(&mut c, |app, ui| {
            ui.add_space(24.0);
            if !wide {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 240.0), Sense::hover());
                cover(app, ui, r);
                ui.add_space(16.0);
            }
            if videos.is_empty() {
                notice(
                    ui,
                    &cx!(app),
                    ICON_PLAYLIST_ADD.outlined(),
                    "No videos here yet",
                    "Use the three dots on any video to add it.",
                    None,
                );
                return;
            }
            // Search and sort controls inside playlists.
            let sort_labels = [
                "Custom order",
                "Date added",
                "Duration",
                "Publish date",
                "Title",
            ];
            let (sr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
            let sw = (sr.width() - 180.0).clamp(160.0, 280.0);
            {
                let mut sc = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(sr.min, vec2(sw, 44.0)))
                        .id_salt("pl-search"),
                );
                text_field(
                    &mut sc,
                    &mut app.playlist_search,
                    "Search playlist",
                    sw,
                    &pal,
                );
            }
            let sort_btn = pill(
                ui,
                pos2(sr.left() + sw + 12.0, sr.top() + 4.0),
                Some(ICON_SORT),
                sort_labels[app.playlist_sort.min(sort_labels.len() - 1)],
                Tone::Soft,
                &pal,
            );
            dropdown(&sort_btn, 180.0, &pal, |ui| {
                for (si, lbl) in sort_labels.iter().enumerate() {
                    if menu_item(
                        ui,
                        (si == app.playlist_sort).then_some(ICON_CHECK),
                        lbl,
                        &pal,
                    ) {
                        app.playlist_sort = si;
                    }
                }
            });

            let q = app.playlist_search.trim().to_lowercase();
            let mut shown: Vec<Video> = videos
                .iter()
                .filter(|v| {
                    q.is_empty()
                        || v.title.to_lowercase().contains(&q)
                        || v.author.to_lowercase().contains(&q)
                        || mine == Some("later")
                            && app
                                .store
                                .data
                                .notes
                                .iter()
                                .any(|n| n.video == v.id && n.text.to_lowercase().contains(&q))
                })
                .cloned()
                .collect();
            match app.playlist_sort {
                1 => shown.reverse(),
                2 => shown.sort_by_key(|v| std::cmp::Reverse(v.length)),
                3 => shown.sort_by_key(|v| std::cmp::Reverse(v.published)),
                4 => shown.sort_by_key(|v| v.title.to_lowercase()),
                _ => {}
            }
            let can_reorder = mine.is_some_and(|m| m != "later" && m != "liked")
                && app.playlist_sort == 0
                && q.is_empty();
            if let Some(lid) = mine {
                if !can_reorder && app.playlist_drag.as_ref().is_some_and(|(d, _)| d == lid) {
                    app.playlist_drag = None;
                }
            }
            let dragging_here = can_reorder
                && mine.is_some_and(|lid| {
                    app.playlist_drag
                        .as_ref()
                        .is_some_and(|(dlid, _)| dlid == lid)
                });
            let mut row_rects: Vec<(usize, Rect)> = Vec::new();
            let mut list_rect: Option<Rect> = None;
            for (i, v) in shown.iter().enumerate() {
                // Notes stand under their video, so the row is as tall as they need.
                let notes = if mine == Some("later") {
                    app.store.notes_of(&v.id)
                } else {
                    Vec::new()
                };
                let notes_w = ui.available_width() - 40.0 - 172.0 - 8.0;
                // Several are folded into one line, which fits beside the picture. A search
                // that found one of them shows them.
                let many = notes.len() > 1;
                let fold = egui::Id::unique(("notes-open", &v.id));
                let found =
                    !q.is_empty() && notes.iter().any(|n| n.text.to_lowercase().contains(&q));
                let open = many && (found || ui.ctx().data(|d| d.get_temp(fold)).unwrap_or(false));
                let notes_h = match notes.len() {
                    0 => 0.0,
                    1 => crate::notes::height(ui, &notes, notes_w, 3, &pal),
                    _ if open => crate::notes::height(ui, &notes, notes_w, 3, &pal) + 12.0,
                    _ => 0.0,
                };
                let extra = if many {
                    notes_h
                } else {
                    (notes_h - 30.0).max(0.0)
                };
                let extra = if notes.is_empty() {
                    0.0
                } else {
                    crate::motion::glide(ui.ctx(), fold, extra)
                };
                let (r, _) = ui
                    .allocate_exact_size(vec2(ui.available_width(), 106.0 + extra), Sense::hover());
                list_rect = Some(match list_rect {
                    Some(prev) => prev.union(r),
                    None => r,
                });
                if can_reorder {
                    row_rects.push((i, r));
                }
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let back = ui.interact(r, ui.scope_id().with(("li", i)), Sense::hover());
                let is_dragged_row = dragging_here
                    && app
                        .playlist_drag
                        .as_ref()
                        .is_some_and(|(_, from)| *from == i);
                if is_dragged_row || (!dragging_here && back.contains_pointer()) {
                    ui.painter().rect_filled(r, round(12.0), pal.fill);
                }
                if let (true, Some(lid)) = (can_reorder, mine) {
                    let handle_rect = Rect::from_min_max(r.min, pos2(r.left() + 40.0, r.bottom()));
                    let handle = ui.interact(
                        handle_rect,
                        ui.scope_id().with(("pl-drag", i)),
                        Sense::drag(),
                    );
                    let active = is_dragged_row || handle.dragged();
                    let handle = handle.on_hover_cursor(if active {
                        egui::CursorIcon::Grabbing
                    } else {
                        egui::CursorIcon::Grab
                    });
                    if handle.drag_started() {
                        app.playlist_drag = Some((lid.to_string(), i));
                    }
                    let ic_color = if active || handle.hovered() {
                        pal.text
                    } else {
                        pal.sub
                    };
                    icon(
                        ui.painter(),
                        pos2(r.left() + 12.0, r.top() + 53.0),
                        ICON_DRAG_INDICATOR,
                        18.0,
                        ic_color,
                    );
                    ui.painter().text(
                        pos2(r.left() + 29.0, r.top() + 53.0),
                        egui::Align2::CENTER_CENTER,
                        i + 1,
                        regular(12.0),
                        pal.sub,
                    );
                } else {
                    ui.painter().text(
                        pos2(r.left() + 20.0, r.top() + 53.0),
                        egui::Align2::CENTER_CENTER,
                        i + 1,
                        regular(14.0),
                        pal.sub,
                    );
                }
                let mut row = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_max(r.min + vec2(40.0, 8.0), r.max))
                        .id_salt(("list-row", i)),
                );
                let pressed = video_row(&mut row, &mut cx!(app), v, 160.0, mine, false);
                if !notes.is_empty() {
                    // In line with the title, and with the lower edge of the picture.
                    let x = r.left() + 40.0 + 176.0;
                    let mut at = pos2(x - 4.0, r.top() + 72.0);
                    if many {
                        let line = pos2(x, r.top() + 98.0 - crate::notes::FOLD);
                        if crate::notes::fold_line(
                            ui,
                            &v.id,
                            &notes,
                            line,
                            notes_w - 12.0,
                            open,
                            &pal,
                        ) {
                            ui.ctx().data_mut(|d| d.insert_temp(fold, !open));
                        }
                        at.y = r.top() + 104.0;
                    }
                    let mut c =
                        ui.new_child(UiBuilder::new().max_rect(r).id_salt(("list-notes", i)));
                    c.set_clip_rect(r.intersect(ui.clip_rect()));
                    // While it folds they are still there, until the row is small again.
                    let shows = !many || extra > 1.0;
                    let pressed = shows
                        .then(|| crate::notes::rows(&c, &notes, at, notes_w, 3, &pal))
                        .flatten();
                    if let Some(p) = pressed {
                        app.note_pressed(v, p);
                        continue;
                    }
                }
                if !dragging_here {
                    link(&pressed, &pal, &mut app.acts, &v.title, || Act::Play {
                        video: v.clone(),
                        queue: shown.clone(),
                        title: title.into(),
                        start: None,
                    });
                }
            }
            if app.playlist_drag.is_some() {
                app.no_swipe_rects.push(view);
            }
            if let (true, Some(lid)) = (can_reorder, mine) {
                let release = if let Some((ref dlid, from)) = app.playlist_drag {
                    if dlid == lid {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        let drop_slot = ui
                            .ctx()
                            .input(|inp| inp.pointer.interact_pos())
                            .map(|p| {
                                row_rects
                                    .iter()
                                    .find(|(_, rr)| p.y < rr.center().y)
                                    .map(|(idx, _)| *idx)
                                    .unwrap_or(shown.len())
                            })
                            .unwrap_or(from);
                        if let Some(outer) = list_rect {
                            let y = if drop_slot < shown.len() {
                                row_rects
                                    .iter()
                                    .find(|(idx, _)| *idx == drop_slot)
                                    .map(|(_, rr)| rr.top())
                                    .unwrap_or(outer.top())
                            } else {
                                row_rects
                                    .last()
                                    .map(|(_, rr)| rr.bottom())
                                    .unwrap_or(outer.bottom())
                            };
                            let stroke = Stroke::new(2.5, pal.link);
                            let x0 = outer.left() + 4.0;
                            let x1 = outer.right() - 4.0;
                            ui.painter()
                                .line_segment([pos2(x0, y), pos2(x1, y)], stroke);
                            ui.painter().circle_filled(pos2(x0, y), 4.0, pal.link);
                            ui.painter().circle_filled(pos2(x1, y), 4.0, pal.link);
                        }
                        if !ui.ctx().input(|inp| inp.pointer.any_down()) {
                            let target = if drop_slot > from {
                                drop_slot - 1
                            } else {
                                drop_slot
                            };
                            if target != from {
                                app.acts
                                    .push(Act::ReorderInList(lid.to_string(), from, target));
                            }
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };
                if release {
                    app.playlist_drag = None;
                }
            }
        });
    }
}
