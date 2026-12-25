//! The windows that ask or tell something. What they have in common is here; each window is a
//! method in one of the files below.

mod bring;
mod folders;
mod library;
mod lists;
mod profiles;
mod time;

use super::{App, Dialog};
use crate::motion;
use crate::store::Data;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Id, Key, Sense, Stroke, Ui, UiBuilder};
use library::tell_notes;
use std::path::PathBuf;

const WIDE: f32 = 320.0;

/// What comes of a window after it was drawn.
enum Then {
    Stay,
    Close,
    /// Put this backup in the library's place. The words name the settings that don't change.
    Restore(Box<Data>, String),
    /// Save again: into this copy of the library, or with what is left of it.
    Mend(Option<PathBuf>),
}

impl App {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.ask.dialog.take() else {
            return;
        };
        let shown = egui::Modal::new(Id::unique("dialog"))
            .frame(menu_frame(&self.pal).inner_margin(24))
            .show(ctx, |ui| {
                ui.set_opacity(motion::appear(ui.ctx(), Id::unique("dialog-in"), 0.14));
                ui.set_width(WIDE);
                self.dialog(ui, &dialog)
            });
        let t = motion::appear(ctx, Id::unique("dialog-grow"), 0.16);
        motion::grow_in(ctx, &shown.response, shown.response.rect.center(), t);
        let left = shown.should_close();
        if left {
            self.ask.new_list = false;
        }
        let then = shown.inner;
        if matches!(then, Then::Stay) && !left && self.ask.dialog.is_none() {
            self.ask.dialog = Some(dialog);
        }
        // Not while the window is drawn: these change the colours and the tabs too.
        match then {
            Then::Restore(data, kept) => self.restore(ctx, *data, &kept),
            Then::Mend(copy) => self.mend(ctx, copy.as_deref()),
            Then::Stay | Then::Close => {}
        }
    }

    fn dialog(&mut self, ui: &mut Ui, dialog: &Dialog) -> Then {
        match dialog {
            Dialog::Password(what) => {
                if self.password_dialog(ui, *what) {
                    Then::Stay
                } else {
                    Then::Close
                }
            }
            Dialog::ClearStats => self.ask_clear_stats(ui),
            Dialog::Limit(shorts) => self.tell_limit(ui, *shorts),
            Dialog::LookAround(since) => self.ask_look(ui, since),
            Dialog::Break(watched, paused) => self.tell_break(ui, *watched, *paused),
            Dialog::SaveTo(v) => self.ask_save_to(ui, v),
            Dialog::Note(d) => self.ask_note(ui, d),
            Dialog::NewList(v) => self.ask_new_list(ui, v.as_ref()),
            Dialog::RenameList(id) => self.ask_rename_list(ui, id),
            Dialog::DeleteList(id) => self.ask_delete_list(ui, id),
            Dialog::ClearHistory => self.ask_clear_history(ui),
            Dialog::NewProfile => self.ask_new_group(ui),
            Dialog::RenameProfile(id) => self.ask_rename_group(ui, id),
            Dialog::DeleteGroup(id) => self.ask_delete_group(ui, id),
            Dialog::Closed(why, copy) => self.tell_closed(ui, why, copy.as_ref()),
            Dialog::Notes(notes) => tell_notes(ui, notes, &self.pal),
            Dialog::Restore(data, sifted) => self.ask_restore(ui, data, sifted),
            Dialog::Bring(freetube) => self.ask_bring(ui, freetube.as_deref()),
            Dialog::Brought(all) => self.ask_brought(ui, all),
            Dialog::NewAccount => self.ask_new_account(ui),
            Dialog::EditAccount(id) => self.ask_edit_account(ui, id),
            Dialog::DeleteFile(path, ask) => self.ask_delete_file(ui, path, ask),
            Dialog::NewFolder(at, what) => self.ask_new_folder(ui, at, what.as_ref()),
            Dialog::RenameFolder(at) => self.ask_rename_folder(ui, at),
            Dialog::DeleteFolder(at, ask) => self.ask_delete_folder(ui, at, ask),
            Dialog::Move(what) => self.ask_move(ui, what),
            Dialog::Extension(path) => self.tell_extension(ui, path),
            Dialog::DeleteAccount(id) => self.ask_delete_account(ui, id),
        }
    }

    /// The field for a name. Says whether there is one in it, and whether Enter was pressed. A
    /// `new` thing has the cursor in its field from the start.
    fn name_field(&mut self, ui: &mut Ui, hint: &str, new: bool) -> (bool, bool) {
        let r = text_field(ui, &mut self.ask.text, hint, WIDE, &self.pal);
        if new {
            crate::focus::begin_in(&r);
        }
        let named = !self.ask.text.trim().is_empty();
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        (named, enter)
    }

    /// A whole window that asks only for a name.
    fn ask_name(
        &mut self,
        ui: &mut Ui,
        heading: &str,
        hint: &str,
        ok: &str,
        new: bool,
    ) -> Option<bool> {
        title(ui, heading, &self.pal);
        let (named, enter) = self.name_field(ui, hint, new);
        decided(two(ui, ok, named, &self.pal), enter, named)
    }
}

