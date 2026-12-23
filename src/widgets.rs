//! The pieces every page is made of: buttons, chips, menus, thumbnails and video cards.

use crate::api::{thumb_url, Api, Channel, Feed, Item, Playlist, Video};
use crate::dearrow::DeArrowCache;
use crate::images::Images;
use crate::motion;
use crate::store::{Store, Sub};
use crate::theme::*;
use crate::util::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, Response, Sense,
    Shape, Stroke, Ui, Vec2,
};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Route {
    Home,
    Shorts,
    Subscriptions,
    Search(String),
    Watch(String),
    Channel(String),
    Playlist(String),
    History,
    You,
    Playlists,
    Later,
    Liked,
    List(String),
    Topic(usize),
    Settings,
    Server,
    Downloads,
    Stats,
}

/// What the person asked for; carried out after the frame is drawn.
#[derive(Clone, Debug)]
pub enum Act {
    /// Shrink to (or come back from) the small always-on-top player.
    PopOut,
    Go(Route),
    /// Open that page or video in a tab of its own; the name shows until it has loaded.
    InTab(Box<Act>, String),
    NewTab,
    ShowTab(u64),
    CloseTab(u64),
    RefreshTab(u64),
    /// Pins it to the start of the row, or lets it go.
    PinTab(u64),
    Play {
        video: Video,
        queue: Vec<Video>,
        title: String,
        start: Option<f64>,
    },
    Enqueue(Video),
    Subscribe(Sub),
    Like(Video),
    Later(Video),
    SaveTo(Video),
    /// Write a note on a video, which saves it to Watch later.
    Note(Video),
    Copy(String),
    Browser(String),
    Resolve(String),
    ForgetSeen(String),
    RemoveFrom(String, String),
    NewList,
    RenameList(String, String),
    DeleteList(String),
    ReorderInList(String, usize, usize),
    SaveRemotePlaylist(String, Vec<Video>),
    SaveQueueAsPlaylist(String, Vec<Video>),
    MarkWatched(Video, bool),
    HideChannel(String, String),
    OpenExternal {
        url: String,
        title: String,
        pos: f64,
    },
    ToggleSponsorAllow(String, String),
    SwitchProfile(String),
    SwitchAccount(String),
    OpenSettingsTab(usize),
    ScreenshotVideo,
    SaveSubtitles,
    /// Show or hide the transcript beside the video.
    Transcript,
    Reload,
    Seek(f64),
    /// Ask how to save these; the name is the playlist's.
    Download(Vec<Video>, String),
    Reveal(std::path::PathBuf),
    DeleteFile(std::path::PathBuf, String),
}

pub fn play(video: &Video) -> Act {
    Act::Play {
        video: video.clone(),
        queue: Vec::new(),
        title: String::new(),
        start: None,
    }
}

/// What a page needs while it draws.
pub struct Cx<'a> {
    pub pal: Pal,
    pub api: &'a Api,
    pub img: &'a mut Images,
    pub dearrow: &'a mut DeArrowCache,
    pub preview: &'a mut crate::preview::HoverPreview,
    pub store: &'a mut Store,
    pub acts: &'a mut Vec<Act>,
    pub dl: &'a crate::downloads::Downloads,
    pub base: String,
}

impl Cx<'_> {
    pub fn display_title(&mut self, ui: &Ui, v: &Video) -> String {
        let st = &self.store.data.settings;
        if st.dearrow && st.dearrow_titles && !v.id.is_empty() {
            let tc = st.dearrow_title_case;
            let server = st.dearrow_server.clone();
            if let Some(t) = self
                .dearrow
                .get(ui.ctx(), self.api, &server, &v.id)
                .and_then(|b| b.display_title(tc))
            {
                return t;
            }
            if tc {
                if let Some(cleaned) = crate::dearrow::maybe_clean_original_title(&v.title) {
                    return cleaned;
                }
            }
        }
        v.title.clone()
    }

    pub fn display_thumb(&mut self, ui: &Ui, v: &Video) -> String {
        let st = &self.store.data.settings;
        if st.dearrow && st.dearrow_thumbs && !v.id.is_empty() {
            let custom = !st.dearrow_server.trim().is_empty()
                && st.dearrow_server.trim().trim_end_matches('/')
                    != crate::sponsor::SERVER.trim_end_matches('/');
            if !custom {
                let server = st.dearrow_server.clone();
                if let Some(b) = self.dearrow.get(ui.ctx(), self.api, &server, &v.id) {
                    let urls = b.thumbnail_urls(&v.id);
                    if !urls.is_empty() {
                        return format!("{}|{}", urls.join("|"), thumb_url(&self.base, &v.id));
                    }
                    return thumb_url(&self.base, &v.id);
                }
            }
            // Even before branding arrives, fall back gracefully to YouTube thumbnail.
        }
        thumb_url(&self.base, &v.id)
    }

    pub fn video_views(&self, v: &Video) -> String {
        if self.store.data.settings.hide_views && !v.id.starts_with(crate::downloads::FILE) {
            String::new()
        } else {
            views(v)
        }
    }
}

pub fn round(r: f32) -> CornerRadius {
    CornerRadius::same(r.min(120.0) as u8)
}

/// Keeps `x` between two edges. A small window or a large interface can push the edges past each
/// other, and `clamp` would end the app then: the middle is the best place left.
pub fn between(x: f32, from: f32, to: f32) -> f32 {
    if from <= to {
        x.max(from).min(to)
    } else {
        (from + to) / 2.0
    }
}

