//! The bell: new videos from subscribed channels, and nothing else. A channel counts from the
//! moment it was subscribed to, so what it made before never shows up here.

use crate::api::{Fetch, Load, Video};
use crate::app::{cx, App};
use crate::motion;
use crate::store::{Data, Sub};
use crate::theme::*;
use crate::util::when;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, Rect, Sense, Stroke, Ui, Vec2};
use egui_material_icons::icons::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// After a long break, older uploads are no news any more.
const NEWS_FOR: i64 = 14 * 86_400;
const MOST: usize = 50;
/// The hour when news come that are wanted once a day.
const EVENING: i64 = 18;
/// Seconds between two looks at the channels.
const LOOK_EVERY: f64 = 1200.0;
const WIDE: f32 = 440.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alert {
    pub video: Video,
    /// The bell was opened since it came.
    pub seen: bool,
    /// Its video was opened.
    pub opened: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alerts {
    /// When each channel was subscribed to, or first known here.
    since: BTreeMap<String, i64>,
    /// Subscribed to, but without notifications.
    quiet: BTreeSet<String>,
    /// Videos that had their turn, with their upload time, so a cleared one stays away.
    told: BTreeMap<String, i64>,
    pub list: Vec<Alert>,
    /// Notifications as a whole are off.
    paused: bool,
}

impl Alerts {
    /// Keeps up with the subscriptions: new ones count from now on, others are forgotten.
    fn follow(&mut self, subs: &[Sub], now: i64) -> bool {
        let ids: BTreeSet<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        let before = (self.since.len(), self.quiet.len(), self.list.len());
        self.since.retain(|id, _| ids.contains(id.as_str()));
        self.quiet.retain(|id| ids.contains(id.as_str()));
        self.list
            .retain(|a| ids.contains(a.video.author_id.as_str()));
        let mut changed = before != (self.since.len(), self.quiet.len(), self.list.len());
        for id in ids {
            if !self.since.contains_key(id) {
                self.since.insert(id.into(), now);
                changed = true;
            }
        }
        changed
    }

    /// Looks through a channel's videos and answers with the new ones. `wanted` is false for
    /// kinds the person doesn't want to see; they don't come later either.
    fn take_in<'a>(
        &mut self,
        videos: impl Iterator<Item = (&'a Video, bool)>,
        now: i64,
    ) -> Vec<Video> {
        let mut new = Vec::new();
        for (v, wanted) in videos {
            let Some(since) = self.since.get(&v.author_id) else {
                continue;
            };
            if v.upcoming || v.published <= now - NEWS_FOR || self.told.contains_key(&v.id) {
                continue;
            }
            // Older ones are remembered too: some dates are only rough ("1 day ago") and move
            // along with the clock, which would make an old video look new later.
            self.told.insert(v.id.clone(), v.published);
            if v.published > *since && wanted && !self.quiet.contains(&v.author_id) {
                new.push(Video {
                    desc: String::new(),
                    ..v.clone()
                });
            }
        }
        if !new.is_empty() {
            let new = new.iter().cloned().map(|video| Alert {
                video,
                ..Default::default()
            });
            self.list.extend(new);
            self.list
                .sort_by_key(|a| std::cmp::Reverse(a.video.published));
            self.list.truncate(MOST);
        }
        // Too old to come again anyway.
        self.told.retain(|_, at| *at > now - NEWS_FOR - 86_400);
        new
    }

    /// How many came until then and weren't seen.
    pub fn unseen(&self, until: i64) -> usize {
        let new = |a: &&Alert| !a.seen && a.video.published <= until;
        self.list.iter().filter(new).count()
    }

    pub fn is_quiet(&self, channel: &str) -> bool {
        self.quiet.contains(channel)
    }

    /// A muted channel's videos leave the list too.
    pub fn set_quiet(&mut self, channel: &str, on: bool) {
        if on {
            self.quiet.insert(channel.into());
            self.list.retain(|a| a.video.author_id != channel);
        } else {
            self.quiet.remove(channel);
        }
    }

    fn see_all(&mut self) -> bool {
        let n = self.unseen(i64::MAX);
        self.list.iter_mut().for_each(|a| a.seen = true);
        n > 0
    }

    /// Its video is being watched. True if that was news.
    pub fn open(&mut self, video: &str) -> bool {
        let Some(a) = self
            .list
            .iter_mut()
            .find(|a| a.video.id == video && !a.opened)
        else {
            return false;
        };
        (a.seen, a.opened) = (true, true);
        true
    }
}

/// The last time it was evening. `now` is the time, and `local` the same on the clock on the wall.
fn last_evening(now: i64, local: i64) -> i64 {
    let since = (local - EVENING * 3600).rem_euclid(86_400);
    now - since
}

/// What the bell needs to remember while HomeTube is open.
#[derive(Default)]
pub struct Bell {
    /// When the channels are looked at again (app clock seconds).
    next_look: f64,
    /// Uploads after this moment are also told on the desktop: HomeTube was open by then.
    from: i64,
    /// What was gone through last, so the same list isn't read every frame.
    mark: (usize, usize, usize, bool, usize),
    /// Channels outside the chosen group; the Subscriptions page doesn't fetch those.
    others: Option<Fetch<Vec<Video>>>,
    /// The evening whose news were told last.
    evening: i64,
    /// The list of channels shows instead of the news.
    channels: bool,
    /// What was cleared last, for "Undo".
    cleared: Vec<Alert>,
}

enum Do {
    Clear,
    Undo,
    Remove(String),
    Quiet(String, bool),
    Channels(bool),
    Master(bool),
}

impl App {
    /// Looks for new uploads now and then, and tells about them.
    pub fn watch_channels(&mut self, ctx: &egui::Context) {
        let clock = crate::util::now();
        if !self.store.data.settings.notify_new {
            if !self.store.data.alerts.paused {
                self.store.data.alerts.paused = true;
                self.store.save_alerts();
            }
            return;
        }
        if self.bell.from == 0 {
            self.bell.from = clock;
        }
        if self.store.data.alerts.paused {
            // Turned on again: what came meanwhile isn't made up for.
            let a = &mut self.store.data.alerts;
            a.paused = false;
            a.since.values_mut().for_each(|t| *t = clock);
            self.store.save_alerts();
        }
        let now = self.clock();
        if now >= self.bell.next_look && self.up() && !self.store.data.subs.is_empty() {
            let first = self.bell.next_look == 0.0;
            self.bell.next_look = now + LOOK_EVERY;
            ctx.request_repaint_after(Duration::from_secs_f64(LOOK_EVERY + 1.0));
            if first {
                self.want_sub_feed(ctx);
            } else if !self.store.active_subs().is_empty()
                && !matches!(self.feed.videos, Load::Busy(_))
                && self.feed.refresh.is_none()
            {
                self.refresh_sub_feed(ctx);
            }
            self.look_at_other_channels(ctx);
        }
        let others = self.bell.others.as_ref().and_then(|j| j.take());
        if others.is_some() {
            self.bell.others = None;
        }
        let others = others.and_then(Result::ok).unwrap_or_default();
        self.tell_evening(ctx, clock);
        let feed: &[Video] = match &self.feed.videos {
            Load::Ready(l) => l,
            _ => &[],
        };
        let no_shorts = self.store.data.settings.no_shorts;
        let mark = (
            feed.as_ptr() as usize,
            feed.len(),
            self.store.data.subs.len(),
            no_shorts,
            self.store.data.alerts.since.len(),
        );
        if mark == self.bell.mark && others.is_empty() {
            return;
        }
        let blocked = self.store.blocked();
        let checked: Vec<(&Video, bool)> = feed
            .iter()
            .chain(&others)
            .map(|v| {
                let short = no_shorts && crate::api::is_short(v);
                (v, !short && !blocked.has(v))
            })
            .collect();
        let Data { alerts, subs, .. } = &mut self.store.data;
        let mut changed = alerts.follow(subs, clock);
        let told = alerts.told.clone();
        let new = alerts.take_in(checked.into_iter(), clock);
        changed |= told != alerts.told;
        self.bell.mark = (mark.0, mark.1, mark.2, mark.3, alerts.since.len());
        if changed {
            self.store.save_alerts();
        }
        if !self.store.data.settings.notify_daily {
            self.tell_desktop(ctx, new);
        }
    }

    /// Until when the bell counts new videos.
    fn news_until(&self, now: i64) -> i64 {
        if self.store.data.settings.notify_daily {
            last_evening(now, crate::util::local(now))
        } else {
            i64::MAX
        }
    }

    /// For those who want to hear of new videos once a day: all of the day together.
    fn tell_evening(&mut self, ctx: &egui::Context, now: i64) {
        let evening = self.news_until(now);
        if evening > now || evening <= self.bell.evening.max(self.bell.from) {
            return;
        }
        self.bell.evening = evening;
        let day = evening - 86_400..=evening;
        let list = self.store.data.alerts.list.iter();
        let new = list.filter(|a| !a.seen && day.contains(&a.video.published));
        self.tell_desktop(ctx, new.map(|a| a.video.clone()).collect());
    }

    /// With a group of channels chosen, the others still count for the bell.
    fn look_at_other_channels(&mut self, ctx: &egui::Context) {
        let st = &self.store.data.settings;
        if st.active_profile.is_empty() || !st.rss_feeds || self.bell.others.is_some() {
            return;
        }
        let shown = self.store.active_subs();
        let subs: Vec<Sub> = self
            .store
            .data
            .subs
            .iter()
            .filter(|s| {
                !shown.iter().any(|x| x.id == s.id) && !self.store.data.alerts.is_quiet(&s.id)
            })
            .cloned()
            .collect();
        if subs.is_empty() {
            return;
        }
        let ids: Vec<String> = subs.iter().map(|s| s.id.clone()).collect();
        let cached = self.store.load_feed_cache(&ids);
        let api = self.api.clone();
        self.bell.others = Some(Fetch::run_cancellable(ctx, move |cancel| {
            let none = Default::default();
            let (all, _) = crate::rss::fetch_all(&api, &subs, &none, &cached, &cancel);
            Ok(all.into_iter().filter_map(|c| c.videos).flatten().collect())
        }));
    }

    /// Only for uploads that came while HomeTube was open, and only when it's in the background.
    fn tell_desktop(&self, ctx: &egui::Context, mut new: Vec<Video>) {
        if !self.store.data.settings.notify_daily {
            new.retain(|v| v.published > self.bell.from);
        }
        if new.is_empty() || ctx.input(|i| i.raw.focused) || self.opts.screenshot.is_some() {
            return;
        }
        new.sort_by_key(|v| std::cmp::Reverse(v.published));
        let body: Vec<String> = new
            .iter()
            .take(3)
            .map(|v| format!("{}: {}", v.author, v.title))
            .collect();
        let summary = match new.len() {
            1 => "New video".to_string(),
            n => format!("{n} new videos"),
        };
        crate::updates::notify(&summary, &body.join("\n"));
    }

    /// Another profile or library: its news start over.
    pub fn forget_bell(&mut self) {
        self.bell = Bell::default();
    }

    pub fn bell(&mut self, ui: &mut Ui, at: egui::Pos2) {
        let pal = self.pal;
        let on = self.store.data.settings.notify_new;
        let ic = if on {
            ICON_NOTIFICATIONS
        } else {
            ICON_NOTIFICATIONS_OFF
        };
        let r = icon_button(ui, at, ic.outlined(), &pal, "Notifications");
        let unseen = if on {
            let until = self.news_until(crate::util::now());
            self.store.data.alerts.unseen(until)
        } else {
            0
        };
        if unseen > 0 {
            // YouTube's red count, at the bell's top right.
            let label = if unseen > 9 {
                "9+".to_string()
            } else {
                unseen.to_string()
            };
            let g = galley(
                ui.painter(),
                &label,
                &spec(medium(11.0), Color32::WHITE, 40.0, 1, 14.0),
            );
            let w = (g.size().x + 8.0).max(16.0);
            let badge = Rect::from_min_size(at + vec2(2.0, -16.0), vec2(w, 16.0));
            ui.painter().rect_filled(badge, round(8.0), pal.red);
            ui.painter()
                .galley(badge.center() - g.size() / 2.0, g, Color32::WHITE);
        }
        if r.clicked() {
            self.bell.channels = false;
            self.bell.cleared.clear();
        }
        let mut todo = Vec::new();
        let most = (ui.ctx().content_rect().height() - 190.0).clamp(160.0, 520.0);
        let channels = self.bell.channels;
        let undo = !self.bell.cleared.is_empty();
        let shown = egui::Popup::menu(&r)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .frame(menu_frame(&pal))
            .width(WIDE)
            .gap(4.0)
            .show(|ui| {
                let t = motion::appear(ui.ctx(), r.id.with("menu"), 0.14);
                ui.set_opacity(t);
                ui.set_width(WIDE);
                ui.spacing_mut().item_spacing.y = 0.0;
                let cx = &mut cx!(self);
                if channels {
                    channel_list(ui, cx, on, most, &mut todo);
                } else {
                    news(ui, cx, on, undo, most, &mut todo);
                }
            });
        // While it is open, everything in it counts as seen.
        if shown.is_some() && self.store.data.alerts.see_all() {
            self.store.save_alerts();
        }
        for what in todo {
            let a = &mut self.store.data.alerts;
            match what {
                Do::Clear => self.bell.cleared = std::mem::take(&mut a.list),
                Do::Undo => {
                    a.list.append(&mut self.bell.cleared);
                    a.list.sort_by_key(|a| std::cmp::Reverse(a.video.published));
                }
                Do::Remove(id) => {
                    self.bell.cleared = a.list.extract_if(.., |a| a.video.id == id).collect();
                }
                Do::Quiet(id, on) => a.set_quiet(&id, on),
                Do::Channels(on) => {
                    self.bell.channels = on;
                    continue;
                }
                Do::Master(on) => {
                    self.store.data.settings.notify_new = on;
                    self.store.touch();
                    continue;
                }
            }
            self.store.save_alerts();
        }
    }
}

fn head(ui: &mut Ui, title: &str, left: f32, pal: &Pal) -> Rect {
    let (h, _) = ui.allocate_exact_size(vec2(WIDE, 48.0), Sense::hover());
    text(
        ui.painter(),
        pos2(h.left() + left, h.top() + 9.0),
        title,
        spec(medium(16.0), pal.text, 200.0, 1, 22.0),
    );
    ui.painter()
        .hline(h.x_range(), h.bottom() - 0.5, Stroke::new(1.0, pal.line));
    h
}

/// In the middle of an empty panel: a picture, what is the matter, and what can be done.
fn blank(
    ui: &mut Ui,
    ic: egui_material_icons::MaterialIcon,
    title: &str,
    about: &str,
    button: Option<&str>,
    pal: &Pal,
) -> bool {
    let tall = if button.is_some() { 232.0 } else { 188.0 };
    let (r, _) = ui.allocate_exact_size(vec2(WIDE, tall), Sense::hover());
    let mid = r.center().x;
    icon(ui.painter(), pos2(mid, r.top() + 54.0), ic, 44.0, pal.sub);
    let line = |what: &str, font, ink, y: f32, rows| {
        // Each line in the middle, also when there are two.
        let mut job = egui::text::LayoutJob::simple(what.into(), font, ink, WIDE - 96.0);
        job.halign = egui::Align::Center;
        job.wrap.max_rows = rows;
        let g = ui.painter().layout_job(job);
        ui.painter().galley(pos2(mid, r.top() + y), g, ink);
    };
    line(title, medium(16.0), pal.text, 92.0, 1);
    line(about, regular(14.0), pal.sub, 120.0, 2);
    button.is_some_and(|label| {
        let w = pill_width(ui, false, label);
        pill(
            ui,
            pos2(mid - w / 2.0, r.top() + 176.0),
            None,
            label,
            Tone::Soft,
            pal,
        )
        .clicked()
    })
}

fn news(ui: &mut Ui, cx: &mut Cx, on: bool, undo: bool, most: f32, todo: &mut Vec<Do>) {
    let pal = cx.pal;
    let h = head(ui, "Notifications", 16.0, &pal);
    let gear = pos2(h.right() - 28.0, h.center().y);
    if icon_button(ui, gear, ICON_TUNE, &pal, "Choose channels").clicked() {
        todo.push(Do::Channels(true));
    }
    let list = cx.store.data.alerts.list.clone();
    if !on {
        let about = "Turn them on to hear about new videos from your channels.";
        if blank(
            ui,
            ICON_NOTIFICATIONS_OFF.outlined(),
            "Notifications are off",
            about,
            Some("Turn on"),
            &pal,
        ) {
            todo.push(Do::Master(true));
        }
        return;
    }
    if list.is_empty() {
        let about = if cx.store.data.subs.is_empty() {
            "Subscribe to a channel and its new videos show up here."
        } else {
            "New videos from your channels show up here once they are out."
        };
        let ic = ICON_NOTIFICATIONS.outlined();
        if blank(
            ui,
            ic,
            "You're all caught up",
            about,
            undo.then_some("Undo"),
            &pal,
        ) {
            todo.push(Do::Undo);
        }
        return;
    }
    let label = "Clear all";
    let w = pill_width(ui, false, label);
    let at = pos2(gear.x - 24.0 - w, h.top() + 6.0);
    if pill(ui, at, None, label, Tone::Plain, &pal).clicked() {
        todo.push(Do::Clear);
    }
    egui::ScrollArea::vertical()
        .id_salt("news")
        .max_height(most)
        .min_scrolled_height(most)
        .show(ui, |ui| {
            for a in &list {
                row(ui, cx, a, todo);
            }
        });
}

fn row(ui: &mut Ui, cx: &mut Cx, a: &Alert, todo: &mut Vec<Do>) {
    let (pal, v) = (cx.pal, &a.video);
    let (r, resp) = ui.allocate_exact_size(vec2(WIDE, 88.0), Sense::click());
    let resp = resp.link_to(&v.title);
    if !ui.is_rect_visible(r) {
        return;
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let over = ui.rect_contains_pointer(r) || crate::focus::inside(ui, r);
    let t = motion::hover(ui, resp.id, over);
    ui.painter()
        .rect_filled(r, 0, pal.fill_hover.gamma_multiply(t));
    if !a.opened {
        ui.painter()
            .circle_filled(pos2(r.left() + 10.0, r.top() + 32.0), 3.0, pal.link);
    }
    let f = Rect::from_center_size(pos2(r.left() + 40.0, r.top() + 32.0), Vec2::splat(40.0));
    let known = face_of(cx, v);
    face(ui, cx, f, &known, &v.author);
    let ink = if a.opened { pal.sub } else { pal.text };
    let wide = WIDE - 72.0 - 132.0;
    text(
        ui.painter(),
        r.min + vec2(72.0, 8.0),
        &v.author,
        spec(regular(12.0), pal.sub, wide, 1, 16.0),
    );
    text(
        ui.painter(),
        r.min + vec2(72.0, 25.0),
        &v.title,
        spec(regular(14.0), ink, wide, 2, 19.0),
    );
    text(
        ui.painter(),
        r.min + vec2(72.0, 66.0),
        &when(v),
        spec(regular(12.0), pal.sub, wide, 1, 16.0),
    );
    let pic = Rect::from_min_size(pos2(r.right() - 120.0, r.top() + 12.0), vec2(108.0, 61.0));
    thumb(ui, cx, pic, v, 6.0);
    // What can be done with it, where the time ends.
    if t > 0.01 {
        let mute = format!("No notifications from {}", v.author);
        for (i, (ic, tip)) in [
            (ICON_NOTIFICATIONS_OFF.outlined(), mute.as_str()),
            (ICON_CLOSE, "Remove"),
        ]
        .into_iter()
        .enumerate()
        {
            let c = pos2(pic.left() - 52.0 + 30.0 * i as f32, r.top() + 73.0);
            let b = hit(
                ui,
                Rect::from_center_size(c, vec2(28.0, 26.0)),
                ("news-do", &v.id, i),
            )
            .button(tip);
            let bt = motion::hover(ui, b.id, b.hovered());
            ui.painter()
                .circle_filled(c, 13.0, pal.fill_hover.gamma_multiply(bt));
            icon(
                ui.painter(),
                c,
                ic,
                17.0,
                mix(pal.sub, pal.text, bt).gamma_multiply(t),
            );
            if b.on_hover_text(tip).clicked() {
                todo.push(if i == 0 {
                    Do::Quiet(v.author_id.clone(), true)
                } else {
                    Do::Remove(v.id.clone())
                });
                return;
            }
        }
    }
    if resp.clicked() {
        ui.close();
    }
    link(&resp, &pal, cx.acts, &v.title, || play(v));
}

fn channel_list(ui: &mut Ui, cx: &mut Cx, on: bool, most: f32, todo: &mut Vec<Do>) {
    let pal = cx.pal;
    let h = head(ui, "Notify me about", 56.0, &pal);
    if icon_button(
        ui,
        pos2(h.left() + 28.0, h.center().y),
        ICON_ARROW_BACK,
        &pal,
        "Back",
    )
    .clicked()
    {
        todo.push(Do::Channels(false));
    }
    let line = |ui: &mut Ui, cx: &mut Cx, sub: Option<&Sub>, on: bool, live: bool| -> bool {
        let (r, resp) = ui.allocate_exact_size(vec2(WIDE, 52.0), Sense::click());
        let resp = resp.tick(on, sub.map_or("New videos", |s| &s.name));
        if !ui.is_rect_visible(r) {
            return false;
        }
        let t = motion::hover(ui, resp.id, resp.hovered() && live);
        ui.painter()
            .rect_filled(r, 0, pal.fill_hover.gamma_multiply(t));
        let mid = r.center().y;
        let (x, name) = match sub {
            Some(s) => {
                let f = Rect::from_center_size(pos2(r.left() + 34.0, mid), Vec2::splat(32.0));
                face(ui, cx, f, &face_key(&s.avatar, &s.id), &s.name);
                (62.0, s.name.as_str())
            }
            None => (16.0, "New videos"),
        };
        let ink = if live { pal.text } else { pal.sub };
        let font = if sub.is_none() {
            medium(14.0)
        } else {
            regular(14.0)
        };
        text(
            ui.painter(),
            pos2(r.left() + x, mid - 10.0),
            name,
            spec(font, ink, WIDE - x - 76.0, 1, 20.0),
        );
        let s = Rect::from_center_size(pos2(r.right() - 36.0, mid), vec2(40.0, 22.0));
        ui.scope(|ui| {
            if !live {
                ui.set_opacity(0.4);
            }
            paint_switch(ui, s, on, resp.id.with("switch"), t, &pal);
        });
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && live
    };
    if line(ui, cx, None, on, true) {
        todo.push(Do::Master(!on));
    }
    let subs = cx.store.data.subs.clone();
    if subs.is_empty() {
        blank(
            ui,
            ICON_SUBSCRIPTIONS.outlined(),
            "No channels yet",
            "Channels you subscribe to are listed here.",
            None,
            &pal,
        );
        return;
    }
    let (d, _) = ui.allocate_exact_size(vec2(WIDE, 1.0), Sense::hover());
    ui.painter()
        .hline(d.x_range(), d.center().y, Stroke::new(1.0, pal.line));
    egui::ScrollArea::vertical()
        .id_salt("news-channels")
        .max_height(most - 52.0)
        .min_scrolled_height(most - 52.0)
        .show(ui, |ui| {
            for s in &subs {
                let quiet = cx.store.data.alerts.is_quiet(&s.id);
                if line(ui, cx, Some(s), !quiet, on) {
                    todo.push(Do::Quiet(s.id.clone(), !quiet));
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    const NOW: i64 = 1000 * DAY;

    fn sub(id: &str) -> Sub {
        Sub {
            id: id.into(),
            name: id.into(),
            ..Default::default()
        }
    }

    fn video(id: &str, by: &str, at: i64) -> Video {
        Video {
            id: id.into(),
            author_id: by.into(),
            published: at,
            ..Default::default()
        }
    }

    fn look(a: &mut Alerts, videos: &[Video], now: i64) -> Vec<String> {
        a.take_in(videos.iter().map(|v| (v, true)), now)
            .into_iter()
            .map(|v| v.id)
            .collect()
    }

    #[test]
    fn only_what_came_after_subscribing_is_news() {
        let mut a = Alerts::default();
        assert!(a.follow(&[sub("a")], NOW));
        assert!(!a.follow(&[sub("a")], NOW + 50), "nothing changed");
        let mut feed = vec![
            video("old", "a", NOW - 10 * DAY),
            video("just before", "a", NOW - 1),
        ];
        assert!(look(&mut a, &feed, NOW).is_empty());
        feed.push(video("new", "a", NOW + 60));
        feed.push(video("stranger", "b", NOW + 60));
        assert_eq!(look(&mut a, &feed, NOW + 100), ["new"]);
        assert!(look(&mut a, &feed, NOW + 200).is_empty(), "told once");
        // Subscribed later: it counts from then.
        a.follow(&[sub("a"), sub("b")], NOW + 300);
        assert!(look(&mut a, &feed, NOW + 400).is_empty());
    }

    #[test]
    fn cleared_ones_stay_away_and_seen_ones_dont_count() {
        let mut a = Alerts::default();
        a.follow(&[sub("a")], NOW);
        let feed = [video("one", "a", NOW + 1), video("two", "a", NOW + 2)];
        look(&mut a, &feed, NOW + 5);
        assert_eq!(
            (a.unseen(i64::MAX), a.list[0].video.id.as_str()),
            (2, "two")
        );
        assert!(a.open("one") && !a.open("one"));
        assert_eq!(a.unseen(i64::MAX), 1);
        assert!(a.see_all() && !a.see_all());
        a.list.clear();
        assert!(look(&mut a, &feed, NOW + 9).is_empty());
        let text = serde_json::to_string(&a).unwrap();
        let mut a: Alerts = serde_json::from_str(&text).unwrap();
        assert!(
            look(&mut a, &feed, NOW + 13 * DAY).is_empty(),
            "also after a restart"
        );
    }

    #[test]
    fn quiet_channels_and_unwanted_kinds_say_nothing_even_later() {
        let mut a = Alerts::default();
        a.follow(&[sub("a"), sub("b")], NOW);
        look(&mut a, &[video("b1", "b", NOW + 1)], NOW + 2);
        a.set_quiet("b", true);
        assert!(a.list.is_empty());
        let feed = [video("b2", "b", NOW + 3), video("short", "a", NOW + 3)];
        assert!(a
            .take_in(feed.iter().map(|v| (v, false)), NOW + 4)
            .is_empty());
        a.set_quiet("b", false);
        assert!(look(&mut a, &feed, NOW + 5).is_empty(), "not made up for");
        assert_eq!(look(&mut a, &[video("b3", "b", NOW + 6)], NOW + 7), ["b3"]);
        a.set_quiet("b", true);
        a.follow(&[sub("a")], NOW + 8);
        a.follow(&[sub("a"), sub("b")], NOW + 9);
        assert!(!a.is_quiet("b"), "subscribed anew");
    }

    #[test]
    fn a_rough_date_that_moves_makes_no_old_video_new() {
        let mut a = Alerts::default();
        a.follow(&[sub("a")], NOW);
        assert!(look(&mut a, &[video("old", "a", NOW - 3600)], NOW + 60).is_empty());
        assert!(look(&mut a, &[video("old", "a", NOW + 80_000)], NOW + 2 * DAY).is_empty());
    }

    #[test]
    fn premieres_wait_and_long_breaks_dont_flood() {
        let mut a = Alerts::default();
        a.follow(&[sub("a")], NOW);
        let mut p = video("premiere", "a", NOW + 100);
        p.upcoming = true;
        assert!(look(&mut a, &[p.clone()], NOW + 50).is_empty());
        p.upcoming = false;
        assert_eq!(look(&mut a, &[p], NOW + 150), ["premiere"]);
        assert!(look(&mut a, &[video("stale", "a", NOW + 200)], NOW + 40 * DAY).is_empty());
        assert!(a.told.is_empty());
    }

    #[test]
    fn once_a_day_means_in_the_evening() {
        // Two hours ahead of the world's clock, as in Vienna in summer.
        let evening = |hour: i64| last_evening(NOW + hour * 3600, NOW + (hour + 2) * 3600);
        assert_eq!(evening(15), NOW - DAY + 16 * 3600, "at 17:00, yesterday's");
        assert_eq!(evening(16), NOW + 16 * 3600);
        assert_eq!(evening(20), NOW + 16 * 3600, "at 22:00, today's");
        let mut a = Alerts::default();
        a.follow(&[sub("A")], NOW - DAY);
        let new = [
            video("one", "A", NOW + 9 * 3600),
            video("two", "A", NOW + 17 * 3600),
        ];
        look(&mut a, &new, NOW + 20 * 3600);
        assert_eq!(a.unseen(evening(20)), 1, "the later one waits for tomorrow");
        assert_eq!(a.unseen(evening(41)), 2);
    }
}
