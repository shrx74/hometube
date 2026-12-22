//! Every page except the watch page: home, search, channels, your library, settings, server.

use crate::api::*;
use crate::app::{cx, note, text_field, App, Conn, Dialog, Entry};
use crate::server::{Engine, Job as Task};
use crate::store::{Data, Sub};
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, Key, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;
use std::collections::HashSet;
use std::time::{Duration, Instant};

pub struct Topic {
    pub name: &'static str,
    pub icon: MaterialIcon,
    query: &'static str,
    extra: &'static str,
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

const HOME_CHIPS: [(&str, &str, &str); 13] = [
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
    fn extra(&self) -> String {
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

/// Where Shorts sit in `TABS`.
pub const SHORTS_TAB: usize = 1;
const TABS: [(&str, &str); 5] = [
    ("Videos", "videos"),
    ("Shorts", "shorts"),
    ("Live", "streams"),
    ("Playlists", "playlists"),
    ("About", ""),
];
const CHANNEL_SORTS: [(&str, &str); 3] = [
    ("Latest", "newest"),
    ("Popular", "popular"),
    ("Oldest", "oldest"),
];

type Job = Box<dyn FnOnce() -> Result<Vec<Item>, String> + Send>;

/// Takes turns between several lists so no one source fills the page.
fn weave(lists: Vec<Vec<Item>>) -> Vec<Item> {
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
fn home_page(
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

/// Tells one set of channels from another, also when both are equally long.
fn subs_mark(subs: &[Sub]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    subs.iter().for_each(|s| s.id.hash(&mut h));
    h.finish()
}

fn page_no(c: &Cursor) -> u32 {
    match c {
        Cursor::Page(n) => *n,
        Cursor::Token(_) => 1,
    }
}

fn needs_server(r: &Route) -> bool {
    matches!(
        r,
        Route::Home
            | Route::Shorts
            | Route::Subscriptions
            | Route::Search(_)
            | Route::Channel(_)
            | Route::Playlist(_)
            | Route::Topic(_)
    )
}

impl App {
    /// Prepares what a page will load; nothing is fetched until it is shown.
    pub fn fill(&mut self, e: &mut Entry) {
        let api = self.api.clone();
        let Some(route) = e.route.clone() else { return };
        match route {
            Route::Home => {
                let (_, q, extra) = HOME_CHIPS[e.tab];
                e.feed = Some(if e.tab == 0 {
                    let all = &self.store.data.history;
                    let follow = if self.store.data.settings.home_history {
                        40
                    } else {
                        0
                    };
                    let seen: HashSet<String> = all
                        .iter()
                        .filter_map(|h| self.downloads.library.yt_id_for(&h.video.id))
                        .collect();
                    let data = Data {
                        history: all.iter().take(follow).cloned().collect(),
                        subs: self.store.data.subs.clone(),
                        blocked_channels: self.store.data.blocked_channels.clone(),
                        blocked_keywords: self.store.data.blocked_keywords.clone(),
                        ..Default::default()
                    };
                    Feed::new_cancellable(move |c, cancel| {
                        home_page(&api, &data, &seen, page_no(&c), &cancel)
                    })
                } else {
                    Feed::new(move |c| api.search(q, &format!("&type=video{extra}"), page_no(&c)))
                });
            }
            Route::Topic(i) => {
                let t = &TOPICS[i];
                e.feed = Some(Feed::new(move |c| {
                    api.search(t.query, &format!("&type=video{}", t.extra), page_no(&c))
                }));
            }
            Route::Search(q) => {
                let extra = e.filters.extra();
                e.feed = Some(Feed::new(move |c| api.search(&q, &extra, page_no(&c))));
            }
            Route::Shorts => {
                let subs: Vec<Sub> = self.store.data.subs.clone();
                e.feed = Some(Feed::new(move |c| shorts_page(&api, &subs, page_no(&c))));
            }
            Route::Channel(id) => self.fill_channel(e, &id),
            _ => {}
        }
    }

    fn fill_channel(&self, e: &mut Entry, id: &str) {
        let (api, id) = (self.api.clone(), id.to_string());
        let q = e.text.trim().to_string();
        if !q.is_empty() && e.tab == 0 {
            e.feed = Some(Feed::new(move |c| api.channel_search(&id, &q, page_no(&c))));
            return;
        }
        let tab = TABS[e.tab].1;
        let sort = if tab == "playlists" {
            "last"
        } else {
            CHANNEL_SORTS[e.sort].1
        };
        e.feed = (!tab.is_empty()).then(|| Feed::new(move |c| api.channel_tab(&id, tab, sort, c)));
    }

    /// Fetches the newest videos of every active subscription, rendering immediately from SQLite
    /// `feed_cache` and refreshing incrementally in the background via RSS (or API fallback).
    pub fn want_sub_feed(&mut self, ctx: &egui::Context) {
        let subs = self.store.active_subs();
        let prof = self.store.data.settings.active_profile.clone();
        let fresh = self.sub_feed_for == subs_mark(&subs)
            && self.sub_feed_profile == prof
            && !matches!(self.sub_feed, Load::Idle);
        if fresh
            || subs.is_empty()
            || matches!(self.sub_feed, Load::Busy(_))
            || self.rss_refresh.is_some()
        {
            return;
        }
        self.refresh_sub_feed(ctx);
    }

    pub fn poll_sub_feed(&mut self) {
        self.sub_feed.poll();
        if let Some(res) = self.rss_refresh.as_ref().and_then(|f| f.take()) {
            self.rss_refresh = None;
            match res {
                Ok((updates, err)) => {
                    let mut fresh_all = Vec::new();
                    for u in updates {
                        if let Some(vids) = u.videos {
                            self.store
                                .save_feed_cache(u.channel_id, vids.clone(), u.meta);
                            fresh_all.extend(vids);
                        }
                    }
                    let merged = crate::rss::merge_videos(
                        std::mem::take(&mut self.sub_feed_cached),
                        fresh_all,
                        300,
                    );
                    if merged.is_empty() {
                        if let Some(e) = err {
                            self.sub_feed = Load::Failed(e);
                            return;
                        }
                    }
                    self.sub_feed_cached = merged.clone();
                    self.sub_feed = Load::Ready(merged);
                }
                Err(e) => {
                    if self.sub_feed_cached.is_empty() {
                        self.sub_feed = Load::Failed(e);
                    }
                }
            }
        }
    }

    pub fn refresh_sub_feed(&mut self, ctx: &egui::Context) {
        let subs = self.store.active_subs();
        self.sub_feed_for = subs_mark(&subs);
        self.sub_feed_profile = self.store.data.settings.active_profile.clone();
        let ids: Vec<String> = subs.iter().map(|s| s.id.clone()).collect();
        let cached = self.store.load_feed_cache(&ids);
        self.sub_feed_cached = cached.clone();
        if !cached.is_empty() {
            self.sub_feed = Load::Ready(cached);
        }

        let api = self.api.clone();
        if self.store.data.settings.rss_feeds {
            let meta = self.store.load_feed_meta();
            let cached = self.sub_feed_cached.clone();
            self.rss_refresh = Some(Fetch::run_cancellable(ctx, move |cancel| {
                Ok(crate::rss::fetch_all(&api, &subs, &meta, &cached, &cancel))
            }));
            return;
        }

        // Fallback: channel-API scraping mode.
        self.sub_feed = Load::start_cancellable(ctx, move |cancel| {
            let jobs: Vec<Job> = subs
                .into_iter()
                .map(|s| {
                    let api = api.clone();
                    let cancel = cancel.clone();
                    Box::new(move || {
                        if cancel.is_cancelled() {
                            return Err("Cancelled".into());
                        }
                        let (mut items, _) =
                            api.channel_tab(&s.id, "videos", "newest", Cursor::Page(1))?;
                        for i in &mut items {
                            if let Item::Video(v) = i {
                                if v.avatar.is_empty() {
                                    v.avatar = s.avatar.clone();
                                }
                            }
                        }
                        Ok(items)
                    }) as Job
                })
                .collect();
            let (lists, error) = Api::many_cancellable(jobs, &cancel);
            let mut all: Vec<Video> = lists
                .into_iter()
                .flatten()
                .filter_map(|i| match i {
                    Item::Video(v) => Some(v),
                    _ => None,
                })
                .collect();
            all.sort_by_key(|v| std::cmp::Reverse(v.published));
            all.truncate(300);
            match (all.is_empty(), error) {
                (true, Some(e)) => Err(e),
                _ => Ok(all),
            }
        });
    }

    pub fn page(&mut self, ui: &mut Ui) {
        let route = self.route();
        if let Some(f) = &mut self.entry_mut().feed {
            f.poll();
        }
        if needs_server(&route) {
            let nothing = self
                .entry_mut()
                .feed
                .as_ref()
                .is_none_or(|f| f.items.is_empty());
            match &self.conn {
                Conn::Checking | Conn::Down(_) if nothing && route == Route::Home => {
                    return self.home(ui)
                }
                Conn::Down(_) if nothing => return self.server_page(ui),
                // The answer usually comes at once; don't flash a loading page before it.
                Conn::Checking if nothing && self.just_opened() => {
                    ui.ctx().request_repaint();
                    return;
                }
                Conn::Checking if nothing => {
                    if route == Route::Home {
                        self.scroll(ui, |app, ui| {
                            ui.add_space(56.0);
                            grid(ui, &mut cx!(app), &[], 12, true);
                        });
                    } else {
                        spinner(ui, ui.max_rect().center(), 24.0, self.pal.sub);
                    }
                    return;
                }
                _ => {}
            }
        }
        match route {
            Route::Home => self.home(ui),
            Route::Shorts => self.shorts_page(ui),
            Route::Subscriptions => self.subscriptions(ui),
            Route::Search(q) => self.search_page(ui, &q),
            Route::Watch(_) => self.watch_page(ui),
            Route::Channel(id) => self.channel_page(ui, &id),
            Route::Playlist(id) => self.remote_playlist(ui, &id),
            Route::History => self.history(ui),
            Route::You => self.you(ui),
            Route::Playlists => self.playlists(ui),
            Route::Later => {
                let l = self.store.data.later.clone();
                self.saved_list(ui, "Watch later", "later", l)
            }
            Route::Liked => {
                let l = self.store.data.liked.clone();
                self.saved_list(ui, "Liked videos", "liked", l)
            }
            Route::List(id) => {
                let l = self.store.data.lists.iter().find(|l| l.id == id).cloned();
                match l {
                    Some(l) => self.saved_list(ui, &l.name, &l.id, l.videos.clone()),
                    None => self.acts.push(Act::Go(Route::Playlists)),
                }
            }
            Route::Topic(i) => {
                let t = &TOPICS[i];
                self.scroll(ui, |app, ui| {
                    app.page_title(ui, Some(t.icon), t.name);
                    let mut feed = app.entry_mut().feed.take();
                    if let Some(f) = &mut feed {
                        feed_grid(ui, &mut cx!(app), f, true, "Nothing here right now");
                    }
                    app.entry_mut().feed = feed;
                });
            }
            Route::Settings => self.settings_view(ui),
            Route::Server => self.server_page(ui),
            Route::Downloads => self.downloads_page(ui),
            Route::Stats => self.stats_page(ui),
        }
    }

    /// A page that scrolls, with YouTube's 24-pixel side margins.
    pub fn scroll(&mut self, ui: &mut Ui, content: impl FnOnce(&mut Self, &mut Ui)) {
        let view = ui.max_rect();
        let mut area = egui::ScrollArea::vertical()
            .id_salt("page-scroll")
            .auto_shrink(false);
        if self.opts.scroll > 0.0 {
            area = area.vertical_scroll_offset(self.opts.scroll);
        }
        area.show(ui, |ui| {
            self.nudge_page(ui, view.height());
            crate::focus::follow(ui);
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(24, 0))
                .show(ui, |ui| {
                    ui.set_width(view.width() - 48.0);
                    content(self, ui);
                    ui.add_space(40.0);
                });
        });
    }

    pub fn page_title(&mut self, ui: &mut Ui, ic: Option<MaterialIcon>, title: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 100.0), Sense::hover());
        let mut x = r.left();
        if let Some(ic) = ic {
            let c = pos2(x + 28.0, r.center().y);
            ui.painter().circle_filled(c, 28.0, self.pal.fill);
            icon(ui.painter(), c, ic, 30.0, self.pal.text);
            x += 72.0;
        }
        text(
            ui.painter(),
            pos2(x, r.center().y - 24.0),
            title,
            spec(
                bold(36.0),
                self.pal.text,
                (r.right() - x).max(100.0),
                1,
                48.0,
            ),
        );
    }

    // ------------------------------------------------------------ home

    fn home(&mut self, ui: &mut Ui) {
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
            self.no_swipe_rects.push(out.inner_rect);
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
                match &app.conn {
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

    fn subscriptions(&mut self, ui: &mut Ui) {
        self.want_sub_feed(ui.ctx());
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            if app.store.data.subs.is_empty() {
                ui.add_space(80.0);
                if notice(
                    ui,
                    &cx!(app),
                    ICON_SUBSCRIPTIONS.outlined(),
                    "Don't miss new videos",
                    "Subscribe to a channel and its newest videos show up here. Your subscriptions stay on this computer.",
                    Some("Find something to watch"),
                ) {
                    app.acts.push(Act::Go(Route::Home));
                }
                return;
            }
            // Profile switcher bar at the top of Subscriptions.
            ui.add_space(16.0);
            let active_prof = app.store.data.settings.active_profile.clone();
            let mut prof_labels = vec!["All".to_string()];
            let mut prof_ids = vec![String::new()];
            for p in &app.store.data.profiles {
                prof_labels.push(p.name.clone());
                prof_ids.push(p.id.clone());
            }
            let active_idx = prof_ids
                .iter()
                .position(|id| id == &active_prof)
                .unwrap_or(0);
            let (pr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            let mut px = pr.left();
            for (i, label) in prof_labels.iter().enumerate() {
                if chip(ui, pos2(px, pr.top() + 4.0), label, i == active_idx, &pal).clicked()
                    && i != active_idx
                {
                    app.acts.push(Act::SwitchProfile(prof_ids[i].clone()));
                }
                px += chip_width(ui, label) + 8.0;
            }
            if pill(
                ui,
                pos2(px + 4.0, pr.top() + 2.0),
                Some(ICON_ADD),
                "New group",
                Tone::Plain,
                &pal,
            )
            .clicked()
            {
                app.dialog_text.clear();
                app.dialog = Some(Dialog::NewProfile);
            }

            // The row of channel faces for the active profile.
            ui.add_space(12.0);
            let subs = app.store.active_subs();
            let out = egui::ScrollArea::horizontal()
                .id_salt("faces")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    crate::focus::follow_sideways(ui);
                    ui.horizontal(|ui| {
                        for s in &subs {
                            let (r, resp) =
                                ui.allocate_exact_size(vec2(88.0, 92.0), Sense::click());
                            let f = Rect::from_min_size(
                                pos2(r.center().x - 28.0, r.top()),
                                Vec2::splat(56.0),
                            );
                            let key = face_key(&s.avatar, &s.id);
                            face(ui, &mut cx!(app), f, &key, &s.name);
                            let g = galley(
                                ui.painter(),
                                &s.name,
                                &spec(regular(12.0), pal.sub, 80.0, 1, 18.0),
                            );
                            ui.painter().galley(
                                pos2(r.center().x - g.size().x / 2.0, f.bottom() + 8.0),
                                g,
                                pal.sub,
                            );
                            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                            link(&resp, &pal, &mut app.acts, &s.name, || {
                                Act::Go(Route::Channel(s.id.clone()))
                            });
                        }
                    });
                });
            app.no_swipe_rects.push(out.inner_rect);
            let (r, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            let title = if app.rss_refresh.is_some() {
                "Latest · Updating…"
            } else {
                "Latest"
            };
            text(
                ui.painter(),
                r.min + vec2(0.0, 12.0),
                title,
                spec(bold(20.0), pal.text, 300.0, 1, 28.0),
            );
            let w = pill_width(ui, true, "Refresh");
            if pill(
                ui,
                pos2(r.right() - w, r.top() + 8.0),
                Some(ICON_REFRESH),
                "Refresh",
                Tone::Plain,
                &pal,
            )
            .clicked()
            {
                let ctx = ui.ctx().clone();
                app.refresh_sub_feed(&ctx);
            }

            // Filter bar: Hide watched, Hide live & upcoming, and inline search.
            let (fr, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
            let mut fx = fr.left();
            let hw_label = "Hide watched";
            if chip(ui, pos2(fx, fr.top() + 6.0), hw_label, app.sub_hide_watched, &pal).clicked() {
                app.sub_hide_watched = !app.sub_hide_watched;
            }
            fx += chip_width(ui, hw_label) + 8.0;
            let hl_label = "Hide live & upcoming";
            if chip(ui, pos2(fx, fr.top() + 6.0), hl_label, app.sub_hide_live, &pal).clicked() {
                app.sub_hide_live = !app.sub_hide_live;
            }
            fx += chip_width(ui, hl_label) + 12.0;
            let sw = (fr.right() - fx).clamp(140.0, 280.0);
            if fr.right() - fx >= 140.0 {
                let mut sc = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(pos2(fx, fr.top()), vec2(sw, 44.0)))
                        .id_salt("sub-search"),
                );
                text_field(&mut sc, &mut app.sub_search, "Filter subscriptions", sw, &pal);
            }
            ui.add_space(4.0);

            if subs.is_empty() {
                notice(
                    ui,
                    &cx!(app),
                    ICON_GROUP.outlined(),
                    "No channels in this group yet",
                    "Open a channel you follow and press Groups to add it here.",
                    None,
                );
                return;
            }
            match &app.sub_feed {
                Load::Ready(list) => {
                    let q = app.sub_search.trim().to_lowercase();
                    let items: Vec<Item> = list
                        .iter()
                        .filter(|v| !app.no_shorts() || !crate::api::is_short(v))
                        .filter(|v| !app.store.is_blocked_video(v))
                        .filter(|v| !app.sub_hide_watched || !app.store.is_watched(&v.id))
                        .filter(|v| !app.sub_hide_live || (!v.live && !v.upcoming))
                        .filter(|v| {
                            q.is_empty()
                                || v.title.to_lowercase().contains(&q)
                                || v.author.to_lowercase().contains(&q)
                        })
                        .cloned()
                        .map(Item::Video)
                        .collect();
                    if items.is_empty() {
                        notice(
                            ui,
                            &cx!(app),
                            ICON_FILTER_LIST,
                            "No videos match your filters",
                            "Try clearing the search box or turning off a filter.",
                            None,
                        );
                    } else {
                        grid(ui, &mut cx!(app), &items, 0, true);
                    }
                }
                Load::Failed(e) => {
                    let e = e.clone();
                    if notice(
                        ui,
                        &cx!(app),
                        ICON_ERROR.outlined(),
                        "This didn't load",
                        &e,
                        Some("Try again"),
                    ) {
                        let ctx = ui.ctx().clone();
                        app.refresh_sub_feed(&ctx);
                    }
                }
                _ => grid(ui, &mut cx!(app), &[], 12, true),
            }
        });
    }

    // ------------------------------------------------------------ search

    fn search_page(&mut self, ui: &mut Ui, _q: &str) {
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let full = ui.available_width();
            let width = full.min(1280.0);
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
                let (r, _) = ui.allocate_exact_size(vec2(width, 60.0), Sense::hover());
                let labels: Vec<String> = KINDS.iter().map(|k| k.0.to_string()).collect();
                let (press, _) = chips(
                    ui,
                    r.min + vec2(0.0, 12.0),
                    width - 130.0,
                    &labels,
                    filters.kind,
                    &pal,
                );
                if let Some(i) = press {
                    filters.kind = i;
                }
                let w = pill_width(ui, true, "Filters");
                let b = pill(
                    ui,
                    pos2(r.right() - w, r.top() + 10.0),
                    Some(ICON_TUNE),
                    "Filters",
                    if filters
                        == (Filters {
                            kind: filters.kind,
                            ..Default::default()
                        })
                    {
                        Tone::Plain
                    } else {
                        Tone::Soft
                    },
                    &pal,
                );
                egui::Popup::menu(&b)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .frame(menu_frame(&pal).inner_margin(24))
                    .width(640.0)
                    .show(|ui| filter_panel(ui, &mut filters, &pal));
                let pic_w = (width * 0.4).clamp(200.0, 500.0);
                let mut feed = app.entry_mut().feed.take();
                if let Some(f) = &mut feed {
                    let items = std::mem::take(&mut f.items);
                    for item in &items {
                        let cx = &mut cx!(app);
                        match item {
                            Item::Video(v) => {
                                if !cx.store.is_blocked_video(v) {
                                    let r = video_row(ui, cx, v, pic_w, None, true);
                                    link(&r, &pal, cx.acts, &v.title, || play(v));
                                }
                            }
                            Item::Channel(ch) => {
                                if !cx.store.is_blocked_channel(&ch.id) {
                                    channel_row(ui, cx, ch, pic_w);
                                }
                            }
                            Item::Playlist(p) => playlist_row(ui, cx, p, pic_w),
                        }
                    }
                    f.items = items;
                    if f.loading() {
                        for _ in 0..if f.items.is_empty() { 5 } else { 1 } {
                            let (r, _) = ui.allocate_exact_size(
                                vec2(width, pic_w * 9.0 / 16.0 + 16.0),
                                Sense::hover(),
                            );
                            let p = ui.painter();
                            let tint = waiting_tint(ui, &pal, r.min);
                            let h = pic_w * 9.0 / 16.0;
                            p.rect_filled(
                                Rect::from_min_size(r.min, vec2(pic_w, h)),
                                round(12.0),
                                tint,
                            );
                            for (y, f) in [(0.0, 0.8), (32.0, 0.4), (64.0, 0.5)] {
                                p.rect_filled(
                                    Rect::from_min_size(
                                        r.min + vec2(pic_w + 16.0, y),
                                        vec2((width - pic_w - 16.0) * f, 20.0),
                                    ),
                                    round(4.0),
                                    tint,
                                );
                            }
                        }
                    }
                    feed_end(ui, &mut cx!(app), f, "No results found");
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

    // ------------------------------------------------------------ channels and playlists

    fn channel_page(&mut self, ui: &mut Ui, id: &str) {
        let ctx = ui.ctx().clone();
        let api = self.api.clone();
        let entry = self.entry_mut();
        if matches!(entry.channel, Load::Idle) {
            let id = id.to_string();
            entry.channel = Load::start(&ctx, move || api.channel(&id));
        }
        if entry.channel.poll() {
            if let Some(c) = entry.channel.ready().cloned() {
                // Keep the subscription's name and picture current.
                self.store.update_sub_meta(&c.id, &c.name, &c.avatar);
            }
        }
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let full = ui.available_width();
            let width = full.min(1284.0);
            let left = ui.cursor().left();
            let x = left + (full - width) / 2.0;
            let ch = match &app.entry_mut().channel {
                Load::Ready(c) => c.clone(),
                Load::Failed(e) => {
                    let e = e.clone();
                    ui.add_space(60.0);
                    if notice(
                        ui,
                        &cx!(app),
                        ICON_ERROR.outlined(),
                        "This channel didn't load",
                        &e,
                        Some("Try again"),
                    ) {
                        app.acts.push(Act::Reload);
                    }
                    return;
                }
                _ => {
                    let (r, _) = ui.allocate_exact_size(vec2(full, 400.0), Sense::hover());
                    spinner(ui, r.center(), 24.0, pal.sub);
                    return;
                }
            };
            ui.add_space(16.0);
            if !ch.banner.is_empty() {
                let h = width / 6.2;
                let (r, _) = ui.allocate_exact_size(vec2(full, h + 16.0), Sense::hover());
                let b = Rect::from_min_size(pos2(x, r.top()), vec2(width, h));
                ui.painter().rect_filled(b, round(12.0), pal.skeleton);
                if let Some(t) = app.img.get(&ch.banner, 2120) {
                    picture(ui, b, &t, round(12.0));
                }
            }
            let (r, _) = ui.allocate_exact_size(vec2(full, 184.0), Sense::hover());
            let side = if width < 620.0 { 104.0 } else { 160.0 };
            let at = Rect::from_min_size(pos2(x, r.top() + 8.0), Vec2::splat(side));
            face(ui, &mut cx!(app), at, &ch.avatar, &ch.name);
            let tx = at.right() + 24.0;
            let tw = x + width - tx;
            let w = text(
                ui.painter(),
                pos2(tx, r.top() + 4.0),
                &ch.name,
                spec(bold(36.0), pal.text, tw - 30.0, 1, 48.0),
            )
            .x;
            if ch.verified {
                icon(
                    ui.painter(),
                    pos2(tx + w + 18.0, r.top() + 30.0),
                    ICON_CHECK_CIRCLE,
                    18.0,
                    pal.sub,
                );
            }
            let mut facts = vec![ch.handle.clone()];
            if ch.subs > 0 && !app.store.data.settings.hide_subs {
                facts.push(format!("{} subscribers", short(ch.subs)));
            }
            if ch.views > 0 && !app.store.data.settings.hide_views {
                facts.push(format!("{} views", short(ch.views)));
            }
            text(
                ui.painter(),
                pos2(tx, r.top() + 56.0),
                &join_dots(&facts),
                spec(regular(14.0), pal.sub, tw, 1, 20.0),
            );
            let line = ch.desc.split_whitespace().collect::<Vec<_>>().join(" ");
            let dh = text(
                ui.painter(),
                pos2(tx, r.top() + 84.0),
                &line,
                spec(regular(14.0), pal.sub, tw.min(640.0), 1, 20.0),
            )
            .y;
            let btn_y = r.top() + 84.0 + dh + if dh > 0.0 { 12.0 } else { 0.0 };
            let bx =
                tx + subscribe_button(
                    ui,
                    &mut cx!(app),
                    pos2(tx, btn_y),
                    Sub {
                        id: ch.id.clone(),
                        name: ch.name.clone(),
                        avatar: ch.avatar.clone(),
                    },
                ) + 8.0;
            // Assign subscribed channel to profiles.
            if app.store.is_sub(&ch.id) && !app.store.data.profiles.is_empty() {
                let pr = pill(
                    ui,
                    pos2(bx, btn_y),
                    Some(ICON_GROUP.outlined()),
                    "Groups",
                    Tone::Soft,
                    &pal,
                );
                let profs: Vec<(String, String, bool)> = app
                    .store
                    .data
                    .profiles
                    .iter()
                    .map(|p| {
                        (
                            p.id.clone(),
                            p.name.clone(),
                            app.store.sub_in_profile(&p.id, &ch.id),
                        )
                    })
                    .collect();
                let mut toggle_pid = None;
                dropdown(&pr, 220.0, &pal, |ui| {
                    for (pid, pname, on) in &profs {
                        if menu_item(
                            ui,
                            Some(if *on {
                                ICON_CHECK_BOX
                            } else {
                                ICON_CHECK_BOX_OUTLINE_BLANK
                            }),
                            pname,
                            &pal,
                        ) {
                            toggle_pid = Some(pid.clone());
                        }
                    }
                });
                if let Some(pid) = toggle_pid {
                    app.store.toggle_sub_in_profile(&pid, &ch.id);
                    app.sub_feed = Load::Idle;
                }
            }

            // Tabs.
            let (r, _) = ui.allocate_exact_size(vec2(full, 48.0), Sense::hover());
            let mut tx = x;
            let mut go = None;
            let on = app.entry_mut().tab;
            for (i, (label, what)) in TABS.iter().enumerate() {
                let has = ch.tabs.is_empty()
                    || what.is_empty()
                    || ch
                        .tabs
                        .iter()
                        .any(|t| t == what || (*what == "streams" && t == "live"));
                if !has && i != on || i == SHORTS_TAB && app.no_shorts() {
                    continue;
                }
                let g = galley(
                    ui.painter(),
                    label,
                    &spec(
                        medium(16.0),
                        if i == on { pal.text } else { pal.sub },
                        300.0,
                        1,
                        22.0,
                    ),
                );
                let t = Rect::from_min_size(pos2(tx, r.top()), vec2(g.size().x, 48.0));
                let resp = hit(ui, t, ("tab", i));
                if i == on {
                    let id = ui.scope_id().with(("tab-line", &ch.id));
                    let a = crate::motion::glide(ui.ctx(), id.with("from"), t.left() - x);
                    let b = crate::motion::glide(ui.ctx(), id.with("to"), t.right() - x);
                    ui.painter().rect_filled(
                        Rect::from_x_y_ranges(x + a..=x + b, t.bottom() - 2.0..=t.bottom()),
                        0,
                        pal.text,
                    );
                } else if resp.hovered() {
                    ui.painter().rect_filled(
                        Rect::from_min_max(pos2(t.left(), t.bottom() - 2.0), t.max),
                        0,
                        pal.sub,
                    );
                }
                ui.painter().galley(pos2(tx, r.top() + 13.0), g, pal.text);
                if resp.clicked() {
                    go = Some(i);
                }
                tx = t.right() + 24.0;
            }
            // Search inside the channel.
            let sw = 220.0f32.min(x + width - tx);
            if sw > 120.0 {
                let mut c = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            pos2(x + width - sw, r.top()),
                            vec2(sw, 44.0),
                        ))
                        .id_salt("in-channel"),
                );
                let f = text_field(
                    &mut c,
                    &mut app.entry_mut().text,
                    "Search this channel",
                    sw,
                    &pal,
                );
                if f.lost_focus() && c.input(|i| i.key_pressed(Key::Enter)) {
                    go = Some(0);
                }
            }
            ui.painter()
                .hline(x..=x + width, r.bottom(), Stroke::new(1.0, pal.line));
            ui.add_space(16.0);

            let mut resort = None;
            let tab = TABS[on].1;
            if matches!(tab, "videos" | "shorts" | "streams")
                && app.entry_mut().text.trim().is_empty()
            {
                let (r, _) = ui.allocate_exact_size(vec2(full, 48.0), Sense::hover());
                let labels: Vec<String> = CHANNEL_SORTS.iter().map(|s| s.0.to_string()).collect();
                resort = chips(
                    ui,
                    pos2(x, r.top()),
                    width,
                    &labels,
                    app.entry_mut().sort,
                    &pal,
                )
                .0;
            }
            ui.horizontal(|ui| {
                ui.add_space((full - width) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    if tab.is_empty() {
                        about_channel(ui, &mut cx!(app), &ch);
                        return;
                    }
                    let mut feed = app.entry_mut().feed.take();
                    if let Some(f) = &mut feed {
                        feed_grid(ui, &mut cx!(app), f, false, "Nothing here yet");
                    }
                    app.entry_mut().feed = feed;
                });
            });
            if let Some(i) = go {
                app.entry_mut().tab = i;
            }
            if let Some(i) = resort {
                app.entry_mut().sort = i;
            }
            if go.is_some() || resort.is_some() {
                let mut e = std::mem::take(app.entry_mut());
                app.fill_channel(&mut e, &ch.id);
                *app.entry_mut() = e;
            }
        });
    }

    fn remote_playlist(&mut self, ui: &mut Ui, id: &str) {
        let ctx = ui.ctx().clone();
        let api = self.api.clone();
        let entry = self.entry_mut();
        if matches!(entry.playlist, Load::Idle) {
            let id = id.to_string();
            entry.playlist = Load::start(&ctx, move || api.playlist(&id));
        }
        entry.playlist.poll();
        match &entry.playlist {
            Load::Ready(p) => {
                let p = p.clone();
                let facts = join_dots(&[
                    count(p.count.max(0) as usize, "video"),
                    if p.views > 0 {
                        format!("{} views", short(p.views))
                    } else {
                        String::new()
                    },
                ]);
                self.list_page(ui, &p.title, &p.author, &facts, &p.desc, None, &p.videos);
            }
            Load::Failed(e) => {
                let e = e.clone();
                self.scroll(ui, |app, ui| {
                    ui.add_space(60.0);
                    if notice(
                        ui,
                        &cx!(app),
                        ICON_ERROR.outlined(),
                        "This playlist didn't load",
                        &e,
                        Some("Try again"),
                    ) {
                        app.acts.push(Act::Reload);
                    }
                });
            }
            _ => spinner(ui, ui.max_rect().center(), 24.0, self.pal.sub),
        }
    }

    fn saved_list(&mut self, ui: &mut Ui, title: &str, id: &str, videos: Vec<Video>) {
        let n = videos.len();
        let facts = count(n, "video");
        self.list_page(ui, title, "On this computer", &facts, "", Some(id), &videos);
    }

    /// A playlist: its cover on the left, its videos on the right.
    #[allow(clippy::too_many_arguments)]
    fn list_page(
        &mut self,
        ui: &mut Ui,
        title: &str,
        by: &str,
        facts: &str,
        desc: &str,
        mine: Option<&str>,
        videos: &[Video],
    ) {
        let view = ui.max_rect();
        let pal = self.pal;
        let wide = view.width() > 900.0;
        let play_all = |app: &mut App, shuffle: bool| {
            let mut queue = videos.to_vec();
            if shuffle {
                // Fisher-Yates with a small mixing generator seeded by the clock.
                let mut s = now_ms() as u64 | 1;
                for i in (1..queue.len()).rev() {
                    s ^= s << 13;
                    s ^= s >> 7;
                    s ^= s << 17;
                    queue.swap(i, (s % (i as u64 + 1)) as usize);
                }
            }
            if let Some(v) = queue.first().cloned() {
                app.acts.push(Act::Play {
                    video: v,
                    queue,
                    title: title.into(),
                    start: None,
                });
            }
        };
        let cover = |app: &mut App, ui: &mut Ui, r: Rect| {
            let first = videos
                .first()
                .map(|v| thumb_url(&app.api.base(), &v.id))
                .unwrap_or_default();
            ui.painter().rect_filled(r, round(16.0), pal.card);
            let inner = r.shrink(24.0);
            let small = r.height() < 300.0;
            let pw = if small {
                (inner.height() * 16.0 / 9.0).min(inner.width() * 0.45)
            } else {
                inner.width()
            };
            let pic = Rect::from_min_size(inner.min, vec2(pw, pw * 9.0 / 16.0));
            ui.painter().rect_filled(pic, round(12.0), pal.skeleton);
            if let Some(t) = app.img.get(&first, 720) {
                picture(ui, pic, &t, round(12.0));
            } else if videos.is_empty() {
                icon(
                    ui.painter(),
                    pic.center(),
                    ICON_PLAYLIST_PLAY,
                    48.0,
                    pal.sub,
                );
            }
            let (x, mut y) = if small {
                (pic.right() + 24.0, inner.top())
            } else {
                (inner.left(), pic.bottom() + 24.0)
            };
            let w = inner.right() - x;
            y += text(
                ui.painter(),
                pos2(x, y),
                title,
                spec(bold(28.0), pal.text, w, if small { 1 } else { 3 }, 38.0),
            )
            .y + 12.0;
            y += text(
                ui.painter(),
                pos2(x, y),
                by,
                spec(medium(14.0), pal.text, w, 1, 20.0),
            )
            .y + 4.0;
            y += text(
                ui.painter(),
                pos2(x, y),
                facts,
                spec(regular(12.0), pal.sub, w, 1, 18.0),
            )
            .y + 16.0;
            if !videos.is_empty() {
                let half = pill_width(ui, true, "Play all");
                if pill(
                    ui,
                    pos2(x, y),
                    Some(ICON_PLAY_ARROW),
                    "Play all",
                    Tone::Strong,
                    &pal,
                )
                .clicked()
                {
                    play_all(app, false);
                }
                if pill(
                    ui,
                    pos2(x + half + 8.0, y),
                    Some(ICON_SHUFFLE),
                    "Shuffle",
                    Tone::Soft,
                    &pal,
                )
                .clicked()
                {
                    play_all(app, true);
                }
                y += 48.0;
            }
            if !videos.is_empty() {
                let folder = crate::downloads::clean_name(title);
                let already = app.downloads.library.saved_in_folder(&folder, videos);
                let missing = videos.len().saturating_sub(already);
                let (ic, label) = if already == 0 {
                    (ICON_DOWNLOAD, "Download all".to_string())
                } else if missing > 0 {
                    (ICON_DOWNLOAD, format!("Download new ({missing})"))
                } else {
                    (ICON_DOWNLOAD_DONE, "Downloaded".to_string())
                };
                if pill(ui, pos2(x, y), Some(ic), &label, Tone::Soft, &pal).clicked() {
                    app.acts
                        .push(Act::Download(videos.to_vec(), title.to_string()));
                }
                y += 48.0;
            }
            if let Some(id) = mine.filter(|i| *i != "later" && *i != "liked") {
                let rw = pill_width(ui, true, "Rename");
                if pill(
                    ui,
                    pos2(x, y),
                    Some(ICON_EDIT.outlined()),
                    "Rename",
                    Tone::Soft,
                    &pal,
                )
                .clicked()
                {
                    app.acts.push(Act::RenameList(id.into(), title.into()));
                }
                if pill(
                    ui,
                    pos2(x + rw + 8.0, y),
                    Some(ICON_DELETE.outlined()),
                    "Delete",
                    Tone::Soft,
                    &pal,
                )
                .clicked()
                {
                    app.acts.push(Act::DeleteList(id.into()));
                }
                y += 48.0;
            } else if mine.is_none() && !videos.is_empty() {
                match app.store.find_list_by_name(title) {
                    None => {
                        if pill(
                            ui,
                            pos2(x, y),
                            Some(ICON_PLAYLIST_ADD.outlined()),
                            "Save to my playlists",
                            Tone::Soft,
                            &pal,
                        )
                        .clicked()
                        {
                            app.acts
                                .push(Act::SaveRemotePlaylist(title.into(), videos.to_vec()));
                        }
                    }
                    Some(existing) => {
                        let missing = videos
                            .iter()
                            .filter(|v| !existing.videos.iter().any(|x| x.id == v.id))
                            .count();
                        if missing > 0 {
                            let label = format!("Sync {missing} new");
                            if pill(
                                ui,
                                pos2(x, y),
                                Some(ICON_PLAYLIST_ADD.outlined()),
                                &label,
                                Tone::Soft,
                                &pal,
                            )
                            .clicked()
                            {
                                app.acts
                                    .push(Act::SaveRemotePlaylist(title.into(), videos.to_vec()));
                            }
                        } else if pill(
                            ui,
                            pos2(x, y),
                            Some(ICON_PLAYLIST_ADD_CHECK),
                            "Saved to playlists",
                            Tone::Soft,
                            &pal,
                        )
                        .clicked()
                        {
                            app.acts.push(Act::Go(Route::List(existing.id.clone())));
                        }
                    }
                }
                y += 48.0;
            }
            let rows = ((inner.bottom() - y) / 20.0).max(0.0) as usize;
            if rows > 0 && !desc.is_empty() {
                text(
                    ui.painter(),
                    pos2(x, y),
                    desc,
                    spec(regular(13.0), pal.sub, w, rows, 20.0),
                );
            }
        };
        let body = if wide {
            let r = Rect::from_min_max(
                view.min + vec2(24.0, 24.0),
                pos2(view.left() + 24.0 + 360.0, view.bottom() - 24.0),
            );
            cover(self, ui, r);
            Rect::from_min_max(pos2(r.right(), view.top()), view.max)
        } else {
            view
        };
        let mut c = ui.new_child(UiBuilder::new().max_rect(body).id_salt("list-body"));
        c.set_clip_rect(body.intersect(ui.clip_rect()));
        self.scroll(&mut c, |app, ui| {
            ui.add_space(24.0);
            if !wide {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 240.0), Sense::hover());
                cover(app, ui, r);
                ui.add_space(16.0);
            }
            if videos.is_empty() {
                notice(
                    ui,
                    &cx!(app),
                    ICON_PLAYLIST_ADD.outlined(),
                    "No videos here yet",
                    "Use the three dots on any video to add it.",
                    None,
                );
                return;
            }
            // Search and sort controls inside playlists.
            let sort_labels = [
                "Custom order",
                "Date added",
                "Duration",
                "Publish date",
                "Title",
            ];
            let (sr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
            let sw = (sr.width() - 180.0).clamp(160.0, 280.0);
            {
                let mut sc = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(sr.min, vec2(sw, 44.0)))
                        .id_salt("pl-search"),
                );
                text_field(
                    &mut sc,
                    &mut app.playlist_search,
                    "Search playlist",
                    sw,
                    &pal,
                );
            }
            let sort_btn = pill(
                ui,
                pos2(sr.left() + sw + 12.0, sr.top() + 4.0),
                Some(ICON_SORT),
                sort_labels[app.playlist_sort.min(sort_labels.len() - 1)],
                Tone::Soft,
                &pal,
            );
            dropdown(&sort_btn, 180.0, &pal, |ui| {
                for (si, lbl) in sort_labels.iter().enumerate() {
                    if menu_item(
                        ui,
                        (si == app.playlist_sort).then_some(ICON_CHECK),
                        lbl,
                        &pal,
                    ) {
                        app.playlist_sort = si;
                    }
                }
            });

            let q = app.playlist_search.trim().to_lowercase();
            let mut shown: Vec<Video> = videos
                .iter()
                .filter(|v| {
                    q.is_empty()
                        || v.title.to_lowercase().contains(&q)
                        || v.author.to_lowercase().contains(&q)
                        || mine == Some("later")
                            && app
                                .store
                                .data
                                .notes
                                .iter()
                                .any(|n| n.video == v.id && n.text.to_lowercase().contains(&q))
                })
                .cloned()
                .collect();
            match app.playlist_sort {
                1 => shown.reverse(),
                2 => shown.sort_by_key(|v| std::cmp::Reverse(v.length)),
                3 => shown.sort_by_key(|v| std::cmp::Reverse(v.published)),
                4 => shown.sort_by_key(|v| v.title.to_lowercase()),
                _ => {}
            }
            let can_reorder = mine.is_some_and(|m| m != "later" && m != "liked")
                && app.playlist_sort == 0
                && q.is_empty();
            if let Some(lid) = mine {
                if !can_reorder && app.playlist_drag.as_ref().is_some_and(|(d, _)| d == lid) {
                    app.playlist_drag = None;
                }
            }
            let dragging_here = can_reorder
                && mine.is_some_and(|lid| {
                    app.playlist_drag
                        .as_ref()
                        .is_some_and(|(dlid, _)| dlid == lid)
                });
            let mut row_rects: Vec<(usize, Rect)> = Vec::new();
            let mut list_rect: Option<Rect> = None;
            for (i, v) in shown.iter().enumerate() {
                // Notes stand under their video, so the row is as tall as they need.
                let notes = if mine == Some("later") {
                    app.store.notes_of(&v.id)
                } else {
                    Vec::new()
                };
                let notes_w = ui.available_width() - 40.0 - 172.0 - 8.0;
                // Several are folded into one line, which fits beside the picture. A search
                // that found one of them shows them.
                let many = notes.len() > 1;
                let fold = egui::Id::unique(("notes-open", &v.id));
                let found =
                    !q.is_empty() && notes.iter().any(|n| n.text.to_lowercase().contains(&q));
                let open = many && (found || ui.ctx().data(|d| d.get_temp(fold)).unwrap_or(false));
                let notes_h = match notes.len() {
                    0 => 0.0,
                    1 => crate::notes::height(ui, &notes, notes_w, 3, &pal),
                    _ if open => crate::notes::height(ui, &notes, notes_w, 3, &pal) + 12.0,
                    _ => 0.0,
                };
                let extra = if many {
                    notes_h
                } else {
                    (notes_h - 30.0).max(0.0)
                };
                let extra = if notes.is_empty() {
                    0.0
                } else {
                    crate::motion::glide(ui.ctx(), fold, extra)
                };
                let (r, _) = ui
                    .allocate_exact_size(vec2(ui.available_width(), 106.0 + extra), Sense::hover());
                list_rect = Some(match list_rect {
                    Some(prev) => prev.union(r),
                    None => r,
                });
                if can_reorder {
                    row_rects.push((i, r));
                }
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let back = ui.interact(r, ui.scope_id().with(("li", i)), Sense::hover());
                let is_dragged_row = dragging_here
                    && app
                        .playlist_drag
                        .as_ref()
                        .is_some_and(|(_, from)| *from == i);
                if is_dragged_row || (!dragging_here && back.contains_pointer()) {
                    ui.painter().rect_filled(r, round(12.0), pal.fill);
                }
                if let (true, Some(lid)) = (can_reorder, mine) {
                    let handle_rect = Rect::from_min_max(r.min, pos2(r.left() + 40.0, r.bottom()));
                    let handle = ui.interact(
                        handle_rect,
                        ui.scope_id().with(("pl-drag", i)),
                        Sense::drag(),
                    );
                    let active = is_dragged_row || handle.dragged();
                    let handle = handle.on_hover_cursor(if active {
                        egui::CursorIcon::Grabbing
                    } else {
                        egui::CursorIcon::Grab
                    });
                    if handle.drag_started() {
                        app.playlist_drag = Some((lid.to_string(), i));
                    }
                    let ic_color = if active || handle.hovered() {
                        pal.text
                    } else {
                        pal.sub
                    };
                    icon(
                        ui.painter(),
                        pos2(r.left() + 12.0, r.top() + 53.0),
                        ICON_DRAG_INDICATOR,
                        18.0,
                        ic_color,
                    );
                    ui.painter().text(
                        pos2(r.left() + 29.0, r.top() + 53.0),
                        egui::Align2::CENTER_CENTER,
                        i + 1,
                        regular(12.0),
                        pal.sub,
                    );
                } else {
                    ui.painter().text(
                        pos2(r.left() + 20.0, r.top() + 53.0),
                        egui::Align2::CENTER_CENTER,
                        i + 1,
                        regular(14.0),
                        pal.sub,
                    );
                }
                let mut row = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_max(r.min + vec2(40.0, 8.0), r.max))
                        .id_salt(("list-row", i)),
                );
                let pressed = video_row(&mut row, &mut cx!(app), v, 160.0, mine, false);
                if !notes.is_empty() {
                    // In line with the title, and with the lower edge of the picture.
                    let x = r.left() + 40.0 + 176.0;
                    let mut at = pos2(x - 4.0, r.top() + 72.0);
                    if many {
                        let line = pos2(x, r.top() + 98.0 - crate::notes::FOLD);
                        if crate::notes::fold_line(
                            ui,
                            &v.id,
                            &notes,
                            line,
                            notes_w - 12.0,
                            open,
                            &pal,
                        ) {
                            ui.ctx().data_mut(|d| d.insert_temp(fold, !open));
                        }
                        at.y = r.top() + 104.0;
                    }
                    let mut c =
                        ui.new_child(UiBuilder::new().max_rect(r).id_salt(("list-notes", i)));
                    c.set_clip_rect(r.intersect(ui.clip_rect()));
                    // While it folds they are still there, until the row is small again.
                    let shows = !many || extra > 1.0;
                    let pressed = shows
                        .then(|| crate::notes::rows(&c, &notes, at, notes_w, 3, &pal))
                        .flatten();
                    if let Some(p) = pressed {
                        app.note_pressed(v, p);
                        continue;
                    }
                }
                if !dragging_here {
                    link(&pressed, &pal, &mut app.acts, &v.title, || Act::Play {
                        video: v.clone(),
                        queue: shown.clone(),
                        title: title.into(),
                        start: None,
                    });
                }
            }
            if app.playlist_drag.is_some() {
                app.no_swipe_rects.push(view);
            }
            if let (true, Some(lid)) = (can_reorder, mine) {
                let release = if let Some((ref dlid, from)) = app.playlist_drag {
                    if dlid == lid {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        let drop_slot = ui
                            .ctx()
                            .input(|inp| inp.pointer.interact_pos())
                            .map(|p| {
                                row_rects
                                    .iter()
                                    .find(|(_, rr)| p.y < rr.center().y)
                                    .map(|(idx, _)| *idx)
                                    .unwrap_or(shown.len())
                            })
                            .unwrap_or(from);
                        if let Some(outer) = list_rect {
                            let y = if drop_slot < shown.len() {
                                row_rects
                                    .iter()
                                    .find(|(idx, _)| *idx == drop_slot)
                                    .map(|(_, rr)| rr.top())
                                    .unwrap_or(outer.top())
                            } else {
                                row_rects
                                    .last()
                                    .map(|(_, rr)| rr.bottom())
                                    .unwrap_or(outer.bottom())
                            };
                            let stroke = Stroke::new(2.5, pal.link);
                            let x0 = outer.left() + 4.0;
                            let x1 = outer.right() - 4.0;
                            ui.painter()
                                .line_segment([pos2(x0, y), pos2(x1, y)], stroke);
                            ui.painter().circle_filled(pos2(x0, y), 4.0, pal.link);
                            ui.painter().circle_filled(pos2(x1, y), 4.0, pal.link);
                        }
                        if !ui.ctx().input(|inp| inp.pointer.any_down()) {
                            let target = if drop_slot > from {
                                drop_slot - 1
                            } else {
                                drop_slot
                            };
                            if target != from {
                                app.acts
                                    .push(Act::ReorderInList(lid.to_string(), from, target));
                            }
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                };
                if release {
                    app.playlist_drag = None;
                }
            }
        });
    }

    // ------------------------------------------------------------ your library

    fn history(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let width = ui.available_width().min(1200.0);
            app.page_title(ui, None, "Watch history");
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
            {
                let mut c = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(r.min, vec2(300.0, 44.0)))
                        .id_salt("find"),
                );
                text_field(
                    &mut c,
                    &mut app.entry_mut().text,
                    "Search watch history",
                    300.0,
                    &pal,
                );
            }
            if pill(
                ui,
                r.min + vec2(316.0, 4.0),
                Some(ICON_DELETE.outlined()),
                "Clear",
                Tone::Plain,
                &pal,
            )
            .clicked()
            {
                app.dialog = Some(Dialog::ClearHistory);
            }
            let keeping = app.store.data.settings.keep_history;
            let label = if keeping { "Pause" } else { "Turn on" };
            if pill(
                ui,
                r.min + vec2(316.0 + pill_width(ui, true, "Clear") + 8.0, 4.0),
                Some(if keeping { ICON_PAUSE } else { ICON_PLAY_ARROW }),
                label,
                Tone::Plain,
                &pal,
            )
            .clicked()
            {
                app.store.data.settings.keep_history = !keeping;
                app.store.touch();
            }
            let find = app.entry_mut().text.to_lowercase();
            let list: Vec<_> = app
                .store
                .data
                .history
                .iter()
                .filter(|h| {
                    find.is_empty()
                        || h.video.title.to_lowercase().contains(&find)
                        || h.video.author.to_lowercase().contains(&find)
                })
                .cloned()
                .collect();
            if list.is_empty() {
                notice(
                    ui,
                    &cx!(app),
                    ICON_HISTORY,
                    if find.is_empty() {
                        "This list has no videos"
                    } else {
                        "Nothing in your history matches"
                    },
                    "",
                    None,
                );
            }
            let today = local(now()).div_euclid(86_400);
            let mut day = String::new();
            for h in &list {
                let at = local(h.at);
                let name = match today - at.div_euclid(86_400) {
                    0 => "Today".to_string(),
                    1 => "Yesterday".into(),
                    _ => date(at),
                };
                if name != day {
                    let (r, _) = ui.allocate_exact_size(vec2(width, 56.0), Sense::hover());
                    text(
                        ui.painter(),
                        r.min + vec2(0.0, 14.0),
                        &name,
                        spec(bold(20.0), pal.text, 400.0, 1, 28.0),
                    );
                    day = name;
                }
                ui.scope(|ui| {
                    ui.set_max_width(width);
                    let cx = &mut cx!(app);
                    let r = video_row(ui, cx, &h.video, 246.0, Some("history"), true);
                    link(&r, &pal, cx.acts, &h.video.title, || play(&h.video));
                });
            }
        });
    }

    fn you(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 152.0), Sense::hover());
            app.my_face(ui, pos2(r.left() + 60.0, r.center().y), 120.0);
            let name = app.store.data.settings.name.trim().to_string();
            text(
                ui.painter(),
                pos2(r.left() + 144.0, r.center().y - 46.0),
                if name.is_empty() {
                    "Your library"
                } else {
                    &name
                },
                spec(bold(36.0), pal.text, r.width() - 150.0, 1, 48.0),
            );
            if pill(
                ui,
                pos2(r.left() + 144.0, r.center().y + 10.0),
                Some(ICON_EDIT.outlined()),
                "Manage profiles",
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                app.acts.push(Act::OpenSettingsTab(4));
            }
            note(
                ui,
                "Everything here is kept on this computer. There is no account.",
                &pal,
            );
            ui.add_space(24.0);
            let history: Vec<Video> = app
                .store
                .data
                .history
                .iter()
                .take(12)
                .map(|h| h.video.clone())
                .collect();
            let later = app.store.data.later.clone();
            let liked = app.store.data.liked.clone();
            app.strip(ui, "History", Route::History, &history);
            app.list_strip(ui);
            app.strip(ui, "Watch later", Route::Later, &later);
            app.strip(ui, "Liked videos", Route::Liked, &liked);
            let files: Vec<Video> = app
                .downloads
                .library
                .items()
                .iter()
                .take(12)
                .map(|i| i.card())
                .collect();
            app.strip(ui, "Downloads", Route::Downloads, &files);
            if app.store.data.settings.stats {
                app.strip_head(ui, "Stats", Route::Stats);
                app.stats_glance(ui);
            }
        });
    }

    fn strip_head(&mut self, ui: &mut Ui, title: &str, to: Route) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
        let w = text(
            ui.painter(),
            r.min + vec2(0.0, 6.0),
            title,
            spec(bold(20.0), self.pal.text, 500.0, 1, 28.0),
        )
        .x;
        if hit(
            ui,
            Rect::from_min_size(r.min, vec2(w, 40.0)),
            ("strip", title),
        )
        .clicked()
        {
            self.acts.push(Act::Go(to.clone()));
        }
        let w = pill_width(ui, false, "View all");
        let c = ui.new_child(UiBuilder::new().max_rect(r).id_salt(("all", title)));
        if pill(
            &c,
            pos2(r.right() - w, r.top() + 2.0),
            None,
            "View all",
            Tone::Soft,
            &self.pal,
        )
        .clicked()
        {
            self.acts.push(Act::Go(to));
        }
    }

    fn strip(&mut self, ui: &mut Ui, title: &str, to: Route, videos: &[Video]) {
        self.strip_head(ui, title, to);
        if videos.is_empty() {
            note(ui, "Nothing here yet.", &self.pal);
            ui.add_space(32.0);
            return;
        }
        let gap = 16.0;
        let min_cols = if ui.available_width() < 460.0 { 1 } else { 2 };
        let n = ((ui.available_width() / 260.0) as usize).max(min_cols);
        let w = (ui.available_width() - gap * (n - 1) as f32) / n as f32;
        let (r, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), card_height(w) + 8.0),
            Sense::hover(),
        );
        ui.push_id(title, |ui| {
            for (i, v) in videos.iter().take(n).enumerate() {
                let c = Rect::from_min_size(
                    r.min + vec2(i as f32 * (w + gap), 0.0),
                    vec2(w, card_height(w)),
                );
                let mut plain = v.clone();
                plain.avatar.clear();
                video_card(ui, &mut cx!(self), c, &plain, false);
            }
        });
    }

    fn list_strip(&mut self, ui: &mut Ui) {
        self.strip_head(ui, "Playlists", Route::Playlists);
        if self.store.data.lists.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::hover());
            if pill(
                ui,
                r.min,
                Some(ICON_ADD),
                "New playlist",
                Tone::Soft,
                &self.pal,
            )
            .clicked()
            {
                self.acts.push(Act::NewList);
            }
            return;
        }
        let min_cols = if ui.available_width() < 460.0 { 1 } else { 2 };
        let n = ((ui.available_width() / 260.0) as usize).max(min_cols);
        self.list_cards(ui, n);
    }

    /// The person's own playlists as cards; `limit` keeps it to one row.
    fn list_cards(&mut self, ui: &mut Ui, limit: usize) {
        let gap = 16.0;
        let min_cols = if ui.available_width() < 460.0 { 1 } else { 2 };
        let n = ((ui.available_width() / 260.0) as usize).max(min_cols);
        let w = (ui.available_width() - gap * (n - 1) as f32) / n as f32;
        let h = w * 9.0 / 16.0 + 90.0;
        let lists: Vec<_> = self.store.data.lists.iter().take(limit).cloned().collect();
        ui.add_space(8.0);
        let (r, _) = ui.allocate_exact_size(
            vec2(
                ui.available_width(),
                lists.len().div_ceil(n) as f32 * (h + 8.0),
            ),
            Sense::hover(),
        );
        for (i, l) in lists.iter().enumerate() {
            let c = Rect::from_min_size(
                r.min + vec2((i % n) as f32 * (w + gap), (i / n) as f32 * (h + 8.0)),
                vec2(w, h - 8.0),
            );
            let pic = l
                .videos
                .first()
                .map(|v| thumb_url(&self.api.base(), &v.id))
                .unwrap_or_default();
            let r = playlist_card(
                ui,
                &mut cx!(self),
                c,
                &l.name,
                &pic,
                l.videos.len() as i64,
                "View full playlist",
            );
            link(&r, &self.pal, &mut self.acts, &l.name, || {
                Act::Go(Route::List(l.id.clone()))
            });
        }
    }

    fn playlists(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            app.page_title(ui, None, "Playlists");
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            if pill(
                ui,
                r.min,
                Some(ICON_ADD),
                "New playlist",
                Tone::Soft,
                &app.pal,
            )
            .clicked()
            {
                app.acts.push(Act::NewList);
            }
            if app.store.data.lists.is_empty() {
                notice(
                    ui,
                    &cx!(app),
                    ICON_PLAYLIST_PLAY,
                    "No playlists yet",
                    "Make one here, or use \"Save\" under any video.",
                    None,
                );
            } else {
                app.list_cards(ui, usize::MAX);
            }
        });
    }

    // ------------------------------------------------------------ settings and server

    fn server_page(&mut self, ui: &mut Ui) {
        let up = match &self.conn {
            Conn::Up(v) => Some(v.clone()),
            _ => None,
        };
        let engine = self.helper.engine();
        let progress = self.helper.progress();
        // While this page is open it keeps looking by itself, so a finished step shows up
        // without pressing anything.
        let due = Duration::from_secs(4);
        if up.is_none() && !engine.ready() {
            let since = self.helper.looked().map(|t| t.elapsed());
            if since.is_some_and(|s| s > due) {
                self.helper.check(ui.ctx());
            }
        }
        // Keeps the times on this page counting.
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let full = ui.available_width();
            let width = full.min(760.0);
            ui.horizontal(|ui| {
                ui.add_space((full - width) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(40.0);
                    let (r, _) = ui.allocate_exact_size(vec2(width, 72.0), Sense::hover());
                    let c = pos2(r.left() + 28.0, r.top() + 28.0);
                    let (tint, ic) = if up.is_some() {
                        (Color32::from_rgb(0x1e, 0x8e, 0x3e), ICON_CHECK)
                    } else {
                        (pal.fill, ICON_DNS)
                    };
                    ui.painter().circle_filled(c, 28.0, tint);
                    icon(
                        ui.painter(),
                        c,
                        ic,
                        28.0,
                        if up.is_some() {
                            Color32::WHITE
                        } else {
                            pal.text
                        },
                    );
                    text(
                        ui.painter(),
                        r.min + vec2(76.0, 0.0),
                        if up.is_some() {
                            "Your video server is running"
                        } else {
                            "Start your video server"
                        },
                        spec(bold(24.0), pal.text, width - 80.0, 1, 32.0),
                    );
                    let (active_url, using_fallback) = app.api.active_server();
                    let sub = match (&up, &app.conn) {
                        (Some(v), _) if using_fallback => {
                            format!("Backup Invidious {v} at {active_url} (failover active)")
                        }
                        (Some(v), _) => format!("Invidious {v} at {active_url}"),
                        (_, Conn::Down(e)) if e.starts_with("Something") => e.clone(),
                        _ if progress.running => format!("{}…", progress.stage()),
                        _ if progress.finished => "Waiting for the server to answer…".into(),
                        _ => format!("Nothing is answering at {active_url} yet."),
                    };
                    text(
                        ui.painter(),
                        r.min + vec2(76.0, 34.0),
                        &sub,
                        spec(regular(14.0), pal.sub, width - 80.0, 1, 20.0),
                    );
                    ui.add_space(8.0);

                    if up.is_none() {
                        note(
                            ui,
                            "Videos, search and channels come from Invidious, a small server that runs only on this computer. The app keeps checking and opens by itself once the server answers.",
                            &pal,
                        );
                        ui.add_space(20.0);
                    }
                    card(ui, &pal, "helper", |ui| {
                        app.helper_card(ui, &engine, &progress, up.is_some())
                    });
                    ui.add_space(16.0);
                    card(ui, &pal, "address", |ui| {
                        heading(ui, "Already have a server?", &pal);
                        note(ui, "Type its address here.", &pal);
                        ui.add_space(12.0);
                        let w = ui.available_width();
                        let bw = pill_width(ui, false, "Connect");
                        let mut address = std::mem::take(&mut app.address);
                        let f = text_field(
                            ui,
                            &mut address,
                            crate::api::DEFAULT_SERVER,
                            w - bw - 12.0,
                            &pal,
                        );
                        let at = f.rect.right_center();
                        app.address = address;
                        let enter = f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if pill(
                            ui,
                            pos2(at.x + 26.0, at.y - 18.0),
                            None,
                            "Connect",
                            Tone::Strong,
                            &pal,
                        )
                        .clicked()
                            || enter
                        {
                            let a = app.address.clone();
                            app.use_server(&a);
                        }
                        ui.add_space(4.0);
                        app.tried_line(ui);
                    });
                    ui.add_space(16.0);
                    card(ui, &pal, "fallbacks", |ui| {
                        heading(ui, "Backup servers (failover)", &pal);
                        note(
                            ui,
                            "Optional backup Invidious addresses tried in order if your primary server is down or returns an error. Requests sent to remote backups leave your computer.",
                            &pal,
                        );
                        ui.add_space(12.0);
                        let list = app.store.data.settings.fallback_servers.clone();
                        let mut remove_i = None;
                        for (i, srv) in list.iter().enumerate() {
                            let (r, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 40.0),
                                Sense::hover(),
                            );
                            text(
                                ui.painter(),
                                r.min + vec2(0.0, 10.0),
                                &format!("{}. {srv}", i + 1),
                                spec(regular(14.0), pal.text, r.width() - 96.0, 1, 20.0),
                            );
                            let rw = pill_width(ui, false, "Remove");
                            if pill(
                                ui,
                                pos2(r.right() - rw, r.top() + 2.0),
                                None,
                                "Remove",
                                Tone::Plain,
                                &pal,
                            )
                            .clicked()
                            {
                                remove_i = Some(i);
                            }
                        }
                        if let Some(i) = remove_i {
                            app.store.data.settings.fallback_servers.remove(i);
                            app.store.touch();
                            app.api.set_servers(app.store.data.settings.all_servers());
                        }
                        ui.add_space(8.0);
                        let w = ui.available_width();
                        let bw = pill_width(ui, false, "Add backup");
                        let mut fb = std::mem::take(&mut app.fallback_input);
                        let f = text_field(
                            ui,
                            &mut fb,
                            "https://invidious.example.org",
                            (w - bw - 12.0).max(160.0),
                            &pal,
                        );
                        let at = f.rect.right_center();
                        app.fallback_input = fb;
                        let enter = f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if pill(
                            ui,
                            pos2(at.x + 26.0, at.y - 18.0),
                            None,
                            "Add backup",
                            Tone::Soft,
                            &pal,
                        )
                        .clicked()
                            || enter
                        {
                            let raw = std::mem::take(&mut app.fallback_input);
                            let trimmed = raw.trim();
                            if !trimmed.is_empty() {
                                let clean = clean_address(trimmed);
                                if clean.is_empty() {
                                    app.toast("That doesn't look like a server address");
                                } else if !app
                                    .store
                                    .data
                                    .settings
                                    .fallback_servers
                                    .contains(&clean)
                                {
                                    app.store.data.settings.fallback_servers.push(clean);
                                    app.store.touch();
                                    app.api.set_servers(app.store.data.settings.all_servers());
                                    app.check_now();
                                }
                            }
                        }
                    });
                });
            });
        });
    }

    /// Under the address: what came of the last "Connect". Always takes the same room.
    fn tried_line(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let Some(t) = &self.tried else {
            return;
        };
        match t.outcome() {
            None => status(ui, Mark::Busy, &format!("Asking {}…", t.address), &pal),
            Some((_, Ok(v))) => status(
                ui,
                Mark::Good,
                &format!("Connected to Invidious {v}."),
                &pal,
            ),
            Some((at, Err(e))) => {
                let why = if e.starts_with("Something") {
                    e.clone()
                } else {
                    format!("No video server answered at {}.", t.address)
                };
                status(
                    ui,
                    Mark::Bad,
                    &format!("{why} Tried {}; still listening.", past(*at)),
                    &pal,
                )
            }
        }
    }

    fn helper_card(
        &mut self,
        ui: &mut Ui,
        engine: &Engine,
        progress: &crate::server::Progress,
        up: bool,
    ) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        let podman = matches!(engine, Engine::Ready(r) if !r.is_docker());

        if up {
            let own = self.helper.set_up();
            heading(ui, "Everything is ready", &pal);
            note(
                ui,
                if own {
                    "The server starts by itself together with Docker. You can stop it here."
                } else {
                    "This server wasn't set up by this app, so it is started and stopped elsewhere."
                },
                &pal,
            );
            ui.add_space(12.0);
            if progress.running {
                status(ui, Mark::Busy, &format!("{}…", progress.stage()), &pal);
            } else if engine.ready() && own {
                if button(ui, "Stop the server", Tone::Soft, &pal) {
                    self.helper.stop(&ctx);
                }
                if progress.failed {
                    self.trouble(ui, progress);
                }
            }
            return;
        }

        heading(ui, "Setting up", &pal);
        ui.add_space(4.0);
        // How many of the first three steps are behind us; they are all about Docker.
        let done = match engine {
            Engine::Checking | Engine::Missing | Engine::NoCompose => 0,
            Engine::Stopped | Engine::Trouble(_) => 1,
            Engine::NotAllowed | Engine::NeedsRestart => 2,
            Engine::Ready(_) => 3,
        };
        let waiting = progress.finished && progress.job == Task::Start;
        let steps = [
            if podman {
                "Podman is installed"
            } else {
                "Docker is installed"
            },
            if podman {
                "Podman is running"
            } else {
                "Docker is running"
            },
            "This app may use it",
            "The video server is downloaded and started",
            "The video server answers",
        ];
        for (i, label) in steps.iter().enumerate() {
            let mark = match (i, engine) {
                _ if i < done => Mark::Good,
                (0..=2, Engine::Checking) => Mark::Busy,
                (0..=2, _) if i == done => Mark::Todo,
                (3, Engine::Ready(_)) if waiting => Mark::Good,
                (3, Engine::Ready(_)) if progress.running => Mark::Busy,
                (3, Engine::Ready(_)) if progress.failed => Mark::Bad,
                (3, Engine::Ready(_)) => Mark::Todo,
                (4, _) if waiting => Mark::Busy,
                _ => Mark::Later,
            };
            step_row(ui, mark, i + 1, label, &pal);
        }
        ui.add_space(16.0);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0, pal.line);
        ui.add_space(16.0);

        if engine.ready() {
            self.start_step(ui, progress);
        } else {
            self.docker_step(ui, engine);
        }
    }

    /// The step before the server itself: getting Docker to work.
    fn docker_step(&mut self, ui: &mut Ui, engine: &Engine) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        let (title, about) = match engine {
            Engine::Checking => (
                "Looking for Docker…",
                "This takes a moment.",
            ),
            Engine::Missing => (
                "Next: install Docker",
                "Docker runs the server for you. It isn't on this computer yet.",
            ),
            Engine::NoCompose => (
                "Next: add Docker's \"compose\" part",
                "Docker is here, but the part that starts several programs together is missing.",
            ),
            Engine::Stopped => (
                "Next: turn Docker on",
                "Docker is installed, but it isn't running.",
            ),
            Engine::NotAllowed => (
                "Next: allow yourself to use Docker",
                "Docker is running, but your user isn't on its list yet. No restart is needed afterwards.",
            ),
            Engine::NeedsRestart => (
                "Next: restart the computer once",
                "You are on Docker's list, but that only counts after a full restart. Logging out isn't always enough.",
            ),
            Engine::Trouble(_) => (
                "Docker isn't answering",
                "It is there, but it took too long to reply. Restarting it usually helps.",
            ),
            Engine::Ready(_) => return,
        };
        heading(ui, title, &pal);
        note(ui, about, &pal);
        if *engine == Engine::Checking {
            return;
        }
        ui.add_space(12.0);
        if let Some(c) = crate::server::next_command(engine) {
            note(
                ui,
                "Open a terminal, paste this line, press Enter, and type your password if it asks:",
                &pal,
            );
            ui.add_space(8.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
            ui.painter().rect_filled(r, round(8.0), pal.bg);
            ui.painter().text(
                pos2(r.left() + 14.0, r.center().y),
                egui::Align2::LEFT_CENTER,
                c,
                egui::FontId::monospace(13.0),
                pal.text,
            );
            let copy = pos2(r.right() - 22.0, r.center().y);
            if icon_button(ui, copy, ICON_CONTENT_COPY.outlined(), &pal, "Copy").clicked() {
                self.acts.push(Act::Copy(c.into()));
            }
            ui.add_space(12.0);
        } else if matches!(engine, Engine::Missing | Engine::NoCompose) {
            if button(ui, "Open Docker's install page", Tone::Soft, &pal) {
                self.acts.push(Act::Browser(
                    "https://docs.docker.com/get-started/get-docker/".into(),
                ));
            }
            ui.add_space(12.0);
        }

        if button(ui, "Check again", Tone::Strong, &pal) {
            self.look_asked = Some(Instant::now());
            self.helper.check(&ctx);
            self.check_now();
        }
        ui.add_space(4.0);
        let looked = self.helper.looked();
        let asked = self.look_asked;
        let working =
            asked.is_some_and(|a| a.elapsed() < crate::app::SEEN || looked.is_none_or(|l| l < a));
        if working {
            ctx.request_repaint();
            status(ui, Mark::Busy, "Checking…", &pal);
        } else if let Some(at) = looked {
            let still = match engine {
                Engine::Missing => "Docker isn't installed yet.",
                Engine::NoCompose => "The \"compose\" part isn't there yet.",
                Engine::Stopped => "Docker still isn't running.",
                Engine::NotAllowed => "Your user isn't on Docker's list yet.",
                Engine::NeedsRestart => "The restart is still needed.",
                _ => "Docker still isn't answering.",
            };
            let (mark, text) = if asked.is_some() {
                (Mark::Bad, format!("{still} Checked {}.", past(at)))
            } else {
                (
                    Mark::None,
                    "This page also checks by itself every few seconds.".into(),
                )
            };
            status(ui, mark, &text, &pal);
        }
    }

    /// Docker works: download, start, and wait for the server.
    fn start_step(&mut self, ui: &mut Ui, progress: &crate::server::Progress) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        let spent = progress.since.map(|t| t.elapsed()).unwrap_or_default();
        if progress.running {
            heading(ui, &format!("{}…", progress.stage()), &pal);
            note(
                ui,
                "The first time, this downloads about a gigabyte and can take several minutes. You can keep using the computer.",
                &pal,
            );
            ui.add_space(8.0);
            status(
                ui,
                Mark::Busy,
                &format!("Working for {}", span(spent)),
                &pal,
            );
            tail(ui, &progress.lines, 4, 4, &pal);
        } else if progress.finished && progress.job == Task::Start {
            heading(ui, "Started. Waiting for the first answer…", &pal);
            let slow = spent > Duration::from_secs(90);
            note(
                ui,
                if slow {
                    "This is taking longer than usual. The server's own messages may say why."
                } else {
                    "This usually takes less than a minute. The app opens by itself as soon as the server answers."
                },
                &pal,
            );
            ui.add_space(8.0);
            status(
                ui,
                Mark::Busy,
                &format!("Waiting for {}", span(spent)),
                &pal,
            );
            if slow {
                ui.add_space(8.0);
                if button(ui, "Show the server's messages", Tone::Soft, &pal) {
                    self.helper.logs(&ctx);
                }
            }
        } else if progress.finished && progress.job == Task::Logs {
            heading(ui, "The server's latest messages", &pal);
            ui.add_space(8.0);
            if progress.lines.is_empty() {
                note(ui, "It hasn't said anything yet.", &pal);
            }
            tail(ui, &progress.lines, 0, 12, &pal);
            ui.add_space(12.0);
            if button(ui, "Start it again", Tone::Strong, &pal) {
                self.start_server(&ctx);
            }
        } else if progress.failed {
            self.trouble(ui, progress);
            ui.add_space(12.0);
            if button(ui, "Try again", Tone::Strong, &pal) {
                self.start_server(&ctx);
            }
        } else {
            heading(ui, "Docker is ready. Start your server", &pal);
            note(
                ui,
                "One press does the rest. The first time, it downloads about a gigabyte, which can take several minutes.",
                &pal,
            );
            ui.add_space(12.0);
            if button(ui, "Start my server", Tone::Strong, &pal) {
                self.start_server(&ctx);
            }
        }
    }

    fn trouble(&mut self, ui: &mut Ui, progress: &crate::server::Progress) {
        let pal = self.pal;
        heading(ui, "That didn't work", &pal);
        note(
            ui,
            progress
                .reason()
                .unwrap_or("Docker stopped with this message:"),
            &pal,
        );
        ui.add_space(8.0);
        tail(ui, &progress.lines, 0, 6, &pal);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    None,
    Good,
    Bad,
    Busy,
    Todo,
    Later,
}

