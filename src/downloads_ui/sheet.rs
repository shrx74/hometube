//! The window that asks how to save a video.

use super::*;

/// The open download window.
pub struct Sheet {
    pub(super) videos: Vec<Video>,
    /// The playlist's name when there is more than one video.
    pub(super) title: String,
    pub(super) opts: DlOptions,
    pub(super) probe: Load<Probe>,
    pub(super) more: bool,
    pub(super) remember: bool,
    pub skip_existing: bool,
    pub(super) problem: String,
    /// The name being typed for one, once that was chosen.
    pub(super) new_folder: Option<String>,
}

/// What was pressed at the bottom of the window.
enum Answer {
    Cancel,
    NothingNew,
    Go,
}

impl Sheet {
    fn one(&self) -> bool {
        self.videos.len() == 1
    }

    #[cfg(test)]
    pub fn goes_to(&self) -> &str {
        &self.opts.into
    }

    /// The folder for the playlist inside the download folder.
    fn folder(&self) -> String {
        self.opts.folder_for(&self.title)
    }

    /// How many are left to download when `already` of them are here.
    fn to_get(&self, already: usize) -> usize {
        if self.skip_existing {
            self.videos.len().saturating_sub(already)
        } else {
            self.videos.len()
        }
    }

    /// What the button says for a playlist.
    fn list_label(&self, already: usize) -> String {
        match self.to_get(already) {
            0 => "Everything downloaded".into(),
            n if already > 0 && self.skip_existing => format!("Download {n} new"),
            n => format!("Download {n}"),
        }
    }

    /// The two lines beside the picture. A pasted link has no names until yt-dlp has looked.
    fn names(&self) -> (String, String) {
        if self.videos.len() > 1 {
            let title = format!("Download {} videos", self.videos.len());
            return (title, self.title.clone());
        }
        let (v, probe) = (&self.videos[0], self.probe.ready());
        let title = match (v.title.as_str(), probe) {
            ("", Some(p)) => &p.title,
            ("", None) => "Download video",
            (known, _) => known,
        };
        let author = match (v.author.as_str(), probe) {
            ("", Some(p)) => &p.author,
            (known, _) => known,
        };
        (title.into(), author.into())
    }

    /// Gives a video from a pasted link the names yt-dlp has found.
    fn name_video(&mut self) {
        if let (Some(p), [v]) = (self.probe.ready(), self.videos.as_mut_slice()) {
            if v.title.is_empty() {
                v.title = p.title.clone();
                v.author = p.author.clone();
                v.length = p.length;
            }
        }
    }
}

/// What to remember for next time. A part of a video and one exact stream mean only this one.
fn usual(o: &DlOptions) -> DlOptions {
    DlOptions {
        from: String::new(),
        to: String::new(),
        exact: String::new(),
        ..o.clone()
    }
}

