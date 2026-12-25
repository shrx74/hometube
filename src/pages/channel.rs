//! A channel.

use super::{failed, field_in};
use crate::api::*;
use crate::app::{cx, App, Entry};
use crate::store::{Settings, Sub};
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Key, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use egui_material_icons::icons::*;
use egui_material_icons::MaterialIcon;

/// How high the row of tabs is, and the one with the orders below it.
const ROW: f32 = 48.0;

/// Where Shorts sit in `TABS`.
pub const SHORTS_TAB: usize = 1;

const TABS: [(&str, &str); 5] = [
    ("Videos", "videos"),
    ("Shorts", "shorts"),
    ("Live", "streams"),
    ("Playlists", "playlists"),
    ("About", ""),
];

const CHANNEL_SORTS: [(&str, &str); 3] = [
    ("Latest", "newest"),
    ("Popular", "popular"),
    ("Oldest", "oldest"),
];

/// The order asked for: playlists only have one, by when something was added.
fn order(tab: &str, sort: usize) -> &'static str {
    if tab == "playlists" {
        "last"
    } else {
        CHANNEL_SORTS[sort].1
    }
}

/// Whether a tab shows, given what the server says the channel has. If it says nothing, all may
/// be there. The open one stays, except Shorts for people who don't want them.
fn tab_shows(i: usize, open: usize, has: &[String], st: &Settings) -> bool {
    let what = TABS[i].1;
    if i == SHORTS_TAB && st.no_shorts {
        return false;
    }
    let hidden = match what {
        "streams" => st.hide_live,
        "playlists" => st.hide_channel_lists,
        _ => false,
    };
    if hidden && i != open {
        return false;
    }
    let named = |t: &String| t == what || (what == "streams" && t == "live");
    i == open || has.is_empty() || what.is_empty() || has.iter().any(named)
}

/// Tabs whose videos can be put in another order. Searching the channel has its own.
fn sortable(tab: &str, find: &str) -> bool {
    matches!(tab, "videos" | "shorts" | "streams") && find.trim().is_empty()
}

/// What an empty tab says.
fn nothing_in(tab: &str, find: &str) -> Empty {
    match tab {
        "videos" if !find.is_empty() => ("No videos of this channel match", "Try other words."),
        "videos" => (
            "No videos yet",
            "Subscribe, and new ones show up under Subscriptions.",
        ),
        "shorts" => (
            "No Shorts yet",
            "The channel's longer videos are under Videos.",
        ),
        "streams" => (
            "No livestreams yet",
            "The channel's other videos are under Videos.",
        ),
        _ => (
            "No playlists",
            "All videos of the channel are under Videos.",
        ),
    }
}

/// The line under the name.
fn head_facts(c: &Channel, st: &Settings) -> String {
    let mut facts = vec![c.handle.clone()];
    if c.subs > 0 && !st.hide_subs {
        facts.push(as_many(c.subs, short(c.subs), "subscriber"));
    }
    if c.views > 0 && !st.hide_views {
        facts.push(viewed(c.views, short(c.views)));
    }
    join_dots(&facts)
}

fn about_facts(c: &Channel) -> Vec<(MaterialIcon, String)> {
    let mut facts = Vec::new();
    if c.joined > 0 {
        facts.push((ICON_INFO.outlined(), format!("Joined {}", date(c.joined))));
    }
    if c.subs > 0 {
        let line = as_many(c.subs, commas(c.subs), "subscriber");
        facts.push((ICON_PERSON.outlined(), line));
    }
    if c.views > 0 {
        facts.push((ICON_TRENDING_UP, viewed(c.views, commas(c.views))));
    }
    facts
}

/// The column the page is in: in the middle, and not too wide.
pub(super) struct Column {
    left: f32,
    width: f32,
    /// The room there is around it.
    full: f32,
}

impl Column {
    pub(super) fn new(ui: &Ui) -> Self {
        let full = ui.available_width();
        let width = full.min(1284.0);
        Self {
            left: ui.cursor().left() + (full - width) / 2.0,
            width,
            full,
        }
    }

