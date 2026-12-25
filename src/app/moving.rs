//! Moving between pages: links, back and forward.

use super::App;
use super::Entry;
use crate::api::*;
use crate::util::{from_browser, is_from_browser, searched};
use crate::widgets::*;
use eframe::egui::{self};

impl App {
    /// The page everything begins with: a new tab, the logo, and what stands in for a page that
    /// isn't shown.
    pub fn landing(&self) -> Route {
        let name = match self.opts.screenshot {
            Some(_) => "home",
            None => &self.store.data.settings.landing,
        };
        landing(name, self.home_open())
    }

    /// The page itself, or the first one where it isn't to be shown.
    pub fn allowed(&self, route: Route) -> Route {
        match route {
            Route::Home if !self.home_open() => self.landing(),
            Route::Shorts if self.no_shorts() => self.landing(),
            r => r,
        }
    }

    pub fn home_open(&self) -> bool {
        !self.store.data.settings.hide_home
    }

    /// Takes a Home that is hidden now out of every tab.
    pub(super) fn close_home(&mut self) {
        if self.home_open() {
            return;
        }
        self.change_pages(|_, e| e.route != Some(Route::Home));
        if self.route() == Route::Home {
            self.acts.push(Act::Go(self.landing()));
        }
    }

    /// Opens a page named on the command line: a video address or "search:cats", "history"…
    pub fn open_named(&mut self, what: &str) {
        if is_from_browser(what) {
            self.open_from_browser(what);
            return;
        }
        let (name, rest) = what.split_once(':').unwrap_or((what, ""));
        let route = match name {
            "home" => Route::Home,
            "shorts" => Route::Shorts,
            "subscriptions" => Route::Subscriptions,
            "history" => Route::History,
            "you" => Route::You,
            "playlists" => Route::Playlists,
            "later" => Route::Later,
            "liked" => Route::Liked,
            "downloads" if rest.is_empty() => Route::Downloads,
            "downloads" => Route::Folder(rest.into()),
            "stats" => Route::Stats,
            "settings" => {
                self.prefs.tab = settings_part(rest);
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

    /// A link that a web page or the browser's extension sent. It never does more than show a page.
    fn open_from_browser(&mut self, link: &str) {
        let Some(url) = from_browser(link) else {
            self.toast("HomeTube can't open that link");
            return;
        };
        let act = match searched(&url) {
            Some(words) => {
                self.search.query = words.clone();
                Act::Go(Route::Search(words))
            }
            None => link_act(&url),
        };
        if !matches!(act, Act::Browser(_)) {
            self.acts.push(act);
        }
    }

    pub fn entry_mut(&mut self) -> &mut Entry {
        &mut self.tabs.now
    }

    pub fn route(&self) -> Route {
        self.tabs.now.route.clone().unwrap_or(Route::Home)
    }

    pub fn entry_for(&mut self, route: Route) -> Entry {
        let route = self.allowed(route);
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
        let route = self.allowed(route);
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
        // A page that has just been closed is no page to go back to.
        if (entry.route.clone()).is_none_or(|r| self.allowed(r.clone()) == r) {
            self.tabs.past.push(entry);
        }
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
        if let Route::Search(q) = self.route() {
            self.search.asked = q.clone();
            self.search.query = q;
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
                let known = self.store.data.history.find(&id).map(|h| h.video.clone());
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
        let back = last_without_video(self.tabs.past.iter().filter_map(|e| e.route.as_ref()));
        self.acts.push(Act::Go(back.unwrap_or(self.landing())));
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

/// The page that was chosen in Settings to begin with. `home` is false when that one is hidden.
fn landing(name: &str, home: bool) -> Route {
    match name {
        "subscriptions" => Route::Subscriptions,
        "playlists" => Route::Playlists,
        "later" => Route::Later,
        "history" => Route::History,
        _ if !home => Route::Subscriptions,
        _ => Route::Home,
    }
}

/// The part of Settings that goes by this name on the command line.
fn settings_part(name: &str) -> usize {
    match name {
        "theme" | "themes" | "appearance" => 1,
        "player" | "playback" | "external" | "subtitles" => 2,
        "proxy" | "network" | "advanced" => 3,
        "profiles" | "profile" => 4,
        "distraction" | "focus" => 5,
        "privacy" => 6,
        "data" => 11,
        "sponsor" | "dearrow" => 8,
        "downloads" => 9,
        "shortcuts" | "keys" => 10,
        _ => 0,
    }
}

/// The page to go back to while the video goes on in the corner: the last one that shows none.
fn last_without_video<'a>(past: impl DoubleEndedIterator<Item = &'a Route>) -> Option<Route> {
    past.rev()
        .find(|r| !matches!(r, Route::Watch(_) | Route::Shorts))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_put_in_the_corner_leads_back_to_a_page_without_one() {
        let watch = |id: &str| Route::Watch(id.into());
        let past = [
            Route::History,
            Route::Liked,
            watch("a"),
            Route::Shorts,
            watch("b"),
        ];
        assert_eq!(last_without_video(past.iter()), Some(Route::Liked));
        assert_eq!(last_without_video(past[2..].iter()), None);
        assert_eq!(last_without_video([].iter()), None);
    }

    #[test]
    fn unknown_names_lead_to_the_first_page() {
        // A later version may know more of them, and settings can be edited by hand.
        assert_eq!(landing("something new", true), Route::Home);
        assert_eq!(landing("home", false), Route::Subscriptions);
        assert_eq!(landing("later", false), Route::Later);
        assert_eq!(settings_part("something new"), 0);
        assert_eq!(settings_part("proxy"), settings_part("advanced"));
        let all =
            "appearance player network profiles focus privacy sponsor downloads shortcuts data";
        let parts: Vec<usize> = all.split(' ').map(settings_part).collect();
        assert_eq!(parts, [1, 2, 3, 4, 5, 6, 8, 9, 10, 11]);
    }
}
