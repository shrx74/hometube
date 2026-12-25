//! The window itself: full screen, the small player, media keys, and closing.

use super::App;
use crate::media::Cmd;
use crate::util::MayFail;
use crate::window::Geometry;
use eframe::egui::{self, vec2};

impl App {
    pub fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        if self.playing.popout.is_some() {
            // In the small window the full-screen button brings the big one back.
            self.toggle_popout(ctx);
            return;
        }
        self.playing.fullscreen = !self.playing.fullscreen;
        self.command(
            ctx,
            egui::ViewportCommand::Fullscreen(self.playing.fullscreen),
        );
    }

    /// Shrinks the window to just the video, kept above other windows, or brings it back.
    pub fn toggle_popout(&mut self, ctx: &egui::Context) {
        use egui::ViewportCommand as V;
        if let Some(size) = self.playing.popout.take() {
            self.command(ctx, V::WindowLevel(egui::WindowLevel::Normal));
            self.command(ctx, V::MinInnerSize(vec2(560.0, 420.0)));
            self.command(ctx, V::InnerSize(size));
            return;
        }
        if self.playing.fullscreen {
            self.playing.fullscreen = false;
            self.command(ctx, V::Fullscreen(false));
        }
        self.playing.screen.menu = None;
        let size = ctx
            .input(|i| i.viewport().inner_rect)
            .map(|r| r.size())
            .unwrap_or(vec2(1280.0, 800.0));
        self.playing.popout = Some(size);
        self.command(ctx, V::Maximized(false));
        self.command(ctx, V::MinInnerSize(vec2(256.0, 144.0)));
        self.command(ctx, V::InnerSize(vec2(480.0, 270.0)));
        self.command(ctx, V::WindowLevel(egui::WindowLevel::AlwaysOnTop));
    }

    /// Leaves everything saved and stopped, for the end or for the password page.
    pub fn close(&mut self, ctx: &egui::Context) {
        if self.playing.fullscreen || self.playing.popout.is_some() {
            self.toggle_fullscreen(ctx);
        }
        self.put_away();
    }

    /// So that the next window opens as this one was.
    pub fn keep_geometry(&self) {
        if let (Some(g), None) = (self.geometry, &self.opts.screenshot) {
            crate::window::save(&self.data_dir, g);
        }
    }

    pub(super) fn put_away(&mut self) {
        self.keep_usage();
        self.keep_tabs(None, true);
        self.store.save_if_needed(true);
        self.keep_geometry();
        self.discord.stop();
        self.preview.shutdown();
        self.drop_players();
        self.downloads.close();
        if self.store.has_password() {
            if !self.opts.read_only() {
                crate::vault::set_look(&self.data_dir, &self.look());
            }
            // Ours alone: the folder has this program's number in its name.
            std::fs::remove_dir_all(crate::vault::private_cache())
                .may_fail("there is often none, and what read from it was let go above");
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
            .playing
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
        for cmd in self.media.commands() {
            if self.playing.watch.is_none() {
                continue;
            }
            let s = self.status();
            match cmd {
                _ if turns(&cmd, !s.paused && !s.ended) => self.toggle_pause(),
                Cmd::Next => self.play_next(),
                Cmd::Previous => self.play_previous(),
                Cmd::SeekBy(by) => self.seek_by(by),
                Cmd::Jump(way) => {
                    let big = self.store.data.settings.seek_big.max(1) as f64;
                    self.seek_by(way * big);
                }
                Cmd::SetPos(to) => self.seek_to(to),
                Cmd::Raise => self.command(ctx, egui::ViewportCommand::Focus),
                _ => {}
            }
        }
        let s = self.status();
        let now = match &self.playing.watch {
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
        if self.playing.fullscreen || self.playing.popout.is_some() {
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
        self.geometry = Some(noted(self.geometry, size, maxed));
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
        let swipe_allowed = self.ask.dialog.is_none()
            && self.saving.sheet.is_none()
            && !self.menu.drawer
            && !self.playing.fullscreen
            && self.playing.popout.is_none()
            && self.playing.screen.drag.is_none()
            && !ptr.is_some_and(|p| self.moves.no_swipe_rects.iter().any(|r| r.contains(p)));
        if let Some(dir) = self.moves.swipe.frame(
            now,
            &mut raw.events,
            swipe_allowed,
            !self.tabs.past.is_empty(),
            !self.tabs.future.is_empty(),
        ) {
            self.moves.pending_swipe = Some(dir);
        }
        self.moves.scroller.pace = self.store.data.settings.scroll_pace();
        self.moves.scroller.frame(now, &mut raw.events);
    }
}

/// Whether a media key starts or stops the video, which is `going` or not.
fn turns(key: &Cmd, going: bool) -> bool {
    match key {
        Cmd::Toggle => true,
        Cmd::Play => !going,
        Cmd::Pause | Cmd::Stop => going,
        _ => false,
    }
}

/// The size to open with next time. A maximized window keeps the one it had before, to come
/// back to.
fn noted(before: Option<Geometry>, size: egui::Vec2, maximized: bool) -> Geometry {
    match before {
        Some(g) if maximized => Geometry {
            maximized: true,
            ..g
        },
        _ => Geometry {
            w: size.x,
            h: size.y,
            maximized,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_media_key_never_does_the_opposite() {
        // Headphones send "pause" when they are taken off, also when nothing plays.
        assert!(!turns(&Cmd::Pause, false) && !turns(&Cmd::Stop, false));
        assert!(!turns(&Cmd::Play, true));
        assert!(turns(&Cmd::Pause, true) && turns(&Cmd::Play, false));
        assert!(turns(&Cmd::Toggle, true) && turns(&Cmd::Toggle, false));
        assert!(!turns(&Cmd::Next, true));
    }

    #[test]
    fn a_maximized_window_remembers_the_size_from_before() {
        let small = noted(None, vec2(900.0, 600.0), false);
        let big = noted(Some(small), vec2(2560.0, 1440.0), true);
        assert_eq!((big.w, big.h, big.maximized), (900.0, 600.0, true));
        let back = noted(Some(big), vec2(900.0, 600.0), false);
        assert_eq!(back, small);
        // Maximized from the start, there is no other size to keep.
        assert_eq!(noted(None, vec2(2560.0, 1440.0), true).w, 2560.0);
    }
}
