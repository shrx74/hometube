//! The Downloads page, and the pages of the folders in it.

use super::*;
use crate::downloads::{Card, Folder};
use eframe::egui::Pos2;

const KINDS: [&str; 3] = ["All", "Videos", "Audio"];
const SORTS: [&str; 7] = [
    "Newest", "Oldest", "Title", "Channel", "Largest", "Longest", "In order",
];
/// The place of the last one, which only playlists have.
const IN_ORDER: usize = SORTS.len() - 1;

/// The line below the title: how much is in the folder, and where that is.
fn facts(items: &[downloads::Item], root: &std::path::Path) -> String {
    let place = downloads::short_path(root);
    if items.is_empty() {
        return place;
    }
    let size = items.iter().fold(0u64, |all, i| all.saturating_add(i.size));
    let files = count(items.len(), "file");
    join_dots(&[files, bytes_text(size), place])
}

/// What a pasted text leads to. The id of a video alone is enough.
fn link_in(raw: &str) -> Option<Link> {
    parse_link(raw).or(is_id(raw).then(|| Link::Video(raw.into(), 0.0)))
}

/// Of the files, those of a kind in `KINDS` that match what is typed into the search.
fn fitting<'a>(
    items: &[&'a downloads::Item],
    kind: usize,
    search: &str,
) -> Vec<&'a downloads::Item> {
    let q = search.trim().to_lowercase();
    let found = |i: &downloads::Item| {
        let places = [&i.video.title, &i.video.author, &i.folder];
        q.is_empty() || places.iter().any(|t| t.to_lowercase().contains(&q))
    };
    let kinds = items.iter().filter(|i| kind == 0 || i.audio == (kind == 2));
    kinds.filter(|i| found(i)).copied().collect()
}

/// Puts files that come with the newest first in the order of a place in `SORTS`.
fn arrange(shown: &mut [&downloads::Item], sort: usize) {
    match sort {
        IN_ORDER => shown.sort_by_cached_key(|i| downloads::order(i)),
        1 => shown.reverse(),
        2 => shown.sort_by_cached_key(|i| i.video.title.to_lowercase()),
        3 => shown.sort_by_cached_key(|i| i.video.author.to_lowercase()),
        4 => shown.sort_by_key(|i| std::cmp::Reverse(i.size)),
        5 => shown.sort_by_key(|i| std::cmp::Reverse(i.video.length)),
        _ => {}
    }
}

/// The orders to choose from. A playlist has one of its own, and begins with it.
fn sorts(numbered: bool) -> Vec<usize> {
    let usual = 0..IN_ORDER;
    match numbered {
        true => std::iter::once(IN_ORDER).chain(usual).collect(),
        false => usual.collect(),
    }
}

/// What can be done with a folder that is open.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    Play,
    Shuffle,
    Missing(usize),
    New,
    Rename,
    Move,
    Show,
    Delete,
}

impl Does {
    /// The buttons for a folder with this many videos of which so many are missing.
    fn all(videos: usize, missing: usize, depth: usize) -> Vec<Self> {
        let mut out = Vec::new();
        if videos > 0 {
            out.extend([Self::Play, Self::Shuffle]);
        }
        if missing > 0 {
            out.push(Self::Missing(missing));
        }
        if depth < downloads::OWN {
            out.push(Self::New);
        }
        out.extend([Self::Rename, Self::Move, Self::Show, Self::Delete]);
        out
    }

    fn looks(self) -> (MaterialIcon, String) {
        match self {
            Self::Play => (ICON_PLAY_ARROW, "Play all".into()),
            Self::Shuffle => (ICON_SHUFFLE, "Shuffle".into()),
            Self::Missing(n) => (ICON_DOWNLOAD, format!("Get what is missing ({n})")),
            Self::New => (ICON_CREATE_NEW_FOLDER.outlined(), "New folder".into()),
            Self::Rename => (ICON_EDIT.outlined(), "Rename".into()),
            Self::Move => (ICON_DRIVE_FILE_MOVE.outlined(), "Move".into()),
            Self::Show => (ICON_FOLDER_OPEN.outlined(), "Open folder".into()),
            Self::Delete => (ICON_DELETE.outlined(), "Delete".into()),
        }
    }
}

