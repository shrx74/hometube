//! The rows settings and forms are made of. One rule on every page:
//!
//! - on or off is a switch, and the whole row can be clicked
//! - two to four short choices are segments, longer lists a menu
//! - colours are swatches, amounts are sliders
//! - things to do are buttons at the end of a row that says what they do
//!
//! Every control ends at the same right edge. If a row gets too narrow, its control moves below.
//! A label says enough by itself. What needs more words has them behind a small sign.

use crate::motion;
use crate::theme::{self, *};
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, Key, Rect, Response, Sense, Stroke, Ui,
    UiBuilder, Vec2,
};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

/// One row of the settings, for the search in them.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub tab: usize,
    pub card: String,
    pub label: String,
    pub about: String,
}

/// The rows say themselves what they are, so the search always knows every one of them.
#[derive(Default)]
struct Index {
    /// Set while a tab is drawn unseen just to learn its rows.
    learning: Option<usize>,
    card: String,
    rows: Vec<Found>,
    /// The page has a part already, so the next one has a line above it.
    begun: bool,
    /// The row to bring into view and light up, and since when.
    show: Option<(String, std::time::Instant, Option<f64>)>,
}

thread_local! {
    static INDEX: std::cell::RefCell<Index> = std::cell::RefCell::default();
}

/// Learns the rows of a tab while `draw` draws it.
pub fn learn(tab: usize, draw: impl FnOnce()) -> Vec<Found> {
    INDEX.with_borrow_mut(|x| {
        x.learning = Some(tab);
        x.rows.clear();
        x.card.clear();
    });
    draw();
    INDEX.with_borrow_mut(|x| {
        x.learning = None;
        std::mem::take(&mut x.rows)
    })
}

/// Brings the row with this label into view the next time it is drawn, and lights it up.
pub fn show_row(label: &str) {
    INDEX.with_borrow_mut(|x| x.show = Some((label.into(), std::time::Instant::now(), None)));
}

fn mark(ui: &Ui, r: Rect, label: &str, about: &str, pal: &Pal) {
    let now = ui.input(|i| i.time);
    let since = INDEX.with_borrow_mut(|x| {
        if let Some(tab) = x.learning {
            let row = Found {
                tab,
                card: x.card.clone(),
                label: label.into(),
                about: about.into(),
            };
            x.rows.push(row);
            return None;
        }
        let (wanted, asked, since) = x.show.as_mut()?;
        // Not on the page after all, because something else has to be on first.
        if since.is_none() && asked.elapsed().as_secs() > 3 {
            x.show = None;
            return None;
        }
        if wanted != label {
            return None;
        }
        let first = since.is_none();
        let from = *since.get_or_insert(now);
        if now - from > 1.8 {
            x.show = None;
            return None;
        }
        Some((first, from))
    });
    let Some((first, from)) = since else { return };
    if first {
        ui.scroll_to_rect(r, Some(egui::Align::Center));
    }
    ui.painter().rect_filled(
        r.expand2(vec2(12.0, 0.0)),
        round(10.0),
        pal.link.gamma_multiply(shine(now - from)),
    );
    ui.ctx().request_repaint();
}

/// How strongly a row that was looked for shines, `age` seconds after it came into view.
fn shine(age: f64) -> f32 {
    let left = 1.0 - (age as f32 / 1.8).clamp(0.0, 1.0);
    0.22 * left.min(0.5) * 2.0
}

/// Writes something with its middle at `at`.
fn centred(ui: &Ui, at: egui::Pos2, words: &str, look: &TextSpec) {
    let g = galley(ui.painter(), words, look);
    ui.painter().galley(at - g.size() / 2.0, g, look.color);
}

/// How wide menus and sliders are.
const CONTROL_W: f32 = 220.0;
const CONTROL_H: f32 = 34.0;
/// How high a row is at least.
const ROW_H: f32 = 42.0;

/// Languages to pick from: code and name.
pub const LANGS: [(&str, &str); 28] = [
    ("en", "English"),
    ("ar", "Arabic"),
    ("bn", "Bengali"),
    ("zh", "Chinese"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("de", "German"),
    ("el", "Greek"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("no", "Norwegian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("es", "Spanish"),
    ("sv", "Swedish"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("vi", "Vietnamese"),
];

/// The name of a page of the settings. Its parts follow.
pub fn page_title(ui: &mut Ui, title: &str, pal: &Pal) {
    INDEX.with_borrow_mut(|x| x.begun = false);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
    let look = spec(bold(22.0), pal.text, r.width(), 1, 30.0);
    text(ui.painter(), r.min, title, look);
}

/// A part of a page of the settings, with a line between it and the one before. The first one
/// often has no name of its own.
pub fn section(ui: &mut Ui, pal: &Pal, title: &str, salt: &str, body: impl FnOnce(&mut Ui)) {
    let begun = INDEX.with_borrow_mut(|x| {
        x.card = title.into();
        std::mem::replace(&mut x.begun, true)
    });
    if begun {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 33.0), Sense::hover());
        ui.painter()
            .hline(r.x_range(), r.center().y, Stroke::new(1.0, pal.line));
    }
    ui.push_id(salt, |ui| {
        if !title.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
            let look = spec(medium(16.0), pal.text, r.width(), 1, 22.0);
            text(ui.painter(), r.min, title, look);
        }
        body(ui);
    });
}

pub fn panel_card(ui: &mut Ui, pal: &Pal, title: &str, salt: &str, body: impl FnOnce(&mut Ui)) {
    INDEX.with_borrow_mut(|x| x.card = title.into());
    ui.push_id(salt, |ui| {
        let stroke = if pal.dark {
            Stroke::NONE
        } else {
            Stroke::new(1.0, pal.line)
        };
        egui::Frame::new()
            .fill(pal.card)
            .stroke(stroke)
            .corner_radius(16)
            .inner_margin(24)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (hr, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
                text(
                    ui.painter(),
                    hr.min,
                    title,
                    spec(bold(18.0), pal.text, hr.width(), 1, 24.0),
                );
                ui.painter()
                    .hline(hr.x_range(), hr.bottom() - 2.0, Stroke::new(1.0, pal.line));
                ui.add_space(12.0);
                body(ui);
            });
    });
}

pub fn sub_heading(ui: &mut Ui, title: &str, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    text(
        ui.painter(),
        r.min + vec2(0.0, 2.0),
        title,
        spec(medium(13.0), pal.sub, r.width(), 1, 22.0),
    );
}

/// What a row says besides its label.
#[derive(Clone, Copy)]
pub enum About<'a> {
    /// What the setting does, for those who want to know: behind a small sign.
    Tip(&'a str),
    /// How things are right now. Always there, below the label.
    Now(&'a str),
}

impl<'a> From<&'a str> for About<'a> {
    fn from(tip: &'a str) -> Self {
        Self::Tip(tip)
    }
}

impl<'a> About<'a> {
    fn words(self) -> &'a str {
        match self {
            Self::Tip(s) | Self::Now(s) => s,
        }
    }

    fn tip(self) -> &'a str {
        match self {
            Self::Tip(s) => s,
            Self::Now(_) => "",
        }
    }

    fn now(self) -> &'a str {
        match self {
            Self::Now(s) => s,
            Self::Tip(_) => "",
        }
    }
}

