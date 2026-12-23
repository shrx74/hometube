//! Home.

use super::Job;
use crate::api::*;
use crate::app::{cx, App, Conn};
use crate::store::Data;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Rect, Sense, Ui, UiBuilder};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;
use std::collections::HashSet;

pub struct Topic {
    pub name: &'static str,
    pub icon: MaterialIcon,
    pub(super) query: &'static str,
    pub(super) extra: &'static str,
}

impl App {
    pub(super) fn home(&mut self, ui: &mut Ui) {
        let view = ui.max_rect();
        let bar = Rect::from_min_size(view.min, vec2(view.width(), 56.0));
        let body = Rect::from_min_max(bar.left_bottom(), view.max);
        let online = self.up();
        if online && self.entry_mut().tab == 0 {
            if let Some(feed) = self.entry_mut().feed.as_mut() {
                if feed.items.is_empty() {
                    feed.more(ui.ctx());
                }
            }
        }
        let mut chosen = None;
        {
            // Chips scroll sideways and stay put while the grid moves.
            let mut c = ui.new_child(UiBuilder::new().max_rect(bar).id_salt("chips"));
            c.set_clip_rect(bar);
            let on = self.entry_mut().tab;
            let pal = self.pal;
            let out = egui::ScrollArea::horizontal()
                .id_salt("chip-scroll")
                .auto_shrink(false)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(&mut c, |ui| {
                    crate::focus::follow_sideways(ui);
                    let labels: Vec<&str> = HOME_CHIPS.iter().map(|c| c.0).collect();
                    let total: f32 =
                        labels.iter().map(|l| chip_width(ui, l) + 12.0).sum::<f32>() + 36.0;
                    let (r, _) = ui.allocate_exact_size(vec2(total, 56.0), Sense::hover());
                    let mut x = r.left() + 24.0;
                    for (i, l) in labels.iter().enumerate() {
                        if chip(ui, pos2(x, r.top() + 12.0), l, i == on, &pal).clicked() {
                            chosen = Some(i);
                        }
                        x += chip_width(ui, l) + 12.0;
                    }
                });
            self.moves.no_swipe_rects.push(out.inner_rect);
        }
        let mut c = ui.new_child(UiBuilder::new().max_rect(body).id_salt("home-body"));
        c.set_clip_rect(body);
        self.scroll(&mut c, |app, ui| {
            ui.add_space(4.0);
            let mut feed = app.entry_mut().feed.take();
            let empty_and_idle = feed
                .as_ref()
                .is_none_or(|f| f.items.is_empty() && !f.loading());
            if empty_and_idle {
                match &app.server.conn {
                    Conn::Checking => {
                        grid(ui, &mut cx!(app), &[], 12, true);
                        app.entry_mut().feed = feed;
                        return;
                    }
                    Conn::Down(reason) => {
                        let msg = reason.clone();
                        ui.add_space(60.0);
                        if notice(
                            ui,
                            &cx!(app),
                            ICON_DNS.outlined(),
                            "Your video server isn't running",
                            &msg,
                            Some("Server settings"),
                        ) {
                            app.acts.push(Act::Go(Route::Server));
                        }
                        app.entry_mut().feed = feed;
                        return;
                    }
                    Conn::Up(_) => {}
                }
            }
            if let Some(f) = &mut feed {
                feed_grid(ui, &mut cx!(app), f, true, "Nothing to show yet");
            }
            app.entry_mut().feed = feed;
        });
        if let Some(i) = chosen {
            self.entry_mut().tab = i;
            self.acts.push(Act::Reload);
        }
    }
}

const fn topic(
    name: &'static str,
    icon: MaterialIcon,
    query: &'static str,
    extra: &'static str,
) -> Topic {
    Topic {
        name,
        icon,
        query,
        extra,
    }
}

pub const TOPICS: [Topic; 7] = [
    topic(
        "Music",
        ICON_MUSIC_NOTE,
        "official music video",
        "&date=month",
    ),
    topic("Gaming", ICON_SPORTS_ESPORTS, "gaming", "&date=week"),
    topic("Live", ICON_SENSORS, "live", "&features=live"),
    topic("News", ICON_NEWSPAPER, "news today", "&date=today"),
    topic(
        "Sports",
        ICON_EMOJI_EVENTS,
        "sports highlights",
        "&date=week",
    ),
    topic(
        "Learning",
        ICON_SCHOOL,
        "explained documentary",
        "&duration=medium",
    ),
    topic(
        "Podcasts",
        ICON_PODCASTS,
        "podcast full episode",
        "&duration=long&date=month",
    ),
];

