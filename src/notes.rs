//! Notes on saved videos, as shown under a video and on Watch later.

use crate::app::{cx, App};
use crate::motion;
use crate::store::Note;
use crate::theme::*;
use crate::util::clock;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, CursorIcon, Rect, Sense, Stroke, Ui};
use egui_material_icons::icons::*;

/// What was pressed on a note.
pub enum Pressed {
    Jump(f64),
    Edit(Note),
    Delete(String),
}

/// A note being written or changed.
pub struct Draft {
    pub video: crate::api::Video,
    /// The note's id, when it already exists.
    pub id: Option<String>,
    /// The moment it can belong to; below zero there is none to offer.
    pub at: f64,
}

const TIME_W: f32 = 64.0;
const BUTTONS_W: f32 = 64.0;

fn words(ui: &Ui, n: &Note, width: f32, rows: usize, pal: &Pal) -> std::sync::Arc<egui::Galley> {
    let left = if n.at >= 0.0 { TIME_W } else { 28.0 };
    let shown = if n.text.is_empty() { "Marked" } else { &n.text };
    let ink = if n.text.is_empty() { pal.sub } else { pal.text };
    galley(
        ui.painter(),
        shown,
        &spec(regular(13.5), ink, (width - left - BUTTONS_W).max(60.0), rows, 19.0),
    )
}

/// How tall `rows` will be.
pub fn height(ui: &Ui, notes: &[Note], width: f32, lines: usize, pal: &Pal) -> f32 {
    notes
        .iter()
        .map(|n| words(ui, n, width, lines, pal).size().y.max(20.0) + 10.0)
        .sum()
}

/// The notes one below the other, from `at` down.
pub fn rows(ui: &Ui, notes: &[Note], at: egui::Pos2, width: f32, lines: usize, pal: &Pal) -> Option<Pressed> {
    let mut out = None;
    let mut y = at.y;
    for n in notes {
        let g = words(ui, n, width, lines, pal);
        let h = g.size().y.max(20.0) + 10.0;
        let r = Rect::from_min_size(pos2(at.x, y), vec2(width, h));
        y += h;
        if !ui.is_rect_visible(r) {
            continue;
        }
        let id = ui.scope_id().with(("note", &n.id));
        let row = ui
            .interact(r, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let over = ui.rect_contains_pointer(r);
        let t = motion::hover(ui, id, over);
        ui.painter()
            .rect_filled(r, round(8.0), pal.fill_hover.gamma_multiply(t * 0.6));
        let left = if n.at >= 0.0 {
            let sg = galley(ui.painter(), &clock(n.at), &spec(medium(12.0), pal.link, TIME_W, 1, 20.0));
            ui.painter().galley(pos2(r.left() + 8.0, r.top() + 5.0), sg, pal.link);
            TIME_W
        } else {
            icon(
                ui.painter(),
                pos2(r.left() + 15.0, r.top() + 15.0),
                ICON_STICKY_NOTE_2.outlined(),
                16.0,
                pal.sub,
            );
            28.0
        };
        ui.painter().galley(pos2(r.left() + left, r.top() + 5.0), g, pal.text);
        if row.clicked() {
            out = Some(if n.at >= 0.0 {
                Pressed::Jump(n.at)
            } else {
                Pressed::Edit(n.clone())
            });
        }
        if t > 0.01 {
            for (i, (ic, tip)) in [(ICON_EDIT.outlined(), "Edit"), (ICON_DELETE.outlined(), "Delete")]
                .into_iter()
                .enumerate()
            {
                let c = pos2(r.right() - 44.0 + 28.0 * i as f32, r.top() + 15.0);
                let b = hit(ui, Rect::from_center_size(c, vec2(28.0, 28.0)), ("note-do", &n.id, i));
                let bt = motion::hover(ui, b.id, b.hovered());
                icon(ui.painter(), c, ic, 17.0, mix(pal.sub, pal.text, bt).gamma_multiply(t));
                if b.on_hover_text(tip).clicked() {
                    out = Some(if i == 0 {
                        Pressed::Edit(n.clone())
                    } else {
                        Pressed::Delete(n.id.clone())
                    });
                }
            }
        }
    }
    out
}

impl App {
    /// Opens the window to write a note; about this moment if the video is the one playing.
    pub fn write_note(&mut self, v: crate::api::Video) {
        let own = crate::downloads::online(&v);
        let s = self.status();
        let playing = self
            .watch
            .as_ref()
            .is_some_and(|w| s.loaded && crate::downloads::online(&w.video).id == own.id);
        let at = if playing && !own.live && s.pos >= 1.0 { s.pos } else { -1.0 };
        self.dialog_text.clear();
        self.note_timed = at >= 0.0;
        self.dialog = Some(crate::app::Dialog::Note(Box::new(Draft { video: own, id: None, at })));
    }

    pub fn note_pressed(&mut self, v: &crate::api::Video, p: Pressed) {
        match p {
            Pressed::Jump(t) => self.acts.push(Act::Play {
                video: v.clone(),
                queue: Vec::new(),
                title: String::new(),
                start: Some(t),
            }),
            Pressed::Edit(n) => {
                self.dialog_text = n.text.clone();
                self.note_timed = n.at >= 0.0;
                self.dialog = Some(crate::app::Dialog::Note(Box::new(Draft {
                    video: v.clone(),
                    id: Some(n.id),
                    at: n.at,
                })));
            }
            Pressed::Delete(id) => self.store.delete_note(&id),
        }
    }

    /// The notes of the video that is playing, under its description.
    pub fn notes_panel(&mut self, ui: &mut Ui) {
        let Some(w) = &self.watch else { return };
        let own = crate::downloads::online(&w.video);
        let shown = w.video.clone();
        let notes = self.store.notes_of(&own.id);
        if notes.is_empty() {
            return;
        }
        let pal = self.pal;
        let width = ui.available_width();
        let h = height(ui, &notes, width - 16.0, 8, &pal);
        let t = motion::appear(ui.ctx(), egui::Id::unique(("notes-in", &own.id)), 0.2);
        let (r, _) = ui.allocate_exact_size(vec2(width, 52.0 + h + 10.0), Sense::hover());
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt("notes"));
        c.set_opacity(t);
        c.painter().rect(
            r,
            round(12.0),
            pal.bg,
            Stroke::new(1.0, pal.line),
            egui::StrokeKind::Inside,
        );
        text(
            c.painter(),
            r.min + vec2(16.0, 14.0),
            "Your notes",
            spec(medium(16.0), pal.text, width - 160.0, 1, 24.0),
        );
        let label = "Add";
        let bw = pill_width(&c, true, label);
        if pill(&c, pos2(r.right() - bw - 8.0, r.top() + 8.0), Some(ICON_ADD), label, Tone::Plain, &pal)
            .clicked()
        {
            cx!(self).acts.push(Act::Note(own.clone()));
        }
        let pressed = rows(&c, &notes, r.min + vec2(8.0, 50.0), width - 16.0, 8, &pal);
        ui.add_space(24.0);
        if let Some(p) = pressed {
            self.note_pressed(&shown, p);
        }
    }
}
