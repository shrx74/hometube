//! Text with links in it.

use super::*;

#[derive(Debug, PartialEq)]
pub enum Piece {
    Url(String),
    Time(f64),
    Tag(String),
}

fn pieces(text: &str) -> Vec<(String, Option<Piece>)> {
    let mut out: Vec<(String, Option<Piece>)> = Vec::new();
    let mut plain = String::new();
    for word in text.split_inclusive(char::is_whitespace) {
        let bare = word.trim_end();
        let core = bare.trim_end_matches([',', '.', ')', ';', '!', ']']);
        let kind = if core.starts_with("https://") || core.starts_with("http://") {
            Some(Piece::Url(core.into()))
        } else if let Some(t) = crate::api::parse_clock(core) {
            Some(Piece::Time(t))
        } else if core.len() > 1
            && core.starts_with('#')
            && core[1..].chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            Some(Piece::Tag(core.into()))
        } else {
            None
        };
        match kind {
            Some(k) => {
                if !plain.is_empty() {
                    out.push((std::mem::take(&mut plain), None));
                }
                out.push((core.into(), Some(k)));
                plain.push_str(&word[core.len()..]);
            }
            None => plain.push_str(word),
        }
    }
    if !plain.is_empty() {
        out.push((plain, None));
    }
    out
}

/// What can be pressed at this byte of the whole text.
fn piece_at(parts: &[(String, Option<Piece>)], at: usize) -> Option<&Piece> {
    let mut end = 0;
    let part = parts.iter().find(|(s, _)| {
        end += s.len();
        at < end
    });
    part?.1.as_ref()
}

fn act_of(piece: &Piece) -> Act {
    match piece {
        Piece::Url(u) => link_act(u),
        Piece::Time(t) => Act::Seek(*t),
        Piece::Tag(t) => Act::Go(Route::Search(t.clone())),
    }
}

/// Draws text whose links, times and tags can be pressed; returns its height
/// and whether some of it was cut off.
#[expect(
    clippy::too_many_arguments,
    reason = "the channel and watch pages call it like this"
)]
pub fn rich(
    ui: &Ui,
    cx: &mut Cx,
    pos: Pos2,
    body: &str,
    font: egui::FontId,
    width: f32,
    rows: usize,
    salt: impl std::hash::Hash + std::fmt::Debug,
) -> (f32, bool) {
    let id = ui.scope_id().with(("rich", salt));
    let mut job = egui::text::LayoutJob::default();
    let parts = pieces(body);
    for (s, kind) in &parts {
        job.append(
            s,
            0.0,
            egui::text::TextFormat {
                font_id: font.clone(),
                color: if kind.is_some() {
                    cx.pal.link
                } else {
                    cx.pal.text
                },
                line_height: Some(20.0),
                ..Default::default()
            },
        );
    }
    job.wrap = egui::text::TextWrapping {
        max_width: width,
        max_rows: rows,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    let laid = crate::bidi::lay(ui.painter(), job);
    let g = &laid.galley;
    let rect = Rect::from_min_size(pos, g.size());
    ui.painter().galley(pos, g.clone(), cx.pal.text);
    if parts.iter().any(|p| p.1.is_some()) {
        if ui.is_rect_visible(rect) {
            for_the_keyboard(ui, cx, pos, &laid, &parts, id);
        }
        let over = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|p| rect.contains(*p) && ui.clip_rect().contains(*p));
        if let Some(p) = over {
            let at = laid.place(ui.painter(), p - pos);
            if let Some(piece) = piece_at(&parts, at) {
                let r = ui.interact(rect, id, Sense::CLICK);
                if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    cx.acts.push(act_of(piece));
                }
            }
        }
    }
    (g.size().y, laid.cut)
}

/// Each link once more by itself, so that Tab and screen readers find it. The mouse has the text.
fn for_the_keyboard(
    ui: &Ui,
    cx: &mut Cx,
    pos: Pos2,
    laid: &crate::bidi::Laid,
    parts: &[(String, Option<Piece>)],
    id: Id,
) {
    let mut from = 0;
    for (words, piece) in parts {
        let count = words.chars().count();
        if let Some((piece, spot)) = piece.as_ref().zip(laid.spot(from, count)) {
            let at = spot.translate(pos.to_vec2());
            let r = ui.interact(at, id.with(from), Sense::click());
            if r.link_to(words).clicked() {
                cx.acts.push(act_of(piece));
            }
        }
        from += count;
    }
}

/// Video links open here; everything else opens in the web browser.
pub fn link_act(url: &str) -> Act {
    match parse_link(url) {
        Some(Link::Video(id, start)) => Act::Play {
            video: Video {
                id,
                ..Default::default()
            },
            queue: Vec::new(),
            title: String::new(),
            start: (start > 0.0).then_some(start),
        },
        Some(Link::Playlist(id)) => Act::Go(Route::Playlist(id)),
        Some(Link::Channel(id)) => Act::Go(Route::Channel(id)),
        Some(Link::Named(u)) => Act::Resolve(u),
        None => Act::Browser(url.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_times_and_tags_are_found_and_nothing_is_lost() {
        let text = "See https://a.example/x, at 1:05 (or 2:00).\n#new! # #a-b c#d";
        let parts = pieces(text);
        let all: String = parts.iter().map(|p| p.0.as_str()).collect();
        assert_eq!(all, text);
        let found: Vec<&Piece> = parts.iter().filter_map(|p| p.1.as_ref()).collect();
        // A # alone or with other signs behind it is no tag, and neither is one inside a word.
        assert_eq!(
            found,
            [
                &Piece::Url("https://a.example/x".into()),
                &Piece::Time(65.0),
                &Piece::Time(120.0),
                &Piece::Tag("#new".into()),
            ]
        );
    }

    #[test]
    fn only_the_link_itself_can_be_pressed() {
        let parts = pieces("né #a, b");
        let tag = Piece::Tag("#a".into());
        // Bytes, and the é has two of them.
        for (at, piece) in [
            (0, None),
            (3, None),
            (4, Some(&tag)),
            (5, Some(&tag)),
            (6, None),
            (8, None),
            (99, None),
        ] {
            assert_eq!(piece_at(&parts, at), piece, "{at}");
        }
        assert_eq!(piece_at(&[], 0), None);
    }

    #[test]
    fn links_to_videos_open_here_and_others_in_the_browser() {
        let Act::Play { video, start, .. } = link_act("https://youtu.be/dQw4w9WgXcQ?t=90") else {
            panic!("a video");
        };
        assert_eq!((video.id.as_str(), start), ("dQw4w9WgXcQ", Some(90.0)));
        let Act::Play { start, .. } = link_act("https://youtu.be/dQw4w9WgXcQ") else {
            panic!("a video");
        };
        assert_eq!(start, None);
        let other = "https://example.org/watch";
        assert!(matches!(link_act(other), Act::Browser(u) if u == other));
    }
}