pub(super) const HOME_CHIPS: [(&str, &str, &str); 13] = [
    ("All", "", ""),
    ("Music", "official music video", "&date=month"),
    ("Gaming", "gaming", "&date=week"),
    ("Live", "live", "&features=live"),
    ("News", "news today", "&date=today"),
    ("Podcasts", "podcast", "&duration=long&date=month"),
    ("Technology", "technology review", "&date=month"),
    ("Comedy", "comedy sketch", "&date=month"),
    ("Cooking", "cooking recipe", "&date=month"),
    ("Nature", "nature documentary", ""),
    ("Science", "science explained", "&date=year"),
    ("Animation", "animated short film", ""),
    ("Travel", "travel film", "&date=year"),
];

/// Takes turns between several lists so no one source fills the page.
pub(super) fn weave(lists: Vec<Vec<Item>>) -> Vec<Item> {
    let mut its: Vec<_> = lists.into_iter().map(|l| l.into_iter()).collect();
    let mut out = Vec::new();
    loop {
        let before = out.len();
        for it in &mut its {
            out.extend(it.next());
        }
        if out.len() == before {
            return out;
        }
    }
}

/// The home page's own mix: current videos from all sorts of topics and new ones from
/// subscriptions. It follows on from what was watched only when `data` brings a history along,
/// and `seen` videos never come back.
pub(super) fn home_page(
    api: &Api,
    data: &Data,
    seen: &HashSet<String>,
    page: u32,
    cancel: &CancelToken,
) -> Result<FeedPage, String> {
    let n = page as usize - 1;
    let mut jobs: Vec<Job> = Vec::new();
    for h in data.history.iter().skip(n * 4).take(4) {
        let Some(id) = crate::downloads::real_id(&h.video.id).map(str::to_string) else {
            continue;
        };
        let api = api.clone();
        jobs.push(Box::new(move || {
            Ok(api
                .details(&id, true)?
                .related
                .into_iter()
                .take(10)
                .map(Item::Video)
                .collect())
        }));
    }
    for s in data.subs.iter().skip(n * 4).take(4) {
        let (api, sub) = (api.clone(), s.clone());
        jobs.push(Box::new(move || {
            let (mut items, _) = api.channel_tab(&sub.id, "videos", "newest", Cursor::Page(1))?;
            items.truncate(3);
            for i in &mut items {
                if let Item::Video(v) = i {
                    if v.avatar.is_empty() {
                        v.avatar = sub.avatar.clone();
                    }
                }
            }
            Ok(items)
        }));
    }
    {
        // Every hour starts with other topics; five of them per page, in turn.
        let topics: Vec<_> = HOME_CHIPS[1..].iter().filter(|c| c.1 != "live").collect();
        let at = (now() / 3600) as usize * 3 + n * 5;
        for i in 0..5 {
            let &&(_, q, extra) = &topics[(at + i) % topics.len()];
            let api = api.clone();
            let page = 1 + ((n * 5 + i) / topics.len()) as u32;
            jobs.push(Box::new(move || {
                Ok(api
                    .search(q, &format!("&type=video{extra}"), page)?
                    .0
                    .into_iter()
                    .take(12)
                    .collect())
            }));
        }
    }
    let (lists, error) = Api::many_cancellable(jobs, cancel);
    let blocked_ch: HashSet<String> = data.blocked_channels.iter().map(|c| c.id.clone()).collect();
    let blocked_kw: Vec<String> = data
        .blocked_keywords
        .iter()
        .map(|k| k.to_lowercase())
        .collect();
    let items: Vec<Item> = weave(lists)
        .into_iter()
        .filter(|i| {
            matches!(i, Item::Video(v)
                if (v.length != 0 || v.live)
                    && !seen.contains(&v.id)
                    && !blocked_ch.contains(&v.author_id)
                    && !blocked_kw.iter().any(|k| !k.is_empty() && v.title.to_lowercase().contains(k))
            )
        })
        .collect();
    match (items.is_empty(), error) {
        (true, Some(e)) => Err(e),
        _ => Ok((items, (page < 12).then_some(Cursor::Page(page + 1)))),
    }
}
