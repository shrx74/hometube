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
        .on_hover_cursor(CursorIcon::PointingHand);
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

pub(super) fn letter_color(name: &str) -> Color32 {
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
    match (avatar.is_empty(), channel.is_empty()) {
        (_, true) => avatar.into(),
        (true, _) => format!("@{channel}"),
        _ => format!("{avatar}|@{channel}"),
    }
}

pub fn face_of(cx: &Cx, v: &Video) -> String {
    if v.avatar.is_empty() {
        face_key(&cx.store.known_avatar(&v.author_id), &v.author_id)
    } else {
        face_key(&v.avatar, &v.author_id)
    }
}

pub fn face(ui: &Ui, cx: &mut Cx, rect: Rect, url: &str, name: &str) {
    let max_w = if ui.ctx().pixels_per_point() > 1.25 {
        256
    } else {
        200
    };
    if let Some(t) = cx.img.get(url, max_w) {
        picture(ui, rect, &t, round(rect.width() / 2.0));
        return;
    }
    ui.painter()
        .circle_filled(rect.center(), rect.width() / 2.0, letter_color(name));
    let first = name
        .trim_start_matches('@')
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        first,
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

/// Like `picture_id`, `shown` of the way faded in.
pub(super) fn picture_tinted(
    ui: &Ui,
    rect: Rect,
    tex_id: egui::TextureId,
    size: Vec2,
    corners: CornerRadius,
    shown: f32,
) {
    let (have, want) = (
        size.x / size.y.max(1.0),
        rect.width() / rect.height().max(1.0),
    );
    let mut uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if have > want {
        let cut = (1.0 - want / have) / 2.0;
        uv = Rect::from_min_max(pos2(cut, 0.0), pos2(1.0 - cut, 1.0));
    } else if want > have {
        let cut = (1.0 - have / want) / 2.0;
        uv = Rect::from_min_max(pos2(0.0, cut), pos2(1.0, 1.0 - cut));
    }
    ui.painter().add(Shape::Rect(
        egui::epaint::RectShape::filled(rect, corners, Color32::WHITE.gamma_multiply(shown))
            .with_texture(tex_id, uv),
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

pub(super) fn thumb_ex(
    ui: &Ui,
    cx: &mut Cx,
    rect: Rect,
    v: &Video,
    radius: f32,
    allow_preview: bool,
) {
    // The "Rounded corners" setting: square pictures when it is off.
    let radius = if cx.store.data.settings.round_corners {
        radius
    } else {
        0.0
    };
    let corners = round(radius);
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
                let frac = (pos / dur).clamp(0.0, 1.0) as f32;
                let clip = ui.painter().with_clip_rect(
                    Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), rect.max)
                        .intersect(ui.clip_rect()),
                );
                clip.rect_filled(rect, corners, Color32::from_black_alpha(140));
                let mut part = rect;
                part.set_width(rect.width() * frac);
                clip.with_clip_rect(part.intersect(clip.clip_rect()))
                    .rect_filled(rect, corners, cx.pal.red);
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
    let max_w = if ui.ctx().pixels_per_point() > 1.25 {
        1280
    } else {
        720
    };
    let url = cx.display_thumb(ui, v);
    let tex = cx.img.get(&url, max_w);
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
    if v.live {
        badge(ui, rect, "LIVE", true);
    } else if v.upcoming {
        badge(ui, rect, "UPCOMING", false);
    } else if v.length > 0 {
        badge(ui, rect, &clock(v.length as f64), false);
    }
    if let Some(done) = cx.store.progress(v).filter(|d| *d > 0.01) {
        let clip = ui.painter().with_clip_rect(
            Rect::from_min_max(pos2(rect.left(), rect.bottom() - 4.0), rect.max)
                .intersect(ui.clip_rect()),
        );
        // Drawn as the thumbnail's own shape so the bar follows its round corners.
        clip.rect_filled(rect, corners, Color32::from_white_alpha(90));
        let mut part = rect;
        part.set_width(rect.width() * done);
        clip.with_clip_rect(part.intersect(clip.clip_rect()))
            .rect_filled(rect, corners, cx.pal.red);
    }
}

pub fn verified(ui: &Ui, pos: Pos2, color: Color32) {
    icon(ui.painter(), pos, ICON_CHECK_CIRCLE, 14.0, color);
}

/// A playlist's picture: two sheets peeking out behind it and how many videos it has.
pub fn playlist_thumb(ui: &Ui, cx: &mut Cx, rect: Rect, pic: &str, count: i64) {
    let p = ui.painter();
    let tint = |t| mix(cx.pal.bg, cx.pal.sub, t);
    p.rect_filled(
        rect.shrink2(vec2(16.0, 0.0)).translate(vec2(0.0, -8.0)),
        round(12.0),
        tint(0.35),
    );
    p.rect_filled(
        rect.shrink2(vec2(8.0, 0.0)).translate(vec2(0.0, -4.0)),
        round(12.0),
        tint(0.6),
    );
    p.rect_filled(
        rect.expand(1.0).translate(vec2(0.0, 0.0)),
        round(12.0),
        cx.pal.bg,
    );
    p.rect_filled(rect, round(12.0), cx.pal.skeleton);
    let max_w = if ui.ctx().pixels_per_point() > 1.25 {
        1280
    } else {
        720
    };
    if let Some(t) = cx.img.get(pic, max_w) {
        picture(ui, rect, &t, round(12.0));
    }
    let label = format!("{count} video{}", if count == 1 { "" } else { "s" });
    badge(ui, rect, &label, false);
}