impl App {
    /// The download folder, or `at`, a folder in it.
    pub fn downloads_page(&mut self, ui: &mut Ui, at: &str) {
        let root = self.download_root();
        self.downloads.library.look(&root, 4);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(4));
        let items = self.downloads.library.items();
        let folders = self.downloads.library.folders();
        let jobs = self.downloads.jobs();
        // Scrolls by itself, so the parts below share one closure.
        self.scroll(ui, |app, ui| {
            if !at.is_empty() {
                app.folder_page(ui, &items, &folders, at);
                return;
            }
            let pal = app.pal;
            let width = ui.available_width();
            app.page_title(ui, ICON_DOWNLOAD, "Downloads");

            // Where they are, and buttons for it.
            let (r, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
            let look = spec(regular(14.0), pal.sub, width, 1, 20.0);
            text(ui.painter(), r.min, &facts(&items, &root), look);
            let buttons = [
                (ICON_CREATE_NEW_FOLDER.outlined(), "New folder"),
                (ICON_FOLDER_OPEN.outlined(), "Open folder"),
                (ICON_EDIT.outlined(), "Change folder"),
            ];
            match pill_rows(ui, &buttons.map(|(ic, l)| (ic, l.into())), &pal) {
                Some(0) => app.acts.push(Act::Tidy(Tidy::New(String::new()))),
                Some(1) => app.acts.push(Act::Reveal(root.clone())),
                Some(_) => app.change_download_folder(ui.ctx()),
                None => {}
            }

            // A pasted address.
            let (r, _) = ui.allocate_exact_size(vec2(width, 60.0), Sense::hover());
            let button = pill_width(ui, true, "Download");
            let fw = (width - button - 12.0).min(560.0);
            let mut c = ui.new_child(
                UiBuilder::new()
                    .max_rect(Rect::from_min_size(r.min, vec2(fw, 44.0)))
                    .id_salt("dl-link"),
            );
            let f = text_field(
                &mut c,
                &mut app.saving.link,
                "Paste a video or playlist link",
                fw,
                &pal,
            );
            let entered = f.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if pill(
                ui,
                r.min + vec2(fw + 12.0, 4.0),
                Some(ICON_DOWNLOAD),
                "Download",
                Tone::Strong,
                &pal,
            )
            .clicked()
                || entered
            {
                app.download_link(ui.ctx());
            }
            if app.saving.list.is_some() {
                spinner(ui, r.min + vec2(fw + button + 34.0, 22.0), 9.0, pal.sub);
            }

            if !jobs.is_empty() {
                app.job_list(ui, &jobs);
            }
            app.shelf(ui, &items, &folders, "", jobs.is_empty());
        });
    }

