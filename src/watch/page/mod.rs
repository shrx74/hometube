//! The page around the player: title, buttons, description, and what is beside it.

mod about;

use super::{Mode, Watch};
use crate::api::*;
use crate::app::{cx, App};
use crate::motion;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Rect, Sense, Ui, UiBuilder, Vec2};
use egui_material_icons::MaterialIcon;

/// The space around the page's two columns, and between them.
const PAD: f32 = 24.0;
/// How wide the column beside the video is.
const SIDE: f32 = 402.0;

impl App {
    pub fn watch_page(&mut self, ui: &mut Ui) {
        let view = ui.max_rect();
        let theater = self.store.data.settings.theater;
        let wide = view.width() >= 1000.0 && self.has_aside();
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
                    let size = vec2(view.width(), theater_height(view.size()));
                    let r = Rect::from_min_size(pos2(left, y), size);
                    self.player(ui, r, Mode::Theater);
                    y = r.bottom();
                }
                let (indent, main_w) = main_column(view.size(), wide, theater);
                let x0 = left + indent;
                y += PAD;
                let top = y;
                if !theater {
                    let r = Rect::from_min_size(pos2(x0, y), vec2(main_w, main_w * 9.0 / 16.0));
                    self.player(ui, r, Mode::Page);
                    y = r.bottom() + 12.0;
                }
                let mut main = column(ui, "main", pos2(x0, y), main_w);
                self.about(&mut main);
                self.notes_panel(&mut main);
                if !wide {
                    main.add_space(24.0);
                    self.beside(&mut main);
                }
                self.comments(&mut main);
                let mut bottom = main.min_rect().bottom();
                if wide {
                    let mut aside = column(ui, "aside", pos2(x0 + main_w + PAD, top), SIDE);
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

    /// Whether there is anything to put beside the video.
    fn has_aside(&self) -> bool {
        let st = &self.store.data.settings;
        let watch = self.playing.watch.as_ref();
        !st.hide_related || watch.is_some_and(|w| w.has_company(st.hide_chat))
    }

    fn beside(&mut self, ui: &mut Ui) {
        let hide_chat = self.store.data.settings.hide_chat;
        if let Some(w) = &mut self.playing.watch {
            if w.shows_chat(hide_chat) {
                if let Some(chat) = &mut w.chat {
                    chat.ui(ui, &mut cx!(self), 460.0);
                }
            }
        }
        self.transcript_panel(ui);
        self.queue_panel(ui);
        if !self.store.data.settings.hide_related {
            self.related(ui);
        }
    }

    fn related(&mut self, ui: &mut Ui) {
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let cx = &mut cx!(self);
        let pal = cx.pal;
        let width = ui.available_width();
        let Some(d) = w.details.ready() else {
            if !matches!(w.details, Load::Failed(_)) {
                related_loading(ui, &pal, width);
            }
            return;
        };
        let blocked = cx.store.blocked();
        let related: Vec<&Video> = d.related.iter().filter(|v| !blocked.has(v)).collect();
        if related.is_empty() {
            return;
        }
        let who = &w.video.author;
        let shown = filtered(&related, who, w.related_filter);
        if let Some(label) = maker_chip(&related, who) {
            let (press, h) = chips(
                ui,
                ui.cursor().min,
                width,
                &["All".to_string(), label],
                w.related_filter,
                &pal,
            );
            if let Some(i) = press {
                w.related_filter = i;
            }
            ui.add_space(h + 16.0);
        }
        let mut clicked = Vec::new();
        for v in shown {
            link(&side_row(ui, cx, v), &pal, &mut clicked, &v.title, || {
                play(v)
            });
        }
        cx.acts.extend(clicked);
    }
}

impl Watch {
    /// Only livestreams have a chat, and not every server gives it.
    /// Whether something else than related videos is beside the video.
    fn has_company(&self, chat_hidden: bool) -> bool {
        self.queue.len() >= 2 || self.shows_chat(chat_hidden)
    }

    fn shows_chat(&self, hidden: bool) -> bool {
        self.video.live && !hidden && self.chat.as_ref().is_some_and(|c| c.is_visible())
    }
}

/// How high the player is when it goes from edge to edge.
fn theater_height(view: Vec2) -> f32 {
    (view.x * 9.0 / 16.0).min(view.y - 113.0).max(240.0)
}

/// How far from the left the column with the video starts, and how wide it is. `wide`: there is
/// a second column beside it.
fn main_column(view: Vec2, wide: bool, theater: bool) -> (f32, f32) {
    let beside = if wide { SIDE + PAD } else { 0.0 };
    let mut width = view.x - PAD * 2.0 - beside;
    if !theater {
        // The whole player and the title fit on the screen.
        width = width.min((view.y - 160.0).max(270.0) * 16.0 / 9.0);
    }
    let total = width + beside;
    (((view.x - total) / 2.0).max(PAD), width)
}

fn column(ui: &mut Ui, name: &str, at: egui::Pos2, width: f32) -> Ui {
    ui.new_child(
        UiBuilder::new()
            .id_salt(name)
            .max_rect(Rect::from_min_size(at, vec2(width, f32::INFINITY)))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    )
}

/// Grey shapes where the related videos will be.
fn related_loading(ui: &mut Ui, pal: &Pal, width: f32) {
    for _ in 0..8 {
        let (r, _) = ui.allocate_exact_size(vec2(width, 102.0), Sense::hover());
        let c = waiting_tint(ui, pal, r.min);
        let p = ui.painter();
        p.rect_filled(Rect::from_min_size(r.min, vec2(168.0, 94.0)), round(8.0), c);
        for (y, part) in [(0.0, 0.9), (28.0, 0.6)] {
            p.rect_filled(
                Rect::from_min_size(r.min + vec2(176.0, y), vec2((width - 176.0) * part, 18.0)),
                round(4.0),
                c,
            );
        }
    }
}

/// What shows with this filter. Hiding a channel can leave nothing to choose from, and then the
/// filter from before counts for nothing.
fn filtered<'a>(related: &[&'a Video], who: &str, filter: usize) -> Vec<&'a Video> {
    let all = filter == 0 || maker_chip(related, who).is_none();
    let fits = |v: &&&Video| all || v.author == who;
    related.iter().filter(fits).copied().collect()
}

