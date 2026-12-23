//! What plays next: the queue, playlists and the card that counts down.

use super::player::WHITE;
use super::{Mode, Watch};
use crate::api::*;
use crate::app::{cx, App};
use crate::motion;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

pub(super) const UP_NEXT_SECONDS: f64 = 6.0;

/// The card that counts down: the whole seconds left until the next video starts.
fn seconds_left(began: f64, now: f64) -> f64 {
    (UP_NEXT_SECONDS - (now - began)).ceil().max(0.0)
}

/// What was pressed on a video in the queue.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Press {
    Play,
    Up,
    Down,
    Remove,
}

/// The small buttons on a video in the queue, from left to right.
fn row_buttons(i: usize, at: usize, len: usize) -> impl Iterator<Item = Press> {
    [
        (i > 0, Press::Up),
        (i + 1 < len, Press::Down),
        // What is playing stays, or "next" would skip the video after it.
        (i != at, Press::Remove),
    ]
    .into_iter()
    .filter_map(|(there, press)| there.then_some(press))
}

impl Watch {
    /// The video after this one: from the queue, or else the first related one that isn't `blocked`.
    fn following(&self, blocked: impl Fn(&Video) -> bool) -> Option<&Video> {
        if !self.queue.is_empty() {
            return self.queue.get(self.queue_at + 1);
        }
        self.details.ready()?.related.iter().find(|v| !blocked(v))
    }

    /// Adds a video at the end, unless it is there already. The first one brings what is playing.
    fn add_to_queue(&mut self, v: Video) {
        if self.queue.is_empty() {
            self.queue = vec![self.video.clone()];
            self.queue_title = "Queue".into();
            self.queue_at = 0;
        }
        if !self.queue.iter().any(|x| x.id == v.id) {
            self.queue.push(v);
        }
    }

    /// Mixes what comes after the video that is playing.
    fn shuffle_rest(&mut self, seed: u64) {
        let start = (self.queue_at + 1).min(self.queue.len());
        shuffle(&mut self.queue[start..], seed);
    }

    /// Lets two videos in the queue trade places; what is playing stays what is playing.
    fn trade_places(&mut self, a: usize, b: usize) {
        self.queue.swap(a, b);
        if self.queue_at == a {
            self.queue_at = b;
        } else if self.queue_at == b {
            self.queue_at = a;
        }
    }

    fn remove_from_queue(&mut self, i: usize) {
        self.queue.remove(i);
        if i < self.queue_at {
            self.queue_at -= 1;
        } else if self.queue_at >= self.queue.len() {
            self.queue_at = self.queue.len().saturating_sub(1);
        }
        // With only what is playing left there is no queue, and related videos follow again.
        if self.queue.len() < 2 {
            self.queue.clear();
            self.queue_at = 0;
        }
    }
}

impl App {
    pub(super) fn up_next(&self) -> Option<Video> {
        let w = self.playing.watch.as_ref()?;
        let blocked = self.store.blocked();
        w.following(|v| blocked.has(v)).cloned()
    }

    pub fn play_next(&mut self) {
        let Some(next) = self.up_next() else { return };
        self.play_from_queue(next);
    }

    fn play_from_queue(&mut self, video: Video) {
        let (queue, title) = match &self.playing.watch {
            Some(w) if w.queue.iter().any(|v| v.id == video.id) => {
                (w.queue.clone(), w.queue_title.clone())
            }
            _ => (Vec::new(), String::new()),
        };
        self.acts.push(Act::Play {
            video,
            queue,
            title,
            start: None,
        });
    }

    pub fn play_previous(&mut self) {
        if let Some(w) = &self.playing.watch {
            if w.queue_at > 0 {
                if let Some(v) = w.queue.get(w.queue_at - 1).cloned() {
                    self.play_from_queue(v);
                }
            }
        }
    }

    pub fn enqueue(&mut self, v: Video) {
        match &mut self.playing.watch {
            Some(w) => {
                w.add_to_queue(v);
                self.toast("Added to queue");
            }
            None => self.acts.push(play(&v)),
        }
    }

