//! What the keys do.

use super::App;
use crate::keys;
use crate::settings_ui::SHORTCUTS;
use crate::widgets::*;
use eframe::egui::{self, vec2, Key, Ui};

#[derive(Clone, Copy)]
pub(super) enum Nudge {
    Points(f32),
    Screens(f32),
}

impl App {
    pub(super) fn keys(&mut self, ctx: &egui::Context) {
        self.zoom_keys(ctx);
        let (back, forward) = ctx.input(|i| {
            (
                i.pointer.button_pressed(egui::PointerButton::Extra1),
                i.pointer.button_pressed(egui::PointerButton::Extra2),
            )
        });
        // What is behind an open window waits until that is closed.
        let covered = self.ask.dialog.is_some() || self.saving.sheet.is_some();
        if back && !covered {
            self.step(ctx, true);
        }
        if forward && !covered {
            self.step(ctx, false);
        }
        let pressed: Vec<(Key, egui::Modifiers, bool)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        repeat,
                        ..
                    } => Some((*key, *modifiers, *repeat)),
                    _ => None,
                })
                .collect()
        });
        // Settings only listens for a new key while it shows the shortcuts.
        if self.route() != Route::Settings || self.prefs.tab != SHORTCUTS {
            self.prefs.recording = None;
        }
        if self.prefs.recording.is_some() {
            if let Some((key, m)) = recorded(&pressed) {
                self.record_key(key, m);
            }
            return;
        }
        let typing = ctx.text_edit_focused() || covered;
        for (key, m, again) in pressed {
            // One of these could be saved as a shortcut of its own up to 0.2.0.
            if only_goes_along(key) || crate::focus::takes(ctx, key, m) {
                continue;
            }
            if typing && !keys::while_typing(key, m) {
                continue;
            }
            let what = keys::meaning(&self.store.data.settings.keys, key, m);
            if covered && what != Some(keys::Do::Lock) {
                continue;
            }
            if let Some(n) = keys::tab_number(key, m) {
                self.tab_number(ctx, n);
                continue;
            }
            if what == Some(keys::Do::Pause) && self.playing.watch.is_some() {
                // A held key repeats, which would pause and play in turns.
                if key == Key::Space && !again {
                    self.hold_down();
                }
                if key == Key::Space || again {
                    continue;
                }
            }
            let done = what.is_some_and(|what| self.shortcut(ctx, what));
            if !done && !typing && !(m.ctrl || m.command || m.alt) {
                self.fixed_key(ctx, key, m);
            }
        }
        self.tend_hold(ctx, typing);
    }

    /// Settings asked for a new key and this is it.
    fn record_key(&mut self, key: Key, m: egui::Modifiers) {
        let Some((id, old)) = self.prefs.recording.take() else {
            return;
        };
        if key == Key::Escape {
            return;
        }
        let combo = keys::write(key, m);
        let name = keys::caps(&combo).join(" + ");
        if keys::fixed(key, m) {
            self.toast(&format!("{name} is already used by HomeTube itself"));
            return;
        }
        let own = &mut self.store.data.settings.keys;
        let before = keys::assign(own, id, old.as_deref(), &combo);
        self.store.touch();
        if let Some(what) = before {
            self.toast(&format!("{name} no longer does \"{what}\""));
        }
    }

    /// Carries out a shortcut. False if it means nothing here, so the key can do something else.
    fn shortcut(&mut self, ctx: &egui::Context, what: keys::Do) -> bool {
        use keys::Do;
        let playing = self.playing.watch.is_some();
        let on_page = matches!(self.route(), Route::Watch(_));
        let st = &self.store.data.settings;
        let (small, big) = (st.seek_small.max(1) as f64, st.seek_big.max(1) as f64);
        match what {
            Do::Search => self.search.focus = true,
            Do::Back => self.step(ctx, true),
            Do::Forward => self.step(ctx, false),
            Do::Refresh => self.refresh_page(ctx),
            Do::Stats => self.acts.push(Act::Go(Route::Stats)),
            Do::Lock => {
                if !self.store.has_password() {
                    return false;
                }
                self.lock.now = true;
            }
            Do::NewTab | Do::CloseTab | Do::ReopenTab | Do::NextTab | Do::PreviousTab
                if !self.store.data.settings.tabs =>
            {
                return false;
            }
            Do::NewTab => self.new_tab(ctx),
            Do::NewWindow => self.acts.push(Act::InWindow(None)),
            Do::CloseTab => self.close_tab(ctx, self.tabs.all[self.tabs.here].id),
            Do::ReopenTab => self.reopen_tab(ctx),
            Do::NextTab => self.step_tab(ctx, 1),
            Do::PreviousTab => self.step_tab(ctx, -1),
            _ if !playing => return false,
            Do::Pause => self.toggle_pause(),
            Do::BackSmall => self.seek_by(-small),
            Do::ForwardSmall => self.seek_by(small),
            Do::BackBig => self.seek_by(-big),
            Do::ForwardBig => self.seek_by(big),
            Do::Start => self.seek_to(0.0),
            Do::Live if on_page && self.playing.watch.as_ref().is_some_and(|w| w.video.live) => {
                self.jump_to_live()
            }
            Do::Louder | Do::Quieter if on_page => {
                let st = &self.store.data.settings;
                let by = st.volume_step.clamp(1, 50) as f32 / 100.0;
                let by = if what == Do::Louder { by } else { -by };
                let v = (st.volume + by).clamp(0.0, st.max_volume());
                self.set_volume(v, false);
                self.toast(&format!("Volume {:.0}%", v * 100.0));
            }
            Do::Mute => {
                let s = &self.store.data.settings;
                let (v, muted) = (s.volume, !s.muted);
                self.set_volume(v, muted);
            }
            Do::Subtitles => self.toggle_captions(ctx),
            Do::Transcript if on_page => self.toggle_transcript(ctx),
            Do::Nerds if on_page => {
                let on = &mut self.playing.screen.nerds;
                *on = !*on;
            }
            Do::Shot if on_page => self.take_video_screenshot(ctx),
            Do::Note => {
                if let Some(w) = &self.playing.watch {
                    let v = w.video.clone();
                    self.acts.push(Act::Note(v));
                }
            }
            Do::Full if on_page => self.toggle_fullscreen(ctx),
            Do::Theater if on_page => {
                let s = &mut self.store.data.settings;
                s.theater = !s.theater;
                self.store.touch();
            }
            Do::Mini if on_page => self.leave_watch(),
            Do::Mini => {
                if let Some(w) = &self.playing.watch {
                    self.acts.push(Act::Go(Route::Watch(w.video.id.clone())));
                }
            }
            Do::Next => self.play_next(),
            Do::Previous => self.play_previous(),
            Do::Faster => self.step_speed(1),
            Do::Slower => self.step_speed(-1),
            Do::FineSlower => self.nudge_speed(-0.05),
            Do::FineFaster => self.nudge_speed(0.05),
            Do::FrameBack | Do::FrameForward if on_page && self.status().paused => {
                if let Some(e) = &self.playing.engine {
                    e.frame_step(what == Do::FrameForward);
                }
            }
            _ => return false,
        }
        true
    }

    /// Keys that always mean the same: leaving things, scrolling, and jumping by tenths.
    fn fixed_key(&mut self, ctx: &egui::Context, key: Key, m: egui::Modifiers) {
        let playing = self.playing.watch.is_some();
        let on_page = matches!(self.route(), Route::Watch(_));
        match key {
            Key::Escape if self.playing.screen.menu.is_some() => self.playing.screen.menu = None,
            Key::Escape if self.playing.fullscreen || self.playing.popout.is_some() => {
                self.toggle_fullscreen(ctx)
            }
            Key::Escape => self.menu.drawer = false,
            Key::PageDown => self.moves.nudge = Some(Nudge::Screens(0.9)),
            Key::PageUp => self.moves.nudge = Some(Nudge::Screens(-0.9)),
            Key::End => self.moves.nudge = Some(Nudge::Screens(1e4)),
            Key::Home if !playing => self.moves.nudge = Some(Nudge::Screens(-1e4)),
            Key::Space if !playing => {
                self.moves.nudge = Some(Nudge::Screens(if m.shift { -0.9 } else { 0.9 }));
            }
            Key::ArrowDown | Key::ArrowUp if !on_page && self.route() != Route::Shorts => {
                let by = if key == Key::ArrowDown { 120.0 } else { -120.0 };
                self.moves.nudge = Some(Nudge::Points(by));
            }
            _ if playing && key as i32 >= Key::Num0 as i32 && key as i32 <= Key::Num9 as i32 => {
                let n = key as i32 - Key::Num0 as i32;
                self.seek_to_part(n as f64 / 10.0);
            }
            _ => {}
        }
    }

    /// Call inside the page's scroll area: carries out what the scrolling keys asked for.
    pub fn nudge_page(&mut self, ui: &Ui, height: f32) {
        self.note_scroll(self.tabs.now.key, ui.clip_rect().top() - ui.cursor().top());
        let by = match self.moves.nudge.take() {
            Some(Nudge::Points(n)) => n,
            Some(Nudge::Screens(n)) => n * height,
            None => return,
        };
        ui.scroll_with_delta_animation(
            vec2(0.0, -by),
            egui::style::ScrollAnimation::new(4000.0, egui::Rangef::new(0.12, 0.35)),
        );
    }
}

