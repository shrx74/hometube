//! What plays next: the queue, playlists and the card that counts down.

use super::player::WHITE;
use super::Mode;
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

impl App {
    pub(super) fn up_next(&self) -> Option<Video> {
        let w = self.playing.watch.as_ref()?;
        if !w.queue.is_empty() {
            return w.queue.get(w.queue_at + 1).cloned();
        }
        // Autoplay leaves out what the person asked not to see.
        w.details
            .ready()?
            .related
            .iter()
            .find(|v| !self.store.is_blocked_video(v))
            .cloned()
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
                if w.queue.is_empty() {
                    w.queue = vec![w.video.clone()];
                    w.queue_title = "Queue".into();
                    w.queue_at = 0;
                }
                if !w.queue.iter().any(|x| x.id == v.id) {
                    w.queue.push(v);
                }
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
        let left = (UP_NEXT_SECONDS - (now - began)).ceil().max(0.0);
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
        let list_h = (w.queue.len() as f32 * 64.0).min(380.0);
        let (area, _) = ui.allocate_exact_size(vec2(width, 72.0 + list_h), Sense::hover());
        ui.painter().rect(
            area,
            round(12.0),
            pal.bg,
            Stroke::new(1.0, pal.line),
            egui::StrokeKind::Inside,
        );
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
        text(
            ui.painter(),
            area.min + vec2(16.0, 10.0),
            &w.queue_title,
            spec(bold(18.0), pal.text, width - 148.0, 1, 24.0),
        );
        text(
            ui.painter(),
            area.min + vec2(16.0, 36.0),
            &format!("{} / {}", w.queue_at + 1, w.queue.len()),
            spec(regular(12.0), pal.sub, width - 148.0, 1, 18.0),
        );
        if icon_button(
            ui,
            pos2(area.right() - 108.0, area.top() + 32.0),
            ICON_SHUFFLE,
            &pal,
            "Shuffle remaining",
        )
        .clicked()
        {
            let start = (w.queue_at + 1).min(w.queue.len());
            if w.queue.len() > start + 1 {
                let mut s = now_ms() as u64 | 1;
                for i in (start + 1..w.queue.len()).rev() {
                    s ^= s << 13;
                    s ^= s >> 7;
                    s ^= s << 17;
                    let j = start + (s as usize % (i - start + 1));
                    w.queue.swap(i, j);
                }
            }
        }
        if icon_button(
            ui,
            pos2(area.right() - 68.0, area.top() + 32.0),
            ICON_PLAYLIST_ADD.outlined(),
            &pal,
            "Save queue as playlist",
        )
        .clicked()
        {
            cx.acts.push(Act::SaveQueueAsPlaylist(
                w.queue_title.clone(),
                w.queue.clone(),
            ));
        }
        if icon_button(
            ui,
            pos2(area.right() - 28.0, area.top() + 32.0),
            ICON_CLOSE,
            &pal,
            "Close the queue",
        )
        .clicked()
        {
            w.queue.clear();
            w.queue_at = 0;
            return;
        }
        let list = Rect::from_min_max(
            pos2(area.left() + 1.0, area.top() + 68.0),
            pos2(area.right() - 1.0, area.bottom() - 4.0),
        );
        let mut c = ui.new_child(UiBuilder::new().max_rect(list).id_salt("queue"));
        let mut chosen = None;
        let mut remove_idx: Option<usize> = None;
        let mut swap_pair: Option<(usize, usize)> = None;
        let qlen = w.queue.len();
        egui::ScrollArea::vertical()
            .id_salt("queue-scroll")
            .auto_shrink(false)
            .show(&mut c, |ui| {
                for (i, v) in w.queue.iter().enumerate() {
                    let (r, resp) =
                        ui.allocate_exact_size(vec2(list.width(), 64.0), Sense::click());
                    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                    if !ui.is_rect_visible(r) {
                        continue;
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
                    let pic = Rect::from_min_size(
                        pos2(r.left() + 32.0, r.top() + 4.0),
                        vec2(100.0, 56.0),
                    );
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
                    if h < 20.0 {
                        text(
                            ui.painter(),
                            pos2(x, r.top() + 26.0),
                            &v.author,
                            spec(regular(12.0), pal.sub, text_w, 1, 18.0),
                        );
                    }
                    let mut btn_hit = false;
                    if over {
                        let small_btn = |ui: &Ui,
                                         center: egui::Pos2,
                                         ic: MaterialIcon,
                                         salt: (&str, usize),
                                         tip: &str|
                         -> bool {
                            let br = Rect::from_center_size(center, Vec2::splat(22.0));
                            let hr = hit(ui, br, salt).on_hover_text(tip);
                            {
                                let t = motion::hover(ui, hr.id, hr.hovered());
                                ui.painter().circle_filled(
                                    center,
                                    11.0,
                                    pal.fill.gamma_multiply(t),
                                );
                            }
                            icon(ui.painter(), center, ic, 16.0, pal.text);
                            hr.clicked()
                        };
                        if i > 0
                            && small_btn(
                                ui,
                                pos2(r.right() - 56.0, r.center().y),
                                ICON_ARROW_UPWARD,
                                ("qup", i),
                                "Move up",
                            )
                        {
                            swap_pair = Some((i, i - 1));
                            btn_hit = true;
                        }
                        if i + 1 < qlen
                            && small_btn(
                                ui,
                                pos2(r.right() - 36.0, r.center().y),
                                ICON_ARROW_DOWNWARD,
                                ("qdn", i),
                                "Move down",
                            )
                        {
                            swap_pair = Some((i, i + 1));
                            btn_hit = true;
                        }
                        // What is playing stays, or "next" would skip the video after it.
                        if !on
                            && small_btn(
                                ui,
                                pos2(r.right() - 16.0, r.center().y),
                                ICON_CLOSE,
                                ("qrm", i),
                                "Remove from queue",
                            )
                        {
                            remove_idx = Some(i);
                            btn_hit = true;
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
                    } else if resp.clicked() && !btn_hit {
                        chosen = Some(v.clone());
                    }
                }
            });
        if let Some((a, b)) = swap_pair {
            w.queue.swap(a, b);
            if w.queue_at == a {
                w.queue_at = b;
            } else if w.queue_at == b {
                w.queue_at = a;
            }
        }
        if let Some(idx) = remove_idx {
            w.queue.remove(idx);
            if idx < w.queue_at {
                w.queue_at = w.queue_at.saturating_sub(1);
            } else if w.queue_at >= w.queue.len() && !w.queue.is_empty() {
                w.queue_at = w.queue.len() - 1;
            }
        }
        ui.add_space(24.0);
        if let Some(v) = chosen {
            self.play_from_queue(v);
        }
    }
}
