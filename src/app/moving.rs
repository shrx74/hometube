//! Moving between pages: links, back and forward.

use super::App;
use super::Entry;
use crate::api::*;
use crate::widgets::*;
use eframe::egui::{self};

impl App {
    /// The page that a new window or tab starts with.
    pub fn landing(&self) -> Route {
        if self.opts.screenshot.is_some() {
            return Route::Home;
        }
        match self.store.data.settings.landing.as_str() {
            "subscriptions" => Route::Subscriptions,
            "playlists" => Route::Playlists,
            "later" => Route::Later,
            "history" => Route::History,
            _ => Route::Home,
        }
    }

    /// Opens a page named on the command line: a video address or "search:cats", "history"…
    pub fn open_named(&mut self, what: &str) {
        let (name, rest) = what.split_once(':').unwrap_or((what, ""));
        let route = match name {
            "home" => Route::Home,
            "shorts" if !self.no_shorts() => Route::Shorts,
            "shorts" => Route::Home,
            "subscriptions" => Route::Subscriptions,
            "history" => Route::History,
            "you" => Route::You,
            "playlists" => Route::Playlists,
            "later" => Route::Later,
            "liked" => Route::Liked,
            "downloads" => Route::Downloads,
            "stats" => Route::Stats,
            "settings" => {
                self.prefs.tab = match rest {
                    "theme" | "themes" | "appearance" => 1,
                    "player" | "playback" => 2,
                    "external" | "proxy" | "network" | "advanced" => 3,
                    "profiles" | "profile" => 4,
                    "distraction" | "focus" => 5,
                    "privacy" | "data" => 6,
                    "sponsor" | "dearrow" => 8,
                    "downloads" => 9,
                    "shortcuts" | "keys" => 10,
                    _ => 0,
                };
                if self.prefs.tab == 4 {
                    self.refresh_account_counts();
                }
                Route::Settings
            }
            "server" => Route::Server,
            "search" => {
                self.search.query = rest.into();
                Route::Search(rest.into())
            }
            "channel" => Route::Channel(rest.into()),
            "playlist" => Route::Playlist(rest.into()),
            "list" => Route::List(rest.into()),
            _ => {
                let act = link_act(what);
                if !matches!(act, Act::Browser(_)) {
                    self.acts.push(act);
                }
                return;
            }
        };
        self.acts.push(Act::Go(route));
    }

    pub fn entry_mut(&mut self) -> &mut Entry {
        &mut self.tabs.now
    }

    pub fn route(&self) -> Route {
        self.tabs.now.route.clone().unwrap_or(Route::Home)
    }

    pub fn entry_for(&mut self, route: Route) -> Entry {
        self.tabs.next_key += 1;
        let mut e = Entry {
            key: self.tabs.next_key,
            route: Some(route),
            ..Default::default()
        };
        self.fill(&mut e);
        e
    }

    pub(super) fn go(&mut self, ctx: &egui::Context, route: Route) {
        if !self.tabs.behind {
            self.preview.stop();
            self.moves.swipe.cancel();
            self.list.drag = None;
            self.menu.drawer = false;
            self.search.open = false;
        }
        if let Route::Search(q) = &route {
            self.search.query = q.clone();
            self.search.asked = q.clone();
        }
        if route == self.route() {
            // Pressing the page you are on refreshes it, as on the web.
            if !matches!(route, Route::Watch(_)) {
                self.tabs.now = self.entry_for(route);
            }
            return;
        }
        let mut entry = self.entry_for(route);
        std::mem::swap(&mut entry, &mut self.tabs.now);
        self.leaving(ctx, &mut entry);
        self.tabs.past.push(entry);
        if self.tabs.past.len() > 40 {
            self.tabs.past.remove(0);
        }
        self.tabs.future.clear();
        self.arrived(ctx);
    }

    pub(super) fn step(&mut self, ctx: &egui::Context, back: bool) {
        self.preview.stop();
        self.moves.swipe.cancel();
        self.list.drag = None;
        let from = if back {
            self.tabs.past.pop()
        } else {
            self.tabs.future.pop()
        };
        let Some(mut entry) = from else { return };
        std::mem::swap(&mut entry, &mut self.tabs.now);
        self.leaving(ctx, &mut entry);
        if back {
            self.tabs.future.push(entry);
        } else {
            self.tabs.past.push(entry);
        }
        self.arrived(ctx);
    }

    fn leaving(&mut self, ctx: &egui::Context, from: &mut Entry) {
        if let Some(feed) = &mut from.feed {
            feed.cancel();
        }
        self.list.search.clear();
        self.list.sort = 0;
        if (self.playing.fullscreen || self.playing.popout.is_some()) && !self.tabs.behind {
            self.toggle_fullscreen(ctx);
        }
        self.playing.screen.menu = None;
        let going = std::mem::take(&mut self.playing.keep_going) || self.store.data.settings.corner;
        let to_watch = matches!(self.tabs.now.route, Some(Route::Watch(_)));
        match from.route {
            // A short stops when you leave, unless you opened its full page.
            Some(Route::Shorts) if !to_watch => self.close_video(),
            Some(Route::Watch(_)) if !to_watch => {
                let s = self.status();
                if !going
                    || s.ended
                    || s.error.is_some()
                    || self.tabs.now.route == Some(Route::Shorts)
                {
                    self.close_video();
                }
            }
            _ => {}
        }
    }

    pub fn arrived(&mut self, ctx: &egui::Context) {
        if let Some(Route::Watch(id)) = self.tabs.now.route.clone() {
            if self.playing.watch.as_ref().is_none_or(|w| w.video.id != id) {
                let known = self
                    .store
                    .data
                    .history
                    .iter()
                    .find(|h| h.video.id == id)
                    .map(|h| h.video.clone());
                let v = known.unwrap_or(Video {
                    id,
                    ..Default::default()
                });
                self.open_video(ctx, v, Vec::new(), String::new(), None);
            }
        }
    }

    /// Leaves the watch page but keeps the video going in the corner.
    pub fn leave_watch(&mut self) {
        self.playing.keep_going = true;
        let back = self
            .tabs
            .past
            .iter()
            .rev()
            .find_map(|e| {
                e.route
                    .clone()
                    .filter(|r| !matches!(r, Route::Watch(_) | Route::Shorts))
            })
            .unwrap_or(Route::Home);
        self.acts.push(Act::Go(back));
    }

    pub fn refresh_page(&mut self, ctx: &egui::Context) {
        self.img.forget_failures();
        self.dearrow.clear();
        match self.route() {
            Route::Subscriptions => {
                self.feed.videos = Load::Idle;
                self.feed.refresh = None;
                self.want_sub_feed(ctx);
            }
            Route::Watch(_) => {
                if let Some(w) = self.playing.watch.take() {
                    let pos = w.place(self.playing.engine.as_ref());
                    // With new addresses: the old ones may be why it is refreshed.
                    self.playing.ahead.forget(&w.video.id);
                    self.open_video(ctx, w.video, w.queue, w.queue_title, Some(pos));
                } else {
                    self.arrived(ctx);
                }
            }
            Route::Server => {
                self.server.helper.check(ctx);
                self.check_now();
            }
            _ => self.acts.push(Act::Reload),
        }
        self.toast("Refreshing…");
    }
}
