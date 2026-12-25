//! Pictures of videos, playlists and channels, and what is written on them.

use super::*;

pub(super) fn thumb_save_button(
    ui: &Ui,
    cx: &mut Cx,
    card_rect: Rect,
    pic: Rect,
    v: &Video,
    kind: &'static str,
) -> Option<Response> {
    if v.id.is_empty() {
        return None;
    }
    let own = crate::downloads::online(v);
    let save_id = ui.scope_id().with(("save-btn", kind, &own.id));
    let pass = ui.ctx().cumulative_pass_nr();
    let popup_id = save_id.with("popup");
    let was_open = egui::Popup::is_id_open(ui.ctx(), popup_id)
        || ui.ctx().data(|d| {
            d.get_temp::<u64>(save_id.with("save-pass"))
                .is_some_and(|p| p + 1 >= pass)
        });
    let visible = card_rect.intersect(ui.clip_rect());
    let hovered = visible.is_positive() && ui.rect_contains_pointer(visible);
    if !hovered && !was_open {
        return None;
    }
    let saved = cx.store.is_saved_anywhere(&own.id);
    let btn_rect = Rect::from_min_size(pic.min + vec2(6.0, 6.0), vec2(28.0, 28.0));
    let save_btn = ui
        .interact(btn_rect, save_id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .button("Save to playlist");
    let bg = if save_btn.hovered() || was_open {
        Color32::from_black_alpha(230)
    } else {
        Color32::from_black_alpha(190)
    };
    ui.painter().rect_filled(btn_rect, round(6.0), bg);
    let ic = if saved {
        ICON_BOOKMARK
    } else {
        ICON_BOOKMARK.outlined()
    };
    icon(ui.painter(), btn_rect.center(), ic, 18.0, Color32::WHITE);
    let save_btn = if was_open {
        save_btn
    } else {
        save_btn.on_hover_text(if saved {
            "Saved — edit playlists"
        } else {
            "Save to playlist"
        })
    };
    save_to_menu(&save_btn, cx, v);
    Some(save_btn)
}

/// How sharp a picture has to be: on a screen with small pixels it takes more of them.
pub fn sharpness(ui: &Ui, usual: u32, fine: u32) -> u32 {
    if ui.ctx().pixels_per_point() > 1.25 {
        fine
    } else {
        usual
    }
}

/// The place of a video's picture of this width.
pub fn screen_at(min: Pos2, width: f32) -> Rect {
    Rect::from_min_size(min, vec2(width, width * 9.0 / 16.0))
}

/// The "Rounded corners" setting: everything is square when it is off.
pub(super) fn corner(cx: &Cx, radius: f32) -> CornerRadius {
    round(if cx.store.data.settings.round_corners {
        radius
    } else {
        0.0
    })
}

/// The letter that stands for a channel without a picture.
fn first_letter(name: &str) -> String {
    let first = name.trim_start_matches('@').chars().next();
    first.unwrap_or('?').to_uppercase().to_string()
}

fn letter_color(name: &str) -> Color32 {
    const SET: [[u8; 3]; 10] = [
        [0xEF, 0x6C, 0x00],
        [0x00, 0x79, 0x6B],
        [0x51, 0x2D, 0xA8],
        [0xC2, 0x18, 0x5B],
        [0x33, 0x69, 0x1E],
        [0x02, 0x77, 0xBD],
        [0x5D, 0x40, 0x37],
        [0x45, 0x5A, 0x64],
        [0x78, 0x90, 0x9C],
        [0xAA, 0x47, 0xBC],
    ];
    let n = name
        .bytes()
        .fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let [r, g, b] = SET[(n % 10) as usize];
    Color32::from_rgb(r, g, b)
}

/// What to load for a channel's picture; falls back on asking for the channel itself.
pub fn face_key(avatar: &str, channel: &str) -> String {
    // The parts of a key are divided by "|". An imported file must not add one, nor name DeArrow,
    // which is asked only for thumbnails and only if that is turned on.
    let id = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let channel = if channel.chars().all(id) { channel } else { "" };
    let other = avatar.contains('|') || avatar.starts_with(crate::dearrow::THUMB_CDN);
    let avatar = if other { "" } else { avatar };
    match (avatar.is_empty(), channel.is_empty()) {
        (_, true) => avatar.into(),
        (true, _) => format!("@{channel}"),
        _ => format!("{avatar}|@{channel}"),
    }
}

pub fn face_of(cx: &Cx, v: &Video) -> String {
    own_face(v, |channel| cx.store.known_avatar(channel))
}

/// Its own picture of the channel goes before the one that is known from the subscriptions.
fn own_face(v: &Video, known: impl Fn(&str) -> String) -> String {
    if v.avatar.is_empty() {
        face_key(&known(&v.author_id), &v.author_id)
    } else {
        face_key(&v.avatar, &v.author_id)
    }
}

pub fn face(ui: &Ui, cx: &mut Cx, rect: Rect, url: &str, name: &str) {
    if let Some(t) = cx.img.get(url, sharpness(ui, 200, 256)) {
        picture(ui, rect, &t, round(rect.width() / 2.0));
        return;
    }
    ui.painter()
        .circle_filled(rect.center(), rect.width() / 2.0, letter_color(name));
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        first_letter(name),
        regular(rect.width() * 0.5),
        Color32::WHITE,
    );
}