pub fn hit(ui: &Ui, rect: Rect, salt: impl std::hash::Hash + std::fmt::Debug) -> Response {
    ui.interact(rect, ui.scope_id().with(salt), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
}

/// One of the things that go by the same name on a page, such as the menu of a video that is listed
/// twice: where it was on the page, when that was, and which of them it is.
#[derive(Clone)]
struct Twin {
    at: Pos2,
    pass: u64,
    nth: usize,
}

/// Like `hit`, for things that can be on a page more than once. They are told apart by their place
/// on the page. The place on screen changes while the page glides: a click begun on one thing
/// would end on another, and be lost.
fn hit_one_of(ui: &Ui, rect: Rect, salt: impl std::hash::Hash + std::fmt::Debug) -> Response {
    let name = ui.scope_id().with(&salt);
    let at = rect.min - ui.max_rect().min.to_vec2();
    let pass = ui.ctx().cumulative_pass_nr();
    let nth = ui.ctx().data_mut(|d| {
        let all: &mut Vec<Twin> = d.get_temp_mut_or_default(name);
        all.retain(|t| t.pass + 1 >= pass);
        // Places are rounded a little, so the same one is only nearly the same.
        let same = all
            .iter_mut()
            .find(|t| t.pass < pass && (t.at - at).abs().max_elem() < 0.5);
        if let Some(t) = same {
            (t.at, t.pass) = (at, pass);
            return t.nth;
        }
        let free = (0..).find(|n| all.iter().all(|t| t.nth != *n));
        let nth = free.unwrap_or_default();
        all.push(Twin { at, pass, nth });
        nth
    });
    hit(ui, rect, (salt, nth))
}

/// A round button with just an icon.
pub fn icon_button(ui: &Ui, center: Pos2, ic: MaterialIcon, pal: &Pal, tip: &str) -> Response {
    let rect = Rect::from_center_size(center, Vec2::splat(40.0));
    let r = hit_one_of(ui, rect, ("icon", tip));
    let t = motion::hover(ui, r.id, r.hovered() || r.is_pointer_button_down_on());
    if t > 0.0 {
        ui.painter()
            .circle_filled(center, 17.0 + 3.0 * t, pal.fill_hover.gamma_multiply(t));
    }
    let press = motion::hover(ui, r.id.with("press"), r.is_pointer_button_down_on());
    icon(ui.painter(), center, ic, 24.0 - 2.0 * press, pal.text);
    if tip.is_empty() {
        r
    } else {
        r.on_hover_text(tip)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Soft,
    Strong,
    Plain,
    /// For things that delete.
    Danger,
}

/// A pill button: icon, label or both. `pos` is its top left corner; the height is 36.
pub fn pill(
    ui: &Ui,
    pos: Pos2,
    ic: Option<MaterialIcon>,
    label: &str,
    tone: Tone,
    pal: &Pal,
) -> Response {
    pill_shaped(ui, pos, ic, label, tone, pal, CornerRadius::same(18))
}

pub fn pill_width(ui: &Ui, has_icon: bool, label: &str) -> f32 {
    let text = if label.is_empty() {
        0.0
    } else {
        galley(
            ui.painter(),
            label,
            &spec(medium(14.0), Color32::WHITE, f32::INFINITY, 1, 20.0),
        )
        .size()
        .x
    };
    match (has_icon, label.is_empty()) {
        (true, true) => 36.0,
        (true, false) => 12.0 + 24.0 + 6.0 + text + 16.0,
        _ => 32.0 + text,
    }
}

pub fn pill_shaped(
    ui: &Ui,
    pos: Pos2,
    ic: Option<MaterialIcon>,
    label: &str,
    tone: Tone,
    pal: &Pal,
    corners: CornerRadius,
) -> Response {
    let width = pill_width(ui, ic.is_some(), label);
    let rect = Rect::from_min_size(pos, vec2(width, 36.0));
    let r = hit_one_of(ui, rect, ("pill", label));
    let t = motion::hover(ui, r.id, r.hovered());
    let (fill, ink) = match tone {
        Tone::Soft => (mix(pal.fill, pal.fill_hover, t), pal.text),
        Tone::Strong => (mix(pal.strong, pal.on_strong, t * 0.15), pal.on_strong),
        Tone::Plain => (pal.fill_hover.gamma_multiply(t), pal.text),
        Tone::Danger => {
            let red = if pal.dark {
                Color32::from_rgb(255, 120, 117)
            } else {
                Color32::from_rgb(196, 30, 32)
            };
            (red.gamma_multiply(0.13 + 0.10 * t), red)
        }
    };
    // Gives a little under the finger.
    let press = motion::hover(ui, r.id.with("press"), r.is_pointer_button_down_on());
    ui.painter()
        .rect_filled(rect.shrink(1.5 * press), corners, fill);
    let mut x = rect.left() + if label.is_empty() { 6.0 } else { 12.0 };
    if let Some(ic) = ic {
        icon(ui.painter(), pos2(x + 12.0, rect.center().y), ic, 22.0, ink);
        x += 30.0;
    } else {
        x += 4.0;
    }
    text(
        ui.painter(),
        pos2(x, rect.center().y - 10.0),
        label,
        spec(medium(14.0), ink, f32::INFINITY, 1, 20.0),
    );
    r
}

pub fn chip_width(ui: &Ui, label: &str) -> f32 {
    galley(
        ui.painter(),
        label,
        &spec(medium(14.0), Color32::WHITE, f32::INFINITY, 1, 20.0),
    )
    .size()
    .x + 24.0
}

pub fn chip(ui: &Ui, pos: Pos2, label: &str, on: bool, pal: &Pal) -> Response {
    let rect = Rect::from_min_size(pos, vec2(chip_width(ui, label), 32.0));
    let r = hit(ui, rect, ("chip", label));
    let t = motion::hover(ui, r.id, r.hovered());
    let sel = motion::hover(ui, r.id.with("on"), on);
    let fill = mix(mix(pal.fill, pal.fill_hover, t), pal.strong, sel);
    let ink = mix(pal.text, pal.on_strong, sel);
    let press = motion::hover(ui, r.id.with("press"), r.is_pointer_button_down_on());
    ui.painter()
        .rect_filled(rect.shrink(1.5 * press), round(8.0), fill);
    text(
        ui.painter(),
        pos2(rect.left() + 12.0, rect.center().y - 10.0),
        label,
        spec(medium(14.0), ink, f32::INFINITY, 1, 20.0),
    );
    r
}

/// A row of chips that wraps; returns the one that was pressed and the height used.
pub fn chips(
    ui: &Ui,
    pos: Pos2,
    width: f32,
    labels: &[String],
    on: usize,
    pal: &Pal,
) -> (Option<usize>, f32) {
    let (mut x, mut y) = (pos.x, pos.y);
    let mut pressed = None;
    for (i, l) in labels.iter().enumerate() {
        let w = chip_width(ui, l);
        if x + w > pos.x + width && x > pos.x {
            x = pos.x;
            y += 40.0;
        }
        if chip(ui, pos2(x, y), l, i == on, pal).clicked() {
            pressed = Some(i);
        }
        x += w + 12.0;
    }
    (pressed, y - pos.y + 32.0)
}

pub fn menu_frame(pal: &Pal) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.menu)
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(0, 8))
        .shadow(egui::Shadow {
            offset: [0, 4],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(if pal.dark { 110 } else { 40 }),
        })
}

pub fn menu_item(ui: &mut Ui, ic: Option<MaterialIcon>, label: &str, pal: &Pal) -> bool {
    let width = ui.available_width().max(200.0);
    let (rect, r) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    let t = motion::hover(ui, r.id, r.hovered());
    ui.painter().rect_filled(
        rect.shrink2(vec2(6.0, 0.0)),
        round(8.0),
        pal.fill_hover.gamma_multiply(t),
    );
    let mut x = rect.left() + 16.0;
    if let Some(ic) = ic {
        icon(
            ui.painter(),
            pos2(x + 12.0, rect.center().y),
            ic,
            22.0,
            pal.text,
        );
        x += 40.0;
    }
    text(
        ui.painter(),
        pos2(x, rect.center().y - 10.0),
        label,
        spec(regular(14.0), pal.text, rect.right() - x - 12.0, 1, 20.0),
    );
    r.clicked()
}

/// Opens a menu under a button.
pub fn dropdown(button: &Response, width: f32, pal: &Pal, content: impl FnOnce(&mut Ui)) {
    egui::Popup::menu(button)
        .frame(menu_frame(pal))
        .width(width)
        .gap(4.0)
        .show(|ui| {
            let t = motion::appear(ui.ctx(), button.id.with("menu"), 0.14);
            ui.set_opacity(t);
            ui.set_width(width);
            content(ui);
            t
        })
        .inspect(|m| {
            motion::grow_in(
                &button.ctx,
                &m.response,
                button.rect.center_bottom(),
                m.inner,
            );
        });
}

/// Copies a link to a video for Invidious or YouTube, or where the file is if it has neither.
fn share_items(ui: &mut Ui, id: &str, start: i64, pal: &Pal, acts: &mut Vec<Act>) -> bool {
    let choices = match (
        crate::downloads::real_id(id),
        crate::downloads::local_path(id),
    ) {
        (Some(id), _) => crate::util::share_links(id, start)
            .map(|(site, link)| (format!("Copy {site} link"), link))
            .to_vec(),
        (None, Some(p)) => vec![("Copy file path".into(), p.display().to_string())],
        _ => Vec::new(),
    };
    let mut done = false;
    for (label, what) in choices {
        if menu_item(ui, Some(ICON_LINK.outlined()), &label, pal) {
            acts.push(Act::Copy(what));
            done = true;
        }
    }
    done
}

