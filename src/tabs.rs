//! Tabs, as in a browser: each has its own pages, history and video.
//!
//! The tab on screen lives in the fields of `App`, where every page expects it. Its place in
//! `App::tabs` stays empty meanwhile; `exchange` moves a tab between the two.

use crate::api::Video;
use crate::app::{App, Entry};
use crate::motion;
use crate::mpv::Player;
use crate::store::Store;
use crate::theme::*;
use crate::watch::{PendingCaption, Screen, Watch};
use crate::widgets::*;
use crate::windows::Place;
use eframe::egui::{self, pos2, vec2, CornerRadius, Id, Rect, Sense, Stroke, Ui, UiBuilder};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

/// Height of the row of tabs.
/// Where the drawing finds out that there are no tabs.
const OFF: &str = "no-tabs";

pub fn off(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(egui::Id::unique(OFF)).unwrap_or(false))
}

pub const STRIP: f32 = 40.0;
/// Videos that stay loaded, so going back to one is instant. Older ones load again.
const PLAYERS: usize = 3;
/// Closed tabs that can be opened again.
const CLOSED: usize = 10;
const WIDEST: f32 = 220.0;
const NARROWEST: f32 = 72.0;
/// A pinned tab is only its picture.
const PIN: f32 = 44.0;

/// A video for a tab that nobody has looked at yet.
pub struct Waiting {
    pub video: Video,
    pub queue: Vec<Video>,
    pub title: String,
    pub start: Option<f64>,
    /// Comes back paused: it was on screen when HomeTube was closed.
    pub quiet: bool,
}

#[derive(Default)]
pub struct Tab {
    pub id: u64,
    /// Kept small at the start of the row.
    pub pinned: bool,
    /// Its page is asked for once somebody looks at it.
    unread: bool,
    /// The tab it was opened from; its next ones line up behind it.
    from: Option<u64>,
    /// When it was last looked at; higher is later.
    used: u64,
    /// What to call it until its page has loaded.
    hint: String,
    pub waiting: Option<Waiting>,
    pub past: Vec<Entry>,
    pub future: Vec<Entry>,
    pub now: Entry,
    pub watch: Option<Watch>,
    pub engine: Option<Player>,
    pub screen: Screen,
    caption_due: Option<PendingCaption>,
    query: String,
    playlist_search: String,
    playlist_sort: usize,
    transcript_find: String,
}

impl Tab {
    /// Pauses its video, because another one begins.
    pub fn hold(&mut self) {
        if let Some(w) = &mut self.watch {
            w.hold(self.engine.as_ref());
        }
    }

    /// One that was open when HomeTube was closed. Nothing is loaded for it yet.
    pub fn from_last_time(
        id: u64,
        pinned: bool,
        hint: String,
        query: String,
        now: Entry,
        waiting: Option<Waiting>,
    ) -> Self {
        Self {
            id,
            pinned,
            unread: true,
            hint,
            query,
            now,
            waiting,
            ..Default::default()
        }
    }

    /// Takes its player away, remembering where the video was.
    fn release(&mut self) -> Option<Player> {
        let e = self.engine.take()?;
        if let Some(w) = &mut self.watch {
            w.doze(&e.status());
        }
        self.screen.blank();
        self.caption_due = None;
        e.stop();
        e.set_shown(false);
        Some(e)
    }
}

/// Which tab gives up its player: one that needs none, else the one looked at longest ago.
/// Each is (place, has a video, last looked at).
fn least_needed(tabs: impl Iterator<Item = (usize, bool, u64)>) -> Option<usize> {
    tabs.min_by_key(|(_, video, used)| (*video, *used))
        .map(|t| t.0)
}

/// Where a tab opened from `here` goes: behind the ones opened from it before.
fn place_after(here: usize, id: u64, openers: &[Option<u64>]) -> usize {
    here + 1
        + openers
            .iter()
            .skip(here + 1)
            .take_while(|from| **from == Some(id))
            .count()
}

/// The tab to show once number `closed` of `count` is gone: the next one, else the one before.
fn neighbour(closed: usize, count: usize) -> usize {
    if closed + 1 < count {
        closed + 1
    } else {
        closed.saturating_sub(1)
    }
}

/// How wide each tab is when `count` of them share `room`.
fn tab_width(room: f32, count: usize) -> f32 {
    (room / count.max(1) as f32).clamp(NARROWEST, WIDEST)
}

/// Where the tabs are in their row: first the pinned ones, then the others.
#[derive(Clone, Copy)]
struct Layout {
    pins: usize,
    count: usize,
    wide: f32,
}

impl Layout {
    fn new(room: f32, pins: usize, count: usize) -> Self {
        let wide = tab_width(room - pins as f32 * PIN, count - pins);
        Self { pins, count, wide }
    }

    /// Where tab `i` begins; `count` gives the end of the last one.
    fn left(&self, i: usize) -> f32 {
        let pins = i.min(self.pins);
        pins as f32 * PIN + (i - pins) as f32 * self.wide
    }

    fn width(&self, i: usize) -> f32 {
        if i < self.pins {
            PIN
        } else {
            self.wide
        }
    }

    /// How far to scroll so that tab `i` is seen whole, as little as possible from `at`. If there
    /// is no room for all of it, its beginning counts.
    fn bring_into_view(&self, i: usize, at: f32, room: f32) -> f32 {
        let left = self.left(i);
        at.clamp((left + self.width(i) - room).max(0.0).min(left), left)
    }

    /// The place for tab `i` while its middle is dragged to `x`. Pinned tabs stay among themselves.
    fn place(&self, i: usize, x: f32) -> usize {
        if i < self.pins {
            ((x / PIN).max(0.0) as usize).min(self.pins - 1)
        } else {
            let n = ((x - self.left(self.pins)) / self.wide).max(0.0) as usize;
            (self.pins + n).min(self.count - 1)
        }
    }
}

