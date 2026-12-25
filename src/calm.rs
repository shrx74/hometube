//! Calm mode: what the person chose comes first, and nothing is recommended unasked. Home can
//! still be opened on purpose, for a while.

use crate::app::{App, Dialog};
use crate::lock::Since;
use crate::store::Settings;
use crate::widgets::{Act, Route};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// How long Home waits before it can be opened. Long enough to think again.
pub const WAIT: Duration = Duration::from_secs(5);
/// How long it stays open then.
const OPEN: Duration = Duration::from_secs(15 * 60);

/// The settings that calm mode changes, as they were before it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Before {
    landing: String,
    autoplay: bool,
    hide_home: bool,
    hide_related: bool,
    hide_explore: bool,
    hide_views: bool,
    no_shorts: bool,
    pub hover_previews: bool,
}

impl Before {
    fn of(s: &Settings) -> Self {
        Self {
            landing: s.landing.clone(),
            autoplay: s.autoplay,
            hide_home: s.hide_home,
            hide_related: s.hide_related,
            hide_explore: s.hide_explore,
            hide_views: s.hide_views,
            no_shorts: s.no_shorts,
            hover_previews: s.hover_previews,
        }
    }

    /// The same settings in calm mode.
    fn calm() -> Self {
        Self {
            landing: "subscriptions".into(),
            autoplay: false,
            hide_home: true,
            hide_related: true,
            hide_explore: true,
            hide_views: true,
            no_shorts: true,
            hover_previews: false,
        }
    }

    fn put(self, s: &mut Settings) {
        s.landing = self.landing;
        s.autoplay = self.autoplay;
        s.hide_home = self.hide_home;
        s.hide_related = self.hide_related;
        s.hide_explore = self.hide_explore;
        s.hide_views = self.hide_views;
        s.no_shorts = self.no_shorts;
        s.hover_previews = self.hover_previews;
    }
}

/// Turns calm mode on or off. Off brings back what was, except what was changed by hand since.
pub fn set(s: &mut Settings, on: bool) {
    if s.calm == on {
        return;
    }
    s.calm = on;
    let now = Before::of(s);
    if on {
        s.calm_before = now;
        Before::calm().put(s);
        return;
    }
    let (was, calm) = (std::mem::take(&mut s.calm_before), Before::calm());
    let flag = |now: bool, calm: bool, was: bool| if now == calm { was } else { now };
    Before {
        landing: if now.landing == calm.landing {
            was.landing
        } else {
            now.landing
        },
        autoplay: flag(now.autoplay, calm.autoplay, was.autoplay),
        hide_home: flag(now.hide_home, calm.hide_home, was.hide_home),
        hide_related: flag(now.hide_related, calm.hide_related, was.hide_related),
        hide_explore: flag(now.hide_explore, calm.hide_explore, was.hide_explore),
        hide_views: flag(now.hide_views, calm.hide_views, was.hide_views),
        no_shorts: flag(now.no_shorts, calm.no_shorts, was.no_shorts),
        hover_previews: flag(now.hover_previews, calm.hover_previews, was.hover_previews),
    }
    .put(s);
}

/// What is left of a wait, in whole seconds as a clock would show them.
pub fn seconds_left(passed: Duration) -> u64 {
    WAIT.saturating_sub(passed).as_secs_f64().ceil() as u64
}

impl App {
    /// Whether there is a Home page at the moment.
    pub fn home_open(&self) -> bool {
        !self.store.data.settings.hide_home
            || self.looking.is_some_and(|since| since.passed() < OPEN)
    }

    pub fn ask_look_around(&mut self) {
        self.ask.dialog = Some(Dialog::LookAround(Since::now()));
    }

    pub fn look_around(&mut self) {
        self.looking = Some(Since::now());
        self.acts.push(Act::Go(Route::Home));
    }

    /// Closes Home again when its time is over.
    pub fn mind_home(&mut self, ctx: &egui::Context) {
        let Some(since) = self.looking else { return };
        if let Some(left) = OPEN.checked_sub(since.passed()).filter(|d| !d.is_zero()) {
            ctx.request_repaint_after(left);
            return;
        }
        self.looking = None;
        self.close_home();
    }

    /// Takes a Home that is hidden out of every tab.
    pub fn close_home(&mut self) {
        if self.home_open() {
            return;
        }
        self.change_pages(|_, e| e.route != Some(Route::Home));
        if self.route() == Route::Home {
            self.acts.push(Act::Go(self.landing()));
            self.toast("Home is closed again");
        }
    }

    #[cfg(test)]
    pub fn looked_for(&mut self, seconds: f64) {
        self.looking = self.looking.map(|t| t.after_sleeping(seconds));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calm_mode_leaves_everything_as_it_found_it() {
        for (landing, flag) in [("home", false), ("later", true)] {
            let mut s = Settings {
                landing: landing.into(),
                autoplay: flag,
                hide_related: flag,
                hide_views: flag,
                no_shorts: flag,
                hover_previews: !flag,
                ..Default::default()
            };
            let was = s.clone();
            set(&mut s, true);
            assert!(s.hide_home && s.hide_related && s.no_shorts && !s.autoplay);
            assert!(!s.hover_previews && s.hide_explore && s.hide_views);
            // A second time must not take the calm settings for the ones from before.
            set(&mut s, true);
            set(&mut s, false);
            assert_eq!(s, was);
        }
    }

    #[test]
    fn what_was_changed_in_calm_mode_stays() {
        let mut s = Settings::default();
        set(&mut s, true);
        s.landing = "history".into();
        s.hide_views = false;
        set(&mut s, false);
        assert_eq!(s.landing, "history");
        assert!(!s.hide_views && !s.hide_home && s.autoplay);
    }

    #[test]
    fn the_wait_counts_down_to_nothing() {
        let left = |ms| seconds_left(Duration::from_millis(ms));
        assert_eq!([left(0), left(100), left(4100), left(5000)], [5, 5, 1, 0]);
    }
}