const GOOD: Color32 = Color32::from_rgb(0x2b, 0xa6, 0x40);

fn button(ui: &mut Ui, label: &str, tone: Tone, pal: &Pal) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    pill(ui, r.min, None, label, tone, pal).clicked()
}

/// One line that says how something went. It takes the same room whatever it says.
fn status(ui: &mut Ui, mark: Mark, words: &str, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let c = pos2(r.left() + 10.0, r.center().y);
    let mut x = r.left() + 28.0;
    match mark {
        Mark::Busy => spinner(ui, c, 8.0, pal.text),
        Mark::Good => icon(ui.painter(), c, ICON_CHECK_CIRCLE, 20.0, GOOD),
        Mark::Bad => icon(ui.painter(), c, ICON_ERROR.outlined(), 20.0, pal.red),
        _ => x = r.left(),
    }
    text(
        ui.painter(),
        pos2(x, r.center().y - 10.0),
        words,
        spec(
            regular(14.0),
            if mark == Mark::None {
                pal.sub
            } else {
                pal.text
            },
            r.right() - x,
            1,
            20.0,
        ),
    );
}

fn step_row(ui: &mut Ui, mark: Mark, n: usize, label: &str, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let c = pos2(r.left() + 12.0, r.center().y);
    match mark {
        Mark::Good => {
            ui.painter().circle_filled(c, 11.0, GOOD);
            icon(ui.painter(), c, ICON_CHECK, 16.0, Color32::WHITE);
        }
        Mark::Busy => spinner(ui, c, 10.0, pal.text),
        Mark::Bad => icon(ui.painter(), c, ICON_ERROR.outlined(), 24.0, pal.red),
        _ => {
            let now = mark == Mark::Todo;
            let (back, ink) = if now {
                (pal.strong, pal.on_strong)
            } else {
                (pal.fill, pal.sub)
            };
            ui.painter().circle_filled(c, 11.0, back);
            ui.painter()
                .text(c, egui::Align2::CENTER_CENTER, n, medium(12.0), ink);
        }
    }
    let quiet = matches!(mark, Mark::Later);
    text(
        ui.painter(),
        pos2(r.left() + 36.0, r.center().y - 10.0),
        label,
        spec(
            if matches!(mark, Mark::Todo | Mark::Busy | Mark::Bad) {
                medium(14.0)
            } else {
                regular(14.0)
            },
            if quiet { pal.sub } else { pal.text },
            r.width() - 36.0,
            1,
            20.0,
        ),
    );
}

