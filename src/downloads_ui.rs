//! The Downloads tab, the window that asks how to save a video, and its part of the settings.

use crate::api::*;
use crate::app::{cx, note, text_field, App};
use crate::downloads::{self, bytes_text, DlOptions, Job, News, Probe, Rules, State};
use crate::settings_ui::{choice_row, panel_card, toggle_row};
use crate::store::Settings;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Id, Rect, Sense, Stroke, Ui, UiBuilder};
use egui_material_icons::icons::*;
use std::path::PathBuf;

/// The open download window.
pub struct Sheet {
    videos: Vec<Video>,
    /// The playlist's name when there is more than one video.
    title: String,
    opts: DlOptions,
    probe: Load<Probe>,
    more: bool,
    remember: bool,
    problem: String,
}

const USUAL: [i64; 8] = [2160, 1440, 1080, 720, 480, 360, 240, 144];
const CONTAINERS: [(&str, &str); 3] = [("mp4", "MP4"), ("mkv", "MKV"), ("webm", "WebM")];
const CODECS: [(&str, &str); 4] = [
    ("", "Automatic"),
    ("h264", "H.264"),
    ("vp9", "VP9"),
    ("av01", "AV1"),
];
const AUDIO: [(&str, &str); 6] = [
    ("mp3", "MP3"),
    ("m4a", "M4A"),
    ("opus", "Opus"),
    ("flac", "FLAC"),
    ("wav", "WAV"),
    ("original", "Original"),
];
const RATES: [(u32, &str); 5] = [
    (0, "Best"),
    (320, "320 kbps"),
    (256, "256 kbps"),
    (192, "192 kbps"),
    (128, "128 kbps"),
];
const BROWSERS: [(&str, &str); 8] = [
    ("", "None"),
    ("firefox", "Firefox"),
    ("chrome", "Chrome"),
    ("chromium", "Chromium"),
    ("brave", "Brave"),
    ("edge", "Edge"),
    ("vivaldi", "Vivaldi"),
    ("opera", "Opera"),
];
const LIMITS: [(u32, &str); 6] = [
    (0, "No limit"),
    (500, "500 KB/s"),
    (1000, "1 MB/s"),
    (2000, "2 MB/s"),
    (5000, "5 MB/s"),
    (10000, "10 MB/s"),
];

/// A label on the left and chips on the right.
fn line(ui: &mut Ui, pal: &Pal, label: &str, options: &[String], on: usize) -> Option<usize> {
    let width = ui.available_width();
    let left = 132.0;
    let top = ui.cursor().min;
    let (press, h) = ui
        .push_id(label, |ui| {
            chips(ui, top + vec2(left, 0.0), width - left, options, on, pal)
        })
        .inner;
    text(
        ui.painter(),
        top + vec2(0.0, 6.0),
        label,
        spec(medium(14.0), pal.text, left - 12.0, 1, 20.0),
    );
    ui.allocate_exact_size(vec2(width, h + 14.0), Sense::hover());
    press
}

fn pick<T: PartialEq + Clone>(
    ui: &mut Ui,
    pal: &Pal,
    label: &str,
    options: &[(T, &str)],
    value: &mut T,
) {
    let names: Vec<String> = options.iter().map(|o| o.1.to_string()).collect();
    let on = options
        .iter()
        .position(|o| o.0 == *value)
        .unwrap_or(usize::MAX);
    if let Some(i) = line(ui, pal, label, &names, on) {
        *value = options[i].0.clone();
    }
}

fn pick_text(ui: &mut Ui, pal: &Pal, label: &str, options: &[(&str, &str)], value: &mut String) {
    let names: Vec<String> = options.iter().map(|o| o.1.to_string()).collect();
    let on = options
        .iter()
        .position(|o| o.0 == value)
        .unwrap_or(usize::MAX);
    if let Some(i) = line(ui, pal, label, &names, on) {
        *value = options[i].0.into();
    }
}

/// A label on the left and one or two fields on the right.
fn fields(ui: &mut Ui, pal: &Pal, label: &str, list: &mut [(&str, &mut String)]) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::hover());
    text(
        ui.painter(),
        r.min + vec2(0.0, 12.0),
        label,
        spec(medium(14.0), pal.text, 120.0, 1, 20.0),
    );
    let gap = 10.0;
    let n = list.len() as f32;
    let w = ((r.width() - 132.0 - gap * (n - 1.0)) / n).max(80.0);
    for (i, (hint, value)) in list.iter_mut().enumerate() {
        let at = pos2(r.left() + 132.0 + i as f32 * (w + gap), r.top());
        let mut c = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_size(at, vec2(w, 44.0)))
                .id_salt((label, i)),
        );
        text_field(&mut c, value, hint, w, pal);
    }
}