/// How the label of a row is written.
const LABEL: f32 = 14.0;
/// How much room the sign behind a label takes.
const SIGN: f32 = 26.0;

/// The label of a row, with the sign behind it or the line below.
struct Words<'a> {
    name: &'a str,
    tip: &'a str,
    label: std::sync::Arc<egui::Galley>,
    now: Option<std::sync::Arc<egui::Galley>>,
    height: f32,
}

impl<'a> Words<'a> {
    /// As many lines as they need: nothing is cut off in a small window.
    fn new(ui: &Ui, name: &'a str, about: About<'a>, width: f32, pal: &Pal) -> Self {
        let (tip, now) = (about.tip(), about.now());
        let room = if tip.is_empty() { width } else { width - SIGN };
        let look = spec(regular(LABEL), pal.text, room.max(60.0), 3, 20.0);
        let label = galley(ui.painter(), name, &look);
        let look = spec(regular(12.5), pal.sub, width, 12, 17.0);
        let now = (!now.is_empty()).then(|| galley(ui.painter(), now, &look));
        let height = label.size().y + now.as_ref().map_or(0.0, |g| g.size().y + 1.0);
        Self {
            name,
            tip,
            label,
            now,
            height,
        }
    }

    fn draw(self, ui: &Ui, at: egui::Pos2, pal: &Pal) {
        let size = self.label.size();
        ui.painter().galley(at, self.label, pal.text);
        if let Some(g) = self.now {
            ui.painter()
                .galley(at + vec2(0.0, size.y + 1.0), g, pal.sub);
        }
        if !self.tip.is_empty() {
            let c = at + vec2(size.x + SIGN / 2.0 + 1.0, 10.0);
            tip_sign(ui, c, self.name, self.tip, pal);
        }
    }
}