/// The menu of a Share button. `at` is how far the video is, if a link can start there.
pub fn share_menu(button: &Response, id: &str, at: Option<f64>, pal: &Pal, acts: &mut Vec<Act>) {
    const W: f32 = 250.0;
    let at = at.filter(|t| *t >= 1.0 && crate::downloads::real_id(id).is_some());
    let key = button.id.with(("share-at", id));
    egui::Popup::menu(button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(menu_frame(pal))
        .width(W)
        .gap(4.0)
        .show(|ui| {
            ui.set_opacity(motion::appear(ui.ctx(), button.id.with("menu"), 0.14));
            ui.set_width(W);
            let mut on = ui.ctx().data(|d| d.get_temp(key)).unwrap_or(false);
            let start = at.filter(|_| on).unwrap_or(0.0) as i64;
            if share_items(ui, id, start, pal, acts) {
                ui.close();
            }
            let Some(t) = at else { return };
            let (div, _) = ui.allocate_exact_size(vec2(W, 9.0), Sense::hover());
            let line = (div.left() + 12.0)..=(div.right() - 12.0);
            ui.painter()
                .hline(line, div.center().y, Stroke::new(1.0, pal.line));
            let (row, r) = ui.allocate_exact_size(vec2(W, 36.0), Sense::click());
            let r = r.on_hover_cursor(CursorIcon::PointingHand);
            let over = motion::hover(ui, r.id, r.hovered());
            let back = pal.fill_hover.gamma_multiply(over);
            ui.painter()
                .rect_filled(row.shrink2(vec2(6.0, 0.0)), round(8.0), back);
            text(
                ui.painter(),
                pos2(row.left() + 16.0, row.center().y - 10.0),
                &format!("Start at {}", crate::util::clock(t)),
                spec(regular(14.0), pal.text, W - 88.0, 1, 20.0),
            );
            let switch =
                Rect::from_center_size(pos2(row.right() - 36.0, row.center().y), vec2(40.0, 22.0));
            if r.clicked() {
                on = !on;
                ui.ctx().data_mut(|d| d.insert_temp(key, on));
            }
            paint_switch(ui, switch, on, r.id.with("switch"), over, pal);
        });
}

/// Makes something a link: a click goes there, and like in a browser the middle button, Ctrl or
/// the right-click menu opens it in a new tab. `name` is for the tab, until its page has loaded.
pub fn link(r: &Response, pal: &Pal, acts: &mut Vec<Act>, name: &str, act: impl FnOnce() -> Act) {
    let mut chosen = false;
    egui::Popup::context_menu(r)
        .frame(menu_frame(pal))
        .width(220.0)
        .show(|ui| {
            ui.set_width(220.0);
            chosen = menu_item(ui, Some(ICON_TAB.outlined()), "Open in new tab", pal);
        });
    let ctrl = r.ctx.input(|i| i.modifiers.command);
    if chosen || r.middle_clicked() || (r.clicked() && ctrl) {
        acts.push(Act::InTab(Box::new(act()), name.into()));
    } else if r.clicked() {
        acts.push(act());
    }
}

const SAVE_W: f32 = 340.0;

/// Reusable "Save to…" popover anchored to `button`, with Watch later, custom playlists,
/// and inline playlist creation.
pub fn save_to_menu(button: &Response, cx: &mut Cx<'_>, v: &Video) {
    let pal = cx.pal;
    let own = crate::downloads::online(v);
    let v = &own;
    let later_on = cx.store.is_later(&v.id);
    let lists: Vec<(String, String, usize, bool)> = cx
        .store
        .data
        .lists
        .iter()
        .map(|l| {
            (
                l.id.clone(),
                l.name.clone(),
                l.videos.len(),
                l.videos.iter().any(|x| x.id == v.id),
            )
        })
        .collect();
    let pass_id = button.id.with("save-pass");
    let inline_id = button.id.with("inline-pl");
    let scroll_id = button.id.with("save-lists");
    egui::Popup::menu(button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .frame(menu_frame(&pal))
        .width(SAVE_W)
        .gap(4.0)
        .show(|ui| {
            let ctx = ui.ctx().clone();
            // Read first: asking egui for anything inside `data_mut` waits for itself forever.
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|d| d.insert_temp(pass_id, pass));
            ui.set_width(SAVE_W);

            let (hdr, _) = ui.allocate_exact_size(vec2(SAVE_W, 28.0), Sense::hover());
            text(
                ui.painter(),
                pos2(hdr.left() + 16.0, hdr.center().y - 9.0),
                "Save to…",
                spec(medium(13.0), pal.sub, hdr.width() - 32.0, 1, 18.0),
            );

            let check_row = |ui: &mut Ui, label: &str, count: Option<usize>, on: bool| -> bool {
                let width = ui.available_width().max(200.0);
                let (rect, r) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
                let r = r.on_hover_cursor(CursorIcon::PointingHand);
                let t = motion::hover(ui, r.id, r.hovered());
                ui.painter().rect_filled(
                    rect.shrink2(vec2(6.0, 0.0)),
                    round(8.0),
                    pal.fill_hover.gamma_multiply(t),
                );
                let ic = if on {
                    ICON_CHECK_BOX
                } else {
                    ICON_CHECK_BOX_OUTLINE_BLANK
                };
                let ic_col = if on { pal.link } else { pal.sub };
                icon(
                    ui.painter(),
                    pos2(rect.left() + 28.0, rect.center().y),
                    ic,
                    22.0,
                    ic_col,
                );
                let count_w = if let Some(n) = count {
                    let s = n.to_string();
                    let g = galley(
                        ui.painter(),
                        &s,
                        &spec(regular(12.0), pal.sub, 60.0, 1, 18.0),
                    );
                    let w = g.size().x;
                    ui.painter().galley(
                        pos2(rect.right() - 16.0 - w, rect.center().y - 9.0),
                        g,
                        pal.sub,
                    );
                    w + 12.0
                } else {
                    0.0
                };
                let tx = rect.left() + 52.0;
                text(
                    ui.painter(),
                    pos2(tx, rect.center().y - 10.0),
                    label,
                    spec(
                        regular(14.0),
                        pal.text,
                        (rect.right() - tx - 16.0 - count_w).max(20.0),
                        1,
                        20.0,
                    ),
                );
                r.clicked()
            };

            let notes = cx
                .store
                .data
                .notes
                .iter()
                .filter(|n| n.video == v.id)
                .count();
            if check_row(ui, "Watch later", None, later_on) {
                cx.store.toggle_later(v);
            }

            if !lists.is_empty() {
                egui::ScrollArea::vertical()
                    .id_salt(scroll_id)
                    .max_height(210.0)
                    .show(ui, |ui| {
                        for (id, name, count, on) in lists {
                            if check_row(ui, &name, Some(count), on) {
                                cx.store.toggle_in_list(&id, v);
                            }
                        }
                    });
            }

            let (div, _) = ui.allocate_exact_size(vec2(SAVE_W, 9.0), Sense::hover());
            ui.painter().hline(
                (div.left() + 12.0)..=(div.right() - 12.0),
                div.center().y,
                Stroke::new(1.0, pal.line),
            );

            // Notes are written right here, one after the other.
            let (nr, _) = ui.allocate_exact_size(
                vec2(SAVE_W, 32.0 + crate::notes::LINE + 8.0),
                Sense::hover(),
            );
            let label = match notes {
                0 => "Notes".to_string(),
                n => format!("Notes · {n} saved"),
            };
            text(
                ui.painter(),
                nr.min + vec2(16.0, 6.0),
                &label,
                spec(medium(13.0), pal.sub, SAVE_W - 32.0, 1, 18.0),
            );
            let at = nr.min + vec2(12.0, 30.0);
            if let Some((when, words)) =
                crate::notes::compose(ui, &v.id, "save", at, SAVE_W - 24.0, &pal)
            {
                cx.store.add_note(v, when, &words);
            }
            let (div, _) = ui.allocate_exact_size(vec2(SAVE_W, 9.0), Sense::hover());
            ui.painter().hline(
                (div.left() + 12.0)..=(div.right() - 12.0),
                div.center().y,
                Stroke::new(1.0, pal.line),
            );
            let (mut creating, mut draft, mut focus): (bool, String, bool) = ctx
                .data(|d| d.get_temp(inline_id))
                .unwrap_or((false, String::new(), false));
            if !creating {
                if menu_item(ui, Some(ICON_ADD), "New playlist", &pal) {
                    creating = true;
                    focus = true;
                }
            } else {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.add_space(12.0);
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut draft)
                            .hint_text("Playlist name")
                            .desired_width(SAVE_W - 98.0),
                    );
                    if focus {
                        edit.request_focus();
                        focus = false;
                    }
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let trimmed = draft.trim().to_string();
                    let can_create = !trimmed.is_empty();
                    let btn = ui.add_enabled(
                        can_create,
                        egui::Button::new(
                            egui::RichText::new("Create")
                                .font(medium(13.0))
                                .color(if can_create { pal.on_strong } else { pal.sub }),
                        )
                        .fill(if can_create { pal.strong } else { pal.fill })
                        .corner_radius(round(14.0)),
                    );
                    if (enter || btn.clicked()) && can_create {
                        cx.store.new_list(&trimmed, Some(v));
                        draft.clear();
                        creating = false;
                    }
                });
                ui.add_space(4.0);
            }
            ctx.data_mut(|d| d.insert_temp(inline_id, (creating, draft, focus)));
        });
}

