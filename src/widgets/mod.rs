//! The pieces every page is made of: buttons, chips, menus, thumbnails and video cards.

mod buttons;
mod cards;
mod long_list;
mod menus;
mod pictures;
mod rich;

use crate::api::{thumb_url, Api, Channel, Feed, Item, Playlist, Video};
use crate::dearrow::DeArrowCache;
use crate::images::Images;
use crate::motion;
use crate::store::{Store, Sub};
use crate::theme::*;
use crate::util::*;
pub use buttons::*;
pub use cards::*;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Id, Pos2, Rect, Response, Role,
    Sense, Shape, Stroke, Ui, Vec2,
};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;
pub use long_list::long_list;
pub use menus::*;
pub use pictures::*;
pub use rich::*;

#[cfg(test)]
mod tests;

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
    /// A folder inside the download folder.
    Folder(String),
    Stats,
}

/// Downloads that go to another folder.
#[derive(Clone, Debug, PartialEq)]
pub enum Moving {
    Files(Vec<std::path::PathBuf>),
    Folder(String),
}

/// What can be done with the folders in Downloads. They are named by their place in there.
#[derive(Clone, Debug)]
pub enum Tidy {
    /// Ask for the name of a new one in this one.
    New(String),
    Rename(String),
    Delete(String),
    /// Get what isn't there of a playlist.
    Missing(String),
    /// Ask where these should go.
    Move(Moving),
    Put(Moving, String),
}

/// What the person asked for; carried out after the frame is drawn.
#[derive(Clone, Debug)]
pub enum Act {
    /// Shrink to (or come back from) the small always-on-top player.
    PopOut,
    Go(Route),
    /// Open that page or video in a tab of its own; the name shows until it has loaded.
    InTab(Box<Act>, String),
    /// The same, but the new tab is shown.
    InNewTab(Box<Act>),
    /// A page or video in a window of its own, or a new window with the start page.
    InWindow(Option<Box<Act>>),
    /// This tab leaves for a window of its own.
    TabToWindow(u64),
    NewTab,
    /// Ask whether to open Home for a while, where it is hidden.
    LookAround,
    /// Choose a file with subscriptions.
    Import,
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
    /// Save the browser extension among the person's downloads.
    GetExtension,
    DeleteFile(std::path::PathBuf),
    Tidy(Tidy),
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
        if v.title.is_empty() {
            return "Title not known yet".into();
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
        shown_views(v, self.store.data.settings.hide_views)
    }
}

/// With view counts hidden, only files still say theirs.
fn shown_views(v: &Video, hidden: bool) -> String {
    if hidden && !v.id.starts_with(crate::downloads::FILE) {
        String::new()
    } else {
        views(v)
    }
}

pub fn round(r: f32) -> CornerRadius {
    CornerRadius::same(r.min(120.0) as u8)
}

/// How wide something of one line is.
pub(crate) fn text_width(ui: &Ui, words: &str, font: egui::FontId) -> f32 {
    let one_line = spec(font, Color32::WHITE, f32::INFINITY, 1, 20.0);
    galley(ui.painter(), words, &one_line).size().x
}

/// Where things of these widths go that stand side by side and wrap, each row 40 further down.
pub(crate) fn flow(start: Pos2, width: f32, gap: f32, widths: &[f32]) -> Vec<Pos2> {
    let mut at = start;
    let place = |w: &f32| {
        if at.x + w > start.x + width && at.x > start.x {
            at = pos2(start.x, at.y + 40.0);
        }
        let here = at;
        at.x += w + gap;
        here
    };
    widths.iter().map(place).collect()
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

/// What a screen reader says about something that can be pressed. Everything that can needs one of
/// these; a test in `app/robot.rs` looks for what goes without.
pub trait Named: Sized {
    fn named(self, role: Role, on: Option<bool>, name: &str) -> Self;

    fn button(self, name: &str) -> Self {
        self.named(Role::Button, None, name)
    }

    fn link_to(self, name: &str) -> Self {
        self.named(Role::Link, None, name)
    }

    /// Something that is on or off.
    fn tick(self, on: bool, name: &str) -> Self {
        self.named(Role::CheckBox, Some(on), name)
    }

    /// One of several of which one is chosen.
    fn choice(self, on: bool, name: &str) -> Self {
        self.named(Role::RadioButton, Some(on), name)
    }
}

impl Named for Response {
    fn named(self, role: Role, on: Option<bool>, name: &str) -> Self {
        self.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(role, self.enabled(), name);
            info.selected = on;
            info
        });
        self
    }
}

/// The same for a text field, whose own words are what is written in it.
pub fn name_field(field: &Response, name: &str) {
    field
        .ctx
        .accesskit_node_builder(field.id, |node| node.set_label(name));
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

/// All of them, by name. Pages get new names at each visit, so those of pages that were left are
/// thrown away now and then.
#[derive(Clone, Default)]
struct Twins {
    all: egui::IdMap<Vec<Twin>>,
    /// Look for old ones once there are this many.
    many: usize,
}

impl Twins {
    fn of(&mut self, name: Id, pass: u64) -> &mut Vec<Twin> {
        if self.all.len() > self.many {
            self.all
                .retain(|_, twins| twins.iter().any(|t| t.pass + 1 >= pass));
            self.many = 200 + 2 * self.all.len();
        }
        self.all.entry(name).or_default()
    }
}

/// Each window has its own, because egui counts how often each was drawn.
fn twins_of(ctx: &egui::Context) -> Id {
    Id::unique(("twins", ctx.viewport_id()))
}

#[cfg(test)]
pub fn rows_in_mind(ctx: &egui::Context) -> usize {
    let id = twins_of(ctx);
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Twins>(id).all.len())
}

/// Like `hit`, for things that can be on a page more than once. They are told apart by their place
/// on the page. The place on screen changes while the page glides: a click begun on one thing
/// would end on another, and be lost.
fn hit_one_of(ui: &Ui, rect: Rect, salt: impl std::hash::Hash + std::fmt::Debug) -> Response {
    let name = ui.scope_id().with(&salt);
    let at = rect.min - ui.max_rect().min.to_vec2();
    let pass = ui.ctx().cumulative_pass_nr();
    let id = twins_of(ui.ctx());
    let nth = ui.ctx().data_mut(|d| {
        let twins: &mut Twins = d.get_temp_mut_or_default(id);
        let all = twins.of(name, pass);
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

pub fn sub_of(v: &Video) -> Sub {
    Sub {
        id: v.author_id.clone(),
        name: v.author.clone(),
        avatar: v.avatar.clone(),
    }
}