/// A small sign that says more when it is pointed at, pressed, or reached with the keyboard.
fn tip_sign(ui: &Ui, c: egui::Pos2, name: &str, tip: &str, pal: &Pal) {
    let r = ui
        .interact(
            Rect::from_center_size(c, Vec2::splat(22.0)),
            ui.scope_id().with(("tip", name)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::Help)
        .button(&format!("{name}: {tip}"));
    let t = motion::hover(ui, r.id, r.hovered() || r.has_focus());
    icon(
        ui.painter(),
        c,
        ICON_INFO.outlined(),
        15.0,
        mix(pal.sub, pal.text, t),
    );
    if r.hovered() || r.has_focus() {
        egui::Tooltip::for_widget(&r).width(300.0).show(|ui| {
            ui.label(tip);
        });
    }
}

/// Where the parts of a row go, measured from its top left corner.
#[derive(Debug, PartialEq)]
struct Spots {
    height: f32,
    words: f32,
    control: Vec2,
}

/// A control stands at the right edge, or `below` the words if they leave no room for it.
fn spots(width: f32, words: f32, control: Vec2, below: bool) -> Spots {
    if below {
        return Spots {
            height: 8.0 + words + 8.0 + control.y + 8.0,
            words: 8.0,
            control: vec2(0.0, 8.0 + words + 8.0),
        };
    }
    let height = (words + 16.0).max(control.y + 8.0).max(ROW_H);
    Spots {
        height,
        words: (height - words) / 2.0,
        control: vec2(width - control.x, (height - control.y) / 2.0),
    }
}

/// Makes room for one row, writes its label, and returns the row and the place for its control.
fn lay_row(ui: &mut Ui, label: &str, about: About, control: Vec2, pal: &Pal) -> (Rect, Rect) {
    let w = ui.available_width();
    let sign = if about.tip().is_empty() { 0.0 } else { SIGN };
    let now = text_width(ui, about.now(), regular(12.5)).min(150.0);
    let need = (text_width(ui, label, regular(LABEL)) + sign).max(now);
    let beside = w - control.x - 20.0;
    let below = beside < need;
    let words = Words::new(ui, label, about, if below { w } else { beside }, pal);
    let spots = spots(w, words.height, control, below);
    let (r, _) = ui.allocate_exact_size(vec2(w, spots.height), Sense::hover());
    mark(ui, r, label, about.words(), pal);
    words.draw(ui, r.min + vec2(0.0, spots.words), pal);
    let size = vec2(control.x.min(w), control.y);
    (r, Rect::from_min_size(r.min + spots.control, size))
}

/// One switch with its label; pressing anywhere on it counts.
fn toggle_cell(ui: &Ui, r: Rect, label: &str, about: About, value: &mut bool, pal: &Pal) {
    let id = ui.scope_id().with(("toggle", label));
    let resp = ui
        .interact(r, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .tick(*value, label);
    mark(ui, r, label, about.words(), pal);
    let t = motion::hover(ui, id, resp.hovered() || resp.has_focus());
    if t > 0.0 {
        ui.painter().rect_filled(
            r.expand2(vec2(10.0, 0.0)),
            round(8.0),
            pal.fill_hover.gamma_multiply(t * 0.45),
        );
    }
    let words = Words::new(ui, label, about, beside_switch(r.width()), pal);
    let top = r.center().y - words.height / 2.0;
    words.draw(ui, pos2(r.left(), top), pal);
    if resp.clicked() {
        *value = !*value;
    }
    let sw = Rect::from_min_size(
        pos2(r.right() - 40.0, r.center().y - 11.0),
        vec2(40.0, 22.0),
    );
    paint_switch(ui, sw, *value, id, t, pal);
}

/// How wide the words beside a switch may be.
fn beside_switch(width: f32) -> f32 {
    (width - 60.0).max(80.0)
}

fn toggle_height(ui: &Ui, label: &str, about: About, width: f32, pal: &Pal) -> f32 {
    let words = Words::new(ui, label, about, beside_switch(width), pal);
    (words.height + 16.0).max(ROW_H)
}

pub fn toggle_row<'a>(
    ui: &mut Ui,
    label: &'a str,
    about: impl Into<About<'a>>,
    value: &mut bool,
    pal: &Pal,
) {
    let about = about.into();
    let w = ui.available_width();
    let h = toggle_height(ui, label, about, w, pal);
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    toggle_cell(ui, r, label, about, value, pal);
}

/// Switches in two columns when there is room, otherwise one below the other.
pub fn toggle_grid(ui: &mut Ui, pal: &Pal, items: &mut [(&str, &str, &mut bool)]) {
    let avail = ui.available_width();
    if avail < 440.0 {
        for (label, about, val) in items.iter_mut() {
            toggle_row(ui, label, *about, val, pal);
        }
        return;
    }
    let gap = 40.0;
    let col = (avail - gap) / 2.0;
    for pair in items.chunks_mut(2) {
        let h = pair
            .iter()
            .map(|(label, about, _)| toggle_height(ui, label, About::Tip(about), col, pal))
            .fold(ROW_H, f32::max);
        let (r, _) = ui.allocate_exact_size(vec2(avail, h), Sense::hover());
        for (i, (label, about, val)) in pair.iter_mut().enumerate() {
            let at = pos2(r.left() + i as f32 * (col + gap), r.top());
            toggle_cell(
                ui,
                Rect::from_min_size(at, vec2(col, h)),
                label,
                About::Tip(about),
                val,
                pal,
            );
        }
    }
}

/// The nearest step of a slider. Without steps any amount between the ends will do.
fn snapped(raw: f32, min: f32, max: f32, step: f32) -> f32 {
    if step > 0.0 {
        between(min + ((raw - min) / step).round() * step, min, max)
    } else {
        between(raw, min, max)
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "three pages call it like this, and each value is one the row shows"
)]
pub fn slider_row<'a>(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    about: impl Into<About<'a>>,
    value: &mut f32,
    min: f32,
    max: f32,
    step: f32,
    display: &str,
    pal: &Pal,
) -> bool {
    let readout = 64.0;
    let (_, at) = lay_row(ui, label, about.into(), vec2(CONTROL_W, CONTROL_H), pal);
    let track = Rect::from_min_max(pos2(at.left() + readout, at.top()), at.max);
    let id = ui.scope_id().with(("slider", id_salt));
    let resp = ui
        .interact(track, id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let said = f64::from(*value);
    resp.widget_info(|| egui::WidgetInfo::slider(true, said, label));

    let rest = 7.5;
    let x0 = track.left() + rest;
    let x1 = (track.right() - rest).max(x0 + 1.0);
    let span = (max - min).max(f32::EPSILON);

    let mut next = *value;
    if resp.dragged() || resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            let part = ((p.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
            next = snapped(min + part * span, min, max, step);
        }
    }
    let steps = crate::focus::steps(ui, &resp, crate::focus::Way::Sideways);
    if steps != 0 {
        // One without steps goes along by a twentieth.
        let by = if step > 0.0 { step } else { span / 20.0 };
        next = snapped(*value + steps as f32 * by, min, max, step);
    }
    let changed = (next - *value).abs() > 1e-5;
    if changed {
        *value = next;
    }

    // The knob glides to a clicked spot, but sticks to the pointer while it is dragged.
    let t = ((*value - min) / span).clamp(0.0, 1.0);
    let t = motion::glide(ui.ctx(), id, t);
    let grow = motion::hover(ui, id, resp.hovered() || resp.dragged());
    let knob = pos2(x0 + t * (x1 - x0), track.center().y);
    let bar = |to: f32| Rect::from_min_max(pos2(x0, knob.y - 2.0), pos2(to, knob.y + 2.0));
    let p = ui.painter();
    p.rect_filled(bar(x1), round(2.0), mix(pal.fill_hover, pal.text, 0.08));
    p.rect_filled(bar(knob.x), round(2.0), pal.strong);
    if grow > 0.0 {
        p.circle_filled(knob, rest + 6.0 * grow, pal.strong.gamma_multiply(0.18));
    }
    p.circle_filled(knob, rest, pal.strong);

    let g = galley(p, display, &spec(medium(13.5), pal.text, readout, 1, 18.0));
    p.galley(
        pos2(
            track.left() - 12.0 - g.size().x,
            at.center().y - g.size().y / 2.0,
        ),
        g,
        pal.text,
    );
    changed
}

/// A small scene with a subtitle line drawn the way the player will draw it.
pub fn sub_preview(ui: &mut Ui, s: &crate::store::Settings, _pal: &Pal) {
    let st = &s.sub_style;
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 168.0), Sense::hover());
    // A dusk-coloured "video" so light and dark choices both show.
    // A rounded rectangle filled top to bottom, as a fan of triangles from its centre.
    let (top, low) = (
        Color32::from_rgb(64, 96, 140),
        Color32::from_rgb(196, 128, 88),
    );
    let shade = |y: f32| {
        let t = ((y - r.top()) / r.height()).clamp(0.0, 1.0);
        crate::theme::mix(top, low, t)
    };
    let rad = 12.0;
    let mut ring = Vec::new();
    for (c, start) in [
        (pos2(r.right() - rad, r.top() + rad), -90.0f32),
        (pos2(r.right() - rad, r.bottom() - rad), 0.0),
        (pos2(r.left() + rad, r.bottom() - rad), 90.0),
        (pos2(r.left() + rad, r.top() + rad), 180.0),
    ] {
        for k in 0..=6 {
            let a = (start + k as f32 * 15.0).to_radians();
            ring.push(c + vec2(a.cos(), a.sin()) * rad);
        }
    }
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(r.center(), shade(r.center().y));
    for p in &ring {
        mesh.colored_vertex(*p, shade(p.y));
    }
    let n = ring.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    ui.painter().add(egui::Shape::mesh(mesh));

    let rgba = |rgb: [u8; 3], opacity: u8| {
        Color32::from_rgba_unmultiplied(
            rgb[0],
            rgb[1],
            rgb[2],
            (opacity.min(100) as u32 * 255 / 100) as u8,
        )
    };
    // The player measures size against a 720-line picture; scale that to this preview.
    let size = (s.caption_size as f32 * r.height() / 300.0).clamp(10.0, 40.0);
    let font = if st.font == 3 {
        egui::FontId::monospace(size)
    } else if st.bold {
        bold(size)
    } else {
        medium(size)
    };
    let ink = rgba(st.text_rgb(), st.text_opacity.max(10));
    let g = ui
        .painter()
        .layout_no_wrap("Subtitles look like this".into(), font.clone(), ink);
    let lift = [0.0, 0.08, 0.16][st.position.min(2)] * r.height();
    let pos = pos2(
        r.center().x - g.size().x / 2.0,
        r.bottom() - 18.0 - lift - g.size().y,
    );
    if s.caption_bg > 0 {
        let pad = vec2(6.0, 2.0);
        ui.painter().rect_filled(
            Rect::from_min_size(pos - pad, g.size() + pad * 2.0),
            round(2.0),
            rgba(st.bg_rgb(), s.caption_bg),
        );
    } else if st.edge > 0 {
        let e = rgba(st.edge_rgb(), if st.edge == 1 { 75 } else { 100 });
        let offsets: Vec<Vec2> = match st.edge {
            1 => vec![vec2(2.0, 2.0)],
            2 => (0..8)
                .map(|i| Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4) * 1.6)
                .collect(),
            _ => (0..12)
                .map(|i| Vec2::angled(i as f32 * std::f32::consts::PI / 6.0) * 2.4)
                .collect(),
        };
        let eg = ui
            .painter()
            .layout_no_wrap("Subtitles look like this".into(), font, e);
        for o in offsets {
            ui.painter().galley(pos + o, eg.clone(), e);
        }
    }
    ui.painter().galley(pos, g, ink);
}

