//! The Downloads tab.

use super::*;

const KINDS: [&str; 3] = ["All", "Videos", "Audio"];
const SORTS: [&str; 6] = ["Newest", "Oldest", "Title", "Channel", "Largest", "Longest"];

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

/// The files to show, for a place in `KINDS`, one in `SORTS` and what is typed into the search.
/// They come with the newest first.
fn chosen<'a>(
    items: &'a [downloads::Item],
    kind: usize,
    sort: usize,
    search: &str,
) -> Vec<&'a downloads::Item> {
    let q = search.trim().to_lowercase();
    let found = |i: &downloads::Item| {
        let places = [&i.video.title, &i.video.author, &i.folder];
        q.is_empty() || places.iter().any(|t| t.to_lowercase().contains(&q))
    };
    let kinds = items.iter().filter(|i| kind == 0 || i.audio == (kind == 2));
    let mut shown: Vec<_> = kinds.filter(|i| found(i)).collect();
    match sort {
        1 => shown.reverse(),
        2 => shown.sort_by_key(|i| i.video.title.to_lowercase()),
        3 => shown.sort_by_key(|i| i.video.author.to_lowercase()),
        4 => shown.sort_by_key(|i| std::cmp::Reverse(i.size)),
        5 => shown.sort_by_key(|i| std::cmp::Reverse(i.video.length)),
        _ => {}
    }
    shown
}

impl App {
    pub fn downloads_page(&mut self, ui: &mut Ui) {
        let root = self.download_root();
        self.downloads.library.look(&root, 4);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(4));
        let items = self.downloads.library.items();
        let jobs = self.downloads.jobs();
        // Scrolls by itself, so the parts below share one closure.
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let width = ui.available_width();
            app.page_title(ui, ICON_DOWNLOAD, "Downloads");

            // Where they are, and buttons for it.
            let (r, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
            let open_w = pill_width(ui, true, "Open folder");
            let change_w = pill_width(ui, true, "Change folder");
            let bx = r.right() - open_w - change_w - 8.0;
            text(
                ui.painter(),
                r.min + vec2(0.0, 8.0),
                &facts(&items, &root),
                spec(
                    regular(14.0),
                    pal.sub,
                    (bx - r.left() - 16.0).max(60.0),
                    1,
                    20.0,
                ),
            );
            if pill(
                ui,
                pos2(bx, r.top()),
                Some(ICON_FOLDER_OPEN.outlined()),
                "Open folder",
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                app.acts.push(Act::Reveal(root.clone()));
            }
            if pill(
                ui,
                pos2(bx + open_w + 8.0, r.top()),
                Some(ICON_EDIT.outlined()),
                "Change folder",
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                app.change_download_folder(ui.ctx());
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
            app.shelf(ui, &items, jobs.is_empty());
        });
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

    /// The finished files.
    fn shelf(&mut self, ui: &mut Ui, items: &[downloads::Item], quiet: bool) {
        let pal = self.pal;
        let width = ui.available_width();
        if items.is_empty() {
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
        let kind = self.entry_mut().tab;
        let sort = self.entry_mut().sort.min(SORTS.len() - 1);
        let sw = pill_width(ui, true, SORTS[sort]);
        let b = pill(
            ui,
            pos2(r.right() - sw, r.top() + 4.0),
            Some(ICON_SORT),
            SORTS[sort],
            Tone::Soft,
            &pal,
        );
        let mut picked = None;
        dropdown(&b, 180.0, &pal, |ui| {
            for (i, s) in SORTS.iter().enumerate() {
                if menu_item(ui, (i == sort).then_some(ICON_CHECK), s, &pal) {
                    picked = Some(i);
                }
            }
        });
        if let Some(i) = picked {
            self.entry_mut().sort = i;
        }
        let fw = (width - sw - 270.0).min(300.0);
        if fw > 120.0 {
            let at = pos2(r.right() - sw - 12.0 - fw, r.top());
            let mut c = ui.new_child(
                UiBuilder::new()
                    .max_rect(Rect::from_min_size(at, vec2(fw, 44.0)))
                    .id_salt("dl-find"),
            );
            text_field(
                &mut c,
                &mut self.entry_mut().text,
                "Search downloads",
                fw,
                &pal,
            );
        }
        ui.add_space(8.0);

        let shown = chosen(items, kind, sort, &self.entry_mut().text);
        if shown.is_empty() {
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
        let cards: Vec<Item> = shown.iter().map(|i| Item::Video(i.card())).collect();
        grid(ui, &mut cx!(self), &cards, 0, true);
    }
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
        let shown = chosen(&files, kind, sort, search);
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
