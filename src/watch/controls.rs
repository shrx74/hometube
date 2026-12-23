//! The buttons under the picture.

use super::player::{glass, WHITE};
use super::{Menu, Mode};
use crate::app::App;
use crate::motion;
use crate::mpv::Status;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

/// The place in the video, as the time beside the buttons says it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// So many seconds into a video of that length.
    At(f64, f64),
    Live,
    /// So many seconds behind a livestream.
    Behind(f64),
}

impl Place {
    /// The words, and the short way for when there is no room.
    fn words(self) -> [String; 2] {
        match self {
            Self::At(pos, dur) => {
                let now = clock(pos);
                [format!("{now} / {}", clock(dur)), now]
            }
            Self::Live => ["Live".into(), "Live".into()],
            Self::Behind(by) => [format!("Live  -{}", clock(by)), "Live".into()],
        }
    }

    /// The same, as long as they get, so that no button comes or goes while the video plays.
    fn longest(self) -> [String; 2] {
        match self {
            Self::At(pos, dur) => Self::At(dur.max(pos), dur).words(),
            live => live.words(),
        }
    }

    fn live(self) -> bool {
        !matches!(self, Self::At(..))
    }

    /// The room around the words. A livestream also has its dot there.
    fn around(self) -> f32 {
        if self.live() {
            38.0
        } else {
            24.0
        }
    }
}

/// The time beside the buttons.
struct Time {
    place: Place,
    /// How wide the long and the short way get.
    wide: [f32; 2],
}

impl App {
    /// Everything over the lower edge of the picture. From left to right each piece says where the
    /// next one may begin.
    pub(super) fn controls(&mut self, ui: &mut Ui, rect: Rect, s: &Status, mode: Mode) {
        let big = mode == Mode::Full;
        self.moves.no_swipe_rects.push(paint_shade(ui, rect, mode));
        let pad = if big { 24.0 } else { 12.0 };
        let bar_y = rect.bottom() - if big { 72.0 } else { 58.0 };
        if s.dur > 0.0 {
            let bar = Rect::from_min_max(
                pos2(rect.left() + pad, bar_y - 2.0),
                pos2(rect.right() - pad, bar_y + 1.0),
            );
            self.seek_bar(ui, rect, bar, s);
        }

        let time = self.time(ui, s);
        let [whole, brief] = time.wide;
        let fits = self
            .all_buttons(mode)
            .fit(rect.width() - 2.0 * pad, whole, brief);
        let mid = rect.bottom() - if big { 38.0 } else { 28.0 };
        let right = rect.right() - pad;
        // Where the left half has to end.
        let limit = right
            - if fits.group {
                fits.group_wide() + 8.0
            } else {
                0.0
            };
        let mut x = self.play_buttons(ui, rect.left(), pos2(rect.left() + pad, mid), s, &fits);
        if fits.volume {
            x = self.volume_button(ui, pos2(x, mid), limit);
        }
        x = self.time_pill(ui, pos2(x, mid), limit, &time, &fits);
        if !fits.group {
            return;
        }

        let group = Rect::from_min_max(
            pos2(right - fits.group_wide(), mid - 20.0),
            pos2(right, mid + 20.0),
        );
        glass(ui, group, false);
        self.chapter_pill(ui, pos2(x, mid), group.left(), s.pos);
        if fits.autoplay {
            self.autoplay_switch(ui, pos2(group.left() + 32.0, mid));
        }
        self.group_buttons(ui, group, &fits, mode);
        if self.playing.screen.menu.is_some() {
            self.settings_menu(ui, rect, pos2(group.right(), bar_y - 12.0), !fits.autoplay);
        }
    }

    /// Every button that makes sense for this video, whether or not there is room.
    fn all_buttons(&self, mode: Mode) -> Bar {
        let w = self.playing.watch.as_ref();
        let no_captions = w
            .is_some_and(|w| w.is_local && w.details.ready().is_none_or(|d| d.captions.is_empty()));
        Bar::of(mode, w.is_some_and(|w| w.queue_at > 0), !no_captions)
    }

    fn time(&self, ui: &Ui, s: &Status) -> Time {
        let place = match self.playing.watch.as_ref().filter(|w| w.video.live) {
            None => Place::At(s.pos, s.dur),
            Some(w) if w.live.following => Place::Live,
            Some(w) => Place::Behind(w.live.behind(self.clock(), s.pos)),
        };
        let wide = place
            .longest()
            .map(|t| time_galley(ui, &t).size().x + place.around());
        Time { place, wide }
    }

