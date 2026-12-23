//! A playlist, from the server or the person's own.

use super::{failed, field_in, holds};
use crate::api::*;
use crate::app::{cx, App};
use crate::store::{List, Note};
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Pos2, Rect, Sense, Stroke, Ui, UiBuilder};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

const SORTS: [&str; 5] = [
    "Custom order",
    "Date added",
    "Duration",
    "Publish date",
    "Title",
];

/// How tall a row is without notes, and where its middle is.
const ROW: f32 = 106.0;
const MIDDLE: f32 = 53.0;

/// What the page of a playlist shows.
struct Sheet<'a> {
    title: &'a str,
    by: &'a str,
    facts: &'a str,
    desc: &'a str,
    /// Its id, when it is one of the person's own.
    mine: Option<&'a str>,
    videos: &'a [Video],
}

impl<'a> Sheet<'a> {
    fn is_later(&self) -> bool {
        self.mine == Some("later")
    }

    /// The id of a playlist the person made, which can be renamed and put in another order.
    /// "Watch later" and "Liked videos" can't.
    fn made(&self) -> Option<&'a str> {
        self.mine.filter(|id| *id != "later" && *id != "liked")
    }

    fn play(&self, shuffled: bool) -> Option<Act> {
        let mut queue = self.videos.to_vec();
        if shuffled {
            shuffle(&mut queue, now_ms() as u64);
        }
        Some(Act::Play {
            video: queue.first()?.clone(),
            queue,
            title: self.title.into(),
            start: None,
        })
    }
}

/// The videos that are listed after searching and sorting, and what can be done with them.
struct Rows {
    videos: Vec<Video>,
    /// What is searched for, in small letters.
    find: String,
    /// The id of the list when its rows can be dragged.
    movable: Option<String>,
    /// One of them is being dragged.
    dragging: bool,
}

/// The notes of one row, and the room they take.
struct RowNotes {
    all: Vec<Note>,
    width: f32,
    /// How much taller they make the row at this moment.
    extra: f32,
    /// Remembers whether they are folded out.
    fold: egui::Id,
    open: bool,
}

impl RowNotes {
    /// Several are folded into one line, which fits beside the picture.
    fn many(&self) -> bool {
        self.all.len() > 1
    }
}

/// Mixes the order (Fisher-Yates with a small generator, which `seed` starts).
fn shuffle<T>(list: &mut [T], seed: u64) {
    let mut s = seed | 1;
    for i in (1..list.len()).rev() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        list.swap(i, (s % (i as u64 + 1)) as usize);
    }
}

fn facts_of(p: &Playlist) -> String {
    let views = if p.views > 0 {
        format!("{} views", short(p.views))
    } else {
        String::new()
    };
    join_dots(&[count(p.count.max(0) as usize, "video"), views])
}

/// What the button for saving all videos says, when `saved` of them are there already.
fn download_label(all: usize, saved: usize) -> (MaterialIcon, String) {
    match (saved, all.saturating_sub(saved)) {
        (0, _) => (ICON_DOWNLOAD, "Download all".into()),
        (_, 0) => (ICON_DOWNLOAD_DONE, "Downloaded".into()),
        (_, missing) => (ICON_DOWNLOAD, format!("Download new ({missing})")),
    }
}

/// Whether somebody else's playlist is among the person's own.
#[derive(Debug, PartialEq)]
enum Copied {
    No,
    /// It is, but this many videos are new.
    Behind(usize),
    /// It is, under this id.
    Yes(String),
}

fn copied(own: Option<&List>, videos: &[Video]) -> Copied {
    let Some(own) = own else { return Copied::No };
    let has = |v: &&Video| own.videos.iter().any(|x| x.id == v.id);
    match videos.len() - videos.iter().filter(has).count() {
        0 => Copied::Yes(own.id.clone()),
        new => Copied::Behind(new),
    }
}

