//! The buttons under the picture and the seek bar.

use super::player::{glass, WHITE};
use super::{Menu, Mode};
use crate::app::App;
use crate::downloads;
use crate::motion;
use crate::mpv::Status;
use crate::sponsor::{community_chapters, Action};
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Rect, Sense, Stroke, Ui, Vec2};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

impl App {
    pub(super) fn controls(&mut self, ui: &mut Ui, rect: Rect, s: &Status, mode: Mode) {
        let ctx = ui.ctx().clone();
        let short = mode == Mode::Short;
        let big = mode == Mode::Full;
        // Shade at the bottom so white buttons read on bright pictures.
        let shade = Rect::from_min_max(
            pos2(rect.left(), rect.bottom() - 120.0),
            rect.right_bottom(),
        );
        self.moves.no_swipe_rects.push(shade);
        let mut mesh = egui::Mesh::default();
        let (top, low) = (Color32::TRANSPARENT, Color32::from_black_alpha(150));
        let a = ui.painter().opacity();
        let low = low.gamma_multiply(a);
        for (p, c) in [
            (shade.left_top(), top),
            (shade.right_top(), top),
            (shade.right_bottom() - vec2(0.0, 12.0), low),
            (shade.left_bottom() - vec2(0.0, 12.0), low),
        ] {
            mesh.colored_vertex(p, c);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(egui::Shape::mesh(mesh));
        let foot = if matches!(mode, Mode::Page | Mode::Short) {
            12
        } else {
            0
        };
        ui.painter().rect_filled(
            Rect::from_min_max(pos2(rect.left(), rect.bottom() - 12.0), rect.right_bottom()),
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: foot,
                se: foot,
            },
            Color32::from_black_alpha(150),
        );

        let pad = if big { 24.0 } else { 12.0 };
        let bar_y = rect.bottom() - if big { 72.0 } else { 58.0 };
        if s.dur > 0.0 {
            let bar = Rect::from_min_max(
                pos2(rect.left() + pad, bar_y - 2.0),
                pos2(rect.right() - pad, bar_y + 1.0),
            );
            self.seek_bar(ui, rect, bar, s);
        }

        // The time, or how far behind a livestream is; the short way for when there is no room.
        let live = self.playing.watch.as_ref().is_some_and(|w| w.video.live);
        let is_behind = live
            && self
                .playing
                .watch
                .as_ref()
                .is_some_and(|w| !w.live.following);
        let times = if !live {
            let now = clock(s.pos);
            [format!("{now} / {}", clock(s.dur)), now]
        } else if is_behind {
            let w = self.playing.watch.as_ref();
            let behind = w.map_or(0.0, |w| w.live.behind(self.clock(), s.pos));
            [format!("Live  -{}", clock(behind)), "Live".into()]
        } else {
            ["Live".into(), "Live".into()]
        };
        let around = if live { 38.0 } else { 24.0 };
        let look = spec(medium(13.0), WHITE, 200.0, 1, 20.0);
        let times = times.map(|t| galley(ui.painter(), &t, &look));
        // As wide as it gets, so that no button comes or goes while the video plays.
        let most = |t: &str| galley(ui.painter(), t, &look).size().x + around;
        let end = clock(s.dur.max(s.pos));
        let [whole, brief] = if live {
            [0, 1].map(|i: usize| times[i].size().x + around)
        } else {
            [most(&format!("{end} / {}", clock(s.dur))), most(&end)]
        };

        let is_local = self.playing.watch.as_ref().is_some_and(|w| w.is_local);
        let has_cc = !is_local
            || self
                .playing
                .watch
                .as_ref()
                .and_then(|w| w.details.ready())
                .is_some_and(|d| !d.captions.is_empty());
        let fits = Bar {
            previous: !short && self.playing.watch.as_ref().is_some_and(|w| w.queue_at > 0),
            next: !short,
            volume: true,
            whole_time: true,
            time: true,
            group: !short,
            autoplay: !short,
            shot: !short,
            cc: !short && has_cc,
            mini: !short && !big,
            theater: !short && !big,
            full: !short,
        }
        .fit(rect.width() - 2.0 * pad, whole, brief);
        let mid = rect.bottom() - if big { 38.0 } else { 28.0 };
        // Where the left half has to end.
        let limit = rect.right() - pad - if short { 0.0 } else { fits.group_wide() + 8.0 };
        let mut x = rect.left() + pad;
        let round_button = |ui: &mut Ui, x: f32, ic, tip: &str| {
            let at = pos2(x + 20.0, mid);
            let area = Rect::from_center_size(at, Vec2::splat(40.0));
            // Not by its name: "Pause" turns into "Play" when it is pressed, and stays chosen.
            let r = hit(ui, area, ("ctl", (x - rect.left()) as i32));
            glass(ui, area, r.hovered());
            icon(ui.painter(), at, ic, 26.0, WHITE);
            r.on_hover_text(tip)
        };

        let (ic, tip) = if s.ended {
            (ICON_REPLAY, "Replay")
        } else if s.paused {
            (ICON_PLAY_ARROW, "Play (k)")
        } else {
            (ICON_PAUSE, "Pause (k)")
        };
        if round_button(ui, x, ic, tip).clicked() {
            self.toggle_pause();
        }
        x += 48.0;
        if fits.previous {
            if round_button(ui, x, ICON_SKIP_PREVIOUS, "Previous").clicked() {
                self.play_previous();
            }
            x += 48.0;
        }
        if fits.next {
            if round_button(ui, x, ICON_SKIP_NEXT, "Next (Shift+N)").clicked() {
                self.play_next();
            }
            x += 48.0;
        }

        // Volume: a button that grows a slider when pointed at.
        if fits.volume {
            let (volume, muted, max_vol) = {
                let st = &self.store.data.settings;
                (st.volume, st.muted, st.max_volume())
            };
            let vid = ui.scope_id().with("volume");
            let was: f32 = ctx.animate_bool(vid, ctx.data(|d| d.get_temp(vid)).unwrap_or(false));
            // Open, it may take the place of the time.
            let grown = (limit - x - 40.0).clamp(20.0, 76.0);
            let area = Rect::from_min_size(pos2(x, mid - 20.0), vec2(40.0 + grown * was, 40.0));
            let over = ui.rect_contains_pointer(area);
            let slide = Rect::from_min_size(
                pos2(x + 40.0, mid - 20.0),
                vec2(((grown - 12.0) * was).max(1.0), 40.0),
            );
            let dragging = if was > 0.5 {
                let r = ui.interact(slide, vid.with("slide"), Sense::click_and_drag());
                if let Some(p) = r
                    .interact_pointer_pos()
                    .filter(|_| r.is_pointer_button_down_on())
                {
                    let v = ((p.x - slide.left()) / slide.width()).clamp(0.0, 1.0) * max_vol;
                    self.set_volume(v, v == 0.0);
                }
                r.dragged()
            } else {
                false
            };
            ctx.data_mut(|d| d.insert_temp(vid, over || dragging));
            glass(ui, area, over);
            let vic = if muted || volume == 0.0 {
                ICON_VOLUME_OFF
            } else if volume < 0.5 {
                ICON_VOLUME_DOWN
            } else {
                ICON_VOLUME_UP
            };
            let vat = Rect::from_min_size(area.min, Vec2::splat(40.0));
            if hit(ui, vat, "mute").on_hover_text("Mute (m)").clicked() {
                self.set_volume(volume, !muted);
            }
            icon(ui.painter(), vat.center(), vic, 24.0, WHITE);
            if was > 0.05 {
                let level = if muted {
                    0.0
                } else {
                    (volume / max_vol).clamp(0.0, 1.0)
                };
                let (l, r) = (slide.left(), slide.left() + (grown - 16.0) * was);
                let kx = egui::lerp(l..=r, level);
                ui.painter().line_segment(
                    [pos2(l, mid), pos2(r, mid)],
                    Stroke::new(3.0, Color32::from_white_alpha(80)),
                );
                ui.painter()
                    .line_segment([pos2(l, mid), pos2(kx, mid)], Stroke::new(3.0, WHITE));
                ui.painter().circle_filled(pos2(kx, mid), 6.0 * was, WHITE);
            }
            x += area.width() + 8.0;
        }

        // Time, and the chapter being played.
        let time = [(fits.whole_time, whole), (true, brief)]
            .into_iter()
            .zip(times)
            .find(|((may, wide), _)| fits.time && *may && x + wide <= limit + 0.5);
        if let Some((_, g)) = time {
            let tw = g.size().x + around;
            let trect = Rect::from_min_size(pos2(x, mid - 20.0), vec2(tw, 40.0));
            if live {
                let tip = if is_behind {
                    "Jump to live"
                } else {
                    "You're watching live"
                };
                let resp = hit(ui, trect, "live-pill").on_hover_text(tip);
                glass(ui, trect, resp.hovered());
                let dot_color = if is_behind {
                    Color32::from_gray(160)
                } else {
                    Color32::from_rgb(0xff, 0x22, 0x22)
                };
                ui.painter()
                    .circle_filled(pos2(x + 16.0, mid), 4.5, dot_color);
                if resp.clicked() {
                    self.jump_to_live();
                }
            } else {
                glass(ui, trect, false);
            }
            let left = if live { 26.0 } else { 12.0 };
            ui.painter()
                .galley(pos2(x + left, mid - g.size().y / 2.0), g, WHITE);
            x += tw + 8.0;
        }

        if short {
            return;
        }

        // The group on the right.
        let cc_on = self
            .playing
            .watch
            .as_ref()
            .is_some_and(|w| w.caption.is_some() || w.sub_wanted);
        let mut group: Vec<(&str, MaterialIcon, &str)> = Vec::new();
        if fits.shot {
            group.push(("shot", ICON_PHOTO_CAMERA.outlined(), "Save screenshot (s)"));
        }
        if fits.cc {
            group.push(("cc", ICON_CLOSED_CAPTION, "Subtitles/captions (c)"));
        }
        group.push(("gear", ICON_SETTINGS, "Settings"));
        if fits.mini {
            group.push((
                "mini",
                ICON_PICTURE_IN_PICTURE_ALT.outlined(),
                "Miniplayer (i)",
            ));
        }
        if fits.theater {
            let (ic, tip) = if mode == Mode::Theater {
                (ICON_CROP_7_5.outlined(), "Default view (t)")
            } else {
                (ICON_CROP_16_9.outlined(), "Theater mode (t)")
            };
            group.push(("theater", ic, tip));
        }
        if fits.full {
            group.push((
                "full",
                if big {
                    ICON_FULLSCREEN_EXIT
                } else {
                    ICON_FULLSCREEN
                },
                "Full screen (f)",
            ));
        }
        let gw = fits.group_wide();
        let grect = Rect::from_min_max(
            pos2(rect.right() - pad - gw, mid - 20.0),
            pos2(rect.right() - pad, mid + 20.0),
        );
        glass(ui, grect, false);

        if let Some(ch) = self.chapter_at(s.pos) {
            let room = grect.left() - x - 12.0;
            if room > 80.0 {
                let g = galley(
                    ui.painter(),
                    &ch,
                    &spec(medium(13.0), WHITE, room - 24.0, 1, 20.0),
                );
                let r = Rect::from_min_size(pos2(x, mid - 20.0), vec2(g.size().x + 24.0, 40.0));
                glass(ui, r, false);
                ui.painter()
                    .galley(pos2(x + 12.0, mid - g.size().y / 2.0), g, WHITE);
            }
        }

        // Autoplay switch.
        if fits.autoplay {
            let auto = self.store.data.settings.autoplay;
            let sw = Rect::from_center_size(pos2(grect.left() + 32.0, mid), vec2(36.0, 20.0));
            let r = hit(ui, sw.expand(4.0), "autoplay").on_hover_text(if auto {
                "Autoplay is on"
            } else {
                "Autoplay is off"
            });
            let t = ctx.animate_bool(ui.scope_id().with("auto-t"), auto);
            ui.painter().rect_filled(
                Rect::from_center_size(sw.center(), vec2(34.0, 14.0)),
                round(7.0),
                Color32::from_white_alpha(90),
            );
            let kx = egui::lerp((sw.left() + 10.0)..=(sw.right() - 10.0), t);
            ui.painter()
                .circle_filled(pos2(kx, mid), 10.0, mix(Color32::from_gray(150), WHITE, t));
            icon(
                ui.painter(),
                pos2(kx, mid),
                if auto { ICON_PLAY_ARROW } else { ICON_PAUSE },
                14.0,
                Color32::from_gray(20),
            );
            if r.clicked() {
                self.store.data.settings.autoplay = !auto;
                self.store.touch();
            }
        }

        let mut gx = grect.left() + fits.autoplay_wide() + 21.0;
        for (what, ic, tip) in group {
            let at = pos2(gx, mid);
            let area = Rect::from_center_size(at, vec2(42.0, 40.0));
            let r = hit(ui, area, ("grp", what)).on_hover_text(tip);
            {
                let t = motion::hover(ui, r.id, r.hovered());
                ui.painter().rect_filled(
                    area.shrink(3.0),
                    round(17.0),
                    Color32::from_white_alpha(35).gamma_multiply(t),
                );
            }
            icon(ui.painter(), at, ic, 24.0, WHITE);
            if what == "cc" && cc_on {
                ui.painter().line_segment(
                    [at + vec2(-9.0, 13.0), at + vec2(9.0, 13.0)],
                    Stroke::new(3.0, self.pal.red),
                );
            }
            if r.clicked() {
                match what {
                    "shot" => self.take_video_screenshot(&ctx),
                    "cc" => self.toggle_captions(&ctx),
                    "gear" => {
                        self.playing.screen.menu = match self.playing.screen.menu {
                            Some(_) => None,
                            None => Some(Menu::Main),
                        }
                    }
                    "mini" => self.leave_watch(),
                    "theater" => {
                        let st = &mut self.store.data.settings;
                        st.theater = !st.theater;
                        self.store.touch();
                    }
                    _ => self.toggle_fullscreen(&ctx),
                }
            }
            gx += 42.0;
        }
        if self.playing.screen.menu.is_some() {
            self.settings_menu(ui, rect, pos2(grect.right(), bar_y - 12.0), !fits.autoplay);
        }
    }

