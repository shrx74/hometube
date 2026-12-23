//! Settings › Shortcuts.

use crate::app::{note, App};
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::Ui;
use egui_material_icons::icons::*;

impl App {
    pub(super) fn tab_shortcuts(&mut self, ui: &mut Ui, s: &mut Settings) {
        use crate::keys::{self, Do};
        let pal = self.pal;
        panel_card(ui, &pal, "Steps", "sc-steps", |ui| {
            let mut pick =
                |label: &str, about: &str, unit: &str, steps: &[u32], value: &mut u32| {
                    let at = steps.iter().rposition(|n| n <= value).unwrap_or(0);
                    let mut x = at as f32;
                    let last = (steps.len() - 1) as f32;
                    let shown = format!("{value}{unit}");
                    if slider_row(
                        ui, label, label, about, &mut x, 0.0, last, 1.0, &shown, &pal,
                    ) {
                        *value = steps[(x.round() as usize).min(steps.len() - 1)];
                    }
                };
            const JUMPS: [u32; 14] = [1, 2, 3, 5, 7, 10, 15, 20, 25, 30, 45, 60, 90, 120];
            pick(
                "Small jump",
                "How far the arrow keys go",
                " s",
                &JUMPS,
                &mut s.seek_small,
            );
            pick(
                "Big jump",
                "How far J, L and media keys go",
                " s",
                &JUMPS,
                &mut s.seek_big,
            );
            pick(
                "Volume steps",
                "",
                "%",
                &[1, 2, 5, 10, 15, 20, 25],
                &mut s.volume_step,
            );
        });
        ui.add_space(16.0);
        let mut touched = false;
        for (g, group) in keys::GROUPS.into_iter().enumerate() {
            panel_card(ui, &pal, group, group, |ui| {
                if g == 0 {
                    note(
                        ui,
                        "Click a key to change it. Right-click takes it away.",
                        &pal,
                    );
                    ui.add_space(6.0);
                }
                for d in keys::ALL.iter().filter(|d| d.group == group) {
                    let label = match d.does {
                        Do::BackSmall => format!("Back {} s", s.seek_small),
                        Do::ForwardSmall => format!("Forward {} s", s.seek_small),
                        Do::BackBig => format!("Back {} s", s.seek_big),
                        Do::ForwardBig => format!("Forward {} s", s.seek_big),
                        Do::Lock if !self.store.has_password() => {
                            "Lock HomeTube (needs a password)".into()
                        }
                        _ => d.label.to_string(),
                    };
                    // Both jumps may be the same length; the rows still need names of their own.
                    let press = ui
                        .push_id(d.id, |ui| {
                            let waiting = self
                                .prefs
                                .recording
                                .as_ref()
                                .filter(|(id, _)| *id == d.id)
                                .map(|(_, old)| old.as_deref());
                            let changed = s.keys.contains_key(d.id);
                            keys_row(ui, &label, &keys::of(&s.keys, d), waiting, changed, &pal)
                        })
                        .inner;
                    match press {
                        Some(KeyPress::Change(old)) => {
                            self.prefs.recording = Some((d.id, Some(old)))
                        }
                        Some(KeyPress::Add) => self.prefs.recording = Some((d.id, None)),
                        Some(KeyPress::Remove(k)) => keys::take_away(&mut s.keys, d.id, &k),
                        Some(KeyPress::Reset) => {
                            // Another thing may have been given these keys meanwhile.
                            s.keys.insert(d.id.into(), Vec::new());
                            for k in d.usual {
                                keys::assign(&mut s.keys, d.id, None, k);
                            }
                        }
                        None => continue,
                    }
                    touched = true;
                }
            });
            ui.add_space(16.0);
        }
        // A click anywhere else means "never mind".
        if !touched && ui.is_visible() && ui.input(|i| i.pointer.any_click()) {
            self.prefs.recording = None;
        }
        panel_card(ui, &pal, "Always the same", "sc-fixed", |ui| {
            shortcut_row(ui, "Close a menu, leave full screen", &[&["Esc"]], &pal);
            shortcut_row(ui, "Jump to 0% to 90%", &[&["0"], &["9"]], &pal);
            shortcut_row(ui, "Scroll the page", &[&["PageUp"], &["PageDown"]], &pal);
            shortcut_row(
                ui,
                "Interface size",
                &[&["Ctrl", "+"], &["Ctrl", "−"], &["Ctrl", "0"]],
                &pal,
            );
            if !s.keys.is_empty()
                && action_row(
                    ui,
                    "Usual shortcuts",
                    "Brings back every key you changed",
                    &[(Some(ICON_RESTART_ALT), "Reset all", Tone::Soft)],
                    &pal,
                )[0]
                .clicked()
            {
                s.keys.clear();
            }
        });
    }
}