/// The last lines a program wrote.
fn tail(ui: &mut Ui, lines: &[String], least: usize, n: usize, pal: &Pal) {
    // Keeps its height while lines come in, so nothing below it jumps.
    let shown = &lines[lines.len().saturating_sub(n)..];
    for i in 0..n.min(shown.len().max(least)) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        if let Some(l) = shown.get(i) {
            text(
                ui.painter(),
                r.min,
                l,
                spec(egui::FontId::monospace(12.0), pal.sub, r.width(), 1, 18.0),
            );
        }
    }
}

fn span(d: Duration) -> String {
    match d.as_secs() {
        s @ 0..60 => format!("{s} s"),
        s => format!("{} min {} s", s / 60, s % 60),
    }
}

fn past(t: Instant) -> String {
    if t.elapsed() < Duration::from_secs(3) {
        "just now".into()
    } else {
        format!("{} ago", span(t.elapsed()))
    }
}

/// Shorts from subscriptions first, then from everywhere.
fn shorts_page(api: &Api, subs: &[Sub], page: u32) -> Result<FeedPage, String> {
    let mut jobs: Vec<Job> = Vec::new();
    for s in subs.iter().skip((page as usize - 1) * 4).take(4) {
        let (api, id) = (api.clone(), s.id.clone());
        jobs.push(Box::new(move || {
            let mut l = api.channel_tab(&id, "shorts", "newest", Cursor::Page(1))?.0;
            l.truncate(6);
            Ok(l)
        }));
    }
    let own = jobs.len();
    let a = api.clone();
    jobs.push(Box::new(move || Ok(a.hashtag("shorts", page)?.0)));
    if own == 0 {
        let a = api.clone();
        jobs.push(Box::new(move || {
            Ok(
                a.search("#shorts", "&type=video&duration=short&date=week", page)?
                    .0,
            )
        }));
    }
    let (lists, error) = Api::many(jobs);
    let items: Vec<Item> = weave(lists)
        .into_iter()
        .filter(|i| matches!(i, Item::Video(v) if v.length <= 180 && !v.live && !v.upcoming))
        .collect();
    match (items.is_empty(), error) {
        (true, Some(e)) => Err(e),
        _ => Ok((items, Some(Cursor::Page(page + 1)))),
    }
}