/// The icon and name of a tab.
fn label(store: &Store, now: &Entry, video: Option<&Video>, hint: &str) -> (MaterialIcon, String) {
    let or = |name: &str, other: &str| {
        let name = if name.is_empty() { hint } else { name };
        if name.is_empty() { other } else { name }.to_string()
    };
    match now.route.as_ref().unwrap_or(&Route::Home) {
        Route::Home => (ICON_HOME.outlined(), "Home".into()),
        Route::Shorts => (ICON_BOLT.outlined(), "Shorts".into()),
        Route::Subscriptions => (ICON_SUBSCRIPTIONS.outlined(), "Subscriptions".into()),
        Route::Search(q) => (ICON_SEARCH, q.clone()),
        Route::Watch(id) => {
            let known = video
                .filter(|v| v.id == *id)
                .map_or("", |v| v.title.as_str());
            (ICON_PLAY_ARROW.outlined(), or(known, "Video"))
        }
        Route::Channel(id) => {
            let known = now.channel.ready().map(|c| c.name.as_str()).unwrap_or("");
            let sub = store.data.subs.iter().find(|s| s.id == *id);
            let known = if known.is_empty() {
                sub.map_or("", |s| &s.name)
            } else {
                known
            };
            (ICON_PERSON.outlined(), or(known, "Channel"))
        }
        Route::Playlist(_) => {
            let known = now.playlist.ready().map_or("", |p| p.title.as_str());
            (ICON_PLAYLIST_PLAY, or(known, "Playlist"))
        }
        Route::List(id) => {
            let known = store.data.lists.iter().find(|l| l.id == *id);
            (
                ICON_PLAYLIST_PLAY,
                or(known.map_or("", |l| &l.name), "Playlist"),
            )
        }
        Route::History => (ICON_HISTORY, "History".into()),
        Route::You => (ICON_ACCOUNT_CIRCLE.outlined(), "You".into()),
        Route::Playlists => (ICON_PLAYLIST_PLAY, "Playlists".into()),
        Route::Later => (ICON_SCHEDULE.outlined(), "Watch later".into()),
        Route::Liked => (ICON_THUMB_UP.outlined(), "Liked videos".into()),
        Route::Topic(i) => {
            let t = &crate::pages::TOPICS[*i];
            (t.icon.outlined(), t.name.into())
        }
        Route::Settings => (ICON_SETTINGS.outlined(), "Settings".into()),
        Route::Server => (ICON_DNS.outlined(), "Video server".into()),
        Route::Downloads => (ICON_DOWNLOAD, "Downloads".into()),
        Route::Folder(at) => (ICON_FOLDER.outlined(), crate::downloads::last(at).into()),
        Route::Stats => (ICON_BAR_CHART.outlined(), "Stats".into()),
    }
}

/// The channel picture for a pinned tab.
fn tab_face(store: &Store, now: &Entry, video: Option<&Video>) -> Option<String> {
    let (known, id) = match now.route.as_ref()? {
        Route::Watch(id) => {
            let v = video.filter(|v| v.id == *id)?;
            (v.avatar.clone(), &v.author_id)
        }
        Route::Channel(id) => (
            now.channel
                .ready()
                .map(|c| c.avatar.clone())
                .unwrap_or_default(),
            id,
        ),
        _ => return None,
    };
    let known = if known.is_empty() {
        store.known_avatar(id)
    } else {
        known
    };
    Some(face_key(&known, id)).filter(|k| !k.is_empty())
}

/// What the right mouse button offers on a tab.
fn tab_menu(tab: &egui::Response, pinned: bool, alone: bool, pal: &Pal) -> Option<fn(u64) -> Act> {
    let mut chosen: Option<fn(u64) -> Act> = None;
    egui::Popup::context_menu(tab)
        .frame(menu_frame(pal))
        .width(200.0)
        .show(|ui| {
            ui.set_width(200.0);
            if menu_item(ui, Some(ICON_REFRESH), "Refresh", pal) {
                chosen = Some(Act::RefreshTab);
            }
            let (ic, name) = if pinned {
                (ICON_KEEP_OFF, "Unpin")
            } else {
                (ICON_KEEP, "Pin")
            };
            if menu_item(ui, Some(ic), name, pal) {
                chosen = Some(Act::PinTab);
            }
            let ic = Some(ICON_OPEN_IN_NEW);
            if !alone && menu_item(ui, ic, "Move to a new window", pal) {
                chosen = Some(Act::TabToWindow);
            }
            if menu_item(ui, Some(ICON_CLOSE), "Close", pal) {
                chosen = Some(Act::CloseTab);
            }
        });
    chosen
}

impl App {
    /// Swaps what is on screen with what is kept in place `i`.
    fn exchange(&mut self, i: usize) {
        use std::mem::swap;
        let t = &mut self.tabs.all[i];
        swap(&mut self.tabs.past, &mut t.past);
        swap(&mut self.tabs.future, &mut t.future);
        swap(&mut self.tabs.now, &mut t.now);
        swap(&mut self.playing.watch, &mut t.watch);
        swap(&mut self.playing.engine, &mut t.engine);
        swap(&mut self.playing.screen, &mut t.screen);
        swap(&mut self.playing.caption_due, &mut t.caption_due);
        swap(&mut self.search.query, &mut t.query);
        swap(&mut self.list.search, &mut t.playlist_search);
        swap(&mut self.list.sort, &mut t.playlist_sort);
        swap(&mut self.playing.transcript_find, &mut t.transcript_find);
    }

    pub fn new_tab_id(&mut self) -> u64 {
        self.tabs.ids += 1;
        self.tabs.ids
    }

    /// The first tab, when the app starts.
    pub fn first_tab(&mut self) {
        let id = self.new_tab_id();
        self.tabs.all = vec![Tab {
            id,
            ..Default::default()
        }];
        self.tabs.here = 0;
        self.tabs.stage = id;
    }

