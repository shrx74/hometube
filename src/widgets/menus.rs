//! Menus, and what is in them.

use super::*;

pub fn menu_frame(pal: &Pal) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.menu)
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(0, 8))
        .shadow(egui::Shadow {
            offset: [0, 4],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(if pal.dark { 110 } else { 40 }),
        })
}

pub fn menu_item(ui: &mut Ui, ic: Option<MaterialIcon>, label: &str, pal: &Pal) -> bool {
    let width = ui.available_width().max(200.0);
    let (rect, r) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    let t = motion::hover(ui, r.id, r.hovered());
    ui.painter().rect_filled(
        rect.shrink2(vec2(6.0, 0.0)),
        round(8.0),
        pal.fill_hover.gamma_multiply(t),
    );
    let mut x = rect.left() + 16.0;
    if let Some(ic) = ic {
        icon(
            ui.painter(),
            pos2(x + 12.0, rect.center().y),
            ic,
            22.0,
            pal.text,
        );
        x += 40.0;
    }
    text(
        ui.painter(),
        pos2(x, rect.center().y - 10.0),
        label,
        spec(regular(14.0), pal.text, rect.right() - x - 12.0, 1, 20.0),
    );
    r.clicked()
}

/// Opens a menu under a button.
pub fn dropdown(button: &Response, width: f32, pal: &Pal, content: impl FnOnce(&mut Ui)) {
    egui::Popup::menu(button)
        .frame(menu_frame(pal))
        .width(width)
        .gap(4.0)
        .show(|ui| {
            let t = motion::appear(ui.ctx(), button.id.with("menu"), 0.14);
            ui.set_opacity(t);
            ui.set_width(width);
            content(ui);
            t
        })
        .inspect(|m| {
            motion::grow_in(
                &button.ctx,
                &m.response,
                button.rect.center_bottom(),
                m.inner,
            );
        });
}

/// Copies a link to a video for Invidious or YouTube, or where the file is if it has neither.
pub(super) fn share_items(
    ui: &mut Ui,
    id: &str,
    start: i64,
    pal: &Pal,
    acts: &mut Vec<Act>,
) -> bool {
    let choices = match (
        crate::downloads::real_id(id),
        crate::downloads::local_path(id),
    ) {
        (Some(id), _) => crate::util::share_links(id, start)
            .map(|(site, link)| (format!("Copy {site} link"), link))
            .to_vec(),
        (None, Some(p)) => vec![("Copy file path".into(), p.display().to_string())],
        _ => Vec::new(),
    };
    let mut done = false;
    for (label, what) in choices {
        if menu_item(ui, Some(ICON_LINK.outlined()), &label, pal) {
            acts.push(Act::Copy(what));
            done = true;
        }
    }
    done
}

