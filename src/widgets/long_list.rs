//! Long lists: what is far from the screen isn't drawn, it only takes up its room.

use super::*;

/// How far beyond the edges of the screen things are still there, so that Tab finds the next one.
const MARGIN: f32 = 200.0;

/// Goes through the things of a list that stand below each other and are `heights` tall. `draw`
/// draws one, and gives what the keyboard can choose of it.
///
/// Whatever could be seen or chosen next is drawn: all near the screen, the first and the last
/// (Tab comes in from both ends), and what is chosen with those beside it, wherever that is.
pub fn long_list(
    ui: &mut Ui,
    heights: &[f32],
    mut draw: impl FnMut(&mut Ui, usize) -> Option<Response>,
) {
    let memory = ui.scope_id().with("chosen-in-list");
    let chosen: Option<usize> = ui.data(|d| d.get_temp(memory)).flatten();
    // A screen reader reads the whole list.
    let all = ui
        .ctx()
        .accesskit_node_builder(ui.unique_id(), |_| ())
        .is_some();
    let view = ui.clip_rect().y_range().expand(MARGIN);
    let ends = heights.len().saturating_sub(2);
    let (mut y, mut room, mut now) = (ui.cursor().top(), 0.0, None);
    for (i, h) in heights.iter().enumerate() {
        let near = y + h >= view.min && y <= view.max;
        let beside = chosen.is_some_and(|c| c.abs_diff(i) <= 2);
        y += h;
        if !(all || near || beside || i < 2 || i >= ends) {
            room += h;
            continue;
        }
        if room > 0.0 {
            ui.add_space(room);
            room = 0.0;
        }
        if draw(ui, i).is_some_and(|r| r.has_focus()) {
            now = Some(i);
        }
    }
    if now != chosen {
        ui.data_mut(|d| d.insert_temp(memory, now));
    }
}