    /// A folder: the way back, what is in it, and what can be done with it.
    fn folder_page(
        &mut self,
        ui: &mut Ui,
        items: &[downloads::Item],
        folders: &[Folder],
        at: &str,
    ) {
        let pal = self.pal;
        self.way_back(ui, at);
        self.page_title(ui, ICON_FOLDER.outlined(), downloads::last(at));
        let mut all = downloads::below(items, at);
        let note = folders.iter().find(|f| f.path == at);
        if all.is_empty() && note.is_none() {
            if self.downloads.library.loaded() {
                let (title, hint) = (
                    "This folder isn't here",
                    "It was deleted, or has another name now.",
                );
                let ic = ICON_FOLDER_OFF.outlined();
                if notice(ui, &cx!(self), ic, title, hint, Some("All downloads")) {
                    self.acts.push(Act::Go(Route::Downloads));
                }
            } else {
                spinner(ui, ui.max_rect().center(), 18.0, pal.sub);
            }
            return;
        }
        let size = all.iter().fold(0u64, |s, i| s.saturating_add(i.size));
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        let words = join_dots(&[count(all.len(), "video"), bytes_text(size)]);
        let look = spec(regular(14.0), pal.sub, r.width(), 1, 20.0);
        text(ui.painter(), r.min, &words, look);
        let missing = note.map_or(0, |f| downloads::missing(f, items).len());
        let buttons = Does::all(all.len(), missing, downloads::depth(at));
        let looks: Vec<_> = buttons.iter().map(|b| b.looks()).collect();
        if let Some(does) = pill_rows(ui, &looks, &pal).map(|i| buttons[i]) {
            arrange(&mut all, IN_ORDER);
            let mut queue: Vec<Video> = all.iter().map(|i| i.card()).collect();
            if does == Does::Shuffle {
                shuffle(&mut queue, now_ms() as u64);
            }
            let act = match does {
                Does::Play | Does::Shuffle => queue.first().cloned().map(|video| Act::Play {
                    video,
                    queue,
                    title: downloads::last(at).into(),
                    start: None,
                }),
                Does::Missing(_) => Some(Act::Tidy(Tidy::Missing(at.into()))),
                Does::New => Some(Act::Tidy(Tidy::New(at.into()))),
                Does::Rename => Some(Act::Tidy(Tidy::Rename(at.into()))),
                Does::Move => Some(Act::Tidy(Tidy::Move(Moving::Folder(at.into())))),
                Does::Show => Some(Act::Reveal(self.download_root().join(at))),
                Does::Delete => Some(Act::Tidy(Tidy::Delete(at.into()))),
            };
            self.acts.extend(act);
        }
        if all.is_empty() && !folders.iter().any(|f| downloads::parent(&f.path) == at) {
            let hint = "Choose \"Move to folder\" in the three dots on any download, or drag one onto a folder.";
            notice(
                ui,
                &cx!(self),
                ICON_FOLDER.outlined(),
                "Nothing in here yet",
                hint,
                None,
            );
            return;
        }
        self.shelf(ui, items, folders, at, true);
    }