fn thumb_save_button(
    ui: &Ui,
    cx: &mut Cx,
    card_rect: Rect,
    pic: Rect,
    v: &Video,
    kind: &'static str,
) -> Option<Response> {
    if v.id.is_empty() {
        return None;
    }
    let own = crate::downloads::online(v);
    let save_id = ui.scope_id().with(("save-btn", kind, &own.id));
    let pass = ui.ctx().cumulative_pass_nr();
    let popup_id = save_id.with("popup");
    let was_open = egui::Popup::is_id_open(ui.ctx(), popup_id)
        || ui.ctx().data(|d| {
            d.get_temp::<u64>(save_id.with("save-pass"))
                .is_some_and(|p| p + 1 >= pass)
        });
    let visible = card_rect.intersect(ui.clip_rect());
    let hovered = visible.is_positive() && ui.rect_contains_pointer(visible);
    if !hovered && !was_open {
        return None;
    }
    let saved = cx.store.is_saved_anywhere(&own.id);
    let btn_rect = Rect::from_min_size(pic.min + vec2(6.0, 6.0), vec2(28.0, 28.0));
    let save_btn = ui
        .interact(btn_rect, save_id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let bg = if save_btn.hovered() || was_open {
        Color32::from_black_alpha(230)
    } else {
        Color32::from_black_alpha(190)
    };
    ui.painter().rect_filled(btn_rect, round(6.0), bg);
    let ic = if saved {
        ICON_BOOKMARK
    } else {
        ICON_BOOKMARK.outlined()
    };
    icon(ui.painter(), btn_rect.center(), ic, 18.0, Color32::WHITE);
    let save_btn = if was_open {
        save_btn
    } else {
        save_btn.on_hover_text(if saved {
            "Saved — edit playlists"
        } else {
            "Save to playlist"
        })
    };
    save_to_menu(&save_btn, cx, v);
    Some(save_btn)
}

fn letter_color(name: &str) -> Color32 {
    const SET: [[u8; 3]; 10] = [
        [0xEF, 0x6C, 0x00],
        [0x00, 0x79, 0x6B],
        [0x51, 0x2D, 0xA8],
        [0xC2, 0x18, 0x5B],
        [0x33, 0x69, 0x1E],
        [0x02, 0x77, 0xBD],
        [0x5D, 0x40, 0x37],
        [0x45, 0x5A, 0x64],
        [0x78, 0x90, 0x9C],
        [0xAA, 0x47, 0xBC],
    ];
    let n = name
        .bytes()
        .fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let [r, g, b] = SET[(n % 10) as usize];
    Color32::from_rgb(r, g, b)
}

/// What to load for a channel's picture; falls back on asking for the channel itself.
pub fn face_key(avatar: &str, channel: &str) -> String {
    match (avatar.is_empty(), channel.is_empty()) {
        (_, true) => avatar.into(),
        (true, _) => format!("@{channel}"),
        _ => format!("{avatar}|@{channel}"),
    }
}

pub fn face_of(cx: &Cx, v: &Video) -> String {
    if v.avatar.is_empty() {
        face_key(&cx.store.known_avatar(&v.author_id), &v.author_id)
    } else {
        face_key(&v.avatar, &v.author_id)
    }
}

pub fn face(ui: &Ui, cx: &mut Cx, rect: Rect, url: &str, name: &str) {
    let max_w = if ui.ctx().pixels_per_point() > 1.25 {
        256
    } else {
        200
    };
    if let Some(t) = cx.img.get(url, max_w) {
        picture(ui, rect, &t, round(rect.width() / 2.0));
        return;
    }
    ui.painter()
        .circle_filled(rect.center(), rect.width() / 2.0, letter_color(name));
    let first = name
        .trim_start_matches('@')
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        first,
        regular(rect.width() * 0.5),
        Color32::WHITE,
    );
}

/// Draws a picture filling `rect`, cropped evenly when the shapes differ.
pub fn picture(ui: &Ui, rect: Rect, tex: &egui::TextureHandle, corners: CornerRadius) {
    picture_id(ui, rect, tex.id(), tex.resolution_vec2(), corners);
}

/// Draws any registered texture ID (including zero-copy OpenGL textures) filling `rect`.
pub fn picture_id(ui: &Ui, rect: Rect, tex_id: egui::TextureId, size: Vec2, corners: CornerRadius) {
    picture_tinted(ui, rect, tex_id, size, corners, 1.0);
}

/// Like `picture_id`, `shown` of the way faded in.
fn picture_tinted(
    ui: &Ui,
    rect: Rect,
    tex_id: egui::TextureId,
    size: Vec2,
    corners: CornerRadius,
    shown: f32,
) {
    let (have, want) = (
        size.x / size.y.max(1.0),
        rect.width() / rect.height().max(1.0),
    );
    let mut uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if have > want {
        let cut = (1.0 - want / have) / 2.0;
        uv = Rect::from_min_max(pos2(cut, 0.0), pos2(1.0 - cut, 1.0));
    } else if want > have {
        let cut = (1.0 - have / want) / 2.0;
        uv = Rect::from_min_max(pos2(0.0, cut), pos2(1.0, 1.0 - cut));
    }
    ui.painter().add(Shape::Rect(
        egui::epaint::RectShape::filled(rect, corners, Color32::WHITE.gamma_multiply(shown))
            .with_texture(tex_id, uv),
    ));
}

pub fn badge(ui: &Ui, rect: Rect, label: &str, live: bool) {
    let g = galley(
        ui.painter(),
        label,
        &spec(medium(12.0), Color32::WHITE, 200.0, 1, 18.0),
    );
    let size = g.size() + vec2(8.0, 0.0);
    let at = Rect::from_min_size(rect.max - vec2(8.0, 8.0) - size, size);
    let fill = if live {
        Color32::from_rgba_unmultiplied(0xcc, 0, 0, 230)
    } else {
        Color32::from_black_alpha(170)
    };
    ui.painter().rect_filled(at, round(4.0), fill);
    ui.painter()
        .galley(at.min + vec2(4.0, 0.0), g, Color32::WHITE);
}

/// A video's picture with its length and how much was watched.
pub fn thumb(ui: &Ui, cx: &mut Cx, rect: Rect, v: &Video, radius: f32) {
    thumb_ex(ui, cx, rect, v, radius, false);
}

/// A video's picture with inline muted hover preview support.
pub fn thumb_preview(ui: &Ui, cx: &mut Cx, rect: Rect, v: &Video, radius: f32) {
    thumb_ex(ui, cx, rect, v, radius, true);
}

fn thumb_ex(ui: &Ui, cx: &mut Cx, rect: Rect, v: &Video, radius: f32, allow_preview: bool) {
    // The "Rounded corners" setting: square pictures when it is off.
    let radius = if cx.store.data.settings.round_corners {
        radius
    } else {
        0.0
    };
    let corners = round(radius);
    ui.painter().rect_filled(rect, corners, cx.pal.skeleton);
    if allow_preview {
        let visible = rect.intersect(ui.clip_rect());
        if visible.is_positive()
            && ui.rect_contains_pointer(visible)
            && !ui.ctx().egui_is_using_pointer()
        {
            cx.preview.note_hover(v);
        }
        if let Some((tex, pos, dur)) = cx.preview.active_frame(&v.id) {
            picture(ui, rect, tex, corners);
            if dur > 0.0 {
                let frac = (pos / dur).clamp(0.0, 1.0) as f32;
                let clip = ui.painter().with_clip_rect(
                    Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), rect.max)
                        .intersect(ui.clip_rect()),
                );
                clip.rect_filled(rect, corners, Color32::from_black_alpha(140));
                let mut part = rect;
                part.set_width(rect.width() * frac);
                clip.with_clip_rect(part.intersect(clip.clip_rect()))
                    .rect_filled(rect, corners, cx.pal.red);
            }
            let badge_rect = Rect::from_min_size(
                pos2(rect.right() - 30.0, rect.top() + 8.0),
                Vec2::splat(22.0),
            );
            ui.painter()
                .rect_filled(badge_rect, round(6.0), Color32::from_black_alpha(175));
            icon(
                ui.painter(),
                badge_rect.center(),
                ICON_VOLUME_OFF,
                15.0,
                Color32::WHITE,
            );
            return;
        }
    }
    let max_w = if ui.ctx().pixels_per_point() > 1.25 {
        1280
    } else {
        720
    };
    let url = cx.display_thumb(ui, v);
    let tex = cx.img.get(&url, max_w);
    // Pictures that were still loading fade in; ones already here are simply there.
    let shown = motion::hover(ui, Id::unique(("thumb-in", &url)), tex.is_some());
    if let Some(t) = tex {
        picture_tinted(
            ui,
            rect,
            t.id(),
            t.resolution_vec2(),
            corners,
            motion::ease(shown),
        );
    } else if let Some(path) = crate::downloads::local_path(&v.id) {
        // A song without a cover, or a file whose picture is still being made.
        let ic = if crate::downloads::is_audio(path) {
            ICON_MUSIC_NOTE
        } else {
            ICON_MOVIE.outlined()
        };
        let size = (rect.height() * 0.35).min(56.0);
        icon(ui.painter(), rect.center(), ic, size, cx.pal.sub);
    }
    if v.live {
        badge(ui, rect, "LIVE", true);
    } else if v.upcoming {
        badge(ui, rect, "UPCOMING", false);
    } else if v.length > 0 {
        badge(ui, rect, &clock(v.length as f64), false);
    }
    if let Some(done) = cx.store.progress(v).filter(|d| *d > 0.01) {
        let clip = ui.painter().with_clip_rect(
            Rect::from_min_max(pos2(rect.left(), rect.bottom() - 4.0), rect.max)
                .intersect(ui.clip_rect()),
        );
        // Drawn as the thumbnail's own shape so the bar follows its round corners.
        clip.rect_filled(rect, corners, Color32::from_white_alpha(90));
        let mut part = rect;
        part.set_width(rect.width() * done);
        clip.with_clip_rect(part.intersect(clip.clip_rect()))
            .rect_filled(rect, corners, cx.pal.red);
    }
}