/// Puts videos in the order chosen from `SORTS`; they come in the order of the list.
fn arrange(videos: &mut [Video], sort: usize) {
    match sort {
        1 => videos.reverse(),
        2 => videos.sort_by_key(|v| std::cmp::Reverse(v.length)),
        3 => videos.sort_by_key(|v| std::cmp::Reverse(v.published)),
        4 => videos.sort_by_key(|v| v.title.to_lowercase()),
        _ => {}
    }
}

/// How much taller notes of this height make a row. One note begins beside the picture.
fn extra_for(notes: usize, open: bool, height: f32) -> f32 {
    match notes {
        0 => 0.0,
        1 => (height - 30.0).max(0.0),
        _ if open => height + 12.0,
        _ => 0.0,
    }
}

/// Before which row something let go at this height lands; after the last one is `rows.len()`.
fn slot_at(y: f32, rows: &[Rect]) -> usize {
    let below = rows.iter().position(|r| y < r.center().y);
    below.unwrap_or(rows.len())
}

/// Where the line that shows this slot goes.
fn slot_line(slot: usize, rows: &[Rect]) -> Option<f32> {
    match rows.get(slot) {
        Some(r) => Some(r.top()),
        None => rows.last().map(|r| r.bottom()),
    }
}

/// The new place of a row dragged into a slot, if that is another one. The rows after it have
/// moved up by one when it is put back.
fn moved(from: usize, slot: usize) -> Option<usize> {
    let to = if slot > from { slot - 1 } else { slot };
    (to != from).then_some(to)
}

/// Where the parts of the cover go.
#[derive(Debug, PartialEq)]
struct CoverPlan {
    picture: Rect,
    words: Pos2,
    /// How wide the words may be, and how many lines the title may have.
    width: f32,
    title_lines: usize,
}

