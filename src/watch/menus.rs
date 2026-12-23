//! The menu for quality, speed, subtitles and the sleep timer.

use super::player::WHITE;
use super::{Menu, Sleep, Watch, SPEEDS};
use crate::api::{AudioTrack, Caption, Quality};
use crate::app::App;
use crate::motion;
use crate::subtitles::{clean_lang, SubFetchResult};
use crate::theme::*;
use crate::util::count;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Rect, Sense, Ui, UiBuilder};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

const SLEEP_MINUTES: [u32; 6] = [15, 30, 45, 60, 90, 120];

/// What the menu can offer for the video that plays, and what is chosen now.
#[derive(Default)]
struct Choices {
    captions: Vec<Caption>,
    qualities: Vec<Quality>,
    audio_tracks: Vec<AudioTrack>,
    quality: Option<Quality>,
    audio_track: Option<usize>,
    caption: Option<usize>,
    is_local: bool,
    /// Subtitles are wanted, on their way, or there already.
    sub_wanted: bool,
    sub_loading: bool,
    sub_active: Option<SubFetchResult>,
    /// The language for subtitles from Settings.
    own_lang: String,
}

impl Choices {
    fn new(watch: Option<&Watch>, caption_lang: &str) -> Self {
        let own_lang = clean_lang(caption_lang);
        let Some(w) = watch else {
            return Self {
                own_lang,
                ..Default::default()
            };
        };
        let (captions, qualities, audio_tracks) = w
            .details
            .ready()
            .map(|d| {
                (
                    d.captions.clone(),
                    d.qualities.clone(),
                    d.audio_tracks.clone(),
                )
            })
            .unwrap_or_default();
        Self {
            captions,
            qualities,
            audio_tracks,
            quality: w.current.clone(),
            audio_track: w.audio_track,
            caption: w.caption,
            is_local: w.is_local,
            sub_wanted: w.sub_wanted,
            sub_loading: w.sub_job.is_some(),
            sub_active: w.sub_active.clone(),
            own_lang,
        }
    }

    /// A downloaded file has no subtitles but those saved with it.
    fn has_captions(&self) -> bool {
        !self.is_local || !self.captions.is_empty()
    }

    /// Whether the person's own language gets a line of its own, because the video doesn't list it.
    fn offers_own_lang(&self) -> bool {
        !self.is_local
            && !self
                .captions
                .iter()
                .any(|c| clean_lang(&c.lang) == self.own_lang)
    }

    fn has_audio_tracks(&self) -> bool {
        self.audio_tracks.len() > 1
    }

    /// Lines of a menu. `autoplay`: its switch is in here too.
    fn lines(&self, menu: Menu, autoplay: bool) -> usize {
        match menu {
            Menu::Main => {
                6 + usize::from(self.has_captions())
                    + usize::from(self.has_audio_tracks())
                    + usize::from(autoplay)
            }
            Menu::Sleep => SLEEP_MINUTES.len() + 3,
            Menu::Speed => SPEEDS.len() + 1,
            Menu::Quality => self.qualities.len() + 1,
            Menu::Audio => self.audio_tracks.len() + 1,
            Menu::Captions => self.captions.len() + usize::from(self.offers_own_lang()) + 4,
        }
    }

    fn caption_name(&self) -> String {
        if self.sub_loading {
            return "Loading…".into();
        }
        if !self.sub_wanted && self.caption.is_none() {
            return "Off".into();
        }
        self.caption
            .and_then(|i| self.captions.get(i))
            .map(|c| c.label.clone())
            .or_else(|| self.sub_active.as_ref().map(|s| s.label.clone()))
            .unwrap_or_else(|| self.own_lang.to_uppercase())
    }

    fn captions_off(&self) -> bool {
        self.caption.is_none() && !self.sub_wanted
    }

    /// Whether subtitles in this language are on the picture.
    fn shows_lang(&self, lang: &str) -> bool {
        self.sub_wanted && self.sub_active.as_ref().is_some_and(|s| s.lang == lang)
    }

    fn quality_name(&self) -> String {
        self.quality
            .as_ref()
            .map_or("Auto".into(), |q| q.label.clone())
    }

    fn is_quality(&self, q: &Quality) -> bool {
        self.quality.as_ref().is_some_and(|c| c.label == q.label)
    }

    fn audio_name(&self) -> String {
        self.audio_track
            .and_then(|i| self.audio_tracks.get(i))
            .map_or("Original".into(), |t| t.label.clone())
    }
}