pub fn verified(ui: &Ui, pos: Pos2, color: Color32) {
    icon(ui.painter(), pos, ICON_CHECK_CIRCLE, 14.0, color);
}

/// The three-dot menu of a video. `from` names the saved list the video is shown in.
pub fn video_menu(ui: &Ui, cx: &mut Cx, center: Pos2, v: &Video, from: Option<&str>) {
    let rect = Rect::from_center_size(center, Vec2::splat(36.0));
    let r = hit_one_of(ui, rect, ("dots", &v.id));
    if r.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&r)) {
        ui.painter().circle_filled(center, 18.0, cx.pal.fill_hover);
    }
    icon(ui.painter(), center, ICON_MORE_VERT, 22.0, cx.pal.text);
    let pal = cx.pal;
    // Playlists and links are about the video itself, also when this is the file of it.
    let own = &crate::downloads::online(v);
    let file = crate::downloads::local_path(&v.id);
    dropdown(&r, 250.0, &pal, |ui| {
        if menu_item(ui, Some(ICON_TAB.outlined()), "Open in new tab", &pal) {
            cx.acts.push(Act::InTab(Box::new(play(v)), v.title.clone()));
        }
        if menu_item(ui, Some(ICON_QUEUE_MUSIC.outlined()), "Add to queue", &pal) {
            cx.acts.push(Act::Enqueue(v.clone()));
        }
        if let Some(path) = file {
            if own.id != v.id && menu_item(ui, Some(ICON_PUBLIC), "Watch online", &pal) {
                cx.acts.push(play(own));
            }
            if menu_item(
                ui,
                Some(ICON_FOLDER_OPEN.outlined()),
                "Show in folder",
                &pal,
            ) {
                cx.acts.push(Act::Reveal(path.into()));
            }
            if menu_item(ui, Some(ICON_DELETE.outlined()), "Delete file", &pal) {
                cx.acts.push(Act::DeleteFile(path.into(), v.title.clone()));
            }
        }
        let (shown, v) = (v, own);
        let later = if cx.store.is_later(&v.id) {
            "Remove from Watch later"
        } else {
            "Save to Watch later"
        };
        if menu_item(ui, Some(ICON_SCHEDULE.outlined()), later, &pal) {
            cx.acts.push(Act::Later(v.clone()));
        }
        let noted = if cx.store.is_later(&v.id) {
            "Add a note"
        } else {
            "Save with a note"
        };
        if menu_item(ui, Some(ICON_STICKY_NOTE_2.outlined()), noted, &pal) {
            cx.acts.push(Act::Note(v.clone()));
        }
        if menu_item(
            ui,
            Some(ICON_PLAYLIST_ADD.outlined()),
            "Save to playlist",
            &pal,
        ) {
            cx.acts.push(Act::SaveTo(v.clone()));
        }
        if file.is_none()
            && !v.live
            && !v.upcoming
            && menu_item(ui, Some(ICON_DOWNLOAD), "Download", &pal)
        {
            cx.acts.push(Act::Download(vec![v.clone()], String::new()));
        }
        share_items(ui, &v.id, 0, &pal, cx.acts);
        let v = shown;
        let watched = cx.store.is_watched(&v.id);
        if menu_item(
            ui,
            Some(if watched {
                ICON_VISIBILITY_OFF.outlined()
            } else {
                ICON_CHECK_CIRCLE.outlined()
            }),
            if watched {
                "Mark as unwatched"
            } else {
                "Mark as watched"
            },
            &pal,
        ) {
            cx.acts.push(Act::MarkWatched(v.clone(), !watched));
        }
        if menu_item(ui, Some(ICON_OPEN_IN_NEW), "Open in external player", &pal) {
            cx.acts.push(Act::OpenExternal {
                url: match file {
                    Some(p) => p.display().to_string(),
                    None => format!("https://youtu.be/{}", v.id),
                },
                title: v.title.clone(),
                pos: cx.store.resume_at(v),
            });
        }
        if !v.author_id.is_empty()
            && !cx.store.is_blocked_channel(&v.author_id)
            && menu_item(ui, Some(ICON_BLOCK), "Hide channel", &pal)
        {
            cx.acts
                .push(Act::HideChannel(v.author_id.clone(), v.author.clone()));
        }
        match from {
            Some("history") => {
                if menu_item(
                    ui,
                    Some(ICON_DELETE.outlined()),
                    "Remove from history",
                    &pal,
                ) {
                    cx.acts.push(Act::ForgetSeen(v.id.clone()));
                }
            }
            Some(list)
                if menu_item(
                    ui,
                    Some(ICON_DELETE.outlined()),
                    "Remove from playlist",
                    &pal,
                ) =>
            {
                cx.acts.push(Act::RemoveFrom(list.into(), v.id.clone()));
            }
            _ => {}
        }
    });
}

fn channel_name(ui: &Ui, cx: &mut Cx, pos: Pos2, v: &Video, size: f32, width: f32) -> f32 {
    let probe = spec(regular(size), cx.pal.sub, width - 20.0, 1, size + 6.0);
    let g = galley(ui.painter(), &v.author, &probe);
    let rect = Rect::from_min_size(pos, g.size());
    let r = hit_one_of(ui, rect, ("by", &v.id));
    let ink = if r.hovered() { cx.pal.text } else { cx.pal.sub };
    ui.painter()
        .galley_with_override_text_color(pos, g.clone(), ink);
    if v.verified {
        verified(ui, pos2(rect.right() + 11.0, rect.center().y), cx.pal.sub);
    }
    if !v.author_id.is_empty() {
        link(&r, &cx.pal, cx.acts, &v.author, || {
            Act::Go(Route::Channel(v.author_id.clone()))
        });
    }
    rect.width() + if v.verified { 20.0 } else { 0.0 }
}

/// Height of a home-page card at this width.
pub fn card_height(width: f32) -> f32 {
    width * 9.0 / 16.0 + 12.0 + 44.0 + 4.0 + 40.0
}

