//! Tabs that come back the next time HomeTube opens. They are part of a profile's library, so a
//! password protects them like everything else in it.

use crate::api::Video;
use crate::app::{App, Entry};
use crate::tabs::{Tab, Waiting};
use crate::widgets::{Act, Route};
use crate::windows::Place;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Where a video is changes all the time; that alone is written down this often.
const PLACE_EVERY: Duration = Duration::from_secs(60);

/// How long to wait when the last look was `passed` ago; nothing when it is time. It takes the
/// time as one value: asking the clock twice gave two answers, and the app crashed whenever the
/// second one was just past the limit.
fn until_next_look(passed: Duration) -> Option<Duration> {
    LOOK_EVERY.checked_sub(passed).filter(|d| !d.is_zero())
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptTab {
    pub page: Option<Route>,
    pub name: String,
    pub pinned: bool,
    pub video: Option<Video>,
    pub queue: Vec<Video>,
    pub queue_title: String,
    pub at: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub tabs: Vec<KeptTab>,
    pub here: usize,
}

impl Kept {
    fn read(text: &str) -> Option<Self> {
        let mut k: Self = serde_json::from_str(text).ok()?;
        k.tabs.retain(|t| match &t.page {
            // The list of topics can be another one in a later version.
            Some(Route::Topic(i)) => *i < crate::pages::TOPICS.len(),
            page => page.is_some(),
        });
        k.tabs.sort_by_key(|t| !t.pinned);
        k.here = k.here.min(k.tabs.len().saturating_sub(1));
        (!k.tabs.is_empty()).then_some(k)
    }

    /// The same tabs, wherever their videos are.
    fn same_tabs(&self, other: &Self) -> bool {
        let still = |k: &Self| {
            let mut k = k.clone();
            k.tabs.iter_mut().for_each(|t| t.at = None);
            k
        };
        self == other || still(self) == still(other)
    }
}

#[derive(Default)]
pub struct Keeper {
    /// What the library has.
    saved: Kept,
    looked: Option<Instant>,
    wrote: Option<Instant>,
}

/// Descriptions are long and come again with the video.
fn slim(v: &Video) -> Video {
    Video {
        desc: String::new(),
        ..v.clone()
    }
}

impl App {
    /// Those of the other windows come behind: next time there is one window with all of them.
    fn tabs_now(&mut self) -> Kept {
        let mut all = self.tabs_here();
        let others: Vec<u64> = self.others.iter().map(|w| w.id).collect();
        for id in others {
            let more = self.in_window(id, |app| app.tabs_here().tabs);
            all.tabs
                .extend(more.unwrap_or_default().into_iter().map(|t| KeptTab {
                    // Pinned ones are in front, and `here` counts from there.
                    pinned: false,
                    ..t
                }));
        }
        all
    }

    fn tabs_here(&self) -> Kept {
        let tabs = (0..self.tabs.all.len()).map(|i| {
            let t = &self.tabs.all[i];
            let (now, watch, engine) = if i == self.tabs.here {
                (&self.tabs.now, &self.playing.watch, &self.playing.engine)
            } else {
                (&t.now, &t.watch, &t.engine)
            };
            let page = now.route.clone().unwrap_or(Route::Home);
            let mut out = KeptTab {
                name: self.tab_name(i),
                pinned: t.pinned,
                ..Default::default()
            };
            if let Route::Watch(id) = &page {
                if let Some(w) = watch.as_ref().filter(|w| w.video.id == *id) {
                    out.video = Some(slim(&w.video));
                    out.queue = w.queue.iter().map(slim).collect();
                    out.queue_title = w.queue_title.clone();
                    out.at = Some(w.place(engine.as_ref()));
                } else if let Some(w) = t.waiting.as_ref().filter(|w| w.video.id == *id) {
                    out.video = Some(slim(&w.video));
                    out.queue = w.queue.iter().map(slim).collect();
                    out.queue_title = w.title.clone();
                    out.at = w.start;
                }
            }
            out.page = Some(page);
            out
        });
        Kept {
            tabs: tabs.collect(),
            here: self.tabs.here,
        }
    }

    /// Writes the tabs down when they changed; `now` also when it was only a moment ago.
    pub fn keep_tabs(&mut self, ctx: Option<&egui::Context>, now: bool) {
        if self.aside.is_some() {
            return; // They were written down when the window was closed.
        }
        if let (Some(t), false) = (self.keeper.looked, now) {
            if let Some(left) = until_next_look(t.elapsed()) {
                if let Some(ctx) = ctx {
                    ctx.request_repaint_after(left);
                }
                return;
            }
        }
        self.keeper.looked = Some(Instant::now());
        let kept = if self.store.data.settings.keep_tabs {
            self.tabs_now()
        } else {
            Kept::default()
        };
        let old = &self.keeper.saved;
        let due = self.keeper.wrote.is_none_or(|t| t.elapsed() > PLACE_EVERY);
        if kept == *old || (!now && !due && kept.same_tabs(old)) {
            return;
        }
        let text = if kept.tabs.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&kept).unwrap_or_default()
        };
        self.store.save_tabs(text);
        self.keeper.saved = kept;
        self.keeper.wrote = Some(Instant::now());
    }

    /// The library was replaced as a whole, so the tabs have to be written into it again.
    pub fn keep_tabs_again(&mut self) {
        self.keeper = Keeper::default();
    }

    /// Puts the tabs from last time in the row. None of them is on screen yet; the answer is the
    /// place of the one that was.
    fn tabs_from_library(&mut self) -> Option<usize> {
        if !self.store.data.settings.keep_tabs {
            return None;
        }
        let kept = Kept::read(&self.store.data.tabs)?;
        Some(self.put_tabs(kept))
    }

    fn put_tabs(&mut self, kept: Kept) -> usize {
        self.tabs.all.clear();
        for (i, k) in kept.tabs.iter().enumerate() {
            let page = self.allowed(k.page.clone().unwrap_or(Route::Home));
            let query = match &page {
                Route::Search(q) => q.clone(),
                _ => String::new(),
            };
            let waiting = k.video.clone().map(|video| Waiting {
                video,
                queue: k.queue.clone(),
                title: k.queue_title.clone(),
                start: k.at,
                quiet: i == kept.here,
            });
            let id = self.new_tab_id();
            let now = Entry {
                route: Some(page),
                ..Default::default()
            };
            self.tabs.all.push(Tab::from_last_time(
                id,
                k.pinned,
                k.name.clone(),
                query,
                now,
                waiting,
            ));
        }
        self.keeper.saved = kept;
        self.keeper.wrote = Some(Instant::now());
        self.keeper.saved.here
    }

    /// The window closes and HomeTube stays in the tray: lets go of all that needs a window.
    pub fn go_to_tray(&mut self, ctx: &egui::Context) {
        self.keep_usage();
        self.keep_tabs(None, true);
        self.store.save_if_needed(true);
        self.keep_geometry();
        let kept = self.tabs_now();
        self.only_first_window(ctx);
        self.close_video();
        self.drop_players();
        self.preview.shutdown();
        (self.playing.popout, self.playing.fullscreen) = (None, false);
        self.playing.gl_init = None;
        self.focus_in = None;
        self.acts.clear();
        self.ask = Default::default();
        self.saving.sheet = None;
        self.img.let_go();
        (self.faces.own, self.faces.others) = Default::default();
        self.tabs = crate::app::Tabs::new();
        self.first_tab();
        self.tabs.now = self.entry_for(Route::Settings);
        self.aside = Some(kept);
    }

    /// There is a window again: the same tabs in it, and the video waits where it was.
    pub fn come_back(&mut self, ctx: &egui::Context, gl: Option<crate::mpv::GlInit>) {
        self.playing.gl_init = gl;
        self.faces.own = crate::profile::load(self.store.dir())
            .map(|p| ctx.load_texture("me", p, egui::TextureOptions::LINEAR));
        self.preview = crate::preview::HoverPreview::new(self.opts.read_only());
        self.preview
            .set_rule(&crate::net::Rule::of(&self.store.data.settings));
        if let Some(kept) = self.aside.take() {
            let here = self.put_tabs(kept);
            self.tabs.here = here;
            self.tabs.stage = self.tabs.all[here].id;
            self.look_at(ctx, here);
        }
    }

    /// The tabs when HomeTube opens: those from last time, and `link` in front of them.
    pub fn open_tabs(&mut self, ctx: &egui::Context, link: Option<&str>) {
        let Some(here) = self.tabs_from_library() else {
            self.first_tab();
            self.tabs.now = self.entry_for(self.landing());
            if let Some(what) = link {
                self.open_named(what);
            }
            return;
        };
        self.tabs.here = here;
        self.tabs.stage = self.tabs.all[here].id;
        let to = link.and_then(|what| self.add_tab_for(ctx, what));
        self.look_at(ctx, to.unwrap_or(here));
        if to.is_none() && link.is_some() {
            self.acts_in_new_tab(ctx);
        }
    }

    /// Adds a tab for a page or an address, without showing it, and says where it is.
    fn add_tab_for(&mut self, ctx: &egui::Context, what: &str) -> Option<usize> {
        let before = std::mem::take(&mut self.acts);
        let query = self.search.query.clone();
        self.open_named(what);
        self.search.query = query;
        let act = std::mem::replace(&mut self.acts, before).pop()?;
        if !matches!(act, Act::Go(_) | Act::Play { .. }) {
            // A name to look up first: its answer then goes to the tab on screen.
            self.acts.push(act);
            return None;
        }
        self.open_behind(ctx, act, String::new());
        let id = self.tabs.ids;
        self.tabs.all.iter().position(|t| t.id == id)
    }

    /// Another start of HomeTube asked for this: an address or a page, or nothing.
    pub fn open_from_outside(&mut self, ctx: &egui::Context, what: Option<&str>) {
        let st = &self.store.data.settings;
        let (tabs, place) = (st.tabs, Place::of(&st.links_in, st.tabs));
        let Some(what) = what else {
            if tabs {
                self.new_tab(ctx);
            }
            return;
        };
        if place != Place::Tab {
            // With too many windows it opens in this one.
            let new = (place == Place::Window)
                .then(|| self.open_window(ctx, None))
                .flatten();
            self.in_window(new.unwrap_or(self.window), |app| {
                app.open_named(what);
                // At once: what is chosen on a page may be meant for a new tab, but this isn't.
                app.carry_out(ctx);
            });
            return;
        }
        match self.add_tab_for(ctx, what).map(|i| self.tabs.all[i].id) {
            Some(id) => self.select_tab(ctx, id),
            None => self.acts_in_new_tab(ctx),
        }
    }

    /// What was asked for happens in a new tab instead of the one on screen.
    fn acts_in_new_tab(&mut self, ctx: &egui::Context) {
        if !self.acts.is_empty() {
            let acts = std::mem::take(&mut self.acts);
            self.new_tab(ctx);
            self.acts = acts;
        }
    }

    /// After another profile was opened: its own tabs, or only the one on screen.
    pub fn tabs_of_profile(&mut self, ctx: &egui::Context) {
        crate::notes::forget_typing(ctx);
        self.keeper = Keeper::default();
        self.only_this_tab();
        if !self.store.data.settings.keep_tabs || Kept::read(&self.store.data.tabs).is_none() {
            return;
        }
        self.clear_tabs(ctx);
        if let Some(here) = self.tabs_from_library() {
            self.tabs.stage = self.tabs.all[here].id;
            self.look_at(ctx, here);
        }
    }
}