/// A size picker: − 100% + and Reset. Returns the new size when a button is clicked.
pub fn stepper_row<'a>(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug + Copy,
    label: &str,
    about: impl Into<About<'a>>,
    value: f32,
    pal: &Pal,
) -> Option<f32> {
    use crate::store::{zoom_step, ZOOM_MAX, ZOOM_MIN};
    let btn = 32.0;
    let readout_w = 60.0;
    let reset_w = 64.0;
    let right_w = btn + readout_w + btn + 8.0 + reset_w;
    let (_, r) = lay_row(ui, label, about.into(), vec2(right_w, CONTROL_H), pal);
    let cy = r.center().y;
    let x0 = r.left() + reset_w + 8.0;
    let mut out = None;

    let round_btn = |ui: &Ui, cx: f32, ic: MaterialIcon, tip: &str, enabled: bool| -> bool {
        let c = pos2(cx, cy);
        let rect = Rect::from_center_size(c, Vec2::splat(btn));
        let resp = ui.interact(
            rect,
            ui.scope_id().with(("step", id_salt, tip)),
            Sense::click(),
        );
        let name = format!("{label}: {tip}");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name));
        let over = enabled && (resp.hovered() || resp.is_pointer_button_down_on());
        ui.painter()
            .circle_filled(c, btn / 2.0, if over { pal.fill_hover } else { pal.fill });
        let ink = if enabled { pal.text } else { pal.line };
        icon(ui.painter(), c, ic, 20.0, ink);
        if enabled {
            resp.on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(tip)
                .clicked()
        } else {
            false
        }
    };

    if round_btn(
        ui,
        x0 + btn / 2.0,
        ICON_REMOVE,
        "Smaller",
        value > ZOOM_MIN + 0.005,
    ) {
        out = Some(zoom_step(value, false));
    }
    centred(
        ui,
        pos2(x0 + btn + readout_w / 2.0, cy),
        &format!("{:.0}%", value * 100.0),
        &spec(medium(14.0), pal.text, readout_w, 1, 20.0),
    );
    if round_btn(
        ui,
        x0 + btn + readout_w + btn / 2.0,
        ICON_ADD,
        "Larger",
        value < ZOOM_MAX - 0.005,
    ) {
        out = Some(zoom_step(value, true));
    }

    // Reset keeps its place even when hidden, so the other buttons never move.
    if (value - 1.0).abs() > 0.005 {
        let rect = Rect::from_min_size(pos2(r.left(), cy - 16.0), vec2(reset_w, 32.0));
        let resp = ui
            .interact(
                rect,
                ui.scope_id().with(("step-reset", id_salt)),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .button(&format!("{label}: Reset"));
        let t = motion::hover(ui, resp.id, resp.hovered());
        ui.painter()
            .rect_filled(rect, round(16.0), pal.fill_hover.gamma_multiply(t));
        let look = spec(medium(14.0), pal.text, reset_w, 1, 20.0);
        centred(ui, pos2(rect.center().x, cy), "Reset", &look);
        if resp.clicked() {
            out = Some(1.0);
        }
    }
    out
}

/// The closed box of a menu: current choice and an arrow that turns while it is open.
fn menu_box(ui: &Ui, at: Rect, id: egui::Id, label: &str, current: &str, pal: &Pal) -> Response {
    let resp = ui
        .interact(at, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .button(&format!("{label}: {current}"));
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let t = motion::hover(ui, id, resp.hovered() || open);
    ui.painter().rect(
        at,
        round(8.0),
        mix(pal.field, pal.fill, t),
        Stroke::new(1.0, mix(pal.field_line, pal.sub, t)),
        egui::StrokeKind::Inside,
    );
    text(
        ui.painter(),
        pos2(at.left() + 12.0, at.center().y - 9.5),
        current,
        spec(regular(13.5), pal.text, at.width() - 44.0, 1, 19.0),
    );
    let turn = motion::glide(ui.ctx(), id, if open { 0.5 } else { 0.0 });
    motion::turned_icon(
        ui.painter(),
        pos2(at.right() - 18.0, at.center().y),
        ICON_KEYBOARD_ARROW_DOWN,
        20.0,
        turn,
        pal.sub,
    );
    resp
}

pub fn dropdown_row<'a>(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    about: impl Into<About<'a>>,
    options: &[&str],
    selected: usize,
    pal: &Pal,
) -> Option<usize> {
    let (_, at) = lay_row(ui, label, about.into(), vec2(CONTROL_W, CONTROL_H), pal);
    let id = ui.scope_id().with(("dd", id_salt));
    let current = options.get(selected).copied().unwrap_or("Custom");
    let resp = menu_box(ui, at, id, label, current, pal);
    let mut picked = None;
    crate::widgets::dropdown(&resp, at.width(), pal, |ui| {
        egui::ScrollArea::vertical()
            .max_height(324.0)
            .show(ui, |ui| {
                ui.set_width(at.width());
                for (i, opt) in options.iter().enumerate() {
                    if choice_item(ui, i == selected, opt, pal) {
                        picked = Some(i);
                    }
                }
            });
    });
    picked
}

/// A row for a choice that is kept as a short word: `options` are (word, what people see).
/// Something unknown shows as the first of them.
pub fn word_row<'a>(
    ui: &mut Ui,
    id: &str,
    label: &str,
    about: impl Into<About<'a>>,
    options: &[(&str, &str)],
    value: &mut String,
    pal: &Pal,
) {
    let labels: Vec<&str> = options.iter().map(|(_, l)| *l).collect();
    let on = options.iter().position(|(word, _)| word == value);
    if let Some(i) = dropdown_row(ui, id, label, about, &labels, on.unwrap_or(0), pal) {
        *value = options[i].0.into();
    }
}

/// A line of a menu where one is chosen. The names stay aligned, chosen or not.
pub fn choice_item(ui: &mut Ui, on: bool, label: &str, pal: &Pal) -> bool {
    let (rect, r, _) = menu_line(ui, ui.available_width(), pal);
    let r = r.choice(on, label);
    if on {
        icon(
            ui.painter(),
            pos2(rect.left() + 22.0, rect.center().y),
            ICON_CHECK,
            18.0,
            pal.text,
        );
    }
    text(
        ui.painter(),
        pos2(rect.left() + 38.0, rect.center().y - 10.0),
        label,
        spec(
            if on { medium(14.0) } else { regular(14.0) },
            pal.text,
            rect.width() - 50.0,
            1,
            20.0,
        ),
    );
    r.clicked()
}

/// The languages to choose from, as codes with names, and which of them is on. A code that isn't
/// in the list, typed in an earlier version, stays available.
fn languages<'a>(none: Option<&'a str>, own: &'a str) -> (Vec<(&'a str, &'a str)>, usize) {
    let mut all: Vec<_> = none.map(|name| ("", name)).into_iter().collect();
    all.extend(LANGS);
    if !own.trim().is_empty() && !all.iter().any(|(code, _)| *code == own) {
        all.push((own, own));
    }
    let on = all.iter().position(|(code, _)| *code == own);
    (all, on.unwrap_or(0))
}

/// Picks a language. `none` names the choice of no language in particular.
pub fn language_row<'a>(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    about: impl Into<About<'a>>,
    none: Option<&str>,
    value: &mut String,
    pal: &Pal,
) {
    let own = value.clone();
    let (all, on) = languages(none, &own);
    let names: Vec<&str> = all.iter().map(|l| l.1).collect();
    let picked = dropdown_row(ui, id_salt, label, about, &names, on, pal);
    if let Some((code, _)) = picked.and_then(|i| all.get(i)) {
        *value = code.to_string();
    }
}

fn segment_width(ui: &Ui, options: &[&str], compact: bool) -> f32 {
    let (size, pad, least) = if compact {
        (12.5, 11.0, 46.0)
    } else {
        (13.0, 14.0, 54.0)
    };
    options
        .iter()
        .map(|o| text_width(ui, o, medium(size)) + pad * 2.0)
        .fold(least, f32::max)
}

fn segments_size(ui: &Ui, options: &[&str], compact: bool) -> Vec2 {
    vec2(
        segment_width(ui, options, compact) * options.len() as f32 + 6.0,
        if compact { 32.0 } else { CONTROL_H },
    )
}