pub fn video_card(ui: &Ui, cx: &mut Cx, rect: Rect, v: &Video, with_face: bool) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    // Files that didn't come from here have no channel to show.
    let show_channel = with_face && !(v.author.is_empty() && v.author_id.is_empty());
    let with_face = show_channel && cx.store.data.settings.card_faces;
    let r = hit(ui, rect, ("card", &v.id));
    let pic = Rect::from_min_size(rect.min, vec2(rect.width(), rect.width() * 9.0 / 16.0));
    // A soft panel behind the card that is pointed at.
    let over = motion::hover(ui, r.id, ui.rect_contains_pointer(rect));
    if over > 0.0 {
        ui.painter().rect_filled(
            rect.expand(7.0),
            round(if cx.store.data.settings.round_corners {
                16.0
            } else {
                0.0
            }),
            cx.pal.fill.gamma_multiply(over * 0.6),
        );
    }
    thumb_preview(ui, cx, pic, v, 12.0);
    let save_btn = thumb_save_button(ui, cx, rect, pic, v, "card");
    let top = pic.bottom() + 12.0;
    let mut x = rect.left();
    if with_face {
        let at = Rect::from_min_size(pos2(x, top), Vec2::splat(36.0));
        let known = face_of(cx, v);
        face(ui, cx, at, &known, &v.author);
        if !v.author_id.is_empty() {
            let r = hit(ui, at, ("face", &v.id));
            link(&r, &cx.pal, cx.acts, &v.author, || {
                Act::Go(Route::Channel(v.author_id.clone()))
            });
        }
        x += 44.0;
    }
    let width = rect.right() - x - 24.0;
    let display_title = cx.display_title(ui, v);
    let h = text(
        ui.painter(),
        pos2(x, top),
        &display_title,
        spec(medium(16.0), cx.pal.text, width, 2, 22.0),
    )
    .y;
    let y = top + h.max(22.) + 2.;
    let offset = if show_channel {
        channel_name(ui, cx, pos2(x, y), v, 14., width) + 10.
    } else {
        0.
    };
    let vtxt = cx.video_views(v);
    let meta = join_dots(&[vtxt.trim_end_matches(" views").to_string(), when(v)]);
    let len = ui
        .painter()
        .layout_no_wrap(meta.clone(), regular(14.), cx.pal.sub)
        .size()
        .x;
    let at = if width - offset >= len {
        pos2(x + offset, y)
    } else {
        pos2(x, y + 20.)
    };
    text(
        ui.painter(),
        at,
        &meta,
        spec(regular(14.), cx.pal.sub, width, 1, 20.),
    );
    let menu = pos2(rect.right() - 10., top + 12.);
    video_menu(ui, cx, menu, v, None);
    let save_hit = save_btn
        .as_ref()
        .is_some_and(|b| b.clicked() || b.hovered());
    if !save_hit {
        link(&r, &cx.pal, cx.acts, &v.title, || play(v));
    }
}

pub fn playlist_card(
    ui: &Ui,
    cx: &mut Cx,
    rect: Rect,
    title: &str,
    pic: &str,
    count: i64,
    sub: &str,
) -> Response {
    let r = hit_one_of(ui, rect, ("list", title));
    let pic_rect = Rect::from_min_size(rect.min, vec2(rect.width(), rect.width() * 9.0 / 16.0));
    playlist_thumb(ui, cx, pic_rect, pic, count);
    let y = pic_rect.bottom() + 12.0;
    let h = text(
        ui.painter(),
        pos2(rect.left(), y),
        title,
        spec(medium(14.0), cx.pal.text, rect.width() - 8.0, 2, 20.0),
    )
    .y;
    text(
        ui.painter(),
        pos2(rect.left(), y + h + 2.0),
        sub,
        spec(regular(14.0), cx.pal.sub, rect.width() - 8.0, 1, 20.0),
    );
    r
}

/// A playlist's picture: two sheets peeking out behind it and how many videos it has.
pub fn playlist_thumb(ui: &Ui, cx: &mut Cx, rect: Rect, pic: &str, count: i64) {
    let p = ui.painter();
    let tint = |t| mix(cx.pal.bg, cx.pal.sub, t);
    p.rect_filled(
        rect.shrink2(vec2(16.0, 0.0)).translate(vec2(0.0, -8.0)),
        round(12.0),
        tint(0.35),
    );
    p.rect_filled(
        rect.shrink2(vec2(8.0, 0.0)).translate(vec2(0.0, -4.0)),
        round(12.0),
        tint(0.6),
    );
    p.rect_filled(
        rect.expand(1.0).translate(vec2(0.0, 0.0)),
        round(12.0),
        cx.pal.bg,
    );
    p.rect_filled(rect, round(12.0), cx.pal.skeleton);
    let max_w = if ui.ctx().pixels_per_point() > 1.25 {
        1280
    } else {
        720
    };
    if let Some(t) = cx.img.get(pic, max_w) {
        picture(ui, rect, &t, round(12.0));
    }
    let label = format!("{count} video{}", if count == 1 { "" } else { "s" });
    badge(ui, rect, &label, false);
}

/// The grey of things still loading. Breathes slowly, in a wave across the page.
pub fn waiting_tint(ui: &Ui, pal: &Pal, at: Pos2) -> Color32 {
    if motion::still() {
        return pal.skeleton;
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
    let wave = ui.input(|i| i.time) as f32 * 3.6 - (at.x + at.y) * 0.004;
    mix(pal.skeleton, pal.fill, 0.5 + 0.5 * wave.sin())
}

/// Grey shapes that stand in for cards while they load.
pub fn skeleton_card(ui: &Ui, pal: &Pal, rect: Rect) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    let c = waiting_tint(ui, pal, rect.min);
    let h = rect.width() * 9.0 / 16.0;
    p.rect_filled(
        Rect::from_min_size(rect.min, vec2(rect.width(), h)),
        round(12.0),
        c,
    );
    let top = rect.top() + h + 12.0;
    p.circle_filled(pos2(rect.left() + 18.0, top + 18.0), 18.0, c);
    let x = rect.left() + 48.0;
    let w = rect.width() - 48.0;
    p.rect_filled(
        Rect::from_min_size(pos2(x, top), vec2(w * 0.9, 20.0)),
        round(4.0),
        c,
    );
    p.rect_filled(
        Rect::from_min_size(pos2(x, top + 28.0), vec2(w * 0.6, 20.0)),
        round(4.0),
        c,
    );
}

/// Cards per row for a width, moved one step by the "Videos per row" setting.
pub fn columns_for(width: f32, density: usize) -> usize {
    let base = columns(width);
    match density {
        0 if base > 1 => base - 1,
        2 if width >= 460.0 => (base + 1).min(8),
        _ => base,
    }
}

pub fn columns(width: f32) -> usize {
    if width < 620.0 {
        1
    } else if width < 920.0 {
        2
    } else if width < 1520.0 {
        3
    } else if width < 1920.0 {
        4
    } else if width < 2320.0 {
        5
    } else {
        6
    }
}

/// The grid of cards used by the home page, channels and saved lists.
pub fn grid(ui: &mut Ui, cx: &mut Cx, items: &[Item], waiting: usize, with_face: bool) {
    let gap = 16.0;
    let width = ui.available_width();
    let cols = columns_for(width, cx.store.data.settings.grid_density);
    let w = (width - gap * (cols - 1) as f32) / cols as f32;
    let h = card_height(w) + 24.0;
    let total = items.len() + waiting;
    let (area, _) =
        ui.allocate_exact_size(vec2(width, total.div_ceil(cols) as f32 * h), Sense::hover());
    for i in 0..total {
        let rect = Rect::from_min_size(
            area.min + vec2((i % cols) as f32 * (w + gap), (i / cols) as f32 * h),
            vec2(w, h - 24.0),
        );
        if !ui.is_rect_visible(rect) {
            continue;
        }
        match items.get(i) {
            None => skeleton_card(ui, &cx.pal, rect),
            Some(Item::Video(v)) => video_card(ui, cx, rect, v, with_face),
            Some(Item::Playlist(p)) => playlist_item(ui, cx, rect, p),
            Some(Item::Channel(c)) => channel_tile(ui, cx, rect, c),
        }
    }
}

pub fn playlist_item(ui: &Ui, cx: &mut Cx, rect: Rect, p: &Playlist) {
    let r = playlist_card(ui, cx, rect, &p.title, &p.thumb, p.count, &p.author);
    link(&r, &cx.pal, cx.acts, &p.title, || {
        Act::Go(Route::Playlist(p.id.clone()))
    });
}

fn channel_tile(ui: &Ui, cx: &mut Cx, rect: Rect, c: &Channel) {
    let r = hit(ui, rect, ("ch", &c.id));
    let size = (rect.width() * 0.4).min(136.0);
    let at = Rect::from_center_size(
        pos2(rect.center().x, rect.top() + size / 2.0 + 16.0),
        Vec2::splat(size),
    );
    face(ui, cx, at, &c.avatar, &c.name);
    let name = egui::text::LayoutJob::simple_singleline(c.name.clone(), medium(16.0), cx.pal.text);
    let name = crate::bidi::lay(ui.painter(), name).galley;
    let spot =
        Align2::CENTER_CENTER.anchor_size(pos2(rect.center().x, at.bottom() + 24.0), name.size());
    ui.painter().galley(spot.min, name, cx.pal.text);
    link(&r, &cx.pal, cx.acts, &c.name, || {
        Act::Go(Route::Channel(c.id.clone()))
    });
}

