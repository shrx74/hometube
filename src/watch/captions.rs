//! Subtitles over the picture and the transcript beside it.

use super::PendingCaption;
use crate::api::*;
use crate::app::App;
use crate::mpv::Player;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Rect, Sense, Stroke, Ui, UiBuilder};
use egui_material_icons::icons::*;

impl App {
    /// Gives the player the current subtitles again after their size or layout changed.
    pub fn reshow_subtitles(&mut self) {
        let short = self.route() == Route::Shorts;
        let (Some(w), Some(e)) = (&self.playing.watch, &self.playing.engine) else {
            return;
        };
        if !e.status().loaded || !(w.sub_wanted || w.caption.is_some()) {
            return;
        }
        let shown = if w.is_local {
            w.caption
                .and_then(|i| w.details.ready()?.captions.get(i))
                .map(own_file)
        } else {
            w.sub_active
                .as_ref()
                .map(|s| PendingCaption(s.path.clone(), s.label.clone()))
        };
        if let Some(sub) = shown {
            show_subtitles(e, &self.store.data.settings, short, &sub);
        }
    }

    /// Opens the transcript beside the video (reading the subtitles already here, or fetching
    /// one language once), or closes it.
    pub fn toggle_transcript(&mut self, ctx: &egui::Context) {
        let pref = crate::subtitles::clean_lang(&self.store.data.settings.caption_lang);
        let api = self.api.clone();
        let dl = self.downloads.clone();
        let allow_ytdlp = self.may_ask_youtube();
        let cache = self.sub_cache_dir();
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        if w.transcript.take().is_some() {
            return;
        }
        let caps = w
            .details
            .ready()
            .map(|d| d.captions.clone())
            .unwrap_or_default();
        let read = |path: std::path::PathBuf| {
            move || -> Result<Vec<(f64, String)>, String> {
                let lines = crate::subtitles::cues(&crate::subtitles::read_as_srt(&path)?);
                if lines.is_empty() {
                    Err("This video's subtitles have no text.".into())
                } else {
                    Ok(lines)
                }
            }
        };
        let job = if let Some(res) = &w.sub_active {
            Load::start(ctx, read(res.path.clone()))
        } else if w.is_local {
            let cap = w
                .caption
                .and_then(|i| caps.get(i).cloned())
                .or_else(|| caps.first().cloned());
            match cap {
                Some(c) => Load::start(ctx, read(std::path::PathBuf::from(c.url))),
                None => {
                    Load::Failed("This video has no subtitles, so there is no transcript.".into())
                }
            }
        } else {
            let id = w.video.id.clone();
            let lang = w
                .caption
                .or_else(|| (!caps.is_empty()).then(|| preferred_caption(&caps, &pref)))
                .and_then(|i| caps.get(i).map(|c| crate::subtitles::clean_lang(&c.lang)))
                .unwrap_or(pref);
            // One language, one try: the same safeguards as turning subtitles on.
            w.sub_attempted.insert(lang.clone());
            Load::start(ctx, move || {
                let res = crate::subtitles::fetch_subtitle(
                    &api,
                    &dl,
                    &cache,
                    &id,
                    &lang,
                    &caps,
                    allow_ytdlp,
                )?;
                read(res.path)()
            })
        };
        w.transcript = Some(job);
    }