    /// "Downloads › Trips", each a link, and a place to drop something on.
    fn way_back(&mut self, ui: &mut Ui, at: &str) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        let mut up = vec![String::new()];
        for part in at.split('/') {
            let last = up.last().map_or("", |s| s.as_str());
            up.push(downloads::join(last, part));
        }
        // The last one is this page.
        up.pop();
        let mut x = r.left();
        for to in up {
            let name = if to.is_empty() {
                "Downloads"
            } else {
                downloads::last(&to)
            };
            let look = spec(medium(14.0), pal.sub, 260.0, 1, 20.0);
            let g = galley(ui.painter(), name, &look);
            let place = Rect::from_min_size(pos2(x, r.center().y - 4.0), g.size());
            let hit = hit(ui, place.expand(6.0), ("up", &to)).link_to(name);
            let ink = if hit.hovered() { pal.text } else { pal.sub };
            ui.painter()
                .galley_with_override_text_color(place.min, g, ink);
            link(&hit, &pal, &mut self.acts, name, || {
                Act::Go(folder_route(&to))
            });
            self.drop_here(ui, place.expand(6.0), &to);
            x = place.right() + 24.0;
            icon(
                ui.painter(),
                pos2(x - 12.0, place.center().y),
                ICON_CHEVRON_RIGHT,
                18.0,
                pal.sub,
            );
        }
    }

    /// Something that is let go here goes into this folder.
    fn drop_here(&mut self, ui: &Ui, r: Rect, to: &str) {
        let Some(what) = &self.saving.drag else {
            return;
        };
        if matches!(what, Moving::Folder(f) if f == to) || !ui.rect_contains_pointer(r) {
            return;
        }
        let line = Stroke::new(2.0, self.pal.link);
        ui.painter()
            .rect_stroke(r, round(12.0), line, egui::StrokeKind::Outside);
        if ui.input(|i| i.pointer.any_released()) {
            self.acts
                .push(Act::Tidy(Tidy::Put(what.clone(), to.into())));
        }
    }

    fn download_link(&mut self, ctx: &egui::Context) {
        let raw = self.saving.link.trim().to_string();
        match link_in(&raw) {
            Some(Link::Video(id, _)) => {
                let v = Video {
                    id,
                    ..Default::default()
                };
                self.acts.push(Act::Download(vec![v], String::new()));
                self.saving.link.clear();
            }
            Some(Link::Playlist(id)) => {
                let api = self.api.clone();
                self.saving.list = Some(Fetch::run(ctx, move || api.playlist(&id)));
                self.saving.link.clear();
            }
            Some(_) => self.toast("Open the channel to download its videos one by one"),
            None if raw.is_empty() => {}
            None => self.toast("That doesn't look like a video or playlist link"),
        }
    }

    /// The finished files and folders.
    fn shelf(
        &mut self,
        ui: &mut Ui,
        items: &[downloads::Item],
        folders: &[Folder],
        at: &str,
        quiet: bool,
    ) {
        let pal = self.pal;
        let width = ui.available_width();
        if items.is_empty() && folders.is_empty() {
            if !self.downloads.library.loaded() {
                ui.add_space(60.0);
                let (r, _) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
                spinner(ui, r.center(), 18.0, pal.sub);
            } else if quiet {
                notice(
                    ui,
                    &cx!(self),
                    ICON_DOWNLOAD,
                    "No downloads yet",
                    "Press Download under any video, or paste a link above. What you save here also plays without internet.",
                    None,
                );
            }
            return;
        }
        let all = downloads::below(items, at);
        let (kind, search) = (self.entry_mut().tab, self.entry_mut().text.clone());
        let fit = fitting(&all, kind, &search);
        // A search goes through everything below, wherever it is.
        let (cards, mut shown) = if search.trim().is_empty() {
            downloads::inside(&fit, folders, at)
        } else {
            (Vec::new(), fit)
        };
        let cards: Vec<Card> = cards
            .into_iter()
            .filter(|c| kind == 0 || c.count > 0)
            .collect();
        let numbered = !at.is_empty() && shown.iter().any(|i| downloads::number(i).is_some());
        let orders = sorts(numbered);
        self.shelf_tools(ui, &orders);
        let sort = self.entry_mut().sort;
        arrange(&mut shown, orders.get(sort).copied().unwrap_or(orders[0]));
        if shown.is_empty() && cards.is_empty() {
            notice(
                ui,
                &cx!(self),
                ICON_SEARCH,
                "Nothing here matches",
                "Try other words.",
                None,
            );
            return;
        }
        let from = self.acts.len();
        self.shelf_cards(ui, &cards, &shown);
        // A playlist goes on with its next video.
        for a in self.acts[from..].iter_mut().filter(|_| numbered) {
            if let Act::Play { queue, title, .. } = a {
                *queue = shown.iter().map(|i| i.card()).collect();
                *title = downloads::last(at).into();
            }
        }
    }

    /// The folders, then the videos, all as cards.
    fn shelf_cards(&mut self, ui: &mut Ui, cards: &[Card], shown: &[&downloads::Item]) {
        let mut places = Vec::new();
        let mut drag = None;
        let mut toggled = None;
        let picked = self.saving.picked.clone();
        cells(
            ui,
            &mut cx!(self),
            cards.len() + shown.len(),
            |ui, cx, r, i| {
                if let Some(c) = cards.get(i) {
                    if picked.is_none() && dragged(ui, r, &c.path) {
                        drag = Some(Moving::Folder(c.path.clone()));
                    }
                    folder_card(ui, cx, r, c);
                    places.push((r, c.path.clone()));
                    return;
                }
                let Some(f) = shown.get(i - cards.len()) else {
                    return;
                };
                if picked.is_none() && dragged(ui, r, &f.video.id) {
                    drag = Some(Moving::Files(vec![f.path.clone()]));
                }
                video_card(ui, cx, r, &f.card(), true);
                if let Some(all) = &picked {
                    if pick_mark(ui, &cx.pal, r, &f.video.title, all.contains(&f.path)) {
                        toggled = Some(f.path.clone());
                    }
                }
            },
        );
        if let (Some(p), Some(all)) = (toggled, &mut self.saving.picked) {
            if !all.remove(&p) {
                all.insert(p);
            }
        }
        if drag.is_some() {
            self.saving.drag = drag;
        }
        for (r, to) in places {
            self.drop_here(ui, r, &to);
        }
        self.show_dragged(ui);
    }

    /// The name of what is being dragged, beside the pointer.
    fn show_dragged(&mut self, ui: &Ui) {
        let Some(what) = &self.saving.drag else {
            return;
        };
        if !ui.input(|i| i.pointer.any_down()) {
            self.saving.drag = None;
            return;
        }
        let name = match what {
            Moving::Folder(at) => downloads::last(at).to_string(),
            Moving::Files(all) => all.first().map_or(String::new(), |p| {
                p.file_stem().unwrap_or_default().to_string_lossy().into()
            }),
        };
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(at) = ui.ctx().pointer_latest_pos() {
            let layer = egui::LayerId::new(egui::Order::Tooltip, Id::unique("dl-drag"));
            let p = ui.ctx().layer_painter(layer);
            let look = spec(medium(14.0), self.pal.text, 260.0, 1, 20.0);
            let g = galley(&p, &name, &look);
            let r = Rect::from_min_size(at + vec2(14.0, 10.0), g.size() + vec2(24.0, 14.0));
            p.rect_filled(r, round(10.0), self.pal.fill_hover);
            p.galley(r.min + vec2(12.0, 7.0), g, self.pal.text);
        }
    }

    /// The kinds, a search, the order, and picking several.
    fn shelf_tools(&mut self, ui: &mut Ui, orders: &[usize]) {
        let pal = self.pal;
        let width = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(width, 56.0), Sense::hover());
        let kind = self.entry_mut().tab;
        let (press, _) = chips(
            ui,
            r.min + vec2(0.0, 6.0),
            width,
            &KINDS.map(String::from),
            kind,
            &pal,
        );
        if let Some(i) = press {
            self.entry_mut().tab = i;
        }
        let sort = self.entry_mut().sort.min(orders.len() - 1);
        let names: Vec<&str> = orders.iter().map(|i| SORTS[*i]).collect();
        let sw = pill_width(ui, true, names[sort]);
        let b = pill(
            ui,
            pos2(r.right() - sw, r.top() + 4.0),
            Some(ICON_SORT),
            names[sort],
            Tone::Soft,
            &pal,
        );
        let mut picked = None;
        dropdown(&b, 180.0, &pal, |ui| {
            for (i, s) in names.iter().enumerate() {
                if menu_item(ui, (i == sort).then_some(ICON_CHECK), s, &pal) {
                    picked = Some(i);
                }
            }
        });
        if let Some(i) = picked {
            self.entry_mut().sort = i;
        }
        let several = pill_width(ui, true, "Select");
        let x = r.right() - sw - 8.0 - several;
        let ic = ICON_CHECK_BOX.outlined();
        let b = pill(
            ui,
            pos2(x, r.top() + 4.0),
            Some(ic),
            "Select",
            Tone::Soft,
            &pal,
        );
        if b.on_hover_text("Pick several videos to move them together")
            .clicked()
        {
            let off = self.saving.picked.is_some();
            self.saving.picked = (!off).then(HashSet::new);
        }
        let fw = (x - r.left() - 270.0).min(300.0);
        if fw > 120.0 {
            let at = pos2(x - 12.0 - fw, r.top());
            let mut c = ui.new_child(
                UiBuilder::new()
                    .max_rect(Rect::from_min_size(at, vec2(fw, 44.0)))
                    .id_salt("dl-find"),
            );
            let what = &mut self.entry_mut().text;
            text_field(&mut c, what, "Search downloads", fw, &pal);
        }
        if let Some(all) = &self.saving.picked {
            let n = all.len();
            let looks = [
                (
                    ICON_DRIVE_FILE_MOVE.outlined(),
                    format!("Move {}", count(n, "video")),
                ),
                (ICON_CLOSE, "Done".into()),
            ];
            match pill_rows(ui, &looks, &pal) {
                Some(0) if n > 0 => {
                    let all = all.iter().cloned().collect();
                    self.acts.push(Act::Tidy(Tidy::Move(Moving::Files(all))));
                }
                Some(1) => self.saving.picked = None,
                _ => {}
            }
        }
        ui.add_space(8.0);
    }
}