    /// Play or pause, and the videos before and after this one.
    fn play_buttons(&mut self, ui: &Ui, left: f32, at: Pos2, s: &Status, fits: &Bar) -> f32 {
        let button = |x: f32, ic, tip: &str| {
            let at = pos2(x + 20.0, at.y);
            let area = Rect::from_center_size(at, Vec2::splat(40.0));
            // Not by its name: "Pause" turns into "Play" when it is pressed, and stays chosen.
            let r = hit(ui, area, ("ctl", (x - left) as i32)).button(tip);
            glass(ui, area, r.hovered());
            icon(ui.painter(), at, ic, 26.0, WHITE);
            r.on_hover_text(tip).clicked()
        };
        let mut x = at.x;
        let (ic, tip) = play_sign(s);
        if button(x, ic, tip) {
            self.toggle_pause();
        }
        x += 48.0;
        if fits.previous {
            if button(x, ICON_SKIP_PREVIOUS, "Previous") {
                self.play_previous();
            }
            x += 48.0;
        }
        if fits.next {
            if button(x, ICON_SKIP_NEXT, "Next (Shift+N)") {
                self.play_next();
            }
            x += 48.0;
        }
        x
    }

    /// A button that grows a slider when pointed at.
    fn volume_button(&mut self, ui: &Ui, at: Pos2, limit: f32) -> f32 {
        let (x, mid) = (at.x, at.y);
        let (volume, muted, most) = {
            let st = &self.store.data.settings;
            (st.volume, st.muted, st.max_volume())
        };
        let ctx = ui.ctx();
        let id = ui.scope_id().with("volume");
        let open: f32 = ctx.animate_bool(id, ctx.data(|d| d.get_temp(id)).unwrap_or(false));
        // Open, it may take the place of the time.
        let grown = (limit - x - 40.0).clamp(20.0, 76.0);
        let area = Rect::from_min_size(pos2(x, mid - 20.0), vec2(40.0 + grown * open, 40.0));
        let over = ui.rect_contains_pointer(area);
        let slide = Rect::from_min_size(
            pos2(x + 40.0, mid - 20.0),
            vec2(((grown - 12.0) * open).max(1.0), 40.0),
        );
        let mut dragging = false;
        if open > 0.5 {
            let r = ui.interact(slide, id.with("slide"), Sense::click_and_drag());
            if let Some(p) = r
                .interact_pointer_pos()
                .filter(|_| r.is_pointer_button_down_on())
            {
                let v = ((p.x - slide.left()) / slide.width()).clamp(0.0, 1.0) * most;
                self.set_volume(v, v == 0.0);
            }
            dragging = r.dragged();
        }
        ctx.data_mut(|d| d.insert_temp(id, over || dragging));
        glass(ui, area, over);
        let speaker = Rect::from_min_size(area.min, Vec2::splat(40.0));
        let mute = hit(ui, speaker, "mute").tick(muted, "Mute");
        if mute.on_hover_text("Mute (m)").clicked() {
            self.set_volume(volume, !muted);
        }
        icon(
            ui.painter(),
            speaker.center(),
            volume_sign(volume, muted),
            24.0,
            WHITE,
        );
        if open > 0.05 {
            let (l, r) = (slide.left(), slide.left() + (grown - 16.0) * open);
            let knob = egui::lerp(l..=r, volume_shown(volume, muted, most));
            let line = |to: f32, color| {
                ui.painter()
                    .line_segment([pos2(l, mid), pos2(to, mid)], Stroke::new(3.0, color));
            };
            line(r, Color32::from_white_alpha(80));
            line(knob, WHITE);
            ui.painter()
                .circle_filled(pos2(knob, mid), 6.0 * open, WHITE);
        }
        x + area.width() + 8.0
    }