/// Draws a growing list as a grid, asking for more near its end.
pub fn feed_grid(ui: &mut Ui, cx: &mut Cx, feed: &mut Feed, with_face: bool, empty: &str) {
    let waiting = if feed.loading() {
        if feed.items.is_empty() {
            12
        } else {
            columns_for(ui.available_width(), cx.store.data.settings.grid_density)
        }
    } else {
        0
    };
    grid(ui, cx, &feed.items, waiting, with_face);
    feed_end(ui, cx, feed, empty);
}

/// The bottom of a growing list: loads more, or says why there is nothing.
pub fn feed_end(ui: &mut Ui, cx: &mut Cx, feed: &mut Feed, empty: &str) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    if let Some(e) = feed.error.clone() {
        if notice(
            ui,
            cx,
            ICON_ERROR.outlined(),
            "This didn't load",
            &e,
            Some("Try again"),
        ) {
            let ctx = ui.ctx().clone();
            feed.retry(&ctx);
        }
    } else if feed.finished() && feed.items.is_empty() {
        notice(ui, cx, ICON_VIDEO_LIBRARY.outlined(), empty, "", None);
    } else if ui.clip_rect().expand(900.0).intersects(area) {
        feed.more(ui.ctx());
    }
}

/// A centred message with an optional button; true when the button was pressed.
pub fn notice(
    ui: &mut Ui,
    cx: &Cx,
    ic: MaterialIcon,
    title: &str,
    body: &str,
    button: Option<&str>,
) -> bool {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 260.0), Sense::hover());
    let c = area.center_top();
    icon(ui.painter(), c + vec2(0.0, 60.0), ic, 64.0, cx.pal.sub);
    let center = |y: f32, s: &str, sp: TextSpec| {
        let g = galley(ui.painter(), s, &sp);
        let size = g.size();
        ui.painter()
            .galley(pos2(c.x - size.x / 2.0, area.top() + y), g, sp.color);
        size.y
    };
    let w = area.width().min(620.0);
    let mut y = 110.0;
    y += center(y, title, spec(medium(20.0), cx.pal.text, w, 2, 28.0)) + 6.0;
    if !body.is_empty() {
        y += center(y, body, spec(regular(14.0), cx.pal.sub, w, 3, 20.0)) + 14.0;
    }
    match button {
        Some(b) => {
            let bw = pill_width(ui, false, b);
            pill(
                ui,
                pos2(c.x - bw / 2.0, area.top() + y),
                None,
                b,
                Tone::Strong,
                &cx.pal,
            )
            .clicked()
        }
        None => false,
    }
}

pub fn spinner(ui: &Ui, center: Pos2, radius: f32, color: Color32) {
    let t = ui.input(|i| i.time) as f32;
    let start = t * 5.0;
    let sweep = 1.2 + (t * 2.4).sin() * 0.9 + 1.4;
    let points: Vec<Pos2> = (0..=28)
        .map(|i| {
            let a = start + sweep * i as f32 / 28.0;
            center + vec2(a.cos(), a.sin()) * radius
        })
        .collect();
    ui.painter()
        .add(Shape::line(points, Stroke::new(radius / 7.0, color)));
    ui.ctx().request_repaint();
}

/// "Subscribe", and once that is done a menu for notifications and for leaving.
pub fn subscribe_button(ui: &Ui, cx: &mut Cx, pos: Pos2, sub: Sub) -> f32 {
    let pal = cx.pal;
    if !cx.store.is_sub(&sub.id) {
        let r = pill(ui, pos, None, "Subscribe", Tone::Strong, &pal);
        if r.clicked() && !sub.id.is_empty() {
            cx.acts.push(Act::Subscribe(sub));
        }
        return r.rect.width();
    }
    let quiet = cx.store.data.alerts.is_quiet(&sub.id);
    let ic = if quiet {
        ICON_NOTIFICATIONS_OFF
    } else {
        ICON_NOTIFICATIONS
    };
    let r = pill(ui, pos, Some(ic.outlined()), "Subscribed", Tone::Soft, &pal);
    dropdown(&r, 260.0, &pal, |ui| {
        let (ic, label) = if quiet {
            (ICON_NOTIFICATIONS, "Turn on notifications")
        } else {
            (ICON_NOTIFICATIONS_OFF, "Turn off notifications")
        };
        if menu_item(ui, Some(ic.outlined()), label, &pal) {
            cx.store.data.alerts.set_quiet(&sub.id, !quiet);
            cx.store.save_alerts();
        }
        if menu_item(ui, Some(ICON_PERSON_REMOVE.outlined()), "Unsubscribe", &pal) {
            cx.acts.push(Act::Subscribe(sub.clone()));
        }
    });
    r.rect.width()
}

pub fn sub_of(v: &Video) -> Sub {
    Sub {
        id: v.author_id.clone(),
        name: v.author.clone(),
        avatar: v.avatar.clone(),
    }
}

/// A wide row: the picture on the left, everything about the video on the right.
pub fn video_row(
    ui: &mut Ui,
    cx: &mut Cx,
    v: &Video,
    pic_w: f32,
    from: Option<&str>,
    big: bool,
) -> Response {
    let width = ui.available_width();
    let pic_h = pic_w * 9.0 / 16.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, pic_h + 16.0), Sense::hover());
    let r = hit_one_of(ui, rect, ("row", &v.id));
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let pic = Rect::from_min_size(rect.min, vec2(pic_w, pic_h));
    thumb_preview(ui, cx, pic, v, if pic_w > 200.0 { 12.0 } else { 8.0 });
    let _save_btn = thumb_save_button(ui, cx, rect, pic, v, "row");
    let x = pic.right() + 16.0;
    let w = rect.right() - x - 44.0;
    let y = rect.top();
    let title = if big {
        spec(regular(18.0), cx.pal.text, w, 2, 26.0)
    } else {
        spec(medium(16.0), cx.pal.text, w, 2, 22.0)
    };
    let display_title = cx.display_title(ui, v);
    let mut y = y + text(ui.painter(), pos2(x, y), &display_title, title).y;
    let vtxt = cx.video_views(v);
    if big {
        y += 2.0;
        text(
            ui.painter(),
            pos2(x, y),
            &join_dots(&[vtxt, when(v)]),
            spec(regular(12.0), cx.pal.sub, w, 1, 18.0),
        );
        y += 30.0;
        let at = Rect::from_min_size(pos2(x, y), Vec2::splat(24.0));
        let known = face_of(cx, v);
        face(ui, cx, at, &known, &v.author);
        channel_name(ui, cx, pos2(x + 32.0, y + 3.0), v, 12.0, w - 32.0);
        y += 36.0;
    } else {
        y += 4.0;
        let by = channel_name(ui, cx, pos2(x, y), v, 12.0, w * 0.6);
        let mut rest = join_dots(&[vtxt, when(v)]);
        if !rest.is_empty() {
            rest = format!(" • {rest}");
        }
        text(
            ui.painter(),
            pos2(x + by, y),
            &rest,
            spec(regular(12.0), cx.pal.sub, (w - by).max(10.0), 1, 18.0),
        );
        y += 26.0;
    }
    let room = ((pic.bottom() - y) / 18.0) as usize;
    if room > 0 && !v.desc.is_empty() && pic_w > 200.0 {
        let one = v.desc.split_whitespace().collect::<Vec<_>>().join(" ");
        text(
            ui.painter(),
            pos2(x, y),
            &one,
            spec(regular(12.0), cx.pal.sub, w, room.min(2), 18.0),
        );
    }
    video_menu(
        ui,
        cx,
        pos2(rect.right() - 20.0, rect.top() + 18.0),
        v,
        from,
    );
    r
}

