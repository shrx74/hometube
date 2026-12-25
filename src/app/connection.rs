//! Is the server there? Looking for it, starting it, and moving to another one.

use super::App;
use super::{Conn, Tried, SEEN};
use crate::api::*;
use crate::server::Job;
use crate::widgets::*;
use eframe::egui::{self};
use std::time::{Duration, Instant};

impl App {
    /// Starts the person's own server, and follows it if that moved it to the newer port.
    pub fn start_server(&mut self, ctx: &egui::Context) {
        self.server.helper.start(ctx);
        self.follow_server();
    }

    pub(super) fn follow_server(&mut self) {
        if self.store.data.settings.server != OLD_SERVER || !self.server.helper.on_new_port() {
            return;
        }
        self.store.data.settings.server = DEFAULT_SERVER.into();
        self.store.touch();
        if self.opts.server.is_none() {
            self.api.set_servers(self.store.data.settings.all_servers());
            self.server.address = self.api.base();
            self.server.checking = None;
            self.server.checked_at = -100.0;
        }
    }

    pub fn use_server(&mut self, address: &str) {
        self.store.data.settings.server = clean_address(address);
        self.store.touch();
        self.api.set_servers(self.store.data.settings.all_servers());
        self.server.address = self.api.base();
        // The page stays as it is while we ask; only the line under the address changes.
        self.server.conn = Conn::Down(String::new());
        self.server.misses = 0;
        self.server.checked_at = -100.0;
        self.server.checking = None;
        self.server.tried = Some(Tried {
            address: self.api.base(),
            since: Instant::now(),
            result: None,
        });
    }

    /// Everything comes from somewhere else now: a server, or YouTube itself.
    pub(super) fn follow_source(&mut self) {
        let s = &self.store.data.settings;
        self.api.set_direct(s.direct(), &s.proxy);
        if s.direct() {
            self.downloads.prepare();
        }
        self.server.conn = Conn::Checking;
        self.server.checking = None;
        self.server.misses = 0;
        self.server.tried = None;
        self.check_now();
        self.playing.ahead.clear();
        self.img.forget_failures();
        self.feed.videos = Load::Idle;
        // Lists go on with what the last source said comes next, so they begin again.
        self.change_pages(|app, e| {
            e.channel = Load::Idle;
            e.playlist = Load::Idle;
            if e.feed.is_some() {
                app.fill(e);
            }
            true
        });
    }

    pub fn check_now(&mut self) {
        self.server.checked_at = -100.0;
    }

    pub(super) fn watch_server(&mut self, ctx: &egui::Context) {
        let now = self.clock();
        let job = self.server.helper.progress();
        if job.finished && job.job == Job::Stop {
            self.server.helper.settle();
            self.server.conn = Conn::Down(String::new());
            self.server.misses = 0;
            self.server.tried = None;
            self.toast("The server is stopped");
        }
        if let Some(r) = self.server.checking.as_ref().and_then(|c| c.take()) {
            self.server.checking = None;
            self.server.checked_at = now;
            let was_up = matches!(self.server.conn, Conn::Up(_));
            if let Some(t) = &mut self.server.tried {
                if t.result.is_none() || r.is_ok() {
                    t.result = Some((Instant::now(), r.clone()));
                    ctx.request_repaint_after(SEEN);
                }
            }
            match r {
                Ok(v) => {
                    self.server.misses = 0;
                    if matches!(self.server.conn, Conn::Down(_)) {
                        self.toast("Your video server is connected");
                    }
                    self.server.conn = Conn::Up(v);
                    if !was_up {
                        if job.job == Job::Start {
                            self.server.helper.settle();
                        }
                        self.img.forget_failures();
                        if self
                            .tabs
                            .now
                            .feed
                            .as_ref()
                            .is_some_and(|f| f.items.is_empty())
                            || matches!(self.tabs.now.channel, Load::Failed(_))
                            || matches!(self.tabs.now.playlist, Load::Failed(_))
                        {
                            self.acts.push(Act::Reload);
                        }
                        if matches!(self.feed.videos, Load::Failed(_)) {
                            self.feed.videos = Load::Idle;
                        }
                    }
                }
                // One missed answer from a busy server is no reason to change the page.
                Err(_) if was_up && self.server.misses < 2 => self.server.misses += 1,
                Err(e) => self.server.conn = Conn::Down(e),
            }
        }
        if self.api.is_direct() {
            // There is nothing to wait for. What can't be reached says so where it is missing.
            self.server.conn = Conn::Up(String::new());
            return;
        }
        let every = pause(self.up(), self.server.misses, job.finished);
        if self.server.checking.is_none() {
            let left = self.server.checked_at + every - now;
            if left <= 0.0 {
                let api = self.api.clone();
                self.server.checking = Some(Fetch::run(ctx, move || api.check()));
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(left));
            }
        }
    }

    pub fn up(&self) -> bool {
        matches!(self.server.conn, Conn::Up(_))
    }

    /// A newer HomeTube.
    pub(super) fn watch_for_news(&mut self) {
        if let Some(res) = self.update_job.as_ref().and_then(|j| j.take()) {
            self.update_job = None;
            if let Ok(Some(v)) = res {
                self.new_version = Some(v.clone());
                if self.store.data.settings.update_seen != v {
                    self.store.data.settings.update_seen = v.clone();
                    self.store.touch();
                    self.toast(&format!(
                        "HomeTube {v} is out. Get it from Settings › General."
                    ));
                }
            }
        }
    }
}

/// Seconds between two looks at the server. `started` is when starting it has just ended.
fn pause(up: bool, misses: u32, started: bool) -> f64 {
    match (up, misses) {
        (true, 0) => 60.0,
        // It didn't answer once: soon it is known whether it is gone.
        (true, _) => 2.0,
        _ if started => 1.0,
        _ => 3.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_in_doubt_is_looked_at_more_often() {
        assert_eq!(pause(true, 0, false), 60.0);
        assert!(pause(true, 1, false) < 5.0);
        assert!(pause(false, 0, false) < 5.0);
        assert!(pause(false, 0, true) < pause(false, 0, false));
    }
}