    /// Does something as if tab `i` were the one on screen, then puts everything back.
    pub fn in_tab<R>(
        &mut self,
        ctx: &egui::Context,
        i: usize,
        work: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if i == self.tabs.here || i >= self.tabs.all.len() {
            return work(self);
        }
        let mine = std::mem::take(&mut self.acts);
        let (here, behind) = (self.tabs.here, self.tabs.behind);
        self.exchange(here);
        self.exchange(i);
        (self.tabs.here, self.tabs.behind) = (i, true);
        let out = work(self);
        // Carrying one out can ask for another, such as opening the next video.
        while !self.acts.is_empty() {
            self.carry_out(ctx);
        }
        self.exchange(i);
        self.exchange(here);
        (self.tabs.here, self.tabs.behind) = (here, behind);
        self.acts = mine;
        out
    }

    /// The place of the tab whose video plays, or played last.
    pub fn stage_at(&self) -> usize {
        self.tabs
            .all
            .iter()
            .position(|t| t.id == self.tabs.stage)
            .unwrap_or(self.tabs.here)
    }

    pub fn on_stage(&self) -> bool {
        self.window == self.playing_in && self.stage_at() == self.tabs.here
    }

    /// Like `in_tab`, for the tab whose video plays, whichever window it is in.
    pub fn with_stage(&mut self, ctx: &egui::Context, work: impl FnOnce(&mut Self)) {
        self.in_window(self.playing_in, |app| {
            app.in_tab(ctx, app.stage_at(), work);
        });
    }

    /// Only one video plays at a time: this tab's from now on, so the others pause.
    pub fn hold_others(&mut self) {
        self.tabs.stage = self.tabs.all[self.tabs.here].id;
        for t in &mut self.tabs.all {
            t.hold();
        }
        self.hold_other_windows();
    }

    /// A player that is there already, once there are as many as there should be. Nothing means
    /// a new one can be made.
    pub fn free_player(&mut self) -> Option<Player> {
        if let Some(p) = self.tabs.spare.pop() {
            return Some(p);
        }
        let busy: Vec<_> = self
            .tabs
            .all
            .iter()
            .enumerate()
            .filter(|(_, t)| t.engine.is_some())
            .map(|(i, t)| (i, t.watch.is_some(), t.used))
            .collect();
        if busy.len() < PLAYERS {
            return None;
        }
        self.tabs.all[least_needed(busy.into_iter())?].release()
    }

    // ------------------------------------------------------------ opening, changing, closing

    /// Shows the tab with this name-number.
    pub fn select_tab(&mut self, ctx: &egui::Context, id: u64) {
        let Some(to) = self.tabs.all.iter().position(|t| t.id == id) else {
            return;
        };
        if to == self.tabs.here {
            return;
        }
        self.look_away(ctx);
        // A short stops when you look away, as when leaving its page.
        if self.route() == Route::Shorts {
            if let Some(w) = &mut self.playing.watch {
                w.hold(self.playing.engine.as_ref());
            }
        }
        self.exchange(self.tabs.here);
        self.look_at(ctx, to);
    }

    /// Before another tab comes on screen.
    fn look_away(&mut self, ctx: &egui::Context) {
        if self.playing.fullscreen || self.playing.popout.is_some() {
            self.toggle_fullscreen(ctx);
        }
        self.preview.stop();
        self.moves.swipe.cancel();
        self.list.drag = None;
        self.menu.drawer = false;
        self.search.open = false;
        self.playing.screen.menu = None;
        self.playing.screen.drag = None;
        if let Some(e) = &self.playing.engine {
            e.set_shown(false);
        }
        // Typing goes on in the new tab, not in a field of the old one.
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
    }

    /// Brings the tab in place `to` on screen, when nothing is there.
    pub fn look_at(&mut self, ctx: &egui::Context, to: usize) {
        self.tabs.here = to;
        self.exchange(to);
        self.tabs.uses += 1;
        self.tabs.all[to].used = self.tabs.uses;
        self.search.asked = self.search.query.clone();
        // Those were for the words of the tab that is left.
        self.search.suggestions.clear();
        self.search.suggesting = None;
        if let Some(e) = &self.playing.engine {
            e.set_shown(true);
        }
        if std::mem::take(&mut self.tabs.all[to].unread) {
            self.tabs.now = self.entry_for(self.route());
        }
        match self.tabs.all[to].waiting.take() {
            Some(w) => {
                let mut video = w.video;
                if self.find_moved(&mut video) {
                    self.tabs.now.route = Some(Route::Watch(video.id.clone()));
                }
                self.open_video(ctx, video, w.queue, w.title, w.start);
                if let Some(v) = self.playing.watch.as_mut().filter(|_| w.quiet) {
                    v.begin_paused = true;
                }
            }
            None => self.arrived(ctx),
        }
        self.pick_up_video(ctx);
        ctx.request_repaint();
    }