    /// The time, in the longer way that has room. For a livestream it is a button, too.
    fn time_pill(&mut self, ui: &Ui, at: Pos2, limit: f32, time: &Time, fits: &Bar) -> f32 {
        let (x, mid) = (at.x, at.y);
        let Some(way) = time_way(fits, time.wide, x, limit) else {
            return x;
        };
        let [whole, brief] = time.place.words();
        let g = time_galley(ui, if way == 0 { &whole } else { &brief });
        let wide = g.size().x + time.place.around();
        let area = Rect::from_min_size(pos2(x, mid - 20.0), vec2(wide, 40.0));
        let mut left = 12.0;
        if time.place.live() {
            left = 26.0;
            let (tip, dot) = if time.place == Place::Live {
                ("You're watching live", Color32::from_rgb(0xff, 0x22, 0x22))
            } else {
                ("Jump to live", Color32::from_gray(160))
            };
            let r = hit(ui, area, "live-pill").button(tip).on_hover_text(tip);
            glass(ui, area, r.hovered());
            ui.painter().circle_filled(pos2(x + 16.0, mid), 4.5, dot);
            if r.clicked() {
                self.jump_to_live();
            }
        } else {
            glass(ui, area, false);
        }
        ui.painter()
            .galley(pos2(x + left, mid - g.size().y / 2.0), g, WHITE);
        x + wide + 8.0
    }

    /// The chapter being played, if there is room for it before `end`.
    fn chapter_pill(&self, ui: &Ui, at: Pos2, end: f32, pos: f64) {
        let room = end - at.x - 12.0;
        let Some(name) = self.chapter_at(pos).filter(|_| room > 80.0) else {
            return;
        };
        let look = spec(medium(13.0), WHITE, room - 24.0, 1, 20.0);
        let g = galley(ui.painter(), &name, &look);
        let area = Rect::from_min_size(at - vec2(0.0, 20.0), vec2(g.size().x + 24.0, 40.0));
        glass(ui, area, false);
        ui.painter()
            .galley(at + vec2(12.0, -g.size().y / 2.0), g, WHITE);
    }

    fn autoplay_switch(&mut self, ui: &Ui, at: Pos2) {
        let on = self.store.data.settings.autoplay;
        let sw = Rect::from_center_size(at, vec2(36.0, 20.0));
        let r = hit(ui, sw.expand(4.0), "autoplay")
            .tick(on, "Autoplay")
            .on_hover_text(if on {
                "Autoplay is on"
            } else {
                "Autoplay is off"
            });
        let t = ui.ctx().animate_bool(ui.scope_id().with("auto-t"), on);
        ui.painter().rect_filled(
            Rect::from_center_size(sw.center(), vec2(34.0, 14.0)),
            round(7.0),
            Color32::from_white_alpha(90),
        );
        let knob = pos2(
            egui::lerp((sw.left() + 10.0)..=(sw.right() - 10.0), t),
            at.y,
        );
        ui.painter()
            .circle_filled(knob, 10.0, mix(Color32::from_gray(150), WHITE, t));
        let ic = if on { ICON_PLAY_ARROW } else { ICON_PAUSE };
        icon(ui.painter(), knob, ic, 14.0, Color32::from_gray(20));
        if r.clicked() {
            self.store.data.settings.autoplay = !on;
            self.store.touch();
        }
    }

    /// The buttons on the right.
    fn group_buttons(&mut self, ui: &Ui, group: Rect, fits: &Bar, mode: Mode) {
        let captions_on = self
            .playing
            .watch
            .as_ref()
            .is_some_and(|w| w.caption.is_some() || w.sub_wanted);
        let mut at = pos2(group.left() + fits.autoplay_wide() + 21.0, group.center().y);
        for (what, ic, tip) in fits.group_signs(mode) {
            let area = Rect::from_center_size(at, vec2(42.0, 40.0));
            let r = hit(ui, area, ("grp", what)).button(tip).on_hover_text(tip);
            let t = motion::hover(ui, r.id, r.hovered());
            ui.painter().rect_filled(
                area.shrink(3.0),
                round(17.0),
                Color32::from_white_alpha(35).gamma_multiply(t),
            );
            icon(ui.painter(), at, ic, 24.0, WHITE);
            if what == "cc" && captions_on {
                ui.painter().line_segment(
                    [at + vec2(-9.0, 13.0), at + vec2(9.0, 13.0)],
                    Stroke::new(3.0, self.pal.red),
                );
            }
            if r.clicked() {
                self.group_pressed(ui.ctx(), what);
            }
            at.x += 42.0;
        }
    }