/// For the test with broken input.
#[cfg(test)]
pub fn read_anything(text: &str) {
    if let Some(k) = Kept::read(text) {
        assert!(k.here < k.tabs.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(page: Route, pinned: bool, at: Option<f64>) -> KeptTab {
        KeptTab {
            page: Some(page),
            pinned,
            at,
            ..Default::default()
        }
    }

    #[test]
    fn looking_at_the_limit_does_not_crash() {
        let tick = Duration::from_nanos(1);
        assert_eq!(until_next_look(Duration::ZERO), Some(LOOK_EVERY));
        assert_eq!(until_next_look(LOOK_EVERY - tick), Some(tick));
        assert_eq!(until_next_look(LOOK_EVERY), None);
        assert_eq!(until_next_look(LOOK_EVERY + tick), None);
    }

    #[test]
    fn tabs_are_read_back_as_they_were() {
        let k = Kept {
            tabs: vec![
                tab(Route::Search("cats & dogs".into()), true, None),
                tab(Route::Watch("abcdefghijk".into()), false, Some(61.5)),
            ],
            here: 1,
        };
        let text = serde_json::to_string(&k).unwrap();
        assert_eq!(Kept::read(&text), Some(k.clone()));
        let mut later = k.clone();
        later.tabs[1].at = Some(70.0);
        assert!(k.same_tabs(&later) && k != later);
        later.here = 0;
        assert!(!k.same_tabs(&later));
    }

    #[test]
    fn what_no_longer_fits_is_left_out() {
        assert_eq!(Kept::read(""), None);
        assert_eq!(Kept::read("{\"tabs\":[]}"), None);
        let k = Kept {
            tabs: vec![
                tab(Route::Topic(9999), false, None),
                tab(Route::Home, false, None),
                tab(Route::Liked, true, None),
            ],
            here: 8,
        };
        let got = Kept::read(&serde_json::to_string(&k).unwrap()).unwrap();
        let pages: Vec<_> = got.tabs.iter().map(|t| t.page.clone().unwrap()).collect();
        assert_eq!((pages, got.here), (vec![Route::Liked, Route::Home], 1));
    }
}
