//! What changes at once when a setting or the profile does.

use super::App;
use crate::api::*;
use crate::motion;
use crate::net::Rule;
use crate::store::Settings;
use crate::theme::{self, *};
use crate::widgets::*;
use eframe::egui::{self, Align2, Color32, Rect, Ui, Vec2};
use egui_material_icons::icons::*;
use std::sync::atomic::Ordering;

impl App {
    /// Makes pages and the player follow changed settings live.
    pub fn settings_changed(&mut self, ctx: &egui::Context, before: &Settings) {
        let now = self.store.data.settings.clone();
        motion::set_still(now.less_motion);
        if now.download_dir != before.download_dir {
            self.img.set_download_root(self.download_root());
        }
        if now.fallback_servers != before.fallback_servers && self.opts.server.is_none() {
            self.api.set_servers(now.all_servers());
        }
        if now.proxy != before.proxy {
            if let Err(e) = self.api.set_proxy(&now.proxy) {
                self.toast(&e);
            }
        }
        let rule = Rule::of(&now);
        if rule != Rule::of(before) || Rule::agreed(&now) != Rule::agreed(before) {
            // Also for what is playing: its next piece already goes the new way.
            self.preview.set_rule(&rule);
            self.playing.ahead.clear();
            self.follow_rules();
        }
        if now.all_servers() != before.all_servers() {
            self.playing.ahead.clear();
        }
        if !now.hover_previews && before.hover_previews {
            self.preview.stop();
        }
        for e in self.players() {
            if now.volume_boost != before.volume_boost {
                e.set_volume_max(if now.volume_boost { 200 } else { 100 });
            }
            if now.normalize_audio != before.normalize_audio {
                e.set_normalize(now.normalize_audio);
            }
            if now.caption_size != before.caption_size
                || now.caption_bg != before.caption_bg
                || now.sub_style != before.sub_style
            {
                e.set_subtitle_style(now.caption_size, now.caption_bg, &now.sub_style);
            }
        }
        // A bigger letter or another layout means the lines are cut differently.
        let cut = |s: &Settings| {
            (
                s.sub_style.as_written,
                crate::subtitles::line_room(
                    s.caption_size,
                    s.sub_style.font == crate::substyle::MONOSPACE,
                    false,
                ),
            )
        };
        if cut(&now) != cut(before) {
            self.reshow_subtitles();
            for i in 0..self.tabs.all.len() {
                self.in_tab(ctx, i, |app| {
                    if app.tabs.behind {
                        app.reshow_subtitles();
                    }
                });
            }
        }
        if now.dearrow_server != before.dearrow_server || now.dearrow != before.dearrow {
            self.dearrow.clear();
        }
        if now.rss_feeds != before.rss_feeds {
            self.feed.videos = Load::Idle;
        }
        let shorts = now.no_shorts != before.no_shorts;
        if !shorts && now.home_history == before.home_history {
            return;
        }
        self.api.no_shorts.store(now.no_shorts, Ordering::Relaxed);
        if shorts {
            self.feed.videos = Load::Idle;
        }
        self.change_pages(|app, e| {
            if now.no_shorts && e.route == Some(Route::Shorts) {
                return false;
            }
            if now.no_shorts
                && matches!(e.route, Some(Route::Channel(_)))
                && e.tab == crate::pages::SHORTS_TAB
            {
                e.tab = 0;
            }
            if e.feed.is_some() {
                app.fill(e);
            }
            true
        });
    }

    /// The person's own circle: their picture, else their first letter.
    pub fn my_face(&self, ui: &Ui, at: egui::Pos2, size: f32) {
        let st = &self.store.data.settings;
        let r = Rect::from_center_size(at, Vec2::splat(size));
        if let Some(t) = &self.faces.own {
            picture(ui, r, t, round(size / 2.0));
            return;
        }
        let [a, b, c] = crate::profile::TINTS[st.tint % crate::profile::TINTS.len()];
        ui.painter()
            .circle_filled(at, size / 2.0, Color32::from_rgb(a, b, c));
        match st.name.trim().chars().next() {
            Some(l) => {
                ui.painter().text(
                    at,
                    Align2::CENTER_CENTER,
                    l.to_uppercase(),
                    medium(size * 0.5),
                    Color32::WHITE,
                );
            }
            None => icon(ui.painter(), at, ICON_PERSON, size * 0.62, Color32::WHITE),
        }
    }

    pub fn set_zoom(&mut self, ctx: &egui::Context, zoom: f32, save: bool) {
        let z = zoom.clamp(crate::store::ZOOM_MIN, crate::store::ZOOM_MAX);
        ctx.set_zoom_factor(z);
        if save {
            self.store.data.settings.zoom = z;
            self.store.touch();
        }
    }

