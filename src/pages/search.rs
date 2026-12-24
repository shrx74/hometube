//! Search results and their filters.

use crate::api::*;
use crate::app::{cx, App};
use crate::store::Sub;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Rect, Sense, Ui, UiBuilder, Vec2};
use egui_material_icons::icons::*;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Filters {
    kind: usize,
    length: usize,
    date: usize,
    sort: usize,
    features: u32,
}

const KINDS: [(&str, &str); 5] = [
    ("All", ""),
    ("Videos", "&type=video"),
    ("Channels", "&type=channel"),
    ("Playlists", "&type=playlist"),
    ("Movies", "&type=movie"),
];

const LENGTHS: [(&str, &str); 4] = [
    ("Any", ""),
    ("Under 4 minutes", "&duration=short"),
    ("4 - 20 minutes", "&duration=medium"),
    ("Over 20 minutes", "&duration=long"),
];

const DATES: [(&str, &str); 6] = [
    ("Any time", ""),
    ("Last hour", "&date=hour"),
    ("Today", "&date=today"),
    ("This week", "&date=week"),
    ("This month", "&date=month"),
    ("This year", "&date=year"),
];

const SORTS: [(&str, &str); 2] = [("Relevance", ""), ("View count", "&sort=views")];

const FEATURES: [(&str, &str); 7] = [
    ("Live", "live"),
    ("4K", "4k"),
    ("HD", "hd"),
    ("Subtitles/CC", "subtitles"),
    ("Creative Commons", "creative_commons"),
    ("360°", "360"),
    ("HDR", "hdr"),
];

impl Filters {
    /// Whether anything is chosen in the panel; the kind has its own chips above the results.
    fn chosen(&self) -> bool {
        let kind = self.kind;
        *self
            != Self {
                kind,
                ..Default::default()
            }
    }

    pub(super) fn extra(&self) -> String {
        let mut s = [
            KINDS[self.kind].1,
            LENGTHS[self.length].1,
            DATES[self.date].1,
            SORTS[self.sort].1,
        ]
        .concat();
        let on: Vec<&str> = FEATURES
            .iter()
            .enumerate()
            .filter(|(i, _)| self.features & (1 << i) != 0)
            .map(|(_, f)| f.1)
            .collect();
        if !on.is_empty() {
            s += &format!("&features={}", on.join(","));
        }
        s
    }
}

/// No wider than this, however wide the window is.
const WIDEST: f32 = 1280.0;

/// How high the row with the chips is, when they fit into one.
const CHIPS_HIGH: f32 = 60.0;