impl App {
    /// `autoplay`: its switch had no room in the bar, so it is here.
    pub(super) fn settings_menu(
        &mut self,
        ui: &mut Ui,
        screen: Rect,
        corner: egui::Pos2,
        autoplay: bool,
    ) {
        let Some(menu) = self.playing.screen.menu else {
            return;
        };
        ui.multiply_opacity(motion::appear(
            ui.ctx(),
            ui.scope_id().with("gear-in"),
            0.12,
        ));
        let has = Choices::new(
            self.playing.watch.as_ref(),
            &self.store.data.settings.caption_lang,
        );
        let area = menu_area(screen, corner, has.lines(menu, autoplay));
        // Swallow presses that land between rows.
        ui.interact(area, ui.scope_id().with("menu-back"), Sense::click());
        ui.painter()
            .rect_filled(area, round(12.0), Color32::from_black_alpha(215));
        let mut m = ui.new_child(
            UiBuilder::new()
                .max_rect(area.shrink2(vec2(0.0, 8.0)))
                .id_salt("menu-ui"),
        );
        m.shrink_clip_rect(area);
        let shown = egui::ScrollArea::vertical()
            .id_salt("menu-scroll")
            .auto_shrink(false)
            .show(&mut m, |ui| {
                let mut lines = Lines {
                    ui,
                    width: area.width(),
                };
                match menu {
                    Menu::Main => self.main_menu(&mut lines, &has, autoplay),
                    Menu::Sleep => self.sleep_menu(&mut lines),
                    Menu::Audio => self.audio_menu(&mut lines, &has),
                    Menu::Speed => self.speed_menu(&mut lines),
                    Menu::Quality => self.quality_menu(&mut lines, &has),
                    Menu::Captions => self.captions_menu(&mut lines, &has),
                }
            });
        self.playing.screen.menu = shown.inner;
    }

    // Each of these draws one menu and says which one is open afterwards.

    fn main_menu(&mut self, m: &mut Lines, has: &Choices, autoplay: bool) -> Option<Menu> {
        let mut next = Some(Menu::Main);
        if has.has_captions()
            && m.way_to(
                ICON_CLOSED_CAPTION.outlined(),
                "Subtitles/CC",
                &has.caption_name(),
            )
        {
            next = Some(Menu::Captions);
        }
        let speed = speed_name(self.store.data.settings.speed);
        if m.way_to(ICON_SPEED.outlined(), "Playback speed", &speed) {
            next = Some(Menu::Speed);
        }
        if m.way_to(ICON_TUNE.outlined(), "Quality", &has.quality_name()) {
            next = Some(Menu::Quality);
        }
        if has.has_audio_tracks() && m.way_to(ICON_AUDIOTRACK, "Audio track", &has.audio_name()) {
            next = Some(Menu::Audio);
        }
        let label = if self.store.data.settings.audio_only {
            "Audio-only: on"
        } else {
            "Audio-only: off"
        };
        if m.line(Some(ICON_HEADPHONES), label) {
            self.toggle_audio_only(&m.ui.ctx().clone());
            next = None;
        }
        if autoplay {
            let on = &mut self.store.data.settings.autoplay;
            let label = if *on { "Autoplay: on" } else { "Autoplay: off" };
            if m.line(Some(ICON_PLAY_ARROW), label) {
                *on = !*on;
                self.store.touch();
            }
        }
        let looping = self.playing.screen.looping;
        let label = if looping { "Loop: on" } else { "Loop: off" };
        if m.line(Some(ICON_REPEAT), label) {
            self.set_looping(!looping);
        }
        let sleep = sleep_name(self.playing.sleep, self.clock());
        if m.way_to(ICON_BEDTIME.outlined(), "Sleep timer", &sleep) {
            next = Some(Menu::Sleep);
        }
        let label = if self.playing.popout.is_some() {
            "Back to the full window"
        } else {
            "Small window on top"
        };
        if m.line(Some(ICON_PICTURE_IN_PICTURE_ALT), label) {
            self.acts.push(Act::PopOut);
            next = None;
        }
        next
    }

    /// A video that starts over has no end to stop at, so the one switches the other off.
    pub fn set_looping(&mut self, on: bool) {
        self.playing.screen.looping = on;
        if let Some(e) = &self.playing.engine {
            e.set_loop(on);
        }
        if on && self.playing.sleep == Some(Sleep::EndOfVideo) {
            self.playing.sleep = None;
        }
    }

