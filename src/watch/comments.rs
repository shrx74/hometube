//! Comments and their replies.

use super::page::link_pill;
use super::{Replies, Watch};
use crate::api::*;
use crate::app::{cx, App};
use crate::downloads;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Rect, Sense, Ui, Vec2};
use egui_material_icons::icons::*;

impl App {
    pub(super) fn comments(&mut self, ui: &mut Ui) {
        if self.store.data.settings.hide_comments {
            return;
        }
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        if w.details.ready().is_none() || w.video.live {
            return;
        }
        // A downloaded video has its comments too, as long as there is a server to ask.
        let local = downloads::local_path(&w.video.id).is_some();
        if local && !matches!(self.server.conn, crate::app::Conn::Up(_)) {
            return;
        }
        let Some(id) = self.downloads.library.yt_id_for(&w.video.id) else {
            return;
        };
        let newest = w.newest;
        let ask = {
            let (api, ctx) = (self.api.clone(), ui.ctx().clone());
            move |token: Option<String>| {
                let (api, id) = (api.clone(), id.clone());
                Fetch::run(&ctx, move || api.comments(&id, newest, token.as_deref()))
            }
        };
        let begun = self
            .playing
            .engine
            .as_ref()
            .is_none_or(|e| e.status().loaded);
        if !w.comments_asked && (begun || w.problem.is_some()) {
            w.comments_asked = true;
            w.comment_busy = Some(ask(None));
        }
        if let Some(result) = w.comment_busy.as_ref().and_then(|b| b.take()) {
            w.take_comments(result);
        }
        let cx = &mut cx!(self);
        let pal = cx.pal;
        let width = ui.available_width();
        let resort = comments_head(ui, &pal, width, w);
        ui.add_space(20.0);

        for (i, c) in w.comments.iter().enumerate() {
            let open = w.open_comments.contains(&i);
            if comment_row(ui, cx, c, 40.0, open, i as u64) {
                if open {
                    w.open_comments.remove(&i);
                } else {
                    w.open_comments.insert(i);
                }
            }
            if c.replies > 0 && !c.replies_token.is_empty() {
                let reps = w.replies.entry(c.replies_token.clone()).or_default();
                replies(ui, cx, width, c, i, reps, &ask);
            }
            ui.add_space(16.0);
        }

        comments_end(ui, &pal, width, w, &ask);
        if let Some(newest) = resort {
            w.start_comments_over(newest);
        }
    }
}

impl Watch {
    fn take_comments(&mut self, result: Result<CommentPage, String>) {
        self.comment_busy = None;
        match result {
            Ok(p) => {
                self.comment_total = self.comment_total.or(p.total);
                // An empty page with more to come would be asked for without end.
                self.comment_next = p.next.filter(|_| !p.comments.is_empty());
                self.comments.extend(p.comments);
                self.comment_error = None;
            }
            Err(e) => self.comment_error = Some(e),
        }
    }

    /// Forgets the comments, so that they are asked for again in the other order.
    fn start_comments_over(&mut self, newest: bool) {
        self.newest = newest;
        self.comments.clear();
        self.replies.clear();
        self.open_comments.clear();
        self.comment_next = None;
        self.comment_busy = None;
        self.comment_error = None;
        self.comments_asked = false;
    }
}

impl Replies {
    fn take(&mut self, result: Result<CommentPage, String>) {
        self.busy = None;
        match result {
            Ok(p) => {
                self.failed = false;
                self.next = p.next;
                self.list.extend(p.comments);
            }
            Err(_) => self.failed = true,
        }
    }

    /// Opens or closes them. True when they have to be asked for first.
    fn toggle(&mut self) -> bool {
        self.open = !self.open;
        let ask = self.open && self.list.is_empty() && self.busy.is_none();
        if ask {
            self.failed = false;
        }
        ask
    }
}

fn comments_title(total: Option<i64>) -> String {
    match total {
        Some(1) => "1 Comment".into(),
        Some(n) => format!("{} Comments", commas(n)),
        None => "Comments".into(),
    }
}