    /// Without tabs only the page on screen stays. The others can be reopened once tabs are on.
    pub fn follow_tab_settings(&mut self, ctx: &egui::Context) {
        let on = self.store.data.settings.tabs;
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(OFF), !on));
        let others = self.tabs.all.len() - 1;
        if on || others == 0 {
            return;
        }
        for i in (0..self.tabs.all.len()).rev() {
            if i != self.tabs.here {
                self.put_aside(i);
                if i < self.tabs.here {
                    self.tabs.here -= 1;
                }
            }
        }
        self.tabs.stage = self.tabs.all[self.tabs.here].id;
        self.toast(&format!(
            "Closed {}",
            crate::util::count(others, "other tab")
        ));
    }

    /// Which of the things just chosen go to a tab or window of their own.
    pub fn choose_place(&mut self, ctx: &egui::Context, on_watch: bool) {
        let st = &self.store.data.settings;
        // As in browsers, also where a link doesn't say its name.
        let (ctrl, shift) = ctx.input(|i| {
            let up = i.pointer.primary_released();
            (i.modifiers.command && up, i.modifiers.shift && up)
        });
        // Beside a video, the next one takes its place.
        let beside = on_watch || self.route() == Route::Shorts;
        let videos = match Place::of(&st.videos_in, st.tabs) {
            _ if beside => Place::Here,
            place => place,
        };
        let tabs = st.tabs;
        for act in &mut self.acts {
            let video = matches!(act, Act::Play { .. });
            if !video && !matches!(act, Act::Go(_)) {
                continue;
            }
            let to: fn(Box<Act>) -> Act = match videos {
                _ if shift => |act| Act::InWindow(Some(act)),
                _ if ctrl && tabs => |act| Act::InTab(act, String::new()),
                Place::Tab if video => Act::InNewTab,
                Place::Window if video => |act| Act::InWindow(Some(act)),
                _ => continue,
            };
            let plain = std::mem::replace(act, Act::NewTab);
            *act = to(Box::new(plain));
        }
    }

    /// Without tabs, what was meant for another one happens here.
    pub fn tab_act(&mut self, ctx: &egui::Context, act: Act) {
        let tabs = self.store.data.settings.tabs;
        match act {
            Act::InTab(act, _) | Act::InNewTab(act) if !tabs => {
                self.acts.push(*act);
                ctx.request_repaint();
            }
            Act::InTab(act, name) => self.open_behind(ctx, *act, name),
            Act::InNewTab(act) => self.open_in_front(ctx, *act),
            Act::NewTab if tabs => self.new_tab(ctx),
            Act::ShowTab(id) => self.select_tab(ctx, id),
            Act::CloseTab(id) => self.close_tab(ctx, id),
            Act::RefreshTab(id) => self.refresh_tab(ctx, id),
            Act::PinTab(id) => self.pin_tab(id),
            Act::InWindow(act) => {
                self.open_window(ctx, act.map(|a| *a));
            }
            Act::TabToWindow(id) => self.tab_to_window(ctx, id),
            _ => {}
        }
    }

    /// Opens a video in a tab of its own and shows it.
    pub fn open_in_front(&mut self, ctx: &egui::Context, act: Act) {
        let before = self.tabs.all.len();
        self.open_behind(ctx, act, String::new());
        if self.tabs.all.len() > before {
            self.select_tab(ctx, self.tabs.ids);
        }
    }

    /// Opens an empty tab at the end and shows it.
    pub fn new_tab(&mut self, ctx: &egui::Context) {
        let route = self.landing();
        let (id, now) = (self.new_tab_id(), self.entry_for(route));
        self.tabs.all.push(Tab {
            id,
            now,
            ..Default::default()
        });
        self.select_tab(ctx, id);
    }

    /// Opens a page or video in a tab of its own, without leaving this one.
    pub fn open_behind(&mut self, ctx: &egui::Context, act: Act, hint: String) {
        let (route, waiting) = match act {
            Act::Go(route) => (route, None),
            Act::Play {
                video,
                queue,
                title,
                start,
            } => (
                Route::Watch(video.id.clone()),
                Some(Waiting {
                    video,
                    queue,
                    title,
                    start,
                    quiet: false,
                }),
            ),
            other => return self.acts.push(other),
        };
        if let Some(w) = &waiting {
            let via = crate::net::via_server(&self.store.data.settings);
            self.playing.ahead.ask(ctx, &self.api, &w.video.id, via);
        }
        let query = match &route {
            Route::Search(q) => q.clone(),
            _ => String::new(),
        };
        let (id, now) = (self.new_tab_id(), self.entry_for(route));
        let me = self.tabs.all[self.tabs.here].id;
        let openers: Vec<_> = self.tabs.all.iter().map(|t| t.from).collect();
        let tab = Tab {
            id,
            from: Some(me),
            hint,
            waiting,
            now,
            query,
            ..Default::default()
        };
        // Never between the pinned ones.
        let behind = self.tabs.here.max(self.pins().saturating_sub(1));
        self.tabs.all.insert(place_after(behind, me, &openers), tab);
        if self.playing.fullscreen || self.playing.popout.is_some() {
            self.toast("Opened in a new tab");
        }
    }

    pub fn close_tab(&mut self, ctx: &egui::Context, id: u64) {
        let Some(at) = self.tabs.all.iter().position(|t| t.id == id) else {
            return;
        };
        if at == self.tabs.here {
            self.look_away(ctx);
            self.exchange(at);
            if self.tabs.all.len() == 1 {
                // The window stays, with a fresh tab in it.
                let route = self.landing();
                let (id, now) = (self.new_tab_id(), self.entry_for(route));
                self.tabs.all.push(Tab {
                    id,
                    now,
                    ..Default::default()
                });
            }
            self.put_aside(at);
            let next = neighbour(at, self.tabs.all.len() + 1);
            self.look_at(ctx, if next > at { next - 1 } else { next });
        } else {
            self.put_aside(at);
            if at < self.tabs.here {
                self.tabs.here -= 1;
            }
        }
    }

    /// Takes a tab away for another window. It goes on there if it was playing.
    pub fn take_tab(&mut self, ctx: &egui::Context, id: u64) -> Option<Tab> {
        let closed = self.tabs.closed.len();
        self.close_tab(ctx, id);
        // Many closed ones make room for each other, so the number can stay the same.
        let last = self.tabs.closed.last().is_some_and(|(_, t)| t.id == id);
        (last || self.tabs.closed.len() > closed)
            .then(|| self.tabs.closed.pop())?
            .map(|(_, t)| t)
    }

    /// Moves a tab that isn't on screen to the closed ones.
    fn put_aside(&mut self, at: usize) {
        let mut tab = self.tabs.all.remove(at);
        // Opened again, it goes on if it was playing.
        if tab.id == self.tabs.stage {
            if let Some(w) = &mut tab.watch {
                w.hold(tab.engine.as_ref());
            }
        }
        self.tabs.spare.extend(tab.release());
        for e in tab
            .past
            .iter_mut()
            .chain(&mut tab.future)
            .chain([&mut tab.now])
        {
            if let Some(f) = &mut e.feed {
                f.cancel();
            }
        }
        self.tabs.closed.push((at, tab));
        if self.tabs.closed.len() > CLOSED {
            self.tabs.closed.remove(0);
        }
    }

    /// Brings back the tab that was closed last, where it was.
    pub fn reopen_tab(&mut self, ctx: &egui::Context) {
        let Some((at, tab)) = self.tabs.closed.pop() else {
            return;
        };
        let (pins, id) = (self.pins(), tab.id);
        let at = if tab.pinned {
            at.min(pins)
        } else {
            at.clamp(pins, self.tabs.all.len())
        };
        self.tabs.all.insert(at, tab);
        if at <= self.tabs.here {
            self.tabs.here += 1;
        }
        self.select_tab(ctx, id);
    }

    /// The tab `by` places further, round and round.
    pub fn step_tab(&mut self, ctx: &egui::Context, by: isize) {
        let n = self.tabs.all.len() as isize;
        let to = (self.tabs.here as isize + by).rem_euclid(n) as usize;
        self.select_tab(ctx, self.tabs.all[to].id);
    }

    /// Ctrl+1 to Ctrl+8 are the first tabs, Ctrl+9 is the last, as in browsers.
    pub fn tab_number(&mut self, ctx: &egui::Context, n: usize) {
        let to = if n == 9 { self.tabs.all.len() } else { n };
        if let Some(id) = to
            .checked_sub(1)
            .and_then(|i| self.tabs.all.get(i))
            .map(|t| t.id)
        {
            self.select_tab(ctx, id);
        }
    }

    /// What tab `i` is called.
    pub fn tab_name(&self, i: usize) -> String {
        self.tab_label(i).1
    }

    /// The page and the video of tab `i`, wherever they are kept now.
    fn tab_page(&self, i: usize) -> (&Entry, Option<&Video>) {
        let t = &self.tabs.all[i];
        let (now, w) = if i == self.tabs.here {
            (&self.tabs.now, &self.playing.watch)
        } else {
            (&t.now, &t.watch)
        };
        let open = w.as_ref().map(|w| &w.video);
        (now, open.or(t.waiting.as_ref().map(|w| &w.video)))
    }

    fn tab_label(&self, i: usize) -> (MaterialIcon, String) {
        let (now, video) = self.tab_page(i);
        label(&self.store, now, video, &self.tabs.all[i].hint)
    }

    fn pins(&self) -> usize {
        self.tabs.all.iter().filter(|t| t.pinned).count()
    }

    /// Pins a tab to the start of the row, or lets it go again.
    pub fn pin_tab(&mut self, id: u64) {
        let Some(at) = self.tabs.all.iter().position(|t| t.id == id) else {
            return;
        };
        self.tabs.all[at].pinned ^= true;
        // Behind the last pinned one, either way.
        let to = self
            .tabs
            .all
            .iter()
            .filter(|t| t.pinned && t.id != id)
            .count();
        self.move_tab(at, to);
        self.tabs.strip_seen.0 = usize::MAX;
    }

    /// Loads a tab again, without going to it.
    pub fn refresh_tab(&mut self, ctx: &egui::Context, id: u64) {
        let Some(at) = self.tabs.all.iter().position(|t| t.id == id) else {
            return;
        };
        if at == self.tabs.here {
            self.refresh_page(ctx);
            return;
        }
        let t = &mut self.tabs.all[at];
        let plays = t
            .engine
            .as_ref()
            .map(|e| e.status())
            .is_some_and(|s| s.loaded && !s.paused);
        let shows = matches!(t.now.route, Some(Route::Watch(_)));
        if !shows || (plays && t.id == self.tabs.stage) {
            if !t.unread {
                self.in_tab(ctx, at, |app| app.refresh_page(ctx));
            }
            return;
        }
        // A video that rests is asked about now and opens again once somebody looks at it.
        if let Some(w) = t.watch.take() {
            let start = Some(w.place(t.engine.as_ref()));
            t.release();
            t.waiting = Some(Waiting {
                video: w.video,
                queue: w.queue,
                title: w.queue_title,
                start,
                quiet: false,
            });
        }
        if let Some(w) = &t.waiting {
            let via = crate::net::via_server(&self.store.data.settings);
            self.playing.ahead.forget(&w.video.id);
            self.playing.ahead.ask(ctx, &self.api, &w.video.id, via);
        }
    }

    fn move_tab(&mut self, from: usize, to: usize) {
        let here = self.tabs.all[self.tabs.here].id;
        let t = self.tabs.all.remove(from);
        self.tabs.all.insert(to.min(self.tabs.all.len()), t);
        self.tabs.here = self.tabs.all.iter().position(|t| t.id == here).unwrap_or(0);
    }

    /// Leaves only the tab on screen: another profile's tabs are nobody else's business.
    pub fn only_this_tab(&mut self) {
        let mut i = self.tabs.all.len();
        while i > 0 {
            i -= 1;
            if i != self.tabs.here {
                let mut t = self.tabs.all.remove(i);
                self.tabs.spare.extend(t.release());
                if i < self.tabs.here {
                    self.tabs.here -= 1;
                }
            }
        }
        self.tabs.closed.clear();
        self.tabs.stage = self.tabs.all[self.tabs.here].id;
    }

    /// Takes everything away, also what is on screen; other tabs have to come next.
    pub fn clear_tabs(&mut self, ctx: &egui::Context) {
        self.look_away(ctx);
        self.exchange(self.tabs.here);
        for mut t in std::mem::take(&mut self.tabs.all) {
            self.tabs.spare.extend(t.release());
        }
        self.tabs.closed.clear();
        self.tabs.here = 0;
    }

    /// Goes through the pages of all tabs, except the one that is on screen now. The change
    /// returns false for a page that has to go; a tab that shows such a page gets the first one.
    pub fn change_pages(&mut self, change: impl Fn(&mut Self, &mut Entry) -> bool) {
        let all = |app: &mut Self, list: &mut Vec<Entry>| {
            let mut kept = std::mem::take(list);
            kept.retain_mut(|e| change(app, e));
            *list = kept;
        };
        let mut mine = (
            std::mem::take(&mut self.tabs.past),
            std::mem::take(&mut self.tabs.future),
        );
        all(self, &mut mine.0);
        all(self, &mut mine.1);
        (self.tabs.past, self.tabs.future) = mine;
        let mut tabs = std::mem::take(&mut self.tabs.all);
        let mut closed = std::mem::take(&mut self.tabs.closed);
        let rest = tabs
            .iter_mut()
            .enumerate()
            .filter(|(i, _)| *i != self.tabs.here)
            .map(|(_, t)| t)
            .chain(closed.iter_mut().map(|(_, t)| t));
        let rest: Vec<_> = rest.collect();
        for t in rest {
            all(self, &mut t.past);
            all(self, &mut t.future);
            let mut now = vec![std::mem::take(&mut t.now)];
            all(self, &mut now);
            t.now = match now.pop() {
                Some(e) => e,
                None => {
                    self.tabs.spare.extend(t.release());
                    t.watch = None;
                    self.entry_for(self.landing())
                }
            };
        }
        self.tabs.all = tabs;
        self.tabs.closed = closed;
    }

    /// Lets go of every player, also those of tabs in the background.
    pub fn drop_players(&mut self) {
        self.playing.engine = None;
        self.tabs.spare.clear();
        for t in &mut self.tabs.all {
            t.engine = None;
        }
    }

    /// Closes a video wherever it is open, before its file is deleted.
    pub fn close_everywhere(&mut self, ctx: &egui::Context, video: &str) {
        self.each_window(|app| app.close_here(ctx, video));
    }

    fn close_here(&mut self, ctx: &egui::Context, video: &str) {
        for i in 0..self.tabs.all.len() {
            self.in_tab(ctx, i, |app| {
                if app
                    .playing
                    .watch
                    .as_ref()
                    .is_some_and(|w| w.video.id == video)
                {
                    app.close_video();
                    app.acts.push(Act::Go(Route::Downloads));
                }
            });
            // Not looked at yet, so there is nothing to close in it.
            let t = &mut self.tabs.all[i];
            if t.waiting.as_ref().is_some_and(|w| w.video.id == video) {
                t.waiting = None;
                t.now.route = Some(Route::Downloads);
            }
        }
        self.tabs
            .closed
            .retain(|(_, t)| t.watch.as_ref().is_none_or(|w| w.video.id != video));
    }

    // ------------------------------------------------------------ the row of tabs

    pub fn tab_strip(&mut self, ui: &mut Ui, bar: Rect) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        self.moves.no_swipe_rects.push(bar);
        let back = mix(pal.bg, pal.text, 0.07);
        ui.painter().rect_filled(bar, 0, back);

        let n = self.tabs.all.len();
        let row = Rect::from_min_max(
            pos2(bar.left() + 8.0, bar.top() + 5.0),
            pos2(bar.right() - 44.0, bar.bottom()),
        );
        let lay = Layout::new(row.width(), self.pins(), n);
        self.scroll_strip(ui, bar, row.width(), &lay);
        let strip = Strip {
            row,
            lay,
            back,
            playing: self.playing_tab(),
            held: self.tabs.drag.map(|d| d.0),
        };

        let mut c = ui.new_child(UiBuilder::new().max_rect(row).id_salt("tabs"));
        c.set_clip_rect(row.intersect(ui.clip_rect()));
        let mut acts = Vec::new();
        let mut moved = None;
        // The one being dragged is drawn last, above the others.
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|i| Some(self.tabs.all[*i].id) == strip.held);
        for i in order {
            let (left, to) = self.tab_left(&ctx, &strip, i);
            if to != i {
                moved = Some((i, to));
            }
            self.one_tab(&c, &strip, i, left, &mut acts);
        }
        if let Some((from, to)) = moved {
            self.move_tab(from, to);
            self.tabs.strip_seen.0 = self.tabs.here;
            ctx.request_repaint();
        }
        if self.tabs.drag.is_some() && !ctx.input(|i| i.pointer.any_down()) {
            self.tabs.drag = None;
        }

        let at = pos2(
            (row.left() + lay.left(n)).min(row.right()) + 20.0,
            bar.center().y + 1.0,
        );
        let b = hit(ui, Rect::from_center_size(at, vec2(32.0, 32.0)), "tab-new").button("New tab");
        let t = motion::hover(ui, b.id, b.hovered());
        ui.painter()
            .circle_filled(at, 15.0, pal.fill_hover.gamma_multiply(t));
        icon(ui.painter(), at, ICON_ADD, 20.0, pal.text);
        if b.on_hover_text("New tab").clicked() {
            acts.push(Act::NewTab);
        }
        self.acts.append(&mut acts);
    }

    /// Many tabs: the wheel moves the row, and the tab on screen is always brought into view.
    fn scroll_strip(&mut self, ui: &Ui, bar: Rect, room: f32, lay: &Layout) {
        let tabs = &mut self.tabs;
        if ui.rect_contains_pointer(bar) {
            let d = ui.input(|i| i.smooth_scroll_delta);
            tabs.strip_at -= d.x + d.y;
        }
        let seen = (tabs.here, lay.count);
        if tabs.strip_seen != seen {
            tabs.strip_seen = seen;
            tabs.strip_at = lay.bring_into_view(tabs.here, tabs.strip_at, room);
        }
        let most = (lay.left(lay.count) - room).max(0.0);
        tabs.strip_at = tabs.strip_at.clamp(0.0, most);
    }

    /// The place of the tab that can be heard.
    fn playing_tab(&self) -> Option<usize> {
        let i = self.stage_at();
        let e = if i == self.tabs.here {
            &self.playing.engine
        } else {
            &self.tabs.all[i].engine
        };
        let s = e.as_ref().map(|e| e.status()).unwrap_or_default();
        (s.loaded && !s.paused && !s.ended).then_some(i)
    }

    /// Where tab `i` begins on screen, and the place in the row it wants while it is dragged.
    fn tab_left(&self, ctx: &egui::Context, strip: &Strip, i: usize) -> (f32, usize) {
        let (row, lay, id) = (strip.row, &strip.lay, self.tabs.all[i].id);
        let w = lay.width(i);
        let begin = row.left() - self.tabs.strip_at;
        let key = tab_key(id);
        let pointer = ctx.pointer_interact_pos();
        match self.tabs.drag.zip(pointer).filter(|(d, _)| d.0 == id) {
            Some(((_, grab), p)) => {
                let x = between(p.x - grab, row.left(), row.right() - w);
                // Once let go, it glides from here to its place.
                motion::hold(ctx, key, x - begin);
                (x, lay.place(i, x + w / 2.0 - begin))
            }
            None => (begin + motion::glide(ctx, key, lay.left(i)), i),
        }
    }

    fn one_tab(&mut self, c: &Ui, strip: &Strip, i: usize, left: f32, acts: &mut Vec<Act>) {
        let pal = self.pal;
        let ctx = c.ctx();
        let id = self.tabs.all[i].id;
        let (w, pinned) = (strip.lay.width(i), i < strip.lay.pins);
        let r = Rect::from_min_size(pos2(left, strip.row.top()), vec2(w, strip.row.height()));
        let resp = c.interact(r, tab_key(id), Sense::click_and_drag());
        let on = i == self.tabs.here;
        let over = c.rect_contains_pointer(r) && self.tabs.drag.is_none();
        self.tab_back(c, strip, i, r, over);

        let (ic, name) = self.tab_label(i);
        let resp = resp.named(egui::Role::Tab, Some(on), &name);
        if let Some(act) = tab_menu(&resp, pinned, self.tabs.all.len() == 1, &pal) {
            acts.push(act(id));
        }
        let ink = if on { pal.text } else { pal.sub };
        let sounds = strip.playing == Some(i);
        let (ic, tint) = match (sounds, self.store.data.settings.muted) {
            (true, true) => (ICON_VOLUME_OFF, pal.text),
            (true, false) => (ICON_VOLUME_UP, pal.text),
            _ => (ic, ink),
        };
        let mid = r.center().y - 1.0;
        if pinned {
            let at = pos2(r.center().x, mid);
            let back = if on { pal.bg } else { strip.back };
            self.pinned_sign(c, i, at, ic, tint, sounds.then_some(back));
        } else {
            icon(c.painter(), pos2(r.left() + 20.0, mid), ic, 18.0, tint);
        }
        let cross = has_cross(pinned, on, over, w);
        let room = w - 34.0 - if cross { 32.0 } else { 10.0 };
        if room > 14.0 {
            let font = if on { medium(13.0) } else { regular(13.0) };
            text(
                c.painter(),
                pos2(r.left() + 34.0, mid - 9.0),
                &name,
                spec(font, ink, room, 1, 18.0),
            );
        }
        let at = pos2(r.right() - 18.0, mid);
        let cross_at = Rect::from_center_size(at, vec2(24.0, 24.0));
        // A press on the cross also reaches the tab below it, which can be dragged.
        let from = ctx.input(|i| i.pointer.press_origin());
        let on_cross = cross && from.is_some_and(|p| cross_at.contains(p));
        let closed = cross && {
            let b = hit(c, cross_at, ("tab-x", id)).button("Close tab");
            let t = motion::hover(c, b.id, b.hovered());
            c.painter()
                .circle_filled(at, 11.0, pal.fill_hover.gamma_multiply(t));
            icon(c.painter(), at, ICON_CLOSE, 16.0, mix(pal.sub, pal.text, t));
            b.clicked()
        };
        if closed || (resp.middle_clicked() && !pinned) {
            acts.push(Act::CloseTab(id));
        } else if (resp.clicked()
            || resp.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_pressed()))
            && !on
            && !on_cross
        {
            // On the press, not the release: that is how browsers feel quick.
            acts.push(Act::ShowTab(id));
        }
        if resp.drag_started_by(egui::PointerButton::Primary) && !on_cross {
            self.tabs.drag = Some((id, from.unwrap_or(r.min).x - r.left()));
        }
        if resp.drag_stopped() {
            self.tabs.drag = None;
        }
        if self.tabs.drag.is_none() {
            resp.on_hover_text(name);
        }
    }

    /// What is behind the name of tab `i`. The one on screen is joined to its page.
    fn tab_back(&self, c: &Ui, strip: &Strip, i: usize, r: Rect, over: bool) {
        let (pal, id) = (self.pal, self.tabs.all[i].id);
        let on = i == self.tabs.here;
        let lit = motion::hover(c, tab_key(id), over && !on);
        let shape = r.shrink2(vec2(1.0, 0.0));
        if on {
            let top = CornerRadius {
                nw: 10,
                ne: 10,
                sw: 0,
                se: 0,
            };
            c.painter().rect_filled(shape, top, pal.bg);
            return;
        }
        let ink = if strip.held == Some(id) {
            pal.fill
        } else {
            pal.fill_hover.gamma_multiply(lit * 0.7)
        };
        c.painter()
            .rect_filled(shape.with_max_y(r.bottom() - 4.0), 10, ink);
        // A thin line between two quiet tabs.
        if i + 1 < strip.lay.count && i + 1 != self.tabs.here && lit == 0.0 {
            c.painter().vline(
                r.right(),
                (r.top() + 9.0)..=(r.bottom() - 11.0),
                Stroke::new(1.0, pal.line),
            );
        }
    }

    /// A pinned tab shows the picture of its channel, if it has one. With `sounds` the icon sits
    /// in the corner of that, on this colour.
    fn pinned_sign(
        &mut self,
        c: &Ui,
        i: usize,
        at: egui::Pos2,
        ic: MaterialIcon,
        tint: egui::Color32,
        sounds: Option<egui::Color32>,
    ) {
        let (now, video) = self.tab_page(i);
        let whose = tab_face(&self.store, now, video);
        let Some(face) = whose.and_then(|k| self.img.get(&k, 200)) else {
            icon(c.painter(), at, ic, 19.0, tint);
            return;
        };
        let r = Rect::from_center_size(at, vec2(22.0, 22.0));
        picture(c, r, &face, round(11.0));
        if let Some(back) = sounds {
            let at = at + vec2(9.0, 8.0);
            c.painter().circle_filled(at, 7.5, back);
            icon(c.painter(), at, ic, 12.0, tint);
        }
    }
}