    pub fn stop_at_the_end(&mut self) {
        self.set_looping(false);
        self.playing.sleep = Some(Sleep::EndOfVideo);
        self.toast("Stopping when this video ends");
    }

    fn sleep_menu(&mut self, m: &mut Lines) -> Option<Menu> {
        let mut next = Some(Menu::Sleep);
        let sleep = self.playing.sleep;
        if m.back("Sleep timer") {
            next = Some(Menu::Main);
        }
        if m.choice(sleep.is_none(), "Off") {
            if sleep.is_some() {
                self.toast("Sleep timer off");
            }
            self.playing.sleep = None;
            next = None;
        }
        for minutes in SLEEP_MINUTES {
            if m.choice(false, &minutes_label(minutes)) {
                self.playing.sleep = Some(Sleep::At(self.clock() + minutes as f64 * 60.0));
                self.toast(&format!("Pausing in {}", minutes_label(minutes)));
                next = None;
            }
        }
        if m.choice(sleep == Some(Sleep::EndOfVideo), "End of video") {
            self.stop_at_the_end();
            next = None;
        }
        next
    }

    fn audio_menu(&mut self, m: &mut Lines, has: &Choices) -> Option<Menu> {
        let mut next = Some(Menu::Audio);
        if m.back("Audio track") {
            next = Some(Menu::Main);
        }
        for (i, t) in has.audio_tracks.iter().enumerate() {
            let on = has.audio_track == Some(i);
            if m.choice(on, &t.display_label()) {
                if !on {
                    self.choose_audio_track(&m.ui.ctx().clone(), i);
                }
                next = None;
            }
        }
        next
    }

    fn speed_menu(&mut self, m: &mut Lines) -> Option<Menu> {
        let mut next = Some(Menu::Speed);
        let speed = self.store.data.settings.speed;
        if m.back("Playback speed") {
            next = Some(Menu::Main);
        }
        for s in SPEEDS {
            if m.choice((s - speed).abs() < 0.01, &speed_name(s)) {
                self.set_speed(s);
                next = None;
            }
        }
        next
    }

    fn quality_menu(&mut self, m: &mut Lines, has: &Choices) -> Option<Menu> {
        let mut next = Some(Menu::Quality);
        if m.back("Quality") {
            next = Some(Menu::Main);
        }
        for q in &has.qualities {
            let on = has.is_quality(q);
            if m.choice(on, &q.label) {
                if !on {
                    self.choose_quality(&m.ui.ctx().clone(), q.clone());
                }
                next = None;
            }
        }
        next
    }

    fn captions_menu(&mut self, m: &mut Lines, has: &Choices) -> Option<Menu> {
        let mut next = Some(Menu::Captions);
        let ctx = m.ui.ctx().clone();
        if m.back("Subtitles/CC") {
            next = Some(Menu::Main);
        }
        if m.choice(has.captions_off(), "Off") {
            self.choose_caption(&ctx, None);
            next = None;
        }
        for (i, c) in has.captions.iter().enumerate() {
            let on = has.caption == Some(i) || has.shows_lang(&clean_lang(&c.lang));
            if m.choice(on, &c.label) {
                self.choose_caption(&ctx, Some(i));
                next = None;
            }
        }
        if has.offers_own_lang()
            && m.choice(has.shows_lang(&has.own_lang), &has.own_lang.to_uppercase())
        {
            self.store.data.settings.captions = true;
            self.store.touch();
            self.request_subtitles(&ctx, &has.own_lang);
            next = None;
        }
        if m.line(Some(ICON_SUBTITLES.outlined()), "Save subtitles (.srt)") {
            self.acts.push(Act::SaveSubtitles);
            next = None;
        }
        if m.line(Some(ICON_FORMAT_SIZE), "Subtitle style") {
            self.prefs.tab = 2;
            self.acts.push(Act::Go(Route::Settings));
            next = None;
        }
        next
    }
}

/// Where the menu goes: its lower right corner at `corner`, and never higher than the picture.
fn menu_area(screen: Rect, corner: egui::Pos2, lines: usize) -> Rect {
    let width = 270.0f32.min(screen.width() - 24.0);
    let height = (lines as f32 * LINE + 16.0).min(corner.y - screen.top() - 12.0);
    Rect::from_min_size(
        pos2(corner.x - width, corner.y - height),
        vec2(width, height),
    )
}

/// The height of a line in the menu.
const LINE: f32 = 40.0;