impl App {
    /// Grey shapes where the results will be, below the room for the chips.
    pub(super) fn waiting_results(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            let full = ui.available_width();
            let width = full.min(WIDEST);
            ui.add_space(CHIPS_HIGH);
            ui.horizontal(|ui| {
                ui.add_space((full - width) / 2.0);
                ui.vertical(|ui| {
                    for _ in 0..5 {
                        waiting_row(ui, width, picture_width(width), &app.pal);
                    }
                });
            });
        });
    }

    pub(super) fn search_page(&mut self, ui: &mut Ui, _q: &str) {
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let full = ui.available_width();
            let width = full.min(WIDEST);
            let x = ui.cursor().left() + (full - width) / 2.0;
            let top = ui.cursor().top();
            let mut c = ui.new_child(
                UiBuilder::new()
                    .max_rect(Rect::from_min_size(
                        pos2(x, top),
                        vec2(width, f32::INFINITY),
                    ))
                    .id_salt("results"),
            );
            let mut filters = app.entry_mut().filters.clone();
            let before = filters.clone();
            {
                let ui = &mut c;
                let labels: Vec<String> = KINDS.iter().map(|k| k.0.to_string()).collect();
                let (press, high) = chips(
                    ui,
                    ui.cursor().min + vec2(0.0, 12.0),
                    width - 130.0,
                    &labels,
                    filters.kind,
                    &pal,
                );
                if let Some(i) = press {
                    filters.kind = i;
                }
                // More where the chips take several lines.
                let size = vec2(width, high + CHIPS_HIGH - 32.0);
                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                let w = pill_width(ui, true, "Filters");
                let b = pill(
                    ui,
                    pos2(r.right() - w, r.top() + 10.0),
                    Some(ICON_TUNE),
                    "Filters",
                    if filters.chosen() {
                        Tone::Soft
                    } else {
                        Tone::Plain
                    },
                    &pal,
                );
                egui::Popup::menu(&b)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .frame(menu_frame(&pal).inner_margin(24))
                    .width(filters_width(ui))
                    .show(|ui| {
                        ui.set_width(filters_width(ui));
                        scrolling(ui, |ui| filter_panel(ui, &mut filters, &pal));
                    });
                let pic_w = picture_width(width);
                let mut feed = app.entry_mut().feed.take();
                if let Some(f) = &mut feed {
                    let items = std::mem::take(&mut f.items);
                    let blocked = app.store.blocked();
                    let shown: Vec<&Item> = items
                        .iter()
                        .filter(|i| match i {
                            Item::Video(v) => !blocked.has(v),
                            Item::Channel(ch) => !app.store.is_blocked_channel(&ch.id),
                            Item::Playlist(_) => true,
                        })
                        .collect();
                    for item in shown {
                        let cx = &mut cx!(app);
                        match item {
                            Item::Video(v) => {
                                let r = video_row(ui, cx, v, pic_w, None, true);
                                link(&r, &pal, cx.acts, &v.title, || play(v));
                            }
                            Item::Channel(ch) => channel_row(ui, cx, ch, pic_w),
                            Item::Playlist(p) => playlist_row(ui, cx, p, pic_w),
                        }
                    }
                    f.items = items;
                    if f.loading() {
                        for _ in 0..if f.items.is_empty() { 5 } else { 1 } {
                            waiting_row(ui, width, pic_w, &pal);
                        }
                    }
                    let hint = if filters.chosen() || filters.kind != 0 {
                        "Try fewer filters, or other words."
                    } else {
                        "Try other words, or check how they are written."
                    };
                    feed_end(ui, &mut cx!(app), f, ("No results found", hint));
                }
                app.entry_mut().feed = feed;
            }
            let used = c.min_rect();
            ui.allocate_rect(
                Rect::from_min_max(
                    pos2(x - (full - width) / 2.0, top),
                    pos2(x + width, used.bottom()),
                ),
                Sense::hover(),
            );
            if filters != before {
                // Refill in place, so the panel stays open for a second choice.
                let mut e = std::mem::take(app.entry_mut());
                e.filters = filters;
                app.fill(&mut e);
                *app.entry_mut() = e;
            }
        });
    }
}

/// As wide as the window leaves it, with the edge around it.
fn filters_width(ui: &Ui) -> f32 {
    (ui.ctx().content_rect().width() - 72.0).min(640.0)
}

