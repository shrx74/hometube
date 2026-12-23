//! Subscriptions, and getting what the channels brought out.

use super::home::weave;
use super::Job;
use crate::api::*;
use crate::app::{cx, text_field, App, Dialog};
use crate::store::Sub;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Rect, Sense, Ui, UiBuilder, Vec2};
use egui_material_icons::icons::*;

impl App {
    /// Fetches the newest videos of every active subscription, rendering immediately from SQLite
    /// `feed_cache` and refreshing incrementally in the background via RSS (or API fallback).
    pub fn want_sub_feed(&mut self, ctx: &egui::Context) {
        let subs = self.store.active_subs();
        let prof = self.store.data.settings.active_profile.clone();
        let fresh = self.feed.made_for == subs_mark(&subs)
            && self.feed.profile == prof
            && !matches!(self.feed.videos, Load::Idle);
        if fresh
            || subs.is_empty()
            || matches!(self.feed.videos, Load::Busy(_))
            || self.feed.refresh.is_some()
        {
            return;
        }
        self.refresh_sub_feed(ctx);
    }

    pub fn poll_sub_feed(&mut self) {
        self.feed.videos.poll();
        if let Some(res) = self.feed.refresh.as_ref().and_then(|f| f.take()) {
            self.feed.refresh = None;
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
                        std::mem::take(&mut self.feed.cached),
                        fresh_all,
                        300,
                    );
                    if merged.is_empty() {
                        if let Some(e) = err {
                            self.feed.videos = Load::Failed(e);
                            return;
                        }
                    }
                    self.feed.cached = merged.clone();
                    self.feed.videos = Load::Ready(merged);
                }
                Err(e) => {
                    if self.feed.cached.is_empty() {
                        self.feed.videos = Load::Failed(e);
                    }
                }
            }
        }
    }

    pub fn refresh_sub_feed(&mut self, ctx: &egui::Context) {
        let subs = self.store.active_subs();
        self.feed.made_for = subs_mark(&subs);
        self.feed.profile = self.store.data.settings.active_profile.clone();
        let ids: Vec<String> = subs.iter().map(|s| s.id.clone()).collect();
        let cached = self.store.load_feed_cache(&ids);
        self.feed.cached = cached.clone();
        if !cached.is_empty() {
            self.feed.videos = Load::Ready(cached);
        }

        let api = self.api.clone();
        if self.store.data.settings.rss_feeds {
            let meta = self.store.load_feed_meta();
            let cached = self.feed.cached.clone();
            self.feed.refresh = Some(Fetch::run_cancellable(ctx, move |cancel| {
                Ok(crate::rss::fetch_all(&api, &subs, &meta, &cached, &cancel))
            }));
            return;
        }

        // Fallback: channel-API scraping mode.
        self.feed.videos = Load::start_cancellable(ctx, move |cancel| {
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

    pub(super) fn subscriptions(&mut self, ui: &mut Ui) {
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
                app.ask.text.clear();
                app.ask.dialog = Some(Dialog::NewProfile);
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
            app.moves.no_swipe_rects.push(out.inner_rect);
            let (r, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            let title = if app.feed.refresh.is_some() {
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
            if chip(ui, pos2(fx, fr.top() + 6.0), hw_label, app.feed.hide_watched, &pal).clicked() {
                app.feed.hide_watched = !app.feed.hide_watched;
            }
            fx += chip_width(ui, hw_label) + 8.0;
            let hl_label = "Hide live & upcoming";
            if chip(ui, pos2(fx, fr.top() + 6.0), hl_label, app.feed.hide_live, &pal).clicked() {
                app.feed.hide_live = !app.feed.hide_live;
            }
            fx += chip_width(ui, hl_label) + 12.0;
            let sw = (fr.right() - fx).clamp(140.0, 280.0);
            if fr.right() - fx >= 140.0 {
                let mut sc = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(pos2(fx, fr.top()), vec2(sw, 44.0)))
                        .id_salt("sub-search"),
                );
                text_field(&mut sc, &mut app.feed.search, "Filter subscriptions", sw, &pal);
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
            match &app.feed.videos {
                Load::Ready(list) => {
                    let q = app.feed.search.trim().to_lowercase();
                    let items: Vec<Item> = list
                        .iter()
                        .filter(|v| !app.no_shorts() || !crate::api::is_short(v))
                        .filter(|v| !app.store.is_blocked_video(v))
                        .filter(|v| !app.feed.hide_watched || !app.store.is_watched(&v.id))
                        .filter(|v| !app.feed.hide_live || (!v.live && !v.upcoming))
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
}

/// Tells one set of channels from another, also when both are equally long.
fn subs_mark(subs: &[Sub]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    subs.iter().for_each(|s| s.id.hash(&mut h));
    h.finish()
}

/// Shorts from subscriptions first, then from everywhere.
pub(super) fn shorts_page(api: &Api, subs: &[Sub], page: u32) -> Result<FeedPage, String> {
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
