//! Videos, playlists and channels in grids and rows, and what stands there while there are none.

use super::*;

pub(super) fn channel_name(
    ui: &Ui,
    cx: &mut Cx,
    pos: Pos2,
    v: &Video,
    size: f32,
    width: f32,
) -> f32 {
    let probe = spec(regular(size), cx.pal.sub, width - 20.0, 1, size + 6.0);
    let g = galley(ui.painter(), &v.author, &probe);
    let rect = Rect::from_min_size(pos, g.size());
    let r = hit_one_of(ui, rect, ("by", &v.id));
    let ink = if r.hovered() { cx.pal.text } else { cx.pal.sub };
    ui.painter()
        .galley_with_override_text_color(pos, g.clone(), ink);
    if v.verified {
        verified(ui, pos2(rect.right() + 11.0, rect.center().y), cx.pal.sub);
    }
    if !v.author_id.is_empty() {
        link(&r, &cx.pal, cx.acts, &v.author, || {
            Act::Go(Route::Channel(v.author_id.clone()))
        });
    }
    rect.width() + if v.verified { 20.0 } else { 0.0 }
}

/// Height of a home-page card at this width.
pub fn card_height(width: f32) -> f32 {
    width * 9.0 / 16.0 + 12.0 + 44.0 + 4.0 + 40.0
}

pub fn video_card(ui: &Ui, cx: &mut Cx, rect: Rect, v: &Video, with_face: bool) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    // Files that didn't come from here have no channel to show.
    let show_channel = with_face && !(v.author.is_empty() && v.author_id.is_empty());
    let with_face = show_channel && cx.store.data.settings.card_faces;
    let r = hit(ui, rect, ("card", &v.id));
    let pic = Rect::from_min_size(rect.min, vec2(rect.width(), rect.width() * 9.0 / 16.0));
    // A soft panel behind the card that is pointed at.
    let over = motion::hover(ui, r.id, ui.rect_contains_pointer(rect));
    if over > 0.0 {
        ui.painter().rect_filled(
            rect.expand(7.0),
            round(if cx.store.data.settings.round_corners {
                16.0
            } else {
                0.0
            }),
            cx.pal.fill.gamma_multiply(over * 0.6),
        );
    }
    thumb_preview(ui, cx, pic, v, 12.0);
    let save_btn = thumb_save_button(ui, cx, rect, pic, v, "card");
    let top = pic.bottom() + 12.0;
    let mut x = rect.left();
    if with_face {
        let at = Rect::from_min_size(pos2(x, top), Vec2::splat(36.0));
        let known = face_of(cx, v);
        face(ui, cx, at, &known, &v.author);
        if !v.author_id.is_empty() {
            let r = hit(ui, at, ("face", &v.id));
            link(&r, &cx.pal, cx.acts, &v.author, || {
                Act::Go(Route::Channel(v.author_id.clone()))
            });
        }
        x += 44.0;
    }
    let width = rect.right() - x - 24.0;
    let display_title = cx.display_title(ui, v);
    let h = text(
        ui.painter(),
        pos2(x, top),
        &display_title,
        spec(medium(16.0), cx.pal.text, width, 2, 22.0),
    )
    .y;
    let y = top + h.max(22.) + 2.;
    let offset = if show_channel {
        channel_name(ui, cx, pos2(x, y), v, 14., width) + 10.
    } else {
        0.
    };
    let vtxt = cx.video_views(v);
    let meta = join_dots(&[vtxt.trim_end_matches(" views").to_string(), when(v)]);
    let len = ui
        .painter()
        .layout_no_wrap(meta.clone(), regular(14.), cx.pal.sub)
        .size()
        .x;
    let at = if width - offset >= len {
        pos2(x + offset, y)
    } else {
        pos2(x, y + 20.)
    };
    text(
        ui.painter(),
        at,
        &meta,
        spec(regular(14.), cx.pal.sub, width, 1, 20.),
    );
    let menu = pos2(rect.right() - 10., top + 12.);
    video_menu(ui, cx, menu, v, None);
    let save_hit = save_btn
        .as_ref()
        .is_some_and(|b| b.clicked() || b.hovered());
    if !save_hit {
        link(&r, &cx.pal, cx.acts, &v.title, || play(v));
    }
}

