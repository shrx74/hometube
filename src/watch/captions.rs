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
                .map(|c| (std::path::PathBuf::from(&c.url), c.label.clone()))
        } else {
            w.sub_active
                .as_ref()
                .map(|s| (s.path.clone(), s.label.clone()))
        };
        if let Some((path, label)) = shown {
            show_subtitles(e, &self.store.data.settings, short, &path, &label);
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
        let pos = self.playing.engine.as_ref().map(|e| e.status().pos);
        let mut wanted = std::mem::take(&mut self.playing.transcript_find);
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let Some(t) = &mut w.transcript else { return };
        t.poll();
        let pal = self.pal;
        let width = ui.available_width();
        let list_h = match &*t {
            Load::Ready(lines) => (lines.len() as f32 * 44.0 + 16.0).clamp(80.0, 380.0),
            _ => 80.0,
        };
        let head = if t.ready().is_some() { 108.0 } else { 64.0 };
        let (area, _) = ui.allocate_exact_size(vec2(width, head + list_h), Sense::hover());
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
            spec(bold(18.0), pal.text, width - 80.0, 1, 24.0),
        );
        let mut close = false;
        if icon_button(
            ui,
            pos2(area.right() - 32.0, area.top() + 30.0),
            ICON_CLOSE,
            &pal,
            "Close transcript",
        )
        .clicked()
        {
            close = true;
        }
        ui.painter().hline(
            area.x_range(),
            area.top() + head - 4.0,
            Stroke::new(1.0, pal.line),
        );
        let list = Rect::from_min_max(
            pos2(area.left() + 1.0, area.top() + head - 3.0),
            area.max - vec2(1.0, 8.0),
        );
        let mut jump = false;
        if t.ready().is_some() {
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
        let needle = wanted.trim().to_lowercase();
        self.moves.no_swipe_rects.push(list);
        let mut seek = None;
        match &*t {
            Load::Ready(lines) => {
                let now = pos.unwrap_or(-1.0);
                let current = lines.iter().rposition(|(s, _)| *s <= now);
                let hits: Vec<usize> = (0..lines.len())
                    .filter(|i| needle.is_empty() || heard(lines, *i, &needle))
                    .collect();
                if jump && !needle.is_empty() {
                    // The next place after now, so Enter again goes on to the one after.
                    let next = hits
                        .iter()
                        .find(|i| lines[**i].0 > now + 0.5)
                        .or(hits.first());
                    seek = next.map(|i| lines[*i].0);
                }
                if hits.is_empty() {
                    text(
                        ui.painter(),
                        list.min + vec2(16.0, 16.0),
                        "Nobody says that in this video.",
                        spec(regular(14.0), pal.sub, width - 32.0, 1, 20.0),
                    );
                }
                let mut c = ui.new_child(UiBuilder::new().max_rect(list).id_salt("transcript"));
                c.set_clip_rect(list.intersect(ui.clip_rect()));
                egui::ScrollArea::vertical()
                    .id_salt("transcript-scroll")
                    .auto_shrink(false)
                    .show(&mut c, |ui| {
                        for i in hits {
                            let (start, line) = &lines[i];
                            let g = galley(
                                ui.painter(),
                                line,
                                &spec(regular(14.0), pal.text, width - 104.0, 4, 20.0),
                            );
                            let h = g.size().y + 16.0;
                            let (r, resp) =
                                ui.allocate_exact_size(vec2(width - 2.0, h), Sense::click());
                            let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                            if Some(i) == current {
                                ui.painter().rect_filled(
                                    r.shrink2(vec2(8.0, 0.0)),
                                    round(8.0),
                                    pal.fill,
                                );
                            } else if resp.hovered() {
                                ui.painter().rect_filled(
                                    r.shrink2(vec2(8.0, 0.0)),
                                    round(8.0),
                                    pal.fill_hover,
                                );
                            }
                            let stamp = crate::util::clock(*start);
                            let sg = galley(
                                ui.painter(),
                                &stamp,
                                &spec(medium(12.0), pal.text, 64.0, 1, 20.0),
                            );
                            let pill_r = Rect::from_min_size(
                                pos2(r.left() + 16.0, r.top() + 8.0),
                                vec2(sg.size().x + 12.0, 20.0),
                            );
                            ui.painter().rect_filled(pill_r, round(4.0), pal.fill_hover);
                            ui.painter()
                                .galley(pill_r.min + vec2(6.0, 0.0), sg, pal.text);
                            let at = pos2(r.left() + 88.0, r.top() + 8.0);
                            mark_words(
                                ui.painter(),
                                at,
                                &g,
                                line,
                                &needle,
                                pal.link.gamma_multiply(0.3),
                            );
                            ui.painter().galley(at, g, pal.text);
                            if resp.clicked() {
                                seek = Some(*start);
                            }
                        }
                    });
            }
            Load::Failed(e) => {
                text(
                    ui.painter(),
                    list.min + vec2(16.0, 16.0),
                    e,
                    spec(regular(14.0), pal.sub, width - 32.0, 4, 20.0),
                );
            }
            _ => {
                text(
                    ui.painter(),
                    list.min + vec2(16.0, 16.0),
                    "Getting the transcript…",
                    spec(regular(14.0), pal.sub, width - 32.0, 1, 20.0),
                );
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
        let loaded = self.status().loaded;
        let short = self.route() == Route::Shorts;
        let sub_cache = self.sub_cache_dir();
        let api = self.api.clone();
        let dl = self.downloads.clone();
        let mut toast_msg: Option<String> = None;
        {
            let Some(w) = &mut self.playing.watch else {
                return;
            };
            let norm = crate::subtitles::clean_lang(lang);
            if w.is_local {
                let Some(d) = w.details.ready() else { return };
                if d.captions.is_empty() {
                    toast_msg = Some("This video has no subtitles".into());
                } else {
                    let idx = d
                        .captions
                        .iter()
                        .position(|c| crate::subtitles::clean_lang(&c.lang) == norm)
                        .unwrap_or_else(|| preferred_caption(&d.captions, lang));
                    let cap = d.captions[idx].clone();
                    w.caption = Some(idx);
                    w.sub_wanted = true;
                    let path = std::path::PathBuf::from(&cap.url);
                    if loaded {
                        if let Some(e) = &self.playing.engine {
                            show_subtitles(e, &self.store.data.settings, short, &path, &cap.label);
                        }
                    } else {
                        self.playing.caption_due = Some(PendingCaption(path, cap.label));
                    }
                }
            } else {
                let id = w.video.id.clone();
                let server_caps = w
                    .details
                    .ready()
                    .map(|d| d.captions.clone())
                    .unwrap_or_default();
                let match_idx = server_caps
                    .iter()
                    .position(|c| crate::subtitles::clean_lang(&c.lang) == norm);
                if let Some(path) = crate::subtitles::cached_path(&sub_cache, &id, &norm) {
                    let label = match_idx
                        .and_then(|i| server_caps.get(i))
                        .map(|c| c.label.clone())
                        .unwrap_or_else(|| norm.to_uppercase());
                    w.sub_active = Some(crate::subtitles::SubFetchResult {
                        path: path.clone(),
                        lang: norm.clone(),
                        label: label.clone(),
                    });
                    w.sub_wanted = true;
                    w.caption = match_idx;
                    if loaded {
                        if let Some(e) = &self.playing.engine {
                            show_subtitles(e, &self.store.data.settings, short, &path, &label);
                        }
                    } else {
                        self.playing.caption_due = Some(PendingCaption(path, label));
                    }
                } else if allow_ytdlp
                    && w.sub_attempted.contains(&norm)
                    && w.sub_active.as_ref().map(|s| s.lang.as_str()) != Some(norm.as_str())
                {
                    toast_msg =
                        Some("Subtitles couldn't be fetched for this language earlier.".into());
                } else {
                    if allow_ytdlp {
                        w.sub_attempted.insert(norm.clone());
                    }
                    w.sub_wanted = true;
                    w.caption = match_idx;
                    let cache = sub_cache;
                    w.sub_job = Some(Fetch::run(ctx, move || {
                        crate::subtitles::fetch_subtitle(
                            &api,
                            &dl,
                            &cache,
                            &id,
                            &norm,
                            &server_caps,
                            allow_ytdlp,
                        )
                    }));
                }
            }
        }
        if let Some(msg) = toast_msg {
            self.toast(&msg);
        }
    }

    pub fn choose_caption(&mut self, ctx: &egui::Context, which: Option<usize>) {
        let cap_lang = self.store.data.settings.caption_lang.clone();
        let loaded = self.status().loaded;
        let short = self.route() == Route::Shorts;
        let req_lang: Option<String>;
        {
            let Some(w) = &mut self.playing.watch else {
                return;
            };
            match which {
                None => {
                    w.sub_wanted = false;
                    w.caption = None;
                    self.playing.caption_due = None;
                    self.store.data.settings.captions = false;
                    self.store.touch();
                    if let Some(e) = &self.playing.engine {
                        e.set_caption(None);
                    }
                    return;
                }
                Some(i) => {
                    self.store.data.settings.captions = true;
                    self.store.touch();
                    if w.is_local {
                        w.caption = Some(i);
                        w.sub_wanted = true;
                        let track = w.details.ready().and_then(|d| d.captions.get(i).cloned());
                        if let Some(c) = track {
                            let path = std::path::PathBuf::from(&c.url);
                            if loaded {
                                if let Some(e) = &self.playing.engine {
                                    show_subtitles(
                                        e,
                                        &self.store.data.settings,
                                        short,
                                        &path,
                                        &c.label,
                                    );
                                }
                            } else {
                                self.playing.caption_due = Some(PendingCaption(path, c.label));
                            }
                        }
                        return;
                    }
                    w.caption = Some(i);
                    req_lang = Some(
                        w.details
                            .ready()
                            .and_then(|d| d.captions.get(i).map(|c| c.lang.clone()))
                            .unwrap_or(cap_lang),
                    );
                }
            }
        }
        if let Some(lang) = req_lang {
            self.request_subtitles(ctx, &lang);
        }
    }

    pub fn toggle_captions(&mut self, ctx: &egui::Context) {
        let cap_lang = self.store.data.settings.caption_lang.clone();
        let (is_on, is_local, local_empty, req_lang, local_idx) = {
            let Some(w) = &self.playing.watch else { return };
            let is_on = w.sub_wanted || w.caption.is_some();
            if is_on {
                (true, w.is_local, false, None, None)
            } else if w.is_local {
                let Some(d) = w.details.ready() else { return };
                if d.captions.is_empty() {
                    (false, true, true, None, None)
                } else {
                    (
                        false,
                        true,
                        false,
                        None,
                        Some(preferred_caption(&d.captions, &cap_lang)),
                    )
                }
            } else {
                let lang = w
                    .details
                    .ready()
                    .filter(|d| !d.captions.is_empty())
                    .map(|d| {
                        d.captions[preferred_caption(&d.captions, &cap_lang)]
                            .lang
                            .clone()
                    })
                    .unwrap_or(cap_lang);
                (false, false, false, Some(lang), None)
            }
        };
        if is_on {
            self.choose_caption(ctx, None);
        } else if is_local {
            if local_empty {
                self.toast("This video has no subtitles");
            } else if let Some(i) = local_idx {
                self.choose_caption(ctx, Some(i));
            }
        } else if let Some(lang) = req_lang {
            self.store.data.settings.captions = true;
            self.store.touch();
            self.request_subtitles(ctx, &lang);
        }
    }
}

/// Hands a subtitle file to the player, one line at a time unless asked for as written.
pub(super) fn show_subtitles(
    e: &Player,
    st: &crate::store::Settings,
    short: bool,
    path: &std::path::Path,
    label: &str,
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
    if needle.is_empty() {
        return;
    }
    let letters: Vec<char> = line.chars().collect();
    let want: Vec<char> = needle.chars().collect();
    let same = |a: char, b: char| a.to_lowercase().eq(b.to_lowercase());
    let mut i = 0;
    while i + want.len() <= letters.len() {
        if !(0..want.len()).all(|k| same(letters[i + k], want[k])) {
            i += 1;
            continue;
        }
        let place = |n: usize| g.pos_from_cursor(egui::text::CCursor::new(n));
        let (a, b) = (place(i), place(i + want.len()));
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
        i += want.len();
    }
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
}