/// A tall cover has its words under the picture, a low one beside it.
fn plan_cover(r: Rect) -> CoverPlan {
    let inner = r.shrink(24.0);
    let low = r.height() < 300.0;
    let w = if low {
        (inner.height() * 16.0 / 9.0).min(inner.width() * 0.45)
    } else {
        inner.width()
    };
    let picture = Rect::from_min_size(inner.min, vec2(w, w * 9.0 / 16.0));
    let words = if low {
        pos2(picture.right() + 24.0, inner.top())
    } else {
        pos2(inner.left(), picture.bottom() + 24.0)
    };
    CoverPlan {
        picture,
        words,
        width: inner.right() - words.x,
        title_lines: if low { 1 } else { 3 },
    }
}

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
                self.list_page(
                    ui,
                    &Sheet {
                        title: &p.title,
                        by: &p.author,
                        facts: &facts_of(&p),
                        desc: &p.desc,
                        mine: None,
                        videos: &p.videos,
                    },
                );
            }
            Load::Failed(e) => {
                let e = e.clone();
                self.scroll(ui, |app, ui| {
                    ui.add_space(60.0);
                    if failed(ui, &cx!(app), "This playlist didn't load", &e) {
                        app.acts.push(Act::Reload);
                    }
                });
            }
            _ => spinner(ui, ui.max_rect().center(), 24.0, self.pal.sub),
        }
    }

    pub(super) fn saved_list(&mut self, ui: &mut Ui, title: &str, id: &str, videos: Vec<Video>) {
        self.list_page(
            ui,
            &Sheet {
                title,
                by: "On this computer",
                facts: &count(videos.len(), "video"),
                desc: "",
                mine: Some(id),
                videos: &videos,
            },
        );
    }

    /// A playlist: its cover on the left, its videos on the right.
    fn list_page(&mut self, ui: &mut Ui, sheet: &Sheet) {
        let view = ui.max_rect();
        let wide = view.width() > 900.0;
        let body = if wide {
            let r = Rect::from_min_max(
                view.min + vec2(24.0, 24.0),
                pos2(view.left() + 24.0 + 360.0, view.bottom() - 24.0),
            );
            self.list_cover(ui, r, sheet);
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
                app.list_cover(ui, r, sheet);
                ui.add_space(16.0);
            }
            if sheet.videos.is_empty() {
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
            app.list_tools(ui);
            app.list_rows(ui, sheet, view);
        });
    }

    fn list_cover(&mut self, ui: &mut Ui, r: Rect, sheet: &Sheet) {
        let pal = self.pal;
        let plan = plan_cover(r);
        ui.painter().rect_filled(r, round(16.0), pal.card);
        ui.painter()
            .rect_filled(plan.picture, round(12.0), pal.skeleton);
        let first = sheet
            .videos
            .first()
            .map(|v| thumb_url(&self.api.base(), &v.id))
            .unwrap_or_default();
        if let Some(t) = self.img.get(&first, 720) {
            picture(ui, plan.picture, &t, round(12.0));
        } else if sheet.videos.is_empty() {
            let at = plan.picture.center();
            icon(ui.painter(), at, ICON_PLAYLIST_PLAY, 48.0, pal.sub);
        }
        let mut at = plan.words;
        let w = plan.width;
        for (words, look, gap) in [
            (
                sheet.title,
                spec(bold(28.0), pal.text, w, plan.title_lines, 38.0),
                12.0,
            ),
            (sheet.by, spec(medium(14.0), pal.text, w, 1, 20.0), 4.0),
            (sheet.facts, spec(regular(12.0), pal.sub, w, 1, 18.0), 16.0),
        ] {
            at.y += text(ui.painter(), at, words, look).y + gap;
        }
        at.y = self.cover_buttons(ui, at, sheet);
        let bottom = r.shrink(24.0).bottom();
        let lines = ((bottom - at.y) / 20.0).max(0.0) as usize;
        if lines > 0 && !sheet.desc.is_empty() {
            let look = spec(regular(13.0), pal.sub, w, lines, 20.0);
            text(ui.painter(), at, sheet.desc, look);
        }
    }

    /// The buttons on the cover, up to two beside each other. Says where they end.
    fn cover_buttons(&mut self, ui: &Ui, at: Pos2, sheet: &Sheet) -> f32 {
        let pal = self.pal;
        let press = |at: Pos2, ic: MaterialIcon, label: &str, tone: Tone| {
            pill(ui, at, Some(ic), label, tone, &pal).clicked()
        };
        let beside = |at: Pos2, label: &str| at + vec2(pill_width(ui, true, label) + 8.0, 0.0);
        let soft = Tone::Soft;
        let title = sheet.title;
        let all = || sheet.videos.to_vec();
        let mut at = at;
        if !sheet.videos.is_empty() {
            if press(at, ICON_PLAY_ARROW, "Play all", Tone::Strong) {
                self.acts.extend(sheet.play(false));
            }
            if press(beside(at, "Play all"), ICON_SHUFFLE, "Shuffle", soft) {
                self.acts.extend(sheet.play(true));
            }
            at.y += 48.0;
            let folder = crate::downloads::clean_name(title);
            let library = &self.downloads.library;
            let saved = library.saved_in_folder(&folder, sheet.videos);
            let (ic, label) = download_label(sheet.videos.len(), saved);
            if press(at, ic, &label, soft) {
                self.acts.push(Act::Download(all(), title.into()));
            }
            at.y += 48.0;
        }
        if let Some(id) = sheet.made() {
            if press(at, ICON_EDIT.outlined(), "Rename", soft) {
                self.acts.push(Act::RenameList(id.into(), title.into()));
            }
            if press(beside(at, "Rename"), ICON_DELETE.outlined(), "Delete", soft) {
                self.acts.push(Act::DeleteList(id.into()));
            }
            at.y += 48.0;
        } else if sheet.mine.is_none() && !sheet.videos.is_empty() {
            let (ic, label, act) = match copied(self.store.find_list_by_name(title), sheet.videos) {
                Copied::Yes(id) => (
                    ICON_PLAYLIST_ADD_CHECK,
                    "Saved to playlists".to_string(),
                    Some(Act::Go(Route::List(id))),
                ),
                Copied::Behind(new) => (
                    ICON_PLAYLIST_ADD.outlined(),
                    format!("Sync {new} new"),
                    None,
                ),
                Copied::No => (
                    ICON_PLAYLIST_ADD.outlined(),
                    "Save to my playlists".to_string(),
                    None,
                ),
            };
            if press(at, ic, &label, soft) {
                let save = || Act::SaveRemotePlaylist(title.into(), all());
                self.acts.push(act.unwrap_or_else(save));
            }
            at.y += 48.0;
        }
        at.y
    }

    /// Searching and sorting within the playlist.
    fn list_tools(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
        let w = (r.width() - 180.0).clamp(160.0, 280.0);
        let typed = &mut self.list.search;
        field_in(ui, r.min, w, "pl-search", "Search playlist", typed, &pal);
        let on = self.list.sort.min(SORTS.len() - 1);
        let at = r.min + vec2(w + 12.0, 4.0);
        let button = pill(ui, at, Some(ICON_SORT), SORTS[on], Tone::Soft, &pal);
        dropdown(&button, 180.0, &pal, |ui| {
            for (i, label) in SORTS.iter().enumerate() {
                if menu_item(ui, (i == self.list.sort).then_some(ICON_CHECK), label, &pal) {
                    self.list.sort = i;
                }
            }
        });
    }

    fn list_rows(&mut self, ui: &mut Ui, sheet: &Sheet, view: Rect) {
        let find = self.list.search.trim().to_lowercase();
        let notes = &self.store.data.notes;
        let noted = |v: &Video| {
            let here = |n: &Note| n.video == v.id && n.text.to_lowercase().contains(&find);
            sheet.is_later() && notes.iter().any(here)
        };
        let mut videos: Vec<Video> = sheet
            .videos
            .iter()
            .filter(|v| holds(v, &find) || noted(v))
            .cloned()
            .collect();
        arrange(&mut videos, self.list.sort);
        // A place in the list only means something while all of it shows in its own order.
        let whole = self.list.sort == 0 && find.is_empty();
        let movable = sheet.made().filter(|_| whole);
        let dragged = self.list.drag.as_ref().map(|(id, _)| id.as_str());
        let here = dragged.is_some() && dragged == sheet.mine;
        if here && movable.is_none() {
            self.list.drag = None;
        }
        let rows = Rows {
            videos,
            find,
            movable: movable.map(str::to_string),
            dragging: here && movable.is_some(),
        };
        let places: Vec<Rect> = (0..rows.videos.len())
            .map(|i| self.list_row(ui, sheet, &rows, i))
            .collect();
        if self.list.drag.is_some() {
            self.moves.no_swipe_rects.push(view);
        }
        if let Some(id) = &rows.movable {
            self.list_drop(ui, id, &places);
        }
    }

    /// One video, with its place in the list before it and its notes below. Says where it is.
    fn list_row(&mut self, ui: &mut Ui, sheet: &Sheet, rows: &Rows, i: usize) -> Rect {
        let pal = self.pal;
        let v = &rows.videos[i];
        let notes = self.row_notes(ui, sheet, rows, v);
        let size = vec2(ui.available_width(), ROW + notes.extra);
        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
        if !ui.is_rect_visible(r) {
            return r;
        }
        let back = ui.interact(r, ui.scope_id().with(("li", i)), Sense::hover());
        let dragged = rows.dragging && self.list.drag.as_ref().is_some_and(|d| d.1 == i);
        if dragged || (!rows.dragging && back.contains_pointer()) {
            ui.painter().rect_filled(r, round(12.0), pal.fill);
        }
        match &rows.movable {
            Some(id) => self.drag_handle(ui, r, id, i, dragged),
            None => {
                let at = pos2(r.left() + 20.0, r.top() + MIDDLE);
                row_number(ui, at, i, regular(14.0), &pal);
            }
        }
        let mut row = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(r.min + vec2(40.0, 8.0), r.max))
                .id_salt(("list-row", i)),
        );
        let pressed = video_row(&mut row, &mut cx!(self), v, 160.0, sheet.mine, false);
        if let Some(p) = draw_notes(ui, r, i, v, &notes, &pal) {
            self.note_pressed(v, p);
        } else if !rows.dragging {
            link(&pressed, &pal, &mut self.acts, &v.title, || Act::Play {
                video: v.clone(),
                queue: rows.videos.clone(),
                title: sheet.title.into(),
                start: None,
            });
        }
        r
    }

    /// Notes stand under their video, so the row is as tall as they need.
    fn row_notes(&self, ui: &Ui, sheet: &Sheet, rows: &Rows, v: &Video) -> RowNotes {
        let all = if sheet.is_later() {
            self.store.notes_of(&v.id)
        } else {
            Vec::new()
        };
        let width = ui.available_width() - 40.0 - 172.0 - 8.0;
        let fold = egui::Id::unique(("notes-open", &v.id));
        // A search that found one of them shows them.
        let find = &rows.find;
        let found = !find.is_empty() && all.iter().any(|n| n.text.to_lowercase().contains(find));
        let unfolded = || ui.ctx().data(|d| d.get_temp(fold)).unwrap_or(false);
        let open = all.len() > 1 && (found || unfolded());
        let height = if all.len() == 1 || open {
            crate::notes::height(ui, &all, width, 3, &self.pal)
        } else {
            0.0
        };
        let extra = if all.is_empty() {
            0.0
        } else {
            let extra = extra_for(all.len(), open, height);
            crate::motion::glide(ui.ctx(), fold, extra)
        };
        RowNotes {
            all,
            width,
            extra,
            fold,
            open,
        }
    }

    /// Before a row that can be moved: what to take it by, and its place.
    fn drag_handle(&mut self, ui: &Ui, r: Rect, list: &str, i: usize, dragged: bool) {
        let pal = self.pal;
        let handle = ui.interact(
            Rect::from_min_max(r.min, pos2(r.left() + 40.0, r.bottom())),
            ui.scope_id().with(("pl-drag", i)),
            Sense::drag(),
        );
        let active = dragged || handle.dragged();
        let handle = handle.on_hover_cursor(if active {
            egui::CursorIcon::Grabbing
        } else {
            egui::CursorIcon::Grab
        });
        if handle.drag_started() {
            self.list.drag = Some((list.to_string(), i));
        }
        let ink = if active || handle.hovered() {
            pal.text
        } else {
            pal.sub
        };
        let at = pos2(r.left() + 12.0, r.top() + MIDDLE);
        icon(ui.painter(), at, ICON_DRAG_INDICATOR, 18.0, ink);
        let at = pos2(r.left() + 29.0, r.top() + MIDDLE);
        row_number(ui, at, i, regular(12.0), &pal);
    }

    /// Shows where the dragged row would land, and puts it there when it is let go.
    fn list_drop(&mut self, ui: &Ui, list: &str, places: &[Rect]) {
        let Some((_, from)) = self.list.drag.as_ref().filter(|(id, _)| id == list) else {
            return;
        };
        let from = *from;
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let pointer = ui.ctx().input(|i| i.pointer.interact_pos());
        let slot = pointer.map_or(from, |p| slot_at(p.y, places));
        if let (Some(y), Some(row)) = (slot_line(slot, places), places.first()) {
            let color = self.pal.link;
            let ends = [pos2(row.left() + 4.0, y), pos2(row.right() - 4.0, y)];
            ui.painter().line_segment(ends, Stroke::new(2.5, color));
            for end in ends {
                ui.painter().circle_filled(end, 4.0, color);
            }
        }
        if !ui.ctx().input(|i| i.pointer.any_down()) {
            if let Some(to) = moved(from, slot) {
                self.acts
                    .push(Act::ReorderInList(list.to_string(), from, to));
            }
            self.list.drag = None;
        }
    }
}

