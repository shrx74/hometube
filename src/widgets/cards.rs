//! Videos, playlists and channels in grids and rows, and what stands there while there are none.

use super::*;

/// A press on `r` leads to the channel of a video, if it says which one that is.
fn channel_link(r: &Response, cx: &mut Cx, v: &Video) {
    if !v.author_id.is_empty() {
        link(r, &cx.pal, cx.acts, &v.author, || {
            Act::Go(Route::Channel(v.author_id.clone()))
        });
    }
}

/// How often a video was watched, and when it came out.
fn numbers(cx: &Cx, v: &Video) -> String {
    let day = if cx.store.data.settings.hide_dates {
        String::new()
    } else {
        when(v)
    };
    join_dots(&[cx.video_views(v), day])
}

/// One line of small print.
fn small(ui: &Ui, cx: &Cx, pos: Pos2, words: &str, width: f32) {
    let look = spec(regular(12.0), cx.pal.sub, width, 1, 18.0);
    text(ui.painter(), pos, words, look);
}

fn channel_name(ui: &Ui, cx: &mut Cx, pos: Pos2, v: &Video, size: f32, width: f32) -> f32 {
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
    channel_link(&r, cx, v);
    rect.width() + if v.verified { 20.0 } else { 0.0 }
}

/// Height of a home-page card at this width.
pub fn card_height(width: f32) -> f32 {
    width * 9.0 / 16.0 + 12.0 + 44.0 + 4.0 + 40.0
}

/// Where the numbers go: behind the channel's name, or below it if there is no room. `name` is how
/// much of the line that takes.
fn numbers_at(line: Pos2, name: f32, numbers: f32, width: f32) -> Pos2 {
    if width - name >= numbers {
        pos2(line.x + name, line.y)
    } else {
        pos2(line.x, line.y + 20.0)
    }
}

