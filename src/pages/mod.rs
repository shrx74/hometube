//! Every page except the watch page: home, search, channels, your library, settings, server.

mod channel;
mod feed;
mod history;
mod home;
mod list;
mod playlists;
mod search;
mod server;
mod you;

use crate::api::*;
use crate::app::{cx, App, Conn, Entry};
use crate::store::{Data, Sub};
use crate::theme::*;
use crate::widgets::*;
pub use channel::SHORTS_TAB;
use eframe::egui::{self, pos2, vec2, Sense, Ui};
use egui_material_icons::MaterialIcon;
use feed::shorts_page;
pub use home::TOPICS;
use home::{home_page, HOME_CHIPS};
pub use search::Filters;
use std::collections::HashSet;

type Job = Box<dyn FnOnce() -> Result<Vec<Item>, String> + Send>;

fn page_no(c: &Cursor) -> u32 {
    match c {
        Cursor::Page(n) => *n,
        Cursor::Token(_) => 1,
    }
}

fn needs_server(r: &Route) -> bool {
    matches!(
        r,
        Route::Home
            | Route::Shorts
            | Route::Subscriptions
            | Route::Search(_)
            | Route::Channel(_)
            | Route::Playlist(_)
            | Route::Topic(_)
    )
}

impl App {
    /// Prepares what a page will load; nothing is fetched until it is shown.
    pub fn fill(&mut self, e: &mut Entry) {
        let api = self.api.clone();
        let Some(route) = e.route.clone() else { return };
        match route {
            Route::Home => {
                let (_, q, extra) = HOME_CHIPS[e.tab];
                e.feed = Some(if e.tab == 0 {
                    let all = &self.store.data.history;
                    let follow = if self.store.data.settings.home_history {
                        40
                    } else {
                        0
                    };
                    let seen: HashSet<String> = all
                        .iter()
                        .filter_map(|h| self.downloads.library.yt_id_for(&h.video.id))
                        .collect();
                    let data = Data {
                        history: all.iter().take(follow).cloned().collect(),
                        subs: self.store.data.subs.clone(),
                        blocked_channels: self.store.data.blocked_channels.clone(),
                        blocked_keywords: self.store.data.blocked_keywords.clone(),
                        ..Default::default()
                    };
                    Feed::new_cancellable(move |c, cancel| {
                        home_page(&api, &data, &seen, page_no(&c), &cancel)
                    })
                } else {
                    Feed::new(move |c| api.search(q, &format!("&type=video{extra}"), page_no(&c)))
                });
            }
            Route::Topic(i) => {
                let t = &TOPICS[i];
                e.feed = Some(Feed::new(move |c| {
                    api.search(t.query, &format!("&type=video{}", t.extra), page_no(&c))
                }));
            }
            Route::Search(q) => {
                let extra = e.filters.extra();
                e.feed = Some(Feed::new(move |c| api.search(&q, &extra, page_no(&c))));
            }
            Route::Shorts => {
                let subs: Vec<Sub> = self.store.data.subs.clone();
                e.feed = Some(Feed::new(move |c| shorts_page(&api, &subs, page_no(&c))));
            }
            Route::Channel(id) => self.fill_channel(e, &id),
            _ => {}
        }
    }

    pub fn page(&mut self, ui: &mut Ui) {
        let route = self.route();
        if let Some(f) = &mut self.entry_mut().feed {
            f.poll();
        }
        if needs_server(&route) {
            let nothing = self
                .entry_mut()
                .feed
                .as_ref()
                .is_none_or(|f| f.items.is_empty());
            match &self.server.conn {
                Conn::Checking | Conn::Down(_) if nothing && route == Route::Home => {
                    return self.home(ui)
                }
                Conn::Down(_) if nothing => return self.server_page(ui),
                // The answer usually comes at once; don't flash a loading page before it.
                Conn::Checking if nothing && self.just_opened() => {
                    ui.ctx().request_repaint();
                    return;
                }
                Conn::Checking if nothing => {
                    if route == Route::Home {
                        self.scroll(ui, |app, ui| {
                            ui.add_space(56.0);
                            grid(ui, &mut cx!(app), &[], 12, true);
                        });
                    } else {
                        spinner(ui, ui.max_rect().center(), 24.0, self.pal.sub);
                    }
                    return;
                }
                _ => {}
            }
        }
        match route {
            Route::Home => self.home(ui),
            Route::Shorts => self.shorts_page(ui),
            Route::Subscriptions => self.subscriptions(ui),
            Route::Search(q) => self.search_page(ui, &q),
            Route::Watch(_) => self.watch_page(ui),
            Route::Channel(id) => self.channel_page(ui, &id),
            Route::Playlist(id) => self.remote_playlist(ui, &id),
            Route::History => self.history(ui),
            Route::You => self.you(ui),
            Route::Playlists => self.playlists(ui),
            Route::Later => {
                let l = self.store.data.later.clone();
                self.saved_list(ui, "Watch later", "later", l)
            }
            Route::Liked => {
                let l = self.store.data.liked.clone();
                self.saved_list(ui, "Liked videos", "liked", l)
            }
            Route::List(id) => {
                let l = self.store.data.lists.iter().find(|l| l.id == id).cloned();
                match l {
                    Some(l) => self.saved_list(ui, &l.name, &l.id, l.videos.clone()),
                    None => self.acts.push(Act::Go(Route::Playlists)),
                }
            }
            Route::Topic(i) => {
                let t = &TOPICS[i];
                self.scroll(ui, |app, ui| {
                    app.page_title(ui, Some(t.icon), t.name);
                    let mut feed = app.entry_mut().feed.take();
                    if let Some(f) = &mut feed {
                        feed_grid(ui, &mut cx!(app), f, true, "Nothing here right now");
                    }
                    app.entry_mut().feed = feed;
                });
            }
            Route::Settings => self.settings_view(ui),
            Route::Server => self.server_page(ui),
            Route::Downloads => self.downloads_page(ui),
            Route::Stats => self.stats_page(ui),
        }
    }

    /// A page that scrolls, with YouTube's 24-pixel side margins.
    pub fn scroll(&mut self, ui: &mut Ui, content: impl FnOnce(&mut Self, &mut Ui)) {
        let view = ui.max_rect();
        let mut area = egui::ScrollArea::vertical()
            .id_salt("page-scroll")
            .auto_shrink(false);
        if self.opts.scroll > 0.0 {
            area = area.vertical_scroll_offset(self.opts.scroll);
        }
        area.show(ui, |ui| {
            self.nudge_page(ui, view.height());
            crate::focus::follow(ui);
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(24, 0))
                .show(ui, |ui| {
                    ui.set_width(view.width() - 48.0);
                    content(self, ui);
                    ui.add_space(40.0);
                });
        });
    }

    pub fn page_title(&mut self, ui: &mut Ui, ic: Option<MaterialIcon>, title: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 100.0), Sense::hover());
        let mut x = r.left();
        if let Some(ic) = ic {
            let c = pos2(x + 28.0, r.center().y);
            ui.painter().circle_filled(c, 28.0, self.pal.fill);
            icon(ui.painter(), c, ic, 30.0, self.pal.text);
            x += 72.0;
        }
        text(
            ui.painter(),
            pos2(x, r.center().y - 24.0),
            title,
            spec(
                bold(36.0),
                self.pal.text,
                (r.right() - x).max(100.0),
                1,
                48.0,
            ),
        );
    }
}
