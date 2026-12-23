//! The page around the player: title, buttons, description, and what is beside it.

use super::Mode;
use crate::api::*;
use crate::app::{cx, App};
use crate::downloads;
use crate::motion;
use crate::sponsor::full_labels;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Rect, Sense, Ui, UiBuilder, Vec2};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

impl App {
    pub fn watch_page(&mut self, ui: &mut Ui) {
        let view = ui.max_rect();
        let theater = self.store.data.settings.theater;
        let has_aside = !self.store.data.settings.hide_related
            || self.playing.watch.as_ref().is_some_and(|w| {
                w.queue.len() >= 2
                    || (w.video.live
                        && !self.store.data.settings.hide_chat
                        && w.chat.as_ref().is_some_and(|c| c.is_visible()))
            });
        let wide = view.width() >= 1000.0 && has_aside;
        let key = self
            .playing
            .watch
            .as_ref()
            .map(|w| w.video.id.clone())
            .unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt(("watch", key))
            .auto_shrink(false)
            .show(ui, |ui| {
                self.nudge_page(ui, view.height());
                crate::focus::follow(ui);
                ui.set_width(view.width());
                let left = ui.min_rect().left();
                let mut y = ui.cursor().top();
                if theater {
                    let h = (view.width() * 9.0 / 16.0)
                        .min(view.height() - 113.0)
                        .max(240.0);
                    let r = Rect::from_min_size(pos2(left, y), vec2(view.width(), h));
                    self.player(ui, r, Mode::Theater);
                    y = r.bottom();
                }
                let pad = 24.0;
                let side = if wide { 402.0 } else { 0.0 };
                let max_h = view.height() - 160.0;
                let mut main_w = view.width() - pad * 2.0 - if wide { side + pad } else { 0.0 };
                if !theater {
                    main_w = main_w.min((max_h.max(270.0)) * 16.0 / 9.0);
                }
                let total = main_w + if wide { side + pad } else { 0.0 };
                let x0 = left + ((view.width() - total) / 2.0).max(pad);
                y += pad;
                let top = y;
                if !theater {
                    let r = Rect::from_min_size(pos2(x0, y), vec2(main_w, main_w * 9.0 / 16.0));
                    self.player(ui, r, Mode::Page);
                    y = r.bottom() + 12.0;
                }
                let mut main = ui.new_child(
                    UiBuilder::new()
                        .id_salt("main")
                        .max_rect(Rect::from_min_size(
                            pos2(x0, y),
                            vec2(main_w, f32::INFINITY),
                        ))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                self.about(&mut main);
                self.notes_panel(&mut main);
                if !wide {
                    main.add_space(24.0);
                    self.beside(&mut main);
                }
                self.comments(&mut main);
                let mut bottom = main.min_rect().bottom();
                if wide {
                    let mut aside = ui.new_child(
                        UiBuilder::new()
                            .id_salt("aside")
                            .max_rect(Rect::from_min_size(
                                pos2(x0 + main_w + pad, top),
                                vec2(side, f32::INFINITY),
                            ))
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    self.beside(&mut aside);
                    bottom = bottom.max(aside.min_rect().bottom());
                }
                let r = ui.min_rect();
                ui.allocate_rect(
                    Rect::from_min_max(r.min, pos2(r.right(), bottom + 40.0)),
                    Sense::hover(),
                );
            });
    }

    fn about(&mut self, ui: &mut Ui) {
        let chapters = self.effective_chapters();
        let full_badges = self
            .playing
            .watch
            .as_ref()
            .filter(|_| self.store.data.settings.sponsor_block)
            .and_then(|w| w.segments.ready())
            .map(|s| full_labels(s))
            .unwrap_or_default();
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let cx = &mut cx!(self);
        let pal = cx.pal;
        let width = ui.available_width();
        let v = w.video.clone();
        let d = w.details.ready();

        // Full-video SponsorBlock labels banner if present.
        if !full_badges.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
            let mut bx = r.left();
            for (label, color) in &full_badges {
                let text_str = format!("SponsorBlock: {label} (full video)");
                let g = galley(
                    ui.painter(),
                    &text_str,
                    &spec(medium(12.0), pal.text, width - 24.0, 1, 18.0),
                );
                let br = Rect::from_min_size(pos2(bx, r.top() + 2.0), g.size() + vec2(26.0, 6.0));
                ui.painter().rect_filled(br, round(12.0), pal.fill);
                ui.painter()
                    .circle_filled(pos2(br.left() + 11.0, br.center().y), 4.0, *color);
                ui.painter()
                    .galley(pos2(br.left() + 20.0, br.top() + 3.0), g, pal.text);
                bx = br.right() + 8.0;
            }
        }

        // Apply DeArrow title on Watch page unless the user toggled "Show original".
        let dearrow_title =
            if cx.store.data.settings.dearrow && cx.store.data.settings.dearrow_titles {
                let tc = cx.store.data.settings.dearrow_title_case;
                let server = cx.store.data.settings.dearrow_server.clone();
                cx.dearrow
                    .get(ui.ctx(), cx.api, &server, &v.id)
                    .and_then(|b| b.display_title(tc))
            } else {
                None
            };
        let shown_title = if !w.show_original_branding {
            dearrow_title.clone().unwrap_or_else(|| v.title.clone())
        } else {
            v.title.clone()
        };
        let title = if shown_title.is_empty() {
            " "
        } else {
            &shown_title
        };
        let g = galley(
            ui.painter(),
            title,
            &spec(bold(20.0), pal.text, width, 2, 28.0),
        );
        let (r, _) = ui.allocate_exact_size(vec2(width, g.size().y.max(28.0)), Sense::hover());
        ui.painter().galley(r.min, g, pal.text);
        if dearrow_title.is_some() {
            let (dr, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
            let label = if w.show_original_branding {
                "Showing original title · Use DeArrow"
            } else {
                "DeArrow title · Show original"
            };
            let dg = galley(
                ui.painter(),
                label,
                &spec(medium(12.0), pal.link, width, 1, 18.0),
            );
            let hr = Rect::from_min_size(dr.min + vec2(0.0, 4.0), dg.size());
            ui.painter().galley(hr.min, dg, pal.link);
            if hit(ui, hr.expand(4.0), "dearrow-toggle").clicked() {
                w.show_original_branding = !w.show_original_branding;
            }
        }
        ui.add_space(12.0);

        // Channel on the left, buttons on the right; two lines when narrow.
        let likes = d.map(|d| d.likes).unwrap_or(0);
        let like_label = like_label(likes, cx.store.data.settings.hide_likes);
        let like_w = pill_width(ui, true, &like_label);
        let share_w = pill_width(ui, true, "Share");
        let save_w = pill_width(ui, true, "Save");
        let file = downloads::local_path(&v.id).map(|p| p.to_path_buf());
        // Playlists and links are about the video itself, also when this is the file of it.
        let own = downloads::online(&v);
        let copy = if file.is_some() {
            None
        } else {
            cx.dl.library.find(&v.id)
        };
        let job = cx.dl.job_for(&v.id);
        let dl_label: String = match &job {
            Some(j) => match (j.state, j.part()) {
                (downloads::State::Failed, _) => "Download failed".into(),
                (downloads::State::Paused, _) => "Paused".into(),
                (_, Some(p)) => format!("{:.0}%", p * 100.0),
                _ => "Starting…".into(),
            },
            None if copy.is_some() || file.is_some() => "Downloaded".into(),
            None => "Download".into(),
        };
        let show_dl = file.is_some() || (!v.live && !v.upcoming);
        let dl_w = if show_dl {
            pill_width(ui, true, &dl_label) + 8.0
        } else {
            0.0
        };
        let right_w = like_w + 8.0 + share_w + 8.0 + dl_w + save_w + 8.0 + 36.0;
        let two_lines = width < right_w + 380.0;
        let (area, _) = ui.allocate_exact_size(
            vec2(width, if two_lines { 88.0 } else { 40.0 }),
            Sense::hover(),
        );
        let at = Rect::from_min_size(area.min, Vec2::splat(40.0));
        if file.is_some() && v.author.is_empty() {
            ui.painter().circle_filled(at.center(), 20.0, pal.fill);
            icon(
                ui.painter(),
                at.center(),
                ICON_FOLDER.outlined(),
                22.0,
                pal.sub,
            );
        } else {
            let known = face_of(cx, &v);
            face(ui, cx, at, &known, &v.author);
        }
        let name_w = if two_lines {
            width - 200.0
        } else {
            width - right_w - 200.0
        };
        let by = if file.is_some() && v.author.is_empty() {
            "Your file"
        } else {
            &v.author
        };
        let g = galley(
            ui.painter(),
            by,
            &spec(medium(16.0), pal.text, name_w.max(60.0), 1, 22.0),
        );
        let subs = if cx.store.data.settings.hide_subs {
            String::new()
        } else {
            d.map(|d| d.sub_text.clone())
                .filter(|s| !s.is_empty())
                .map(|s| {
                    if s.contains("subscriber") {
                        s
                    } else {
                        format!("{s} subscribers")
                    }
                })
                .unwrap_or_default()
        };
        let sg = galley(
            ui.painter(),
            &subs,
            &spec(regular(12.0), pal.sub, name_w.max(60.0), 1, 18.0),
        );
        let nx = at.right() + 12.0;
        let nw = g.size().x + if v.verified { 20.0 } else { 0.0 };
        let block = nw.max(sg.size().x);
        let who = Rect::from_min_size(area.min, vec2(52.0 + block, 40.0));
        if !v.author_id.is_empty() {
            link(&hit(ui, who, "owner"), &pal, cx.acts, &v.author, || {
                Act::Go(Route::Channel(v.author_id.clone()))
            });
        }
        if v.verified {
            verified(ui, pos2(nx + g.size().x + 11.0, area.top() + 11.0), pal.sub);
        }
        ui.painter().galley(pos2(nx, area.top()), g, pal.text);
        ui.painter()
            .galley(pos2(nx, area.top() + 22.0), sg, pal.sub);
        if !v.author_id.is_empty() {
            subscribe_button(
                ui,
                cx,
                pos2(who.right() + 24.0, area.top() + 2.0),
                sub_of(&v),
            );
        }

        let mut x = if two_lines {
            area.left()
        } else {
            area.right() - right_w
        };
        let y = if two_lines {
            area.top() + 50.0
        } else {
            area.top() + 2.0
        };
        let liked = cx.store.is_liked(&own.id);
        let ic = if liked {
            ICON_THUMB_UP
        } else {
            ICON_THUMB_UP.outlined()
        };
        if pill(ui, pos2(x, y), Some(ic), &like_label, Tone::Soft, &pal)
            .on_hover_text(if liked {
                "Remove from Liked videos"
            } else {
                "I like this"
            })
            .clicked()
        {
            cx.acts.push(Act::Like(own.clone()));
        }
        x += like_w + 8.0;
        let r = pill(
            ui,
            pos2(x, y),
            Some(ICON_SHARE.outlined()),
            "Share",
            Tone::Soft,
            &pal,
        );
        let at = self
            .playing
            .engine
            .as_ref()
            .filter(|_| !v.live)
            .map(|e| e.status().pos);
        crate::widgets::share_menu(&r, &v.id, at, &pal, cx.acts);
        x += share_w + 8.0;
        if show_dl {
            let at = file.clone().or(copy.as_ref().map(|c| c.path.clone()));
            let ic = if job.is_none() && at.is_some() {
                ICON_DOWNLOAD_DONE
            } else {
                ICON_DOWNLOAD
            };
            let r = pill(ui, pos2(x, y), Some(ic), &dl_label, Tone::Soft, &pal);
            if job.is_some() {
                if r.clicked() {
                    cx.acts.push(Act::Go(Route::Downloads));
                }
            } else if let Some(path) = at {
                let known = file.is_none() || own.id != v.id;
                dropdown(&r, 260.0, &pal, |ui| {
                    if let Some(c) = &copy {
                        if menu_item(ui, Some(ICON_PLAY_ARROW), "Play the downloaded copy", &pal) {
                            cx.acts.push(play(&c.video));
                        }
                    } else if known && menu_item(ui, Some(ICON_PUBLIC), "Watch online", &pal) {
                        cx.acts.push(play(&own));
                    }
                    if known && menu_item(ui, Some(ICON_DOWNLOAD), "Download again", &pal) {
                        cx.acts
                            .push(Act::Download(vec![own.clone()], String::new()));
                    }
                    if menu_item(
                        ui,
                        Some(ICON_FOLDER_OPEN.outlined()),
                        "Show in folder",
                        &pal,
                    ) {
                        cx.acts.push(Act::Reveal(path.clone()));
                    }
                    if menu_item(ui, Some(ICON_DELETE.outlined()), "Delete file", &pal) {
                        cx.acts.push(Act::DeleteFile(path.clone()));
                    }
                });
            } else if r.clicked() {
                cx.acts.push(Act::Download(vec![v.clone()], String::new()));
            }
            x += dl_w;
        }
        let saved = cx.store.is_saved_anywhere(&own.id);
        let save_ic = if saved {
            ICON_BOOKMARK
        } else {
            ICON_BOOKMARK.outlined()
        };
        let r = pill(ui, pos2(x, y), Some(save_ic), "Save", Tone::Soft, &pal);
        crate::widgets::save_to_menu(&r, cx, &own);
        x += save_w + 8.0;
        let r = pill(ui, pos2(x, y), Some(ICON_MORE_HORIZ), "", Tone::Soft, &pal);
        let cur_pos = self
            .playing
            .engine
            .as_ref()
            .map(|e| e.status().pos)
            .unwrap_or(0.0);
        let stream_url = w
            .current
            .as_ref()
            .map(|q| q.url.clone())
            .unwrap_or_else(|| format!("https://youtu.be/{}", v.id));
        dropdown(&r, 270.0, &pal, |ui| {
            let label = if cx.store.is_later(&own.id) {
                "Remove from Watch later"
            } else {
                "Save to Watch later"
            };
            if menu_item(ui, Some(ICON_SCHEDULE.outlined()), label, &pal) {
                cx.acts.push(Act::Later(own.clone()));
            }
            let watched = cx.store.is_watched(&v.id);
            if menu_item(
                ui,
                Some(if watched {
                    ICON_VISIBILITY_OFF.outlined()
                } else {
                    ICON_CHECK_CIRCLE.outlined()
                }),
                if watched {
                    "Mark as unwatched"
                } else {
                    "Mark as watched"
                },
                &pal,
            ) {
                cx.acts.push(Act::MarkWatched(v.clone(), !watched));
            }
            if menu_item(ui, Some(ICON_OPEN_IN_NEW), "Open in external player", &pal) {
                cx.acts.push(Act::OpenExternal {
                    url: stream_url.clone(),
                    title: v.title.clone(),
                    pos: cur_pos,
                });
            }
            if menu_item(
                ui,
                Some(ICON_PHOTO_CAMERA.outlined()),
                "Save video screenshot",
                &pal,
            ) {
                cx.acts.push(Act::ScreenshotVideo);
            }
            let shown = w.transcript.is_some();
            if menu_item(
                ui,
                Some(ICON_NOTES),
                if shown {
                    "Hide transcript"
                } else {
                    "Show transcript"
                },
                &pal,
            ) {
                cx.acts.push(Act::Transcript);
            }
            if menu_item(ui, Some(ICON_SUBTITLES.outlined()), "Save subtitles", &pal) {
                cx.acts.push(Act::SaveSubtitles);
            }
            if !v.author_id.is_empty() && cx.store.data.settings.sponsor_block {
                let allowed = cx.store.is_sponsor_allowed(&v.author_id);
                if menu_item(
                    ui,
                    Some(ICON_SHIELD.outlined()),
                    if allowed {
                        "Enable SponsorBlock on channel"
                    } else {
                        "Allowlist channel in SponsorBlock"
                    },
                    &pal,
                ) {
                    cx.acts.push(Act::ToggleSponsorAllow(
                        v.author_id.clone(),
                        v.author.clone(),
                    ));
                }
            }
            if !v.author_id.is_empty()
                && !cx.store.is_blocked_channel(&v.author_id)
                && menu_item(ui, Some(ICON_BLOCK), "Hide channel", &pal)
            {
                cx.acts
                    .push(Act::HideChannel(v.author_id.clone(), v.author.clone()));
            }
            if (file.is_none() || own.id != v.id)
                && menu_item(ui, Some(ICON_PUBLIC), "Open on my server's page", &pal)
            {
                cx.acts
                    .push(Act::Browser(format!("{}/watch?v={}", cx.base, own.id)));
            }
        });
        ui.add_space(12.0);

        // Description box.
        let Some(d) = d else {
            let (r, _) = ui.allocate_exact_size(vec2(width, 100.0), Sense::hover());
            if w.problem.is_none() {
                ui.painter().rect_filled(r, round(12.0), pal.skeleton);
            }
            return;
        };
        let open = w.desc_open;
        let mut head = vec![];
        if !cx.store.data.settings.hide_views {
            if let Some(n) = v.views.filter(|n| *n > 0) {
                head.push(if v.live {
                    format!("{} watching now", commas(n))
                } else if open {
                    format!("{} views", commas(n))
                } else {
                    format!("{} views", short(n))
                });
            }
        }
        head.push(if open && v.published > 0 {
            date(v.published)
        } else {
            when(&v)
        });
        let head = head
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("  ");
        if head.is_empty() && d.desc.trim().is_empty() && chapters.is_empty() {
            ui.add_space(12.0);
            return;
        }
        // The box is painted behind its text once its height is known.
        let slot = ui.painter().add(egui::Shape::Noop);
        let hot = ui.painter().add(egui::Shape::Noop);
        let _ = hot;
        let o = ui.cursor().min;
        let inner = width - 24.0;
        let id = ui.scope_id().with("desc-h");
        let last_h: f32 = ui.data(|m| m.get_temp(id)).unwrap_or(100.0);
        let whole = Rect::from_min_size(o, vec2(width, last_h));
        let back = ui.interact(whole, ui.scope_id().with("desc"), Sense::click());
        let mut y = o.y + 12.0;
        y += text(
            ui.painter(),
            pos2(o.x + 12.0, y),
            &head,
            spec(medium(14.0), pal.text, inner, 1, 20.0),
        )
        .y;
        let rows = if open { usize::MAX } else { 3 };
        let (h, cut) = if d.desc.trim().is_empty() {
            (0.0, false)
        } else {
            rich(
                ui,
                cx,
                pos2(o.x + 12.0, y),
                d.desc.trim(),
                regular(14.0),
                inner,
                rows,
                "desc-text",
            )
        };
        y += h;
        if open && !chapters.is_empty() {
            y += 16.0;
            y += text(
                ui.painter(),
                pos2(o.x + 12.0, y),
                "Chapters",
                spec(medium(16.0), pal.text, inner, 1, 24.0),
            )
            .y;
            for (i, (t, name)) in chapters.iter().enumerate() {
                let r = Rect::from_min_size(pos2(o.x + 4.0, y), vec2(inner + 16.0, 28.0));
                let resp = hit(ui, r, ("chapter", i));
                {
                    let t = motion::hover(ui, resp.id, resp.hovered());
                    ui.painter()
                        .rect_filled(r, round(6.0), pal.fill_hover.gamma_multiply(t));
                }
                text(
                    ui.painter(),
                    pos2(o.x + 12.0, y + 4.0),
                    &clock(*t),
                    spec(medium(14.0), pal.link, 80.0, 1, 20.0),
                );
                text(
                    ui.painter(),
                    pos2(o.x + 84.0, y + 4.0),
                    name,
                    spec(regular(14.0), pal.text, inner - 90.0, 1, 20.0),
                );
                if resp.clicked() {
                    cx.acts.push(Act::Seek(*t));
                }
                y += 28.0;
            }
        }
        let mut toggle = false;
        if cut || open {
            if open {
                y += 12.0;
            }
            let label = if open { "Show less" } else { "...more" };
            let g = galley(
                ui.painter(),
                label,
                &spec(medium(14.0), pal.text, inner, 1, 20.0),
            );
            let r = Rect::from_min_size(pos2(o.x + 12.0, y), g.size());
            ui.painter().galley(r.min, g, pal.text);
            toggle = hit(ui, r.expand(4.0), "desc-more").clicked();
            y += 20.0;
        }
        let height = y + 12.0 - o.y;
        ui.data_mut(|m| m.insert_temp(id, height));
        let whole = Rect::from_min_size(o, vec2(width, height));
        let fill = if back.hovered() && !open {
            pal.fill_hover
        } else {
            pal.fill
        };
        ui.painter()
            .set(slot, egui::Shape::rect_filled(whole, round(12.0), fill));
        ui.advance_cursor_after_rect(whole);
        if toggle || (back.clicked() && !open && cut) {
            w.desc_open = !open;
        }
        ui.add_space(24.0);
    }

    fn beside(&mut self, ui: &mut Ui) {
        // Collapsible Live Chat panel on live streams.
        let show_chat = self.playing.watch.as_ref().is_some_and(|w| {
            w.video.live
                && !self.store.data.settings.hide_chat
                && w.chat.as_ref().is_some_and(|c| c.is_visible())
        });
        if show_chat {
            let mut chat = self.playing.watch.as_mut().and_then(|w| w.chat.take());
            if let Some(c) = &mut chat {
                c.ui(ui, &mut cx!(self), 460.0);
            }
            if let Some(w) = &mut self.playing.watch {
                w.chat = chat;
            }
        }
        self.transcript_panel(ui);
        self.queue_panel(ui);
        if self.store.data.settings.hide_related {
            return;
        }
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let cx = &mut cx!(self);
        let width = ui.available_width();
        let Some(d) = w.details.ready() else {
            if matches!(w.details, Load::Failed(_)) {
                return;
            }
            for _ in 0..8 {
                let (r, _) = ui.allocate_exact_size(vec2(width, 102.0), Sense::hover());
                let c = cx.pal.skeleton;
                let p = ui.painter();
                p.rect_filled(Rect::from_min_size(r.min, vec2(168.0, 94.0)), round(8.0), c);
                for (i, f) in [(0.0, 0.9), (28.0, 0.6)] {
                    p.rect_filled(
                        Rect::from_min_size(
                            r.min + vec2(176.0, i),
                            vec2((width - 176.0) * f, 18.0),
                        ),
                        round(4.0),
                        c,
                    );
                }
            }
            return;
        };
        let related: Vec<Video> = d
            .related
            .iter()
            .filter(|v| !cx.store.is_blocked_video(v))
            .cloned()
            .collect();
        if related.is_empty() {
            return;
        }
        let who = w.video.author.clone();
        let from_who = related.iter().filter(|v| v.author == who).count();
        if from_who > 0 && from_who < related.len() {
            let short_name: String = who.chars().take(24).collect();
            let labels = ["All".to_string(), format!("From {short_name}")];
            let (press, h) = chips(
                ui,
                ui.cursor().min,
                width,
                &labels,
                w.related_filter,
                &cx.pal,
            );
            if let Some(i) = press {
                w.related_filter = i;
            }
            ui.add_space(h + 16.0);
        }
        let mut clicked = Vec::new();
        let pal = cx.pal;
        for v in related
            .iter()
            .filter(|v| w.related_filter == 0 || v.author == who)
        {
            link(&side_row(ui, cx, v), &pal, &mut clicked, &v.title, || {
                play(v)
            });
        }
        cx.acts.extend(clicked);
    }
}

pub(super) fn link_pill(
    ui: &Ui,
    pos: egui::Pos2,
    ic: MaterialIcon,
    label: &str,
    pal: &Pal,
    salt: usize,
) -> bool {
    let g = galley(
        ui.painter(),
        label,
        &spec(medium(14.0), pal.link, 300.0, 1, 20.0),
    );
    let rect = Rect::from_min_size(pos, vec2(g.size().x + 58.0, 36.0));
    let r = hit(ui, rect, ("link-pill", salt));
    {
        let t = motion::hover(ui, r.id, r.hovered());
        ui.painter().rect_filled(
            rect,
            round(18.0),
            pal.link.gamma_multiply(0.2).gamma_multiply(t),
        );
    }
    icon(
        ui.painter(),
        pos2(rect.left() + 24.0, rect.center().y),
        ic,
        22.0,
        pal.link,
    );
    ui.painter().galley(
        pos2(rect.left() + 42.0, rect.center().y - 10.0),
        g,
        pal.link,
    );
    r.clicked()
}

/// On the like button: how many there are, unless that is unknown or the person hides them.
pub(super) fn like_label(likes: i64, hide: bool) -> String {
    if likes > 0 && !hide {
        short(likes)
    } else {
        "Like".into()
    }
}