/// The small rows beside a playing video.
pub fn side_row(ui: &mut Ui, cx: &mut Cx, v: &Video) -> Response {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 94.0 + 8.0), Sense::hover());
    let r = hit(ui, rect, ("side", &v.id));
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let pic = Rect::from_min_size(rect.min, vec2(168.0, 94.0));
    thumb_preview(ui, cx, pic, v, 8.0);
    let _save_btn = thumb_save_button(ui, cx, rect, pic, v, "side");
    let x = pic.right() + 8.0;
    let w = rect.right() - x - 28.0;
    let display_title = cx.display_title(ui, v);
    let h = text(
        ui.painter(),
        pos2(x, rect.top()),
        &display_title,
        spec(medium(14.0), cx.pal.text, w, 2, 20.0),
    )
    .y;
    let y = rect.top() + h + 4.0;
    channel_name(ui, cx, pos2(x, y), v, 12.0, w);
    let vtxt = cx.video_views(v);
    text(
        ui.painter(),
        pos2(x, y + 18.0),
        &join_dots(&[vtxt, when(v)]),
        spec(regular(12.0), cx.pal.sub, w, 1, 18.0),
    );
    video_menu(
        ui,
        cx,
        pos2(rect.right() - 10.0, rect.top() + 12.0),
        v,
        None,
    );
    r
}

// ---------------------------------------------------------------- text with links in it

pub enum Piece {
    Url(String),
    Time(f64),
    Tag(String),
}

fn pieces(text: &str) -> Vec<(String, Option<Piece>)> {
    let mut out: Vec<(String, Option<Piece>)> = Vec::new();
    let mut plain = String::new();
    for word in text.split_inclusive(char::is_whitespace) {
        let bare = word.trim_end();
        let core = bare.trim_end_matches([',', '.', ')', ';', '!', ']']);
        let kind = if core.starts_with("https://") || core.starts_with("http://") {
            Some(Piece::Url(core.into()))
        } else if let Some(t) = crate::api::parse_clock(core) {
            Some(Piece::Time(t))
        } else if core.len() > 1
            && core.starts_with('#')
            && core[1..].chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            Some(Piece::Tag(core.into()))
        } else {
            None
        };
        match kind {
            Some(k) => {
                if !plain.is_empty() {
                    out.push((std::mem::take(&mut plain), None));
                }
                out.push((core.into(), Some(k)));
                plain.push_str(&word[core.len()..]);
            }
            None => plain.push_str(word),
        }
    }
    if !plain.is_empty() {
        out.push((plain, None));
    }
    out
}

/// Draws text whose links, times and tags can be pressed; returns its height
/// and whether some of it was cut off.
#[allow(clippy::too_many_arguments)]
pub fn rich(
    ui: &Ui,
    cx: &mut Cx,
    pos: Pos2,
    body: &str,
    font: egui::FontId,
    width: f32,
    rows: usize,
    salt: impl std::hash::Hash + std::fmt::Debug,
) -> (f32, bool) {
    let mut job = egui::text::LayoutJob::default();
    let parts = pieces(body);
    for (s, kind) in &parts {
        job.append(
            s,
            0.0,
            egui::text::TextFormat {
                font_id: font.clone(),
                color: if kind.is_some() {
                    cx.pal.link
                } else {
                    cx.pal.text
                },
                line_height: Some(20.0),
                ..Default::default()
            },
        );
    }
    job.wrap = egui::text::TextWrapping {
        max_width: width,
        max_rows: rows,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    let laid = crate::bidi::lay(ui.painter(), job);
    let g = &laid.galley;
    let rect = Rect::from_min_size(pos, g.size());
    ui.painter().galley(pos, g.clone(), cx.pal.text);
    if parts.iter().any(|p| p.1.is_some()) {
        let over = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|p| rect.contains(*p) && ui.clip_rect().contains(*p));
        if let Some(p) = over {
            let at = laid.place(ui.painter(), p - pos);
            let mut n = 0;
            for (s, kind) in &parts {
                n += s.len();
                if at < n {
                    if let Some(kind) = kind {
                        let r =
                            ui.interact(rect, ui.scope_id().with(("rich", salt)), Sense::click());
                        let r = r.on_hover_cursor(CursorIcon::PointingHand);
                        if r.clicked() {
                            cx.acts.push(match kind {
                                Piece::Url(u) => link_act(u),
                                Piece::Time(t) => Act::Seek(*t),
                                Piece::Tag(t) => Act::Go(Route::Search(t.clone())),
                            });
                        }
                    }
                    break;
                }
            }
        }
    }
    (g.size().y, laid.cut)
}

/// Video links open here; everything else opens in the web browser.
pub fn link_act(url: &str) -> Act {
    match parse_link(url) {
        Some(Link::Video(id, start)) => Act::Play {
            video: Video {
                id,
                ..Default::default()
            },
            queue: Vec::new(),
            title: String::new(),
            start: (start > 0.0).then_some(start),
        },
        Some(Link::Playlist(id)) => Act::Go(Route::Playlist(id)),
        Some(Link::Channel(id)) => Act::Go(Route::Channel(id)),
        Some(Link::Named(u)) => Act::Resolve(u),
        None => Act::Browser(url.into()),
    }
}

/// Draws a switch; `over` is how much it is pointed at, 0 to 1.
pub fn paint_switch(ui: &Ui, rect: Rect, on: bool, id: Id, over: f32, pal: &Pal) {
    let t = motion::hover(ui, id.with("on"), on);
    let track = mix(mix(pal.fill_hover, pal.text, over * 0.08), pal.strong, t);
    ui.painter()
        .rect_filled(rect, round(rect.height() / 2.0), track);
    let rad = rect.height() / 2.0 - 3.0;
    let x = egui::lerp((rect.left() + rad + 3.0)..=(rect.right() - rad - 3.0), t);
    // The knob swells a little while pointed at.
    ui.painter().circle_filled(
        pos2(x, rect.center().y),
        rad + over,
        mix(pal.sub, pal.on_strong, t),
    );
}

/// An on/off switch in HomeTube's sleek YouTube style.
pub fn switch(ui: &Ui, rect: Rect, on: bool, id: Id, pal: &Pal) -> Response {
    let r = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    let over = motion::hover(ui, id, r.hovered());
    paint_switch(ui, rect, on, id, over, pal);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_that_pass_each_other_are_survived() {
        assert_eq!(between(5.0, 0.0, 10.0), 5.0);
        assert_eq!(between(-5.0, 0.0, 10.0), 0.0);
        assert_eq!(between(50.0, 0.0, 10.0), 10.0);
        // No room at all: in the middle, wherever it was meant to be.
        assert_eq!(between(5.0, 8.0, 6.0), 7.0);
        assert_eq!(between(f32::NAN, 0.0, 10.0), 0.0);
    }
    /// Draws a page moved up by `by` with `draw` and says which ids its things got.
    fn page(ctx: &egui::Context, by: f32, draw: &dyn Fn(&mut Ui) -> Vec<Id>) -> Vec<Id> {
        let mut ids = Vec::new();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let all = Rect::from_min_size(pos2(0.0, 96.3 - by), vec2(900.0, 9000.0));
            let mut page = ui.new_child(egui::UiBuilder::new().max_rect(all).id_salt("page"));
            ids = draw(&mut page);
        });
        out.textures_delta.clear();
        ids
    }

    #[test]
    fn a_gliding_page_keeps_its_things_the_same() {
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let pal = Pal::new(true);
        let draw = |ui: &mut Ui| {
            let mut ids = Vec::new();
            // The same video twice, each with buttons of the same name.
            for _ in 0..2 {
                let (r, _) = ui.allocate_exact_size(vec2(800.0, 154.375), Sense::hover());
                ids.push(hit_one_of(ui, r, ("row", "same video")).id);
                ids.push(icon_button(ui, r.center(), ICON_ADD, &pal, "Add").id);
                ids.push(pill(ui, r.min, None, "Rename", Tone::Soft, &pal).id);
            }
            ids
        };
        let before = page(&ctx, 0.0, &draw);
        let all: std::collections::HashSet<_> = before.iter().collect();
        assert_eq!(all.len(), 6, "each has an id of its own");
        // Small and large steps, as a page makes them while it glides.
        let mut by = 0.0;
        for step in [0.37, 1.013, 17.9, 63.21, 40.007, 8.3, 0.011] {
            by += step;
            assert_eq!(page(&ctx, by, &draw), before, "moved by {by}");
        }
    }
}