    pub(super) fn up_next_card(&mut self, ui: &mut Ui, rect: Rect, now: f64, mode: Mode) {
        let auto = self.store.data.settings.autoplay
            || self
                .playing
                .watch
                .as_ref()
                .is_some_and(|w| !w.queue.is_empty());
        if !auto || mode == Mode::Mini {
            return;
        }
        let Some(next) = self.up_next() else { return };
        let began = self
            .playing
            .watch
            .as_ref()
            .and_then(|w| w.ended_at)
            .unwrap_or(now);
        let corners = round(if mode == Mode::Full { 0.0 } else { 12.0 });
        ui.painter()
            .rect_filled(rect, corners, Color32::from_black_alpha(200));
        let left = seconds_left(began, now);
        let c = rect.center();
        ui.painter().text(
            c - vec2(0.0, 116.0),
            Align2::CENTER_CENTER,
            format!("Up next in {left:.0}"),
            regular(16.0),
            Color32::from_gray(200),
        );
        let pic = Rect::from_center_size(c - vec2(0.0, 32.0), vec2(214.0, 120.0));
        thumb(ui, &mut cx!(self), pic, &next, 8.0);
        let g = galley(
            ui.painter(),
            &next.title,
            &spec(medium(16.0), WHITE, rect.width() * 0.7, 1, 22.0),
        );
        ui.painter()
            .galley(pos2(c.x - g.size().x / 2.0, c.y + 40.0), g, WHITE);
        let dark = Pal::new(true);
        let (a, b) = (
            pill_width(ui, false, "Cancel"),
            pill_width(ui, false, "Play now"),
        );
        let x = c.x - (a + b + 12.0) / 2.0;
        if pill(ui, pos2(x, c.y + 76.0), None, "Cancel", Tone::Soft, &dark).clicked() {
            if let Some(w) = &mut self.playing.watch {
                w.stay = true;
            }
        }
        if pill(
            ui,
            pos2(x + a + 12.0, c.y + 76.0),
            None,
            "Play now",
            Tone::Strong,
            &dark,
        )
        .clicked()
        {
            self.play_from_queue(next);
        }
    }

    pub(super) fn queue_panel(&mut self, ui: &mut Ui) {
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        if w.queue.len() < 2 {
            return;
        }
        let cx = &mut cx!(self);
        let pal = cx.pal;
        let width = ui.available_width();
        let list_h = (w.queue.len() as f32 * ROW).min(380.0);
        let (area, _) = ui.allocate_exact_size(vec2(width, 72.0 + list_h), Sense::hover());
        ui.painter().rect(
            area,
            round(12.0),
            pal.bg,
            Stroke::new(1.0, pal.line),
            egui::StrokeKind::Inside,
        );
        if queue_head(ui, cx, area, w) {
            w.queue.clear();
            w.queue_at = 0;
            return;
        }
        let list = Rect::from_min_max(
            pos2(area.left() + 1.0, area.top() + 68.0),
            pos2(area.right() - 1.0, area.bottom() - 4.0),
        );
        let mut c = ui.new_child(UiBuilder::new().max_rect(list).id_salt("queue"));
        let mut pressed = None;
        egui::ScrollArea::vertical()
            .id_salt("queue-scroll")
            .auto_shrink(false)
            .show(&mut c, |ui| {
                for i in 0..w.queue.len() {
                    if let Some(press) = queue_row(ui, cx, list.width(), w, i) {
                        pressed = Some((i, press));
                    }
                }
            });
        let mut chosen = None;
        match pressed {
            Some((i, Press::Play)) => chosen = w.queue.get(i).cloned(),
            Some((i, Press::Up)) => w.trade_places(i, i - 1),
            Some((i, Press::Down)) => w.trade_places(i, i + 1),
            Some((i, Press::Remove)) => w.remove_from_queue(i),
            None => {}
        }
        ui.add_space(24.0);
        if let Some(v) = chosen {
            self.play_from_queue(v);
        }
    }
}

/// The height of one video in the queue.
const ROW: f32 = 64.0;

/// The queue's name and its buttons; true when it was closed.
fn queue_head(ui: &Ui, cx: &mut Cx, area: Rect, w: &mut Watch) -> bool {
    let pal = cx.pal;
    let mut top = area;
    top.set_height(64.0);
    ui.painter().rect_filled(
        top.shrink(1.0),
        egui::CornerRadius {
            nw: 12,
            ne: 12,
            sw: 0,
            se: 0,
        },
        pal.fill,
    );
    let text_w = area.width() - 148.0;
    text(
        ui.painter(),
        area.min + vec2(16.0, 10.0),
        &w.queue_title,
        spec(bold(18.0), pal.text, text_w, 1, 24.0),
    );
    text(
        ui.painter(),
        area.min + vec2(16.0, 36.0),
        &format!("{} / {}", w.queue_at + 1, w.queue.len()),
        spec(regular(12.0), pal.sub, text_w, 1, 18.0),
    );
    let button = |from_right: f32, ic: MaterialIcon, tip: &str| {
        let center = pos2(area.right() - from_right, area.top() + 32.0);
        icon_button(ui, center, ic, &pal, tip).clicked()
    };
    if button(108.0, ICON_SHUFFLE, "Shuffle remaining") {
        w.shuffle_rest(now_ms() as u64);
    }
    if button(68.0, ICON_PLAYLIST_ADD.outlined(), "Save queue as playlist") {
        cx.acts.push(Act::SaveQueueAsPlaylist(
            w.queue_title.clone(),
            w.queue.clone(),
        ));
    }
    button(28.0, ICON_CLOSE, "Close the queue")
}