/// Draws a picture filling `rect`, cropped evenly when the shapes differ.
pub fn picture(ui: &Ui, rect: Rect, tex: &egui::TextureHandle, corners: CornerRadius) {
    picture_id(ui, rect, tex.id(), tex.resolution_vec2(), corners);
}

/// Draws any registered texture ID (including zero-copy OpenGL textures) filling `rect`.
pub fn picture_id(ui: &Ui, rect: Rect, tex_id: egui::TextureId, size: Vec2, corners: CornerRadius) {
    picture_tinted(ui, rect, tex_id, size, corners, 1.0);
}

/// The middle part of a picture that has the shape of the place it goes to, from 0 to 1.
fn crop(picture: Vec2, place: Vec2) -> Rect {
    let have = picture.x / picture.y.max(1.0);
    let want = place.x / place.y.max(1.0);
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if have > want {
        whole.shrink2(vec2((1.0 - want / have) / 2.0, 0.0))
    } else if want > have {
        whole.shrink2(vec2(0.0, (1.0 - have / want) / 2.0))
    } else {
        whole
    }
}

/// Like `picture_id`, `shown` of the way faded in.
fn picture_tinted(
    ui: &Ui,
    rect: Rect,
    tex_id: egui::TextureId,
    size: Vec2,
    corners: CornerRadius,
    shown: f32,
) {
    ui.painter().add(Shape::Rect(
        egui::epaint::RectShape::filled(rect, corners, Color32::WHITE.gamma_multiply(shown))
            .with_texture(tex_id, crop(size, rect.size())),
    ));
}

pub fn badge(ui: &Ui, rect: Rect, label: &str, live: bool) {
    let g = galley(
        ui.painter(),
        label,
        &spec(medium(12.0), Color32::WHITE, 200.0, 1, 18.0),
    );
    let size = g.size() + vec2(8.0, 0.0);
    let at = Rect::from_min_size(rect.max - vec2(8.0, 8.0) - size, size);
    let fill = if live {
        Color32::from_rgba_unmultiplied(0xcc, 0, 0, 230)
    } else {
        Color32::from_black_alpha(170)
    };
    ui.painter().rect_filled(at, round(4.0), fill);
    ui.painter()
        .galley(at.min + vec2(4.0, 0.0), g, Color32::WHITE);
}

/// A video's picture with its length and how much was watched.
pub fn thumb(ui: &Ui, cx: &mut Cx, rect: Rect, v: &Video, radius: f32) {
    thumb_ex(ui, cx, rect, v, radius, false);
}

/// A video's picture with inline muted hover preview support.
pub fn thumb_preview(ui: &Ui, cx: &mut Cx, rect: Rect, v: &Video, radius: f32) {
    thumb_ex(ui, cx, rect, v, radius, true);
}

/// What is written on a video's picture, and whether it is live.
fn label_of(v: &Video) -> Option<(String, bool)> {
    if v.live {
        Some(("LIVE".into(), true))
    } else if v.upcoming {
        Some(("UPCOMING".into(), false))
    } else if v.length > 0 {
        Some((clock(v.length as f64), false))
    } else {
        None
    }
}

