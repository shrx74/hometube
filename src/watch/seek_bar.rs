//! The bar under the picture: where the video is, what is loaded and marked, and a preview of the
//! place under the pointer.

use super::player::WHITE;
use super::Watch;
use crate::api::Preview;
use crate::app::App;
use crate::downloads;
use crate::mpv::Status;
use crate::sponsor::{community_chapters, Action};
use crate::store::Note;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Rect, Sense, Ui, Vec2};

/// The bar, and the stretch of the video it stands for.
#[derive(Clone, Copy)]
struct Track {
    bar: Rect,
    from: f64,
    to: f64,
}

impl Track {
    fn time(&self, x: f32) -> f64 {
        let part = ((x - self.bar.left()) / self.bar.width()).clamp(0.0, 1.0);
        self.from + part as f64 * (self.to - self.from)
    }

    fn x(&self, time: f64) -> f32 {
        let part = ((time - self.from) / (self.to - self.from)).clamp(0.0, 1.0);
        self.bar.left() + self.bar.width() * part as f32
    }

    /// Paints it from one moment to another, `half` as high as it gets.
    fn paint(&self, ui: &Ui, x: std::ops::RangeInclusive<f32>, half: f32, color: Color32) {
        let y = self.bar.center().y;
        let part = Rect::from_x_y_ranges(x, (y - half)..=(y + half));
        ui.painter().rect_filled(part, 0, color);
    }
}

impl App {
    pub(super) fn effective_chapters(&self) -> Vec<(f64, String)> {
        let st = &self.store.data.settings;
        let community = st.sponsor_block;
        let watch = self.playing.watch.as_ref().filter(|_| !st.hide_chapters);
        watch.map_or_else(Vec::new, |w| chapters_of(w, community))
    }

    pub(super) fn chapter_at(&self, pos: f64) -> Option<String> {
        chapter_in(&self.effective_chapters(), pos)
    }

