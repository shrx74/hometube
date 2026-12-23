//! A channel.

use super::page_no;
use crate::api::*;
use crate::app::{cx, text_field, App, Entry};
use crate::store::Sub;
use crate::theme::*;
use crate::util::*;
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Key, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};
use egui_material_icons::icons::*;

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

impl App {
    pub(super) fn fill_channel(&self, e: &mut Entry, id: &str) {
        let (api, id) = (self.api.clone(), id.to_string());
        let q = e.text.trim().to_string();
        if !q.is_empty() && e.tab == 0 {
            e.feed = Some(Feed::new(move |c| api.channel_search(&id, &q, page_no(&c))));
            return;
        }
        let tab = TABS[e.tab].1;
        let sort = if tab == "playlists" {
            "last"
        } else {
            CHANNEL_SORTS[e.sort].1
        };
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
            let pal = app.pal;
            let full = ui.available_width();
            let width = full.min(1284.0);
            let left = ui.cursor().left();
            let x = left + (full - width) / 2.0;
            let ch = match &app.entry_mut().channel {
                Load::Ready(c) => c.clone(),
                Load::Failed(e) => {
                    let e = e.clone();
                    ui.add_space(60.0);
                    if notice(
                        ui,
                        &cx!(app),
                        ICON_ERROR.outlined(),
                        "This channel didn't load",
                        &e,
                        Some("Try again"),
                    ) {
                        app.acts.push(Act::Reload);
                    }
                    return;
                }
                _ => {
                    let (r, _) = ui.allocate_exact_size(vec2(full, 400.0), Sense::hover());
                    spinner(ui, r.center(), 24.0, pal.sub);
                    return;
                }
            };
            ui.add_space(16.0);
            if !ch.banner.is_empty() {
                let h = width / 6.2;
                let (r, _) = ui.allocate_exact_size(vec2(full, h + 16.0), Sense::hover());
                let b = Rect::from_min_size(pos2(x, r.top()), vec2(width, h));
                ui.painter().rect_filled(b, round(12.0), pal.skeleton);
                if let Some(t) = app.img.get(&ch.banner, 2120) {
                    picture(ui, b, &t, round(12.0));
                }
            }
            let (r, _) = ui.allocate_exact_size(vec2(full, 184.0), Sense::hover());
            let side = if width < 620.0 { 104.0 } else { 160.0 };
            let at = Rect::from_min_size(pos2(x, r.top() + 8.0), Vec2::splat(side));
            face(ui, &mut cx!(app), at, &ch.avatar, &ch.name);
            let tx = at.right() + 24.0;
            let tw = x + width - tx;
            let w = text(
                ui.painter(),
                pos2(tx, r.top() + 4.0),
                &ch.name,
                spec(bold(36.0), pal.text, tw - 30.0, 1, 48.0),
            )
            .x;
            if ch.verified {
                icon(
                    ui.painter(),
                    pos2(tx + w + 18.0, r.top() + 30.0),
                    ICON_CHECK_CIRCLE,
                    18.0,
                    pal.sub,
                );
            }
            let mut facts = vec![ch.handle.clone()];
            if ch.subs > 0 && !app.store.data.settings.hide_subs {
                facts.push(format!("{} subscribers", short(ch.subs)));
            }
            if ch.views > 0 && !app.store.data.settings.hide_views {
                facts.push(format!("{} views", short(ch.views)));
            }
            text(
                ui.painter(),
                pos2(tx, r.top() + 56.0),
                &join_dots(&facts),
                spec(regular(14.0), pal.sub, tw, 1, 20.0),
            );
            let line = ch.desc.split_whitespace().collect::<Vec<_>>().join(" ");
            let dh = text(
                ui.painter(),
                pos2(tx, r.top() + 84.0),
                &line,
                spec(regular(14.0), pal.sub, tw.min(640.0), 1, 20.0),
            )
            .y;
            let btn_y = r.top() + 84.0 + dh + if dh > 0.0 { 12.0 } else { 0.0 };
            let bx =
                tx + subscribe_button(
                    ui,
                    &mut cx!(app),
                    pos2(tx, btn_y),
                    Sub {
                        id: ch.id.clone(),
                        name: ch.name.clone(),
                        avatar: ch.avatar.clone(),
                    },
                ) + 8.0;
            // Assign subscribed channel to profiles.
            if app.store.is_sub(&ch.id) && !app.store.data.profiles.is_empty() {
                let pr = pill(
                    ui,
                    pos2(bx, btn_y),
                    Some(ICON_GROUP.outlined()),
                    "Groups",
                    Tone::Soft,
                    &pal,
                );
                let profs: Vec<(String, String, bool)> = app
                    .store
                    .data
                    .profiles
                    .iter()
                    .map(|p| {
                        (
                            p.id.clone(),
                            p.name.clone(),
                            app.store.sub_in_profile(&p.id, &ch.id),
                        )
                    })
                    .collect();
                let mut toggle_pid = None;
                dropdown(&pr, 220.0, &pal, |ui| {
                    for (pid, pname, on) in &profs {
                        if menu_item(
                            ui,
                            Some(if *on {
                                ICON_CHECK_BOX
                            } else {
                                ICON_CHECK_BOX_OUTLINE_BLANK
                            }),
                            pname,
                            &pal,
                        ) {
                            toggle_pid = Some(pid.clone());
                        }
                    }
                });
                if let Some(pid) = toggle_pid {
                    app.store.toggle_sub_in_profile(&pid, &ch.id);
                    app.feed.videos = Load::Idle;
                }
            }

            // Tabs.
            let (r, _) = ui.allocate_exact_size(vec2(full, 48.0), Sense::hover());
            let mut tx = x;
            let mut go = None;
            let on = app.entry_mut().tab;
            for (i, (label, what)) in TABS.iter().enumerate() {
                let has = ch.tabs.is_empty()
                    || what.is_empty()
                    || ch
                        .tabs
                        .iter()
                        .any(|t| t == what || (*what == "streams" && t == "live"));
                if !has && i != on || i == SHORTS_TAB && app.no_shorts() {
                    continue;
                }
                let g = galley(
                    ui.painter(),
                    label,
                    &spec(
                        medium(16.0),
                        if i == on { pal.text } else { pal.sub },
                        300.0,
                        1,
                        22.0,
                    ),
                );
                let t = Rect::from_min_size(pos2(tx, r.top()), vec2(g.size().x, 48.0));
                let resp = hit(ui, t, ("tab", i));
                if i == on {
                    let id = ui.scope_id().with(("tab-line", &ch.id));
                    let a = crate::motion::glide(ui.ctx(), id.with("from"), t.left() - x);
                    let b = crate::motion::glide(ui.ctx(), id.with("to"), t.right() - x);
                    ui.painter().rect_filled(
                        Rect::from_x_y_ranges(x + a..=x + b, t.bottom() - 2.0..=t.bottom()),
                        0,
                        pal.text,
                    );
                } else if resp.hovered() {
                    ui.painter().rect_filled(
                        Rect::from_min_max(pos2(t.left(), t.bottom() - 2.0), t.max),
                        0,
                        pal.sub,
                    );
                }
                ui.painter().galley(pos2(tx, r.top() + 13.0), g, pal.text);
                if resp.clicked() {
                    go = Some(i);
                }
                tx = t.right() + 24.0;
            }
            // Search inside the channel.
            let sw = 220.0f32.min(x + width - tx);
            if sw > 120.0 {
                let mut c = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            pos2(x + width - sw, r.top()),
                            vec2(sw, 44.0),
                        ))
                        .id_salt("in-channel"),
                );
                let f = text_field(
                    &mut c,
                    &mut app.entry_mut().text,
                    "Search this channel",
                    sw,
                    &pal,
                );
                if f.lost_focus() && c.input(|i| i.key_pressed(Key::Enter)) {
                    go = Some(0);
                }
            }
            ui.painter()
                .hline(x..=x + width, r.bottom(), Stroke::new(1.0, pal.line));
            ui.add_space(16.0);

            let mut resort = None;
            let tab = TABS[on].1;
            if matches!(tab, "videos" | "shorts" | "streams")
                && app.entry_mut().text.trim().is_empty()
            {
                let (r, _) = ui.allocate_exact_size(vec2(full, 48.0), Sense::hover());
                let labels: Vec<String> = CHANNEL_SORTS.iter().map(|s| s.0.to_string()).collect();
                resort = chips(
                    ui,
                    pos2(x, r.top()),
                    width,
                    &labels,
                    app.entry_mut().sort,
                    &pal,
                )
                .0;
            }
            ui.horizontal(|ui| {
                ui.add_space((full - width) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    if tab.is_empty() {
                        about_channel(ui, &mut cx!(app), &ch);
                        return;
                    }
                    let mut feed = app.entry_mut().feed.take();
                    if let Some(f) = &mut feed {
                        feed_grid(ui, &mut cx!(app), f, false, "Nothing here yet");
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
    let mut facts = Vec::new();
    if c.joined > 0 {
        facts.push((ICON_INFO.outlined(), format!("Joined {}", date(c.joined))));
    }
    if c.subs > 0 {
        facts.push((
            ICON_PERSON.outlined(),
            format!("{} subscribers", commas(c.subs)),
        ));
    }
    if c.views > 0 {
        facts.push((ICON_TRENDING_UP, format!("{} views", commas(c.views))));
    }
    for (ic, s) in facts {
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
