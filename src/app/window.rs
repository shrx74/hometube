//! The window itself: full screen, the small player, media keys, and closing.

use super::App;
use eframe::egui::{self, vec2};

impl App {
    pub fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        if self.popout.is_some() {
            // In the small window the full-screen button brings the big one back.
            self.toggle_popout(ctx);
            return;
        }
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
    }

    /// Shrinks the window to just the video, kept above other windows, or brings it back.
    pub fn toggle_popout(&mut self, ctx: &egui::Context) {
        use egui::ViewportCommand as V;
        if let Some(size) = self.popout.take() {
            ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::Normal));
            ctx.send_viewport_cmd(V::MinInnerSize(vec2(560.0, 420.0)));
            ctx.send_viewport_cmd(V::InnerSize(size));
            return;
        }
        if self.fullscreen {
            self.fullscreen = false;
            ctx.send_viewport_cmd(V::Fullscreen(false));
        }
        self.screen.menu = None;
        let size = ctx
            .input(|i| i.viewport().inner_rect)
            .map(|r| r.size())
            .unwrap_or(vec2(1280.0, 800.0));
        self.popout = Some(size);
        ctx.send_viewport_cmd(V::Maximized(false));
        ctx.send_viewport_cmd(V::MinInnerSize(vec2(256.0, 144.0)));
        ctx.send_viewport_cmd(V::InnerSize(vec2(480.0, 270.0)));
        ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::AlwaysOnTop));
    }

    /// Leaves everything saved and stopped, for the end or for the password page.
    pub fn close(&mut self, ctx: &egui::Context) {
        if self.fullscreen || self.popout.is_some() {
            self.toggle_fullscreen(ctx);
        }
        self.put_away();
    }

    pub(super) fn put_away(&mut self) {
        self.keep_usage();
        self.keep_tabs(None, true);
        self.store.save_if_needed(true);
        if let (Some(g), None) = (self.geometry, &self.opts.screenshot) {
            crate::window::save(&self.data_dir, g);
        }
        self.discord.stop();
        self.preview.shutdown();
        self.drop_players();
        self.downloads.close();
        if self.store.has_password() {
            if !self.opts.read_only() {
                crate::vault::set_look(&self.data_dir, &self.look());
            }
            // Ours alone: the folder has this program's number in its name.
            let _ = std::fs::remove_dir_all(crate::vault::private_cache());
        }
    }

    /// What Discord friends see, if that was turned on.
    pub(super) fn tell_discord(&mut self) {
        let st = &self.store.data.settings;
        if !st.discord || self.opts.screenshot.is_some() {
            self.discord.stop();
            return;
        }
        let s = self.status();
        let playing = s.loaded && !s.paused && !s.ended;
        let now = self
            .watch
            .as_ref()
            .filter(|_| playing)
            .filter(|w| !w.video.title.is_empty())
            .map(|w| {
                let face = self.store.known_avatar(&w.video.author_id);
                crate::discord::Activity::about(&w.video, st, s.pos, s.dur, &face)
            });
        let app = crate::discord::app_id(&st.discord_app).to_string();
        self.discord.show(&app, now);
    }

    /// Carries out media-key presses and tells the desktop what is playing.
    pub(super) fn media_keys(&mut self, ctx: &egui::Context) {
        use crate::media::Cmd;
        for cmd in self.media.commands() {
            if self.watch.is_none() {
                continue;
            }
            let s = self.status();
            match cmd {
                Cmd::Toggle => self.toggle_pause(),
                Cmd::Play if s.paused || s.ended => self.toggle_pause(),
                Cmd::Pause | Cmd::Stop if !s.paused && !s.ended => self.toggle_pause(),
                Cmd::Next => self.play_next(),
                Cmd::Previous => self.play_previous(),
                Cmd::SeekBy(by) => self.seek_by(by),
                Cmd::Jump(way) => {
                    let big = self.store.data.settings.seek_big.max(1) as f64;
                    self.seek_by(way * big);
                }
                Cmd::SetPos(to) => self.seek_to(to),
                Cmd::Raise => ctx.send_viewport_cmd(egui::ViewportCommand::Focus),
                _ => {}
            }
        }
        let s = self.status();
        let now = match &self.watch {
            Some(w) => crate::media::NowPlaying {
                id: w.video.id.clone(),
                title: w.video.title.clone(),
                artist: w.video.author.clone(),
                length: if w.video.live {
                    0.0
                } else if s.dur > 0.0 {
                    s.dur
                } else {
                    w.video.length as f64
                },
                playing: Some(s.loaded && !s.paused && !s.ended),
            },
            None => crate::media::NowPlaying::default(),
        };
        let clock = self.clock();
        self.media.show(now, s.pos, clock);
    }

    /// Notes the window's size, skipping the full-screen and small on-top states.
    pub(super) fn note_geometry(&mut self, ctx: &egui::Context) {
        if self.fullscreen || self.popout.is_some() {
            return;
        }
        let (rect, maxed, full) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.inner_rect,
                v.maximized.unwrap_or(false),
                v.fullscreen.unwrap_or(false),
            )
        });
        let Some(r) = rect.filter(|_| !full) else {
            return;
        };
        let size = r.size() * ctx.zoom_factor();
        match &mut self.geometry {
            // A maximized window keeps the size it had before, to come back to.
            Some(g) if maxed => g.maximized = true,
            _ => {
                self.geometry = Some(crate::window::Geometry {
                    w: size.x,
                    h: size.y,
                    maximized: maxed,
                })
            }
        }
    }

    pub(super) fn smooth(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let now = raw
            .time
            .unwrap_or_else(|| self.started.elapsed().as_secs_f64());
        let ptr = raw
            .events
            .iter()
            .rev()
            .find_map(|e| match e {
                egui::Event::PointerMoved(p) => Some(*p),
                _ => None,
            })
            .or_else(|| ctx.pointer_hover_pos());
        let swipe_allowed = self.dialog.is_none()
            && self.sheet.is_none()
            && !self.drawer
            && !self.fullscreen
            && self.popout.is_none()
            && self.screen.drag.is_none()
            && !ptr.is_some_and(|p| self.no_swipe_rects.iter().any(|r| r.contains(p)));
        if let Some(dir) = self.swipe.frame(
            now,
            &mut raw.events,
            swipe_allowed,
            !self.past.is_empty(),
            !self.future.is_empty(),
        ) {
            self.pending_swipe = Some(dir);
        }
        self.scroller.pace = self.store.data.settings.scroll_pace();
        self.scroller.frame(now, &mut raw.events);
    }
}
