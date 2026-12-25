//! Notes on saved videos, as shown under a video and on Watch later.

use crate::app::App;
use crate::motion;
use crate::store::Note;
use crate::theme::*;
use crate::util::clock;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Rect, Sense, Stroke, Ui};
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

/// Where the video on screen is, for notes about this moment: its id and the time.
fn now_playing(ctx: &egui::Context) -> Option<(String, f64)> {
    ctx.data(|d| d.get_temp(egui::Id::unique("now-playing")))
        .flatten()
}

/// The time a note about this video could get right now.
fn moment(ctx: &egui::Context, video: &str) -> Option<f64> {
    now_playing(ctx)
        .filter(|(id, _)| id == video)
        .map(|(_, at)| at)
}

/// Says whether a note belongs to a moment or to the whole video; a press changes it.
pub fn time_chip(
    ui: &Ui,
    salt: &str,
    at: egui::Pos2,
    time: f64,
    timed: bool,
    pal: &Pal,
) -> egui::Response {
    let (ic, label) = if timed {
        (ICON_SCHEDULE.outlined(), clock(time))
    } else {
        (ICON_MOVIE.outlined(), "Whole video".to_string())
    };
    let ink = if timed { pal.link } else { pal.sub };
    let g = galley(
        ui.painter(),
        &label,
        &spec(medium(13.0), ink, 120.0, 1, 18.0),
    );
    let r = Rect::from_min_size(at, vec2(32.0 + g.size().x + 12.0, 30.0));
    let b = hit(ui, r, ("time-chip", salt)).tick(timed, &label);
    let t = motion::hover(ui, b.id, b.hovered());
    let back = if timed {
        pal.link.gamma_multiply(0.16 + 0.08 * t)
    } else {
        mix(pal.fill, pal.fill_hover, t)
    };
    ui.painter().rect_filled(r, round(15.0), back);
    icon(
        ui.painter(),
        pos2(r.left() + 17.0, r.center().y),
        ic,
        17.0,
        ink,
    );
    ui.painter().galley(
        pos2(r.left() + 30.0, r.center().y - g.size().y / 2.0),
        g,
        ink,
    );
    b.on_hover_text(if timed {
        "Saved with this time. Click to make it about the whole video."
    } else {
        "About the whole video. Click to save the current time with it."
    })
}

#[derive(Clone)]
struct Typing {
    text: String,
    timed: bool,
    /// The time from when typing began; until then it runs along with the video.
    held: Option<f64>,
}

impl Typing {
    /// Follows the text and the video, and answers with the time to show.
    fn time(&mut self, now: f64) -> f64 {
        if self.text.is_empty() {
            self.held = None;
            now
        } else {
            *self.held.get_or_insert(now)
        }
    }

    /// The note, ready to be saved; what is typed next is another one.
    fn take(&mut self, now: Option<f64>) -> Option<(f64, String)> {
        let at = now
            .filter(|_| self.timed)
            .map(|n| self.time(n))
            .unwrap_or(-1.0);
        if self.text.trim().is_empty() && at < 0.0 {
            return None;
        }
        self.held = None;
        Some((at, std::mem::take(&mut self.text)))
    }
}

/// What was half typed under a video is for the profile it was typed in.
pub fn forget_typing(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove_by_type::<Typing>());
}

/// How tall the line to write a note in is.
pub const LINE: f32 = 40.0;