/// Buttons beside each other, in as many rows as they need. Says which one was pressed.
fn pill_rows(ui: &mut Ui, all: &[(MaterialIcon, String)], pal: &Pal) -> Option<usize> {
    let width = ui.available_width();
    let widths: Vec<f32> = all.iter().map(|(_, l)| pill_width(ui, true, l)).collect();
    let places = flow(ui.cursor().min, width, 8.0, &widths);
    let top = ui.cursor().top();
    let height = places.last().map_or(0.0, |p| p.y - top + 48.0);
    ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let press = |((ic, label), at): (&(MaterialIcon, String), &Pos2)| {
        pill(ui, *at, Some(*ic), label, Tone::Soft, pal).clicked()
    };
    let pressed: Vec<bool> = all.iter().zip(&places).map(press).collect();
    pressed.iter().position(|p| *p)
}

/// Whether the card that comes here has begun to be dragged. This goes beneath the card, which would
/// get no clicks otherwise.
fn dragged(ui: &Ui, r: Rect, name: &str) -> bool {
    ui.interact(r, ui.scope_id().with(("dl-card", name)), Sense::DRAG)
        .drag_started()
}

/// The box to tick on a card while several are picked. All of the card counts as the box.
fn pick_mark(ui: &Ui, pal: &Pal, r: Rect, title: &str, on: bool) -> bool {
    let b = hit(ui, r.expand(6.0), ("dl-pick", title)).tick(on, title);
    if on {
        let line = Stroke::new(3.0, pal.link);
        ui.painter()
            .rect_stroke(r.expand(6.0), round(14.0), line, egui::StrokeKind::Inside);
    }
    let at = r.min + vec2(24.0, 24.0);
    ui.painter().circle_filled(at, 16.0, pal.bg);
    let (ic, ink) = if on {
        (ICON_CHECK_BOX, pal.link)
    } else {
        (ICON_CHECK_BOX_OUTLINE_BLANK, pal.text)
    };
    icon(ui.painter(), at, ic, 22.0, ink);
    b.clicked()
}

