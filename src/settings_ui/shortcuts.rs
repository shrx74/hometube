//! Settings › Shortcuts.

use super::{amount_row, button_row, Amount};
use crate::app::{note, App};
use crate::keys::{self, Def, Do};
use crate::rows::*;
use crate::store::Settings;
use crate::widgets::*;
use eframe::egui::Ui;
use egui_material_icons::icons::*;

/// What a key does, with how far the jumps go.
fn label_of(d: &Def, s: &Settings, password: bool) -> String {
    match d.does {
        Do::BackSmall => format!("Back {} s", s.seek_small),
        Do::ForwardSmall => format!("Forward {} s", s.seek_small),
        Do::BackBig => format!("Back {} s", s.seek_big),
        Do::ForwardBig => format!("Forward {} s", s.seek_big),
        Do::Lock if !password => "Lock HomeTube (needs a password)".into(),
        _ => d.label.to_string(),
    }
}

/// Gives a thing its usual keys back, also those another thing was given meanwhile.
fn usual_again(own: &mut keys::Own, d: &Def) {
    own.insert(d.id.into(), Vec::new());
    for k in d.usual {
        keys::assign(own, d.id, None, k);
    }
}

impl App {
    pub(super) fn tab_shortcuts(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Steps", "sc-steps", |ui| {
            const JUMPS: [u32; 14] = [1, 2, 3, 5, 7, 10, 15, 20, 25, 30, 45, 60, 90, 120];
            amount_row(
                ui,
                &Amount {
                    id: "Small jump",
                    label: "Small jump",
                    about: "How far the arrow keys go",
                    steps: &JUMPS,
                    shown: format!("{} s", s.seek_small),
                },
                &mut s.seek_small,
                &pal,
            );
            amount_row(
                ui,
                &Amount {
                    id: "Big jump",
                    label: "Big jump",
                    about: "How far J, L and media keys go",
                    steps: &JUMPS,
                    shown: format!("{} s", s.seek_big),
                },
                &mut s.seek_big,
                &pal,
            );
            amount_row(
                ui,
                &Amount {
                    id: "Volume steps",
                    label: "Volume steps",
                    about: "",
                    steps: &[1, 2, 5, 10, 15, 20, 25],
                    shown: format!("{}%", s.volume_step),
                },
                &mut s.volume_step,
                &pal,
            );
        });
        ui.add_space(16.0);
        let mut touched = false;
        for (g, group) in keys::GROUPS.into_iter().enumerate() {
            panel_card(ui, &pal, group, group, |ui| {
                if g == 0 {
                    note(
                        ui,
                        "Click a key to change it. Right-click or Delete takes it away.",
                        &pal,
                    );
                    ui.add_space(6.0);
                }
                for d in keys::ALL.iter().filter(|d| d.group == group) {
                    let label = label_of(d, s, self.store.has_password());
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
                        Some(KeyPress::Reset) => usual_again(&mut s.keys, d),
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
                && button_row(
                    ui,
                    "Usual shortcuts",
                    "Brings back every key you changed",
                    (Some(ICON_RESTART_ALT), "Reset all", Tone::Soft),
                    &pal,
                )
            {
                s.keys.clear();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(does: Do) -> &'static Def {
        keys::ALL.iter().find(|d| d.does == does).unwrap()
    }

    #[test]
    fn keys_say_how_far_they_jump() {
        let s = Settings {
            seek_small: 7,
            seek_big: 45,
            ..Default::default()
        };
        assert_eq!(label_of(def(Do::BackSmall), &s, true), "Back 7 s");
        assert_eq!(label_of(def(Do::ForwardBig), &s, true), "Forward 45 s");
        let lock = def(Do::Lock);
        assert!(label_of(lock, &s, false).ends_with("(needs a password)"));
        assert_eq!(label_of(lock, &s, true), lock.label);
    }

    #[test]
    fn a_reset_takes_the_usual_keys_back() {
        let (a, b) = (def(Do::ForwardSmall), def(Do::BackSmall));
        let mut own = keys::Own::default();
        // The one was given the key of the other.
        keys::assign(&mut own, b.id, None, a.usual[0]);
        assert!(!keys::of(&own, a).contains(&a.usual[0].to_string()));
        usual_again(&mut own, a);
        assert_eq!(keys::of(&own, a), a.usual);
        assert_eq!(keys::of(&own, b), b.usual, "and nobody has it twice");
    }
}