/// What all tabs need to know to be drawn.
struct Strip {
    row: Rect,
    lay: Layout,
    /// The colour behind the row.
    back: egui::Color32,
    /// The place of the tab that can be heard.
    playing: Option<usize>,
    /// The tab being dragged.
    held: Option<u64>,
}

fn tab_key(id: u64) -> Id {
    Id::unique(("tab", id))
}

/// Narrow tabs keep their cross for the one on screen, so a press can't close by accident.
fn has_cross(pinned: bool, on_screen: bool, pointed_at: bool, width: f32) -> bool {
    !pinned && (on_screen || (pointed_at && width > 110.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tab_that_needs_its_player_least_gives_it_up() {
        // Without a video first, whenever it was looked at.
        let tabs = [(0, true, 1), (1, false, 9), (2, true, 3)];
        assert_eq!(least_needed(tabs.into_iter()), Some(1));
        let tabs = [(0, true, 7), (3, true, 2), (4, true, 5)];
        assert_eq!(least_needed(tabs.into_iter()), Some(3));
        assert_eq!(least_needed([].into_iter()), None);
    }

    #[test]
    fn new_tabs_line_up_behind_the_one_they_came_from() {
        let from = |ids: &[u64]| {
            ids.iter()
                .map(|i| (*i > 0).then_some(*i))
                .collect::<Vec<_>>()
        };
        assert_eq!(place_after(0, 1, &from(&[0])), 1);
        // Two were opened from tab 1 already, then comes one of somebody else.
        assert_eq!(place_after(0, 1, &from(&[0, 1, 1, 7])), 3);
        assert_eq!(place_after(1, 2, &from(&[0, 0, 0])), 2);
    }

    #[test]
    fn closing_shows_the_next_tab_or_the_last_one() {
        assert_eq!(neighbour(0, 3), 1);
        assert_eq!(neighbour(2, 3), 1);
        assert_eq!(neighbour(0, 1), 0);
    }

    #[test]
    fn tabs_share_the_room_within_limits() {
        assert_eq!(tab_width(1000.0, 2), WIDEST);
        assert_eq!(tab_width(1000.0, 10), 100.0);
        assert_eq!(tab_width(1000.0, 50), NARROWEST);
    }

    #[test]
    fn pinned_tabs_are_small_and_keep_to_themselves() {
        let lay = Layout::new(1000.0, 2, 5);
        assert_eq!(
            (lay.left(0), lay.left(1), lay.left(2)),
            (0.0, PIN, 2.0 * PIN)
        );
        assert_eq!((lay.width(1), lay.width(2)), (PIN, WIDEST));
        assert_eq!(lay.left(5), 2.0 * PIN + 3.0 * WIDEST);
        assert_eq!(lay.place(0, 900.0), 1);
        assert_eq!(lay.place(4, -20.0), 2);
        assert_eq!(lay.place(2, 2.0 * PIN + 1.5 * WIDEST), 3);
        assert_eq!(lay.place(2, 5000.0), 4);
        // All pinned.
        assert_eq!(Layout::new(1000.0, 3, 3).left(3), 3.0 * PIN);
    }

    #[test]
    fn the_tab_on_screen_is_scrolled_into_view() {
        // Twenty of the narrowest share room for five.
        let room = 5.0 * NARROWEST;
        let lay = Layout::new(room, 0, 20);
        let see = |i, at| lay.bring_into_view(i, at, room);
        assert_eq!(see(2, 0.0), 0.0, "seen already");
        assert_eq!(see(7, 0.0), 3.0 * NARROWEST);
        assert_eq!(see(1, 500.0), NARROWEST);
        assert_eq!(see(19, 0.0), 15.0 * NARROWEST);
        // A window too small for even one.
        assert_eq!(lay.bring_into_view(3, 0.0, 10.0), 3.0 * NARROWEST);
        assert_eq!(lay.bring_into_view(0, 40.0, -5.0), 0.0);
    }

    #[test]
    fn a_narrow_tab_is_not_closed_by_accident() {
        assert!(has_cross(false, true, false, NARROWEST));
        assert!(has_cross(false, false, true, WIDEST));
        assert!(!has_cross(false, false, true, NARROWEST));
        assert!(!has_cross(false, false, false, WIDEST));
        assert!(!has_cross(true, true, true, WIDEST), "pinned");
    }
}