/// Draws the lines of a menu below each other. Each one says whether it was pressed.
struct Lines<'a> {
    ui: &'a mut Ui,
    width: f32,
}

impl Lines<'_> {
    fn line(&mut self, ic: Option<MaterialIcon>, label: &str) -> bool {
        self.draw(ic, label, "")
    }

    /// Something to choose, with a tick when it is chosen.
    fn choice(&mut self, on: bool, label: &str) -> bool {
        self.draw(on.then_some(ICON_CHECK), label, "")
    }

    /// The first line of a menu, which leads back to the main one.
    fn back(&mut self, label: &str) -> bool {
        self.draw(Some(ICON_CHEVRON_LEFT), label, "")
    }

    /// Leads to another menu, and says what is chosen there.
    fn way_to(&mut self, ic: MaterialIcon, label: &str, value: &str) -> bool {
        self.draw(Some(ic), label, value)
    }

    fn draw(&mut self, ic: Option<MaterialIcon>, label: &str, value: &str) -> bool {
        let (r, resp) = self
            .ui
            .allocate_exact_size(vec2(self.width, LINE), Sense::click());
        let resp = resp.on_hover_cursor(CursorIcon::PointingHand).named(
            egui::Role::MenuItem,
            None,
            format!("{label} {value}").trim(),
        );
        let t = motion::hover(self.ui, resp.id, resp.hovered());
        let p = self.ui.painter();
        p.rect_filled(
            r.shrink2(vec2(6.0, 0.0)),
            round(8.0),
            Color32::from_white_alpha(28).gamma_multiply(t),
        );
        if let Some(ic) = ic {
            icon(p, pos2(r.left() + 26.0, r.center().y), ic, 22.0, WHITE);
        }
        text(
            p,
            pos2(r.left() + 50.0, r.center().y - 10.0),
            label,
            spec(medium(13.0), WHITE, self.width - 60.0, 1, 20.0),
        );
        if !value.is_empty() {
            let g = galley(
                p,
                value,
                &spec(regular(13.0), Color32::from_gray(210), 120.0, 1, 20.0),
            );
            p.galley(
                pos2(r.right() - 36.0 - g.size().x, r.center().y - 10.0),
                g,
                WHITE,
            );
            icon(
                p,
                pos2(r.right() - 20.0, r.center().y),
                ICON_CHEVRON_RIGHT,
                20.0,
                WHITE,
            );
        }
        resp.clicked()
    }
}

/// 1.0 → "Normal", 1.5 → "1.5x"
fn speed_name(s: f32) -> String {
    if (s - 1.0).abs() < 0.005 {
        return "Normal".into();
    }
    let n = format!("{s:.2}");
    format!("{}x", n.trim_end_matches('0').trim_end_matches('.'))
}

/// What the sleep timer is set to. `now` is the app's clock.
fn sleep_name(sleep: Option<Sleep>, now: f64) -> String {
    match sleep {
        None => "Off".into(),
        Some(Sleep::EndOfVideo) => "End of video".into(),
        Some(Sleep::At(t)) => minutes_label(((t - now) / 60.0).ceil().max(1.0) as u32),
    }
}