/// One video in the queue, and what was pressed on it.
fn queue_row(ui: &mut Ui, cx: &mut Cx, width: f32, w: &Watch, i: usize) -> Option<Press> {
    let v = w.queue.get(i)?;
    let pal = cx.pal;
    let (r, resp) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .choice(i == w.queue_at, &v.title);
    if !ui.is_rect_visible(r) {
        return None;
    }
    let on = i == w.queue_at;
    let over = r.contains(ui.ctx().pointer_hover_pos().unwrap_or(pos2(-1.0, -1.0)));
    if on || over {
        ui.painter()
            .rect_filled(r, 0, if on { pal.fill } else { pal.fill_hover });
    }
    let c = pos2(r.left() + 16.0, r.center().y);
    if on {
        icon(ui.painter(), c, ICON_PLAY_ARROW, 14.0, pal.text);
    } else {
        ui.painter()
            .text(c, Align2::CENTER_CENTER, i + 1, regular(12.0), pal.sub);
    }
    let pic = Rect::from_min_size(pos2(r.left() + 32.0, r.top() + 4.0), vec2(100.0, 56.0));
    thumb(ui, cx, pic, v, 8.0);
    let x = pic.right() + 8.0;
    let right_pad = if over { 74.0 } else { 10.0 };
    let text_w = (r.right() - x - right_pad).max(40.0);
    let h = text(
        ui.painter(),
        pos2(x, r.top() + 4.0),
        &v.title,
        spec(medium(14.0), pal.text, text_w, 2, 18.0),
    )
    .y;
    // The name only fits under a title of one line.
    if h < 20.0 {
        text(
            ui.painter(),
            pos2(x, r.top() + 26.0),
            &v.author,
            spec(regular(12.0), pal.sub, text_w, 1, 18.0),
        );
    }
    let mut pressed = None;
    if over {
        for press in row_buttons(i, w.queue_at, w.queue.len()) {
            if small_button(ui, &pal, r, i, press) {
                pressed = Some(press);
            }
        }
    }
    if resp.middle_clicked() {
        let act = Act::Play {
            video: v.clone(),
            queue: w.queue.clone(),
            title: w.queue_title.clone(),
            start: None,
        };
        cx.acts.push(Act::InTab(Box::new(act), v.title.clone()));
    } else if resp.clicked() && pressed.is_none() {
        pressed = Some(Press::Play);
    }
    pressed
}