pub fn playlist_card(
    ui: &Ui,
    cx: &mut Cx,
    rect: Rect,
    title: &str,
    pic: &str,
    count: i64,
    sub: &str,
) -> Response {
    let r = hit_one_of(ui, rect, ("list", title));
    let pic_rect = Rect::from_min_size(rect.min, vec2(rect.width(), rect.width() * 9.0 / 16.0));
    playlist_thumb(ui, cx, pic_rect, pic, count);
    let y = pic_rect.bottom() + 12.0;
    let h = text(
        ui.painter(),
        pos2(rect.left(), y),
        title,
        spec(medium(14.0), cx.pal.text, rect.width() - 8.0, 2, 20.0),
    )
    .y;
    text(
        ui.painter(),
        pos2(rect.left(), y + h + 2.0),
        sub,
        spec(regular(14.0), cx.pal.sub, rect.width() - 8.0, 1, 20.0),
    );
    r
}

/// The grey of things still loading. Breathes slowly, in a wave across the page.
pub fn waiting_tint(ui: &Ui, pal: &Pal, at: Pos2) -> Color32 {
    if motion::still() {
        return pal.skeleton;
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
    let wave = ui.input(|i| i.time) as f32 * 3.6 - (at.x + at.y) * 0.004;
    mix(pal.skeleton, pal.fill, 0.5 + 0.5 * wave.sin())
}

/// Grey shapes that stand in for cards while they load.
pub fn skeleton_card(ui: &Ui, pal: &Pal, rect: Rect) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    let c = waiting_tint(ui, pal, rect.min);
    let h = rect.width() * 9.0 / 16.0;
    p.rect_filled(
        Rect::from_min_size(rect.min, vec2(rect.width(), h)),
        round(12.0),
        c,
    );
    let top = rect.top() + h + 12.0;
    p.circle_filled(pos2(rect.left() + 18.0, top + 18.0), 18.0, c);
    let x = rect.left() + 48.0;
    let w = rect.width() - 48.0;
    p.rect_filled(
        Rect::from_min_size(pos2(x, top), vec2(w * 0.9, 20.0)),
        round(4.0),
        c,
    );
    p.rect_filled(
        Rect::from_min_size(pos2(x, top + 28.0), vec2(w * 0.6, 20.0)),
        round(4.0),
        c,
    );
}

/// Cards per row for a width, moved one step by the "Videos per row" setting.
pub fn columns_for(width: f32, density: usize) -> usize {
    let base = columns(width);
    match density {
        0 if base > 1 => base - 1,
        2 if width >= 460.0 => (base + 1).min(8),
        _ => base,
    }
}

pub fn columns(width: f32) -> usize {
    if width < 620.0 {
        1
    } else if width < 920.0 {
        2
    } else if width < 1520.0 {
        3
    } else if width < 1920.0 {
        4
    } else if width < 2320.0 {
        5
    } else {
        6
    }
}

/// The grid of cards used by the home page, channels and saved lists.
pub fn grid(ui: &mut Ui, cx: &mut Cx, items: &[Item], waiting: usize, with_face: bool) {
    let gap = 16.0;
    let width = ui.available_width();
    let cols = columns_for(width, cx.store.data.settings.grid_density);
    let w = (width - gap * (cols - 1) as f32) / cols as f32;
    let h = card_height(w) + 24.0;
    let total = items.len() + waiting;
    let (area, _) =
        ui.allocate_exact_size(vec2(width, total.div_ceil(cols) as f32 * h), Sense::hover());
    for i in 0..total {
        let rect = Rect::from_min_size(
            area.min + vec2((i % cols) as f32 * (w + gap), (i / cols) as f32 * h),
            vec2(w, h - 24.0),
        );
        if !ui.is_rect_visible(rect) {
            continue;
        }
        match items.get(i) {
            None => skeleton_card(ui, &cx.pal, rect),
            Some(Item::Video(v)) => video_card(ui, cx, rect, v, with_face),
            Some(Item::Playlist(p)) => playlist_item(ui, cx, rect, p),
            Some(Item::Channel(c)) => channel_tile(ui, cx, rect, c),
        }
    }
}