/// Ctrl, Shift and the like, which only mean something together with another key.
fn only_goes_along(k: Key) -> bool {
    matches!(
        k,
        Key::ShiftLeft
            | Key::ShiftRight
            | Key::ControlLeft
            | Key::ControlRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
    )
}

/// The key a new shortcut is made of. Those that go along with it are pressed first.
fn recorded(pressed: &[(Key, egui::Modifiers, bool)]) -> Option<(Key, egui::Modifiers)> {
    let (key, m, _) = pressed.iter().find(|(k, ..)| !only_goes_along(*k))?;
    Some((*key, *m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Key, Modifiers};

    #[test]
    fn a_shortcut_waits_for_the_key_that_goes_with_ctrl() {
        let ctrl = (Key::ControlLeft, Modifiers::CTRL, false);
        let shift = (Key::ShiftRight, Modifiers::SHIFT, false);
        assert_eq!(recorded(&[ctrl]), None);
        assert_eq!(recorded(&[ctrl, shift]), None);
        let g = (Key::G, Modifiers::CTRL, false);
        assert_eq!(recorded(&[g]), Some((Key::G, Modifiers::CTRL)));
        assert_eq!(recorded(&[ctrl, g]), Some((Key::G, Modifiers::CTRL)));
        let (key, m) = recorded(&[ctrl, g]).unwrap();
        assert_eq!(crate::keys::write(key, m), "Ctrl+G");
    }
}