fn filter_panel(ui: &mut Ui, f: &mut Filters, pal: &Pal) {
    let width = filters_width(ui);
    // Two above each other where four beside each other would be too narrow to read.
    let beside = if width < 520.0 { 2 } else { 4 };
    let col_w = width / beside as f32;
    let high = if beside == 2 { 568.0 } else { 320.0 };
    let (r, _) = ui.allocate_exact_size(vec2(width, high), Sense::hover());
    text(
        ui.painter(),
        r.min,
        "Search filters",
        spec(medium(18.0), pal.text, 300.0, 1, 26.0),
    );
    let col = |ui: &Ui, i: usize, title: &str, rows: Vec<(&str, bool)>| -> Option<usize> {
        let x = r.left() + (i % beside) as f32 * col_w;
        let top = r.top() + 44.0 + (i / beside) as f32 * 248.0;
        text(
            ui.painter(),
            pos2(x, top),
            title,
            spec(medium(13.0), pal.sub, col_w - 10.0, 1, 20.0),
        );
        let mut out = None;
        for (j, (label, on)) in rows.into_iter().enumerate() {
            let y = top + 32.0 + j as f32 * 34.0;
            let row = Rect::from_min_size(pos2(x - 8.0, y - 4.0), vec2(col_w - 8.0, 30.0));
            let resp = hit(ui, row, ("filter", i, j)).choice(on, label);
            if resp.hovered() || on {
                ui.painter().rect_filled(
                    row,
                    round(8.0),
                    if on { pal.fill_hover } else { pal.fill },
                );
            }
            text(
                ui.painter(),
                pos2(x, y),
                label,
                spec(
                    if on { medium(14.0) } else { regular(14.0) },
                    pal.text,
                    col_w - 20.0,
                    1,
                    21.0,
                ),
            );
            if resp.clicked() {
                out = Some(j);
            }
        }
        out
    };
    let one = |list: &[(&'static str, &str)], on: usize| -> Vec<(&'static str, bool)> {
        list.iter()
            .enumerate()
            .map(|(i, l)| (l.0, i == on))
            .collect()
    };
    if let Some(i) = col(ui, 0, "DURATION", one(&LENGTHS, f.length)) {
        f.length = i;
    }
    if let Some(i) = col(ui, 1, "UPLOAD DATE", one(&DATES, f.date)) {
        f.date = i;
    }
    let feats = FEATURES
        .iter()
        .enumerate()
        .map(|(i, x)| (x.0, f.features & (1 << i) != 0))
        .collect();
    if let Some(i) = col(ui, 2, "FEATURES", feats) {
        f.features ^= 1 << i;
    }
    if let Some(i) = col(ui, 3, "SORT BY", one(&SORTS, f.sort)) {
        f.sort = i;
    }
}

/// How wide the pictures beside the results are.
fn picture_width(width: f32) -> f32 {
    (width * 0.4).clamp(200.0, 500.0)
}

/// Stands in for a result that is still loading.
fn waiting_row(ui: &mut Ui, width: f32, pic_w: f32, pal: &Pal) {
    let h = pic_w * 9.0 / 16.0;
    let (r, _) = ui.allocate_exact_size(vec2(width, h + 16.0), Sense::hover());
    let tint = waiting_tint(ui, pal, r.min);
    let p = ui.painter();
    let pic = Rect::from_min_size(r.min, vec2(pic_w, h));
    p.rect_filled(pic, round(12.0), tint);
    let words = width - pic_w - 16.0;
    for (y, share) in [(0.0, 0.8), (32.0, 0.4), (64.0, 0.5)] {
        let at = r.min + vec2(pic_w + 16.0, y);
        let line = Rect::from_min_size(at, vec2(words * share, 20.0));
        p.rect_filled(line, round(4.0), tint);
    }
}

fn channel_facts(c: &Channel) -> String {
    let mut facts = vec![c.handle.clone()];
    if c.subs > 0 {
        facts.push(as_many(c.subs, short(c.subs), "subscriber"));
    }
    if c.videos > 0 {
        facts.push(as_many(c.videos, short(c.videos), "video"));
    }
    join_dots(&facts)
}

fn channel_row(ui: &mut Ui, cx: &mut Cx, c: &Channel, pic_w: f32) {
    let pal = cx.pal;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 168.0), Sense::hover());
    let resp = hit(ui, r, ("chan", &c.id)).link_to(&c.name);
    if !ui.is_rect_visible(r) {
        return;
    }
    // With little room the button goes below the words, and the picture is small.
    let small = r.width() < 520.0;
    let (pic_w, face_w) = if small { (96.0, 96.0) } else { (pic_w, 136.0) };
    let middle = pos2(r.left() + pic_w / 2.0, r.top() + 76.0);
    let at = Rect::from_center_size(middle, Vec2::splat(face_w));
    face(ui, cx, at, &c.avatar, &c.name);
    let x = r.left() + pic_w + 16.0;
    let w = r.right() - x - if small { 24.0 } else { 160.0 };
    let nw = text(
        ui.painter(),
        pos2(x, r.top() + 30.0),
        &c.name,
        spec(regular(18.0), pal.text, w, 1, 26.0),
    )
    .x;
    if c.verified {
        verified(ui, pos2(x + nw + 12.0, r.top() + 44.0), pal.sub);
    }
    text(
        ui.painter(),
        pos2(x, r.top() + 60.0),
        &channel_facts(c),
        spec(regular(12.0), pal.sub, w, 1, 18.0),
    );
    text(
        ui.painter(),
        pos2(x, r.top() + 82.0),
        &c.desc.split_whitespace().collect::<Vec<_>>().join(" "),
        spec(regular(12.0), pal.sub, w, 2, 18.0),
    );
    let label = if cx.store.is_sub(&c.id) {
        pill_width(ui, true, "Subscribed")
    } else {
        pill_width(ui, false, "Subscribe")
    };
    subscribe_button(
        ui,
        cx,
        if small {
            pos2(x, r.top() + 126.0)
        } else {
            pos2(r.right() - label, r.top() + 58.0)
        },
        Sub {
            id: c.id.clone(),
            name: c.name.clone(),
            avatar: c.avatar.clone(),
        },
    );
    link(&resp, &pal, cx.acts, &c.name, || {
        Act::Go(Route::Channel(c.id.clone()))
    });
}