/// A folder with the picture of its first video, and its own menu.
fn folder_card(ui: &Ui, cx: &mut Cx, r: Rect, c: &Card) {
    let name = downloads::last(&c.path);
    let words = if c.size > 0 {
        bytes_text(c.size)
    } else {
        String::new()
    };
    let press = playlist_card(ui, cx, r, name, &c.cover, c.count as i64, &words);
    let pic = r.with_max_y(r.top() + r.width() * 9.0 / 16.0);
    if c.cover.is_empty() {
        icon(
            ui.painter(),
            pic.center(),
            ICON_FOLDER.outlined(),
            48.0,
            cx.pal.sub,
        );
    } else {
        let at = pic.left_bottom() + vec2(22.0, -22.0);
        ui.painter().circle_filled(at, 15.0, cx.pal.bg);
        icon(ui.painter(), at, ICON_FOLDER, 18.0, cx.pal.text);
    }
    link(&press, &cx.pal, cx.acts, name, || {
        Act::Go(folder_route(&c.path))
    });
    let at = pos2(r.right() - 10.0, pic.bottom() + 24.0);
    let dots = hit(
        ui,
        Rect::from_center_size(at, vec2(36.0, 36.0)),
        ("dl-dots", &c.path),
    );
    let dots = dots.button(&format!("More for {name}"));
    if dots.hovered() {
        ui.painter().circle_filled(at, 18.0, cx.pal.fill_hover);
    }
    icon(ui.painter(), at, ICON_MORE_VERT, 22.0, cx.pal.text);
    dropdown(&dots, 220.0, &cx.pal, |ui| {
        let at = || c.path.clone();
        for (ic, label, act) in [
            (ICON_EDIT, "Rename", Tidy::Rename(at())),
            (
                ICON_DRIVE_FILE_MOVE,
                "Move to folder",
                Tidy::Move(Moving::Folder(at())),
            ),
            (ICON_DELETE, "Delete folder", Tidy::Delete(at())),
        ] {
            if menu_item(ui, Some(ic.outlined()), label, &cx.pal) {
                cx.acts.push(Act::Tidy(act));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(title: &str, author: &str, audio: bool, size: u64, length: i64) -> downloads::Item {
        downloads::Item {
            video: Video {
                title: title.into(),
                author: author.into(),
                length,
                ..Default::default()
            },
            audio,
            size,
            folder: format!("{author}/Trips"),
            ..Default::default()
        }
    }

    fn files() -> [downloads::Item; 3] {
        [
            file("beach", "Zoe", false, 10, 300),
            file("Alps", "adam", true, 30, 100),
            file("City", "Mia", false, 20, 200),
        ]
    }

    fn titles(kind: usize, sort: usize, search: &str) -> Vec<String> {
        let files = files();
        let all: Vec<&downloads::Item> = files.iter().collect();
        let mut shown = fitting(&all, kind, search);
        arrange(&mut shown, sort);
        shown.iter().map(|i| i.video.title.clone()).collect()
    }

    #[test]
    fn files_come_in_the_order_that_was_asked_for() {
        for (sort, order) in [
            ("Newest", ["beach", "Alps", "City"]),
            ("Oldest", ["City", "Alps", "beach"]),
            ("Title", ["Alps", "beach", "City"]),
            ("Channel", ["Alps", "City", "beach"]),
            ("Largest", ["Alps", "City", "beach"]),
            ("Longest", ["beach", "City", "Alps"]),
        ] {
            let at = SORTS.iter().position(|s| *s == sort).unwrap();
            assert_eq!(titles(0, at, ""), order, "{sort}");
        }
    }

    #[test]
    fn a_playlist_begins_in_its_own_order() {
        assert_eq!(SORTS[sorts(true)[0]], "In order");
        assert_eq!(sorts(true).len(), sorts(false).len() + 1);
        assert_eq!(SORTS[sorts(false)[0]], "Newest");
        let mut files = files();
        for (f, n) in files.iter_mut().zip(["03 - a", "10 - b", "007 - c"]) {
            f.folder = format!("Trips/{n}");
        }
        let mut all: Vec<&downloads::Item> = files.iter().collect();
        arrange(&mut all, IN_ORDER);
        let titles: Vec<&str> = all.iter().map(|i| &*i.video.title).collect();
        assert_eq!(titles, ["beach", "City", "Alps"]);
    }

    #[test]
    fn a_folder_offers_only_what_it_can_do() {
        let all = Does::all(3, 2, 1);
        assert!(all.contains(&Does::Play) && all.contains(&Does::Missing(2)));
        let empty = Does::all(0, 0, downloads::OWN);
        assert_eq!(empty, [Does::Rename, Does::Move, Does::Show, Does::Delete]);
    }

    #[test]
    fn a_search_looks_at_the_title_the_channel_and_the_folder() {
        assert_eq!(titles(0, 0, "  ALP "), ["Alps"]);
        assert_eq!(titles(0, 0, "zoe"), ["beach"]);
        assert_eq!(titles(0, 0, "trips").len(), 3);
        assert_eq!(titles(2, 0, "trips"), ["Alps"]);
        assert_eq!(titles(1, 0, ""), ["beach", "City"]);
        assert!(titles(1, 0, "alps").is_empty());
    }

    #[test]
    fn a_pasted_id_is_enough() {
        let id = "jNQXAC9IVRw";
        assert_eq!(link_in(id), Some(Link::Video(id.into(), 0.0)));
        let long = format!("https://www.youtube.com/watch?v={id}");
        assert!(matches!(link_in(&long), Some(Link::Video(v, _)) if v == id));
        assert_eq!(link_in(""), None);
        assert_eq!(link_in("two words"), None);
    }

    #[test]
    fn an_empty_folder_only_says_where_it_is() {
        let root = std::path::Path::new("/somewhere/videos");
        assert_eq!(facts(&[], root), "/somewhere/videos");
        let one = file("a", "b", false, 2_000_000, 1);
        assert_eq!(facts(&[one], root), "1 file • 2.0 MB • /somewhere/videos");
        // Files with holes in them can claim any size.
        let huge = file("a", "b", false, u64::MAX, 1);
        assert!(facts(&[huge.clone(), huge], root).starts_with("2 files • "));
    }
}