/// A bar along the bottom of a picture, `done` of it red. It is drawn as the picture's own shape,
/// so it follows round corners.
fn bar(
    ui: &Ui,
    pic: Rect,
    corners: CornerRadius,
    high: f32,
    rest: Color32,
    done: f32,
    red: Color32,
) {
    let strip = Rect::from_min_max(pos2(pic.left(), pic.bottom() - high), pic.max);
    let clip = ui.painter().with_clip_rect(strip.intersect(ui.clip_rect()));
    clip.rect_filled(pic, corners, rest);
    let mut part = pic;
    part.set_width(pic.width() * done);
    clip.with_clip_rect(part.intersect(clip.clip_rect()))
        .rect_filled(pic, corners, red);
}

fn thumb_ex(ui: &Ui, cx: &mut Cx, rect: Rect, v: &Video, radius: f32, allow_preview: bool) {
    let corners = corner(cx, radius);
    ui.painter().rect_filled(rect, corners, cx.pal.skeleton);
    if allow_preview {
        let visible = rect.intersect(ui.clip_rect());
        if visible.is_positive()
            && ui.rect_contains_pointer(visible)
            && !ui.ctx().egui_is_using_pointer()
        {
            cx.preview.note_hover(v);
        }
        if let Some((tex, pos, dur)) = cx.preview.active_frame(&v.id) {
            picture(ui, rect, tex, corners);
            if dur > 0.0 {
                let done = (pos / dur).clamp(0.0, 1.0) as f32;
                let rest = Color32::from_black_alpha(140);
                bar(ui, rect, corners, 3.0, rest, done, cx.pal.red);
            }
            let badge_rect = Rect::from_min_size(
                pos2(rect.right() - 30.0, rect.top() + 8.0),
                Vec2::splat(22.0),
            );
            ui.painter()
                .rect_filled(badge_rect, round(6.0), Color32::from_black_alpha(175));
            icon(
                ui.painter(),
                badge_rect.center(),
                ICON_VOLUME_OFF,
                15.0,
                Color32::WHITE,
            );
            return;
        }
    }
    let url = cx.display_thumb(ui, v);
    let tex = cx.img.get(&url, sharpness(ui, 720, 1280));
    // Pictures that were still loading fade in; ones already here are simply there.
    let shown = motion::hover(ui, Id::unique(("thumb-in", &url)), tex.is_some());
    if let Some(t) = tex {
        picture_tinted(
            ui,
            rect,
            t.id(),
            t.resolution_vec2(),
            corners,
            motion::ease(shown),
        );
    } else if let Some(path) = crate::downloads::local_path(&v.id) {
        // A song without a cover, or a file whose picture is still being made.
        let ic = if crate::downloads::is_audio(path) {
            ICON_MUSIC_NOTE
        } else {
            ICON_MOVIE.outlined()
        };
        let size = (rect.height() * 0.35).min(56.0);
        icon(ui.painter(), rect.center(), ic, size, cx.pal.sub);
    }
    let st = &cx.store.data.settings;
    let (no_length, no_bar) = (st.hide_lengths, st.hide_progress);
    // Without lengths it still says what can't be watched like any other video.
    if let Some((label, live)) = label_of(v).filter(|_| !no_length || v.live || v.upcoming) {
        badge(ui, rect, &label, live);
    }
    let done = cx.store.progress(v).filter(|d| *d > 0.01 && !no_bar);
    if let Some(done) = done {
        let rest = Color32::from_white_alpha(90);
        bar(ui, rect, corners, 4.0, rest, done, cx.pal.red);
    }
}

pub fn verified(ui: &Ui, pos: Pos2, color: Color32) {
    icon(ui.painter(), pos, ICON_CHECK_CIRCLE, 14.0, color);
}