/// The menu of a Share button. `at` is how far the video is, if a link can start there.
pub fn share_menu(button: &Response, id: &str, at: Option<f64>, pal: &Pal, acts: &mut Vec<Act>) {
    const W: f32 = 250.0;
    let at = at.filter(|t| *t >= 1.0 && crate::downloads::real_id(id).is_some());
    let key = button.id.with(("share-at", id));
    egui::Popup::menu(button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(menu_frame(pal))
        .width(W)
        .gap(4.0)
        .show(|ui| {
            ui.set_opacity(motion::appear(ui.ctx(), button.id.with("menu"), 0.14));
            ui.set_width(W);
            let mut on = ui.ctx().data(|d| d.get_temp(key)).unwrap_or(false);
            let start = at.filter(|_| on).unwrap_or(0.0) as i64;
            if share_items(ui, id, start, pal, acts) {
                ui.close();
            }
            let Some(t) = at else { return };
            let (div, _) = ui.allocate_exact_size(vec2(W, 9.0), Sense::hover());
            let line = (div.left() + 12.0)..=(div.right() - 12.0);
            ui.painter()
                .hline(line, div.center().y, Stroke::new(1.0, pal.line));
            let (row, r) = ui.allocate_exact_size(vec2(W, 36.0), Sense::click());
            let r = r.on_hover_cursor(CursorIcon::PointingHand);
            let over = motion::hover(ui, r.id, r.hovered());
            let back = pal.fill_hover.gamma_multiply(over);
            ui.painter()
                .rect_filled(row.shrink2(vec2(6.0, 0.0)), round(8.0), back);
            text(
                ui.painter(),
                pos2(row.left() + 16.0, row.center().y - 10.0),
                &format!("Start at {}", crate::util::clock(t)),
                spec(regular(14.0), pal.text, W - 88.0, 1, 20.0),
            );
            let switch =
                Rect::from_center_size(pos2(row.right() - 36.0, row.center().y), vec2(40.0, 22.0));
            if r.clicked() {
                on = !on;
                ui.ctx().data_mut(|d| d.insert_temp(key, on));
            }
            paint_switch(ui, switch, on, r.id.with("switch"), over, pal);
        });
}

/// Makes something a link: a click goes there, and like in a browser the middle button, Ctrl or
/// the right-click menu opens it in a new tab. `name` is for the tab, until its page has loaded.
pub fn link(r: &Response, pal: &Pal, acts: &mut Vec<Act>, name: &str, act: impl FnOnce() -> Act) {
    let mut chosen = false;
    egui::Popup::context_menu(r)
        .frame(menu_frame(pal))
        .width(220.0)
        .show(|ui| {
            ui.set_width(220.0);
            chosen = menu_item(ui, Some(ICON_TAB.outlined()), "Open in new tab", pal);
        });
    let ctrl = r.ctx.input(|i| i.modifiers.command);
    if chosen || r.middle_clicked() || (r.clicked() && ctrl) {
        acts.push(Act::InTab(Box::new(act()), name.into()));
    } else if r.clicked() {
        acts.push(act());
    }
}

pub(super) const SAVE_W: f32 = 340.0;

/// Reusable "Save to…" popover anchored to `button`, with Watch later, custom playlists,
/// and inline playlist creation.
pub fn save_to_menu(button: &Response, cx: &mut Cx<'_>, v: &Video) {
    let pal = cx.pal;
    let own = crate::downloads::online(v);
    let v = &own;
    let later_on = cx.store.is_later(&v.id);
    let lists: Vec<(String, String, usize, bool)> = cx
        .store
        .data
        .lists
        .iter()
        .map(|l| {
            (
                l.id.clone(),
                l.name.clone(),
                l.videos.len(),
                l.videos.iter().any(|x| x.id == v.id),
            )
        })
        .collect();
    let pass_id = button.id.with("save-pass");
    let inline_id = button.id.with("inline-pl");
    let scroll_id = button.id.with("save-lists");
    egui::Popup::menu(button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(menu_frame(&pal))
        .width(SAVE_W)
        .gap(4.0)
        .show(|ui| {
            let ctx = ui.ctx().clone();
            // Read first: asking egui for anything inside `data_mut` waits for itself forever.
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|d| d.insert_temp(pass_id, pass));
            ui.set_width(SAVE_W);

            let (hdr, _) = ui.allocate_exact_size(vec2(SAVE_W, 28.0), Sense::hover());
            text(
                ui.painter(),
                pos2(hdr.left() + 16.0, hdr.center().y - 9.0),
                "Save to…",
                spec(medium(13.0), pal.sub, hdr.width() - 32.0, 1, 18.0),
            );

            let check_row = |ui: &mut Ui, label: &str, count: Option<usize>, on: bool| -> bool {
                let width = ui.available_width().max(200.0);
                let (rect, r) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
                let r = r.on_hover_cursor(CursorIcon::PointingHand);
                let t = motion::hover(ui, r.id, r.hovered());
                ui.painter().rect_filled(
                    rect.shrink2(vec2(6.0, 0.0)),
                    round(8.0),
                    pal.fill_hover.gamma_multiply(t),
                );
                let ic = if on {
                    ICON_CHECK_BOX
                } else {
                    ICON_CHECK_BOX_OUTLINE_BLANK
                };
                let ic_col = if on { pal.link } else { pal.sub };
                icon(
                    ui.painter(),
                    pos2(rect.left() + 28.0, rect.center().y),
                    ic,
                    22.0,
                    ic_col,
                );
                let count_w = if let Some(n) = count {
                    let s = n.to_string();
                    let g = galley(
                        ui.painter(),
                        &s,
                        &spec(regular(12.0), pal.sub, 60.0, 1, 18.0),
                    );
                    let w = g.size().x;
                    ui.painter().galley(
                        pos2(rect.right() - 16.0 - w, rect.center().y - 9.0),
                        g,
                        pal.sub,
                    );
                    w + 12.0
                } else {
                    0.0
                };
                let tx = rect.left() + 52.0;
                text(
                    ui.painter(),
                    pos2(tx, rect.center().y - 10.0),
                    label,
                    spec(
                        regular(14.0),
                        pal.text,
                        (rect.right() - tx - 16.0 - count_w).max(20.0),
                        1,
                        20.0,
                    ),
                );
                r.clicked()
            };

            let notes = cx
                .store
                .data
                .notes
                .iter()
                .filter(|n| n.video == v.id)
                .count();
            if check_row(ui, "Watch later", None, later_on) {
                cx.store.toggle_later(v);
            }

            if !lists.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt(scroll_id)
                    .max_height(210.0)
                    .show(ui, |ui| {
                        for (id, name, count, on) in lists {
                            if check_row(ui, &name, Some(count), on) {
                                cx.store.toggle_in_list(&id, v);
                            }
                        }
                    });
            }

            let (div, _) = ui.allocate_exact_size(vec2(SAVE_W, 9.0), Sense::hover());
            ui.painter().hline(
                (div.left() + 12.0)..=(div.right() - 12.0),
                div.center().y,
                Stroke::new(1.0, pal.line),
            );

            // Notes are written right here, one after the other.
            let (nr, _) = ui.allocate_exact_size(
                vec2(SAVE_W, 32.0 + crate::notes::LINE + 8.0),
                Sense::hover(),
            );
            let label = match notes {
                0 => "Notes".to_string(),
                n => format!("Notes · {n} saved"),
            };
            text(
                ui.painter(),
                nr.min + vec2(16.0, 6.0),
                &label,
                spec(medium(13.0), pal.sub, SAVE_W - 32.0, 1, 18.0),
            );
            let at = nr.min + vec2(12.0, 30.0);
            if let Some((when, words)) =
                crate::notes::compose(ui, &v.id, "save", at, SAVE_W - 24.0, &pal)
            {
                cx.store.add_note(v, when, &words);
            }
            let (div, _) = ui.allocate_exact_size(vec2(SAVE_W, 9.0), Sense::hover());
            ui.painter().hline(
                (div.left() + 12.0)..=(div.right() - 12.0),
                div.center().y,
                Stroke::new(1.0, pal.line),
            );
            let (mut creating, mut draft, mut focus): (bool, String, bool) = ctx
                .data(|d| d.get_temp(inline_id))
                .unwrap_or((false, String::new(), false));
            if !creating {
                if menu_item(ui, Some(ICON_ADD), "New playlist", &pal) {
                    creating = true;
                    focus = true;
                }
            } else {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add_space(12.0);
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut draft)
                            .hint_text("Playlist name")
                            .desired_width(SAVE_W - 98.0),
                    );
                    if focus {
                        edit.request_focus();
                        focus = false;
                    }
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let trimmed = draft.trim().to_string();
                    let can_create = !trimmed.is_empty();
                    let btn = ui.add_enabled(
                        can_create,
                        egui::Button::new(
                            egui::RichText::new("Create")
                                .font(medium(13.0))
                                .color(if can_create { pal.on_strong } else { pal.sub }),
                        )
                        .fill(if can_create { pal.strong } else { pal.fill })
                        .corner_radius(round(14.0)),
                    );
                    if (enter || btn.clicked()) && can_create {
                        cx.store.new_list(&trimmed, Some(v));
                        draft.clear();
                        creating = false;
                    }
                });
                ui.add_space(4.0);
            }
            ctx.data_mut(|d| d.insert_temp(inline_id, (creating, draft, focus)));
        });
}

