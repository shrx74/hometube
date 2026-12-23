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
        let mut keep = true;
        let mut go = false;
        let mut nothing_new = false;
        let shown = egui::Modal::new(Id::unique("download-sheet"))
            .frame(menu_frame(&pal).inner_margin(24))
            .show(ctx, |ui| {
                ui.set_width(width);
                self.sheet_head(ui, &s, width);
                let room = (screen.height() - 390.0).max(140.0);
                let one = s.videos.len() == 1;
                egui::ScrollArea::vertical()
                    .id_salt("download-options")
                    .max_height(room)
                    .show(ui, |ui| {
                        ui.set_width(width - 14.0);
                        options_form(ui, &pal, &mut s.opts, s.probe.ready(), one, s.more);
                        if !one {
                            toggle_row(
                                ui,
                                "A folder for this playlist",
                                &s.title,
                                &mut s.opts.playlist_folder,
                                &pal,
                            );
                            let folder = if s.opts.playlist_folder {
                                crate::downloads::clean_name(&s.title)
                            } else {
                                String::new()
                            };
                            let already = self.downloads.library.saved_in_folder(&folder, &s.videos);
                            if already > 0 {
                                toggle_row(
                                    ui,
                                    "Skip already downloaded",
                                    &format!("{already} already saved here"),
                                    &mut s.skip_existing,
                                    &pal,
                                );
                            }
                        }
                        let (r, _) =
                            ui.allocate_exact_size(vec2(width - 14.0, 40.0), Sense::hover());
                        let (ic, label) = if s.more {
                            (ICON_KEYBOARD_ARROW_UP, "Fewer options")
                        } else {
                            (ICON_KEYBOARD_ARROW_DOWN, "All options")
                        };
                        if pill(ui, r.min, Some(ic), label, Tone::Soft, &pal).clicked() {
                            s.more = !s.more;
                        }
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
                let (r, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
                icon(
                    ui.painter(),
                    r.left_center() + vec2(10.0, 0.0),
                    ICON_FOLDER.outlined(),
                    20.0,
                    pal.sub,
                );
                let change = "Change";
                let g = galley(
                    ui.painter(),
                    change,
                    &spec(medium(14.0), pal.link, 100.0, 1, 20.0),
                );
                let cr = Rect::from_min_size(
                    pos2(r.right() - g.size().x, r.center().y - 10.0),
                    g.size(),
                );
                ui.painter().galley(cr.min, g, pal.link);
                if hit(ui, cr.expand(6.0), "dl-change").clicked() {
                    self.change_download_folder(ui.ctx());
                }
                text(
                    ui.painter(),
                    pos2(r.left() + 28.0, r.center().y - 10.0),
                    &downloads::short_path(&self.download_root()),
                    spec(regular(14.0), pal.sub, cr.left() - r.left() - 44.0, 1, 20.0),
                );
                if !s.problem.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
                    text(
                        ui.painter(),
                        r.min + vec2(0.0, 4.0),
                        &s.problem,
                        spec(regular(14.0), pal.red, width, 1, 20.0),
                    );
                }
                ui.add_space(10.0);
                let (r, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
                let sw = Rect::from_min_size(r.min + vec2(0.0, 7.0), vec2(40.0, 22.0));
                if switch(ui, sw, s.remember, ui.scope_id().with("dl-remember"), &pal).clicked() {
                    s.remember = !s.remember;
                }
                text(
                    ui.painter(),
                    r.min + vec2(50.0, 8.0),
                    "Remember these choices",
                    spec(regular(14.0), pal.sub, 220.0, 1, 20.0),
                );
                let (already, to_get) = if one {
                    (0, 1)
                } else {
                    let folder = if s.opts.playlist_folder {
                        crate::downloads::clean_name(&s.title)
                    } else {
                        String::new()
                    };
                    let already = self.downloads.library.saved_in_folder(&folder, &s.videos);
                    let to_get = if s.skip_existing {
                        s.videos.len().saturating_sub(already)
                    } else {
                        s.videos.len()
                    };
                    (already, to_get)
                };
                let ok_label = if one {
                    "Download".to_string()
                } else if to_get == 0 {
                    "Everything downloaded".to_string()
                } else if already > 0 && s.skip_existing {
                    format!("Download {to_get} new")
                } else {
                    format!("Download {to_get}")
                };
                let ok = pill_width(ui, true, &ok_label);
                let no = pill_width(ui, false, "Cancel");
                if pill(
                    ui,
                    pos2(r.right() - ok - 8.0 - no, r.top()),
                    None,
                    "Cancel",
                    Tone::Plain,
                    &pal,
                )
                .clicked()
                {
                    keep = false;
                }
                if pill(
                    ui,
                    pos2(r.right() - ok, r.top()),
                    Some(if !one && to_get == 0 {
                        ICON_CHECK
                    } else {
                        ICON_DOWNLOAD
                    }),
                    &ok_label,
                    Tone::Strong,
                    &pal,
                )
                .clicked()
                {
                    if !one && to_get == 0 {
                        nothing_new = true;
                        keep = false;
                    } else {
                        match s.opts.clip() {
                            Ok(_) => go = true,
                            Err(e) => s.problem = e,
                        }
                    }
                }
            });
        if nothing_new {
            self.toast("Everything here is already downloaded.");
            return;
        }
        if go {
            if s.remember {
                self.store.data.settings.dl = DlOptions {
                    from: String::new(),
                    to: String::new(),
                    exact: String::new(),
                    ..s.opts.clone()
                };
                self.store.touch();
            }
            if let (Some(p), [v]) = (s.probe.ready(), s.videos.as_mut_slice()) {
                if v.title.is_empty() {
                    v.title = p.title.clone();
                    v.author = p.author.clone();
                    v.length = p.length;
                }
            }
            self.start_downloads(s.videos, s.opts, &s.title, s.skip_existing);
            return;
        }
        if keep && !shown.should_close() {
            self.saving.sheet = Some(s);
        }
    }

    fn sheet_head(&mut self, ui: &mut Ui, s: &Sheet, width: f32) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(width, 90.0), Sense::hover());
        let pic = Rect::from_min_size(r.min, vec2(160.0, 90.0));
        let first = s.videos[0].clone();
        thumb(ui, &mut cx!(self), pic, &first, 8.0);
        let probe = s.probe.ready();
        let (title, by) = if s.videos.len() > 1 {
            (
                format!("Download {} videos", s.videos.len()),
                s.title.clone(),
            )
        } else {
            let pick = |a: &str, b: Option<&String>, c: &str| {
                if a.is_empty() {
                    b.cloned().unwrap_or(c.into())
                } else {
                    a.to_string()
                }
            };
            (
                pick(&first.title, probe.map(|p| &p.title), "Download video"),
                pick(&first.author, probe.map(|p| &p.author), ""),
            )
        };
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
