//! Subscriptions, and getting what the channels brought out.

use super::home::weave;
use super::{failed, field_in, give_face, holds, unless_empty, Job};
use crate::api::*;
use crate::app::{cx, App, Dialog};
use crate::store::{Profile, Sub};
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Rect, Sense, Ui, Vec2};
use egui_material_icons::icons::*;
use std::collections::HashSet;

/// How far beyond the edge of the row the channels' pictures are fetched already.
const FACES_AHEAD: f32 = 900.0;

/// Which of the new videos are left out.
struct Narrow {
    /// What is searched for, in small letters.
    find: String,
    unwanted: Kinds,
    watched: bool,
    live: bool,
}

impl Narrow {
    /// Looking up what was blocked or watched takes longest, so that is asked only when needed.
    fn keeps(
        &self,
        v: &Video,
        blocked: impl Fn(&Video) -> bool,
        watched: impl Fn(&Video) -> bool,
    ) -> bool {
        !(self.unwanted.has(v)
            || blocked(v)
            || self.watched && watched(v)
            || self.live && (v.live || v.upcoming))
            && holds(v, &self.find)
    }
}

/// The chips above the page: everything, then every group, as (id, name). And which one is on.
fn groups(all: &[Profile], active: &str) -> (Vec<(String, String)>, usize) {
    let mut out = vec![(String::new(), "All".to_string())];
    out.extend(all.iter().map(|p| (p.id.clone(), p.name.clone())));
    let on = out.iter().position(|(id, _)| id == active).unwrap_or(0);
    (out, on)
}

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
                    self.feed.cached = merged.clone();
                    self.feed.videos = match unless_empty(merged, err) {
                        Ok(all) => Load::Ready(all),
                        Err(e) => Load::Failed(e),
                    };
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
                        give_face(&mut items, &s.avatar);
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
            unless_empty(all, error)
        });
    }

    pub(super) fn subscriptions(&mut self, ui: &mut Ui) {
        self.want_sub_feed(ui.ctx());
        self.scroll(ui, |app, ui| {
            if app.store.data.subs.is_empty() {
                ui.add_space(80.0);
                app.no_channels(ui);
                return;
            }
            ui.add_space(16.0);
            app.group_chips(ui);
            ui.add_space(12.0);
            let subs = app.store.active_subs();
            app.sub_faces(ui, &subs);
            app.latest_heading(ui);
            app.feed_filters(ui);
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
            app.new_videos(ui);
        });
    }

    /// The first thing a new person sees: how channels get here.
    fn no_channels(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        notice(
            ui,
            &cx!(self),
            ICON_SUBSCRIPTIONS.outlined(),
            "Your channels go here",
            "Bring them along from YouTube, FreeTube or NewPipe, or search for a channel and subscribe to it. They stay on this computer.",
            None,
        );
        // The message leaves room for a button of its own.
        ui.add_space(-48.0);
        let (bring, find) = ("Bring your things", "Search for a channel");
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        let wide = [bring, find].map(|l| pill_width(ui, true, l));
        // Below each other where there is no room beside.
        let beside = wide[0] + wide[1] + 8.0 <= r.width();
        let left = |w: f32| r.center().x - w / 2.0;
        let (a, b) = if beside {
            let x = left(wide[0] + wide[1] + 8.0);
            (pos2(x, r.top()), pos2(x + wide[0] + 8.0, r.top()))
        } else {
            ui.allocate_exact_size(vec2(1.0, 44.0), Sense::hover());
            (
                pos2(left(wide[0]), r.top()),
                pos2(left(wide[1]), r.top() + 44.0),
            )
        };
        let ic = Some(ICON_UPLOAD_FILE.outlined());
        if pill(ui, a, ic, bring, Tone::Strong, &pal).clicked() {
            self.acts.push(Act::Import);
        }
        if pill(ui, b, Some(ICON_SEARCH), find, Tone::Soft, &pal).clicked() {
            self.search.focus = true;
        }
    }

    /// Switches between the groups of channels.
    fn group_chips(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let active = &self.store.data.settings.active_profile;
        let (groups, on) = groups(&self.store.data.profiles, active);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let mut x = r.left();
        for (i, (id, name)) in groups.into_iter().enumerate() {
            let pressed = chip(ui, pos2(x, r.top() + 4.0), &name, i == on, &pal).clicked();
            if pressed && i != on {
                self.acts.push(Act::SwitchProfile(id));
            }
            x += chip_width(ui, &name) + 8.0;
        }
        let at = pos2(x + 4.0, r.top() + 2.0);
        if pill(ui, at, Some(ICON_ADD), "New group", Tone::Plain, &pal).clicked() {
            self.ask.text.clear();
            self.ask.dialog = Some(Dialog::NewProfile);
        }
    }

    /// The channels of the chosen group, in one row that scrolls sideways.
    fn sub_faces(&mut self, ui: &mut Ui, subs: &[Sub]) {
        let pal = self.pal;
        let out = egui::ScrollArea::horizontal()
            .id_salt("faces")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                crate::focus::follow_sideways(ui);
                ui.horizontal(|ui| {
                    for s in subs {
                        let (r, resp) = ui.allocate_exact_size(vec2(88.0, 92.0), Sense::click());
                        // Those next in line are drawn as well, so that their pictures are there
                        // when they come.
                        if !ui.clip_rect().expand(FACES_AHEAD).intersects(r) {
                            // Tab still finds it, and Enter opens it. There can be hundreds, so
                            // only the one that is chosen gets all that a link has.
                            if !resp.has_focus() && !resp.clicked() {
                                resp.link_to(&s.name);
                                continue;
                            }
                            link(&resp, &pal, &mut self.acts, &s.name, || {
                                Act::Go(Route::Channel(s.id.clone()))
                            });
                            continue;
                        }
                        let f = Rect::from_min_size(
                            pos2(r.center().x - 28.0, r.top()),
                            Vec2::splat(56.0),
                        );
                        let key = face_key(&s.avatar, &s.id);
                        face(ui, &mut cx!(self), f, &key, &s.name);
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
                        link(&resp, &pal, &mut self.acts, &s.name, || {
                            Act::Go(Route::Channel(s.id.clone()))
                        });
                    }
                });
            });
        self.moves.no_swipe_rects.push(out.inner_rect);
    }

    fn latest_heading(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
        let title = if self.feed.refresh.is_some() {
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
        let at = pos2(r.right() - w, r.top() + 8.0);
        if pill(ui, at, Some(ICON_REFRESH), "Refresh", Tone::Plain, &pal).clicked() {
            self.refresh_sub_feed(ui.ctx());
        }
    }

    fn feed_filters(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
        let mut x = r.left();
        for (label, on, gap) in [
            ("Hide watched", &mut self.feed.hide_watched, 8.0),
            ("Hide live & upcoming", &mut self.feed.hide_live, 12.0),
        ] {
            if chip(ui, pos2(x, r.top() + 6.0), label, *on, &pal).clicked() {
                *on = !*on;
            }
            x += chip_width(ui, label) + gap;
        }
        let left = r.right() - x;
        if left >= 140.0 {
            let typed = &mut self.feed.search;
            let hint = "Filter subscriptions";
            field_in(
                ui,
                pos2(x, r.top()),
                left.min(280.0),
                "sub-search",
                hint,
                typed,
                &pal,
            );
        }
    }

    fn new_videos(&mut self, ui: &mut Ui) {
        match &self.feed.videos {
            Load::Ready(list) => {
                let narrow = Narrow {
                    find: self.feed.search.trim().to_lowercase(),
                    unwanted: self.store.data.settings.unwanted(),
                    watched: self.feed.hide_watched,
                    live: self.feed.hide_live,
                };
                let store = &self.store;
                let block = store.blocked();
                let blocked = |v: &Video| block.has(v);
                let seen = if narrow.watched {
                    store.watched()
                } else {
                    HashSet::new()
                };
                let watched = |v: &Video| seen.contains(&*v.id);
                let videos: Vec<&Video> = list
                    .iter()
                    .filter(|v| narrow.keeps(v, blocked, watched))
                    .collect();
                if videos.is_empty() {
                    notice(
                        ui,
                        &cx!(self),
                        ICON_FILTER_LIST,
                        "No videos match your filters",
                        "Try clearing the search box or turning off a filter.",
                        None,
                    );
                } else {
                    video_grid(ui, &mut cx!(self), &videos);
                    notice(
                        ui,
                        &cx!(self),
                        ICON_CHECK_CIRCLE.outlined(),
                        "You're all caught up",
                        "That was everything new from your channels.",
                        None,
                    );
                }
            }
            Load::Failed(e) => {
                let e = e.clone();
                if failed(ui, &cx!(self), "This didn't load", &e) {
                    self.refresh_sub_feed(ui.ctx());
                }
            }
            _ => grid(ui, &mut cx!(self), &[], 12, true),
        }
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
    jobs.push(Box::new(move || {
        Ok(a.hashtag("shorts", Cursor::Page(page))?.0)
    }));
    if own == 0 {
        let a = api.clone();
        jobs.push(Box::new(move || {
            Ok(a.search(
                "#shorts",
                "&type=video&duration=short&date=week",
                Cursor::Page(page),
            )?
            .0)
        }));
    }
    let (lists, error) = Api::many(jobs);
    let items = weave(lists).into_iter().filter(fits_shorts).collect();
    Ok((unless_empty(items, error)?, Some(Cursor::Page(page + 1))))
}

/// Shorts can be three minutes long. Searching for them also finds other videos and livestreams.
fn fits_shorts(i: &Item) -> bool {
    matches!(i, Item::Video(v) if v.length <= 180 && !v.live && !v.upcoming)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, length: i64) -> Video {
        Video {
            id: id.into(),
            title: format!("Video {id}"),
            author: "The Channel".into(),
            length,
            ..Default::default()
        }
    }

    fn sub(id: &str) -> Sub {
        Sub {
            id: id.into(),
            ..Default::default()
        }
    }

    #[test]
    fn filters_leave_out_only_what_they_say() {
        let mut live = video("live", 0);
        live.live = true;
        let mut soon = video("soon", 0);
        soon.upcoming = true;
        let all = [
            video("a", 600),
            video("seen", 600),
            video("tiny", 30),
            video("bad", 600),
            live,
            soon,
        ];
        let left = |n: Narrow| -> Vec<String> {
            all.iter()
                .filter(|v| n.keeps(v, |v| v.id == "bad", |v| v.id == "seen"))
                .map(|v| v.id.clone())
                .collect()
        };
        let none = || Narrow {
            find: String::new(),
            unwanted: Kinds::default(),
            watched: false,
            live: false,
        };
        assert_eq!(left(none()), ["a", "seen", "tiny", "live", "soon"]);
        assert_eq!(
            left(Narrow {
                unwanted: Kinds {
                    shorts: true,
                    ..Default::default()
                },
                ..none()
            }),
            ["a", "seen", "live", "soon"]
        );
        // One of the two alone, which the chip on the page can't do.
        assert_eq!(
            left(Narrow {
                unwanted: Kinds {
                    upcoming: true,
                    ..Default::default()
                },
                ..none()
            }),
            ["a", "seen", "tiny", "live"]
        );
        assert_eq!(
            left(Narrow {
                watched: true,
                ..none()
            }),
            ["a", "tiny", "live", "soon"]
        );
        assert_eq!(
            left(Narrow {
                live: true,
                ..none()
            }),
            ["a", "seen", "tiny"]
        );
        assert_eq!(
            left(Narrow {
                find: "video a".into(),
                ..none()
            }),
            ["a"]
        );
        assert_eq!(
            left(Narrow {
                find: "channel".into(),
                live: true,
                ..none()
            })
            .len(),
            3
        );
        assert!(
            left(Narrow {
                find: "bad".into(),
                ..none()
            })
            .is_empty(),
            "searching shows nothing blocked"
        );
    }

    #[test]
    fn a_group_that_is_gone_shows_everything() {
        let all = [Profile {
            id: "P1".into(),
            name: "Music".into(),
            ..Default::default()
        }];
        let (chips, on) = groups(&all, "P1");
        assert_eq!((chips[on].1.as_str(), chips.len()), ("Music", 2));
        assert_eq!(groups(&all, "").1, 0);
        assert_eq!(groups(&all, "P9").1, 0);
        assert_eq!(groups(&[], "").0, [(String::new(), "All".to_string())]);
    }

    #[test]
    fn another_channel_makes_another_set() {
        let set = |ids: &[&str]| subs_mark(&ids.iter().map(|i| sub(i)).collect::<Vec<_>>());
        assert_eq!(set(&["a", "b"]), set(&["a", "b"]));
        assert_ne!(set(&["a", "b"]), set(&["a", "c"]), "equally many");
        assert_ne!(set(&["ab", "c"]), set(&["a", "bc"]));
        assert_ne!(set(&[]), set(&[""]));
    }

    #[test]
    fn only_short_videos_are_among_the_shorts() {
        let mut live = video("a", 0);
        live.live = true;
        assert!(fits_shorts(&Item::Video(video("a", 180))));
        assert!(!fits_shorts(&Item::Video(video("a", 181))));
        assert!(!fits_shorts(&Item::Video(live)));
        assert!(!fits_shorts(&Item::Channel(Channel::default())));
    }
}