pub fn playlist_item(ui: &Ui, cx: &mut Cx, rect: Rect, p: &Playlist) {
    let r = playlist_card(ui, cx, rect, &p.title, &p.thumb, p.count, &p.author);
    link(&r, &cx.pal, cx.acts, &p.title, || {
        Act::Go(Route::Playlist(p.id.clone()))
    });
}

pub(super) fn channel_tile(ui: &Ui, cx: &mut Cx, rect: Rect, c: &Channel) {
    let r = hit(ui, rect, ("ch", &c.id));
    let size = (rect.width() * 0.4).min(136.0);
    let at = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + size / 2.0 + 16.0),
        Vec2::splat(size),
    );
    face(ui, cx, at, &c.avatar, &c.name);
    let name = egui::text::LayoutJob::simple_singleline(c.name.clone(), medium(16.0), cx.pal.text);
    let name = crate::bidi::lay(ui.painter(), name).galley;
    let spot =
        Align2::CENTER_CENTER.anchor_size(pos2(rect.center().x, at.bottom() + 24.0), name.size());
    ui.painter().galley(spot.min, name, cx.pal.text);
    link(&r, &cx.pal, cx.acts, &c.name, || {
        Act::Go(Route::Channel(c.id.clone()))
    });
}

/// Draws a growing list as a grid, asking for more near its end.
pub fn feed_grid(ui: &mut Ui, cx: &mut Cx, feed: &mut Feed, with_face: bool, empty: &str) {
    let waiting = if feed.loading() {
        if feed.items.is_empty() {
            12
        } else {
            columns_for(ui.available_width(), cx.store.data.settings.grid_density)
        }
    } else {
        0
    };
    grid(ui, cx, &feed.items, waiting, with_face);
    feed_end(ui, cx, feed, empty);
}

/// The bottom of a growing list: loads more, or says why there is nothing.
pub fn feed_end(ui: &mut Ui, cx: &mut Cx, feed: &mut Feed, empty: &str) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    if let Some(e) = feed.error.clone() {
        if notice(
            ui,
            cx,
            ICON_ERROR.outlined(),
            "This didn't load",
            &e,
            Some("Try again"),
        ) {
            let ctx = ui.ctx().clone();
            feed.retry(&ctx);
        }
    } else if feed.finished() && feed.items.is_empty() {
        notice(ui, cx, ICON_VIDEO_LIBRARY.outlined(), empty, "", None);
    } else if ui.clip_rect().expand(900.0).intersects(area) {
        feed.more(ui.ctx());
    }
}

/// A centred message with an optional button; true when the button was pressed.
pub fn notice(
    ui: &mut Ui,
    cx: &Cx,
    ic: MaterialIcon,
    title: &str,
    body: &str,
    button: Option<&str>,
) -> bool {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 260.0), Sense::hover());
    let c = area.center_top();
    icon(ui.painter(), c + vec2(0.0, 60.0), ic, 64.0, cx.pal.sub);
    let center = |y: f32, s: &str, sp: TextSpec| {
        let g = galley(ui.painter(), s, &sp);
        let size = g.size();
        ui.painter()
            .galley(pos2(c.x - size.x / 2.0, area.top() + y), g, sp.color);
        size.y
    };
    let w = area.width().min(620.0);
    let mut y = 110.0;
    y += center(y, title, spec(medium(20.0), cx.pal.text, w, 2, 28.0)) + 6.0;
    if !body.is_empty() {
        y += center(y, body, spec(regular(14.0), cx.pal.sub, w, 3, 20.0)) + 14.0;
    }
    match button {
        Some(b) => {
            let bw = pill_width(ui, false, b);
            pill(
                ui,
                pos2(c.x - bw / 2.0, area.top() + y),
                None,
                b,
                Tone::Strong,
                &cx.pal,
            )
            .clicked()
        }
        None => false,
    }
}

pub fn spinner(ui: &Ui, center: Pos2, radius: f32, color: Color32) {
    let t = ui.input(|i| i.time) as f32;
    let start = t * 5.0;
    let sweep = 1.2 + (t * 2.4).sin() * 0.9 + 1.4;
    let points: Vec<Pos2> = (0..=28)
        .map(|i| {
            let a = start + sweep * i as f32 / 28.0;
            center + vec2(a.cos(), a.sin()) * radius
        })
        .collect();
    ui.painter()
        .add(Shape::line(points, Stroke::new(radius / 7.0, color)));
    ui.ctx().request_repaint();
}