/// Every choice there is for a download. `probe` is what one particular video offers.
fn options_form(
    ui: &mut Ui,
    pal: &Pal,
    o: &mut DlOptions,
    probe: Option<&Probe>,
    one: bool,
    more: bool,
) {
    let mut kind = o.audio_only as usize;
    if let Some(i) = line(
        ui,
        pal,
        "Save as",
        &["Video".to_string(), "Audio only".to_string()],
        kind,
    ) {
        kind = i;
        if o.audio_only != (i == 1) {
            o.exact.clear();
        }
    }
    o.audio_only = kind == 1;
    if o.audio_only {
        pick_text(ui, pal, "Format", &AUDIO, &mut o.audio_format);
        if matches!(o.audio_format.as_str(), "mp3" | "m4a" | "opus") {
            pick(ui, pal, "Quality", &RATES, &mut o.audio_rate);
        }
        if let Some(p) = probe.filter(|p| p.audio_size > 0) {
            let size = bytes_text(p.audio_size);
            note(ui, &format!("The original sound is {size}."), pal);
            ui.add_space(8.0);
        }
    } else {
        let offered: Vec<(i64, u64)> = probe
            .map(|p| p.heights.clone())
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| USUAL.iter().map(|h| (*h, 0)).collect());
        let mut names = vec!["Best".to_string()];
        names.extend(offered.iter().map(|(h, size)| {
            if *size > 0 {
                format!("{h}p · {}", bytes_text(*size))
            } else {
                format!("{h}p")
            }
        }));
        let on = if !o.exact.is_empty() {
            usize::MAX
        } else if o.height == 0 {
            0
        } else {
            offered
                .iter()
                .position(|x| x.0 <= o.height)
                .unwrap_or(offered.len() - 1)
                + 1
        };
        if let Some(i) = line(ui, pal, "Quality", &names, on) {
            o.exact.clear();
            o.height = if i == 0 { 0 } else { offered[i - 1].0 };
        }
        pick_text(ui, pal, "Format", &CONTAINERS, &mut o.container);
    }
    if !more {
        return;
    }
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.top(), Stroke::new(1.0, pal.line));
    if !o.audio_only {
        pick_text(ui, pal, "Video codec", &CODECS, &mut o.codec);
        pick(
            ui,
            pal,
            "Frame rate",
            &[(false, "As uploaded"), (true, "30 at most")],
            &mut o.cap_30,
        );
    }
    if one {
        fields(
            ui,
            pal,
            "Only a part",
            &mut [
                ("From, like 0:30", &mut o.from),
                ("To, like 1:45", &mut o.to),
            ],
        );
        if !o.from.trim().is_empty() || !o.to.trim().is_empty() {
            toggle_row(
                ui,
                "Cut at the exact moment",
                "Slower. Without it, a part can begin a few seconds early.",
                &mut o.exact_cuts,
                pal,
            );
        }
        if let Some(p) = probe.filter(|p| !p.streams.is_empty()) {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
            text(
                ui.painter(),
                r.min + vec2(0.0, 8.0),
                "Exact stream",
                spec(medium(14.0), pal.text, 120.0, 1, 20.0),
            );
            let shown = p
                .streams
                .iter()
                .find(|s| !o.exact.is_empty() && s.pick == o.exact)
                .map(|s| s.label.clone())
                .unwrap_or("Automatic".into());
            let b = pill(
                ui,
                r.min + vec2(132.0, 0.0),
                Some(ICON_TUNE),
                &shown,
                Tone::Soft,
                pal,
            );
            dropdown(&b, 380.0, pal, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        let auto = o.exact.is_empty();
                        if menu_item(ui, auto.then_some(ICON_CHECK), "Automatic", pal) {
                            o.exact.clear();
                        }
                        for s in p.streams.iter().filter(|s| s.audio == o.audio_only) {
                            let on = s.pick == o.exact;
                            let label = format!("{}   #{}", s.label, s.id);
                            if menu_item(ui, on.then_some(ICON_CHECK), &label, pal) {
                                o.exact = s.pick.clone();
                            }
                        }
                    });
            });
        }
    }
    fields(
        ui,
        pal,
        "Spoken language",
        &mut [("The video's own, or a code like es", &mut o.audio_lang)],
    );
    toggle_row(
        ui,
        "Subtitles",
        "Saved next to the file, and ready when you watch offline.",
        &mut o.subs,
        pal,
    );
    if o.subs {
        fields(
            ui,
            pal,
            "Languages",
            &mut [("Codes like en, fr, or all", &mut o.sub_langs)],
        );
        if let Some(p) = probe.filter(|p| !p.langs.is_empty()) {
            let some: Vec<&str> = p.langs.iter().take(14).map(|s| s.as_str()).collect();
            note(
                ui,
                &format!(
                    "This video has: {}{}",
                    some.join(", "),
                    if p.langs.len() > 14 { "…" } else { "" }
                ),
                pal,
            );
        }
        toggle_row(
            ui,
            "Use automatic subtitles too",
            "When nobody wrote any for the video.",
            &mut o.sub_auto,
            pal,
        );
        if !o.audio_only {
            toggle_row(
                ui,
                "Put subtitles inside the video as well",
                "So other players find them too.",
                &mut o.sub_embed,
                pal,
            );
        }
    }
    pick(
        ui,
        pal,
        "Sponsor parts",
        &[(0u8, "Keep"), (1, "Mark as chapters"), (2, "Cut out")],
        &mut o.sponsor,
    );
    toggle_row(
        ui,
        "Cover picture",
        "Puts the thumbnail inside the file.",
        &mut o.cover,
        pal,
    );
    toggle_row(
        ui,
        "Title, channel and date",
        "Writes them into the file for other players.",
        &mut o.meta,
        pal,
    );
    toggle_row(
        ui,
        "Chapters",
        "Keeps the video's chapters in the file.",
        &mut o.chapters,
        pal,
    );
    pick(
        ui,
        pal,
        "File name",
        &[
            (0u8, "Title"),
            (1, "Channel - Title"),
            (2, "Date - Title"),
        ],
        &mut o.naming,
    );
    toggle_row(
        ui,
        "A folder for each channel",
        "Inside your download folder.",
        &mut o.channel_folder,
        pal,
    );
    fields(
        ui,
        pal,
        "Extra options",
        &mut [("More yt-dlp options, if you know them", &mut o.extra)],
    );
}