/// A line to write notes in, one after the other. Answers with a finished one: its time, below
/// zero if it is about the whole video, and its words.
pub fn compose(
    ui: &mut Ui,
    video: &str,
    salt: &str,
    at: egui::Pos2,
    width: f32,
    pal: &Pal,
) -> Option<(f64, String)> {
    let id = egui::Id::unique(("note-line", salt, video));
    let ctx = ui.ctx().clone();
    let new = Typing {
        text: String::new(),
        timed: true,
        held: None,
    };
    let mut s: Typing = ctx.data(|d| d.get_temp(id)).unwrap_or(new);
    let now = moment(&ctx, video);
    let r = Rect::from_min_size(at, vec2(width, LINE));
    let slot = ui.painter().add(egui::Shape::Noop);
    let mut left = r.left() + 16.0;
    if let Some(now) = now {
        let time = s.time(now);
        let chip = time_chip(ui, salt, r.min + vec2(5.0, 5.0), time, s.timed, pal);
        if chip.clicked() {
            s.timed = !s.timed;
            // Switched on again, it means this moment.
            s.held = None;
        }
        left = chip.rect.right() + 10.0;
    }
    let inner = Rect::from_min_max(
        pos2(left, r.top() + 8.0),
        pos2(r.right() - 42.0, r.bottom() - 8.0),
    );
    let edge = crate::rows::field_edge(ui, Rect::from_min_max(pos2(left, r.top()), inner.max));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt(id));
    let hint = if now.is_some() && s.timed {
        "Note this moment"
    } else {
        "Add a note"
    };
    let edit = c.put(
        inner,
        egui::TextEdit::singleline(&mut s.text)
            .char_limit(crate::store::NOTE_LETTERS)
            .id(id.with("text"))
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(regular(14.0))
            .hint_text(egui::RichText::new(hint).color(pal.sub))
            .desired_width(inner.width())
            .align(egui::Align2::LEFT_CENTER),
    );
    name_field(&edit, hint);
    if edge {
        edit.request_focus();
    }
    let ready = !s.text.trim().is_empty() || (now.is_some() && s.timed);
    let spot = pos2(r.right() - 20.0, r.center().y);
    let b = hit(
        ui,
        Rect::from_center_size(spot, vec2(32.0, 32.0)),
        ("note-save", salt),
    )
    .button("Save the note");
    let t = motion::hover(ui, b.id, b.hovered() && ready);
    let on = motion::hover(ui, b.id.with("ready"), !s.text.trim().is_empty());
    ui.painter().circle_filled(
        spot,
        15.0,
        mix(mix(pal.fill, pal.strong, on), pal.text, t * 0.15),
    );
    let ink = if ready {
        mix(pal.text, pal.on_strong, on)
    } else {
        pal.sub
    };
    icon(ui.painter(), spot, ICON_ARROW_UPWARD, 18.0, ink);
    let b = b.on_hover_text("Save the note");
    let f = motion::hover(ui, edit.id, edit.has_focus());
    let edge = Stroke::new(1.0 + 0.5 * f, mix(pal.field_line, pal.text, f));
    ui.painter().set(
        slot,
        egui::Shape::Rect(egui::epaint::RectShape::new(
            r,
            round(LINE / 2.0),
            pal.field,
            edge,
            egui::StrokeKind::Inside,
        )),
    );
    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let done = (b.clicked() || enter).then(|| s.take(now)).flatten();
    if enter || done.is_some() {
        // The next one can follow at once.
        edit.request_focus();
    }
    ctx.data_mut(|d| d.insert_temp(id, s));
    done
}

const BUTTONS_W: f32 = 64.0;

/// Where the words start: in one line below each other, also with times beside only some.
fn indent(ui: &Ui, notes: &[Note]) -> f32 {
    let widest = notes
        .iter()
        .filter(|n| n.at >= 0.0)
        .map(|n| stamp(ui, n.at, Color32::WHITE).size().x)
        .fold(0.0, f32::max);
    if widest > 0.0 {
        4.0 + 14.0 + widest + 12.0
    } else {
        28.0
    }
}

fn stamp(ui: &Ui, at: f64, ink: Color32) -> std::sync::Arc<egui::Galley> {
    galley(
        ui.painter(),
        &clock(at),
        &spec(medium(12.0), ink, 90.0, 1, 20.0),
    )
}

/// What the notes say, in one line.
fn gist(notes: &[Note]) -> String {
    let each =
        notes.iter().map(
            |n| match n.text.split_whitespace().collect::<Vec<_>>().join(" ") {
                t if t.is_empty() => clock(n.at),
                t => t,
            },
        );
    each.collect::<Vec<_>>().join(" \u{b7} ")
}

/// How tall the line is that stands for folded notes.
pub const FOLD: f32 = 28.0;