fn minutes_label(m: u32) -> String {
    if m >= 60 && m.is_multiple_of(60) {
        count(m as usize / 60, "hour")
    } else if m > 60 {
        format!("{}h {:02} min", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caption(label: &str, lang: &str) -> Caption {
        Caption {
            label: label.into(),
            lang: lang.into(),
            ..Default::default()
        }
    }

    fn track(lang: &str) -> AudioTrack {
        AudioTrack {
            url: String::new(),
            label: String::new(),
            lang: lang.into(),
            codec: String::new(),
            bitrate: 0,
            is_original: false,
            is_drc: false,
        }
    }

    fn fetched(lang: &str, label: &str) -> Option<SubFetchResult> {
        Some(SubFetchResult {
            path: Default::default(),
            lang: lang.into(),
            label: label.into(),
        })
    }

    #[test]
    fn the_own_language_is_offered_only_when_the_video_does_not_list_it() {
        let mut has = Choices {
            captions: vec![caption("English", "EN")],
            own_lang: "en".into(),
            ..Default::default()
        };
        assert!(!has.offers_own_lang());
        has.own_lang = "nl".into();
        assert!(has.offers_own_lang());
        // For a file there is nobody to ask.
        has.is_local = true;
        assert!(!has.offers_own_lang());
    }

    #[test]
    fn a_file_without_subtitles_has_no_line_for_them() {
        let mut has = Choices {
            is_local: true,
            ..Default::default()
        };
        assert!(!has.has_captions());
        assert_eq!(has.lines(Menu::Main, false), 6);
        has.captions = vec![caption("English", "en")];
        assert!(has.has_captions());
        assert_eq!(has.lines(Menu::Main, false), 7);
    }

    #[test]
    fn one_audio_track_is_no_choice() {
        let mut has = Choices {
            audio_tracks: vec![track("en")],
            ..Default::default()
        };
        let one = has.lines(Menu::Main, true);
        has.audio_tracks.push(track("nl"));
        assert_eq!(has.lines(Menu::Main, true), one + 1);
    }

    #[test]
    fn the_subtitles_line_says_what_is_on() {
        let mut has = Choices {
            captions: vec![caption("English", "en")],
            own_lang: "nl".into(),
            ..Default::default()
        };
        assert_eq!(has.caption_name(), "Off");
        has.caption = Some(0);
        assert_eq!(has.caption_name(), "English");
        // One that is gone from the list, after the video was asked for again.
        has.caption = Some(9);
        assert_eq!(has.caption_name(), "NL");
        has.sub_active = fetched("de", "German");
        assert_eq!(has.caption_name(), "German");
        has.caption = None;
        assert_eq!(has.caption_name(), "Off");
        has.sub_wanted = true;
        assert_eq!(has.caption_name(), "German");
        has.sub_loading = true;
        assert_eq!(has.caption_name(), "Loading…");
    }

    #[test]
    fn subtitles_that_were_turned_off_have_no_tick() {
        let mut has = Choices {
            sub_active: fetched("nl", "Dutch"),
            ..Default::default()
        };
        assert!(has.captions_off() && !has.shows_lang("nl"));
        has.sub_wanted = true;
        assert!(!has.captions_off() && has.shows_lang("nl") && !has.shows_lang("en"));
    }

    #[test]
    fn a_choice_that_is_gone_has_the_usual_name() {
        let has = Choices {
            audio_track: Some(3),
            ..Default::default()
        };
        assert_eq!(has.audio_name(), "Original");
        assert_eq!(has.quality_name(), "Auto");
    }

    #[test]
    fn the_menu_stays_on_the_picture() {
        let screen = Rect::from_min_size(pos2(100.0, 50.0), vec2(800.0, 450.0));
        let corner = pos2(880.0, 440.0);
        let small = menu_area(screen, corner, 3);
        assert_eq!(small.size(), vec2(270.0, 136.0));
        assert_eq!(small.max, corner);
        let long = menu_area(screen, corner, 40);
        assert_eq!(long.top(), screen.top() + 12.0);
        assert_eq!(long.max, corner);
        let slim = Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 400.0));
        assert_eq!(menu_area(slim, pos2(190.0, 390.0), 3).width(), 176.0);
    }

    #[test]
    fn speeds_and_times_have_short_names() {
        assert_eq!(speed_name(1.0), "Normal");
        assert_eq!(speed_name(1.004), "Normal");
        assert_eq!(speed_name(0.25), "0.25x");
        assert_eq!(speed_name(1.5), "1.5x");
        assert_eq!(speed_name(2.0), "2x");
        assert_eq!(speed_name(10.0), "10x");
        for (m, says) in [
            (1, "1 min"),
            (59, "59 min"),
            (60, "1 hour"),
            (61, "1h 01 min"),
            (90, "1h 30 min"),
            (120, "2 hours"),
        ] {
            assert_eq!(minutes_label(m), says);
        }
    }

    #[test]
    fn the_sleep_timer_never_says_zero_minutes() {
        let at = |t| sleep_name(Some(Sleep::At(t)), 100.0);
        assert_eq!(at(100.0 + 15.0 * 60.0), "15 min");
        assert_eq!(at(161.0), "2 min");
        assert_eq!(at(101.0), "1 min");
        assert_eq!(at(20.0), "1 min");
        assert_eq!(sleep_name(None, 100.0), "Off");
        assert_eq!(sleep_name(Some(Sleep::EndOfVideo), 100.0), "End of video");
    }

    #[test]
    fn only_the_quality_that_plays_has_a_tick() {
        let sort = |height| Quality::file("http://127.0.0.1/v", height);
        let mut has = Choices::default();
        assert!(!has.is_quality(&sort(360)));
        has.quality = Some(sort(720));
        assert!(has.is_quality(&sort(720)));
        assert!(!has.is_quality(&sort(360)));
    }
}