impl App {
    pub fn download_sheet(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.saving.sheet.take() else {
            return;
        };
        // The window is as light as a chip on the page, so its own chips are a shade lighter.
        let mut pal = self.pal;
        pal.fill = pal.fill_hover;
        pal.fill_hover = mix(pal.fill_hover, pal.text, 0.12);
        let screen = ctx.content_rect();
        let width = 640.0f32.min(screen.width() - 80.0);
        let shown = egui::Modal::new(Id::unique("download-sheet"))
            .frame(menu_frame(&pal).inner_margin(24))
            .show(ctx, |ui| {
                ui.set_width(width);
                self.sheet_head(ui, &s, width);
                let room = (screen.height() - 390.0).max(140.0);
                egui::ScrollArea::vertical()
                    .id_salt("download-options")
                    .max_height(room)
                    .show(ui, |ui| {
                        ui.set_width(width - 14.0);
                        self.sheet_options(ui, &mut s, &pal);
                    });
                ui.add_space(10.0);
                if !downloads::has_ffmpeg() {
                    note(
                        ui,
                        "ffmpeg isn't installed, so only simple files up to 360p can be saved. Install it to get every quality and format.",
                        &pal,
                    );
                    ui.add_space(6.0);
                }
                self.sheet_folder(ui, &mut s, width, &pal);
                if !s.problem.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
                    text(
                        ui.painter(),
                        r.min + vec2(0.0, 4.0),
                        &s.problem,
                        spec(regular(14.0), pal.warn, width, 1, 20.0),
                    );
                }
                ui.add_space(10.0);
                self.sheet_buttons(ui, &mut s, width, &pal)
            });
        match shown.inner {
            Some(Answer::Cancel) => {}
            Some(Answer::NothingNew) => self.toast("Everything here is already downloaded."),
            Some(Answer::Go) => {
                if s.remember {
                    self.store.data.settings.dl = usual(&s.opts);
                    self.store.touch();
                }
                s.name_video();
                self.start_downloads(s.videos, s.opts, &s.title, s.skip_existing);
            }
            None if shown.should_close() => {}
            None => self.saving.sheet = Some(s),
        }
    }

    fn sheet_options(&mut self, ui: &mut Ui, s: &mut Sheet, pal: &Pal) {
        let one = s.one();
        options_form(ui, pal, &mut s.opts, s.probe.ready(), one, s.more);
        if !one {
            toggle_row(
                ui,
                "A folder for this playlist",
                About::Now(&s.title),
                &mut s.opts.playlist_folder,
                pal,
            );
            let library = &self.downloads.library;
            let already = library.saved_in_folder(&s.folder(), &s.videos);
            if already > 0 {
                toggle_row(
                    ui,
                    "Skip already downloaded",
                    About::Now(&format!("{already} already saved here")),
                    &mut s.skip_existing,
                    pal,
                );
            }
        }
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let (ic, label) = if s.more {
            (ICON_KEYBOARD_ARROW_UP, "Fewer options")
        } else {
            (ICON_KEYBOARD_ARROW_DOWN, "All options")
        };
        if pill(ui, r.min, Some(ic), label, Tone::Soft, pal).clicked() {
            s.more = !s.more;
        }
    }

    /// Where it goes, and a link to change that.
    fn sheet_folder(&mut self, ui: &mut Ui, s: &mut Sheet, width: f32, pal: &Pal) {
        let (r, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
        icon(
            ui.painter(),
            r.left_center() + vec2(10.0, 0.0),
            ICON_FOLDER.outlined(),
            20.0,
            pal.sub,
        );
        let g = galley(
            ui.painter(),
            "Change",
            &spec(medium(14.0), pal.link, 100.0, 1, 20.0),
        );
        let cr = Rect::from_min_size(pos2(r.right() - g.size().x, r.center().y - 10.0), g.size());
        ui.painter().galley(cr.min, g, pal.link);
        let change = hit(ui, cr.expand(6.0), "dl-change").button("Change the folder");
        let root = self.download_root();
        dropdown(&change, 300.0, pal, |ui| {
            let library = &self.downloads.library;
            let all = downloads::targets(&library.items(), &library.folders());
            for to in [String::new()].into_iter().chain(all) {
                let name = match to.as_str() {
                    "" => "Downloads".to_string(),
                    to => to.replace('/', " › "),
                };
                let ic = if to == s.opts.into {
                    ICON_CHECK
                } else {
                    ICON_FOLDER.outlined()
                };
                if menu_item(ui, Some(ic), &name, pal) {
                    s.opts.into = to;
                }
            }
            let ic = Some(ICON_FOLDER_OPEN.outlined());
            if menu_item(
                ui,
                Some(ICON_CREATE_NEW_FOLDER.outlined()),
                "New folder",
                pal,
            ) {
                s.new_folder = Some(String::new());
            }
            if menu_item(ui, ic, "Another place on this computer", pal) {
                s.opts.into.clear();
                self.change_download_folder(ui.ctx());
            }
        });
        let there = match downloads::clean_folder(&s.opts.into) {
            into if into.is_empty() => root.clone(),
            into => root.join(into),
        };
        text(
            ui.painter(),
            pos2(r.left() + 28.0, r.center().y - 10.0),
            &downloads::short_path(&there),
            spec(regular(14.0), pal.sub, cr.left() - r.left() - 44.0, 1, 20.0),
        );
        self.sheet_new_folder(ui, s, width, pal);
    }

    /// The field for a new folder. It is made at once, so that it can be chosen like the others.
    fn sheet_new_folder(&mut self, ui: &mut Ui, s: &mut Sheet, width: f32, pal: &Pal) {
        let Some(name) = &mut s.new_folder else {
            return;
        };
        let (r, _) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
        let bw = pill_width(ui, true, "Create");
        let area = Rect::from_min_size(r.min, vec2(width - bw - 12.0, 44.0));
        let mut c = ui.new_child(UiBuilder::new().max_rect(area).id_salt("dl-new-folder"));
        let f = text_field(&mut c, name, "Name of the new folder", area.width(), pal);
        crate::focus::begin_in(&f);
        let enter = f.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let ic = Some(ICON_CREATE_NEW_FOLDER.outlined());
        let at = pos2(r.right() - bw, r.top() + 4.0);
        let make = pill(ui, at, ic, "Create", Tone::Soft, pal).clicked();
        if (make || enter) && !name.trim().is_empty() {
            let root = self.download_root();
            match downloads::new_folder(&root, &s.opts.into, name) {
                Ok(to) => {
                    s.opts.into = to;
                    s.new_folder = None;
                    s.problem.clear();
                    self.downloads.library.look(&root, 0);
                }
                Err(e) => s.problem = e,
            }
        }
    }

    fn sheet_buttons(
        &mut self,
        ui: &mut Ui,
        s: &mut Sheet,
        width: f32,
        pal: &Pal,
    ) -> Option<Answer> {
        let (r, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
        let sw = Rect::from_min_size(r.min + vec2(0.0, 7.0), vec2(40.0, 22.0));
        let id = ui.scope_id().with("dl-remember");
        if switch(ui, sw, s.remember, id, "Remember these choices", pal).clicked() {
            s.remember = !s.remember;
        }
        text(
            ui.painter(),
            r.min + vec2(50.0, 8.0),
            "Remember these choices",
            spec(regular(14.0), pal.sub, 220.0, 1, 20.0),
        );
        let (label, nothing) = if s.one() {
            ("Download".into(), false)
        } else {
            let library = &self.downloads.library;
            let already = library.saved_in_folder(&s.folder(), &s.videos);
            (s.list_label(already), s.to_get(already) == 0)
        };
        let ok = pill_width(ui, true, &label);
        let no = pill_width(ui, false, "Cancel");
        let mut answer = None;
        let at = pos2(r.right() - ok - 8.0 - no, r.top());
        if pill(ui, at, None, "Cancel", Tone::Plain, pal).clicked() {
            answer = Some(Answer::Cancel);
        }
        let ic = if nothing { ICON_CHECK } else { ICON_DOWNLOAD };
        let at = pos2(r.right() - ok, r.top());
        if pill(ui, at, Some(ic), &label, Tone::Strong, pal).clicked() {
            match s.opts.clip() {
                _ if nothing => answer = Some(Answer::NothingNew),
                Ok(_) => answer = Some(Answer::Go),
                Err(e) => s.problem = e,
            }
        }
        answer
    }

    fn sheet_head(&mut self, ui: &mut Ui, s: &Sheet, width: f32) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(width, 90.0), Sense::hover());
        let pic = Rect::from_min_size(r.min, vec2(160.0, 90.0));
        thumb(ui, &mut cx!(self), pic, &s.videos[0], 8.0);
        let (title, by) = s.names();
        let x = pic.right() + 16.0;
        let w = r.right() - x;
        let h = text(
            ui.painter(),
            pos2(x, r.top()),
            &title,
            spec(medium(17.0), pal.text, w, 2, 24.0),
        )
        .y;
        text(
            ui.painter(),
            pos2(x, r.top() + h + 2.0),
            &by,
            spec(regular(13.0), pal.sub, w, 1, 18.0),
        );
        let state = match &s.probe {
            Load::Busy(_) if self.downloads.version().is_none() => {
                "Getting the downloader, only this once…"
            }
            Load::Busy(_) => "Looking up the available qualities…",
            Load::Failed(e) => e,
            _ => "",
        };
        if !state.is_empty() {
            let mut sx = x;
            if matches!(s.probe, Load::Busy(_)) {
                spinner(ui, pos2(x + 7.0, r.top() + 81.0), 6.0, pal.sub);
                sx += 22.0;
            }
            text(
                ui.painter(),
                pos2(sx, r.top() + 72.0),
                state,
                spec(regular(13.0), pal.sub, r.right() - sx, 1, 18.0),
            );
        }
        ui.add_space(18.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(videos: usize) -> Sheet {
        Sheet {
            videos: vec![Video::default(); videos],
            title: "A/B: list".into(),
            opts: DlOptions::default(),
            probe: Load::Idle,
            more: false,
            remember: false,
            skip_existing: true,
            problem: String::new(),
            new_folder: None,
        }
    }

    fn found() -> Load<Probe> {
        Load::Ready(Probe {
            title: "Found".into(),
            author: "Somebody".into(),
            length: 100,
            ..Default::default()
        })
    }

    #[test]
    fn the_button_says_how_many_will_come() {
        let mut s = sheet(5);
        assert_eq!(s.list_label(0), "Download 5");
        assert_eq!(s.list_label(2), "Download 3 new");
        assert_eq!(s.list_label(5), "Everything downloaded");
        s.skip_existing = false;
        assert_eq!(s.list_label(2), "Download 5");
        assert_eq!(s.list_label(5), "Download 5");
    }

    #[test]
    fn a_playlist_gets_a_folder_only_when_wanted() {
        let mut s = sheet(2);
        s.opts.playlist_folder = false;
        assert_eq!(s.folder(), "");
        s.opts.playlist_folder = true;
        assert_eq!(s.folder(), downloads::clean_name("A/B: list"));
        assert!(!s.folder().contains('/'));
    }

    #[test]
    fn known_names_stay_and_missing_ones_come_from_yt_dlp() {
        let mut s = sheet(1);
        assert_eq!(s.names(), ("Download video".into(), String::new()));
        s.probe = found();
        assert_eq!(s.names(), ("Found".into(), "Somebody".into()));
        s.videos[0].title = "Known".into();
        assert_eq!(s.names(), ("Known".into(), "Somebody".into()));
        s.name_video();
        assert_eq!((&*s.videos[0].title, s.videos[0].length), ("Known", 0));
        s.videos[0].title.clear();
        s.name_video();
        assert_eq!((&*s.videos[0].title, s.videos[0].length), ("Found", 100));
        let s = sheet(3);
        assert_eq!(s.names(), ("Download 3 videos".into(), s.title.clone()));
    }

    #[test]
    fn what_is_only_for_one_video_is_not_remembered() {
        let o = DlOptions {
            height: 720,
            from: "0:30".into(),
            to: "1:00".into(),
            exact: "137".into(),
            ..Default::default()
        };
        let u = usual(&o);
        assert_eq!(u.height, 720);
        assert_eq!([u.from, u.to, u.exact], ["", "", ""]);
    }
}