/// One line for several notes: how many, and what they say while they are folded. True when it
/// was pressed, to unfold or fold them.
pub fn fold_line(
    ui: &Ui,
    video: &str,
    notes: &[Note],
    at: egui::Pos2,
    width: f32,
    open: bool,
    pal: &Pal,
) -> bool {
    let label = crate::util::count(notes.len(), "note");
    let g = galley(
        ui.painter(),
        &label,
        &spec(medium(12.5), pal.text, 120.0, 1, 18.0),
    );
    let pill = Rect::from_min_size(at, vec2(30.0 + g.size().x + 26.0, FOLD));
    let words_w = (width - pill.width() - 12.0).max(0.0);
    let t = motion::glide(
        ui.ctx(),
        ui.scope_id().with(("fold", video)),
        if open { 1.0 } else { 0.0 },
    );
    let words = galley(
        ui.painter(),
        &gist(notes),
        &spec(regular(13.5), pal.sub, words_w, 1, 19.0),
    );
    let mut line = pill;
    if !open {
        line.set_right(pill.right() + 12.0 + words.size().x);
    }
    let b = hit(ui, line, ("notes-fold", video)).tick(open, "Show the notes");
    let over = motion::hover(ui, b.id, b.hovered());
    ui.painter().rect_filled(
        pill,
        round(FOLD / 2.0),
        mix(pal.fill, pal.fill_hover, 0.5 + 0.5 * over),
    );
    let mid = pill.center().y;
    icon(
        ui.painter(),
        pos2(pill.left() + 17.0, mid),
        ICON_STICKY_NOTE_2.outlined(),
        16.0,
        pal.sub,
    );
    ui.painter().galley(
        pos2(pill.left() + 30.0, mid - g.size().y / 2.0),
        g,
        pal.text,
    );
    let arrow = if open {
        ICON_KEYBOARD_ARROW_UP
    } else {
        ICON_KEYBOARD_ARROW_DOWN
    };
    icon(
        ui.painter(),
        pos2(pill.right() - 14.0, mid),
        arrow,
        18.0,
        pal.sub,
    );
    if t < 1.0 {
        let ink = mix(pal.sub, pal.text, over * 0.6).gamma_multiply(1.0 - t);
        let at = pos2(pill.right() + 12.0, mid - words.size().y / 2.0);
        ui.painter().galley_with_override_text_color(at, words, ink);
    }
    b.on_hover_text(if open {
        "Hide the notes"
    } else {
        "Show all notes"
    })
    .clicked()
}

fn words(
    ui: &Ui,
    n: &Note,
    left: f32,
    width: f32,
    rows: usize,
    pal: &Pal,
) -> std::sync::Arc<egui::Galley> {
    let shown = if n.text.is_empty() { "Marked" } else { &n.text };
    let ink = if n.text.is_empty() { pal.sub } else { pal.text };
    galley(
        ui.painter(),
        shown,
        &spec(
            regular(13.5),
            ink,
            (width - left - BUTTONS_W).max(60.0),
            rows,
            19.0,
        ),
    )
}

/// How tall `rows` will be.
pub fn height(ui: &Ui, notes: &[Note], width: f32, lines: usize, pal: &Pal) -> f32 {
    let left = indent(ui, notes);
    notes
        .iter()
        .map(|n| words(ui, n, left, width, lines, pal).size().y.max(20.0) + 10.0)
        .sum()
}

