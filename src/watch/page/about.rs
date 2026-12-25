//! Under the player: the title, who made it, the buttons and the description.

use super::super::Watch;
use super::like_label;
use crate::api::*;
use crate::app::{cx, App};
use crate::downloads::{self, State};
use crate::motion;
use crate::sponsor::full_labels;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, Pos2, Rect, Response, Sense, Ui, Vec2};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;
use std::path::{Path, PathBuf};

impl App {
    pub(super) fn about(&mut self, ui: &mut Ui) {
        let chapters = self.effective_chapters();
        let labels = self
            .playing
            .watch
            .as_ref()
            .filter(|_| self.store.data.settings.sponsor_block)
            .and_then(|w| w.segments.ready())
            .map(|s| full_labels(s))
            .unwrap_or_default();
        let pos = self.playing.engine.as_ref().map(|e| e.status().pos);
        let Some(w) = &mut self.playing.watch else {
            return;
        };
        let cx = &mut cx!(self);
        let width = ui.available_width();
        if !labels.is_empty() {
            sponsor_labels(ui, &cx.pal, width, &labels);
        }
        if !w.known() {
            waiting_about(ui, &cx.pal, width, w.problem.is_none());
            return;
        }
        title(ui, cx, width, w);
        ui.add_space(12.0);
        channel_and_buttons(ui, cx, width, w, pos);
        ui.add_space(12.0);
        if !cx.store.data.settings.hide_description {
            description(ui, cx, width, w, &chapters);
        }
    }
}

impl Watch {
    /// Whether there is anything to say about the video. Opened by its address, it is only a
    /// number until the server has answered.
    fn known(&self) -> bool {
        let v = &self.video;
        !v.title.is_empty() || !v.author.is_empty() || self.details.ready().is_some()
    }
}

/// The same room in grey until something is known of the video; empty when it can't be had.
fn waiting_about(ui: &mut Ui, pal: &Pal, width: f32, waiting: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(width, 192.0), Sense::hover());
    if !waiting {
        return;
    }
    let tint = waiting_tint(ui, pal, r.min);
    let shape = |x: f32, y: f32, w: f32, h: f32, by: f32| {
        let at = Rect::from_min_size(r.min + vec2(x, y), vec2(w, h));
        ui.painter().rect_filled(at, round(by), tint);
    };
    shape(0.0, 2.0, width * 0.6, 22.0, 4.0);
    shape(0.0, 40.0, 40.0, 40.0, 20.0);
    shape(52.0, 44.0, width * 0.2, 14.0, 4.0);
    shape(52.0, 64.0, width * 0.12, 12.0, 4.0);
    shape(0.0, 92.0, width, 100.0, 12.0);
}