/// Buttons side by side of which one is on; the highlight slides to the new choice.
#[expect(
    clippy::too_many_arguments,
    reason = "each is one thing about the buttons"
)]
fn segments(
    ui: &Ui,
    id: egui::Id,
    label: &str,
    at: Rect,
    options: &[&str],
    selected: usize,
    compact: bool,
    pal: &Pal,
) -> Option<usize> {
    if options.is_empty() {
        return None;
    }
    let pad = 3.0;
    let seg = (at.width() - pad * 2.0) / options.len() as f32;
    let cell = |i: f32| {
        Rect::from_min_size(
            pos2(at.left() + pad + i * seg, at.top() + pad),
            vec2(seg, at.height() - pad * 2.0),
        )
    };
    ui.painter().rect_filled(at, round(10.0), pal.fill);
    let some = selected < options.len();
    let here = motion::glide(ui.ctx(), id, if some { selected as f32 } else { 0.0 });
    let resps: Vec<Response> = (0..options.len())
        .map(|i| {
            let r = ui
                .interact(cell(i as f32), id.with(i), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .choice(i == selected, &format!("{label}: {}", options[i]));
            let t = motion::hover(ui, id.with(i), r.hovered() && i != selected);
            if t > 0.0 {
                ui.painter().rect_filled(
                    cell(i as f32),
                    round(7.0),
                    mix(pal.fill, pal.fill_hover, t),
                );
            }
            r
        })
        .collect();
    if some {
        ui.painter().rect_filled(cell(here), round(7.0), pal.strong);
    }
    let mut picked = None;
    for (i, (opt, r)) in options.iter().zip(&resps).enumerate() {
        // How much of the highlight lies under this one decides its ink.
        let under = if some {
            (1.0 - (here - i as f32).abs()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        ui.painter().text(
            cell(i as f32).center(),
            Align2::CENTER_CENTER,
            opt,
            medium(if compact { 12.5 } else { 13.0 }),
            mix(pal.text, pal.on_strong, under),
        );
        if r.clicked() {
            picked = Some(i);
        }
    }
    picked
}

pub fn segmented_row<'a>(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    about: impl Into<About<'a>>,
    options: &[&str],
    selected: usize,
    pal: &Pal,
) -> Option<usize> {
    let size = segments_size(ui, options, false);
    let (_, at) = lay_row(ui, label, about.into(), size, pal);
    let id = ui.scope_id().with(("seg", id_salt));
    segments(ui, id, label, at, options, selected, false, pal)
}

/// "Skip", "Show" and "Off" stand in this order; the settings count them the other way round.
fn turned(mode: usize) -> usize {
    2 - mode.min(2)
}

/// What to do with one kind of SponsorBlock segment.
pub fn kind_row(ui: &mut Ui, i: usize, mode: u8, pal: &Pal) -> Option<u8> {
    let k = &crate::sponsor::KINDS[i];
    let labels = ["Skip", "Show", "Off"];
    let size = segments_size(ui, &labels, true);
    let row = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(20.0);
            ui.vertical(|ui| lay_row(ui, k.label, k.about.into(), size, pal))
                .inner
        })
        .inner;
    ui.painter().circle_filled(
        pos2(row.0.left() - 14.0, row.0.center().y),
        5.0,
        if mode == 0 {
            k.color.gamma_multiply(0.35)
        } else {
            k.color
        },
    );
    let id = ui.scope_id().with(("sb-kind", i));
    let on = turned(mode.into());
    let picked = segments(ui, id, k.label, row.1, &labels, on, true, pal);
    picked.map(|j| turned(j) as u8)
}

/// Black or white, whichever is seen better on this colour.
fn ink_on(c: Color32) -> Color32 {
    let light = c.r() as u32 * 299 + c.g() as u32 * 587 + c.b() as u32 * 114;
    if light > 140_000 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

/// Colours to pick from. `None` is "whatever the theme uses", drawn in `auto`.
pub fn swatch_row(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    options: &[(&str, Option<Color32>)],
    auto: Color32,
    selected: usize,
    pal: &Pal,
) -> Option<usize> {
    let (dot, gap) = (26.0, 10.0);
    let n = options.len() as f32;
    let size = vec2(n * dot + (n - 1.0) * gap + 6.0, CONTROL_H);
    let name = options.get(selected).map_or("", |o| o.0);
    let (_, at) = lay_row(ui, label, About::Now(name), size, pal);
    let mut picked = None;
    for (i, (name, color)) in options.iter().enumerate() {
        let c = pos2(
            at.left() + 3.0 + dot / 2.0 + i as f32 * (dot + gap),
            at.center().y,
        );
        let id = ui.scope_id().with((id_salt, i));
        let r = ui
            .interact(
                Rect::from_center_size(c, vec2(dot + gap, CONTROL_H)),
                id,
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .choice(i == selected, &format!("{label}: {name}"));
        let on = motion::hover(ui, id.with("on"), i == selected);
        let over = motion::hover(ui, id, r.hovered());
        let rad = dot / 2.0 - 1.0 - 3.0 * on + 1.0 * over * (1.0 - on);
        let p = ui.painter();
        p.circle_filled(c, rad, color.unwrap_or(auto));
        // An outline, so black on a dark card and white on a light one are still seen.
        p.circle_stroke(c, rad, Stroke::new(1.0, pal.text.gamma_multiply(0.25)));
        if color.is_none() {
            icon(p, c, ICON_AUTO_AWESOME, 12.0, ink_on(auto));
        }
        if on > 0.0 {
            p.circle_stroke(
                c,
                dot / 2.0 + 1.0,
                Stroke::new(2.0, pal.text.gamma_multiply(on)),
            );
        }
        if r.on_hover_text(*name).clicked() {
            picked = Some(i);
        }
    }
    picked
}

/// How many tiles stand side by side, and how wide each is.
fn tiles(width: f32, gap: f32) -> (usize, f32) {
    let cols = ((width + gap) / (136.0 + gap)).floor().max(2.0);
    (
        cols as usize,
        ((width - gap * (cols - 1.0)) / cols).min(190.0),
    )
}

/// Small pictures of the themes for light or dark.
pub fn theme_tiles(
    ui: &mut Ui,
    current: &str,
    dark: bool,
    accent: usize,
    pal: &Pal,
) -> Option<usize> {
    let list: Vec<usize> = (0..theme::THEMES.len())
        .filter(|i| theme::THEMES[*i].dark == dark)
        .collect();
    let gap = 14.0;
    let w = ui.available_width();
    let (cols, tile) = tiles(w, gap);
    let pic_h = 74.0;
    let mut picked = None;
    for line in list.chunks(cols) {
        let (r, _) = ui.allocate_exact_size(vec2(w, pic_h + 34.0), Sense::hover());
        for (c, i) in line.iter().enumerate() {
            let t = &theme::THEMES[*i];
            let look = Pal::for_theme(t.id, accent);
            let pic = Rect::from_min_size(
                pos2(r.left() + c as f32 * (tile + gap), r.top() + 3.0),
                vec2(tile, pic_h),
            );
            let id = ui.scope_id().with(("theme", t.id));
            let resp = ui
                .interact(
                    Rect::from_min_size(pic.min, vec2(tile, pic_h + 26.0)),
                    id,
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .choice(t.id == current, t.name);
            let on = t.id == current;
            let sel = motion::hover(ui, id.with("on"), on);
            let over = motion::hover(ui, id, resp.hovered());
            let p = ui.painter();
            let edge = mix(mix(pal.line, pal.sub, over), pal.text, sel);
            p.rect(
                pic,
                round(10.0),
                look.bg,
                Stroke::new(1.0 + sel, edge),
                egui::StrokeKind::Outside,
            );
            // A tiny page: search field, two videos, their titles.
            let bar = |x: f32, y: f32, w: f32, h: f32, r: f32, col: Color32| {
                p.rect_filled(
                    Rect::from_min_size(pic.min + vec2(x, y), vec2(w, h)),
                    round(r),
                    col,
                );
            };
            p.circle_filled(pic.min + vec2(13.0, 12.0), 3.5, look.red);
            bar(24.0, 9.0, tile - 48.0, 6.0, 3.0, look.fill);
            let half = (tile - 30.0) / 2.0;
            for k in 0..2 {
                let x = 10.0 + k as f32 * (half + 10.0);
                bar(x, 23.0, half, 27.0, 4.0, look.fill_hover);
                bar(x, 55.0, half * 0.85, 4.0, 2.0, look.text);
                bar(x, 62.0, half * 0.5, 3.0, 1.5, look.sub);
            }
            if sel > 0.0 {
                let c = pic.right_bottom() - vec2(13.0, 13.0);
                p.circle_filled(c, 9.0 * sel, pal.strong);
                icon(p, c, ICON_CHECK, 13.0, pal.on_strong.gamma_multiply(sel));
            }
            text(
                p,
                pos2(pic.left() + 2.0, pic.bottom() + 7.0),
                t.name,
                spec(
                    if on { medium(13.0) } else { regular(13.0) },
                    mix(pal.sub, pal.text, over.max(sel)),
                    tile,
                    1,
                    18.0,
                ),
            );
            if resp.clicked() && !on {
                picked = Some(*i);
            }
        }
    }
    picked
}

/// A button at the end of an `action_row`.
pub type Doing<'a> = (Option<MaterialIcon>, &'a str, Tone);

/// A row with one button. True when it was pressed.
pub fn button_row<'a>(
    ui: &mut Ui,
    label: &str,
    about: impl Into<About<'a>>,
    button: Doing,
    pal: &Pal,
) -> bool {
    action_row(ui, label, about, &[button], pal)[0].clicked()
}

/// Says what can be done, with the buttons for it at the end. Returns one response per button.
pub fn action_row<'a>(
    ui: &mut Ui,
    label: &str,
    about: impl Into<About<'a>>,
    buttons: &[Doing],
    pal: &Pal,
) -> Vec<Response> {
    let widths: Vec<f32> = buttons
        .iter()
        .map(|(ic, l, _)| pill_width(ui, ic.is_some(), l))
        .collect();
    let gap = 8.0;
    let total = widths.iter().sum::<f32>() + gap * buttons.len().saturating_sub(1) as f32;
    let (_, at) = lay_row(ui, label, about.into(), vec2(total, CONTROL_H), pal);
    let mut x = at.left();
    let mut out = Vec::new();
    for ((ic, name, tone), w) in buttons.iter().zip(&widths) {
        let b = pill(ui, pos2(x, at.top()), *ic, name, *tone, pal);
        out.push(b.button(&format!("{label}: {name}")));
        x += w + gap;
    }
    out
}

