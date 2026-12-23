//! Text with links in it.

use super::*;

pub enum Piece {
    Url(String),
    Time(f64),
    Tag(String),
}

pub(super) fn pieces(text: &str) -> Vec<(String, Option<Piece>)> {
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
        let over = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|p| rect.contains(*p) && ui.clip_rect().contains(*p));
        if let Some(p) = over {
            let at = laid.place(ui.painter(), p - pos);
            let mut n = 0;
            for (s, kind) in &parts {
                n += s.len();
                if at < n {
                    if let Some(kind) = kind {
                        let r =
                            ui.interact(rect, ui.scope_id().with(("rich", salt)), Sense::click());
                        let r = r.on_hover_cursor(CursorIcon::PointingHand);
                        if r.clicked() {
                            cx.acts.push(match kind {
                                Piece::Url(u) => link_act(u),
                                Piece::Time(t) => Act::Seek(*t),
                                Piece::Tag(t) => Act::Go(Route::Search(t.clone())),
                            });
                        }
                    }
                    break;
                }
            }
        }
    }
    (g.size().y, laid.cut)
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