    pub(super) fn effective_chapters(&self) -> Vec<(f64, String)> {
        let Some(w) = &self.playing.watch else {
            return Vec::new();
        };
        if let Some(d) = w.details.ready() {
            if !d.chapters.is_empty() {
                return d.chapters.clone();
            }
        }
        if self.store.data.settings.sponsor_block {
            if let Some(segs) = w.segments.ready() {
                return community_chapters(segs);
            }
        }
        Vec::new()
    }

    fn chapter_at(&self, pos: f64) -> Option<String> {
        let chs = self.effective_chapters();
        chs.iter().rev().find(|c| c.0 <= pos).map(|c| c.1.clone())
    }

    fn seek_bar(&mut self, ui: &mut Ui, screen: Rect, bar: Rect, s: &Status) {
        let area = bar.expand2(vec2(0.0, 8.0));
        let r = ui
            .interact(area, ui.scope_id().with("seek"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        let span = self.live_span(s);
        let is_live = span.is_some();
        let (lo, hi, playing) = span.unwrap_or((0.0, s.dur, s.pos));
        let at = |x: f32| lo + ((x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64 * (hi - lo);
        if r.is_pointer_button_down_on() {
            if let Some(p) = r.interact_pointer_pos() {
                self.playing.screen.drag = Some(at(p.x));
            }
        } else if let Some(to) = self.playing.screen.drag.take() {
            self.seek_to(to);
        }
        let pos = self.playing.screen.drag.unwrap_or(playing);
        let hover = r.hover_pos().map(|p| at(p.x)).or(self.playing.screen.drag);
        let grow = ui
            .ctx()
            .animate_bool(ui.scope_id().with("seek-grow"), hover.is_some());

        let chapters = if is_live {
            Vec::new()
        } else {
            self.effective_chapters()
        };
        let x_of =
            |t: f64| bar.left() + bar.width() * ((t - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
        let mut cuts: Vec<f64> = if chapters.is_empty() {
            vec![lo]
        } else {
            chapters.iter().map(|c| c.0).collect()
        };
        cuts.push(hi);
        for seg in cuts.windows(2) {
            let inside = hover.is_some_and(|h| h >= seg[0] && h < seg[1]);
            let half = 1.5
                + grow
                    * if inside && chapters.len() > 1 {
                        2.0
                    } else {
                        1.0
                    };
            let right = x_of(seg[1]) - if seg[1] < hi { 2.0 } else { 0.0 };
            let part = |to: f64, color: Color32| {
                let x1 = x_of(to).min(right);
                if x1 > x_of(seg[0]) {
                    ui.painter().rect_filled(
                        Rect::from_min_max(
                            pos2(x_of(seg[0]), bar.center().y - half),
                            pos2(x1, bar.center().y + half),
                        ),
                        0,
                        color,
                    );
                }
            };
            part(seg[1], Color32::from_white_alpha(60));
            part(s.cached_to, Color32::from_white_alpha(80));
            if let Some(h) = hover {
                part(h, Color32::from_white_alpha(90));
            }
            part(pos, self.pal.red);
        }
        let st = &self.store.data.settings;
        let marked = self
            .playing
            .watch
            .as_ref()
            .filter(|_| st.sponsor_block && !is_live)
            .and_then(|w| w.segments.ready());
        for seg in marked.into_iter().flatten() {
            match seg.action {
                Action::Skip | Action::Mute => {
                    if seg.kind.is_some_and(|k| st.sponsor_mode(k) > 0) {
                        let x0 = x_of(seg.from);
                        ui.painter().rect_filled(
                            Rect::from_min_max(
                                pos2(x0, bar.center().y - 1.5 - grow),
                                pos2(x_of(seg.to).max(x0 + 2.0), bar.center().y + 1.5 + grow),
                            ),
                            0,
                            seg.color(),
                        );
                    }
                }
                Action::Poi => {
                    let cx = x_of(seg.from);
                    ui.painter().circle_filled(
                        pos2(cx, bar.center().y),
                        4.5 + grow * 1.5,
                        seg.color(),
                    );
                }
                _ => {}
            }
        }
        // Moments with a note.
        let notes = self
            .playing
            .watch
            .as_ref()
            .filter(|_| !is_live)
            .map(|w| self.store.notes_of(&downloads::online(&w.video).id))
            .unwrap_or_default();
        for n in notes.iter().filter(|n| n.at >= 0.0) {
            let c = pos2(x_of(n.at), bar.center().y);
            ui.painter()
                .circle_filled(c, 4.5 + grow, Color32::from_black_alpha(150));
            ui.painter().circle_filled(c, 3.0 + grow, WHITE);
        }
        ui.painter().circle_filled(
            pos2(x_of(pos), bar.center().y),
            6.5 * grow.max(if self.playing.screen.drag.is_some() {
                1.0
            } else {
                0.0
            }),
            self.pal.red,
        );

        // The preview above the pointer.
        let Some(h) = hover else { return };
        let title = if is_live { None } else { self.chapter_at(h) };
        let shot = self
            .playing
            .watch
            .as_ref()
            .and_then(|w| w.previews.ready())
            .and_then(|p| p.iter().find(|p| h >= p.from && h < p.to).cloned())
            .filter(|p| p.rect.iter().all(|n| n.is_finite()));
        let size = shot
            .as_ref()
            .map(|p| vec2(p.rect[2], p.rect[3]) * (176.0 / p.rect[2].max(1.0)))
            .unwrap_or(vec2(60.0, 0.0));
        let cx = preview_middle(x_of(h), size.x, screen);
        let mut y = bar.top() - 34.0;
        let line = |text: &str, y: f32, bold: bool| {
            let g = galley(
                ui.painter(),
                text,
                &spec(
                    if bold { medium(13.0) } else { medium(12.0) },
                    WHITE,
                    240.0,
                    1,
                    18.0,
                ),
            );
            let r = Rect::from_center_size(pos2(cx, y + 9.0), g.size() + vec2(12.0, 4.0));
            ui.painter()
                .rect_filled(r, round(4.0), Color32::from_black_alpha(170));
            ui.painter().galley(r.min + vec2(6.0, 2.0), g, WHITE);
        };
        let lead = self.playing.watch.as_ref().map_or(0.0, |w| w.live.home());
        let time_label = if is_live {
            if hi - h <= lead {
                "Live".to_string()
            } else {
                format!("-{}", clock(hi - h - lead + 1.0))
            }
        } else {
            clock(h)
        };
        line(&time_label, y, false);
        if let Some(t) = title {
            y -= 24.0;
            line(&t, y, true);
        }
        // Close to a note, its words show too.
        let near = 6.0 / bar.width().max(1.0) as f64 * s.dur;
        if let Some(n) = notes
            .iter()
            .find(|n| n.at >= 0.0 && (n.at - h).abs() <= near && !n.text.is_empty())
        {
            y -= 24.0;
            line(&n.text, y, false);
        }
        if let Some(p) = shot {
            if let Some(tex) = self.img.get(&p.sheet, 4096) {
                let full = tex.resolution_vec2();
                let uv = Rect::from_min_size(
                    pos2(p.rect[0] / full.x, p.rect[1] / full.y),
                    vec2(p.rect[2] / full.x, p.rect[3] / full.y),
                );
                let pic = Rect::from_min_size(pos2(cx - size.x / 2.0, y - size.y - 8.0), size);
                ui.painter().rect_filled(pic.expand(2.0), round(9.0), WHITE);
                ui.painter().add(egui::Shape::Rect(
                    egui::epaint::RectShape::filled(pic, round(8.0), WHITE)
                        .with_texture(tex.id(), uv),
                ));
            }
        }
    }
}

/// Where the middle of the preview above the seek bar goes: over the pointer, but inside the
/// picture. A Short in a low window is narrower than the preview itself.
fn preview_middle(pointer: f32, wide: f32, screen: Rect) -> f32 {
    let edge = wide / 2.0 + 12.0;
    between(pointer, screen.left() + edge, screen.right() - edge)
}

/// The buttons under the picture that there is room for. Playing and the settings always stay.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bar {
    previous: bool,
    next: bool,
    volume: bool,
    /// Where it is and how long it takes; or only where it is.
    whole_time: bool,
    time: bool,
    /// The group on the right, which a Short doesn't have.
    group: bool,
    autoplay: bool,
    shot: bool,
    cc: bool,
    mini: bool,
    theater: bool,
    full: bool,
}

impl Bar {
    /// `whole` and `brief` are how wide the two ways to show the time are.
    fn wide(&self, whole: f32, brief: f32) -> f32 {
        let many = |all: &[bool]| all.iter().filter(|b| **b).count() as f32;
        let time = match (self.time, self.whole_time) {
            (true, true) => whole + 8.0,
            (true, false) => brief + 8.0,
            _ => 0.0,
        };
        let left = 48.0 * many(&[true, self.previous, self.next, self.volume]) + time;
        if !self.group {
            return left - 8.0;
        }
        left + self.group_wide()
    }

    fn group_wide(&self) -> f32 {
        let all = [true, self.shot, self.cc, self.mini, self.theater, self.full];
        let many = all.iter().filter(|b| **b).count() as f32;
        self.autoplay_wide() + 42.0 * many + 8.0
    }

    fn autoplay_wide(&self) -> f32 {
        if self.autoplay {
            60.0
        } else {
            8.0
        }
    }

    /// Leaves out what matters least until the rest fits. All of it is in the settings menu or
    /// has a key of its own.
    fn fit(mut self, room: f32, whole: f32, brief: f32) -> Self {
        let least_first: [fn(&mut Self) -> &mut bool; 11] = [
            |b| &mut b.autoplay,
            |b| &mut b.shot,
            |b| &mut b.mini,
            |b| &mut b.theater,
            |b| &mut b.previous,
            |b| &mut b.whole_time,
            |b| &mut b.next,
            |b| &mut b.cc,
            |b| &mut b.volume,
            |b| &mut b.full,
            |b| &mut b.time,
        ];
        // A Short is so narrow that the sound would always lose to the time.
        let short: [fn(&mut Self) -> &mut bool; 3] =
            [|b| &mut b.whole_time, |b| &mut b.time, |b| &mut b.volume];
        let order = if self.group { &least_first[..] } else { &short };
        for one in order {
            if self.wide(whole, brief) <= room {
                break;
            }
            *one(&mut self) = false;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_fits_over_a_narrow_short() {
        let at = |w: f32| Rect::from_min_size(pos2(175.0, 40.0), vec2(w, 300.0));
        // A Short in the lowest window: 169 wide, and the preview is 176.
        assert_eq!(preview_middle(200.0, 176.0, at(168.75)), 259.375);
        // Enough room: over the pointer, and never past the edges.
        assert_eq!(preview_middle(400.0, 176.0, at(500.0)), 400.0);
        assert_eq!(preview_middle(180.0, 176.0, at(500.0)), 275.0);
        assert_eq!(preview_middle(660.0, 176.0, at(500.0)), 575.0);
        // A preview list full of nonsense.
        preview_middle(400.0, f32::NAN, at(500.0));
        preview_middle(f32::NAN, 176.0, at(500.0));
    }

    #[test]
    fn the_buttons_fit_under_a_narrow_picture() {
        let all = Bar {
            previous: true,
            next: true,
            volume: true,
            whole_time: true,
            time: true,
            group: true,
            autoplay: true,
            shot: true,
            cc: true,
            mini: true,
            theater: true,
            full: true,
        };
        // "1:23:45 / 1:59:59" and "1:23:45", in the narrowest window with everything twice as big.
        let (whole, brief) = (130.0, 73.0);
        for room in 208..1400 {
            let b = all.fit(room as f32, whole, brief);
            assert!(b.wide(whole, brief) <= room as f32, "{room}: {b:?}");
        }
        // What matters most stays longest, and nothing goes without need.
        let least = all.fit(208.0, whole, brief);
        assert!(least.time || least.full, "{least:?}");
        let needs = all.wide(whole, brief);
        assert_eq!(all.fit(needs, whole, brief), all);
        let one_less = all.fit(needs - 1.0, whole, brief);
        assert_eq!(
            one_less,
            Bar {
                autoplay: false,
                ..all
            }
        );
        // A Short has only the left half.
        let short = Bar {
            previous: false,
            next: false,
            group: false,
            ..all
        };
        assert!(short.fit(145.0, whole, brief).volume);
        for room in 40..400 {
            let b = short.fit(room as f32, whole, brief);
            assert!(b.wide(whole, brief) <= room as f32, "{room}: {b:?}");
        }
    }
}