/// Fields give up some width before they move below their label, which is `label` wide.
fn field_room(row: f32, label: f32) -> f32 {
    let beside = row - label.max(150.0) - 21.0;
    if beside >= 170.0 {
        beside.min(300.0)
    } else {
        row.min(300.0)
    }
}

fn field_width(ui: &Ui, label: &str) -> f32 {
    field_room(ui.available_width(), text_width(ui, label, regular(LABEL)))
}

/// A label with a text field at its end.
pub fn field_row<'a>(
    ui: &mut Ui,
    label: &str,
    about: impl Into<About<'a>>,
    hint: &str,
    value: &mut String,
    pal: &Pal,
) -> Response {
    let w = field_width(ui, label);
    let (_, at) = lay_row(ui, label, about.into(), vec2(w, 36.0), pal);
    let r = field_at(ui, at, (label, "field"), hint, value, pal);
    name_field(&r, label);
    r
}

/// Like `field_row`, for things that only count once they are saved: a Save button shows as soon
/// as the text differs from `saved`. True when it was pressed, or Enter was.
pub fn saved_field_row<'a>(
    ui: &mut Ui,
    label: &str,
    about: impl Into<About<'a>>,
    hint: &str,
    value: &mut String,
    saved: &str,
    pal: &Pal,
) -> bool {
    let w = field_width(ui, label);
    let (_, at) = lay_row(ui, label, about.into(), vec2(w, 36.0), pal);
    let changed = value.trim() != saved;
    let id = ui.scope_id().with((label, "save"));
    let t = motion::hover(ui, id, changed);
    let bw = 62.0;
    let mut field = at;
    field.max.x -= (bw + 8.0) * t;
    let r = field_at(ui, field, (label, "field"), hint, value, pal);
    name_field(&r, label);
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let mut press = false;
    if t > 0.5 {
        let b = Rect::from_min_size(pos2(at.right() - bw, at.top() + 1.0), vec2(bw, 34.0));
        let br = ui
            .interact(b, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .button(&format!("{label}: Save"));
        let over = motion::hover(ui, id.with("b"), br.hovered());
        ui.painter()
            .rect_filled(b, round(18.0), mix(pal.strong, pal.on_strong, over * 0.15));
        ui.painter().text(
            b.center(),
            Align2::CENTER_CENTER,
            "Save",
            medium(14.0),
            pal.on_strong,
        );
        press = br.clicked();
    }
    changed && (press || enter)
}

/// The space around the letters belongs to a field too: true when it was pressed there.
/// Call it before the letters are put in, so that they come first.
pub fn field_edge(ui: &Ui, at: Rect) -> bool {
    ui.interact(at, ui.scope_id().with("edge"), Sense::CLICK)
        .on_hover_cursor(CursorIcon::Text)
        .clicked()
}

/// A text field in a given place; its edge lights up while it is typed in.
pub fn field_at(
    ui: &mut Ui,
    at: Rect,
    salt: impl std::hash::Hash + std::fmt::Debug,
    hint: &str,
    value: &mut String,
    pal: &Pal,
) -> Response {
    let frame = ui.painter().add(egui::Shape::Noop);
    let inner = at.shrink2(vec2(12.0, 6.0));
    let mut c = ui.new_child(UiBuilder::new().max_rect(inner).id_salt(salt));
    let edge = field_edge(&c, at);
    let r = c.put(
        inner,
        egui::TextEdit::singleline(value)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .font(regular(14.0))
            .hint_text(egui::RichText::new(hint).color(pal.sub))
            .desired_width(inner.width())
            .align(Align2::LEFT_CENTER),
    );
    name_field(&r, hint);
    if edge {
        r.request_focus();
    }
    let t = motion::hover(ui, r.id, r.has_focus());
    ui.painter().set(
        frame,
        egui::Shape::Rect(egui::epaint::RectShape::new(
            at,
            round(8.0),
            pal.field,
            Stroke::new(1.0 + 0.5 * t, mix(pal.field_line, pal.text, t)),
            egui::StrokeKind::Inside,
        )),
    );
    r
}

/// Words with a small cross; returns the one whose cross was pressed.
pub fn tags(ui: &mut Ui, labels: &[String], tip: &str, pal: &Pal) -> Option<usize> {
    let width = ui.available_width();
    let sizes: Vec<f32> = labels
        .iter()
        .map(|l| (chip_width(ui, l) + 20.0).min(width))
        .collect();
    let places = flow(egui::Pos2::ZERO, width, 8.0, &sizes);
    let last = places.last().map_or(0.0, |p| p.y);
    let (r, _) = ui.allocate_exact_size(vec2(width, last + 36.0), Sense::hover());
    let mut out = None;
    for (i, (l, (at, w))) in labels.iter().zip(places.iter().zip(&sizes)).enumerate() {
        let b = Rect::from_min_size(r.min + at.to_vec2(), vec2(*w, 32.0));
        let id = ui.scope_id().with(("tag", l));
        let resp = ui
            .interact(b, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .button(&format!("{tip}: {l}"));
        let t = motion::hover(ui, id, resp.hovered());
        ui.painter()
            .rect_filled(b, round(16.0), mix(pal.fill, pal.fill_hover, t));
        text(
            ui.painter(),
            pos2(b.left() + 14.0, b.center().y - 10.0),
            l,
            spec(medium(13.5), pal.text, b.width() - 42.0, 1, 20.0),
        );
        icon(
            ui.painter(),
            pos2(b.right() - 17.0, b.center().y),
            ICON_CLOSE,
            16.0,
            mix(pal.sub, pal.text, t),
        );
        if resp.on_hover_text(tip).clicked() {
            out = Some(i);
        }
    }
    out
}

fn keycap_width(ui: &Ui, label: &str) -> f32 {
    (text_width(ui, label, medium(12.0)) + 16.0).max(26.0)
}

fn keycap_at(ui: &Ui, pos: egui::Pos2, label: &str, pal: &Pal) -> f32 {
    let w = keycap_width(ui, label);
    let rect = Rect::from_min_size(pos, vec2(w, 24.0));
    ui.painter().rect(
        rect,
        round(6.0),
        pal.fill,
        Stroke::new(1.0, pal.line),
        egui::StrokeKind::Inside,
    );
    // Subtle bottom bevel for tactile keycap depth.
    ui.painter().hline(
        (rect.left() + 4.0)..=(rect.right() - 4.0),
        rect.bottom() - 1.5,
        Stroke::new(1.0, mix(pal.line, Color32::BLACK, 0.25)),
    );
    ui.painter().text(
        rect.center() - vec2(0.0, 0.5),
        Align2::CENTER_CENTER,
        label,
        medium(12.0),
        pal.text,
    );
    w
}

/// A sign between two keys, with its middle at `at`.
fn between_keys(ui: &Ui, at: egui::Pos2, sign: &str, size: f32, pal: &Pal) {
    ui.painter()
        .text(at, Align2::CENTER_CENTER, sign, regular(size), pal.sub);
}

/// How wide keys that are held together are, with a + of this width between them.
fn combo_width<S: AsRef<str>>(ui: &Ui, keys: &[S], plus: f32) -> f32 {
    let caps = keys.iter().map(|k| keycap_width(ui, k.as_ref()));
    caps.sum::<f32>() + plus * keys.len().saturating_sub(1) as f32
}

/// Draws them; `at` is the middle of their left edge.
fn combo_at<S: AsRef<str>>(ui: &Ui, at: egui::Pos2, keys: &[S], plus: f32, pal: &Pal) {
    let mut x = at.x;
    for (i, key) in keys.iter().enumerate() {
        if i > 0 {
            between_keys(ui, pos2(x + plus / 2.0, at.y), "+", 11.5, pal);
            x += plus;
        }
        x += keycap_at(ui, pos2(x, at.y - 12.0), key.as_ref(), pal);
    }
}

/// What was pressed on a `keys_row`.
pub enum KeyPress {
    /// Replace this combination.
    Change(String),
    /// One more for the same thing.
    Add,
    Remove(String),
    Reset,
}

/// A shortcut: what it does, and its keys. A press on them asks for new ones.
pub fn keys_row(
    ui: &mut Ui,
    label: &str,
    combos: &[String],
    waiting: Option<Option<&str>>,
    changed: bool,
    pal: &Pal,
) -> Option<KeyPress> {
    const WAIT: &str = "Press the new keys…";
    let plus = 14.0;
    let wide = |ui: &Ui, combo: &str| combo_width(ui, &crate::keys::caps(combo), plus);
    let wait_w = keycap_width(ui, WAIT);
    let is_waiting = |c: Option<&str>| waiting == Some(c);
    let mut total: f32 = combos
        .iter()
        .map(|c| if is_waiting(Some(c)) { wait_w } else { wide(ui, c) } + 10.0)
        .sum();
    total += if is_waiting(None) { wait_w } else { 24.0 };
    if changed {
        total += 28.0;
    }
    let (r, at) = lay_row(ui, label, "".into(), vec2(total, 28.0), pal);
    let over = ui.rect_contains_pointer(r);
    let mut out = None;
    let mut x = at.left();
    let y = at.center().y - 12.0;
    let small = |ui: &Ui, x: f32, ic: MaterialIcon, tip: &str, shown: bool| -> bool {
        let c = pos2(x + 12.0, at.center().y);
        let b = hit(
            ui,
            Rect::from_center_size(c, Vec2::splat(24.0)),
            (label, tip),
        )
        .button(&format!("{label}: {tip}"));
        let t = motion::hover(ui, b.id.with("row"), shown || b.hovered());
        let h = motion::hover(ui, b.id, b.hovered());
        icon(
            ui.painter(),
            c,
            ic,
            17.0,
            mix(pal.sub, pal.text, h).gamma_multiply(0.35 + 0.65 * t),
        );
        b.on_hover_text(tip).clicked()
    };
    if changed {
        if small(ui, x, ICON_RESTART_ALT, "Back to the usual keys", over) {
            out = Some(KeyPress::Reset);
        }
        x += 28.0;
    }
    let blink = |ui: &Ui, x: f32| {
        keycap_at(ui, pos2(x, y), WAIT, pal);
        let t = (ui.input(|i| i.time) * 3.0).sin() as f32 * 0.5 + 0.5;
        ui.painter().rect_stroke(
            Rect::from_min_size(pos2(x, y), vec2(wait_w, 24.0)),
            round(6.0),
            Stroke::new(1.5, pal.link.gamma_multiply(0.4 + 0.6 * t)),
            egui::StrokeKind::Outside,
        );
        ui.ctx().request_repaint();
    };
    for combo in combos {
        if is_waiting(Some(combo)) {
            blink(ui, x);
            x += wait_w + 10.0;
            continue;
        }
        let w = wide(ui, combo);
        let b = hit(
            ui,
            Rect::from_min_size(pos2(x, y), vec2(w, 24.0)),
            (label, "key", combo),
        );
        let caps = crate::keys::caps(combo);
        let b = b.button(&format!("{label}: {}", caps.join(" + ")));
        combo_at(ui, pos2(x, at.center().y), &caps, plus, pal);
        let t = motion::hover(ui, b.id, b.hovered());
        ui.painter().rect_stroke(
            Rect::from_min_size(pos2(x, y), vec2(w, 24.0)).expand(2.0),
            round(8.0),
            Stroke::new(1.5, pal.link.gamma_multiply(t)),
            egui::StrokeKind::Outside,
        );
        if b.clicked() {
            out = Some(KeyPress::Change(combo.clone()));
        } else if b.secondary_clicked()
            || (b.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Delete)))
        {
            out = Some(KeyPress::Remove(combo.clone()));
        }
        b.on_hover_text("Click to change, right-click or Delete to remove");
        x += w + 10.0;
    }
    if is_waiting(None) {
        blink(ui, x);
    } else if small(ui, x, ICON_ADD, "Add a key", over) {
        out = Some(KeyPress::Add);
    }
    out
}