pub fn video_card(ui: &Ui, cx: &mut Cx, rect: Rect, v: &Video, with_face: bool) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    // Files that didn't come from here have no channel to show.
    let show_channel = with_face && !(v.author.is_empty() && v.author_id.is_empty());
    let with_face = show_channel && cx.store.data.settings.card_faces;
    let r = hit(ui, rect, ("card", &v.id)).link_to(&v.title);
    let pic = screen_at(rect.min, rect.width());
    // A soft panel behind the card that is pointed at.
    let over = motion::hover(ui, r.id, ui.rect_contains_pointer(rect));
    if over > 0.0 {
        ui.painter().rect_filled(
            rect.expand(7.0),
            corner(cx, 16.0),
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
            channel_link(&r, cx, v);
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
    let meta = numbers(cx, v);
    let len = ui
        .painter()
        .layout_no_wrap(meta.clone(), regular(14.), cx.pal.sub)
        .size()
        .x;
    text(
        ui.painter(),
        numbers_at(pos2(x, y), offset, len, width),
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
    let r = hit_one_of(ui, rect, ("list", title)).link_to(title);
    let pic_rect = screen_at(rect.min, rect.width());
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
pub fn skeleton_card(ui: &Ui, pal: &Pal, rect: Rect, with_face: bool) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    let c = waiting_tint(ui, pal, rect.min);
    let pic = screen_at(rect.min, rect.width());
    p.rect_filled(pic, round(12.0), c);
    let top = pic.bottom() + 12.0;
    let indent = if with_face { 48.0 } else { 0.0 };
    if with_face {
        p.circle_filled(pos2(rect.left() + 18.0, top + 18.0), 18.0, c);
    }
    let line = |y: f32, part: f32| {
        let size = vec2((rect.width() - indent) * part, 20.0);
        let at = Rect::from_min_size(pos2(rect.left() + indent, y), size);
        p.rect_filled(at, round(4.0), c);
    };
    line(top, 0.9);
    line(top + 28.0, 0.6);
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

/// Where the things of a grid go.
struct Cells {
    cols: usize,
    /// The size of one, without the gap below it.
    size: Vec2,
    /// How far it is from one to the next.
    step: Vec2,
}

impl Cells {
    fn new(width: f32, density: usize) -> Self {
        let gap = 16.0;
        let cols = columns_for(width, density);
        let w = (width - gap * (cols - 1) as f32) / cols as f32;
        let h = card_height(w) + 24.0;
        Self {
            cols,
            size: vec2(w, h - 24.0),
            step: vec2(w + gap, h),
        }
    }

    fn height(&self, count: usize) -> f32 {
        count.div_ceil(self.cols) as f32 * self.step.y
    }

    fn at(&self, i: usize) -> Rect {
        let (col, row) = (i % self.cols, i / self.cols);
        let min = pos2(col as f32 * self.step.x, row as f32 * self.step.y);
        Rect::from_min_size(min, self.size)
    }
}

/// The grid of cards used by the home page, channels and saved lists.
pub fn grid(ui: &mut Ui, cx: &mut Cx, items: &[Item], waiting: usize, with_face: bool) {
    cells(
        ui,
        cx,
        items.len() + waiting,
        |ui, cx, rect, i| match items.get(i) {
            None => skeleton_card(ui, &cx.pal, rect, with_face),
            Some(Item::Video(v)) => video_card(ui, cx, rect, v, with_face),
            Some(Item::Playlist(p)) => playlist_item(ui, cx, rect, p),
            Some(Item::Channel(c)) => channel_tile(ui, cx, rect, c),
        },
    );
}

/// The same for videos that are kept elsewhere, so that they needn't be copied for it.
pub fn video_grid(ui: &mut Ui, cx: &mut Cx, videos: &[&Video]) {
    cells(ui, cx, videos.len(), |ui, cx, rect, i| {
        if let Some(v) = videos.get(i) {
            video_card(ui, cx, rect, v, true);
        }
    });
}

/// Makes room for `total` cards, and has those drawn that are on screen.
pub fn cells(
    ui: &mut Ui,
    cx: &mut Cx,
    total: usize,
    mut card: impl FnMut(&mut Ui, &mut Cx, Rect, usize),
) {
    let width = ui.available_width();
    let cells = Cells::new(width, cx.store.data.settings.grid_density);
    let (area, _) = ui.allocate_exact_size(vec2(width, cells.height(total)), Sense::hover());
    for i in 0..total {
        let rect = cells.at(i).translate(area.min.to_vec2());
        if ui.is_rect_visible(rect) {
            card(ui, cx, rect, i);
        }
    }
}

pub fn playlist_item(ui: &Ui, cx: &mut Cx, rect: Rect, p: &Playlist) {
    let r = playlist_card(ui, cx, rect, &p.title, &p.thumb, p.count, &p.author);
    link(&r, &cx.pal, cx.acts, &p.title, || {
        Act::Go(Route::Playlist(p.id.clone()))
    });
}

fn channel_tile(ui: &Ui, cx: &mut Cx, rect: Rect, c: &Channel) {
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

/// How many grey cards stand in for what is still loading: a page full at first, later one row.
fn stand_ins(loading: bool, there: usize, cols: usize) -> usize {
    match (loading, there) {
        (false, _) => 0,
        (true, 0) => 12,
        (true, _) => cols,
    }
}

/// What a list says when there is nothing in it, and what to do then.
pub type Empty = (&'static str, &'static str);

/// Draws a growing list as a grid, asking for more near its end.
pub fn feed_grid(ui: &mut Ui, cx: &mut Cx, feed: &mut Feed, with_face: bool, empty: Empty) {
    let cols = columns_for(ui.available_width(), cx.store.data.settings.grid_density);
    let waiting = stand_ins(feed.loading(), feed.items.len(), cols);
    grid(ui, cx, &feed.items, waiting, with_face);
    feed_end(ui, cx, feed, empty);
}

/// The bottom of a growing list: loads more, or says why there is nothing.
pub fn feed_end(ui: &mut Ui, cx: &mut Cx, feed: &mut Feed, empty: Empty) {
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
        let (title, hint) = empty;
        notice(ui, cx, ICON_VIDEO_LIBRARY.outlined(), title, hint, None);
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
    let center =
        |y: f32, s: &str, sp: TextSpec| text_in_middle(ui.painter(), c.x, area.top() + y, s, &sp);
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

/// How many lines of the description fit between `y` and the bottom of the picture.
fn description_lines(y: f32, bottom: f32) -> usize {
    (((bottom - y) / 18.0) as usize).min(2)
}

/// How tall a `video_row` with a picture of this width is.
pub fn row_height(pic_w: f32) -> f32 {
    screen_at(Pos2::ZERO, pic_w).height() + 16.0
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
    let (rect, _) = ui.allocate_exact_size(vec2(width, row_height(pic_w)), Sense::hover());
    let r = hit_one_of(ui, rect, ("row", &v.id)).link_to(&v.title);
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let pic = screen_at(rect.min, pic_w);
    thumb_preview(ui, cx, pic, v, if pic_w > 200.0 { 12.0 } else { 8.0 });
    thumb_save_button(ui, cx, rect, pic, v, "row");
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
    let numbers = numbers(cx, v);
    if big {
        y += 2.0;
        small(ui, cx, pos2(x, y), &numbers, w);
        y += 30.0;
        let at = Rect::from_min_size(pos2(x, y), Vec2::splat(24.0));
        let known = face_of(cx, v);
        face(ui, cx, at, &known, &v.author);
        channel_name(ui, cx, pos2(x + 32.0, y + 3.0), v, 12.0, w - 32.0);
        y += 36.0;
    } else {
        y += 4.0;
        let by = channel_name(ui, cx, pos2(x, y), v, 12.0, w * 0.6);
        if !numbers.is_empty() {
            let rest = format!(" • {numbers}");
            small(ui, cx, pos2(x + by, y), &rest, (w - by).max(10.0));
        }
        y += 26.0;
    }
    let room = description_lines(y, pic.bottom());
    if room > 0 && !v.desc.is_empty() && pic_w > 200.0 {
        let one = v.desc.split_whitespace().collect::<Vec<_>>().join(" ");
        text(
            ui.painter(),
            pos2(x, y),
            &one,
            spec(regular(12.0), cx.pal.sub, w, room, 18.0),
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
    let r = hit(ui, rect, ("side", &v.id)).link_to(&v.title);
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let pic = Rect::from_min_size(rect.min, vec2(168.0, 94.0));
    thumb_preview(ui, cx, pic, v, 8.0);
    thumb_save_button(ui, cx, rect, pic, v, "side");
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
    small(ui, cx, pos2(x, y + 18.0), &numbers(cx, v), w);
    video_menu(
        ui,
        cx,
        pos2(rect.right() - 10.0, rect.top() + 12.0),
        v,
        None,
    );
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fill_the_width_and_never_overlap() {
        for width in [200.0, 619.0, 620.0, 1000.0, 1600.0, 3000.0] {
            for density in 0..3 {
                let c = Cells::new(width, density);
                assert!(c.cols >= 1, "{width} {density}");
                let last = c.at(c.cols - 1);
                assert!((last.right() - width).abs() < 0.01, "{width}: {last:?}");
                let next = c.at(c.cols);
                assert_eq!(next.left(), 0.0);
                assert!(next.top() > last.bottom());
                if c.cols > 1 {
                    assert!(c.at(1).left() > c.at(0).right());
                }
                assert_eq!(c.height(0), 0.0);
                assert_eq!(c.height(1), c.height(c.cols));
                assert!(c.height(c.cols + 1) > c.at(c.cols).bottom());
            }
        }
    }

    #[test]
    fn the_density_moves_the_columns_by_one_but_never_to_none() {
        assert_eq!(columns_for(300.0, 0), 1);
        // A narrow window has no room for a second one.
        assert_eq!(columns_for(300.0, 2), 1);
        assert_eq!(columns_for(500.0, 2), 2);
        for (density, cols) in [(0, 2), (1, 3), (2, 4), (9, 3)] {
            assert_eq!(columns_for(1000.0, density), cols);
        }
        assert_eq!(columns_for(9000.0, 2), 7);
    }

    #[test]
    fn numbers_without_room_go_below_the_name() {
        let line = pos2(10.0, 50.0);
        assert_eq!(numbers_at(line, 60.0, 40.0, 100.0), pos2(70.0, 50.0));
        assert_eq!(numbers_at(line, 60.0, 40.1, 100.0), pos2(10.0, 70.0));
        assert_eq!(numbers_at(line, 0.0, 40.0, 100.0), line);
    }

    #[test]
    fn a_first_page_loads_with_more_grey_cards_than_the_next() {
        assert_eq!(stand_ins(true, 0, 3), 12);
        assert_eq!(stand_ins(true, 20, 3), 3);
        assert_eq!(stand_ins(false, 0, 3), 0);
        assert_eq!(stand_ins(false, 20, 3), 0);
    }

    #[test]
    fn a_description_takes_two_lines_at_most_and_none_without_room() {
        assert_eq!(description_lines(100.0, 90.0), 0);
        assert_eq!(description_lines(100.0, 117.9), 0);
        assert_eq!(description_lines(100.0, 118.0), 1);
        assert_eq!(description_lines(100.0, 900.0), 2);
    }

    #[test]
    fn a_card_has_room_for_its_words_below_the_picture() {
        for width in [160.0, 320.0, 500.0] {
            let picture = screen_at(Pos2::ZERO, width).height();
            assert_eq!(card_height(width) - picture, 100.0);
        }
    }
}
