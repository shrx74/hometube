//! The Downloads tab.

use super::*;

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
            app.page_title(ui, Some(ICON_DOWNLOAD), "Downloads");

            // Where they are, and buttons for it.
            let (r, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
            let open_w = pill_width(ui, true, "Open folder");
            let change_w = pill_width(ui, true, "Change folder");
            let bx = r.right() - open_w - change_w - 8.0;
            let size: u64 = items.iter().map(|i| i.size).sum();
            let facts = if items.is_empty() {
                downloads::short_path(&root)
            } else {
                format!(
                    "{} file{} • {} • {}",
                    items.len(),
                    if items.len() == 1 { "" } else { "s" },
                    bytes_text(size),
                    downloads::short_path(&root)
                )
            };
            text(
                ui.painter(),
                r.min + vec2(0.0, 8.0),
                &facts,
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
        let link = parse_link(&raw).or(is_id(&raw).then(|| Link::Video(raw.clone(), 0.0)));
        match link {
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
        let kinds = ["All", "Videos", "Audio"].map(String::from);
        let sorts = ["Newest", "Oldest", "Title", "Channel", "Largest", "Longest"];
        let (r, _) = ui.allocate_exact_size(vec2(width, 56.0), Sense::hover());
        let kind = self.entry_mut().tab;
        let (press, _) = chips(ui, r.min + vec2(0.0, 6.0), width, &kinds, kind, &pal);
        if let Some(i) = press {
            self.entry_mut().tab = i;
        }
        let kind = self.entry_mut().tab;
        let sort = self.entry_mut().sort.min(sorts.len() - 1);
        let sw = pill_width(ui, true, sorts[sort]);
        let b = pill(
            ui,
            pos2(r.right() - sw, r.top() + 4.0),
            Some(ICON_SORT),
            sorts[sort],
            Tone::Soft,
            &pal,
        );
        let mut picked = None;
        dropdown(&b, 180.0, &pal, |ui| {
            for (i, s) in sorts.iter().enumerate() {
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

        let q = self.entry_mut().text.trim().to_lowercase();
        let mut shown: Vec<&downloads::Item> = items
            .iter()
            .filter(|i| kind == 0 || i.audio == (kind == 2))
            .filter(|i| {
                q.is_empty()
                    || [&i.video.title, &i.video.author, &i.folder]
                        .iter()
                        .any(|t| t.to_lowercase().contains(&q))
            })
            .collect();
        match sort {
            1 => shown.reverse(),
            2 => shown.sort_by_key(|i| i.video.title.to_lowercase()),
            3 => shown.sort_by_key(|i| i.video.author.to_lowercase()),
            4 => shown.sort_by_key(|i| std::cmp::Reverse(i.size)),
            5 => shown.sort_by_key(|i| std::cmp::Reverse(i.video.length)),
            _ => {}
        }
        if shown.is_empty() {
            notice(
                ui,
                &cx!(self),
                ICON_SEARCH,
                "Nothing here matches",
                "",
                None,
            );
            return;
        }
        let cards: Vec<Item> = shown.iter().map(|i| Item::Video(i.card())).collect();
        grid(ui, &mut cx!(self), &cards, 0, true);
    }
}