/// The three-dot menu of a video. `from` names the saved list the video is shown in.
pub fn video_menu(ui: &Ui, cx: &mut Cx, center: Pos2, v: &Video, from: Option<&str>) {
    let rect = Rect::from_center_size(center, Vec2::splat(36.0));
    let r = hit_one_of(ui, rect, ("dots", &v.id));
    if r.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r)) {
        ui.painter().circle_filled(center, 18.0, cx.pal.fill_hover);
    }
    icon(ui.painter(), center, ICON_MORE_VERT, 22.0, cx.pal.text);
    let pal = cx.pal;
    // Playlists and links are about the video itself, also when this is the file of it.
    let own = &crate::downloads::online(v);
    let file = crate::downloads::local_path(&v.id);
    dropdown(&r, 250.0, &pal, |ui| {
        if menu_item(ui, Some(ICON_TAB.outlined()), "Open in new tab", &pal) {
            cx.acts.push(Act::InTab(Box::new(play(v)), v.title.clone()));
        }
        if menu_item(ui, Some(ICON_QUEUE_MUSIC.outlined()), "Add to queue", &pal) {
            cx.acts.push(Act::Enqueue(v.clone()));
        }
        if let Some(path) = file {
            if own.id != v.id && menu_item(ui, Some(ICON_PUBLIC), "Watch online", &pal) {
                cx.acts.push(play(own));
            }
            if menu_item(
                ui,
                Some(ICON_FOLDER_OPEN.outlined()),
                "Show in folder",
                &pal,
            ) {
                cx.acts.push(Act::Reveal(path.into()));
            }
            if menu_item(ui, Some(ICON_DELETE.outlined()), "Delete file", &pal) {
                cx.acts.push(Act::DeleteFile(path.into()));
            }
        }
        let (shown, v) = (v, own);
        let later = if cx.store.is_later(&v.id) {
            "Remove from Watch later"
        } else {
            "Save to Watch later"
        };
        if menu_item(ui, Some(ICON_SCHEDULE.outlined()), later, &pal) {
            cx.acts.push(Act::Later(v.clone()));
        }
        let noted = if cx.store.is_later(&v.id) {
            "Add a note"
        } else {
            "Save with a note"
        };
        if menu_item(ui, Some(ICON_STICKY_NOTE_2.outlined()), noted, &pal) {
            cx.acts.push(Act::Note(v.clone()));
        }
        if menu_item(
            ui,
            Some(ICON_PLAYLIST_ADD.outlined()),
            "Save to playlist",
            &pal,
        ) {
            cx.acts.push(Act::SaveTo(v.clone()));
        }
        if file.is_none()
            && !v.live
            && !v.upcoming
            && menu_item(ui, Some(ICON_DOWNLOAD), "Download", &pal)
        {
            cx.acts.push(Act::Download(vec![v.clone()], String::new()));
        }
        share_items(ui, &v.id, 0, &pal, cx.acts);
        let v = shown;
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
                url: match file {
                    Some(p) => p.display().to_string(),
                    None => format!("https://youtu.be/{}", v.id),
                },
                title: v.title.clone(),
                pos: cx.store.resume_at(v),
            });
        }
        if !v.author_id.is_empty()
            && !cx.store.is_blocked_channel(&v.author_id)
            && menu_item(ui, Some(ICON_BLOCK), "Hide channel", &pal)
        {
            cx.acts
                .push(Act::HideChannel(v.author_id.clone(), v.author.clone()));
        }
        match from {
            Some("history") => {
                if menu_item(
                    ui,
                    Some(ICON_DELETE.outlined()),
                    "Remove from history",
                    &pal,
                ) {
                    cx.acts.push(Act::ForgetSeen(v.id.clone()));
                }
            }
            Some(list)
                if menu_item(
                    ui,
                    Some(ICON_DELETE.outlined()),
                    "Remove from playlist",
                    &pal,
                ) =>
            {
                cx.acts.push(Act::RemoveFrom(list.into(), v.id.clone()));
            }
            _ => {}
        }
    });
}