/// A wide row: the picture on the left, everything about the video on the right.
pub fn video_row(
    ui: &mut Ui,
    cx: &mut Cx,
    v: &Video,
    pic_w: f32,
    from: Option<&str>,
    big: bool,
) -> Response {
    let width = ui.available_width();
    let pic_h = pic_w * 9.0 / 16.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, pic_h + 16.0), Sense::hover());
    let r = hit_one_of(ui, rect, ("row", &v.id));
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let pic = Rect::from_min_size(rect.min, vec2(pic_w, pic_h));
    thumb_preview(ui, cx, pic, v, if pic_w > 200.0 { 12.0 } else { 8.0 });
    let _save_btn = thumb_save_button(ui, cx, rect, pic, v, "row");
    let x = pic.right() + 16.0;
    let w = rect.right() - x - 44.0;
    let y = rect.top();
    let title = if big {
        spec(regular(18.0), cx.pal.text, w, 2, 26.0)
    } else {
        spec(medium(16.0), cx.pal.text, w, 2, 22.0)
    };
    let display_title = cx.display_title(ui, v);
    let mut y = y + text(ui.painter(), pos2(x, y), &display_title, title).y;
    let vtxt = cx.video_views(v);
    if big {
        y += 2.0;
        text(
            ui.painter(),
            pos2(x, y),
            &join_dots(&[vtxt, when(v)]),
            spec(regular(12.0), cx.pal.sub, w, 1, 18.0),
        );
        y += 30.0;
        let at = Rect::from_min_size(pos2(x, y), Vec2::splat(24.0));
        let known = face_of(cx, v);
        face(ui, cx, at, &known, &v.author);
        channel_name(ui, cx, pos2(x + 32.0, y + 3.0), v, 12.0, w - 32.0);
        y += 36.0;
    } else {
        y += 4.0;
        let by = channel_name(ui, cx, pos2(x, y), v, 12.0, w * 0.6);
        let mut rest = join_dots(&[vtxt, when(v)]);
        if !rest.is_empty() {
            rest = format!(" • {rest}");
        }
        text(
            ui.painter(),
            pos2(x + by, y),
            &rest,
            spec(regular(12.0), cx.pal.sub, (w - by).max(10.0), 1, 18.0),
        );
        y += 26.0;
    }
    let room = ((pic.bottom() - y) / 18.0) as usize;
    if room > 0 && !v.desc.is_empty() && pic_w > 200.0 {
        let one = v.desc.split_whitespace().collect::<Vec<_>>().join(" ");
        text(
            ui.painter(),
            pos2(x, y),
            &one,
            spec(regular(12.0), cx.pal.sub, w, room.min(2), 18.0),
        );
    }
    video_menu(
        ui,
        cx,
        pos2(rect.right() - 20.0, rect.top() + 18.0),
        v,
        from,
    );
    r
}

/// The small rows beside a playing video.
pub fn side_row(ui: &mut Ui, cx: &mut Cx, v: &Video) -> Response {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 94.0 + 8.0), Sense::hover());
    let r = hit(ui, rect, ("side", &v.id));
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let pic = Rect::from_min_size(rect.min, vec2(168.0, 94.0));
    thumb_preview(ui, cx, pic, v, 8.0);
    let _save_btn = thumb_save_button(ui, cx, rect, pic, v, "side");
    let x = pic.right() + 8.0;
    let w = rect.right() - x - 28.0;
    let display_title = cx.display_title(ui, v);
    let h = text(
        ui.painter(),
        pos2(x, rect.top()),
        &display_title,
        spec(medium(14.0), cx.pal.text, w, 2, 20.0),
    )
    .y;
    let y = rect.top() + h + 4.0;
    channel_name(ui, cx, pos2(x, y), v, 12.0, w);
    let vtxt = cx.video_views(v);
    text(
        ui.painter(),
        pos2(x, y + 18.0),
        &join_dots(&[vtxt, when(v)]),
        spec(regular(12.0), cx.pal.sub, w, 1, 18.0),
    );
    video_menu(
        ui,
        cx,
        pos2(rect.right() - 10.0, rect.top() + 12.0),
        v,
        None,
    );
    r
}