/// The line above the comments. Gives whether the newest go first, when that was chosen.
fn comments_head(ui: &mut Ui, pal: &Pal, width: f32, w: &Watch) -> Option<bool> {
    let (head, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
    let tw = text(
        ui.painter(),
        head.min + vec2(0.0, 4.0),
        &comments_title(w.comment_total),
        spec(bold(20.0), pal.text, width - 140.0, 1, 28.0),
    )
    .x;
    let mut resort = None;
    if !w.comments.is_empty() {
        let r = pill(
            ui,
            pos2(head.left() + tw + 20.0, head.top()),
            Some(ICON_SORT),
            "Sort by",
            Tone::Plain,
            pal,
        );
        dropdown(&r, 200.0, pal, |ui| {
            for (label, newest) in [("Top comments", false), ("Newest first", true)] {
                if menu_item(ui, (newest == w.newest).then_some(ICON_CHECK), label, pal) {
                    resort = Some(newest);
                }
            }
        });
    }
    resort
}

/// Below the last comment: still loading, why there are none, or the next page once it is near.
fn comments_end(
    ui: &mut Ui,
    pal: &Pal,
    width: f32,
    w: &mut Watch,
    ask: &impl Fn(Option<String>) -> Fetch<CommentPage>,
) {
    let (end, _) = ui.allocate_exact_size(vec2(width, 60.0), Sense::hover());
    if w.comment_busy.is_some() || !w.comments_asked {
        spinner(ui, end.center(), 14.0, pal.sub);
    } else if let Some(why) = &w.comment_error {
        let what = if w.comments.is_empty() {
            "The comments didn't load."
        } else {
            "More comments didn't load."
        };
        if try_again(ui, end, &format!("{what} {why}"), pal, usize::MAX) {
            w.comment_error = None;
            w.comment_busy = Some(ask(w.comment_next.clone()));
        }
    } else if w.comments.is_empty() {
        text(
            ui.painter(),
            end.min,
            "No comments to show for this video.",
            spec(regular(14.0), pal.sub, width, 2, 20.0),
        );
    } else if w.comment_next.is_some() && ui.clip_rect().expand(500.0).intersects(end) {
        w.comment_busy = Some(ask(w.comment_next.clone()));
    }
}

/// Says what didn't load, with a button behind it. True when that was pressed.
fn try_again(ui: &Ui, at: Rect, what: &str, pal: &Pal, salt: usize) -> bool {
    const BUTTON: f32 = 130.0;
    let look = spec(regular(14.0), pal.sub, at.width() - BUTTON, 2, 20.0);
    let w = text(ui.painter(), at.min + vec2(0.0, 8.0), what, look).x;
    let place = at.min + vec2(w + 4.0, 0.0);
    link_pill(ui, place, ICON_REFRESH, "Try again", pal, salt)
}

fn replies_label(n: i64) -> String {
    format!("{n} repl{}", if n == 1 { "y" } else { "ies" })
}

/// The replies to the comment `c`, which is number `i`: the button for them, and the open ones.
fn replies(
    ui: &mut Ui,
    cx: &mut Cx,
    width: f32,
    c: &Comment,
    i: usize,
    reps: &mut Replies,
    ask: &impl Fn(Option<String>) -> Fetch<CommentPage>,
) {
    let pal = cx.pal;
    if let Some(result) = reps.busy.as_ref().and_then(|b| b.take()) {
        reps.take(result);
    }
    let (r, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
    let ic = if reps.open {
        ICON_KEYBOARD_ARROW_UP
    } else {
        ICON_KEYBOARD_ARROW_DOWN
    };
    let at = pos2(r.left() + 40.0, r.top() + 2.0);
    if link_pill(ui, at, ic, &replies_label(c.replies), &pal, i) && reps.toggle() {
        reps.busy = Some(ask(Some(c.replies_token.clone())));
    }
    if !reps.open {
        return;
    }
    ui.horizontal(|ui| {
        ui.add_space(56.0);
        ui.vertical(|ui| {
            ui.set_width(width - 56.0);
            for (j, rc) in reps.list.iter().enumerate() {
                let salt = (i as u64) << 20 | (j as u64 + 1);
                comment_row(ui, cx, rc, 24.0, true, salt);
            }
            let (r, _) = ui.allocate_exact_size(vec2(width - 56.0, 40.0), Sense::hover());
            if reps.busy.is_some() {
                spinner(ui, pos2(r.left() + 20.0, r.center().y), 9.0, pal.sub);
            } else if reps.failed {
                if try_again(ui, r, "The replies didn't load.", &pal, i + 200_000) {
                    reps.failed = false;
                    let from = reps.next.clone();
                    reps.busy = Some(ask(from.or_else(|| Some(c.replies_token.clone()))));
                }
            } else if reps.next.is_some()
                && link_pill(
                    ui,
                    r.min,
                    ICON_SUBDIRECTORY_ARROW_RIGHT,
                    "Show more replies",
                    &pal,
                    i + 100_000,
                )
            {
                reps.busy = Some(ask(reps.next.clone()));
            }
        });
    });
}

/// Whether a comment has more than the four lines that show at first. Goes by the usual width of
/// a letter, for when all of it shows and nothing was cut off.
fn is_long(text: &str, width: f32) -> bool {
    text.lines().count() > 4 || text.chars().count() as f32 * 6.5 > width * 4.0
}

/// One comment; true when "Read more" or "Show less" was pressed.
fn comment_row(
    ui: &mut Ui,
    cx: &mut Cx,
    c: &Comment,
    face_size: f32,
    open: bool,
    salt: u64,
) -> bool {
    let pal = cx.pal;
    let faces = !cx.store.data.settings.hide_comment_faces;
    let width = ui.available_width();
    let o = ui.cursor().min;
    // Off-screen comments keep the height they had when last drawn.
    let id = ui
        .scope_id()
        .with(("comment", salt, open, faces, width as i32));
    if let Some(h) = ui.data(|d| d.get_temp::<f32>(id)) {
        let r = Rect::from_min_size(o, vec2(width, h));
        if !ui.is_rect_visible(r.expand(50.0)) {
            ui.allocate_exact_size(vec2(width, h), Sense::hover());
            return false;
        }
    }
    let (side, indent) = if faces {
        (face_size, face_size + 16.0)
    } else {
        (0.0, 0.0)
    };
    let at = Rect::from_min_size(o, Vec2::splat(side));
    if faces {
        face(ui, cx, at, &c.avatar, &c.author);
    }
    let x = o.x + indent;
    let w = width - indent;
    let mut y = o.y;
    if c.pinned {
        icon(
            ui.painter(),
            pos2(x + 7.0, y + 8.0),
            ICON_PUSH_PIN,
            13.0,
            pal.sub,
        );
        text(
            ui.painter(),
            pos2(x + 18.0, y),
            "Pinned",
            spec(regular(12.0), pal.sub, w, 1, 18.0),
        );
        y += 20.0;
    }
    let ink = if c.owner { pal.on_strong } else { pal.text };
    let g = galley(
        ui.painter(),
        &c.author,
        &spec(medium(13.0), ink, w * 0.7, 1, 18.0),
    );
    let mut name = Rect::from_min_size(pos2(x, y), g.size());
    if c.owner {
        name = Rect::from_min_size(name.min, name.size() + vec2(12.0, 0.0));
        ui.painter().rect_filled(name, round(9.0), pal.sub);
        ui.painter().galley(name.min + vec2(6.0, 0.0), g, ink);
    } else {
        ui.painter().galley(name.min, g, ink);
    }
    if !c.author_id.is_empty() {
        link(
            &hit(ui, name.union(at), ("by", salt)),
            &pal,
            cx.acts,
            &c.author,
            || Act::Go(Route::Channel(c.author_id.clone())),
        );
    }
    let mut nx = name.right() + 6.0;
    if c.verified {
        verified(ui, pos2(nx + 6.0, y + 9.0), pal.sub);
        nx += 18.0;
    }
    text(
        ui.painter(),
        pos2(nx, y),
        &c.when,
        spec(regular(12.0), pal.sub, 200.0, 1, 18.0),
    );
    y += 20.0;
    let rows = if open { usize::MAX } else { 4 };
    let (h, cut) = rich(ui, cx, pos2(x, y), &c.text, regular(14.0), w, rows, salt);
    y += h;
    let mut toggled = false;
    // Replies are always open, so they have no button for it.
    if cut || (open && is_long(&c.text, w) && face_size > 30.0) {
        let g = galley(
            ui.painter(),
            if open { "Show less" } else { "Read more" },
            &spec(medium(14.0), pal.sub, w, 1, 20.0),
        );
        let r = Rect::from_min_size(pos2(x, y + 4.0), g.size());
        ui.painter().galley(r.min, g, pal.sub);
        toggled = hit(ui, r, ("more", salt)).tick(open, "Read more").clicked();
        y += 24.0;
    }
    y += 8.0;
    icon(
        ui.painter(),
        pos2(x + 8.0, y + 10.0),
        ICON_THUMB_UP.outlined(),
        16.0,
        pal.sub,
    );
    let mut lx = x + 22.0;
    if c.likes > 0 {
        lx += text(
            ui.painter(),
            pos2(lx, y + 1.0),
            &short(c.likes),
            spec(regular(12.0), pal.sub, 80.0, 1, 18.0),
        )
        .x + 14.0;
    }
    if c.hearted {
        icon(
            ui.painter(),
            pos2(lx + 8.0, y + 10.0),
            ICON_FAVORITE,
            14.0,
            pal.red,
        );
    }
    y += 24.0;
    let height = y - o.y;
    ui.data_mut(|d| d.insert_temp(id, height));
    ui.allocate_exact_size(vec2(width, height), Sense::hover());
    toggled
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(texts: &[&str], next: Option<&str>, total: Option<i64>) -> CommentPage {
        CommentPage {
            total,
            comments: texts
                .iter()
                .map(|t| Comment {
                    text: t.to_string(),
                    ..Default::default()
                })
                .collect(),
            next: next.map(str::to_string),
        }
    }

    #[test]
    fn pages_add_up_and_the_first_total_stays() {
        let mut w = Watch::default();
        w.take_comments(Ok(page(&["a", "b"], Some("2"), Some(40))));
        w.take_comments(Ok(page(&["c"], Some("3"), Some(1))));
        assert_eq!(w.comments.len(), 3);
        assert_eq!(w.comment_next.as_deref(), Some("3"));
        assert_eq!(comments_title(w.comment_total), "40 Comments");
    }

    #[test]
    fn an_empty_page_is_the_last_one() {
        let mut w = Watch::default();
        w.take_comments(Ok(page(&["a"], Some("2"), None)));
        w.take_comments(Ok(page(&[], Some("3"), None)));
        assert_eq!(w.comment_next, None);
    }

    #[test]
    fn a_page_that_fails_keeps_the_comments_before_it() {
        let mut w = Watch::default();
        w.take_comments(Ok(page(&["a"], Some("2"), None)));
        w.take_comments(Err("The server is gone.".into()));
        assert_eq!(w.comments.len(), 1);
        assert_eq!(w.comment_error.as_deref(), Some("The server is gone."));
        assert_eq!(w.comment_next.as_deref(), Some("2"), "to try again");
        w.take_comments(Ok(page(&["b"], None, None)));
        assert!(w.comment_error.is_none() && w.comments.len() == 2);
    }

    #[test]
    fn another_order_starts_from_nothing() {
        let mut w = Watch {
            comments_asked: true,
            ..Default::default()
        };
        w.take_comments(Ok(page(&["a"], Some("2"), Some(9))));
        w.comment_error = Some("Old news".into());
        w.open_comments.insert(0);
        w.replies.entry("r".into()).or_default().open = true;
        w.start_comments_over(true);
        assert!(w.newest && !w.comments_asked);
        assert!(w.comments.is_empty() && w.replies.is_empty() && w.open_comments.is_empty());
        assert!(w.comment_next.is_none() && w.comment_error.is_none());
        // It is still the same video, so their number is known.
        assert_eq!(w.comment_total, Some(9));
    }

    #[test]
    fn replies_are_asked_for_once_and_again_after_a_failure() {
        let mut r = Replies::default();
        assert!(r.toggle(), "opened for the first time");
        r.take(Err("no".into()));
        assert!(r.failed);
        assert!(!r.toggle(), "closed");
        assert!(r.toggle(), "opened again");
        assert!(!r.failed);
        r.take(Ok(page(&["a"], None, None)));
        assert!(!r.toggle(), "closed");
        assert!(!r.toggle(), "they are there already");
        assert!(r.open);
    }

    #[test]
    fn replies_on_their_way_are_not_asked_for_twice() {
        let mut r = Replies {
            busy: Some(Fetch::run(&Default::default(), || Err(String::new()))),
            ..Default::default()
        };
        assert!(!r.toggle());
        assert!(r.open);
    }

    #[test]
    fn one_is_not_many() {
        assert_eq!(comments_title(Some(1)), "1 Comment");
        assert_eq!(comments_title(Some(0)), "0 Comments");
        assert_eq!(comments_title(Some(12_345)), "12,345 Comments");
        assert_eq!(comments_title(None), "Comments");
        assert_eq!(replies_label(1), "1 reply");
        assert_eq!(replies_label(2), "2 replies");
    }

    #[test]
    fn a_comment_is_long_by_its_lines_or_its_letters() {
        assert!(!is_long("a\nb\nc\nd", 600.0));
        assert!(is_long("a\nb\nc\nd\ne", 600.0));
        let some = "x".repeat(300);
        assert!(!is_long(&some, 600.0));
        assert!(is_long(&some, 300.0));
        // Letters count, not the bytes they are saved in.
        assert!(!is_long(&"長".repeat(300), 600.0));
    }
}
