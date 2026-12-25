//! Menus, and what is in them.

use super::*;
use std::borrow::Cow;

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

/// Room for a line of a menu, which lights up under the pointer. The last number says how much.
pub(crate) fn menu_line(ui: &mut Ui, width: f32, pal: &Pal) -> (Rect, Response, f32) {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    let t = motion::hover(ui, r.id, r.hovered());
    ui.painter().rect_filled(
        rect.shrink2(vec2(6.0, 0.0)),
        round(8.0),
        pal.fill_hover.gamma_multiply(t),
    );
    (rect, r, t)
}

/// The thin line between two parts of a menu.
fn divider(ui: &mut Ui, width: f32, pal: &Pal) {
    let (div, _) = ui.allocate_exact_size(vec2(width, 9.0), Sense::hover());
    ui.painter().hline(
        (div.left() + 12.0)..=(div.right() - 12.0),
        div.center().y,
        Stroke::new(1.0, pal.line),
    );
}

pub fn menu_item(ui: &mut Ui, ic: Option<MaterialIcon>, label: &str, pal: &Pal) -> bool {
    let width = ui.available_width().max(200.0);
    let (rect, r, _) = menu_line(ui, width, pal);
    let r = r.named(Role::MenuItem, None, label);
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

fn popup<'a>(button: &Response, width: f32, pal: &Pal) -> egui::Popup<'a> {
    egui::Popup::menu(button)
        .frame(menu_frame(pal))
        .width(width)
        .gap(4.0)
}

/// One that stays open while things in it are pressed.
fn lasting_popup<'a>(button: &Response, width: f32, pal: &Pal) -> egui::Popup<'a> {
    popup(button, width, pal).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
}

/// A menu that is higher than the window can be scrolled.
pub fn scrolling(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let room = (ui.ctx().content_rect().height() - 40.0).max(120.0);
    // A new popup has only 400 for itself, whatever the window has.
    ui.set_max_height(room);
    egui::ScrollArea::vertical()
        .id_salt("menu")
        .max_height(room)
        .show(ui, |ui| {
            crate::focus::follow(ui);
            content(ui);
        });
}

/// Opens a menu under a button.
pub fn dropdown(button: &Response, width: f32, pal: &Pal, content: impl FnOnce(&mut Ui)) {
    popup(button, width, pal)
        .show(|ui| {
            let t = motion::appear(ui.ctx(), button.id.with("menu"), 0.14);
            ui.set_opacity(t);
            ui.set_width(width);
            scrolling(ui, content);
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

/// What can be copied to share a video: links for Invidious and YouTube, or where the file is if
/// it has neither. Each with its name in the menu.
fn share_choices(id: &str, start: i64) -> Vec<(String, String)> {
    match (
        crate::downloads::real_id(id),
        crate::downloads::local_path(id),
    ) {
        (Some(id), _) => crate::util::share_links(id, start)
            .map(|(site, link)| (format!("Copy {site} link"), link))
            .to_vec(),
        (None, Some(p)) => vec![("Copy file path".into(), p.display().to_string())],
        _ => Vec::new(),
    }
}

/// The menu of a Share button. `at` is how far the video is, if a link can start there.
pub fn share_menu(button: &Response, id: &str, at: Option<f64>, pal: &Pal, acts: &mut Vec<Act>) {
    const W: f32 = 250.0;
    let at = at.filter(|t| *t >= 1.0 && crate::downloads::real_id(id).is_some());
    let key = button.id.with(("share-at", id));
    lasting_popup(button, W, pal).show(|ui| {
        ui.set_opacity(motion::appear(ui.ctx(), button.id.with("menu"), 0.14));
        ui.set_width(W);
        let mut on = ui.ctx().data(|d| d.get_temp(key)).unwrap_or(false);
        let start = at.filter(|_| on).unwrap_or(0.0) as i64;
        for (label, what) in share_choices(id, start) {
            if menu_item(ui, Some(ICON_LINK.outlined()), &label, pal) {
                acts.push(Act::Copy(what));
                ui.close();
            }
        }
        let Some(t) = at else { return };
        divider(ui, W, pal);
        let (row, r, over) = menu_line(ui, W, pal);
        let words = format!("Start at {}", crate::util::clock(t));
        let r = r.tick(on, &words);
        text(
            ui.painter(),
            pos2(row.left() + 16.0, row.center().y - 10.0),
            &words,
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
    r.clone().link_to(name);
    let tabs = !crate::tabs::off(&r.ctx);
    let (mut chosen, mut window) = (false, false);
    egui::Popup::context_menu(r)
        .frame(menu_frame(pal))
        .width(220.0)
        .show(|ui| {
            ui.set_width(220.0);
            chosen = tabs && menu_item(ui, Some(ICON_TAB.outlined()), "Open in new tab", pal);
            window = menu_item(ui, Some(ICON_OPEN_IN_NEW), "Open in new window", pal);
        });
    let ctrl = r.ctx.input(|i| i.modifiers.command);
    if window {
        acts.push(Act::InWindow(Some(Box::new(act()))));
    } else if tabs && (chosen || r.middle_clicked() || (r.clicked() && ctrl)) {
        acts.push(Act::InTab(Box::new(act()), name.into()));
    } else if r.clicked() {
        acts.push(act());
    }
}

const SAVE_W: f32 = 340.0;

/// Reusable "Save to…" popover anchored to `button`, with Watch later, custom playlists,
/// and inline playlist creation.
pub fn save_to_menu(button: &Response, cx: &mut Cx<'_>, v: &Video) {
    let pal = cx.pal;
    lasting_popup(button, SAVE_W, &pal).show(|ui| {
        let v = &crate::downloads::online(v);
        // Read first: asking egui for anything inside `data_mut` waits for itself forever.
        let pass = ui.ctx().cumulative_pass_nr();
        ui.ctx()
            .data_mut(|d| d.insert_temp(button.id.with("save-pass"), pass));
        ui.set_width(SAVE_W);

        let (hdr, _) = ui.allocate_exact_size(vec2(SAVE_W, 28.0), Sense::hover());
        text(
            ui.painter(),
            pos2(hdr.left() + 16.0, hdr.center().y - 9.0),
            "Save to…",
            spec(medium(13.0), pal.sub, hdr.width() - 32.0, 1, 18.0),
        );
        // Counted first, as leaving Watch later may take the notes along.
        let notes = &cx.store.data.notes;
        let notes = notes.iter().filter(|n| n.video == v.id).count();
        if check_line(ui, "Watch later", None, cx.store.is_later(&v.id), &pal) {
            cx.store.toggle_later(v);
        }
        if !cx.store.data.lists.is_empty() {
            let mut pressed = None;
            egui::ScrollArea::vertical()
                .id_salt(button.id.with("save-lists"))
                .max_height(210.0)
                .show(ui, |ui| {
                    for l in &cx.store.data.lists {
                        let on = l.videos.iter().any(|x| x.id == v.id);
                        if check_line(ui, &l.name, Some(l.videos.len()), on, &pal) {
                            pressed = Some(l.id.clone());
                        }
                    }
                });
            if let Some(id) = pressed {
                cx.store.toggle_in_list(&id, v);
            }
        }
        divider(ui, SAVE_W, &pal);
        note_box(ui, cx, v, notes);
        divider(ui, SAVE_W, &pal);
        new_list_line(ui, cx, v, button.id.with("inline-pl"));
    });
}

/// A line that is on or off, with how many videos are in it.
pub fn check_line(ui: &mut Ui, label: &str, count: Option<usize>, on: bool, pal: &Pal) -> bool {
    let width = ui.available_width().max(200.0);
    let (rect, r, _) = menu_line(ui, width, pal);
    let r = r.tick(on, label);
    let (ic, ink) = if on {
        (ICON_CHECK_BOX, pal.link)
    } else {
        (ICON_CHECK_BOX_OUTLINE_BLANK, pal.sub)
    };
    let at = pos2(rect.left() + 28.0, rect.center().y);
    icon(ui.painter(), at, ic, 22.0, ink);
    let mut right = rect.right() - 16.0;
    if let Some(n) = count {
        let words = spec(regular(12.0), pal.sub, 60.0, 1, 18.0);
        let g = galley(ui.painter(), &n.to_string(), &words);
        let w = g.size().x;
        let at = pos2(right - w, rect.center().y - 9.0);
        ui.painter().galley(at, g, pal.sub);
        right -= w + 12.0;
    }
    let x = rect.left() + 52.0;
    text(
        ui.painter(),
        pos2(x, rect.center().y - 10.0),
        label,
        spec(regular(14.0), pal.text, (right - x).max(20.0), 1, 20.0),
    );
    r.clicked()
}

fn notes_label(saved: usize) -> String {
    match saved {
        0 => "Notes".into(),
        n => format!("Notes · {n} saved"),
    }
}

/// Notes are written right in the menu, one after the other.
fn note_box(ui: &mut Ui, cx: &mut Cx<'_>, v: &Video, saved: usize) {
    let height = 32.0 + crate::notes::LINE + 8.0;
    let (r, _) = ui.allocate_exact_size(vec2(SAVE_W, height), Sense::hover());
    text(
        ui.painter(),
        r.min + vec2(16.0, 6.0),
        &notes_label(saved),
        spec(medium(13.0), cx.pal.sub, SAVE_W - 32.0, 1, 18.0),
    );
    let at = r.min + vec2(12.0, 30.0);
    let done = crate::notes::compose(ui, &v.id, "save", at, SAVE_W - 24.0, &cx.pal);
    if let Some((when, words)) = done {
        cx.store.add_note(v, when, &words);
    }
}

/// A playlist that is being given its name.
#[derive(Clone, Default)]
struct NewList {
    open: bool,
    name: String,
    /// The field has just opened, so the keyboard should go there.
    focus: bool,
}

/// "New playlist", and once that is pressed a field for its name. The video goes into it.
fn new_list_line(ui: &mut Ui, cx: &mut Cx<'_>, v: &Video, id: Id) {
    let pal = cx.pal;
    let mut new: NewList = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default();
    if !new.open {
        if menu_item(ui, Some(ICON_ADD), "New playlist", &pal) {
            new.open = true;
            new.focus = true;
        }
    } else {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_space(12.0);
            let edit = ui.add(
                egui::TextEdit::singleline(&mut new.name)
                    .hint_text("Playlist name")
                    .desired_width(SAVE_W - 98.0),
            );
            name_field(&edit, "Playlist name");
            if std::mem::take(&mut new.focus) {
                edit.request_focus();
            }
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let named = !new.name.trim().is_empty();
            let (ink, fill) = if named {
                (pal.on_strong, pal.strong)
            } else {
                (pal.sub, pal.fill)
            };
            let words = egui::RichText::new("Create").font(medium(13.0)).color(ink);
            let create = egui::Button::new(words)
                .fill(fill)
                .corner_radius(round(14.0));
            let create = ui.add_enabled(named, create);
            if (enter || create.clicked()) && named {
                cx.store.new_list(new.name.trim(), Some(v));
                new = NewList::default();
            }
        });
        ui.add_space(4.0);
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, new));
}

/// The three-dot menu of a video. `from` names the saved list the video is shown in.
pub fn video_menu(ui: &Ui, cx: &mut Cx, center: Pos2, v: &Video, from: Option<&str>) {
    let rect = Rect::from_center_size(center, Vec2::splat(36.0));
    let name = format!("More for {}", v.title);
    let r = hit_one_of(ui, rect, ("dots", &v.id)).button(&name);
    if r.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r)) {
        ui.painter().circle_filled(center, 18.0, cx.pal.fill_hover);
    }
    icon(ui.painter(), center, ICON_MORE_VERT, 22.0, cx.pal.text);
    dropdown(&r, 250.0, &cx.pal, |ui| {
        for (ic, label, act) in video_choices(cx.store, v, from) {
            if menu_item(ui, Some(ic), &label, &cx.pal) {
                cx.acts.push(act);
            }
        }
    });
}

/// What can be done with a video, in the order of its menu.
fn video_choices(
    store: &Store,
    v: &Video,
    from: Option<&str>,
) -> Vec<(MaterialIcon, Cow<'static, str>, Act)> {
    // Playlists and links are about the video itself, also when this is the file of it.
    let own = crate::downloads::online(v);
    let file = crate::downloads::local_path(&v.id);
    let mut out = Vec::new();
    let mut add = |ic: MaterialIcon, label: &'static str, act| out.push((ic, label.into(), act));
    if store.data.settings.tabs {
        let tab = Act::InTab(Box::new(play(v)), v.title.clone());
        add(ICON_TAB.outlined(), "Open in new tab", tab);
    }
    let window = Act::InWindow(Some(Box::new(play(v))));
    add(ICON_OPEN_IN_NEW, "Open in new window", window);
    let queue = Act::Enqueue(v.clone());
    add(ICON_QUEUE_MUSIC.outlined(), "Add to queue", queue);
    if let Some(path) = file {
        if own.id != v.id {
            add(ICON_PUBLIC, "Watch online", play(&own));
        }
        let show = Act::Reveal(path.into());
        add(ICON_FOLDER_OPEN.outlined(), "Show in folder", show);
        let to = Act::Tidy(Tidy::Move(Moving::Files(vec![path.into()])));
        add(ICON_DRIVE_FILE_MOVE.outlined(), "Move to folder", to);
        let delete = Act::DeleteFile(path.into());
        add(ICON_DELETE.outlined(), "Delete file", delete);
    }
    let (later, note) = if store.is_later(&own.id) {
        ("Remove from Watch later", "Add a note")
    } else {
        ("Save to Watch later", "Save with a note")
    };
    add(ICON_SCHEDULE.outlined(), later, Act::Later(own.clone()));
    add(ICON_STICKY_NOTE_2.outlined(), note, Act::Note(own.clone()));
    let save = Act::SaveTo(own.clone());
    add(ICON_PLAYLIST_ADD.outlined(), "Save to playlist", save);
    if file.is_none() && !v.live && !v.upcoming {
        let get = Act::Download(vec![own.clone()], String::new());
        add(ICON_DOWNLOAD, "Download", get);
    }
    for (label, what) in share_choices(&own.id, 0) {
        out.push((ICON_LINK.outlined(), label.into(), Act::Copy(what)));
    }
    let mut add = |ic: MaterialIcon, label: &'static str, act| out.push((ic, label.into(), act));
    let watched = store.is_watched(&v.id);
    let (ic, label) = if watched {
        (ICON_VISIBILITY_OFF, "Mark as unwatched")
    } else {
        (ICON_CHECK_CIRCLE, "Mark as watched")
    };
    add(ic.outlined(), label, Act::MarkWatched(v.clone(), !watched));
    let outside = Act::OpenExternal {
        url: match file {
            Some(p) => p.display().to_string(),
            None => format!("https://youtu.be/{}", v.id),
        },
        title: v.title.clone(),
        pos: store.resume_at(v),
    };
    add(ICON_OPEN_IN_NEW, "Open in external player", outside);
    if !v.author_id.is_empty() && !store.is_blocked_channel(&v.author_id) {
        let hide = Act::HideChannel(v.author_id.clone(), v.author.clone());
        add(ICON_BLOCK, "Hide channel", hide);
    }
    let (label, act) = match from {
        None => return out,
        Some("history") => ("Remove from history", Act::ForgetSeen(v.id.clone())),
        Some(list) => (
            "Remove from playlist",
            Act::RemoveFrom(list.into(), v.id.clone()),
        ),
    };
    add(ICON_DELETE.outlined(), label, act);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str) -> Video {
        Video {
            id: id.into(),
            title: "T".into(),
            author: "A".into(),
            author_id: "UCa".into(),
            ..Default::default()
        }
    }

    /// Runs `check` with a library that is thrown away.
    fn with_store(name: &str, check: impl FnOnce(&mut Store)) {
        let tag = format!("hometube-menu-{name}-{}", std::process::id());
        let dir = std::env::temp_dir().join(tag);
        let mut store = Store::open(&dir, false, None);
        check(&mut store);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn labels(store: &Store, v: &Video, from: Option<&str>) -> Vec<String> {
        let all = video_choices(store, v, from);
        all.into_iter().map(|c| c.1.into_owned()).collect()
    }

    #[test]
    fn a_link_starts_where_the_video_is_and_a_file_without_one_gives_its_path() {
        let links = share_choices("dQw4w9WgXcQ", 0);
        assert_eq!(links.len(), 2);
        assert!(links.iter().all(|l| l.1.contains("dQw4w9WgXcQ")));
        assert!(links.iter().all(|l| !l.1.contains("t=")));
        let later = share_choices("dQw4w9WgXcQ", 90);
        assert!(later.iter().all(|l| l.1.contains("t=90")));
        assert_eq!(
            share_choices("file:/films/Holiday.mp4", 90),
            [(
                "Copy file path".to_string(),
                "/films/Holiday.mp4".to_string()
            )]
        );
        assert!(share_choices("", 0).is_empty());
    }

    #[test]
    fn the_notes_say_how_many_there_are_only_if_there_are_any() {
        assert_eq!(notes_label(0), "Notes");
        assert_eq!(notes_label(2), "Notes · 2 saved");
    }

    #[test]
    fn a_live_video_cannot_be_downloaded_and_a_file_can_be_shown_and_deleted() {
        with_store("kinds", |s| {
            let v = video("dQw4w9WgXcQ");
            assert!(labels(s, &v, None).contains(&"Download".into()));
            for (live, upcoming) in [(true, false), (false, true)] {
                let v = Video {
                    live,
                    upcoming,
                    ..v.clone()
                };
                assert!(!labels(s, &v, None).contains(&"Download".into()));
            }
            let all = labels(s, &video("file:/films/Holiday.mp4"), None);
            for (label, there) in [
                ("Show in folder", true),
                ("Delete file", true),
                ("Copy file path", true),
                ("Download", false),
                ("Watch online", false),
            ] {
                assert_eq!(all.contains(&label.into()), there, "{label}");
            }
        });
    }

    #[test]
    fn the_menu_knows_what_was_done_with_the_video_before() {
        with_store("known", |s| {
            let v = video("dQw4w9WgXcQ");
            let before = labels(s, &v, None);
            assert!(before.contains(&"Save to Watch later".into()));
            assert!(before.contains(&"Save with a note".into()));
            assert!(before.contains(&"Mark as watched".into()));
            s.toggle_later(&v);
            s.set_watched(&v, true);
            let after = labels(s, &v, None);
            assert!(after.contains(&"Remove from Watch later".into()));
            assert!(after.contains(&"Add a note".into()));
            assert!(after.contains(&"Mark as unwatched".into()));
            assert_eq!(before.len(), after.len());
        });
    }

    #[test]
    fn a_video_is_removed_from_the_list_it_is_shown_in() {
        with_store("lists", |s| {
            let v = video("dQw4w9WgXcQ");
            let last = |from| video_choices(s, &v, from).pop().unwrap();
            assert_eq!(last(None).1, "Hide channel");
            let (_, label, act) = last(Some("history"));
            assert_eq!(label, "Remove from history");
            assert!(matches!(act, Act::ForgetSeen(id) if id == v.id));
            let (_, label, act) = last(Some("l1"));
            assert_eq!(label, "Remove from playlist");
            assert!(matches!(act, Act::RemoveFrom(l, id) if l == "l1" && id == v.id));
            // A video that says nothing of its channel has none to hide.
            let nameless = Video {
                author_id: String::new(),
                ..v.clone()
            };
            assert!(!labels(s, &nameless, None).contains(&"Hide channel".into()));
        });
    }
}
