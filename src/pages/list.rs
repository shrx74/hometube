//! A playlist, from the server or the person's own.

use super::{failed, field_in, holds};
use crate::api::*;
use crate::app::{cx, App, Entry};
use crate::store::{List, Note, Store};
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Pos2, Rect, Sense, Stroke, Ui, UiBuilder};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;
use std::collections::HashSet;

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

/// What the page of a playlist shows. Its videos stay where they are, see `videos_of`.
struct Sheet {
    title: String,
    by: String,
    facts: String,
    desc: String,
    /// Its id, when it is one of the person's own.
    mine: Option<String>,
}

impl Sheet {
    fn is_later(&self) -> bool {
        self.mine.as_deref() == Some("later")
    }

    /// The id of a playlist the person made, which can be renamed and put in another order.
    /// "Watch later" and "Liked videos" can't.
    fn made(&self) -> Option<&str> {
        self.mine
            .as_deref()
            .filter(|id| *id != "later" && *id != "liked")
    }

    fn play(&self, videos: &[Video], shuffled: bool) -> Option<Act> {
        let mut queue = videos.to_vec();
        if shuffled {
            shuffle(&mut queue, now_ms() as u64);
        }
        Some(Act::Play {
            video: queue.first()?.clone(),
            queue,
            title: self.title.clone(),
            start: None,
        })
    }
}

/// The videos of one of the person's own playlists, or of the one from the server that is open.
/// They can be thousands, so they are only looked at, not copied for every picture.
fn videos_of<'a>(store: &'a Store, open: &'a Entry, mine: Option<&str>) -> &'a [Video] {
    let data = &store.data;
    match mine {
        None => open.playlist.ready().map_or(&[], |p| &p.videos),
        Some("later") => &data.later,
        Some("liked") => &data.liked,
        Some(id) => data
            .lists
            .iter()
            .find(|l| l.id == id)
            .map_or(&[], |l| &l.videos),
    }
}