    fn group_pressed(&mut self, ctx: &egui::Context, what: &str) {
        match what {
            "shot" => self.take_video_screenshot(ctx),
            "cc" => self.toggle_captions(ctx),
            "gear" => {
                let menu = &mut self.playing.screen.menu;
                *menu = if menu.is_some() {
                    None
                } else {
                    Some(Menu::Main)
                };
            }
            "mini" => self.leave_watch(),
            "theater" => {
                let st = &mut self.store.data.settings;
                st.theater = !st.theater;
                self.store.touch();
            }
            _ => self.toggle_fullscreen(ctx),
        }
    }
}

/// Darkens the lower part of the picture, so that white buttons can be seen on bright ones too.
fn paint_shade(ui: &Ui, rect: Rect, mode: Mode) -> Rect {
    let shade = Rect::from_min_max(
        pos2(rect.left(), rect.bottom() - 120.0),
        rect.right_bottom(),
    );
    let mut mesh = egui::Mesh::default();
    let top = Color32::TRANSPARENT;
    let low = Color32::from_black_alpha(150).gamma_multiply(ui.painter().opacity());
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
    // The last bit by itself, because the picture's corners are round here.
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
    shade
}

fn time_galley(ui: &Ui, words: &str) -> std::sync::Arc<egui::Galley> {
    let look = spec(medium(13.0), WHITE, 200.0, 1, 20.0);
    galley(ui.painter(), words, &look)
}

/// Whether the time is shown in the long way (0), the short one (1) or not at all, if it begins at
/// `x`. An open volume slider can take its place.
fn time_way(fits: &Bar, wide: [f32; 2], x: f32, limit: f32) -> Option<usize> {
    let may = [fits.whole_time, true];
    (0..2).find(|&i| fits.time && may[i] && x + wide[i] <= limit + 0.5)
}

/// What the button in the middle of it all shows, and what it says.
pub(super) fn play_sign(s: &Status) -> (MaterialIcon, &'static str) {
    if s.ended {
        (ICON_REPLAY, "Replay")
    } else if s.paused {
        (ICON_PLAY_ARROW, "Play (k)")
    } else {
        (ICON_PAUSE, "Pause (k)")
    }
}

fn volume_sign(volume: f32, muted: bool) -> MaterialIcon {
    if muted || volume == 0.0 {
        ICON_VOLUME_OFF
    } else if volume < 0.5 {
        ICON_VOLUME_DOWN
    } else {
        ICON_VOLUME_UP
    }
}

