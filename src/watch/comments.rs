//! Comments and their replies.

use super::page::link_pill;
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
        let ctx = ui.ctx().clone();
        let api = self.api.clone();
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
            let (api, id, ctx) = (api.clone(), id.clone(), ctx.clone());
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
            w.comment_busy = None;
            match result {
                Ok(p) => {
                    w.comment_total = w.comment_total.or(p.total);
                    w.comment_next = p.next.filter(|_| !p.comments.is_empty());
                    w.comments.extend(p.comments);
                }
                Err(e) => w.comment_error = Some(e),
            }
        }
        let cx = &mut cx!(self);
        let pal = cx.pal;
        let width = ui.available_width();
        let (head, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
        let title = match w.comment_total {
            Some(1) => "1 Comment".into(),
            Some(n) => format!("{} Comments", commas(n)),
            None => "Comments".into(),
        };
        let tw = text(
            ui.painter(),
            head.min + vec2(0.0, 4.0),
            &title,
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
                &pal,
            );
            dropdown(&r, 200.0, &pal, |ui| {
                for (label, new) in [("Top comments", false), ("Newest first", true)] {
                    if menu_item(ui, (new == newest).then_some(ICON_CHECK), label, &pal) {
                        resort = Some(new);
                    }
                }
            });
        }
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
                if let Some(result) = reps.busy.as_ref().and_then(|b| b.take()) {
                    reps.busy = None;
                    match result {
                        Ok(p) => {
                            reps.next = p.next;
                            reps.list.extend(p.comments);
                        }
                        Err(_) => reps.failed = true,
                    }
                }
                let label = format!(
                    "{} repl{}",
                    c.replies,
                    if c.replies == 1 { "y" } else { "ies" }
                );
                let (r, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
                let press = link_pill(
                    ui,
                    pos2(r.left() + 40.0, r.top() + 2.0),
                    if reps.open {
                        ICON_KEYBOARD_ARROW_UP
                    } else {
                        ICON_KEYBOARD_ARROW_DOWN
                    },
                    &label,
                    &pal,
                    i,
                );
                if press {
                    reps.open = !reps.open;
                    if reps.open && reps.list.is_empty() && reps.busy.is_none() {
                        reps.failed = false;
                        reps.busy = Some(ask(Some(c.replies_token.clone())));
                    }
                }
                if reps.open {
                    ui.horizontal(|ui| {
                        ui.add_space(56.0);
                        ui.vertical(|ui| {
                            ui.set_width(width - 56.0);
                            for (j, rc) in reps.list.iter().enumerate() {
                                comment_row(
                                    ui,
                                    cx,
                                    rc,
                                    24.0,
                                    true,
                                    (i as u64) << 20 | (j as u64 + 1),
                                );
                            }
                            let (r, _) =
                                ui.allocate_exact_size(vec2(width - 56.0, 40.0), Sense::hover());
                            if reps.busy.is_some() {
                                spinner(ui, pos2(r.left() + 20.0, r.center().y), 9.0, pal.sub);
                            } else if reps.failed {
                                text(
                                    ui.painter(),
                                    r.min + vec2(0.0, 10.0),
                                    "The replies didn't load.",
                                    spec(regular(14.0), pal.sub, 400.0, 1, 20.0),
                                );
                            } else if let Some(n) = reps.next.clone() {
                                if link_pill(
                                    ui,
                                    r.min,
                                    ICON_SUBDIRECTORY_ARROW_RIGHT,
                                    "Show more replies",
                                    &pal,
                                    i + 100_000,
                                ) {
                                    reps.next = None;
                                    reps.busy = Some(ask(Some(n)));
                                }
                            }
                        });
                    });
                }
            }
            ui.add_space(16.0);
        }

        let (end, _) = ui.allocate_exact_size(vec2(width, 60.0), Sense::hover());
        if w.comment_busy.is_some() || !w.comments_asked {
            spinner(ui, end.center(), 14.0, pal.sub);
        } else if w.comments.is_empty() {
            let msg = w
                .comment_error
                .clone()
                .unwrap_or("No comments to show for this video.".into());
            text(
                ui.painter(),
                end.min,
                &msg,
                spec(regular(14.0), pal.sub, width, 2, 20.0),
            );
        } else if w.comment_next.is_some() && ui.clip_rect().expand(500.0).intersects(end) {
            w.comment_busy = Some(ask(w.comment_next.take()));
        }
        if let Some(new) = resort {
            w.newest = new;
            w.comments.clear();
            w.replies.clear();
            w.open_comments.clear();
            w.comment_next = None;
            w.comment_busy = None;
            w.comment_error = None;
            w.comments_asked = false;
        }
    }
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
    let width = ui.available_width();
    let o = ui.cursor().min;
    // Off-screen comments keep the height they had when last drawn.
    let id = ui.scope_id().with(("comment", salt, open, width as i32));
    if let Some(h) = ui.data(|d| d.get_temp::<f32>(id)) {
        let r = Rect::from_min_size(o, vec2(width, h));
        if !ui.is_rect_visible(r.expand(50.0)) {
            ui.allocate_exact_size(vec2(width, h), Sense::hover());
            return false;
        }
    }
    let at = Rect::from_min_size(o, Vec2::splat(face_size));
    face(ui, cx, at, &c.avatar, &c.author);
    let x = o.x + face_size + 16.0;
    let w = width - face_size - 16.0;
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
    let long = c.text.lines().count() > 4 || c.text.chars().count() as f32 * 6.5 > w * 4.0;
    if cut || (open && long && face_size > 30.0) {
        let g = galley(
            ui.painter(),
            if open { "Show less" } else { "Read more" },
            &spec(medium(14.0), pal.sub, w, 1, 20.0),
        );
        let r = Rect::from_min_size(pos2(x, y + 4.0), g.size());
        ui.painter().galley(r.min, g, pal.sub);
        toggled = hit(ui, r, ("more", salt)).clicked();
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