/// The videos that are listed after searching and sorting, and what can be done with them.
struct Rows {
    /// Their places in the playlist, in the order they are listed.
    order: Vec<usize>,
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

fn facts_of(p: &Playlist) -> String {
    let views = if p.views > 0 {
        viewed(p.views, short(p.views))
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
    let there: HashSet<&str> = own.videos.iter().map(|v| &*v.id).collect();
    let has = |v: &&Video| there.contains(&*v.id);
    match videos.len() - videos.iter().filter(has).count() {
        0 => Copied::Yes(own.id.clone()),
        new => Copied::Behind(new),
    }
}

/// Puts some of these videos in the order chosen from `SORTS`; they come in the order of the list.
fn arrange(order: &mut [usize], videos: &[Video], sort: usize) {
    match sort {
        1 => order.reverse(),
        2 => order.sort_by_key(|i| std::cmp::Reverse(videos[*i].length)),
        3 => order.sort_by_key(|i| std::cmp::Reverse(videos[*i].published)),
        4 => order.sort_by_cached_key(|i| videos[*i].title.to_lowercase()),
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

/// Where the arrows move a row to: one place up or down, if there is one.
fn next_to(from: usize, steps: i32, count: usize) -> Option<usize> {
    let to = from.checked_add_signed(steps.signum() as isize)?;
    (to != from && to < count).then_some(to)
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

/// One of the buttons on the cover, and what it does.
struct Button {
    ic: MaterialIcon,
    label: String,
    does: Does,
}

enum Does {
    Play,
    Shuffle,
    Download,
    Rename(String),
    Delete(String),
    /// Goes to the person's own copy with this id.
    Open(String),
    Copy,
}

/// Where buttons this wide go: beside each other as long as there is room.
fn button_rows(widths: &[f32], from: Pos2, width: f32) -> Vec<Pos2> {
    let mut places = flow(from, width, 8.0, widths);
    for p in &mut places {
        // They are higher than the chips that flow like this.
        p.y = from.y + (p.y - from.y) * 1.1;
    }
    places
}

/// The same with playing, downloading and the rest in lines of their own.
fn button_groups(all: &[Button], widths: &[f32], from: Pos2, width: f32) -> Vec<Pos2> {
    let group = |b: &Button| match b.does {
        Does::Play | Does::Shuffle => 0,
        Does::Download => 1,
        _ => 2,
    };
    let (mut at, mut out) = (from, Vec::new());
    for g in 0..3 {
        let here = all.iter().zip(widths).filter(|(b, _)| group(b) == g);
        let here: Vec<f32> = here.map(|(_, w)| *w).collect();
        out.extend(button_rows(&here, at, width));
        if !here.is_empty() {
            at.y = out.last().map_or(at.y, |p| p.y) + 48.0;
        }
    }
    out
}

fn button_widths(ui: &Ui, all: &[Button]) -> Vec<f32> {
    let width = |b: &Button| pill_width(ui, true, &b.label);
    all.iter().map(width).collect()
}

/// How high the cover is above the videos, without its buttons.
const LOW_COVER: f32 = 200.0;

/// How high the row for searching and sorting is.
const TOOLS: f32 = 52.0;

/// Where the parts of the page go: in a narrow window the cover is above the videos and goes
/// along with them.
struct PageParts {
    cover: Option<Rect>,
    body: Rect,
}

impl PageParts {
    fn new(view: Rect) -> Self {
        if view.width() <= 900.0 {
            return Self {
                cover: None,
                body: view,
            };
        }
        let cover = Rect::from_min_max(
            view.min + vec2(24.0, 24.0),
            pos2(view.left() + 24.0 + 360.0, view.bottom() - 24.0),
        );
        Self {
            cover: Some(cover),
            body: Rect::from_min_max(pos2(cover.right(), view.top()), view.max),
        }
    }
}

/// What a playlist without videos says. `mine`: its id, if it is one of the person's own.
fn when_empty(mine: Option<&str>) -> (MaterialIcon, &'static str, &'static str) {
    match mine {
        Some("later") => (
            ICON_SCHEDULE.outlined(),
            "Nothing to watch later yet",
            "Choose \"Save to Watch later\" in the three dots on any video.",
        ),
        Some("liked") => (
            ICON_THUMB_UP.outlined(),
            "No liked videos yet",
            "Press Like below a video, and it shows up here. Only you see that.",
        ),
        Some(_) => (
            ICON_PLAYLIST_ADD.outlined(),
            "No videos here yet",
            "Choose \"Save to playlist\" in the three dots on any video.",
        ),
        None => (
            ICON_PLAYLIST_PLAY,
            "This playlist is empty",
            "Whoever made it hasn't added a video, or they can't be seen from here.",
        ),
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
                let sheet = Sheet {
                    title: p.title.clone(),
                    by: p.author.clone(),
                    facts: facts_of(p),
                    desc: p.desc.clone(),
                    mine: None,
                };
                self.list_page(ui, &sheet);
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
            _ => self.waiting_list(ui),
        }
    }

    /// Grey shapes where the playlist will be.
    pub(super) fn waiting_list(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let page = PageParts::new(ui.max_rect());
        let cover = |ui: &Ui, r: Rect| {
            ui.painter().rect_filled(r, round(16.0), pal.card);
            let picture = plan_cover(r).picture;
            let tint = mix(waiting_tint(ui, &pal, r.min), pal.fill, 0.5);
            ui.painter().rect_filled(picture, round(12.0), tint);
        };
        if let Some(r) = page.cover {
            cover(ui, r);
        }
        let mut c = ui.new_child(UiBuilder::new().max_rect(page.body).id_salt("list-wait"));
        self.scroll(&mut c, |_, ui| {
            ui.add_space(24.0);
            if page.cover.is_none() {
                let size = vec2(ui.available_width(), LOW_COVER + 52.0);
                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                cover(ui, Rect::from_min_size(r.min, vec2(r.width(), LOW_COVER)));
                ui.add_space(16.0);
            }
            ui.add_space(TOOLS);
            for _ in 0..6 {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let tint = waiting_tint(ui, &pal, r.min);
                let at = r.min + vec2(40.0, 8.0);
                let picture = screen_at(at, 160.0);
                ui.painter().rect_filled(picture, round(8.0), tint);
                for (y, part) in [(2.0, 0.6), (30.0, 0.35)] {
                    let size = vec2((r.right() - picture.right() - 16.0) * part, 16.0);
                    let line = Rect::from_min_size(at + vec2(176.0, y), size);
                    ui.painter().rect_filled(line, round(4.0), tint);
                }
            }
        });
    }

    pub(super) fn saved_list(&mut self, ui: &mut Ui, title: String, id: &str) {
        let videos = videos_of(&self.store, &self.tabs.now, Some(id));
        if let Some(found) = self.names.look(ui.ctx(), &self.api, videos) {
            self.store.name_video(&found);
        }
        let videos = videos_of(&self.store, &self.tabs.now, Some(id));
        let sheet = Sheet {
            title,
            by: "On this computer".into(),
            facts: count(videos.len(), "video"),
            desc: String::new(),
            mine: Some(id.into()),
        };
        self.list_page(ui, &sheet);
    }

    /// The videos of the playlist on this page.
    fn listed(&self, sheet: &Sheet) -> &[Video] {
        videos_of(&self.store, &self.tabs.now, sheet.mine.as_deref())
    }

    /// A playlist: its cover on the left, its videos on the right.
    fn list_page(&mut self, ui: &mut Ui, sheet: &Sheet) {
        let view = ui.max_rect();
        let page = PageParts::new(view);
        if let Some(r) = page.cover {
            self.list_cover(ui, r, sheet);
        }
        let mut c = ui.new_child(UiBuilder::new().max_rect(page.body).id_salt("list-body"));
        c.set_clip_rect(page.body.intersect(ui.clip_rect()));
        self.scroll(&mut c, |app, ui| {
            ui.add_space(24.0);
            if page.cover.is_none() {
                app.low_cover(ui, sheet);
                ui.add_space(16.0);
            }
            if app.listed(sheet).is_empty() {
                let (ic, title, hint) = when_empty(sheet.mine.as_deref());
                notice(ui, &cx!(app), ic, title, hint, None);
                return;
            }
            app.list_tools(ui);
            app.list_rows(ui, sheet, view);
        });
    }

    /// The cover above the videos in a narrow window, as high as its buttons need.
    fn low_cover(&mut self, ui: &mut Ui, sheet: &Sheet) {
        let buttons = self.cover_buttons(sheet);
        let widths = button_widths(ui, &buttons);
        let width = ui.available_width();
        let rows = button_rows(&widths, Pos2::ZERO, width - 48.0);
        let below = rows.last().map_or(0.0, |p| p.y + 52.0);
        let size = vec2(width, LOW_COVER + below);
        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
        let top = Rect::from_min_size(r.min, vec2(width, LOW_COVER));
        ui.painter().rect_filled(r, round(16.0), self.pal.card);
        self.cover_words(ui, top, sheet);
        let at = pos2(r.left() + 24.0, top.bottom() - 8.0);
        let places = button_rows(&widths, at, width - 48.0);
        self.press_buttons(ui, sheet, &buttons, &places);
    }

    /// The cover beside the videos.
    fn list_cover(&mut self, ui: &mut Ui, r: Rect, sheet: &Sheet) {
        let pal = self.pal;
        ui.painter().rect_filled(r, round(16.0), pal.card);
        let mut at = self.cover_words(ui, r, sheet);
        let buttons = self.cover_buttons(sheet);
        let width = r.right() - 24.0 - at.x;
        let widths = button_widths(ui, &buttons);
        let places = button_groups(&buttons, &widths, at, width);
        self.press_buttons(ui, sheet, &buttons, &places);
        at.y = places.last().map_or(at.y, |p| p.y + 48.0);
        let bottom = r.shrink(24.0).bottom();
        let lines = ((bottom - at.y) / 20.0).max(0.0) as usize;
        if lines > 0 && !sheet.desc.is_empty() {
            let look = spec(regular(13.0), pal.sub, width, lines, 20.0);
            text(ui.painter(), at, &sheet.desc, look);
        }
    }

    /// The picture, the title and the lines about it. Says where the next thing goes.
    fn cover_words(&mut self, ui: &Ui, r: Rect, sheet: &Sheet) -> Pos2 {
        let pal = self.pal;
        let plan = plan_cover(r);
        ui.painter()
            .rect_filled(plan.picture, round(12.0), pal.skeleton);
        let first = self
            .listed(sheet)
            .first()
            .map(|v| thumb_url(&self.api.base(), &v.id))
            .unwrap_or_default();
        if let Some(t) = self.img.get(&first, 720) {
            picture(ui, plan.picture, &t, round(12.0));
        } else if self.listed(sheet).is_empty() {
            let at = plan.picture.center();
            icon(ui.painter(), at, ICON_PLAYLIST_PLAY, 48.0, pal.sub);
        }
        let mut at = plan.words;
        let w = plan.width;
        for (words, look, gap) in [
            (
                &sheet.title,
                spec(bold(28.0), pal.text, w, plan.title_lines, 38.0),
                12.0,
            ),
            (&sheet.by, spec(medium(14.0), pal.text, w, 1, 20.0), 4.0),
            (&sheet.facts, spec(regular(12.0), pal.sub, w, 1, 18.0), 16.0),
        ] {
            at.y += text(ui.painter(), at, words, look).y + gap;
        }
        at
    }

    /// The buttons on the cover.
    fn cover_buttons(&self, sheet: &Sheet) -> Vec<Button> {
        let videos = self.listed(sheet);
        let button = |ic, label: String, does| Button { ic, label, does };
        let mut out = Vec::new();
        if !videos.is_empty() {
            let folder = crate::downloads::clean_name(&sheet.title);
            let saved = self.downloads.library.saved_in_folder(&folder, videos);
            let (ic, label) = download_label(videos.len(), saved);
            out.push(button(ICON_PLAY_ARROW, "Play all".into(), Does::Play));
            out.push(button(ICON_SHUFFLE, "Shuffle".into(), Does::Shuffle));
            out.push(button(ic, label, Does::Download));
        }
        if let Some(id) = sheet.made() {
            let id = id.to_string();
            let rename = Does::Rename(id.clone());
            out.push(button(ICON_EDIT.outlined(), "Rename".into(), rename));
            let delete = Does::Delete(id);
            out.push(button(ICON_DELETE.outlined(), "Delete".into(), delete));
        } else if sheet.mine.is_none() && !videos.is_empty() {
            let (ic, label, does) = match copied(self.store.find_list_by_name(&sheet.title), videos)
            {
                Copied::Yes(id) => (
                    ICON_PLAYLIST_ADD_CHECK,
                    "Saved to playlists".to_string(),
                    Does::Open(id),
                ),
                Copied::Behind(new) => (
                    ICON_PLAYLIST_ADD.outlined(),
                    format!("Sync {new} new"),
                    Does::Copy,
                ),
                Copied::No => (
                    ICON_PLAYLIST_ADD.outlined(),
                    "Save to my playlists".to_string(),
                    Does::Copy,
                ),
            };
            out.push(button(ic, label, does));
        }
        out
    }

    fn press_buttons(&mut self, ui: &Ui, sheet: &Sheet, all: &[Button], places: &[Pos2]) {
        for (b, at) in all.iter().zip(places) {
            let tone = match b.does {
                Does::Play => Tone::Strong,
                _ => Tone::Soft,
            };
            if !pill(ui, *at, Some(b.ic), &b.label, tone, &self.pal).clicked() {
                continue;
            }
            let title = || sheet.title.clone();
            let videos = videos_of(&self.store, &self.tabs.now, sheet.mine.as_deref());
            let act = match &b.does {
                Does::Play => sheet.play(videos, false),
                Does::Shuffle => sheet.play(videos, true),
                Does::Download => Some(Act::Download(videos.to_vec(), title())),
                Does::Rename(id) => Some(Act::RenameList(id.clone(), title())),
                Does::Delete(id) => Some(Act::DeleteList(id.clone())),
                Does::Open(id) => Some(Act::Go(Route::List(id.clone()))),
                Does::Copy => Some(Act::SaveRemotePlaylist(title(), videos.to_vec())),
            };
            self.acts.extend(act);
        }
    }

    /// Searching and sorting within the playlist.
    fn list_tools(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), TOOLS), Sense::hover());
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
        let videos = self.listed(sheet);
        let mut order: Vec<usize> = (0..videos.len())
            .filter(|i| holds(&videos[*i], &find) || noted(&videos[*i]))
            .collect();
        arrange(&mut order, videos, self.list.sort);
        // A place in the list only means something while all of it shows in its own order.
        let whole = self.list.sort == 0 && find.is_empty();
        let movable = sheet.made().filter(|_| whole);
        let dragged = self.list.drag.as_ref().map(|(id, _)| id.as_str());
        let here = dragged.is_some() && dragged == sheet.mine.as_deref();
        if here && movable.is_none() {
            self.list.drag = None;
        }
        let rows = Rows {
            order,
            find,
            movable: movable.map(str::to_string),
            dragging: here && movable.is_some(),
        };
        if rows.order.is_empty() {
            let title = "Nothing in this playlist matches";
            notice(ui, &cx!(self), ICON_SEARCH, title, "Try other words.", None);
        }
        let places: Vec<Rect> = (0..rows.order.len())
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
        let Some(v) = self.listed(sheet).get(rows.order[i]) else {
            return Rect::NOTHING;
        };
        let notes = self.row_notes(ui, sheet, rows, &v.id);
        let size = vec2(ui.available_width(), ROW + notes.extra);
        let r = Rect::from_min_size(ui.cursor().min, size);
        if !ui.is_rect_visible(r) {
            ui.add_space(size.y);
            return r;
        }
        let v = &v.clone();
        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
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
        let mine = sheet.mine.as_deref();
        let pressed = video_row(&mut row, &mut cx!(self), v, 160.0, mine, false);
        if let Some(p) = draw_notes(ui, r, i, v, &notes, &pal) {
            self.note_pressed(v, p);
        } else if !rows.dragging {
            let videos = videos_of(&self.store, &self.tabs.now, mine);
            link(&pressed, &pal, &mut self.acts, &v.title, || Act::Play {
                video: v.clone(),
                queue: rows.order.iter().map(|i| videos[*i].clone()).collect(),
                title: sheet.title.clone(),
                start: None,
            });
        }
        r
    }

    /// Notes stand under their video, so the row is as tall as they need.
    fn row_notes(&self, ui: &Ui, sheet: &Sheet, rows: &Rows, video: &str) -> RowNotes {
        let all = if sheet.is_later() {
            self.store.notes_of(video)
        } else {
            Vec::new()
        };
        let width = ui.available_width() - 40.0 - 172.0 - 8.0;
        let fold = egui::Id::unique(("notes-open", video));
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
            Sense::click_and_drag(),
        );
        let all = self.store.data.lists.iter().find(|l| l.id == list);
        let all = all.map_or(&[][..], |l| &l.videos);
        let name = all.get(i).map_or("", |v| &v.title);
        let handle = handle.button(&format!("Move {name}"));
        // The keyboard moves it with the arrows, and stays with it.
        let steps = crate::focus::steps(ui, &handle, crate::focus::Way::UpAndDown);
        if let Some(to) = next_to(i, steps, all.len()) {
            self.acts.push(Act::ReorderInList(list.to_string(), i, to));
            let next = ui.scope_id().with(("pl-drag", to));
            ui.memory_mut(|m| m.request_focus(next));
        }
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

    fn sheet(title: &str) -> Sheet {
        Sheet {
            title: title.into(),
            by: String::new(),
            facts: String::new(),
            desc: String::new(),
            mine: None,
        }
    }

    fn ids(videos: &[Video]) -> String {
        videos.iter().map(|v| v.id.as_str()).collect()
    }

    #[test]
    fn every_page_finds_its_own_videos() {
        let dir = std::env::temp_dir().join(format!("hometube-lists-{}", now_ms()));
        let mut store = Store::open(&dir, true, None);
        store.data.later = vec![video("a", "", 0, 0)];
        store.data.liked = vec![video("b", "", 0, 0)];
        store.data.lists = ["L1", "L2"]
            .map(|id| List {
                id: id.into(),
                videos: vec![video(&id.to_lowercase(), "", 0, 0)],
                ..Default::default()
            })
            .into();
        let mut open = Entry::default();
        for (mine, there) in [
            (Some("later"), "a"),
            (Some("liked"), "b"),
            (Some("L2"), "l2"),
            (Some("gone"), ""),
            (None, ""),
        ] {
            assert_eq!(ids(videos_of(&store, &open, mine)), there);
        }
        open.playlist = Load::Ready(Playlist {
            videos: vec![video("c", "", 0, 0)],
            ..Default::default()
        });
        assert_eq!(ids(videos_of(&store, &open, None)), "c");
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
            video("a", "Zebra", 10, 300),
            video("b", "apple", 30, 100),
            video("c", "Mango", 20, 200),
        ];
        let sorted = |sort: usize| {
            let mut order = [0, 1, 2];
            arrange(&mut order, &list, sort);
            ids(&order.map(|i| list[i].clone()))
        };
        assert_eq!(sorted(0), "abc");
        assert_eq!(sorted(1), "cba");
        assert_eq!(sorted(2), "bca");
        assert_eq!(sorted(3), "acb");
        assert_eq!(sorted(4), "bca", "capital letters make no difference");
        assert_eq!(sorted(99), "abc", "an order that doesn't exist");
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
        let made = |mine: Option<&str>| {
            let sheet = Sheet {
                mine: mine.map(str::to_string),
                ..sheet("")
            };
            sheet.made().map(str::to_string)
        };
        assert_eq!(made(Some("L1")), Some("L1".into()));
        for other in [Some("later"), Some("liked"), None] {
            assert_eq!(made(other), None);
        }
    }

    #[test]
    fn an_empty_playlist_plays_nothing() {
        let sheet = sheet("Trip");
        assert!(sheet.play(&[], false).is_none() && sheet.play(&[], true).is_none());
        let videos = [video("a", "", 0, 0), video("b", "", 0, 0)];
        let Some(Act::Play {
            video,
            queue,
            title,
            start,
        }) = sheet.play(&videos, false)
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
        let low = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, LOW_COVER));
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