fn progress_bar(ui: &Ui, r: Rect, part: Option<f32>, live: bool, pal: &Pal) {
    ui.painter().rect_filled(r, round(2.0), pal.fill_hover);
    let done = match part {
        Some(p) => Rect::from_min_size(r.min, vec2(r.width() * p, r.height())),
        None if live => {
            // Something is happening, nobody knows how long: a piece that wanders.
            ui.ctx().request_repaint();
            let t = (ui.input(|i| i.time) as f32 * 0.6).fract();
            let w = r.width() * 0.25;
            Rect::from_min_size(pos2(r.left() + (r.width() + w) * t - w, r.top()), vec2(w, r.height()))
                .intersect(r)
        }
        None => return,
    };
    ui.painter()
        .rect_filled(done, round(2.0), if live { pal.red } else { pal.sub });
}

impl App {
    pub fn download_root(&self) -> PathBuf {
        if let Some(d) = &self.opts.download_dir {
            return d.clone();
        }
        let own = self.store.data.settings.download_dir.trim();
        if own.is_empty() {
            downloads::default_folder()
        } else {
            own.into()
        }
    }

    /// Opens the download window, or starts at once if the person prefers that.
    pub fn ask_download(&mut self, ctx: &egui::Context, videos: Vec<Video>, title: String) {
        let videos: Vec<Video> = videos
            .iter()
            .map(downloads::online)
            .filter(|v| crate::util::is_id(&v.id) && !v.live && !v.upcoming)
            .collect();
        if videos.is_empty() {
            self.toast("Live and upcoming videos can't be downloaded yet");
            return;
        }
        let opts = self.store.data.settings.dl.clone();
        if !self.store.data.settings.dl_ask {
            self.start_downloads(videos, opts, &title);
            return;
        }
        let probe = if videos.len() == 1 && self.downloads.allowed {
            let (d, id) = (self.downloads.clone(), videos[0].id.clone());
            Load::start(ctx, move || d.probe(&id))
        } else {
            Load::Idle
        };
        self.sheet = Some(Sheet {
            videos,
            title,
            opts,
            probe,
            more: false,
            remember: false,
            problem: String::new(),
        });
    }

    fn start_downloads(&mut self, videos: Vec<Video>, opts: DlOptions, title: &str) {
        if !self.downloads.allowed {
            self.toast("Downloads are off during a check");
            return;
        }
        let root = self.download_root();
        let folder = if videos.len() > 1 && opts.playlist_folder {
            title
        } else {
            ""
        };
        let n = videos.len();
        for v in videos {
            self.downloads.add(v, opts.clone(), root.clone(), folder);
        }
        self.toast(&if n == 1 {
            "Download started. See it in Downloads".to_string()
        } else {
            format!("{n} downloads added. See them in Downloads")
        });
    }