/// A small round button at the right end of the row `r`.
fn small_button(ui: &Ui, pal: &Pal, r: Rect, i: usize, what: Press) -> bool {
    let (from_right, ic, salt, tip) = match what {
        Press::Up => (56.0, ICON_ARROW_UPWARD, "qup", "Move up"),
        Press::Down => (36.0, ICON_ARROW_DOWNWARD, "qdn", "Move down"),
        Press::Remove => (16.0, ICON_CLOSE, "qrm", "Remove from queue"),
        // For that there is the row itself.
        Press::Play => return false,
    };
    let center = pos2(r.right() - from_right, r.center().y);
    let br = Rect::from_center_size(center, Vec2::splat(22.0));
    let hr = hit(ui, br, (salt, i)).button(tip).on_hover_text(tip);
    let t = motion::hover(ui, hr.id, hr.hovered());
    ui.painter()
        .circle_filled(center, 11.0, pal.fill.gamma_multiply(t));
    icon(ui.painter(), center, ic, 16.0, pal.text);
    hr.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str) -> Video {
        Video {
            id: id.into(),
            ..Default::default()
        }
    }

    /// A video that plays at `at` in a queue of the given ids.
    fn playing(ids: &str, at: usize) -> Watch {
        let queue: Vec<Video> = ids.split_whitespace().map(video).collect();
        Watch {
            video: queue.get(at).cloned().unwrap_or_default(),
            queue,
            queue_at: at,
            ..Default::default()
        }
    }

    fn ids(w: &Watch) -> String {
        let all: Vec<&str> = w.queue.iter().map(|v| v.id.as_str()).collect();
        all.join(" ")
    }

    fn now_playing(w: &Watch) -> &str {
        &w.queue[w.queue_at].id
    }

    #[test]
    fn the_queue_goes_before_related_videos_also_at_its_end() {
        let related = Load::Ready(Details {
            related: vec![video("hidden"), video("fine")],
            ..Default::default()
        });
        let mut w = playing("a b", 0);
        w.details = related;
        let next = |w: &Watch| w.following(|v| v.id == "hidden").map(|v| v.id.clone());
        assert_eq!(next(&w).as_deref(), Some("b"));
        w.queue_at = 1;
        assert_eq!(next(&w), None);
        w.queue.clear();
        assert_eq!(next(&w).as_deref(), Some("fine"));
        w.details = Load::Idle;
        assert_eq!(next(&w), None);
    }

    #[test]
    fn the_first_video_added_brings_what_is_playing() {
        let mut w = playing("", 0);
        w.video = video("now");
        w.queue_at = 7;
        w.add_to_queue(video("a"));
        assert_eq!((ids(&w).as_str(), w.queue_at), ("now a", 0));
        assert_eq!(w.queue_title, "Queue");
        // Nothing twice, not even what is playing.
        w.add_to_queue(video("a"));
        w.add_to_queue(video("now"));
        assert_eq!(ids(&w), "now a");
    }

    #[test]
    fn shuffling_leaves_what_was_played_and_loses_nothing() {
        for seed in 0..50 {
            let mut w = playing("a b c d e f", 2);
            w.shuffle_rest(seed);
            assert!(ids(&w).starts_with("a b c "), "{}", ids(&w));
            let mut rest: Vec<&str> = w.queue[3..].iter().map(|v| v.id.as_str()).collect();
            rest.sort();
            assert_eq!(rest, ["d", "e", "f"]);
        }
        let mut orders = std::collections::HashSet::new();
        for seed in 0..50 {
            let mut w = playing("a b c d", 0);
            w.shuffle_rest(seed * 7919);
            orders.insert(ids(&w));
        }
        assert!(orders.len() > 3, "{orders:?}");
    }

    #[test]
    fn shuffling_at_the_end_does_nothing() {
        for (all, at) in [("a b", 0), ("a b", 1), ("a b", 9), ("", 0)] {
            let mut w = playing(all, at);
            w.shuffle_rest(5);
            assert_eq!(ids(&w), all);
        }
    }

    #[test]
    fn related_videos_follow_when_all_others_were_taken_out() {
        let mut w = playing("a b", 0);
        w.details = Load::Ready(Details {
            related: vec![video("fine")],
            ..Default::default()
        });
        w.remove_from_queue(1);
        assert_eq!(w.following(|_| false).map(|v| &*v.id), Some("fine"));
    }

    #[test]
    fn moving_and_removing_never_changes_what_is_playing() {
        for at in 0..4 {
            for i in 0..4 {
                let before = playing("a b c d", at);
                for press in row_buttons(i, at, 4) {
                    let mut w = playing("a b c d", at);
                    match press {
                        Press::Up => w.trade_places(i, i - 1),
                        Press::Down => w.trade_places(i, i + 1),
                        Press::Remove => w.remove_from_queue(i),
                        Press::Play => unreachable!(),
                    }
                    assert_ne!(ids(&w), ids(&before));
                    assert_eq!(now_playing(&w), before.video.id, "{press:?} {i} at {at}");
                }
            }
        }
    }

    #[test]
    fn a_row_only_has_the_buttons_that_can_work() {
        use Press::*;
        let on = |i, at, len| row_buttons(i, at, len).collect::<Vec<_>>();
        assert_eq!(on(0, 1, 3), [Down, Remove]);
        assert_eq!(on(1, 1, 3), [Up, Down]);
        assert_eq!(on(2, 1, 3), [Up, Remove]);
    }

    #[test]
    fn the_countdown_ends_at_zero() {
        assert_eq!(seconds_left(10.0, 10.0), 6.0);
        assert_eq!(seconds_left(10.0, 10.1), 6.0);
        assert_eq!(seconds_left(10.0, 15.5), 1.0);
        assert_eq!(seconds_left(10.0, 99.0), 0.0);
    }
}