    pub(super) fn zoom_keys(&mut self, ctx: &egui::Context) {
        use egui::gui_zoom::kb_shortcuts::{ZOOM_IN, ZOOM_IN_SECONDARY, ZOOM_OUT, ZOOM_RESET};
        let (reset, larger, smaller) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&ZOOM_RESET),
                i.consume_shortcut(&ZOOM_IN) || i.consume_shortcut(&ZOOM_IN_SECONDARY),
                i.consume_shortcut(&ZOOM_OUT),
            )
        });
        let cur = ctx.zoom_factor();
        let next = if reset {
            Some(1.0)
        } else if larger || smaller {
            Some(crate::store::zoom_step(cur, larger))
        } else {
            None
        };
        if let Some(z) = next {
            self.set_zoom(ctx, z, self.opts.zoom.is_none());
            self.toast(&format!("Zoom {:.0}%", z * 100.0));
        }
    }

    pub fn refresh_account_counts(&mut self) {
        self.faces.counts.clear();
        let ids: Vec<String> = self.store.accounts.iter().map(|a| a.id.clone()).collect();
        for id in ids {
            let counts = self.store.account_counts(&id);
            self.faces.counts.insert(id, counts);
        }
    }

    pub fn account_avatar(&mut self, ctx: &egui::Context, id: &str) -> Option<egui::TextureHandle> {
        if id == self.store.active_account_id {
            return self.faces.own.clone();
        }
        if let Some(cached) = self.faces.others.get(id) {
            return cached.clone();
        }
        let dir = self.store.account_dir_for(id);
        let tex = crate::profile::load(&dir)
            .map(|p| ctx.load_texture(format!("acct-face-{id}"), p, egui::TextureOptions::LINEAR));
        self.faces.others.insert(id.into(), tex.clone());
        tex
    }

    pub fn draw_account_face(
        &mut self,
        ui: &Ui,
        id: &str,
        name: &str,
        tint: usize,
        at: egui::Pos2,
        size: f32,
    ) {
        let r = Rect::from_center_size(at, Vec2::splat(size));
        if let Some(t) = self.account_avatar(ui.ctx(), id) {
            picture(ui, r, &t, round(size / 2.0));
            return;
        }
        let [a, b, c] = crate::profile::TINTS[tint % crate::profile::TINTS.len()];
        ui.painter()
            .circle_filled(at, size / 2.0, Color32::from_rgb(a, b, c));
        match name.trim().chars().next() {
            Some(l) => {
                ui.painter().text(
                    at,
                    Align2::CENTER_CENTER,
                    l.to_uppercase(),
                    medium(size * 0.5),
                    Color32::WHITE,
                );
            }
            None => icon(ui.painter(), at, ICON_PERSON, size * 0.62, Color32::WHITE),
        }
    }

    pub fn switch_account(&mut self, ctx: &egui::Context, id: &str) {
        self.keep_usage();
        self.keep_tabs(None, true);
        let before = self.store.data.settings.clone();
        if !self.store.switch_account(id) {
            return;
        }
        self.faces.others.remove(id);
        self.playing.ahead.clear();
        self.adopt_settings(ctx, &before);
        self.tabs_of_profile(ctx);
        let label = self
            .store
            .active_account()
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "Profile".into());
        self.toast(&format!("Switched to {label}"));
        self.look_at_library();
    }

    /// Makes everything follow the store after its whole content changed: another profile, or a
    /// restored backup.
    pub(super) fn adopt_settings(&mut self, ctx: &egui::Context, before: &Settings) {
        self.follow_server();
        let st = self.store.data.settings.clone();
        let active_dir = self.store.dir().to_path_buf();
        self.faces.own = crate::profile::load(&active_dir)
            .map(|p| ctx.load_texture("me", p, egui::TextureOptions::LINEAR));
        self.set_theme(ctx, st.resolved_theme_id(), st.accent, false);
        if self.opts.zoom.is_none() {
            ctx.set_zoom_factor(st.zoom_clamped());
        }
        self.prefs.proxy = st.proxy.clone();
        self.prefs.player = st.ext_player.clone();
        self.prefs.player_args = st.ext_player_args.clone();
        self.prefs.sponsor_server = st.sponsor_server.clone();
        self.prefs.dearrow_server = st.dearrow_server.clone();
        self.prefs.screenshot_dir = st.screenshot_dir.clone();
        self.settings_changed(ctx, before);
        self.feed.videos = Load::Idle;
        self.feed.refresh = None;
        self.feed.cached.clear();
        self.forget_bell();
        self.tabs.past.clear();
        self.tabs.future.clear();
        for t in &mut self.tabs.all {
            t.past.clear();
            t.future.clear();
        }
        self.tabs.closed.clear();
        self.dearrow.clear();
        self.refresh_account_counts();
        self.acts.push(Act::Reload);
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, theme_id: &str, accent: usize, save: bool) {
        let pal = Pal::for_theme(theme_id, accent);
        self.pal = pal;
        theme::apply(ctx, &self.pal);
        if save {
            self.store.data.settings.theme = theme_id.into();
            self.store.data.settings.dark = pal.dark;
            self.store.data.settings.accent = accent;
            self.store.touch();
        }
    }

    /// Light or dark by hand: the same family of theme, and no longer the computer's choice.
    pub fn set_dark(&mut self, ctx: &egui::Context, dark: bool) {
        let st = &mut self.store.data.settings;
        st.follow_system = false;
        let id = theme::counterpart(st.resolved_theme_id(), dark);
        let accent = st.accent;
        self.set_theme(ctx, id, accent, true);
    }
}