    pub(super) fn seek_bar(&mut self, ui: &mut Ui, screen: Rect, bar: Rect, s: &Status) {
        let area = bar.expand2(vec2(0.0, 8.0));
        let r = ui
            .interact(area, ui.scope_id().with("seek"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::PointingHand);
        let span = self.live_span(s);
        let live = span.is_some();
        let (from, to, playing) = span.unwrap_or((0.0, s.dur, s.pos));
        let track = Track { bar, from, to };
        if r.is_pointer_button_down_on() {
            if let Some(p) = r.interact_pointer_pos() {
                self.playing.screen.drag = Some(track.time(p.x));
            }
        } else if let Some(to) = self.playing.screen.drag.take() {
            self.seek_to(to);
        }
        let drag = self.playing.screen.drag;
        let pos = drag.unwrap_or(playing);
        let hover = r.hover_pos().map(|p| track.time(p.x)).or(drag);
        let grow = ui
            .ctx()
            .animate_bool(ui.scope_id().with("seek-grow"), hover.is_some());

        let chapters = if live {
            Vec::new()
        } else {
            self.effective_chapters()
        };
        let layers = [
            (to, Color32::from_white_alpha(60)),
            (s.cached_to, Color32::from_white_alpha(80)),
            (hover.unwrap_or(from), Color32::from_white_alpha(90)),
            (pos, self.pal.red),
        ];
        paint_parts(ui, track, &chapters, &layers, hover, grow);
        let watch = self.playing.watch.as_ref().filter(|_| !live);
        if self.store.data.settings.sponsor_block {
            self.paint_marks(ui, track, grow);
        }
        let notes = watch
            .map(|w| self.store.notes_of(&downloads::online(&w.video).id))
            .unwrap_or_default();
        paint_notes(ui, track, &notes, grow);
        let knob = grow.max(if drag.is_some() { 1.0 } else { 0.0 });
        ui.painter()
            .circle_filled(pos2(track.x(pos), bar.center().y), 6.5 * knob, self.pal.red);
        if let Some(h) = hover {
            self.seek_preview(ui, screen, track, h, &notes);
        }
    }

    /// The parts of the video that people marked for skipping, and its highlight.
    fn paint_marks(&self, ui: &Ui, track: Track, grow: f32) {
        let st = &self.store.data.settings;
        let Some(w) = self.playing.watch.as_ref().filter(|w| !w.video.live) else {
            return;
        };
        for seg in w.segments.ready().into_iter().flatten() {
            match seg.action {
                Action::Skip | Action::Mute => {
                    if seg.kind.is_some_and(|k| st.sponsor_mode(k) > 0) {
                        // At least so wide that it can be seen.
                        let left = track.x(seg.from);
                        let right = track.x(seg.to).max(left + 2.0);
                        track.paint(ui, left..=right, 1.5 + grow, seg.color());
                    }
                }
                Action::Poi if st.highlights => {
                    let at = pos2(track.x(seg.from), track.bar.center().y);
                    ui.painter()
                        .circle_filled(at, 4.5 + grow * 1.5, seg.color());
                }
                _ => {}
            }
        }
    }

    /// Above the pointer: the picture of that moment, the time, the chapter and a note.
    fn seek_preview(&mut self, ui: &Ui, screen: Rect, track: Track, at: f64, notes: &[Note]) {
        let watch = self.playing.watch.as_ref();
        let live = watch.is_some_and(|w| w.video.live);
        let shot = watch
            .and_then(|w| w.previews.ready())
            .and_then(|p| shot_of(p, at).cloned());
        let size = shot.as_ref().map_or(vec2(60.0, 0.0), |p| {
            vec2(p.rect[2], p.rect[3]) * (176.0 / p.rect[2].max(1.0))
        });
        let cx = preview_middle(track.x(at), size.x, screen);
        let mut y = track.bar.top() - 34.0;
        let line = |text: &str, y: f32, bold: bool| {
            let font = if bold { medium(13.0) } else { medium(12.0) };
            let g = galley(ui.painter(), text, &spec(font, WHITE, 240.0, 1, 18.0));
            let r = Rect::from_center_size(pos2(cx, y + 9.0), g.size() + vec2(12.0, 4.0));
            ui.painter()
                .rect_filled(r, round(4.0), Color32::from_black_alpha(170));
            ui.painter().galley(r.min + vec2(6.0, 2.0), g, WHITE);
        };
        let time = if live {
            let lead = watch.map_or(0.0, |w| w.live.home());
            live_label(track.to - at, lead)
        } else {
            clock(at)
        };
        line(&time, y, false);
        if let Some(title) = self.chapter_at(at).filter(|_| !live) {
            y -= 24.0;
            line(&title, y, true);
        }
        if let Some(n) = note_near(notes, at, track) {
            y -= 24.0;
            line(&n.text, y, false);
        }
        let Some(p) = shot else { return };
        if let Some(tex) = self.img.get(&p.sheet, 4096) {
            let pic = Rect::from_min_size(pos2(cx - size.x / 2.0, y - size.y - 8.0), size);
            ui.painter().rect_filled(pic.expand(2.0), round(9.0), WHITE);
            ui.painter().add(egui::Shape::Rect(
                egui::epaint::RectShape::filled(pic, round(8.0), WHITE)
                    .with_texture(tex.id(), part_of_sheet(p.rect, tex.resolution_vec2())),
            ));
        }
    }
}

/// The chapters of the video itself, else those that SponsorBlock's people wrote, if it may be asked.
fn chapters_of(w: &Watch, community: bool) -> Vec<(f64, String)> {
    let own = w.details.ready().map(|d| &d.chapters);
    if let Some(own) = own.filter(|c| !c.is_empty()) {
        return own.clone();
    }
    let theirs = w.segments.ready().filter(|_| community);
    theirs.map_or_else(Vec::new, |s| community_chapters(s))
}

fn chapter_in(chapters: &[(f64, String)], pos: f64) -> Option<String> {
    let begun = chapters.iter().rev().find(|c| c.0 <= pos);
    begun.map(|c| c.1.clone())
}

/// The bar itself, with a gap after every chapter. Each of `layers` goes from the start to a time,
/// the later ones over the earlier ones.
fn paint_parts(
    ui: &Ui,
    track: Track,
    chapters: &[(f64, String)],
    layers: &[(f64, Color32)],
    hover: Option<f64>,
    grow: f32,
) {
    for part in parts(chapters, track).windows(2) {
        let (from, to) = (part[0], part[1]);
        // The chapter under the pointer stands out.
        let inside = hover.is_some_and(|h| h >= from && h < to) && chapters.len() > 1;
        let half = 1.5 + grow * if inside { 2.0 } else { 1.0 };
        let left = track.x(from);
        let right = track.x(to) - if to < track.to { 2.0 } else { 0.0 };
        for (until, color) in layers {
            let end = track.x(*until).min(right);
            if end > left {
                track.paint(ui, left..=end, half, *color);
            }
        }
    }
}

/// Where the parts of the bar begin, and where the last one ends.
fn parts(chapters: &[(f64, String)], track: Track) -> Vec<f64> {
    let mut cuts: Vec<f64> = chapters.iter().map(|c| c.0).collect();
    if cuts.is_empty() {
        cuts.push(track.from);
    }
    cuts.push(track.to);
    cuts
}

/// The moments that have a note. One about the whole video has no moment.
fn paint_notes(ui: &Ui, track: Track, notes: &[Note], grow: f32) {
    for n in notes.iter().filter(|n| n.at >= 0.0) {
        let c = pos2(track.x(n.at), track.bar.center().y);
        ui.painter()
            .circle_filled(c, 4.5 + grow, Color32::from_black_alpha(150));
        ui.painter().circle_filled(c, 3.0 + grow, WHITE);
    }
}

/// The note that belongs to a dot so close to the pointer that it is meant.
fn note_near(notes: &[Note], at: f64, track: Track) -> Option<&Note> {
    let near = 6.0 / track.bar.width().max(1.0) as f64 * (track.to - track.from);
    notes
        .iter()
        .find(|n| n.at >= 0.0 && (n.at - at).abs() <= near && !n.text.is_empty())
}

/// The little picture of a moment, unless what the server says about it makes no sense.
fn shot_of(all: &[Preview], at: f64) -> Option<&Preview> {
    all.iter()
        .find(|p| at >= p.from && at < p.to)
        .filter(|p| p.rect.iter().all(|n| n.is_finite()))
}

/// Which part of the sheet with many little pictures is the wanted one.
fn part_of_sheet([x, y, w, h]: [f32; 4], sheet: Vec2) -> Rect {
    Rect::from_min_size(
        pos2(x / sheet.x, y / sheet.y),
        vec2(w / sheet.x, h / sheet.y),
    )
}

/// How far a place in a livestream is from its end. Someone who is live already is `lead` seconds
/// away from it.
fn live_label(from_end: f64, lead: f64) -> String {
    if from_end <= lead {
        "Live".into()
    } else {
        format!("-{}", clock(from_end - lead + 1.0))
    }
}

/// Where the middle of the preview above the seek bar goes: over the pointer, but inside the
/// picture. A Short in a low window is narrower than the preview itself.
fn preview_middle(pointer: f32, wide: f32, screen: Rect) -> f32 {
    let edge = wide / 2.0 + 12.0;
    between(pointer, screen.left() + edge, screen.right() - edge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Details, Load};
    use crate::sponsor::Segment;

    /// 200 points wide, for a video or for what is left of a livestream.
    fn track(from: f64, to: f64) -> Track {
        Track {
            bar: Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 3.0)),
            from,
            to,
        }
    }

    #[test]
    fn a_place_on_the_bar_and_its_time_belong_together() {
        for t in [track(0.0, 60.0), track(7200.0, 7230.0)] {
            assert_eq!(t.x(t.from), 100.0);
            assert_eq!(t.x(t.to), 300.0);
            let mid = (t.from + t.to) / 2.0;
            assert_eq!((t.x(mid), t.time(200.0)), (200.0, mid));
            // Beside the bar, while dragging: its ends.
            assert_eq!((t.time(-50.0), t.time(900.0)), (t.from, t.to));
            assert_eq!((t.x(t.from - 5.0), t.x(t.to + 5.0)), (100.0, 300.0));
        }
    }

    #[test]
    fn the_bar_is_whole_without_chapters_and_ends_with_the_video() {
        let t = track(20.0, 50.0);
        assert_eq!(parts(&[], t), [20.0, 50.0]);
        let chapters = [(0.0, "a".into()), (12.0, "b".into())];
        assert_eq!(parts(&chapters, track(0.0, 60.0)), [0.0, 12.0, 60.0]);
    }

    fn note(at: f64, text: &str) -> Note {
        Note {
            id: String::new(),
            video: String::new(),
            at,
            text: text.into(),
            made: 0,
        }
    }

    #[test]
    fn only_a_note_close_to_the_pointer_shows_its_words() {
        // A point is half a second here, so six of them are three seconds.
        let t = track(0.0, 100.0);
        let all = [
            note(-1.0, "whole video"),
            note(40.0, ""),
            note(42.0, "here"),
        ];
        let found = |at| note_near(&all, at, t).map(|n| n.text.as_str());
        assert_eq!(found(39.0), Some("here"));
        assert_eq!(found(45.0), Some("here"));
        assert_eq!(found(45.1), None);
        // The one about the whole video isn't at the start.
        assert_eq!(found(0.0), None);
    }

    #[test]
    fn a_little_picture_is_shown_only_when_it_has_a_place() {
        let shot = |from: f64, x: f32| Preview {
            from,
            to: from + 5.0,
            sheet: String::new(),
            rect: [x, 0.0, 160.0, 90.0],
        };
        let all = [shot(0.0, 0.0), shot(5.0, 160.0), shot(10.0, f32::NAN)];
        assert_eq!(shot_of(&all, 4.9).unwrap().rect[0], 0.0);
        assert_eq!(shot_of(&all, 5.0).unwrap().rect[0], 160.0);
        assert!(shot_of(&all, 12.0).is_none());
        assert!(shot_of(&all, 15.0).is_none());
        assert_eq!(
            part_of_sheet(all[1].rect, vec2(640.0, 360.0)),
            Rect::from_min_size(pos2(0.25, 0.0), vec2(0.25, 0.25))
        );
    }

    #[test]
    fn the_end_of_a_livestream_is_called_live() {
        assert_eq!(live_label(0.0, 11.0), "Live");
        assert_eq!(live_label(11.0, 11.0), "Live");
        assert_eq!(live_label(11.5, 11.0), "-0:01");
        assert_eq!(live_label(100.0, 11.0), "-1:30");
    }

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
    fn the_videos_own_chapters_go_before_those_of_others() {
        let theirs = Segment {
            from: 3.0,
            to: 9.0,
            action: Action::Chapter,
            description: "theirs".into(),
            kind: None,
        };
        let mut w = Watch {
            segments: Load::Ready(vec![theirs]),
            ..Default::default()
        };
        let names = |w: &Watch, community| {
            let all = chapters_of(w, community);
            all.into_iter().map(|c| c.1).collect::<Vec<_>>()
        };
        assert_eq!(names(&w, true), ["theirs"]);
        assert!(names(&w, false).is_empty(), "SponsorBlock is off");
        w.details = Load::Ready(Details {
            chapters: vec![(0.0, "own".into())],
            ..Default::default()
        });
        assert_eq!(names(&w, true), ["own"]);
        assert_eq!(names(&w, false), ["own"]);
    }

    #[test]
    fn a_chapter_goes_on_until_the_next_one_begins() {
        let all = [(5.0, "a".to_string()), (12.0, "b".to_string())];
        assert_eq!(chapter_in(&all, 4.9), None);
        assert_eq!(chapter_in(&all, 5.0).as_deref(), Some("a"));
        assert_eq!(chapter_in(&all, 11.9).as_deref(), Some("a"));
        assert_eq!(chapter_in(&all, 500.0).as_deref(), Some("b"));
    }
}