    fn right(&self) -> f32 {
        self.left + self.width
    }
}

/// How big the channel's own picture is.
fn face_side(col: &Column) -> f32 {
    if col.width < 620.0 {
        104.0
    } else {
        160.0
    }
}

impl App {
    pub(super) fn fill_channel(&self, e: &mut Entry, id: &str) {
        let (api, id) = (self.api.clone(), id.to_string());
        let q = e.text.trim().to_string();
        if !q.is_empty() && e.tab == 0 {
            e.feed = Some(Feed::new(move |c| api.channel_search(&id, &q, c)));
            return;
        }
        let tab = TABS[e.tab].1;
        let sort = order(tab, e.sort);
        e.feed = (!tab.is_empty()).then(|| Feed::new(move |c| api.channel_tab(&id, tab, sort, c)));
    }

    pub(super) fn channel_page(&mut self, ui: &mut Ui, id: &str) {
        let ctx = ui.ctx().clone();
        let api = self.api.clone();
        let entry = self.entry_mut();
        if matches!(entry.channel, Load::Idle) {
            let id = id.to_string();
            entry.channel = Load::start(&ctx, move || api.channel(&id));
        }
        if entry.channel.poll() {
            if let Some(c) = entry.channel.ready().cloned() {
                // Keep the subscription's name and picture current.
                self.store.update_sub_meta(&c.id, &c.name, &c.avatar);
            }
        }
        self.scroll(ui, |app, ui| {
            let col = Column::new(ui);
            let (full, width) = (col.full, col.width);
            let ch = match &app.entry_mut().channel {
                Load::Ready(c) => c.clone(),
                Load::Failed(e) => {
                    let e = e.clone();
                    ui.add_space(60.0);
                    if failed(ui, &cx!(app), "This channel didn't load", &e) {
                        app.acts.push(Act::Reload);
                    }
                    return;
                }
                _ => return app.waiting_channel(ui, &col),
            };
            ui.add_space(16.0);
            app.channel_banner(ui, &col, &ch);
            app.channel_head(ui, &col, &ch);
            let tab = TABS[app.entry_mut().tab].1;
            let go = app.channel_tabs(ui, &col, &ch);
            ui.add_space(16.0);
            let resort = app.channel_sorts(ui, &col, tab);
            ui.horizontal(|ui| {
                ui.add_space((full - width) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    if tab.is_empty() {
                        about_channel(ui, &mut cx!(app), &ch);
                        return;
                    }
                    let find = app.entry_mut().text.trim().to_string();
                    let mut feed = app.entry_mut().feed.take();
                    if let Some(f) = &mut feed {
                        feed_grid(ui, &mut cx!(app), f, false, nothing_in(tab, &find));
                    }
                    app.entry_mut().feed = feed;
                });
            });
            if let Some(i) = go {
                app.entry_mut().tab = i;
            }
            if let Some(i) = resort {
                app.entry_mut().sort = i;
            }
            if go.is_some() || resort.is_some() {
                let mut e = std::mem::take(app.entry_mut());
                app.fill_channel(&mut e, &ch.id);
                *app.entry_mut() = e;
            }
        });
    }

    /// Grey shapes where the channel will be.
    pub(super) fn waiting_channel(&mut self, ui: &mut Ui, col: &Column) {
        let pal = self.pal;
        ui.add_space(16.0);
        let shape = |ui: &Ui, r: Rect, round_by: f32| {
            let tint = waiting_tint(ui, &pal, r.min);
            ui.painter().rect_filled(r, round(round_by), tint);
        };
        let h = col.width / 6.2;
        let (r, _) = ui.allocate_exact_size(vec2(col.full, h + 16.0), Sense::hover());
        let banner = Rect::from_min_size(pos2(col.left, r.top()), vec2(col.width, h));
        shape(ui, banner, 12.0);
        let (r, _) = ui.allocate_exact_size(vec2(col.full, 184.0), Sense::hover());
        let side = face_side(col);
        let at = Rect::from_min_size(pos2(col.left, r.top() + 8.0), Vec2::splat(side));
        shape(ui, at, side / 2.0);
        let x = at.right() + 24.0;
        for (y, w, h) in [(12.0, 0.4, 32.0), (58.0, 0.25, 16.0), (84.0, 0.5, 16.0)] {
            let size = vec2((col.right() - x) * w, h);
            let line = Rect::from_min_size(pos2(x, r.top() + y), size);
            shape(ui, line, 4.0);
        }
        // The tabs, and the orders below them.
        ui.add_space(ROW + 16.0 + ROW);
        ui.horizontal(|ui| {
            ui.add_space((col.full - col.width) / 2.0);
            ui.vertical(|ui| {
                ui.set_width(col.width);
                grid(ui, &mut cx!(self), &[], 12, false);
            });
        });
    }

    fn channel_banner(&mut self, ui: &mut Ui, col: &Column, ch: &Channel) {
        if ch.banner.is_empty() {
            return;
        }
        let h = col.width / 6.2;
        let (r, _) = ui.allocate_exact_size(vec2(col.full, h + 16.0), Sense::hover());
        let b = Rect::from_min_size(pos2(col.left, r.top()), vec2(col.width, h));
        ui.painter().rect_filled(b, round(12.0), self.pal.skeleton);
        if let Some(t) = self.img.get(&ch.banner, 2120) {
            picture(ui, b, &t, round(12.0));
        }
    }

    /// Picture, name, a line about it, and the buttons to follow it.
    fn channel_head(&mut self, ui: &mut Ui, col: &Column, ch: &Channel) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(col.full, 184.0), Sense::hover());
        let side = face_side(col);
        let at = Rect::from_min_size(pos2(col.left, r.top() + 8.0), Vec2::splat(side));
        face(ui, &mut cx!(self), at, &ch.avatar, &ch.name);
        let x = at.right() + 24.0;
        let w = col.right() - x;
        let name_w = text(
            ui.painter(),
            pos2(x, r.top() + 4.0),
            &ch.name,
            spec(bold(36.0), pal.text, w - 30.0, 1, 48.0),
        )
        .x;
        if ch.verified {
            let at = pos2(x + name_w + 18.0, r.top() + 30.0);
            icon(ui.painter(), at, ICON_CHECK_CIRCLE, 18.0, pal.sub);
        }
        text(
            ui.painter(),
            pos2(x, r.top() + 56.0),
            &head_facts(ch, &self.store.data.settings),
            spec(regular(14.0), pal.sub, w, 1, 20.0),
        );
        let line = ch.desc.split_whitespace().collect::<Vec<_>>().join(" ");
        let line_h = text(
            ui.painter(),
            pos2(x, r.top() + 84.0),
            &line,
            spec(regular(14.0), pal.sub, w.min(640.0), 1, 20.0),
        )
        .y;
        let gap = if line_h > 0.0 { 12.0 } else { 0.0 };
        let at = pos2(x, r.top() + 84.0 + line_h + gap);
        let sub = Sub {
            id: ch.id.clone(),
            name: ch.name.clone(),
            avatar: ch.avatar.clone(),
        };
        let used = subscribe_button(ui, &mut cx!(self), at, sub);
        if self.store.is_sub(&ch.id) && !self.store.data.profiles.is_empty() {
            self.channel_groups(ui, at + vec2(used + 8.0, 0.0), &ch.id);
        }
    }

    /// Puts a channel into groups, or takes it out.
    fn channel_groups(&mut self, ui: &Ui, at: Pos2, id: &str) {
        let pal = self.pal;
        let ic = ICON_GROUP.outlined();
        let button = pill(ui, at, Some(ic), "Groups", Tone::Soft, &pal);
        let mut pressed = None;
        dropdown(&button, 220.0, &pal, |ui| {
            for p in &self.store.data.profiles {
                let ic = if self.store.sub_in_profile(&p.id, id) {
                    ICON_CHECK_BOX
                } else {
                    ICON_CHECK_BOX_OUTLINE_BLANK
                };
                if menu_item(ui, Some(ic), &p.name, &pal) {
                    pressed = Some(p.id.clone());
                }
            }
        });
        if let Some(group) = pressed {
            self.store.toggle_sub_in_profile(&group, id);
            self.feed.videos = Load::Idle;
        }
    }

    /// The tabs, and the search inside the channel after them. Says which tab to go to.
    fn channel_tabs(&mut self, ui: &mut Ui, col: &Column, ch: &Channel) -> Option<usize> {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(col.full, ROW), Sense::hover());
        let mut x = col.left;
        let mut go = None;
        let on = self.entry_mut().tab;
        for (i, (label, _)) in TABS.iter().enumerate() {
            if !tab_shows(i, on, &ch.tabs, &self.store.data.settings) {
                continue;
            }
            let ink = if i == on { pal.text } else { pal.sub };
            let look = spec(medium(16.0), ink, 300.0, 1, 22.0);
            let g = galley(ui.painter(), label, &look);
            let t = Rect::from_min_size(pos2(x, r.top()), vec2(g.size().x, 48.0));
            let resp = hit(ui, t, ("tab", i)).named(egui::Role::Tab, Some(i == on), label);
            let under = t.bottom() - 2.0..=t.bottom();
            if i == on {
                let id = ui.scope_id().with(("tab-line", &ch.id));
                let glide = |end: &str, to: f32| {
                    col.left + crate::motion::glide(ui.ctx(), id.with(end), to - col.left)
                };
                let line = glide("from", t.left())..=glide("to", t.right());
                ui.painter()
                    .rect_filled(Rect::from_x_y_ranges(line, under), 0, pal.text);
            } else if resp.hovered() {
                let line = Rect::from_x_y_ranges(t.x_range(), under);
                ui.painter().rect_filled(line, 0, pal.sub);
            }
            ui.painter().galley(pos2(x, r.top() + 13.0), g, pal.text);
            if resp.clicked() {
                go = Some(i);
            }
            x = t.right() + 24.0;
        }
        let w = 220.0f32.min(col.right() - x);
        if w > 120.0 {
            let at = pos2(col.right() - w, r.top());
            let typed = &mut self.entry_mut().text;
            let f = field_in(ui, at, w, "in-channel", "Search this channel", typed, &pal);
            if f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                go = Some(0);
            }
        }
        let line = Stroke::new(1.0, pal.line);
        ui.painter().hline(col.left..=col.right(), r.bottom(), line);
        go
    }

    /// Chips to put the videos in another order. Says which one was pressed.
    fn channel_sorts(&mut self, ui: &mut Ui, col: &Column, tab: &str) -> Option<usize> {
        if !sortable(tab, &self.entry_mut().text) {
            return None;
        }
        let (r, _) = ui.allocate_exact_size(vec2(col.full, ROW), Sense::hover());
        let labels = CHANNEL_SORTS.map(|s| s.0.to_string());
        let at = pos2(col.left, r.top());
        let on = self.entry_mut().sort;
        chips(ui, at, col.width, &labels, on, &self.pal).0
    }
}