fn row_number(ui: &Ui, at: Pos2, i: usize, font: egui::FontId, pal: &Pal) {
    ui.painter()
        .text(at, egui::Align2::CENTER_CENTER, i + 1, font, pal.sub);
}

/// The notes under the video in row `i`; says what was pressed in them.
fn draw_notes(
    ui: &mut Ui,
    r: Rect,
    i: usize,
    v: &Video,
    notes: &RowNotes,
    pal: &Pal,
) -> Option<crate::notes::Pressed> {
    if notes.all.is_empty() {
        return None;
    }
    // In line with the title, and with the lower edge of the picture.
    let x = r.left() + 40.0 + 176.0;
    let mut at = pos2(x - 4.0, r.top() + 72.0);
    if notes.many() {
        let line = pos2(x, r.top() + 98.0 - crate::notes::FOLD);
        let w = notes.width - 12.0;
        if crate::notes::fold_line(ui, &v.id, &notes.all, line, w, notes.open, pal) {
            ui.ctx()
                .data_mut(|d| d.insert_temp(notes.fold, !notes.open));
        }
        at.y = r.top() + 104.0;
    }
    let mut c = ui.new_child(UiBuilder::new().max_rect(r).id_salt(("list-notes", i)));
    c.set_clip_rect(r.intersect(ui.clip_rect()));
    // While it folds they are still there, until the row is small again.
    let shows = !notes.many() || notes.extra > 1.0;
    shows
        .then(|| crate::notes::rows(&c, &notes.all, at, notes.width, 3, pal))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, title: &str, length: i64, published: i64) -> Video {
        Video {
            id: id.into(),
            title: title.into(),
            length,
            published,
            ..Default::default()
        }
    }

    fn ids(videos: &[Video]) -> String {
        videos.iter().map(|v| v.id.as_str()).collect()
    }

    /// Three rows of 100 below each other.
    fn rows() -> Vec<Rect> {
        (0..3)
            .map(|i| Rect::from_min_size(pos2(0.0, i as f32 * 100.0), vec2(500.0, 100.0)))
            .collect()
    }

    #[test]
    fn videos_are_put_in_the_chosen_order() {
        let list = [
            video("a", "zebra", 10, 300),
            video("b", "Apple", 30, 100),
            video("c", "mango", 20, 200),
        ];
        let sorted = |sort: usize| {
            let mut l = list.to_vec();
            arrange(&mut l, sort);
            ids(&l)
        };
        assert_eq!(sorted(0), "abc");
        assert_eq!(sorted(1), "cba");
        assert_eq!(sorted(2), "bca");
        assert_eq!(sorted(3), "acb");
        assert_eq!(sorted(4), "bca", "capital letters make no difference");
        assert_eq!(sorted(99), "abc", "an order that doesn't exist");
    }

    #[test]
    fn shuffling_keeps_every_video_once() {
        for seed in [0, 1, 7, u64::MAX] {
            let mut l: Vec<u32> = (0..50).collect();
            shuffle(&mut l, seed);
            assert_ne!(l, (0..50).collect::<Vec<_>>(), "{seed}");
            l.sort_unstable();
            assert_eq!(l, (0..50).collect::<Vec<_>>(), "{seed}");
        }
        shuffle::<u32>(&mut [], 3);
        let mut one = [1];
        shuffle(&mut one, 3);
        assert_eq!(one, [1]);
    }

    #[test]
    fn a_dragged_row_lands_where_the_line_was() {
        let rows = rows();
        // Above the middle of a row is before it, below the middle after it.
        assert_eq!(slot_at(-50.0, &rows), 0);
        assert_eq!(slot_at(149.0, &rows), 1);
        assert_eq!(slot_at(151.0, &rows), 2);
        assert_eq!(slot_at(9000.0, &rows), 3);
        assert_eq!(slot_line(1, &rows), Some(100.0));
        assert_eq!(slot_line(3, &rows), Some(300.0));
        assert_eq!(slot_line(0, &[]), None);
    }

    #[test]
    fn a_row_let_go_beside_itself_stays() {
        assert_eq!(moved(1, 1), None);
        assert_eq!(moved(1, 2), None);
        assert_eq!(moved(1, 0), Some(0));
        assert_eq!(moved(0, 3), Some(2), "to the very end");
        assert_eq!(moved(2, 0), Some(0));
        // The same as taking it out and putting it back in.
        let mut l = vec!['a', 'b', 'c', 'd'];
        let row = l.remove(0);
        l.insert(moved(0, 2).unwrap(), row);
        assert_eq!(l, ['b', 'a', 'c', 'd']);
    }

    #[test]
    fn only_playlists_the_person_made_can_be_changed() {
        let made = |mine| {
            Sheet {
                title: "",
                by: "",
                facts: "",
                desc: "",
                mine,
                videos: &[],
            }
            .made()
        };
        assert_eq!(made(Some("L1")), Some("L1"));
        for other in [Some("later"), Some("liked"), None] {
            assert_eq!(made(other), None);
        }
    }

    #[test]
    fn an_empty_playlist_plays_nothing() {
        let mut sheet = Sheet {
            title: "Trip",
            by: "",
            facts: "",
            desc: "",
            mine: None,
            videos: &[],
        };
        assert!(sheet.play(false).is_none() && sheet.play(true).is_none());
        let videos = [video("a", "", 0, 0), video("b", "", 0, 0)];
        sheet.videos = &videos;
        let Some(Act::Play {
            video,
            queue,
            title,
            start,
        }) = sheet.play(false)
        else {
            panic!("nothing plays");
        };
        assert_eq!((video.id.as_str(), ids(&queue).as_str()), ("a", "ab"));
        assert_eq!((title.as_str(), start), ("Trip", None));
    }

    #[test]
    fn the_download_button_says_what_is_missing() {
        let says = |all, saved| download_label(all, saved).1;
        assert_eq!(says(5, 0), "Download all");
        assert_eq!(says(5, 3), "Download new (2)");
        assert_eq!(says(5, 5), "Downloaded");
        // The same video twice in a list.
        assert_eq!(says(5, 6), "Downloaded");
    }

    #[test]
    fn a_saved_copy_knows_what_is_new() {
        let theirs = [video("a", "", 0, 0), video("b", "", 0, 0)];
        assert_eq!(copied(None, &theirs), Copied::No);
        let mut own = List {
            id: "L1".into(),
            videos: vec![video("b", "", 0, 0), video("x", "", 0, 0)],
            ..Default::default()
        };
        assert_eq!(copied(Some(&own), &theirs), Copied::Behind(1));
        own.videos.push(video("a", "", 0, 0));
        assert_eq!(copied(Some(&own), &theirs), Copied::Yes("L1".into()));
    }

    #[test]
    fn a_playlist_says_how_long_and_how_popular_it_is() {
        let facts = |count, views| {
            facts_of(&Playlist {
                count,
                views,
                ..Default::default()
            })
        };
        assert_eq!(facts(1, 0), "1 video");
        assert_eq!(facts(12, 1000), "12 videos • 1K views");
        assert_eq!(facts(-1, -5), "0 videos", "the server doesn't know");
    }

    #[test]
    fn rows_grow_only_for_notes_that_show() {
        assert_eq!(extra_for(0, false, 50.0), 0.0);
        assert_eq!(extra_for(1, false, 30.0), 0.0, "fits beside the picture");
        assert_eq!(extra_for(1, false, 70.0), 40.0);
        assert_eq!(extra_for(3, false, 90.0), 0.0);
        assert_eq!(extra_for(3, true, 90.0), 102.0);
    }

    #[test]
    fn the_words_stay_on_the_cover() {
        let tall = Rect::from_min_size(pos2(24.0, 24.0), vec2(360.0, 800.0));
        let low = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 240.0));
        for r in [tall, low] {
            let p = plan_cover(r);
            assert!(r.contains_rect(p.picture) && r.contains(p.words));
            assert!(p.width > 100.0 && p.words.x + p.width <= r.right());
            assert!(!p.picture.contains(p.words));
        }
        assert!(plan_cover(tall).words.y > plan_cover(tall).picture.bottom());
        assert!(plan_cover(low).words.x > plan_cover(low).picture.right());
    }
}