    /// Once per frame: takes in what the background work has to say.
    pub fn tick_downloads(&mut self) {
        let rules = Rules::of(&self.store.data.settings);
        if self.dl_rules != rules {
            self.dl_rules = rules.clone();
            self.downloads.set_rules(rules);
        }
        let root = self.download_root();
        while let Some(n) = self.downloads.news() {
            match n {
                News::Done(title) => {
                    self.downloads.library.look(&root, 0);
                    self.toast(&format!("Downloaded {title}"));
                }
                News::Failed(title) => {
                    let name = if title.is_empty() { "A video" } else { &title };
                    self.toast(&format!("{name} didn't download. See Downloads"));
                }
            }
        }
        if let Some(r) = self.dl_pick.as_ref().and_then(|p| p.take()) {
            self.dl_pick = None;
            match r {
                Ok(p) => {
                    self.store.data.settings.download_dir = p.to_string_lossy().into_owned();
                    self.store.touch();
                    self.downloads.library.look(&p, 0);
                    self.toast("Downloads go to the new folder from now on");
                }
                Err(e) if !e.is_empty() => self.toast(&e),
                Err(_) => {}
            }
        }
        if let Some(r) = self.dl_update.as_ref().and_then(|p| p.take()) {
            self.dl_update = None;
            match r {
                Ok(v) => self.toast(&format!("The downloader is up to date ({v})")),
                Err(e) => self.toast(&e),
            }
        }
        if let Some(r) = self.dl_list.as_ref().and_then(|p| p.take()) {
            self.dl_list = None;
            match r {
                Ok(p) => self.acts.push(Act::Download(p.videos, p.title)),
                Err(e) => self.toast(&e),
            }
        }
        if let Some(s) = &mut self.sheet {
            s.probe.poll();
        }
    }

    pub fn change_download_folder(&mut self, ctx: &egui::Context) {
        if self.dl_pick.is_none() {
            let now = self.download_root();
            self.dl_pick = Some(Fetch::run(ctx, move || downloads::choose_folder(&now)));
        }
    }

    // ------------------------------------------------------------ the window

    pub fn download_sheet(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.sheet.take() else {
            return;
        };
        // The window is as light as a chip on the page, so its own chips are a shade lighter.
        let mut pal = self.pal;
        pal.fill = pal.fill_hover;
        pal.fill_hover = mix(pal.fill_hover, pal.text, 0.12);
        let screen = ctx.content_rect();
        let width = 640.0f32.min(screen.width() - 80.0);
        let mut keep = true;
        let mut go = false;
        let shown = egui::Modal::new(Id::unique("download-sheet"))
            .frame(menu_frame(&pal).inner_margin(24))
            .show(ctx, |ui| {
                ui.set_width(width);
                self.sheet_head(ui, &s, width);
                let room = (screen.height() - 390.0).max(140.0);
                egui::ScrollArea::vertical()
                    .id_salt("download-options")
                    .max_height(room)
                    .show(ui, |ui| {
                        ui.set_width(width - 14.0);
                        let one = s.videos.len() == 1;
                        options_form(ui, &pal, &mut s.opts, s.probe.ready(), one, s.more);
                        if !one {
                            toggle_row(
                                ui,
                                "A folder for this playlist",
                                &s.title,
                                &mut s.opts.playlist_folder,
                                &pal,
                            );
                        }
                        let (r, _) =
                            ui.allocate_exact_size(vec2(width - 14.0, 40.0), Sense::hover());
                        let (ic, label) = if s.more {
                            (ICON_KEYBOARD_ARROW_UP, "Fewer options")
                        } else {
                            (ICON_KEYBOARD_ARROW_DOWN, "All options")
                        };
                        if pill(ui, r.min, Some(ic), label, Tone::Soft, &pal).clicked() {
                            s.more = !s.more;
                        }
                    });
                ui.add_space(10.0);
                if !downloads::has_ffmpeg() {
                    note(
                        ui,
                        "ffmpeg isn't installed, so only simple files up to 360p can be saved. Install it to get every quality and format.",
                        &pal,
                    );
                    ui.add_space(6.0);
                }
                let (r, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
                icon(
                    ui.painter(),
                    r.left_center() + vec2(10.0, 0.0),
                    ICON_FOLDER.outlined(),
                    20.0,
                    pal.sub,
                );
                let change = "Change";
                let g = galley(
                    ui.painter(),
                    change,
                    &spec(medium(14.0), pal.link, 100.0, 1, 20.0),
                );
                let cr = Rect::from_min_size(
                    pos2(r.right() - g.size().x, r.center().y - 10.0),
                    g.size(),
                );
                ui.painter().galley(cr.min, g, pal.link);
                if hit(ui, cr.expand(6.0), "dl-change").clicked() {
                    self.change_download_folder(ui.ctx());
                }
                text(
                    ui.painter(),
                    pos2(r.left() + 28.0, r.center().y - 10.0),
                    &downloads::short_path(&self.download_root()),
                    spec(regular(14.0), pal.sub, cr.left() - r.left() - 44.0, 1, 20.0),
                );
                if !s.problem.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(width, 26.0), Sense::hover());
                    text(
                        ui.painter(),
                        r.min + vec2(0.0, 4.0),
                        &s.problem,
                        spec(regular(14.0), pal.red, width, 1, 20.0),
                    );
                }
                ui.add_space(10.0);
                let (r, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
                let sw = Rect::from_min_size(r.min + vec2(0.0, 7.0), vec2(40.0, 22.0));
                if switch(ui, sw, s.remember, ui.scope_id().with("dl-remember"), &pal).clicked() {
                    s.remember = !s.remember;
                }
                text(
                    ui.painter(),
                    r.min + vec2(50.0, 8.0),
                    "Remember these choices",
                    spec(regular(14.0), pal.sub, 220.0, 1, 20.0),
                );
                let ok_label = if s.videos.len() == 1 {
                    "Download".to_string()
                } else {
                    format!("Download {}", s.videos.len())
                };
                let ok = pill_width(ui, true, &ok_label);
                let no = pill_width(ui, false, "Cancel");
                if pill(
                    ui,
                    pos2(r.right() - ok - 8.0 - no, r.top()),
                    None,
                    "Cancel",
                    Tone::Plain,
                    &pal,
                )
                .clicked()
                {
                    keep = false;
                }
                if pill(
                    ui,
                    pos2(r.right() - ok, r.top()),
                    Some(ICON_DOWNLOAD),
                    &ok_label,
                    Tone::Strong,
                    &pal,
                )
                .clicked()
                {
                    match s.opts.clip() {
                        Ok(_) => go = true,
                        Err(e) => s.problem = e,
                    }
                }
            });
        if go {
            if s.remember {
                self.store.data.settings.dl = DlOptions {
                    from: String::new(),
                    to: String::new(),
                    exact: String::new(),
                    ..s.opts.clone()
                };
                self.store.touch();
            }
            if let (Some(p), [v]) = (s.probe.ready(), s.videos.as_mut_slice()) {
                if v.title.is_empty() {
                    v.title = p.title.clone();
                    v.author = p.author.clone();
                    v.length = p.length;
                }
            }
            self.start_downloads(s.videos, s.opts, &s.title);
            return;
        }
        if keep && !shown.should_close() {
            self.sheet = Some(s);
        }
    }