fn about_channel(ui: &mut Ui, cx: &mut Cx, c: &Channel) {
    let pal = cx.pal;
    let w = ui.available_width().min(820.0);
    let o = ui.cursor().min;
    let body = if c.desc.trim().is_empty() {
        "This channel has no description."
    } else {
        c.desc.trim()
    };
    let (h, _) = rich(
        ui,
        cx,
        o,
        body,
        regular(14.0),
        w,
        usize::MAX,
        "channel-about",
    );
    ui.allocate_exact_size(vec2(w, h + 24.0), Sense::hover());
    for (ic, s) in about_facts(c) {
        let (r, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
        icon(
            ui.painter(),
            pos2(r.left() + 12.0, r.center().y),
            ic,
            22.0,
            pal.text,
        );
        text(
            ui.painter(),
            pos2(r.left() + 40.0, r.center().y - 10.0),
            &s,
            spec(regular(14.0), pal.text, w, 1, 20.0),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEOS: usize = 0;
    const LIVE: usize = 2;
    const ABOUT: usize = 4;

    fn shown(open: usize, has: &[&str], no_shorts: bool) -> Vec<&'static str> {
        let st = Settings {
            no_shorts,
            ..Default::default()
        };
        shown_with(open, has, &st)
    }

    fn shown_with(open: usize, has: &[&str], st: &Settings) -> Vec<&'static str> {
        let has: Vec<String> = has.iter().map(|t| t.to_string()).collect();
        (0..TABS.len())
            .filter(|i| tab_shows(*i, open, &has, st))
            .map(|i| TABS[i].0)
            .collect()
    }

    #[test]
    fn only_tabs_the_channel_has_are_shown() {
        assert_eq!(shown(VIDEOS, &["videos"], false), ["Videos", "About"]);
        assert_eq!(
            shown(VIDEOS, &["videos", "live"], false),
            ["Videos", "Live", "About"]
        );
        assert_eq!(
            shown(VIDEOS, &["streams"], false),
            ["Videos", "Live", "About"]
        );
        assert_eq!(shown(ABOUT, &["playlists"], false), ["Playlists", "About"]);
        assert_eq!(
            shown(VIDEOS, &[], false).len(),
            TABS.len(),
            "the server doesn't say"
        );
        assert_eq!(
            shown(LIVE, &["videos"], false),
            ["Videos", "Live", "About"],
            "the open one stays"
        );
    }

    #[test]
    fn hidden_tabs_are_gone_unless_one_is_open() {
        let st = Settings {
            hide_live: true,
            hide_channel_lists: true,
            ..Default::default()
        };
        let has = ["videos", "live", "playlists"];
        assert_eq!(shown_with(VIDEOS, &has, &st), ["Videos", "About"]);
        assert_eq!(shown_with(LIVE, &has, &st), ["Videos", "Live", "About"]);
    }

    #[test]
    fn blocked_shorts_have_no_tab() {
        assert_eq!(TABS[SHORTS_TAB].0, "Shorts");
        assert!(!shown(VIDEOS, &[], true).contains(&"Shorts"));
        assert!(!shown(SHORTS_TAB, &["shorts"], true).contains(&"Shorts"));
        assert!(shown(VIDEOS, &["shorts"], false).contains(&"Shorts"));
    }

    #[test]
    fn a_search_in_the_channel_cant_be_sorted() {
        assert!(sortable("videos", "") && sortable("streams", "  "));
        assert!(!sortable("videos", "cats"));
        assert!(!sortable("playlists", "") && !sortable("", ""));
        assert_eq!(order("videos", 1), "popular");
        assert_eq!(order("playlists", 1), "last");
    }

    #[test]
    fn hidden_counts_stay_hidden() {
        let c = Channel {
            handle: "@films".into(),
            subs: 1000,
            views: 2000,
            ..Default::default()
        };
        let mut st = Settings::default();
        assert_eq!(head_facts(&c, &st), "@films • 1K subscribers • 2K views");
        st.hide_subs = true;
        assert_eq!(head_facts(&c, &st), "@films • 2K views");
        st.hide_views = true;
        assert_eq!(head_facts(&c, &st), "@films");
        assert_eq!(head_facts(&Channel::default(), &st), "");
    }

    #[test]
    fn about_says_only_what_is_known() {
        let mut c = Channel::default();
        assert!(about_facts(&c).is_empty());
        (c.joined, c.subs) = (86_400, 1_234_567);
        let lines: Vec<String> = about_facts(&c).into_iter().map(|f| f.1).collect();
        assert_eq!(lines, ["Joined Jan 2, 1970", "1,234,567 subscribers"]);
    }
}