/// How far along the slider its knob is.
fn volume_shown(volume: f32, muted: bool, most: f32) -> f32 {
    if muted {
        0.0
    } else {
        (volume / most).clamp(0.0, 1.0)
    }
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
    fn of(mode: Mode, previous: bool, cc: bool) -> Self {
        let short = mode == Mode::Short;
        // Neither has a meaning in full screen.
        let beside = !short && mode != Mode::Full;
        Self {
            previous: !short && previous,
            next: !short,
            volume: true,
            whole_time: true,
            time: true,
            group: !short,
            autoplay: !short,
            shot: !short,
            cc: !short && cc,
            mini: beside,
            theater: beside,
            full: !short,
        }
    }

    /// The buttons of the group on the right: name, sign and what they say.
    fn group_signs(&self, mode: Mode) -> Vec<(&'static str, MaterialIcon, &'static str)> {
        let theater = if mode == Mode::Theater {
            (ICON_CROP_7_5, "Default view (t)")
        } else {
            (ICON_CROP_16_9, "Theater mode (t)")
        };
        let full = if mode == Mode::Full {
            ICON_FULLSCREEN_EXIT
        } else {
            ICON_FULLSCREEN
        };
        let camera = ICON_PHOTO_CAMERA.outlined();
        let small = ICON_PICTURE_IN_PICTURE_ALT.outlined();
        [
            (self.shot, "shot", camera, "Save screenshot (s)"),
            (self.cc, "cc", ICON_CLOSED_CAPTION, "Subtitles/captions (c)"),
            (true, "gear", ICON_SETTINGS, "Settings"),
            (self.mini, "mini", small, "Miniplayer (i)"),
            (self.theater, "theater", theater.0.outlined(), theater.1),
            (self.full, "full", full, "Full screen (f)"),
        ]
        .into_iter()
        .filter(|b| b.0)
        .map(|(_, name, sign, tip)| (name, sign, tip))
        .collect()
    }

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
    fn the_buttons_fit_under_a_narrow_picture() {
        let all = Bar::of(Mode::Page, true, true);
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
        let short = Bar::of(Mode::Short, true, true);
        assert!(short.fit(145.0, whole, brief).volume);
        for room in 40..400 {
            let b = short.fit(room as f32, whole, brief);
            assert!(b.wide(whole, brief) <= room as f32, "{room}: {b:?}");
        }
    }
    #[test]
    fn the_group_on_the_right_is_as_wide_as_its_buttons() {
        let names = |b: Bar, mode| -> Vec<&str> {
            let all = b.group_signs(mode);
            // Its glass has 4 points to spare on both sides.
            let wide = b.autoplay_wide() + 42.0 * all.len() as f32 + 8.0;
            assert_eq!(b.group_wide(), wide);
            all.iter().map(|b| b.0).collect()
        };
        let page = Bar::of(Mode::Page, false, true);
        assert_eq!(
            names(page, Mode::Page),
            ["shot", "cc", "gear", "mini", "theater", "full"]
        );
        // A file without subtitles.
        let full = Bar::of(Mode::Full, false, false);
        assert_eq!(names(full, Mode::Full), ["shot", "gear", "full"]);
        // However little room there is, the settings can be reached.
        let least = page.fit(0.0, 130.0, 73.0);
        assert_eq!(names(least, Mode::Page), ["gear"]);
    }

    #[test]
    fn only_a_queue_with_something_before_has_a_way_back() {
        assert!(Bar::of(Mode::Page, true, true).previous);
        assert!(!Bar::of(Mode::Page, false, true).previous);
        assert!(!Bar::of(Mode::Short, true, true).previous);
    }

    #[test]
    fn the_time_never_gets_wider_while_it_plays() {
        assert_eq!(Place::At(65.0, 3700.0).words(), ["1:05 / 1:01:40", "1:05"]);
        assert_eq!(
            Place::At(65.0, 3700.0).longest(),
            ["1:01:40 / 1:01:40", "1:01:40"]
        );
        // Some files go on for longer than they say.
        assert_eq!(Place::At(601.0, 59.0).longest()[1], "10:01");
        assert_eq!(Place::Behind(75.0).words(), ["Live  -1:15", "Live"]);
        assert_eq!(Place::Live.longest(), Place::Live.words());
        // The dot of a livestream needs its room.
        assert!(Place::Live.around() > Place::At(1.0, 2.0).around());
        assert_eq!(Place::Behind(75.0).around(), Place::Live.around());
    }

    #[test]
    fn the_time_takes_the_way_that_has_room() {
        let bar = Bar::of(Mode::Page, false, true);
        let way = |b: Bar, limit| time_way(&b, [130.0, 73.0], 200.0, limit);
        assert_eq!(way(bar, 330.0), Some(0));
        assert_eq!(way(bar, 329.0), Some(1));
        assert_eq!(way(bar, 272.0), None);
        // Left out before, it doesn't come back because the slider is shut.
        let brief = Bar {
            whole_time: false,
            ..bar
        };
        assert_eq!(way(brief, 900.0), Some(1));
        assert_eq!(way(Bar { time: false, ..bar }, 900.0), None);
    }

    #[test]
    fn the_signs_say_what_is_heard_and_what_a_press_does() {
        let sign = |v, muted| volume_sign(v, muted).codepoint;
        assert_eq!(sign(0.8, true), ICON_VOLUME_OFF.codepoint);
        assert_eq!(sign(0.0, false), ICON_VOLUME_OFF.codepoint);
        assert_eq!(sign(0.49, false), ICON_VOLUME_DOWN.codepoint);
        assert_eq!(sign(0.5, false), ICON_VOLUME_UP.codepoint);
        assert_eq!(volume_shown(0.5, true, 1.0), 0.0);
        assert_eq!(volume_shown(1.0, false, 2.0), 0.5);
        // Louder than the slider goes, since the boost was switched off.
        assert_eq!(volume_shown(1.5, false, 1.0), 1.0);

        let mut s = Status::default();
        assert_eq!(play_sign(&s).1, "Pause (k)");
        s.paused = true;
        assert_eq!(play_sign(&s).1, "Play (k)");
        s.ended = true;
        assert_eq!(play_sign(&s).1, "Replay");
    }
}