fn filter_panel(ui: &mut Ui, f: &mut Filters, pal: &Pal) {
    ui.set_width(640.0);
    let (r, _) = ui.allocate_exact_size(vec2(640.0, 320.0), Sense::hover());
    text(
        ui.painter(),
        r.min,
        "Search filters",
        spec(medium(18.0), pal.text, 300.0, 1, 26.0),
    );
    let col = |ui: &Ui, i: usize, title: &str, rows: Vec<(&str, bool)>| -> Option<usize> {
        let x = r.left() + i as f32 * 160.0;
        text(
            ui.painter(),
            pos2(x, r.top() + 44.0),
            title,
            spec(medium(13.0), pal.sub, 150.0, 1, 20.0),
        );
        let mut out = None;
        for (j, (label, on)) in rows.into_iter().enumerate() {
            let y = r.top() + 76.0 + j as f32 * 34.0;
            let row = Rect::from_min_size(pos2(x - 8.0, y - 4.0), vec2(152.0, 30.0));
            let resp = hit(ui, row, ("filter", i, j));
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
                    140.0,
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

fn channel_row(ui: &mut Ui, cx: &mut Cx, c: &Channel, pic_w: f32) {
    let pal = cx.pal;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 168.0), Sense::hover());
    let resp = hit(ui, r, ("chan", &c.id));
    if !ui.is_rect_visible(r) {
        return;
    }
    let at = Rect::from_center_size(
        pos2(r.left() + pic_w / 2.0, r.top() + 76.0),
        Vec2::splat(136.0),
    );
    face(ui, cx, at, &c.avatar, &c.name);
    let x = r.left() + pic_w + 16.0;
    let w = r.right() - x - 160.0;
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
    let mut facts = vec![c.handle.clone()];
    if c.subs > 0 {
        facts.push(format!("{} subscribers", short(c.subs)));
    }
    if c.videos > 0 {
        facts.push(format!("{} videos", short(c.videos)));
    }
    text(
        ui.painter(),
        pos2(x, r.top() + 60.0),
        &join_dots(&facts),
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
        pos2(r.right() - label, r.top() + 58.0),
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
    let resp = hit(ui, r, ("plist", &p.id));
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

fn about_channel(ui: &mut Ui, cx: &mut Cx, c: &Channel) {
    let pal = cx.pal;
    let w = ui.available_width().min(820.0);
    let o = ui.cursor().min;
    let body = if c.desc.trim().is_empty() {
        "This channel has no description."
    } else {
        c.desc.trim()
    };
    let (h, _) = rich(
        ui,
        cx,
        o,
        body,
        regular(14.0),
        w,
        usize::MAX,
        "channel-about",
    );
    ui.allocate_exact_size(vec2(w, h + 24.0), Sense::hover());
    let mut facts = Vec::new();
    if c.joined > 0 {
        facts.push((ICON_INFO.outlined(), format!("Joined {}", date(c.joined))));
    }
    if c.subs > 0 {
        facts.push((
            ICON_PERSON.outlined(),
            format!("{} subscribers", commas(c.subs)),
        ));
    }
    if c.views > 0 {
        facts.push((ICON_TRENDING_UP, format!("{} views", commas(c.views))));
    }
    for (ic, s) in facts {
        let (r, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
        icon(
            ui.painter(),
            pos2(r.left() + 12.0, r.center().y),
            ic,
            22.0,
            pal.text,
        );
        text(
            ui.painter(),
            pos2(r.left() + 40.0, r.center().y - 10.0),
            &s,
            spec(regular(14.0), pal.text, w, 1, 20.0),
        );
    }
}

fn card(ui: &mut Ui, pal: &Pal, id: &str, content: impl FnOnce(&mut Ui)) {
    ui.push_id(id, |ui| {
        egui::Frame::new()
            .fill(pal.card)
            .corner_radius(16)
            .inner_margin(24)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                content(ui)
            });
    });
}

fn heading(ui: &mut Ui, s: &str, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    text(
        ui.painter(),
        r.min,
        s,
        spec(medium(18.0), pal.text, r.width(), 1, 26.0),
    );
}
