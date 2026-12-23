//! Buttons, chips and switches.

use super::*;

/// A round button with just an icon.
pub fn icon_button(ui: &Ui, center: Pos2, ic: MaterialIcon, pal: &Pal, tip: &str) -> Response {
    let rect = Rect::from_center_size(center, Vec2::splat(40.0));
    let r = hit_one_of(ui, rect, ("icon", tip));
    let t = motion::hover(ui, r.id, r.hovered() || r.is_pointer_button_down_on());
    if t > 0.0 {
        ui.painter()
            .circle_filled(center, 17.0 + 3.0 * t, pal.fill_hover.gamma_multiply(t));
    }
    let press = motion::hover(ui, r.id.with("press"), r.is_pointer_button_down_on());
    icon(ui.painter(), center, ic, 24.0 - 2.0 * press, pal.text);
    if tip.is_empty() {
        r
    } else {
        r.on_hover_text(tip)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Soft,
    Strong,
    Plain,
    /// For things that delete.
    Danger,
}

/// A pill button: icon, label or both. `pos` is its top left corner; the height is 36.
pub fn pill(
    ui: &Ui,
    pos: Pos2,
    ic: Option<MaterialIcon>,
    label: &str,
    tone: Tone,
    pal: &Pal,
) -> Response {
    pill_shaped(ui, pos, ic, label, tone, pal, CornerRadius::same(18))
}

pub fn pill_width(ui: &Ui, has_icon: bool, label: &str) -> f32 {
    let text = if label.is_empty() {
        0.0
    } else {
        galley(
            ui.painter(),
            label,
            &spec(medium(14.0), Color32::WHITE, f32::INFINITY, 1, 20.0),
        )
        .size()
        .x
    };
    match (has_icon, label.is_empty()) {
        (true, true) => 36.0,
        (true, false) => 12.0 + 24.0 + 6.0 + text + 16.0,
        _ => 32.0 + text,
    }
}

pub fn pill_shaped(
    ui: &Ui,
    pos: Pos2,
    ic: Option<MaterialIcon>,
    label: &str,
    tone: Tone,
    pal: &Pal,
    corners: CornerRadius,
) -> Response {
    let width = pill_width(ui, ic.is_some(), label);
    let rect = Rect::from_min_size(pos, vec2(width, 36.0));
    let r = hit_one_of(ui, rect, ("pill", label));
    let t = motion::hover(ui, r.id, r.hovered());
    let (fill, ink) = match tone {
        Tone::Soft => (mix(pal.fill, pal.fill_hover, t), pal.text),
        Tone::Strong => (mix(pal.strong, pal.on_strong, t * 0.15), pal.on_strong),
        Tone::Plain => (pal.fill_hover.gamma_multiply(t), pal.text),
        Tone::Danger => {
            let red = if pal.dark {
                Color32::from_rgb(255, 120, 117)
            } else {
                Color32::from_rgb(196, 30, 32)
            };
            (red.gamma_multiply(0.13 + 0.10 * t), red)
        }
    };
    // Gives a little under the finger.
    let press = motion::hover(ui, r.id.with("press"), r.is_pointer_button_down_on());
    ui.painter()
        .rect_filled(rect.shrink(1.5 * press), corners, fill);
    let mut x = rect.left() + if label.is_empty() { 6.0 } else { 12.0 };
    if let Some(ic) = ic {
        icon(ui.painter(), pos2(x + 12.0, rect.center().y), ic, 22.0, ink);
        x += 30.0;
    } else {
        x += 4.0;
    }
    text(
        ui.painter(),
        pos2(x, rect.center().y - 10.0),
        label,
        spec(medium(14.0), ink, f32::INFINITY, 1, 20.0),
    );
    r
}

pub fn chip_width(ui: &Ui, label: &str) -> f32 {
    galley(
        ui.painter(),
        label,
        &spec(medium(14.0), Color32::WHITE, f32::INFINITY, 1, 20.0),
    )
    .size()
    .x + 24.0
}

pub fn chip(ui: &Ui, pos: Pos2, label: &str, on: bool, pal: &Pal) -> Response {
    let rect = Rect::from_min_size(pos, vec2(chip_width(ui, label), 32.0));
    let r = hit(ui, rect, ("chip", label));
    let t = motion::hover(ui, r.id, r.hovered());
    let sel = motion::hover(ui, r.id.with("on"), on);
    let fill = mix(mix(pal.fill, pal.fill_hover, t), pal.strong, sel);
    let ink = mix(pal.text, pal.on_strong, sel);
    let press = motion::hover(ui, r.id.with("press"), r.is_pointer_button_down_on());
    ui.painter()
        .rect_filled(rect.shrink(1.5 * press), round(8.0), fill);
    text(
        ui.painter(),
        pos2(rect.left() + 12.0, rect.center().y - 10.0),
        label,
        spec(medium(14.0), ink, f32::INFINITY, 1, 20.0),
    );
    r
}

/// A row of chips that wraps; returns the one that was pressed and the height used.
pub fn chips(
    ui: &Ui,
    pos: Pos2,
    width: f32,
    labels: &[String],
    on: usize,
    pal: &Pal,
) -> (Option<usize>, f32) {
    let (mut x, mut y) = (pos.x, pos.y);
    let mut pressed = None;
    for (i, l) in labels.iter().enumerate() {
        let w = chip_width(ui, l);
        if x + w > pos.x + width && x > pos.x {
            x = pos.x;
            y += 40.0;
        }
        if chip(ui, pos2(x, y), l, i == on, pal).clicked() {
            pressed = Some(i);
        }
        x += w + 12.0;
    }
    (pressed, y - pos.y + 32.0)
}

/// "Subscribe", and once that is done a menu for notifications and for leaving.
pub fn subscribe_button(ui: &Ui, cx: &mut Cx, pos: Pos2, sub: Sub) -> f32 {
    let pal = cx.pal;
    if !cx.store.is_sub(&sub.id) {
        let r = pill(ui, pos, None, "Subscribe", Tone::Strong, &pal);
        if r.clicked() && !sub.id.is_empty() {
            cx.acts.push(Act::Subscribe(sub));
        }
        return r.rect.width();
    }
    let quiet = cx.store.data.alerts.is_quiet(&sub.id);
    let ic = if quiet {
        ICON_NOTIFICATIONS_OFF
    } else {
        ICON_NOTIFICATIONS
    };
    let r = pill(ui, pos, Some(ic.outlined()), "Subscribed", Tone::Soft, &pal);
    dropdown(&r, 260.0, &pal, |ui| {
        let (ic, label) = if quiet {
            (ICON_NOTIFICATIONS, "Turn on notifications")
        } else {
            (ICON_NOTIFICATIONS_OFF, "Turn off notifications")
        };
        if menu_item(ui, Some(ic.outlined()), label, &pal) {
            cx.store.data.alerts.set_quiet(&sub.id, !quiet);
            cx.store.save_alerts();
        }
        if menu_item(ui, Some(ICON_PERSON_REMOVE.outlined()), "Unsubscribe", &pal) {
            cx.acts.push(Act::Subscribe(sub.clone()));
        }
    });
    r.rect.width()
}

/// Draws a switch; `over` is how much it is pointed at, 0 to 1.
pub fn paint_switch(ui: &Ui, rect: Rect, on: bool, id: Id, over: f32, pal: &Pal) {
    let t = motion::hover(ui, id.with("on"), on);
    let track = mix(mix(pal.fill_hover, pal.text, over * 0.08), pal.strong, t);
    ui.painter()
        .rect_filled(rect, round(rect.height() / 2.0), track);
    let rad = rect.height() / 2.0 - 3.0;
    let x = egui::lerp((rect.left() + rad + 3.0)..=(rect.right() - rad - 3.0), t);
    // The knob swells a little while pointed at.
    ui.painter().circle_filled(
        pos2(x, rect.center().y),
        rad + over,
        mix(pal.sub, pal.on_strong, t),
    );
}

/// An on/off switch in HomeTube's sleek YouTube style.
pub fn switch(ui: &Ui, rect: Rect, on: bool, id: Id, pal: &Pal) -> Response {
    let r = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let over = motion::hover(ui, id, r.hovered());
    paint_switch(ui, rect, on, id, over, pal);
    r
}
