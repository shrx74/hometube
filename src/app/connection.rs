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
        self.helper.start(ctx);
        self.follow_server();
    }

    pub(super) fn follow_server(&mut self) {
        if self.store.data.settings.server != OLD_SERVER || !self.helper.on_new_port() {
            return;
        }
        self.store.data.settings.server = DEFAULT_SERVER.into();
        self.store.touch();
        if self.opts.server.is_none() {
            self.api.set_servers(self.store.data.settings.all_servers());
            self.address = self.api.base();
            self.checking = None;
            self.checked_at = -100.0;
        }
    }

    pub fn use_server(&mut self, address: &str) {
        self.store.data.settings.server = clean_address(address);
        self.store.touch();
        self.api.set_servers(self.store.data.settings.all_servers());
        self.address = self.api.base();
        // The page stays as it is while we ask; only the line under the address changes.
        self.conn = Conn::Down(String::new());
        self.misses = 0;
        self.checked_at = -100.0;
        self.checking = None;
        self.tried = Some(Tried {
            address: self.api.base(),
            since: Instant::now(),
            result: None,
        });
    }

    pub fn check_now(&mut self) {
        self.checked_at = -100.0;
    }

    pub(super) fn watch_server(&mut self, ctx: &egui::Context) {
        let now = self.clock();
        let job = self.helper.progress();
        if job.finished && job.job == Job::Stop {
            self.helper.settle();
            self.conn = Conn::Down(String::new());
            self.misses = 0;
            self.tried = None;
            self.toast("The server is stopped");
        }
        if let Some(r) = self.checking.as_ref().and_then(|c| c.take()) {
            self.checking = None;
            self.checked_at = now;
            let was_up = matches!(self.conn, Conn::Up(_));
            if let Some(t) = &mut self.tried {
                if t.result.is_none() || r.is_ok() {
                    t.result = Some((Instant::now(), r.clone()));
                    ctx.request_repaint_after(SEEN);
                }
            }
            match r {
                Ok(v) => {
                    self.misses = 0;
                    if matches!(self.conn, Conn::Down(_)) {
                        self.toast("Your video server is connected");
                    }
                    self.conn = Conn::Up(v);
                    if !was_up {
                        if job.job == Job::Start {
                            self.helper.settle();
                        }
                        self.img.forget_failures();
                        if self.now.feed.as_ref().is_some_and(|f| f.items.is_empty())
                            || matches!(self.now.channel, Load::Failed(_))
                            || matches!(self.now.playlist, Load::Failed(_))
                        {
                            self.acts.push(Act::Reload);
                        }
                        if matches!(self.sub_feed, Load::Failed(_)) {
                            self.sub_feed = Load::Idle;
                        }
                    }
                }
                // One missed answer from a busy server is no reason to change the page.
                Err(_) if was_up && self.misses < 2 => self.misses += 1,
                Err(e) => self.conn = Conn::Down(e),
            }
        }
        let every = match &self.conn {
            Conn::Up(_) if self.misses == 0 => 60.0,
            Conn::Up(_) => 2.0,
            _ if job.finished => 1.0,
            _ => 3.0,
        };
        if self.checking.is_none() {
            let left = self.checked_at + every - now;
            if left <= 0.0 {
                let api = self.api.clone();
                self.checking = Some(Fetch::run(ctx, move || api.check()));
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(left));
            }
        }
    }

    pub fn up(&self) -> bool {
        matches!(self.conn, Conn::Up(_))
    }

    /// A newer HomeTube, and new uploads from subscriptions.
    pub(super) fn watch_for_news(&mut self, ctx: &egui::Context) {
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
        self.watch_channels(ctx);
    }
}