pub fn shortcut_row(ui: &mut Ui, label: &str, combos: &[&[&str]], pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
    let plus = text_width(ui, "+", regular(11.5)) + 8.0;
    let or = text_width(ui, "/", regular(12.0)) + 12.0;
    let widths: Vec<f32> = combos.iter().map(|c| combo_width(ui, c, plus)).collect();
    let total_w = widths.iter().sum::<f32>() + or * combos.len().saturating_sub(1) as f32;
    let tw = (r.width() - total_w - 16.0).max(80.0);
    let look = spec(regular(14.0), pal.text, tw, 2, 19.0);
    let g = galley(ui.painter(), label, &look);
    let top = pos2(r.left(), r.center().y - g.size().y / 2.0);
    ui.painter().galley(top, g, pal.text);

    let mut x = r.right() - total_w;
    for (i, (combo, w)) in combos.iter().zip(&widths).enumerate() {
        if i > 0 {
            between_keys(ui, pos2(x + or / 2.0, r.center().y), "/", 12.0, pal);
            x += or;
        }
        combo_at(ui, pos2(x, r.center().y), combo, plus, pal);
        x += w;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_moves_below_the_words_and_stays_inside_the_row() {
        let control = vec2(CONTROL_W, CONTROL_H);
        let beside = spots(600.0, 38.0, control, false);
        assert_eq!(
            beside.control.x + control.x,
            600.0,
            "ends at the right edge"
        );
        assert_eq!(beside.height, 54.0);
        // Words and control share their middle.
        let middle = beside.height / 2.0;
        assert_eq!(beside.words + 38.0 / 2.0, middle);
        assert_eq!(beside.control.y + control.y / 2.0, middle);
        // Even a row with one short word is as high as the others.
        assert_eq!(spots(600.0, 20.0, vec2(26.0, 20.0), false).height, ROW_H);

        let below = spots(200.0, 38.0, control, true);
        assert_eq!(below.control.x, 0.0);
        assert!(below.control.y >= below.words + 38.0);
        assert!(below.height >= below.control.y + control.y);
    }

    #[test]
    fn a_slider_only_stops_on_its_steps_and_never_leaves_its_ends() {
        assert_eq!(snapped(0.61, 0.0, 1.0, 0.25), 0.5);
        assert_eq!(snapped(0.63, 0.0, 1.0, 0.25), 0.75);
        // Steps count from the start, not from 0.
        assert_eq!(snapped(12.4, 5.0, 25.0, 5.0), 10.0);
        // The last step may lie behind the end.
        assert_eq!(snapped(10.0, 0.0, 10.0, 3.0), 9.0);
        assert_eq!(snapped(10.0, 0.0, 10.0, 6.0), 10.0);
        assert_eq!(snapped(0.123, 0.0, 1.0, 0.0), 0.123);
        assert_eq!(snapped(-3.0, 0.0, 1.0, 0.0), 0.0);
        assert_eq!(snapped(3.0, 0.0, 1.0, 0.0), 1.0);
    }

    #[test]
    fn a_language_from_an_older_version_can_still_be_chosen() {
        let (all, on) = languages(None, "de");
        assert_eq!((all.len(), all[on]), (LANGS.len(), ("de", "German")));
        let (all, on) = languages(Some("Any"), "");
        assert_eq!((all.len(), all[on]), (LANGS.len() + 1, ("", "Any")));
        let (all, on) = languages(Some("Any"), "tlh");
        assert_eq!((all.len(), all[on]), (LANGS.len() + 2, ("tlh", "tlh")));
        // Nothing is chosen and nothing is offered for it: the first one is shown.
        for own in ["", "  "] {
            let (all, on) = languages(None, own);
            assert_eq!((all.len(), on), (LANGS.len(), 0));
        }
    }

    #[test]
    fn every_way_to_treat_a_segment_comes_back_from_its_place() {
        for mode in 0..3 {
            assert_eq!(turned(turned(mode)), mode);
        }
        assert_eq!(turned(2), 0, "skipping comes first");
        // A number nobody knows, from an edited file.
        assert_eq!(turned(200), 0);
    }

    #[test]
    fn a_sign_is_seen_on_dark_and_light_colours() {
        assert_eq!(ink_on(Color32::BLACK), Color32::WHITE);
        assert_eq!(ink_on(Color32::WHITE), Color32::BLACK);
        // Yellow is light and blue is dark, though both have one full colour or more.
        assert_eq!(ink_on(Color32::from_rgb(255, 255, 0)), Color32::BLACK);
        assert_eq!(ink_on(Color32::from_rgb(0, 0, 255)), Color32::WHITE);
    }

    #[test]
    fn theme_tiles_fit_beside_each_other() {
        for width in [286.0, 300.0, 600.0, 1100.0] {
            let (cols, tile) = tiles(width, 14.0);
            let all = tile * cols as f32 + 14.0 * (cols - 1) as f32;
            assert!(all <= width + 0.01, "{width}: {cols} of {tile}");
            assert!((136.0..=190.0).contains(&tile), "{width}: {tile}");
        }
        // Two at least, however narrow it is.
        assert_eq!(tiles(100.0, 14.0).0, 2);
    }

    #[test]
    fn a_field_gets_narrower_before_it_moves_below_its_label() {
        assert_eq!(field_room(900.0, 80.0), 300.0);
        assert_eq!(field_room(400.0, 80.0), 229.0);
        assert_eq!(field_room(341.0, 80.0), 170.0);
        // Below its label it has the whole row.
        assert_eq!(field_room(340.0, 80.0), 300.0);
        assert_eq!(field_room(250.0, 80.0), 250.0);
        assert_eq!(field_room(400.0, 220.0), 300.0);
    }

    #[test]
    fn a_row_that_was_looked_for_shines_and_then_fades() {
        assert_eq!(shine(0.0), 0.22);
        assert_eq!(shine(0.9), 0.22);
        assert!(shine(1.4) > 0.0 && shine(1.4) < 0.22);
        assert_eq!(shine(1.8), 0.0);
        assert_eq!(shine(60.0), 0.0);
    }

    #[test]
    fn words_beside_a_switch_leave_it_its_room() {
        assert_eq!(beside_switch(400.0), 340.0);
        assert_eq!(beside_switch(20.0), 80.0, "never too narrow to be read");
    }
}