/// What SponsorBlock says about the video as a whole.
fn sponsor_labels(ui: &mut Ui, pal: &Pal, width: f32, labels: &[(String, Color32)]) {
    let (r, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
    let mut x = r.left();
    for (label, color) in labels {
        let g = galley(
            ui.painter(),
            &format!("SponsorBlock: {label} (full video)"),
            &spec(medium(12.0), pal.text, width - 24.0, 1, 18.0),
        );
        let br = Rect::from_min_size(pos2(x, r.top() + 2.0), g.size() + vec2(26.0, 6.0));
        ui.painter().rect_filled(br, round(12.0), pal.fill);
        ui.painter()
            .circle_filled(pos2(br.left() + 11.0, br.center().y), 4.0, *color);
        ui.painter()
            .galley(pos2(br.left() + 20.0, br.top() + 3.0), g, pal.text);
        x = br.right() + 8.0;
    }
}

/// The title to show: DeArrow's if there is one, unless the person asked for the original.
fn shown_title<'a>(own: &'a str, dearrow: Option<&'a str>, original: bool) -> &'a str {
    match dearrow.filter(|_| !original).unwrap_or(own) {
        // So that its line keeps its height until the title is known.
        "" => " ",
        t => t,
    }
}

fn title(ui: &mut Ui, cx: &mut Cx, width: f32, w: &mut Watch) {
    let pal = cx.pal;
    let st = &cx.store.data.settings;
    let dearrow = if st.dearrow && st.dearrow_titles {
        let case = st.dearrow_title_case;
        cx.dearrow
            .get(ui.ctx(), cx.api, &st.dearrow_server, &w.video.id)
            .and_then(|b| b.display_title(case))
    } else {
        None
    };
    let original = w.show_original_branding;
    let g = galley(
        ui.painter(),
        shown_title(&w.video.title, dearrow.as_deref(), original),
        &spec(bold(20.0), pal.text, width, 2, 28.0),
    );
    let (r, _) = ui.allocate_exact_size(vec2(width, g.size().y.max(28.0)), Sense::hover());
    ui.painter().galley(r.min, g, pal.text);
    if dearrow.is_none() {
        return;
    }
    let (r, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
    let label = if original {
        "Showing original title · Use DeArrow"
    } else {
        "DeArrow title · Show original"
    };
    let g = galley(
        ui.painter(),
        label,
        &spec(medium(12.0), pal.link, width, 1, 18.0),
    );
    let hr = Rect::from_min_size(r.min + vec2(0.0, 4.0), g.size());
    ui.painter().galley(hr.min, g, pal.link);
    let other = hit(ui, hr.expand(4.0), "dearrow-toggle").button(label);
    if other.clicked() {
        w.show_original_branding = !original;
    }
}

/// Where the video is besides online.
struct Kept {
    /// The file that is playing, if it is one.
    file: Option<PathBuf>,
    /// The downloaded copy of the online video that is playing.
    copy: Option<downloads::Item>,
    /// The download that is on its way.
    job: Option<downloads::Job>,
    /// The video itself, also when this is the file of it: playlists and links are about that.
    own: Video,
    /// Whether it can be had from the server. Not for a file that nobody knows the video of.
    online: bool,
}

impl Kept {
    fn new(dl: &downloads::Downloads, v: &Video) -> Self {
        let file = downloads::local_path(&v.id).map(Path::to_path_buf);
        let own = downloads::online(v);
        Self {
            copy: match file {
                Some(_) => None,
                None => dl.library.find(&v.id),
            },
            job: dl.job_for(&v.id),
            online: file.is_none() || own.id != v.id,
            own,
            file,
        }
    }

    fn path(&self) -> Option<&PathBuf> {
        self.file.as_ref().or(self.copy.as_ref().map(|c| &c.path))
    }

    /// Nothing says who made a file that is only a file.
    fn nameless(&self, v: &Video) -> bool {
        self.file.is_some() && v.author.is_empty()
    }
}

/// On the download button: how far it is, or whether it is there. `job`: its state and the part
/// that is done, if that is known.
fn download_label(job: Option<(State, Option<f32>)>, kept: bool) -> String {
    match job {
        Some((State::Failed, _)) => "Download failed".into(),
        Some((State::Paused, _)) => "Paused".into(),
        Some((_, Some(p))) => format!("{:.0}%", p * 100.0),
        Some(_) => "Starting…".into(),
        None if kept => "Downloaded".into(),
        None => "Download".into(),
    }
}

/// The channel on the left, buttons on the right; two lines when narrow.
fn channel_and_buttons(ui: &mut Ui, cx: &mut Cx, width: f32, w: &Watch, pos: Option<f64>) {
    let pal = cx.pal;
    let v = &w.video;
    let kept = Kept::new(cx.dl, v);
    let likes = w.details.ready().map_or(0, |d| d.likes);
    let st = &cx.store.data.settings;
    let (no_like, no_share, no_save) = (st.hide_like, st.hide_share, st.hide_save);
    let no_download = st.hide_download;
    let like = like_label(likes, st.hide_likes);
    // How far it is from each button to the next; nothing for one that is hidden.
    let step = |hidden: bool, label: &str| match hidden {
        true => 0.0,
        false => pill_width(ui, true, label) + 8.0,
    };
    let like_w = step(no_like, &like);
    let share_w = step(no_share, "Share");
    let save_w = step(no_save, "Save");
    // A livestream can't be saved until it is over.
    let can = kept.file.is_some() || (!v.live && !v.upcoming);
    let download = (can && !no_download).then(|| {
        let job = kept.job.as_ref().map(|j| (j.state, j.part()));
        download_label(job, kept.path().is_some())
    });
    let download_w = download.as_ref().map_or(0.0, |label| step(false, label));
    let right_w = like_w + share_w + download_w + save_w + 36.0;
    let two_lines = width < right_w + 380.0;
    let (area, _) = ui.allocate_exact_size(
        vec2(width, if two_lines { 88.0 } else { 40.0 }),
        Sense::hover(),
    );
    let name_w = if two_lines {
        width - 200.0
    } else {
        width - right_w - 200.0
    };
    channel(ui, cx, area.min, name_w.max(60.0), w, kept.nameless(v));

    let mut at = if two_lines {
        pos2(area.left(), area.top() + 50.0)
    } else {
        pos2(area.right() - right_w, area.top() + 2.0)
    };
    if !no_like {
        like_button(ui, cx, at, &like, &kept.own);
        at.x += like_w;
    }
    if !no_share {
        let ic = Some(ICON_SHARE.outlined());
        let r = pill(ui, at, ic, "Share", Tone::Soft, &pal);
        share_menu(&r, &v.id, pos.filter(|_| !v.live), &pal, cx.acts);
        at.x += share_w;
    }
    if let Some(label) = download {
        download_button(ui, cx, at, &label, v, &kept);
        at.x += download_w;
    }
    if !no_save {
        let saved = cx.store.is_saved_anywhere(&kept.own.id);
        let ic = if saved {
            ICON_BOOKMARK
        } else {
            ICON_BOOKMARK.outlined()
        };
        let r = pill(ui, at, Some(ic), "Save", Tone::Soft, &pal);
        save_to_menu(&r, cx, &kept.own);
        at.x += save_w;
    }
    let r = pill(ui, at, Some(ICON_MORE_HORIZ), "", Tone::Soft, &pal).button("More");
    more_menu(&r, cx, w, &kept, pos.unwrap_or(0.0));
}

/// The line under the channel's name.
fn subscribers(sub_text: &str, hide: bool) -> String {
    if hide || sub_text.is_empty() {
        String::new()
    } else if sub_text.contains("subscriber") {
        sub_text.into()
    } else {
        format!("{sub_text} subscribers")
    }
}

fn channel(ui: &Ui, cx: &mut Cx, corner: Pos2, name_w: f32, w: &Watch, nameless: bool) {
    let pal = cx.pal;
    let v = &w.video;
    let at = Rect::from_min_size(corner, Vec2::splat(40.0));
    if nameless {
        ui.painter().circle_filled(at.center(), 20.0, pal.fill);
        icon(
            ui.painter(),
            at.center(),
            ICON_FOLDER.outlined(),
            22.0,
            pal.sub,
        );
    } else {
        let known = face_of(cx, v);
        face(ui, cx, at, &known, &v.author);
    }
    let g = galley(
        ui.painter(),
        if nameless { "Your file" } else { &v.author },
        &spec(medium(16.0), pal.text, name_w, 1, 22.0),
    );
    let subs = w.details.ready().map_or(String::new(), |d| {
        subscribers(&d.sub_text, cx.store.data.settings.hide_subs)
    });
    let sg = galley(
        ui.painter(),
        &subs,
        &spec(regular(12.0), pal.sub, name_w, 1, 18.0),
    );
    let x = at.right() + 12.0;
    let nw = g.size().x + if v.verified { 20.0 } else { 0.0 };
    let block = nw.max(sg.size().x);
    let who = Rect::from_min_size(corner, vec2(52.0 + block, 40.0));
    if !v.author_id.is_empty() {
        link(&hit(ui, who, "owner"), &pal, cx.acts, &v.author, || {
            Act::Go(Route::Channel(v.author_id.clone()))
        });
    }
    if v.verified {
        verified(ui, pos2(x + g.size().x + 11.0, corner.y + 11.0), pal.sub);
    }
    ui.painter().galley(pos2(x, corner.y), g, pal.text);
    ui.painter().galley(pos2(x, corner.y + 22.0), sg, pal.sub);
    if !v.author_id.is_empty() {
        subscribe_button(ui, cx, pos2(who.right() + 24.0, corner.y + 2.0), sub_of(v));
    }
}

fn like_button(ui: &Ui, cx: &mut Cx, at: Pos2, label: &str, own: &Video) {
    let (ic, tip) = if cx.store.is_liked(&own.id) {
        (ICON_THUMB_UP, "Remove from Liked videos")
    } else {
        (ICON_THUMB_UP.outlined(), "I like this")
    };
    if pill(ui, at, Some(ic), label, Tone::Soft, &cx.pal)
        .on_hover_text(tip)
        .clicked()
    {
        cx.acts.push(Act::Like(own.clone()));
    }
}

/// The lines in the menu of a downloaded video.
#[derive(Clone, Copy, PartialEq, Debug)]
enum FileLine {
    PlayCopy,
    WatchOnline,
    DownloadAgain,
    ShowInFolder,
    Delete,
}

fn file_lines(has_copy: bool, online: bool) -> impl Iterator<Item = FileLine> {
    [
        (has_copy, FileLine::PlayCopy),
        (!has_copy && online, FileLine::WatchOnline),
        (online, FileLine::DownloadAgain),
        (true, FileLine::ShowInFolder),
        (true, FileLine::Delete),
    ]
    .into_iter()
    .filter_map(|(there, line)| there.then_some(line))
}

/// Downloads it, shows the download on its way, or opens a menu for the file.
fn download_button(ui: &Ui, cx: &mut Cx, at: Pos2, label: &str, v: &Video, kept: &Kept) {
    let pal = cx.pal;
    let there = kept.path().filter(|_| kept.job.is_none());
    let ic = if there.is_some() {
        ICON_DOWNLOAD_DONE
    } else {
        ICON_DOWNLOAD
    };
    let r = pill(ui, at, Some(ic), label, Tone::Soft, &pal);
    let Some(path) = there else {
        if r.clicked() {
            cx.acts.push(if kept.job.is_some() {
                Act::Go(Route::Downloads)
            } else {
                Act::Download(vec![v.clone()], String::new())
            });
        }
        return;
    };
    dropdown(&r, 260.0, &pal, |ui| {
        for line in file_lines(kept.copy.is_some(), kept.online) {
            let (ic, label) = match line {
                FileLine::PlayCopy => (ICON_PLAY_ARROW, "Play the downloaded copy"),
                FileLine::WatchOnline => (ICON_PUBLIC, "Watch online"),
                FileLine::DownloadAgain => (ICON_DOWNLOAD, "Download again"),
                FileLine::ShowInFolder => (ICON_FOLDER_OPEN.outlined(), "Show in folder"),
                FileLine::Delete => (ICON_DELETE.outlined(), "Delete file"),
            };
            if menu_item(ui, Some(ic), label, &pal) {
                cx.acts.push(match line {
                    FileLine::PlayCopy => play(kept.copy.as_ref().map_or(&kept.own, |c| &c.video)),
                    FileLine::WatchOnline => play(&kept.own),
                    FileLine::DownloadAgain => Act::Download(vec![kept.own.clone()], String::new()),
                    FileLine::ShowInFolder => Act::Reveal(path.clone()),
                    FileLine::Delete => Act::DeleteFile(path.clone()),
                });
            }
        }
    });
}

/// The lines in the menu behind the three dots.
#[derive(Clone, Copy, PartialEq, Debug)]
enum MoreLine {
    Later,
    Watched,
    OtherPlayer,
    Screenshot,
    Transcript,
    SaveSubtitles,
    SponsorBlock,
    HideChannel,
    ServerPage,
}

/// `channel`: who made it is known. `hidden`: that channel is hidden already.
fn more_lines(
    channel: bool,
    hidden: bool,
    sponsor_block: bool,
    online: bool,
) -> impl Iterator<Item = MoreLine> {
    [
        (true, MoreLine::Later),
        (true, MoreLine::Watched),
        (true, MoreLine::OtherPlayer),
        (true, MoreLine::Screenshot),
        (true, MoreLine::Transcript),
        (true, MoreLine::SaveSubtitles),
        (channel && sponsor_block, MoreLine::SponsorBlock),
        (channel && !hidden, MoreLine::HideChannel),
        (online, MoreLine::ServerPage),
    ]
    .into_iter()
    .filter_map(|(there, line)| there.then_some(line))
}

fn more_menu(button: &Response, cx: &mut Cx, w: &Watch, kept: &Kept, pos: f64) {
    let pal = cx.pal;
    let v = &w.video;
    dropdown(button, 310.0, &pal, |ui| {
        let lines = more_lines(
            !v.author_id.is_empty(),
            cx.store.is_blocked_channel(&v.author_id),
            cx.store.data.settings.sponsor_block,
            kept.online,
        );
        let watched = cx.store.is_watched(&v.id);
        for line in lines {
            let (ic, label) = more_line(line, cx, w, kept, watched);
            if menu_item(ui, Some(ic), label, &pal) {
                cx.acts.push(match line {
                    MoreLine::Later => Act::Later(kept.own.clone()),
                    MoreLine::Watched => Act::MarkWatched(v.clone(), !watched),
                    MoreLine::OtherPlayer => Act::OpenExternal {
                        url: w.current.as_ref().map_or_else(
                            || format!("https://youtu.be/{}", v.id),
                            |q| q.url.clone(),
                        ),
                        title: v.title.clone(),
                        pos,
                    },
                    MoreLine::Screenshot => Act::ScreenshotVideo,
                    MoreLine::Transcript => Act::Transcript,
                    MoreLine::SaveSubtitles => Act::SaveSubtitles,
                    MoreLine::SponsorBlock => {
                        Act::ToggleSponsorAllow(v.author_id.clone(), v.author.clone())
                    }
                    MoreLine::HideChannel => {
                        Act::HideChannel(v.author_id.clone(), v.author.clone())
                    }
                    MoreLine::ServerPage => {
                        Act::Browser(format!("{}/watch?v={}", cx.base, kept.own.id))
                    }
                });
            }
        }
    });
}

/// How a line of that menu looks: what it says depends on how things are now.
fn more_line(
    line: MoreLine,
    cx: &Cx,
    w: &Watch,
    kept: &Kept,
    watched: bool,
) -> (MaterialIcon, &'static str) {
    match line {
        MoreLine::Later if cx.store.is_later(&kept.own.id) => {
            (ICON_SCHEDULE.outlined(), "Remove from Watch later")
        }
        MoreLine::Later => (ICON_SCHEDULE.outlined(), "Save to Watch later"),
        MoreLine::Watched if watched => (ICON_VISIBILITY_OFF.outlined(), "Mark as unwatched"),
        MoreLine::Watched => (ICON_CHECK_CIRCLE.outlined(), "Mark as watched"),
        MoreLine::OtherPlayer => (ICON_OPEN_IN_NEW, "Open in external player"),
        MoreLine::Screenshot => (ICON_PHOTO_CAMERA.outlined(), "Save video screenshot"),
        MoreLine::Transcript if w.transcript.is_some() => (ICON_NOTES, "Hide transcript"),
        MoreLine::Transcript => (ICON_NOTES, "Show transcript"),
        MoreLine::SaveSubtitles => (ICON_SUBTITLES.outlined(), "Save subtitles"),
        MoreLine::SponsorBlock if cx.store.is_sponsor_allowed(&w.video.author_id) => {
            (ICON_SHIELD.outlined(), "Enable SponsorBlock on channel")
        }
        MoreLine::SponsorBlock => (ICON_SHIELD.outlined(), "Allowlist channel in SponsorBlock"),
        MoreLine::HideChannel => (ICON_BLOCK, "Hide channel"),
        MoreLine::ServerPage => (ICON_PUBLIC, "Open on my server's page"),
    }
}

/// The first line of the description: how many watched it and when it came out, in full once the
/// description is open.
fn facts(v: &Video, open: bool, hide_views: bool, hide_dates: bool) -> String {
    let views = match v.views.filter(|n| *n > 0 && !hide_views) {
        None => String::new(),
        Some(n) if v.live => format!("{} watching now", commas(n)),
        Some(n) if open => viewed(n, commas(n)),
        Some(n) => viewed(n, short(n)),
    };
    let day = if hide_dates {
        String::new()
    } else if open && v.published > 0 {
        date(v.published)
    } else {
        when(v)
    };
    let gap = if views.is_empty() || day.is_empty() {
        ""
    } else {
        "  "
    };
    format!("{views}{gap}{day}")
}

fn description(ui: &mut Ui, cx: &mut Cx, width: f32, w: &mut Watch, chapters: &[(f64, String)]) {
    let pal = cx.pal;
    let Some(d) = w.details.ready() else {
        let (r, _) = ui.allocate_exact_size(vec2(width, 100.0), Sense::hover());
        if w.problem.is_none() {
            ui.painter().rect_filled(r, round(12.0), pal.skeleton);
        }
        return;
    };
    let open = w.desc_open;
    let body = d.desc.trim();
    let st = &cx.store.data.settings;
    let head = facts(&w.video, open, st.hide_views, st.hide_dates);
    if head.is_empty() && body.is_empty() && chapters.is_empty() {
        ui.add_space(12.0);
        return;
    }
    // The box is painted behind its text once its height is known.
    let slot = ui.painter().add(egui::Shape::Noop);
    let o = ui.cursor().min;
    let inner = width - 24.0;
    let id = ui.scope_id().with("desc-h");
    let last_h: f32 = ui.data(|m| m.get_temp(id)).unwrap_or(100.0);
    let whole = Rect::from_min_size(o, vec2(width, last_h));
    // The keyboard has the "more" below for it.
    let back = ui.interact(whole, ui.scope_id().with("desc"), Sense::CLICK);
    let mut y = o.y + 12.0;
    y += text(
        ui.painter(),
        pos2(o.x + 12.0, y),
        &head,
        spec(medium(14.0), pal.text, inner, 1, 20.0),
    )
    .y;
    let rows = if open { usize::MAX } else { 3 };
    let (h, cut) = if body.is_empty() {
        (0.0, false)
    } else {
        let at = pos2(o.x + 12.0, y);
        rich(ui, cx, at, body, regular(14.0), inner, rows, "desc-text")
    };
    y += h;
    if open && !chapters.is_empty() {
        y += 16.0;
        y = chapter_list(ui, cx, pos2(o.x, y), inner, chapters);
    }
    let mut toggle = false;
    if cut || open {
        if open {
            y += 12.0;
        }
        let g = galley(
            ui.painter(),
            if open { "Show less" } else { "...more" },
            &spec(medium(14.0), pal.text, inner, 1, 20.0),
        );
        let r = Rect::from_min_size(pos2(o.x + 12.0, y), g.size());
        ui.painter().galley(r.min, g, pal.text);
        toggle = hit(ui, r.expand(4.0), "desc-more")
            .tick(open, "Show the whole description")
            .clicked();
        y += 20.0;
    }
    let height = y + 12.0 - o.y;
    ui.data_mut(|m| m.insert_temp(id, height));
    let whole = Rect::from_min_size(o, vec2(width, height));
    let fill = if back.hovered() && !open {
        pal.fill_hover
    } else {
        pal.fill
    };
    ui.painter()
        .set(slot, egui::Shape::rect_filled(whole, round(12.0), fill));
    ui.advance_cursor_after_rect(whole);
    if toggle || (back.clicked() && !open && cut) {
        w.desc_open = !open;
    }
    ui.add_space(24.0);
}

/// The chapters under the description; gives where they end.
fn chapter_list(ui: &Ui, cx: &mut Cx, o: Pos2, inner: f32, chapters: &[(f64, String)]) -> f32 {
    let pal = cx.pal;
    let mut y = o.y;
    y += text(
        ui.painter(),
        pos2(o.x + 12.0, y),
        "Chapters",
        spec(medium(16.0), pal.text, inner, 1, 24.0),
    )
    .y;
    for (i, (from, name)) in chapters.iter().enumerate() {
        let r = Rect::from_min_size(pos2(o.x + 4.0, y), vec2(inner + 16.0, 28.0));
        let resp = hit(ui, r, ("chapter", i)).button(name);
        let t = motion::hover(ui, resp.id, resp.hovered());
        ui.painter()
            .rect_filled(r, round(6.0), pal.fill_hover.gamma_multiply(t));
        text(
            ui.painter(),
            pos2(o.x + 12.0, y + 4.0),
            &clock(*from),
            spec(medium(14.0), pal.link, 80.0, 1, 20.0),
        );
        text(
            ui.painter(),
            pos2(o.x + 84.0, y + 4.0),
            name,
            spec(regular(14.0), pal.text, inner - 90.0, 1, 20.0),
        );
        if resp.clicked() {
            cx.acts.push(Act::Seek(*from));
        }
        y += 28.0;
    }
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_original_title_shows_when_asked_for_or_when_there_is_no_other() {
        assert_eq!(
            shown_title("WOW!!", Some("A calm one"), false),
            "A calm one"
        );
        assert_eq!(shown_title("WOW!!", Some("A calm one"), true), "WOW!!");
        assert_eq!(shown_title("WOW!!", None, false), "WOW!!");
        assert_eq!(shown_title("", None, false), " ");
    }

    #[test]
    fn the_download_button_says_how_far_it_is() {
        let on = |state, part| download_label(Some((state, part)), false);
        assert_eq!(on(State::Waiting, None), "Starting…");
        assert_eq!(on(State::Running, Some(0.426)), "43%");
        // One that stands still says so, however far it got.
        assert_eq!(on(State::Paused, Some(0.4)), "Paused");
        assert_eq!(on(State::Failed, Some(0.4)), "Download failed");
        assert_eq!(download_label(None, false), "Download");
        assert_eq!(download_label(None, true), "Downloaded");
        // Downloading it again goes before the copy that is there.
        assert_eq!(
            download_label(Some((State::Running, None)), true),
            "Starting…"
        );
    }

    #[test]
    fn a_file_nobody_knows_the_video_of_can_only_be_shown_and_deleted() {
        use FileLine::*;
        let lines = |copy, online| file_lines(copy, online).collect::<Vec<_>>();
        assert_eq!(lines(false, false), [ShowInFolder, Delete]);
        assert_eq!(
            lines(false, true),
            [WatchOnline, DownloadAgain, ShowInFolder, Delete]
        );
        assert_eq!(
            lines(true, true),
            [PlayCopy, DownloadAgain, ShowInFolder, Delete]
        );
    }

    #[test]
    fn the_menu_leaves_out_what_makes_no_sense() {
        use MoreLine::*;
        let has = |line, channel, hidden, sponsor, online| {
            more_lines(channel, hidden, sponsor, online).any(|l| l == line)
        };
        assert!(has(SponsorBlock, true, false, true, true));
        assert!(!has(SponsorBlock, true, false, false, true));
        assert!(!has(SponsorBlock, false, false, true, true));
        assert!(has(HideChannel, true, false, false, true));
        assert!(!has(HideChannel, true, true, false, true));
        assert!(!has(HideChannel, false, false, false, true));
        assert!(!has(ServerPage, true, false, true, false));
        assert_eq!(more_lines(false, false, false, false).count(), 6);
    }

    #[test]
    fn subscribers_are_named_once() {
        assert_eq!(subscribers("1.24M", false), "1.24M subscribers");
        assert_eq!(subscribers("1.24M subscribers", false), "1.24M subscribers");
        assert_eq!(subscribers("1 subscriber", false), "1 subscriber");
        assert_eq!(subscribers("", false), "");
        assert_eq!(subscribers("1.24M", true), "");
    }

    #[test]
    fn the_facts_are_short_until_the_description_is_open() {
        let mut v = Video {
            views: Some(1_234_567),
            published: 1_797_811_200,
            published_text: "2 days ago".into(),
            ..Default::default()
        };
        assert_eq!(facts(&v, false, false, false), "1.2M views  2 days ago");
        assert_eq!(
            facts(&v, true, false, false),
            "1,234,567 views  Dec 21, 2026"
        );
        assert_eq!(facts(&v, true, true, false), "Dec 21, 2026");
        assert_eq!(facts(&v, true, false, true), "1,234,567 views");
        // Without a real date the words have to do.
        v.published = 0;
        assert_eq!(facts(&v, true, true, false), "2 days ago");
        v.views = Some(0);
        assert_eq!(facts(&v, false, false, false), "2 days ago");
    }

    #[test]
    fn a_livestream_says_how_many_watch_now() {
        let mut v = Video {
            live: true,
            views: Some(1500),
            ..Default::default()
        };
        assert_eq!(facts(&v, false, false, false), "1,500 watching now");
        assert_eq!(facts(&v, false, true, false), "");
        v.views = None;
        assert_eq!(facts(&v, false, false, false), "");
    }

    #[test]
    fn a_file_goes_before_its_copy_and_only_a_file_can_be_nameless() {
        let kept = |file: Option<&str>, copy: Option<&str>| Kept {
            file: file.map(Into::into),
            copy: copy.map(|p| downloads::Item {
                path: p.into(),
                ..Default::default()
            }),
            job: None,
            own: Video::default(),
            online: true,
        };
        let path = |k: &Kept| k.path().map(|p| p.display().to_string());
        assert_eq!(path(&kept(None, None)), None);
        assert_eq!(path(&kept(None, Some("copy"))).as_deref(), Some("copy"));
        assert_eq!(
            path(&kept(Some("file"), Some("copy"))).as_deref(),
            Some("file")
        );
        let mut v = Video::default();
        assert!(kept(Some("file"), None).nameless(&v));
        assert!(!kept(None, Some("copy")).nameless(&v));
        v.author = "Somebody".into();
        assert!(!kept(Some("file"), None).nameless(&v));
    }
}