fn title(ui: &mut Ui, s: &str, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(WIDE, 40.0), Sense::hover());
    text(
        ui.painter(),
        r.min,
        s,
        spec(medium(18.0), pal.text, WIDE, 1, 26.0),
    );
}

/// The colour of the button that goes ahead: red for what can't be undone.
fn tone_of(ok: &str, enabled: bool) -> Tone {
    let deletes = ok.starts_with("Delete") || ok.starts_with("Clear");
    match (enabled, deletes) {
        (true, true) => Tone::Danger,
        (true, false) => Tone::Strong,
        _ => Tone::Soft,
    }
}

/// Two buttons side by side, `gap` below what is above them. False for the left one.
fn buttons(ui: &mut Ui, gap: f32, no: &str, ok: &str, enabled: bool, pal: &Pal) -> Option<bool> {
    ui.add_space(gap);
    let (r, _) = ui.allocate_exact_size(vec2(WIDE, 36.0), Sense::hover());
    let w = pill_width(ui, false, ok);
    let c = pill_width(ui, false, no);
    let mut out = None;
    let at = pos2(r.right() - w - 8.0 - c, r.top());
    if pill(ui, at, None, no, Tone::Plain, pal).clicked() {
        out = Some(false);
    }
    let at = pos2(r.right() - w, r.top());
    let mut last = ui.new_child(UiBuilder::new().max_rect(r).id_salt("ok"));
    if !enabled {
        // Pale, and Tab passes it.
        last.disable();
    }
    if pill(&last, at, None, ok, tone_of(ok, enabled), pal).clicked() {
        out = Some(true);
    }
    out
}

fn either(ui: &mut Ui, no: &str, ok: &str, pal: &Pal) -> Option<bool> {
    buttons(ui, 16.0, no, ok, true, pal)
}

fn two(ui: &mut Ui, ok: &str, enabled: bool, pal: &Pal) -> Option<bool> {
    buttons(ui, 16.0, "Cancel", ok, enabled, pal)
}

/// One button on the right, below what is above it.
fn one(ui: &mut Ui, label: &str, pal: &Pal) -> bool {
    ui.add_space(16.0);
    let (r, _) = ui.allocate_exact_size(vec2(WIDE, 36.0), Sense::hover());
    let at = pos2(r.right() - pill_width(ui, false, label), r.top());
    pill(ui, at, None, label, Tone::Strong, pal).clicked()
}

/// What the buttons and Enter come to. Enter does nothing while something is missing.
fn decided(pressed: Option<bool>, enter: bool, ready: bool) -> Option<bool> {
    pressed.or((enter && ready).then_some(true))
}

pub fn note(ui: &mut Ui, s: &str, pal: &Pal) {
    note_of(ui, s, 6, pal);
}

fn note_of(ui: &mut Ui, s: &str, rows: usize, pal: &Pal) {
    let w = ui.available_width();
    let g = galley(
        ui.painter(),
        s,
        &spec(regular(14.0), pal.sub, w, rows, 20.0),
    );
    let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
    ui.painter().galley(r.min, g, pal.sub);
}

pub fn text_field(
    ui: &mut Ui,
    value: &mut String,
    hint: &str,
    width: f32,
    pal: &Pal,
) -> egui::Response {
    let (r, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
    let edge = ui.painter().add(egui::Shape::Noop);
    let inner = r.shrink2(vec2(14.0, 10.0));
    let mut c = ui.new_child(UiBuilder::new().max_rect(inner).id_salt(("field", hint)));
    let pressed = crate::rows::field_edge(&c, r);
    let resp = c.put(
        inner,
        egui::TextEdit::singleline(value)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(regular(15.0))
            .hint_text(egui::RichText::new(hint).color(pal.sub))
            .desired_width(inner.width())
            .align(Align2::LEFT_CENTER),
    );
    name_field(&resp, hint);
    if pressed {
        resp.request_focus();
    }
    // The edge lights up while it is typed in.
    let t = motion::hover(ui, resp.id, resp.has_focus());
    let line = Stroke::new(1.0 + 0.5 * t, mix(pal.field_line, pal.text, t));
    let kind = egui::StrokeKind::Inside;
    ui.painter().set(
        edge,
        egui::epaint::RectShape::new(r, round(8.0), pal.field, line, kind),
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_gone_for_good_has_a_red_button() {
        for ok in ["Delete", "Delete profile", "Clear history"] {
            assert!(matches!(tone_of(ok, true), Tone::Danger), "{ok}");
        }
        for ok in ["Save", "Replace", "Create & switch"] {
            assert!(matches!(tone_of(ok, true), Tone::Strong), "{ok}");
        }
        assert!(matches!(tone_of("Delete", false), Tone::Soft));
    }

    #[test]
    fn enter_goes_ahead_only_when_nothing_is_missing() {
        assert_eq!(decided(None, true, true), Some(true));
        assert_eq!(decided(None, true, false), None);
        assert_eq!(decided(None, false, true), None);
        assert_eq!(decided(Some(false), true, true), Some(false), "Cancel wins");
        assert_eq!(decided(Some(true), false, true), Some(true));
    }
}