/// The notes one below the other, from `at` down.
pub fn rows(
    ui: &Ui,
    notes: &[Note],
    at: egui::Pos2,
    width: f32,
    lines: usize,
    pal: &Pal,
) -> Option<Pressed> {
    let mut out = None;
    let mut y = at.y;
    let left = indent(ui, notes);
    for n in notes {
        let g = words(ui, n, left, width, lines, pal);
        let h = g.size().y.max(20.0) + 10.0;
        let r = Rect::from_min_size(pos2(at.x, y), vec2(width, h));
        y += h;
        if !ui.is_rect_visible(r) {
            continue;
        }
        let id = ui.scope_id().with(("note", &n.id));
        let row = ui
            .interact(r, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .button(&n.text);
        let over = ui.rect_contains_pointer(r) || crate::focus::inside(ui, r);
        let t = motion::hover(ui, id, over);
        ui.painter()
            .rect_filled(r, round(8.0), pal.fill_hover.gamma_multiply(t * 0.6));
        if n.at >= 0.0 {
            let sg = stamp(ui, n.at, pal.link);
            let chip = Rect::from_min_size(r.min + vec2(4.0, 5.0), vec2(sg.size().x + 14.0, 20.0));
            ui.painter()
                .rect_filled(chip, round(10.0), pal.link.gamma_multiply(0.16));
            ui.painter()
                .galley(pos2(chip.left() + 7.0, r.top() + 5.0), sg, pal.link);
        } else {
            icon(
                ui.painter(),
                pos2(r.left() + 12.0, r.top() + 15.0),
                ICON_STICKY_NOTE_2.outlined(),
                16.0,
                pal.sub,
            );
        }
        ui.painter()
            .galley(pos2(r.left() + left, r.top() + 5.0), g, pal.text);
        if row.clicked() {
            out = Some(if n.at >= 0.0 {
                Pressed::Jump(n.at)
            } else {
                Pressed::Edit(n.clone())
            });
        }
        if t > 0.01 {
            for (i, (ic, tip)) in [
                (ICON_EDIT.outlined(), "Edit"),
                (ICON_DELETE.outlined(), "Delete"),
            ]
            .into_iter()
            .enumerate()
            {
                let c = pos2(r.right() - 44.0 + 28.0 * i as f32, r.top() + 15.0);
                let b = hit(
                    ui,
                    Rect::from_center_size(c, vec2(28.0, 28.0)),
                    ("note-do", &n.id, i),
                )
                .button(tip);
                let bt = motion::hover(ui, b.id, b.hovered());
                icon(
                    ui.painter(),
                    c,
                    ic,
                    17.0,
                    mix(pal.sub, pal.text, bt).gamma_multiply(t),
                );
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
    /// Tells the places where notes are written which moment it is.
    pub fn tell_moment(&self, ctx: &egui::Context) {
        let s = self.status();
        let now = self
            .playing
            .watch
            .as_ref()
            .filter(|w| s.loaded && !w.video.live)
            .map(|w| (crate::downloads::online(&w.video).id, s.pos.max(0.0)));
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("now-playing"), now));
    }

    /// Opens the window to write a note; about this moment if the video is the one playing.
    pub fn write_note(&mut self, v: crate::api::Video) {
        let own = crate::downloads::online(&v);
        let at = self.moment_of(&own.id);
        self.ask.text.clear();
        self.ask.note_timed = at >= 0.0;
        self.ask.dialog = Some(crate::app::Dialog::Note(Box::new(Draft {
            video: own,
            id: None,
            at,
        })));
    }

    fn moment_of(&self, video: &str) -> f64 {
        let s = self.status();
        let here = self
            .playing
            .watch
            .as_ref()
            .is_some_and(|w| !w.video.live && crate::downloads::online(&w.video).id == video);
        if here && s.loaded {
            s.pos.max(0.0)
        } else {
            -1.0
        }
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
                self.ask.text = n.text.clone();
                self.ask.note_timed = n.at >= 0.0;
                self.ask.dialog = Some(crate::app::Dialog::Note(Box::new(Draft {
                    video: v.clone(),
                    id: Some(n.id),
                    // One without a time can still get this moment.
                    at: if n.at >= 0.0 {
                        n.at
                    } else {
                        self.moment_of(&crate::downloads::online(v).id)
                    },
                })));
            }
            Pressed::Delete(id) => self.store.delete_note(&id),
        }
    }

    /// The notes of the video that is playing, under its description. Saved to Watch later, it
    /// has a place for them even before the first one.
    pub fn notes_panel(&mut self, ui: &mut Ui) {
        let Some(w) = &self.playing.watch else { return };
        if self.store.data.settings.hide_notes {
            return;
        }
        let own = crate::downloads::online(&w.video);
        let shown = w.video.clone();
        let notes = self.store.notes_of(&own.id);
        if notes.is_empty() && !self.store.is_later(&own.id) {
            return;
        }
        let pal = self.pal;
        let width = ui.available_width();
        let h = height(ui, &notes, width - 16.0, 8, &pal);
        let t = motion::appear(ui.ctx(), egui::Id::unique(("notes-in", &own.id)), 0.2);
        let (r, _) =
            ui.allocate_exact_size(vec2(width, 48.0 + LINE + 8.0 + h + 8.0), Sense::hover());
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
        let line = pos2(r.left() + 12.0, r.top() + 46.0);
        let written = compose(&mut c, &own.id, "page", line, width - 24.0, &pal);
        let first = pos2(r.left() + 8.0, line.y + LINE + 8.0);
        let pressed = rows(&c, &notes, first, width - 16.0, 8, &pal);
        if let Some((at, words)) = written {
            self.store.add_note(&own, at, &words);
        }
        ui.add_space(24.0);
        if let Some(p) = pressed {
            self.note_pressed(&shown, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_notes_say_what_is_in_them() {
        let n = |at, text: &str| Note {
            at,
            text: text.into(),
            ..Default::default()
        };
        let all = [n(-1.0, "good\nvideo"), n(30.0, "wow"), n(75.0, "")];
        assert_eq!(gist(&all), "good video \u{b7} wow \u{b7} 1:15");
    }

    #[test]
    fn a_note_keeps_the_time_from_when_typing_began() {
        let mut t = Typing {
            text: String::new(),
            timed: true,
            held: None,
        };
        assert_eq!((t.time(10.0), t.time(12.0)), (10.0, 12.0));
        t.text = "h".into();
        assert_eq!((t.time(13.0), t.time(20.0)), (13.0, 13.0));
        assert_eq!(t.take(Some(25.0)), Some((13.0, "h".into())));
        // Several, one after the other; nothing typed marks the moment itself.
        assert_eq!(t.take(Some(30.0)), Some((30.0, String::new())));
        t.timed = false;
        assert_eq!(t.take(Some(31.0)), None);
        t.text = "all of it".into();
        assert_eq!(t.take(Some(32.0)), Some((-1.0, "all of it".into())));
        // Not playing: there is no time to offer.
        t = Typing {
            text: "later".into(),
            timed: true,
            held: None,
        };
        assert_eq!(t.take(None), Some((-1.0, "later".into())));
    }
}
