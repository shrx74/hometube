//! Windows about playlists and notes.

use super::{buttons, decided, title, two, App, Then, WIDE};
use crate::api::Video;
use crate::motion;
use crate::notes::Draft;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Id, Key, Sense, Stroke, Ui, UiBuilder};
use egui_material_icons::icons::*;

impl App {
    pub(super) fn ask_save_to(&mut self, ui: &mut Ui, v: &Video) -> Then {
        let pal = self.pal;
        title(ui, "Save video to…", &pal);
        if tick_row(ui, "Watch later", self.store.is_later(&v.id), &pal) {
            self.store.toggle_later(v);
        }
        let lists: Vec<(String, String, bool)> = self
            .store
            .data
            .lists
            .iter()
            .map(|l| {
                (
                    l.id.clone(),
                    l.name.clone(),
                    self.store.is_in_list(&l.id, &v.id),
                )
            })
            .collect();
        egui::ScrollArea::vertical()
            .max_height(320.0)
            .show(ui, |ui| {
                for (id, name, on) in lists {
                    if tick_row(ui, &name, on, &pal) {
                        self.store.toggle_in_list(&id, v);
                    }
                }
            });
        ui.add_space(16.0);
        if self.ask.new_list {
            self.list_for(ui, v);
            return Then::Stay;
        }
        let (r, _) = ui.allocate_exact_size(vec2(WIDE, 36.0), Sense::hover());
        if pill(ui, r.min, Some(ICON_ADD), "New playlist", Tone::Soft, &pal).clicked() {
            self.ask.text.clear();
            self.ask.new_list = true;
        }
        let at = pos2(r.right() - pill_width(ui, false, "Done"), r.top());
        if pill(ui, at, None, "Done", Tone::Strong, &pal).clicked() {
            return Then::Close;
        }
        Then::Stay
    }

    /// The end of that window while a new playlist gets its name.
    fn list_for(&mut self, ui: &mut Ui, v: &Video) {
        let (named, enter) = self.name_field(ui, "Choose a name", true);
        let pressed = buttons(ui, 10.0, "Cancel", "Create", named, &self.pal);
        let Some(yes) = decided(pressed, enter, named) else {
            return;
        };
        if yes {
            let name = self.ask.text.trim().to_string();
            self.store.new_list(&name, Some(v));
            self.toast(&format!("Playlist \"{name}\" created"));
        }
        self.ask.text.clear();
        self.ask.new_list = false;
    }

    pub(super) fn ask_new_list(&mut self, ui: &mut Ui, v: Option<&Video>) -> Then {
        let Some(yes) = self.ask_name(ui, "New playlist", "Choose a name", "Create", true) else {
            return Then::Stay;
        };
        if yes {
            let name = self.ask.text.clone();
            self.store.new_list(&name, v);
            self.toast(&format!("Playlist \"{name}\" created"));
        }
        Then::Close
    }

    pub(super) fn ask_rename_list(&mut self, ui: &mut Ui, id: &str) -> Then {
        let Some(yes) = self.ask_name(ui, "Rename playlist", "Playlist name", "Save", false) else {
            return Then::Stay;
        };
        if yes {
            let name = self.ask.text.clone();
            self.store.rename_list(id, &name);
            self.toast(&format!("Renamed to \"{name}\""));
        }
        Then::Close
    }

    pub(super) fn ask_delete_list(&mut self, ui: &mut Ui, id: &str) -> Then {
        let pal = self.pal;
        title(ui, "Delete this playlist?", &pal);
        super::note(ui, "The videos themselves aren't affected.", &pal);
        let Some(yes) = two(ui, "Delete", true, &pal) else {
            return Then::Stay;
        };
        if yes {
            self.store.delete_list(id);
            self.acts.push(Act::Go(Route::Playlists));
        }
        Then::Close
    }