/// The name of the filter for videos of the same channel, if it would leave some and hide some.
fn maker_chip(related: &[&Video], who: &str) -> Option<String> {
    let same = related.iter().filter(|v| v.author == who).count();
    let short_name: String = who.chars().take(24).collect();
    (same > 0 && same < related.len()).then(|| format!("From {short_name}"))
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
    let r = hit(ui, rect, ("link-pill", salt)).button(label);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_columns_fit_in_the_window() {
        for x in [300.0, 640.0, 999.0, 1000.0, 1440.0, 3840.0] {
            for y in [200.0, 900.0, 2160.0] {
                for theater in [false, true] {
                    let wide = x >= 1000.0;
                    let (left, width) = main_column(vec2(x, y), wide, theater);
                    let all = width + if wide { PAD + SIDE } else { 0.0 };
                    assert!(left >= PAD && width > 0.0, "{x}x{y}");
                    assert!(left + all <= x - PAD + 0.01, "{x}x{y}");
                    // In the middle, also when the player can't use all of the width.
                    assert!((left * 2.0 + all - x).abs() < 0.01, "{x}x{y}");
                }
            }
        }
    }

    #[test]
    fn the_player_leaves_room_for_the_title() {
        let (_, width) = main_column(vec2(3000.0, 900.0), true, false);
        assert_eq!(width * 9.0 / 16.0, 740.0);
        // On a very low window it stays big enough to see something.
        let (_, width) = main_column(vec2(3000.0, 200.0), true, false);
        assert_eq!(width, 480.0);
        assert_eq!(theater_height(vec2(1600.0, 900.0)), 787.0);
        assert_eq!(theater_height(vec2(800.0, 900.0)), 450.0);
        assert_eq!(theater_height(vec2(1600.0, 200.0)), 240.0);
    }

    #[test]
    fn the_filter_shows_only_when_it_makes_a_difference() {
        let by = |who: &str| Video {
            author: who.into(),
            ..Default::default()
        };
        let (a, b) = (by("Ann"), by("Bob"));
        assert_eq!(maker_chip(&[&a, &b], "Ann").as_deref(), Some("From Ann"));
        assert_eq!(maker_chip(&[&a, &a], "Ann"), None);
        assert_eq!(maker_chip(&[&b, &b], "Ann"), None);
        assert_eq!(maker_chip(&[], "Ann"), None);
    }

    #[test]
    fn a_long_name_is_cut_between_letters() {
        let (long, other) = (
            Video {
                author: "é".repeat(40),
                ..Default::default()
            },
            Video::default(),
        );
        let label = maker_chip(&[&long, &other], &long.author);
        assert_eq!(label, Some(format!("From {}", "é".repeat(24))));
    }

    #[test]
    fn the_chat_shows_only_beside_a_livestream_that_has_one() {
        let mut chat = crate::chat::LiveChat::new("a");
        chat.confirmed = true;
        let mut w = Watch {
            chat: Some(chat),
            ..Default::default()
        };
        assert!(!w.shows_chat(false));
        w.video.live = true;
        assert!(w.shows_chat(false));
        assert!(!w.shows_chat(true));
        w.chat = None;
        assert!(!w.shows_chat(false));
    }

    #[test]
    fn likes_show_unless_unknown_or_hidden() {
        assert_eq!(like_label(48_213, false), "48K");
        assert_eq!(like_label(48_213, true), "Like");
        assert_eq!(like_label(0, false), "Like");
        assert_eq!(like_label(-1, false), "Like");
    }

    #[test]
    fn a_queue_of_one_is_no_company() {
        let with = |n| Watch {
            queue: vec![Video::default(); n],
            ..Default::default()
        };
        assert!(!with(0).has_company(true));
        assert!(!with(1).has_company(true));
        assert!(with(2).has_company(true));
    }

    #[test]
    fn a_filter_that_leaves_nothing_is_forgotten() {
        let by = |who: &str| Video {
            author: who.into(),
            ..Default::default()
        };
        let (a, b) = (by("a"), by("b"));
        assert_eq!(filtered(&[&a, &b], "a", 1).len(), 1);
        assert_eq!(filtered(&[&a, &b], "a", 0).len(), 2);
        // The channel "a" was hidden while only its videos showed.
        assert_eq!(filtered(&[&b], "a", 1).len(), 1);
    }
}