/// A playlist's picture: two sheets peeking out behind it and how many videos it has.
pub fn playlist_thumb(ui: &Ui, cx: &mut Cx, rect: Rect, pic: &str, count: i64) {
    let sheet = |at: Rect, color| {
        ui.painter().rect_filled(at, round(12.0), color);
    };
    let behind = |by: f32| rect.shrink2(vec2(2.0 * by, 0.0)).translate(vec2(0.0, -by));
    sheet(behind(8.0), mix(cx.pal.bg, cx.pal.sub, 0.35));
    sheet(behind(4.0), mix(cx.pal.bg, cx.pal.sub, 0.6));
    sheet(rect.expand(1.0), cx.pal.bg);
    sheet(rect, cx.pal.skeleton);
    if let Some(t) = cx.img.get(pic, sharpness(ui, 720, 1280)) {
        picture(ui, rect, &t, round(12.0));
    }
    badge(ui, rect, &count_label(count), false);
}

fn count_label(videos: i64) -> String {
    format!("{videos} video{}", if videos == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_loses_the_same_on_both_sides() {
        let same = |a: Rect, b: [f32; 4]| {
            let a = [a.min.x, a.min.y, a.max.x, a.max.y];
            a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
        };
        let place = vec2(160.0, 90.0);
        assert!(same(crop(vec2(1280.0, 720.0), place), [0.0, 0.0, 1.0, 1.0]));
        // 4:3 loses bands above and below, a very wide one its ends.
        assert!(same(
            crop(vec2(480.0, 360.0), place),
            [0.0, 0.125, 1.0, 0.875]
        ));
        assert!(same(crop(vec2(320.0, 90.0), place), [0.25, 0.0, 0.75, 1.0]));
        // Neither an empty picture nor an empty place makes it something that isn't a number.
        for (have, want) in [
            (Vec2::ZERO, place),
            (place, Vec2::ZERO),
            (Vec2::ZERO, Vec2::ZERO),
        ] {
            let r = crop(have, want);
            assert!(r.min.x.is_finite() && r.max.y.is_finite(), "{r:?}");
        }
    }

    #[test]
    fn a_live_video_says_so_instead_of_its_length() {
        let label = |live, upcoming, length| {
            label_of(&Video {
                live,
                upcoming,
                length,
                ..Default::default()
            })
        };
        assert_eq!(label(true, false, 60), Some(("LIVE".into(), true)));
        assert_eq!(label(false, true, 60), Some(("UPCOMING".into(), false)));
        assert_eq!(label(false, false, 61), Some(("1:01".into(), false)));
        assert_eq!(label(false, false, 0), None);
    }

    #[test]
    fn a_single_video_is_not_videos() {
        assert_eq!(count_label(0), "0 videos");
        assert_eq!(count_label(1), "1 video");
        assert_eq!(count_label(2), "2 videos");
    }

    #[test]
    fn a_channel_without_a_picture_has_a_letter() {
        assert_eq!(first_letter("@hometube"), "H");
        assert_eq!(first_letter("élan"), "É");
        assert_eq!(first_letter("ß"), "SS");
        assert_eq!(first_letter("字幕"), "字");
        assert_eq!(first_letter("@"), "?");
        assert_eq!(first_letter(""), "?");
        assert_eq!(letter_color("A"), letter_color("A"));
    }

    #[test]
    fn a_channel_picture_falls_back_on_the_channel() {
        assert_eq!(face_key("", ""), "");
        assert_eq!(face_key("https://a/x.jpg", ""), "https://a/x.jpg");
        assert_eq!(face_key("", "UCa"), "@UCa");
        assert_eq!(face_key("https://a/x.jpg", "UCa"), "https://a/x.jpg|@UCa");
    }

    #[test]
    fn a_video_without_a_face_takes_the_one_of_a_known_channel() {
        let known = |channel: &str| format!("known-{channel}");
        let mut v = Video {
            author_id: "UC1".into(),
            ..Default::default()
        };
        assert_eq!(own_face(&v, known), "known-UC1|@UC1");
        assert_eq!(own_face(&v, |_| String::new()), "@UC1");
        v.avatar = "own".into();
        assert_eq!(own_face(&v, known), "own|@UC1");
    }

    #[test]
    fn a_picture_is_nine_high_for_sixteen_wide() {
        let at = screen_at(pos2(3.0, 4.0), 320.0);
        assert_eq!((at.min, at.size()), (pos2(3.0, 4.0), vec2(320.0, 180.0)));
    }
}