    pub(super) fn ask_note(&mut self, ui: &mut Ui, d: &Draft) -> Then {
        let pal = self.pal;
        let saved = self.store.is_later(&d.video.id);
        title(ui, note_title(d.id.is_some(), saved), &pal);
        let typing = self.note_words(ui);
        if d.at >= 0.0 {
            let (r, _) = ui.allocate_exact_size(vec2(WIDE, 42.0), Sense::hover());
            let at = r.min + vec2(0.0, 10.0);
            let timed = self.ask.note_timed;
            if crate::notes::time_chip(ui, "window", at, d.at, timed, &pal).clicked() {
                self.ask.note_timed = !timed;
            }
        }
        // On the time or a button, Enter is theirs.
        let enter = typing && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
        let at = if self.ask.note_timed { d.at } else { -1.0 };
        let ready = says_something(&self.ask.text, at);
        let Some(yes) = decided(two(ui, "Save", ready, &pal), enter, ready) else {
            return Then::Stay;
        };
        if yes {
            let words = std::mem::take(&mut self.ask.text);
            match &d.id {
                Some(id) => self.store.edit_note(id, at, &words),
                None => {
                    let new = self.store.add_note(&d.video, at, &words);
                    self.toast(if new {
                        "Saved to Watch later with your note"
                    } else {
                        "Note saved"
                    });
                }
            }
        }
        Then::Close
    }

    /// The field for the words of a note, with room for several lines.
    /// True while the keyboard is in it.
    fn note_words(&mut self, ui: &mut Ui) -> bool {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(WIDE, 104.0), Sense::hover());
        ui.painter().rect(
            r,
            round(8.0),
            pal.field,
            Stroke::new(1.0, pal.field_line),
            egui::StrokeKind::Inside,
        );
        let inner = r.shrink2(vec2(14.0, 10.0));
        let mut c = ui.new_child(UiBuilder::new().max_rect(inner).id_salt("note"));
        let edit = egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(&mut c, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.ask.text)
                        .char_limit(crate::store::NOTE_LETTERS)
                        .frame(egui::Frame::NONE)
                        .margin(egui::Margin::ZERO)
                        .font(regular(15.0))
                        // Enter saves, as in the other windows; Shift+Enter is a new line.
                        .return_key(egui::KeyboardShortcut::new(
                            egui::Modifiers::SHIFT,
                            Key::Enter,
                        ))
                        .hint_text(egui::RichText::new("What to remember").color(pal.sub))
                        .desired_rows(4)
                        .desired_width(inner.width()),
                )
            })
            .inner;
        name_field(&edit, "What to remember");
        if motion::appear(ui.ctx(), Id::unique("note-focus"), 0.01) < 1.0
            || !edit.has_focus() && ui.input(|i| i.pointer.any_released())
        {
            edit.request_focus();
        }
        edit.has_focus()
    }
}

/// A line with a box to tick. True when it was pressed.
fn tick_row(ui: &mut Ui, label: &str, on: bool, pal: &Pal) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(WIDE, 40.0), Sense::click());
    let resp = resp.tick(on, label);
    let t = motion::hover(ui, resp.id, resp.hovered());
    ui.painter().rect_filled(
        r.expand2(vec2(8.0, 0.0)),
        round(8.0),
        pal.fill_hover.gamma_multiply(t),
    );
    icon(
        ui.painter(),
        pos2(r.left() + 12.0, r.center().y),
        if on {
            ICON_CHECK_BOX
        } else {
            ICON_CHECK_BOX_OUTLINE_BLANK
        },
        24.0,
        pal.text,
    );
    text(
        ui.painter(),
        pos2(r.left() + 40.0, r.center().y - 10.0),
        label,
        spec(regular(14.0), pal.text, 270.0, 1, 20.0),
    );
    resp.clicked()
}

/// The first note on a video also saves the video, and the window says so.
fn note_title(exists: bool, saved: bool) -> &'static str {
    match (exists, saved) {
        (true, _) => "Edit note",
        (_, true) => "Add a note",
        _ => "Save with a note",
    }
}

/// A note needs words or a moment it belongs to; `at` is below zero without one.
fn says_something(words: &str, at: f64) -> bool {
    !words.trim().is_empty() || at >= 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_needs_words_or_a_moment() {
        assert!(!says_something(" \n", -1.0));
        assert!(says_something("", 0.0), "the very beginning is a moment");
        assert!(says_something("x", -1.0));
    }

    #[test]
    fn the_window_says_when_a_note_also_saves_the_video() {
        assert_eq!(note_title(false, false), "Save with a note");
        assert_eq!(note_title(false, true), "Add a note");
        // The video may have been taken off Watch later while the window was open.
        assert_eq!(note_title(true, false), "Edit note");
    }
}