    fn sheet_head(&mut self, ui: &mut Ui, s: &Sheet, width: f32) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(width, 90.0), Sense::hover());
        let pic = Rect::from_min_size(r.min, vec2(160.0, 90.0));
        let first = s.videos[0].clone();
        thumb(ui, &mut cx!(self), pic, &first, 8.0);
        let probe = s.probe.ready();
        let (title, by) = if s.videos.len() > 1 {
            (
                format!("Download {} videos", s.videos.len()),
                s.title.clone(),
            )
        } else {
            let pick = |a: &str, b: Option<&String>, c: &str| {
                if a.is_empty() {
                    b.cloned().unwrap_or(c.into())
                } else {
                    a.to_string()
                }
            };
            (
                pick(&first.title, probe.map(|p| &p.title), "Download video"),
                pick(&first.author, probe.map(|p| &p.author), ""),
            )
        };
        let x = pic.right() + 16.0;
        let w = r.right() - x;
        let h = text(
            ui.painter(),
            pos2(x, r.top()),
            &title,
            spec(medium(17.0), pal.text, w, 2, 24.0),
        )
        .y;
        text(
            ui.painter(),
            pos2(x, r.top() + h + 2.0),
            &by,
            spec(regular(13.0), pal.sub, w, 1, 18.0),
        );
        let state = match &s.probe {
            Load::Busy(_) if self.downloads.version().is_none() => {
                "Getting the downloader, only this once…"
            }
            Load::Busy(_) => "Looking up the available qualities…",
            Load::Failed(e) => e,
            _ => "",
        };
        if !state.is_empty() {
            let mut sx = x;
            if matches!(s.probe, Load::Busy(_)) {
                spinner(ui, pos2(x + 7.0, r.top() + 81.0), 6.0, pal.sub);
                sx += 22.0;
            }
            text(
                ui.painter(),
                pos2(sx, r.top() + 72.0),
                state,
                spec(regular(13.0), pal.sub, r.right() - sx, 1, 18.0),
            );
        }
        ui.add_space(18.0);
    }

    // ------------------------------------------------------------ the tab

    pub fn downloads_page(&mut self, ui: &mut Ui) {
        let root = self.download_root();
        self.downloads.library.look(&root, 4);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs(4));
        let items = self.downloads.library.items();
        let jobs = self.downloads.jobs();
        // Scrolls by itself, so the parts below share one closure.
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let width = ui.available_width();
            app.page_title(ui, Some(ICON_DOWNLOAD), "Downloads");

            // Where they are, and buttons for it.
            let (r, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
            let open_w = pill_width(ui, true, "Open folder");
            let change_w = pill_width(ui, true, "Change folder");
            let bx = r.right() - open_w - change_w - 8.0;
            let size: u64 = items.iter().map(|i| i.size).sum();
            let facts = if items.is_empty() {
                downloads::short_path(&root)
            } else {
                format!(
                    "{} file{} • {} • {}",
                    items.len(),
                    if items.len() == 1 { "" } else { "s" },
                    bytes_text(size),
                    downloads::short_path(&root)
                )
            };
            text(
                ui.painter(),
                r.min + vec2(0.0, 8.0),
                &facts,
                spec(regular(14.0), pal.sub, (bx - r.left() - 16.0).max(60.0), 1, 20.0),
            );
            if pill(
                ui,
                pos2(bx, r.top()),
                Some(ICON_FOLDER_OPEN.outlined()),
                "Open folder",
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                app.acts.push(Act::Reveal(root.clone()));
            }
            if pill(
                ui,
                pos2(bx + open_w + 8.0, r.top()),
                Some(ICON_EDIT.outlined()),
                "Change folder",
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                app.change_download_folder(ui.ctx());
            }

            // A pasted address.
            let (r, _) = ui.allocate_exact_size(vec2(width, 60.0), Sense::hover());
            let button = pill_width(ui, true, "Download");
            let fw = (width - button - 12.0).min(560.0);
            let mut c = ui.new_child(
                UiBuilder::new()
                    .max_rect(Rect::from_min_size(r.min, vec2(fw, 44.0)))
                    .id_salt("dl-link"),
            );
            let f = text_field(
                &mut c,
                &mut app.dl_link,
                "Paste a video or playlist link",
                fw,
                &pal,
            );
            let entered = f.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if pill(
                ui,
                r.min + vec2(fw + 12.0, 4.0),
                Some(ICON_DOWNLOAD),
                "Download",
                Tone::Strong,
                &pal,
            )
            .clicked()
                || entered
            {
                app.download_link(ui.ctx());
            }
            if app.dl_list.is_some() {
                spinner(
                    ui,
                    r.min + vec2(fw + button + 34.0, 22.0),
                    9.0,
                    pal.sub,
                );
            }

            if !jobs.is_empty() {
                app.job_list(ui, &jobs);
            }
            app.shelf(ui, &items, jobs.is_empty());
        });
    }

    fn download_link(&mut self, ctx: &egui::Context) {
        let raw = self.dl_link.trim().to_string();
        let link = parse_link(&raw).or(is_id(&raw).then(|| Link::Video(raw.clone(), 0.0)));
        match link {
            Some(Link::Video(id, _)) => {
                let v = Video {
                    id,
                    ..Default::default()
                };
                self.acts.push(Act::Download(vec![v], String::new()));
                self.dl_link.clear();
            }
            Some(Link::Playlist(id)) => {
                let api = self.api.clone();
                self.dl_list = Some(Fetch::run(ctx, move || api.playlist(&id)));
                self.dl_link.clear();
            }
            Some(_) => self.toast("Open the channel to download its videos one by one"),
            None if raw.is_empty() => {}
            None => self.toast("That doesn't look like a video or playlist link"),
        }
    }

    fn job_list(&mut self, ui: &mut Ui, jobs: &[Job]) {
        let pal = self.pal;
        let width = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
        text(
            ui.painter(),
            r.min + vec2(0.0, 10.0),
            "In progress",
            spec(bold(20.0), pal.text, 300.0, 1, 28.0),
        );
        if jobs.len() > 1 {
            let going = jobs
                .iter()
                .any(|j| matches!(j.state, State::Running | State::Waiting));
            let label = if going { "Pause all" } else { "Resume all" };
            let w = pill_width(ui, true, label);
            let ic = if going { ICON_PAUSE } else { ICON_PLAY_ARROW };
            if pill(
                ui,
                pos2(r.right() - w, r.top() + 6.0),
                Some(ic),
                label,
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                for j in jobs {
                    if !going {
                        self.downloads.resume(j.id);
                    } else if matches!(j.state, State::Running | State::Waiting) {
                        self.downloads.pause(j.id);
                    }
                }
            }
        }
        for j in jobs {
            let (r, _) = ui.allocate_exact_size(vec2(width, 100.0), Sense::hover());
            if !ui.is_rect_visible(r) {
                continue;
            }
            let r = Rect::from_min_size(r.min, vec2(width, 92.0));
            ui.painter().rect_filled(r, round(12.0), pal.card);
            let pic = Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(121.0, 68.0));
            thumb(ui, &mut cx!(self), pic, &j.video, 8.0);
            let x = pic.right() + 16.0;
            let w = (r.right() - x - 108.0).max(60.0);
            let title = if j.video.title.is_empty() {
                &j.video.id
            } else {
                &j.video.title
            };
            text(
                ui.painter(),
                pos2(x, r.top() + 14.0),
                title,
                spec(medium(15.0), pal.text, w, 1, 20.0),
            );
            let (words, ink) = match j.state {
                State::Failed => (j.error.clone(), pal.red),
                State::Paused => (
                    join_dots(&[j.opts.label(), "Paused".into()]),
                    pal.sub,
                ),
                State::Waiting => (
                    join_dots(&[j.opts.label(), "Waiting its turn".into()]),
                    pal.sub,
                ),
                State::Running if j.speed > 0.0 => (
                    join_dots(&[
                        j.opts.label(),
                        if j.total > 0 {
                            format!("{} of {}", bytes_text(j.got), bytes_text(j.total))
                        } else {
                            bytes_text(j.got)
                        },
                        format!("{}/s", bytes_text(j.speed as u64)),
                        if j.eta > 0 {
                            format!("{} left", clock(j.eta as f64))
                        } else {
                            String::new()
                        },
                    ]),
                    pal.sub,
                ),
                State::Running => (join_dots(&[j.opts.label(), j.stage.clone()]), pal.sub),
            };
            let failed = j.state == State::Failed;
            text(
                ui.painter(),
                pos2(x, r.top() + 38.0),
                &words,
                spec(regular(13.0), ink, w, if failed { 2 } else { 1 }, 18.0),
            );
            if !failed {
                let bar = Rect::from_min_size(pos2(x, r.top() + 68.0), vec2(w, 4.0));
                let running = j.state == State::Running;
                let part = j.part().filter(|_| !running || j.speed > 0.0);
                progress_bar(ui, bar, part, running, &pal);
            }
            let y = r.center().y;
            let (ic, tip) = match j.state {
                State::Running | State::Waiting => (ICON_PAUSE, "Pause"),
                State::Paused => (ICON_PLAY_ARROW, "Resume"),
                State::Failed => (ICON_REFRESH, "Try again"),
            };
            if icon_button(ui, pos2(r.right() - 72.0, y), ic, &pal, tip).clicked() {
                if tip == "Pause" {
                    self.downloads.pause(j.id);
                } else {
                    self.downloads.resume(j.id);
                }
            }
            if icon_button(ui, pos2(r.right() - 30.0, y), ICON_CLOSE, &pal, "Cancel").clicked() {
                self.downloads.cancel(j.id);
            }
        }
        ui.add_space(16.0);
    }

    /// The finished files.
    fn shelf(&mut self, ui: &mut Ui, items: &[downloads::Item], quiet: bool) {
        let pal = self.pal;
        let width = ui.available_width();
        if items.is_empty() {
            if !self.downloads.library.loaded() {
                ui.add_space(60.0);
                let (r, _) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
                spinner(ui, r.center(), 18.0, pal.sub);
            } else if quiet {
                notice(
                    ui,
                    &cx!(self),
                    ICON_DOWNLOAD,
                    "No downloads yet",
                    "Press Download under any video, or paste a link above. What you save here also plays without internet.",
                    None,
                );
            }
            return;
        }
        let kinds = ["All", "Videos", "Audio"].map(String::from);
        let sorts = ["Newest", "Oldest", "Title", "Channel", "Largest", "Longest"];
        let (r, _) = ui.allocate_exact_size(vec2(width, 56.0), Sense::hover());
        let kind = self.entry_mut().tab;
        let (press, _) = chips(ui, r.min + vec2(0.0, 6.0), width, &kinds, kind, &pal);
        if let Some(i) = press {
            self.entry_mut().tab = i;
        }
        let kind = self.entry_mut().tab;
        let sort = self.entry_mut().sort.min(sorts.len() - 1);
        let sw = pill_width(ui, true, sorts[sort]);
        let b = pill(
            ui,
            pos2(r.right() - sw, r.top() + 4.0),
            Some(ICON_SORT),
            sorts[sort],
            Tone::Soft,
            &pal,
        );
        let mut picked = None;
        dropdown(&b, 180.0, &pal, |ui| {
            for (i, s) in sorts.iter().enumerate() {
                if menu_item(ui, (i == sort).then_some(ICON_CHECK), s, &pal) {
                    picked = Some(i);
                }
            }
        });
        if let Some(i) = picked {
            self.entry_mut().sort = i;
        }
        let fw = (width - sw - 270.0).min(300.0);
        if fw > 120.0 {
            let at = pos2(r.right() - sw - 12.0 - fw, r.top());
            let mut c = ui.new_child(
                UiBuilder::new()
                    .max_rect(Rect::from_min_size(at, vec2(fw, 44.0)))
                    .id_salt("dl-find"),
            );
            text_field(
                &mut c,
                &mut self.entry_mut().text,
                "Search downloads",
                fw,
                &pal,
            );
        }
        ui.add_space(8.0);

        let q = self.entry_mut().text.trim().to_lowercase();
        let mut shown: Vec<&downloads::Item> = items
            .iter()
            .filter(|i| kind == 0 || i.audio == (kind == 2))
            .filter(|i| {
                q.is_empty()
                    || [&i.video.title, &i.video.author, &i.folder]
                        .iter()
                        .any(|t| t.to_lowercase().contains(&q))
            })
            .collect();
        match sort {
            1 => shown.reverse(),
            2 => shown.sort_by_key(|i| i.video.title.to_lowercase()),
            3 => shown.sort_by_key(|i| i.video.author.to_lowercase()),
            4 => shown.sort_by_key(|i| std::cmp::Reverse(i.size)),
            5 => shown.sort_by_key(|i| std::cmp::Reverse(i.video.length)),
            _ => {}
        }
        if shown.is_empty() {
            notice(
                ui,
                &cx!(self),
                ICON_SEARCH,
                "Nothing here matches",
                "",
                None,
            );
            return;
        }
        let cards: Vec<Item> = shown.iter().map(|i| Item::Video(i.card())).collect();
        grid(ui, &mut cx!(self), &cards, 0, true);
    }

    // ------------------------------------------------------------ settings

    pub fn tab_downloads(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Download folder", "tab-dl-folder", |ui| {
            let root = self.download_root();
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
            let r = Rect::from_min_size(r.min, vec2(r.width(), 44.0));
            ui.painter().rect(
                r,
                round(8.0),
                pal.field,
                Stroke::new(1.0, pal.field_line),
                egui::StrokeKind::Inside,
            );
            icon(
                ui.painter(),
                r.left_center() + vec2(24.0, 0.0),
                ICON_FOLDER.outlined(),
                22.0,
                pal.sub,
            );
            text(
                ui.painter(),
                pos2(r.left() + 46.0, r.center().y - 10.0),
                &downloads::short_path(&root),
                spec(regular(15.0), pal.text, r.width() - 60.0, 1, 20.0),
            );
            ui.add_space(8.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
            let b = pill(
                ui,
                r.min,
                Some(ICON_FOLDER_OPEN.outlined()),
                "Choose folder",
                Tone::Strong,
                &pal,
            );
            if b.clicked() {
                self.change_download_folder(ui.ctx());
            }
            let b = pill(
                ui,
                pos2(b.rect.right() + 8.0, r.top()),
                Some(ICON_OPEN_IN_NEW),
                "Open",
                Tone::Soft,
                &pal,
            );
            if b.clicked() {
                self.acts.push(Act::Reveal(root.clone()));
            }
            if !s.download_dir.trim().is_empty()
                && pill(
                    ui,
                    pos2(b.rect.right() + 8.0, r.top()),
                    None,
                    "Use the usual folder",
                    Tone::Plain,
                    &pal,
                )
                .clicked()
            {
                s.download_dir.clear();
            }
            note(
                ui,
                if !root.is_dir() {
                    "HomeTube makes this folder with your first download."
                } else {
                    "Downloads shows every video and song in this folder, also ones you put there yourself."
                },
                &pal,
            );
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Usual choices", "tab-dl-usual", |ui| {
            toggle_row(
                ui,
                "Ask before each download",
                "Off starts at once, with the choices below.",
                &mut s.dl_ask,
                &pal,
            );
            ui.add_space(8.0);
            options_form(ui, &pal, &mut s.dl, None, false, true);
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Speed and sign-in", "tab-dl-speed", |ui| {
            let n: Vec<String> = (1..=5).map(|n| n.to_string()).collect();
            if let Some(i) = choice_row(
                ui,
                "Downloads at the same time",
                "The others wait their turn.",
                &n,
                s.dl_at_once.clamp(1, 5) - 1,
                &pal,
            ) {
                s.dl_at_once = i + 1;
            }
            let names: Vec<String> = LIMITS.iter().map(|l| l.1.to_string()).collect();
            let on = LIMITS
                .iter()
                .position(|l| l.0 == s.dl_limit)
                .unwrap_or(0);
            if let Some(i) = choice_row(
                ui,
                "Speed limit for each download",
                "Leaves some of your connection for everything else.",
                &names,
                on,
                &pal,
            ) {
                s.dl_limit = LIMITS[i].0;
            }
            let names: Vec<String> = BROWSERS.iter().map(|l| l.1.to_string()).collect();
            let on = BROWSERS
                .iter()
                .position(|l| l.0 == s.dl_browser)
                .unwrap_or(0);
            if let Some(i) = choice_row(
                ui,
                "Use my sign-in from",
                "Only for videos that need an account. YouTube then sees the download as yours.",
                &names,
                on,
                &pal,
            ) {
                s.dl_browser = BROWSERS[i].0.into();
            }
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Downloader", "tab-dl-tool", |ui| {
            let version = self.downloads.version();
            note(
                ui,
                &match &version {
                    Some(v) => format!("yt-dlp {v}. HomeTube looks for a newer one every week."),
                    None => "yt-dlp saves the videos. HomeTube fetches it with your first download.".into(),
                },
                &pal,
            );
            note(
                ui,
                "Downloads come straight from YouTube, not through your Invidious server. A proxy set in Proxy & Network is used here too.",
                &pal,
            );
            if !downloads::has_ffmpeg() {
                note(
                    ui,
                    "ffmpeg isn't installed. Without it, only simple files up to 360p can be saved.",
                    &pal,
                );
            }
            ui.add_space(8.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            let label = match (&self.dl_update, &version) {
                (Some(_), _) => "Working…",
                (_, Some(_)) => "Check for an update",
                _ => "Get it now",
            };
            if pill(ui, r.min, Some(ICON_REFRESH), label, Tone::Soft, &pal).clicked()
                && self.dl_update.is_none()
                && self.downloads.allowed
            {
                let d = self.downloads.clone();
                self.dl_update = Some(Fetch::run(ui.ctx(), move || d.update_tool()));
            }
        });
    }
}