    pub(super) fn transcript_panel(&mut self, ui: &mut Ui) {
        let now = self.status_pos();
        let mut wanted = std::mem::take(&mut self.playing.transcript_find);
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let Some(t) = &mut w.transcript else { return };
        t.poll();
        let pal = self.pal;
        let width = ui.available_width();
        let ready = t.ready().is_some();
        let head = if ready { 108.0 } else { 64.0 };
        let high = head + list_height(t.ready().map(Vec::len));
        let (area, _) = ui.allocate_exact_size(vec2(width, high), Sense::hover());
        let close = transcript_frame(ui, area, head, &pal);
        let list = Rect::from_min_max(
            pos2(area.left() + 1.0, area.top() + head - 3.0),
            area.max - vec2(1.0, 8.0),
        );
        let mut jump = false;
        if ready {
            let r = Rect::from_min_size(area.min + vec2(16.0, 58.0), vec2(width - 32.0, 36.0));
            let f = crate::rows::field_at(
                ui,
                r,
                "transcript-find",
                "Search in this video",
                &mut wanted,
                &pal,
            );
            jump = f.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        }
        self.moves.no_swipe_rects.push(list);
        let say = |ui: &Ui, words: &str, lines: usize| {
            let look = spec(regular(14.0), pal.sub, width - 32.0, lines, 20.0);
            text(ui.painter(), list.min + vec2(16.0, 16.0), words, look);
        };
        let mut seek = None;
        match &*t {
            Load::Ready(lines) => {
                let needle = wanted.trim().to_lowercase();
                let hits = lines_with(lines, &needle);
                if hits.is_empty() {
                    say(ui, "Nobody says that in this video.", 1);
                }
                seek = transcript_lines(ui, list, lines, &hits, &needle, now, &pal);
                if jump && !needle.is_empty() {
                    seek = seek.or(next_hit(lines, &hits, now));
                }
            }
            Load::Failed(e) => say(ui, e, 4),
            _ => {
                say(ui, "Getting the transcript…", 1);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        if close {
            w.transcript = None;
            wanted.clear();
        }
        self.playing.transcript_find = wanted;
        ui.add_space(16.0);
        if let Some(s) = seek {
            self.seek_to(s);
        }
    }

    /// Where the player is; before everything if there is none.
    fn status_pos(&self) -> f64 {
        self.playing
            .engine
            .as_ref()
            .map_or(-1.0, |e| e.status().pos)
    }

    pub fn request_subtitles(&mut self, ctx: &egui::Context, lang: &str) {
        let allow_ytdlp = self.may_ask_youtube();
        self.request_subtitles_with(ctx, lang, allow_ytdlp);
    }

    pub(super) fn request_subtitles_with(
        &mut self,
        ctx: &egui::Context,
        lang: &str,
        allow_ytdlp: bool,
    ) {
        let cache = self.sub_cache_dir();
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let norm = crate::subtitles::clean_lang(lang);
        if w.is_local {
            let Some(d) = w.details.ready() else { return };
            if d.captions.is_empty() {
                self.toast("This video has no subtitles");
                return;
            }
            let i = caption_in(&d.captions, &norm)
                .unwrap_or_else(|| preferred_caption(&d.captions, lang));
            return self.show_own_subtitles(i);
        }
        let id = w.video.id.clone();
        let from_server = w
            .details
            .ready()
            .map(|d| d.captions.clone())
            .unwrap_or_default();
        let found = caption_in(&from_server, &norm);
        if let Some(path) = crate::subtitles::cached_path(&cache, &id, &norm) {
            let label = found.map_or_else(|| norm.to_uppercase(), |i| from_server[i].label.clone());
            w.sub_active = Some(crate::subtitles::SubFetchResult {
                path: path.clone(),
                lang: norm,
                label: label.clone(),
            });
            w.sub_wanted = true;
            w.caption = found;
            let loaded = self.status().loaded;
            return self.show_when_loaded(loaded, PendingCaption(path, label));
        }
        let active = w.sub_active.as_ref().map(|s| s.lang.as_str());
        if allow_ytdlp && w.sub_attempted.contains(&norm) && active != Some(norm.as_str()) {
            self.toast("Subtitles couldn't be fetched for this language earlier.");
            return;
        }
        if allow_ytdlp {
            w.sub_attempted.insert(norm.clone());
        }
        w.sub_wanted = true;
        w.caption = found;
        let (api, dl) = (self.api.clone(), self.downloads.clone());
        w.sub_job = Some(Fetch::run(ctx, move || {
            crate::subtitles::fetch_subtitle(
                &api,
                &dl,
                &cache,
                &id,
                &norm,
                &from_server,
                allow_ytdlp,
            )
        }));
    }

    /// Shows subtitles that lie beside a file on this computer.
    fn show_own_subtitles(&mut self, i: usize) {
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        w.caption = Some(i);
        w.sub_wanted = true;
        let track = w.details.ready().and_then(|d| d.captions.get(i));
        if let Some(sub) = track.map(own_file) {
            let loaded = self.status().loaded;
            self.show_when_loaded(loaded, sub);
        }
    }

    /// Shows subtitles now, or as soon as the video has loaded.
    pub(super) fn show_when_loaded(&mut self, loaded: bool, sub: PendingCaption) {
        if !loaded {
            self.playing.caption_due = Some(sub);
            return;
        }
        let short = self.route() == Route::Shorts;
        if let Some(e) = &self.playing.engine {
            show_subtitles(e, &self.store.data.settings, short, &sub);
        }
    }

    pub fn choose_caption(&mut self, ctx: &egui::Context, which: Option<usize>) {
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        self.store.data.settings.captions = which.is_some();
        self.store.touch();
        let Some(i) = which else {
            w.sub_wanted = false;
            w.caption = None;
            self.playing.caption_due = None;
            if let Some(e) = &self.playing.engine {
                e.set_caption(None);
            }
            return;
        };
        if w.is_local {
            return self.show_own_subtitles(i);
        }
        w.caption = Some(i);
        let lang = w
            .details
            .ready()
            .and_then(|d| d.captions.get(i))
            .map_or(&self.store.data.settings.caption_lang, |c| &c.lang)
            .clone();
        self.request_subtitles(ctx, &lang);
    }

    pub fn toggle_captions(&mut self, ctx: &egui::Context) {
        let Some(w) = &self.playing.watch else { return };
        if w.sub_wanted || w.caption.is_some() {
            return self.choose_caption(ctx, None);
        }
        let usual = &self.store.data.settings.caption_lang;
        let all = w.details.ready().map(|d| d.captions.as_slice());
        let best = all
            .filter(|all| !all.is_empty())
            .map(|all| (preferred_caption(all, usual), all));
        if !w.is_local {
            let lang = best.map_or(usual, |(i, all)| &all[i].lang).clone();
            self.store.data.settings.captions = true;
            self.store.touch();
            self.request_subtitles(ctx, &lang);
        } else if let Some((i, _)) = best {
            self.choose_caption(ctx, Some(i));
        } else if all.is_some() {
            self.toast("This video has no subtitles");
        }
    }
}

/// The box of the transcript with its title. True when its cross was clicked.
fn transcript_frame(ui: &mut Ui, area: Rect, head: f32, pal: &Pal) -> bool {
    ui.painter().rect(
        area,
        round(12.0),
        pal.bg,
        Stroke::new(1.0, pal.line),
        egui::StrokeKind::Inside,
    );
    text(
        ui.painter(),
        area.min + vec2(16.0, 18.0),
        "Transcript",
        spec(bold(18.0), pal.text, area.width() - 80.0, 1, 24.0),
    );
    let at = pos2(area.right() - 32.0, area.top() + 30.0);
    let close = icon_button(ui, at, ICON_CLOSE, pal, "Close transcript").clicked();
    ui.painter().hline(
        area.x_range(),
        area.top() + head - 4.0,
        Stroke::new(1.0, pal.line),
    );
    close
}

/// The transcript's lines, of which only `hits` are shown. Gives the time of one that was clicked.
fn transcript_lines(
    ui: &mut Ui,
    list: Rect,
    lines: &[(f64, String)],
    hits: &[usize],
    needle: &str,
    now: f64,
    pal: &Pal,
) -> Option<f64> {
    let current = lines.iter().rposition(|(s, _)| *s <= now);
    let mut clicked = None;
    let mut c = ui.new_child(UiBuilder::new().max_rect(list).id_salt("transcript"));
    c.set_clip_rect(list.intersect(ui.clip_rect()));
    egui::ScrollArea::vertical()
        .id_salt("transcript-scroll")
        .auto_shrink(false)
        .show(&mut c, |ui| {
            for &i in hits {
                if transcript_line(ui, list.width(), &lines[i], needle, Some(i) == current, pal) {
                    clicked = Some(lines[i].0);
                }
            }
        });
    clicked
}

/// One line of the transcript with its time. True when it was clicked.
fn transcript_line(
    ui: &mut Ui,
    width: f32,
    (start, line): &(f64, String),
    needle: &str,
    current: bool,
    pal: &Pal,
) -> bool {
    let look = spec(regular(14.0), pal.text, width - 102.0, 4, 20.0);
    let g = galley(ui.painter(), line, &look);
    let (r, resp) = ui.allocate_exact_size(vec2(width, g.size().y + 16.0), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand).button(line);
    // A film has thousands of lines: only those in view are drawn.
    if !ui.is_rect_visible(r) {
        return resp.clicked();
    }
    if current || resp.hovered() {
        let color = if current { pal.fill } else { pal.fill_hover };
        ui.painter()
            .rect_filled(r.shrink2(vec2(8.0, 0.0)), round(8.0), color);
    }
    let look = spec(medium(12.0), pal.text, 64.0, 1, 20.0);
    let time = galley(ui.painter(), &crate::util::clock(*start), &look);
    let pill = Rect::from_min_size(r.min + vec2(16.0, 8.0), vec2(time.size().x + 12.0, 20.0));
    ui.painter().rect_filled(pill, round(4.0), pal.fill_hover);
    ui.painter()
        .galley(pill.min + vec2(6.0, 0.0), time, pal.text);
    let at = r.min + vec2(88.0, 8.0);
    let color = pal.link.gamma_multiply(0.3);
    mark_words(ui.painter(), at, &g, line, needle, color);
    ui.painter().galley(at, g, pal.text);
    resp.clicked()
}

/// Room for the lines, without taking over the page. `None` while there are none yet.
fn list_height(lines: Option<usize>) -> f32 {
    lines.map_or(80.0, |n| (n as f32 * 44.0 + 16.0).clamp(80.0, 380.0))
}

/// Subtitles beside a file on this computer have their place where others have an address.
pub(super) fn own_file(c: &Caption) -> PendingCaption {
    PendingCaption(std::path::PathBuf::from(&c.url), c.label.clone())
}

/// Hands a subtitle file to the player, one line at a time unless asked for as written.
fn show_subtitles(
    e: &Player,
    st: &crate::store::Settings,
    short: bool,
    PendingCaption(path, label): &PendingCaption,
) {
    if !st.sub_style.as_written {
        if let Ok(srt) = crate::subtitles::read_as_srt(path) {
            let room = crate::subtitles::line_room(
                st.caption_size,
                st.sub_style.font == crate::substyle::MONOSPACE,
                short,
            );
            let lines = crate::subtitles::one_line(&srt, room);
            if !lines.is_empty() {
                e.set_caption_text(&lines, label);
                return;
            }
        }
    }
    e.set_caption_file(path, label);
}

/// Which lines of the transcript have these words. Without any, all of them.
fn lines_with(lines: &[(f64, String)], needle: &str) -> Vec<usize> {
    (0..lines.len())
        .filter(|i| needle.is_empty() || heard(lines, *i, needle))
        .collect()
}

/// The next place after now where the words are, so that Enter again goes on to the one after;
/// from the last one back to the first.
fn next_hit(lines: &[(f64, String)], hits: &[usize], now: f64) -> Option<f64> {
    let times = || hits.iter().map(|i| lines[*i].0);
    times().find(|t| *t > now + 0.5).or_else(|| times().next())
}

/// Whether a line of the transcript has these words, also when they go on into the next line.
fn heard(lines: &[(f64, String)], i: usize, needle: &str) -> bool {
    let here = lines[i].1.to_lowercase();
    if here.contains(needle) {
        return true;
    }
    let Some(next) = lines.get(i + 1) else {
        return false;
    };
    let next = next.1.to_lowercase();
    !next.contains(needle) && format!("{here} {next}").contains(needle)
}

/// Lights up the words that were searched for.
fn mark_words(
    p: &egui::Painter,
    at: egui::Pos2,
    g: &egui::Galley,
    line: &str,
    needle: &str,
    color: Color32,
) {
    let long = needle.chars().count();
    for i in places_of(line, needle) {
        let place = |n: usize| g.pos_from_cursor(egui::text::CCursor::new(n));
        let (a, b) = (place(i), place(i + long));
        // Words cut by a line break are marked up to the end of the first line.
        let right = if (a.top() - b.top()).abs() < 1.0 {
            b.left()
        } else {
            g.size().x
        };
        p.rect_filled(
            Rect::from_min_max(pos2(a.left() - 1.0, a.top()), pos2(right + 1.0, a.bottom()))
                .translate(at.to_vec2()),
            round(3.0),
            color,
        );
    }
}

/// At which letters of the line these words begin, in capitals or not.
fn places_of(line: &str, needle: &str) -> Vec<usize> {
    let letters: Vec<char> = line.chars().collect();
    let want: Vec<char> = needle.chars().collect();
    let same = |a: &char, b: &char| a.to_lowercase().eq(b.to_lowercase());
    let mut out = Vec::new();
    let mut i = 0;
    while !want.is_empty() && i + want.len() <= letters.len() {
        if letters[i..].iter().zip(&want).all(|(a, b)| same(a, b)) {
            out.push(i);
            i += want.len();
        } else {
            i += 1;
        }
    }
    out
}

/// The subtitles in this language, which `clean_lang` has tidied.
pub(super) fn caption_in(all: &[Caption], lang: &str) -> Option<usize> {
    all.iter()
        .position(|c| crate::subtitles::clean_lang(&c.lang) == lang)
}

/// Which of these subtitles to show: the chosen ones, else those that suit best.
pub(super) fn caption_to_show(chosen: Option<usize>, all: &[Caption], pref_lang: &str) -> usize {
    chosen
        .filter(|i| *i < all.len())
        .unwrap_or_else(|| preferred_caption(all, pref_lang))
}

fn preferred_caption(all: &[Caption], pref_lang: &str) -> usize {
    let pref = pref_lang.trim().to_lowercase();
    let pref = if pref.is_empty() { "en" } else { pref.as_str() };
    let auto = |c: &Caption| c.label.to_lowercase().contains("auto");
    let matches_lang = |c: &Caption| {
        let l = c.lang.to_lowercase();
        // "fi" is Finnish, not the start of "fil".
        l == pref || l.starts_with(&format!("{pref}-")) || l.starts_with(&format!("{pref}_"))
    };
    all.iter()
        .position(|c| matches_lang(c) && !auto(c))
        .or_else(|| all.iter().position(matches_lang))
        .or_else(|| all.iter().position(|c| !auto(c)))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caption(label: &str, lang: &str) -> Caption {
        Caption {
            label: label.into(),
            lang: lang.into(),
            url: String::new(),
        }
    }

    #[test]
    fn a_choice_the_new_answer_does_not_have_gives_way_to_the_usual_one() {
        let two = [caption("German", "de"), caption("English", "en")];
        assert_eq!(caption_to_show(Some(0), &two, "en"), 0);
        assert_eq!(caption_to_show(None, &two, "en"), 1);
        // The server listed five before, and now the video comes from somewhere else.
        assert_eq!(caption_to_show(Some(4), &two, "en"), 1);
    }
    #[test]
    fn written_subtitles_in_the_right_language_come_first() {
        let all = [
            caption("Filipino", "fil"),
            caption("Finnish (auto-generated)", "fi"),
            caption("Finnish", "fi-FI"),
            caption("English", "en"),
        ];
        assert_eq!(preferred_caption(&all, "fi"), 2);
        assert_eq!(preferred_caption(&all[..2], " FI "), 1);
        assert_eq!(preferred_caption(&all, ""), 3);
        // None in that language: any that somebody wrote.
        assert_eq!(preferred_caption(&all[1..], "ja"), 1);
        assert_eq!(preferred_caption(&all[1..2], "ja"), 0);
        assert_eq!(caption_in(&all, "fi-fi"), Some(2));
        assert_eq!(caption_in(&all, "ja"), None);
    }

    fn lines() -> Vec<(f64, String)> {
        [
            (0.0, "First we go"),
            (4.0, "to the Old Mill"),
            (9.0, "and then home."),
            (15.0, "The old mill was shut."),
        ]
        .map(|(at, l)| (at, l.into()))
        .into()
    }

    #[test]
    fn words_are_found_also_across_two_lines() {
        let l = lines();
        assert_eq!(lines_with(&l, ""), [0, 1, 2, 3]);
        assert_eq!(lines_with(&l, "old mill"), [1, 3]);
        assert_eq!(lines_with(&l, "go to"), [0]);
        // Only where they begin, not also in the line that has them whole.
        assert_eq!(lines_with(&l, "home"), [2]);
        assert!(lines_with(&l, "windmill").is_empty());
    }

    #[test]
    fn enter_goes_from_one_place_to_the_next_and_round() {
        let l = lines();
        let hits = lines_with(&l, "old mill");
        assert_eq!(next_hit(&l, &hits, -1.0), Some(4.0));
        // Playing there already.
        assert_eq!(next_hit(&l, &hits, 4.0), Some(15.0));
        assert_eq!(next_hit(&l, &hits, 15.2), Some(4.0));
        assert_eq!(next_hit(&l, &[], 0.0), None);
    }

    #[test]
    fn found_words_are_marked_by_letters_not_by_bytes() {
        assert_eq!(places_of("Über Über über", "über"), [0, 5, 10]);
        assert_eq!(places_of("aaaa", "aa"), [0, 2]);
        assert!(places_of("short", "much longer").is_empty());
        assert!(places_of("anything", "").is_empty());
    }

    #[test]
    fn the_transcript_takes_little_room() {
        assert_eq!(list_height(None), 80.0);
        assert_eq!(list_height(Some(0)), 80.0);
        assert_eq!(list_height(Some(5)), 236.0);
        assert_eq!(list_height(Some(5000)), 380.0);
    }
}