fn playlist_row(ui: &mut Ui, cx: &mut Cx, p: &Playlist, pic_w: f32) {
    let pal = cx.pal;
    let h = pic_w * 9.0 / 16.0;
    ui.add_space(8.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h + 16.0), Sense::hover());
    let resp = hit(ui, r, ("plist", &p.id)).link_to(&p.title);
    if !ui.is_rect_visible(r) {
        return;
    }
    playlist_thumb(
        ui,
        cx,
        Rect::from_min_size(r.min, vec2(pic_w, h)),
        &p.thumb,
        p.count,
    );
    let x = r.left() + pic_w + 16.0;
    let w = r.right() - x - 20.0;
    let mut y = r.top();
    y += text(
        ui.painter(),
        pos2(x, y),
        &p.title,
        spec(regular(18.0), pal.text, w, 2, 26.0),
    )
    .y + 4.0;
    y += text(
        ui.painter(),
        pos2(x, y),
        &join_dots(&[p.author.clone(), "Playlist".into()]),
        spec(regular(12.0), pal.sub, w, 1, 18.0),
    )
    .y + 10.0;
    for v in p.videos.iter().take(2) {
        y += text(
            ui.painter(),
            pos2(x, y),
            &format!("{} · {}", v.title, clock(v.length as f64)),
            spec(regular(12.0), pal.sub, w, 1, 20.0),
        )
        .y;
    }
    link(&resp, &pal, cx.acts, &p.title, || {
        Act::Go(Route::Playlist(p.id.clone()))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_with_one_of_each_is_said_right() {
        let c = Channel {
            handle: "@a".into(),
            subs: 1,
            videos: 1,
            ..Default::default()
        };
        assert_eq!(channel_facts(&c), "@a • 1 subscriber • 1 video");
    }

    #[test]
    fn filters_become_part_of_the_question() {
        let mut f = Filters::default();
        assert_eq!(f.extra(), "");
        f.kind = 1;
        (f.length, f.date, f.sort) = (3, 3, 1);
        assert_eq!(f.extra(), "&type=video&duration=long&date=week&sort=views");
        f = Filters {
            features: 1 << 1 | 1 << 6,
            ..Default::default()
        };
        assert_eq!(f.extra(), "&features=4k,hdr");
    }

    #[test]
    fn the_button_lights_up_for_what_is_hidden_behind_it() {
        let mut f = Filters {
            kind: 2,
            ..Default::default()
        };
        assert!(!f.chosen(), "the kind is in plain sight");
        f.features = 1;
        assert!(f.chosen());
    }

    #[test]
    fn a_channel_says_only_what_is_known() {
        let mut c = Channel::default();
        assert_eq!(channel_facts(&c), "");
        (c.handle, c.videos) = ("@films".into(), 12);
        assert_eq!(channel_facts(&c), "@films • 12 videos");
    }
}
