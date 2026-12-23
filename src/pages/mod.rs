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
use crate::app::{cx, text_field, App, Conn, Entry};
use crate::store::{Data, Sub};
use crate::theme::*;
use crate::widgets::*;
use channel::Column;
pub use channel::SHORTS_TAB;
use eframe::egui::{self, pos2, vec2, Pos2, Rect, Response, Sense, Ui, UiBuilder};
use egui_material_icons::icons::ICON_ERROR;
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

/// What shows in place of a page that has nothing yet because the server isn't there.
#[derive(Debug, PartialEq)]
enum Instead {
    /// The page itself.
    No,
    /// The page that sets up the server.
    Server,
    Wait,
}

/// Home says itself what is wrong, and what was loaded before stays readable.
fn instead(conn: &Conn, home: bool, nothing: bool) -> Instead {
    match conn {
        _ if home || !nothing => Instead::No,
        Conn::Up(_) => Instead::No,
        Conn::Down(_) => Instead::Server,
        Conn::Checking => Instead::Wait,
    }
}

/// Whether a video's title or channel has these words in it; `find` is in small letters already.
fn holds(v: &Video, find: &str) -> bool {
    find.is_empty()
        || v.title.to_lowercase().contains(find)
        || v.author.to_lowercase().contains(find)
}

/// Videos from a channel's own page come without its picture.
fn give_face(items: &mut [Item], avatar: &str) {
    for i in items {
        if let Item::Video(v) = i {
            if v.avatar.is_empty() {
                v.avatar = avatar.into();
            }
        }
    }
}

/// What several requests found together. One that failed matters only when nothing was found.
fn unless_empty<T>(found: Vec<T>, error: Option<String>) -> Result<Vec<T>, String> {
    match error {
        Some(e) if found.is_empty() => Err(e),
        _ => Ok(found),
    }
}

/// Says that something didn't load. True when "Try again" was pressed.
fn failed(ui: &mut Ui, cx: &Cx, title: &str, why: &str) -> bool {
    let ic = ICON_ERROR.outlined();
    notice(ui, cx, ic, title, why, Some("Try again"))
}

/// A text field at a place of its own on the page, for searching in what the page shows.
fn field_in(
    ui: &mut Ui,
    at: Pos2,
    width: f32,
    salt: &str,
    hint: &str,
    value: &mut String,
    pal: &Pal,
) -> Response {
    let mut c = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(at, vec2(width, 44.0)))
            .id_salt(salt),
    );
    text_field(&mut c, value, hint, width, pal)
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
            let feed = self.entry_mut().feed.as_ref();
            let nothing = feed.is_none_or(|f| f.items.is_empty());
            match instead(&self.server.conn, route == Route::Home, nothing) {
                Instead::No => {}
                Instead::Server => return self.server_page(ui),
                // The answer usually comes at once; don't flash a loading page before it.
                Instead::Wait if self.just_opened() => return ui.ctx().request_repaint(),
                Instead::Wait => return self.waiting_page(ui, &route),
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
            Route::Later => self.saved_list(ui, "Watch later".into(), "later"),
            Route::Liked => self.saved_list(ui, "Liked videos".into(), "liked"),
            Route::List(id) => {
                let list = self.store.data.lists.iter().find(|l| l.id == id);
                match list.map(|l| l.name.clone()) {
                    Some(name) => self.saved_list(ui, name, &id),
                    None => self.acts.push(Act::Go(Route::Playlists)),
                }
            }
            Route::Topic(i) => {
                let t = &TOPICS[i];
                self.scroll(ui, |app, ui| {
                    app.page_title(ui, t.icon, t.name);
                    let mut feed = app.entry_mut().feed.take();
                    if let Some(f) = &mut feed {
                        feed_grid(
                            ui,
                            &mut cx!(app),
                            f,
                            true,
                            (
                                "Nothing here right now",
                                "Look again later, or search for something.",
                            ),
                        );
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

    /// The page in grey, while it isn't known yet whether the server is there. It looks as it
    /// will while it loads, so that nothing moves when that begins.
    fn waiting_page(&mut self, ui: &mut Ui, route: &Route) {
        match route {
            Route::Channel(_) => self.scroll(ui, |app, ui| {
                let col = Column::new(ui);
                app.waiting_channel(ui, &col);
            }),
            Route::Playlist(_) => self.waiting_list(ui),
            Route::Search(_) => self.waiting_results(ui),
            Route::Topic(i) => {
                let t = &TOPICS[*i];
                self.scroll(ui, |app, ui| {
                    app.page_title(ui, t.icon, t.name);
                    grid(ui, &mut cx!(app), &[], 12, true);
                });
            }
            Route::Subscriptions => self.scroll(ui, |app, ui| {
                ui.add_space(16.0);
                grid(ui, &mut cx!(app), &[], 12, true);
            }),
            _ => spinner(ui, ui.max_rect().center(), 26.0, self.pal.sub),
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

    pub fn page_title(&mut self, ui: &mut Ui, ic: MaterialIcon, title: &str) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 100.0), Sense::hover());
        let c = pos2(r.left() + 28.0, r.center().y);
        ui.painter().circle_filled(c, 28.0, self.pal.fill);
        icon(ui.painter(), c, ic, 30.0, self.pal.text);
        let x = r.left() + 72.0;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn video(title: &str, author: &str) -> Video {
        Video {
            title: title.into(),
            author: author.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_missing_server_only_takes_the_place_of_empty_pages() {
        let down = Conn::Down("No answer".into());
        let up = Conn::Up("2.0".into());
        assert_eq!(instead(&down, false, true), Instead::Server);
        assert_eq!(instead(&Conn::Checking, false, true), Instead::Wait);
        assert_eq!(instead(&up, false, true), Instead::No);
        for conn in [&down, &Conn::Checking] {
            assert_eq!(instead(conn, false, false), Instead::No, "it has videos");
            assert_eq!(
                instead(conn, true, true),
                Instead::No,
                "Home says it itself"
            );
        }
    }

    #[test]
    fn pages_of_ones_own_things_work_without_a_server() {
        for r in [
            Route::History,
            Route::Later,
            Route::List("L1".into()),
            Route::Downloads,
            Route::Settings,
        ] {
            assert!(!needs_server(&r), "{r:?}");
        }
        for r in [
            Route::Subscriptions,
            Route::Search("cats".into()),
            Route::Topic(0),
        ] {
            assert!(needs_server(&r), "{r:?}");
        }
    }

    #[test]
    fn searching_looks_at_titles_and_channels() {
        let v = video("Cabin in the WOODS", "Élan Films");
        assert!(holds(&v, "") && holds(&v, "the woods") && holds(&v, "élan"));
        assert!(!holds(&v, "woods films"), "words from both at once");
    }

    #[test]
    fn a_failure_matters_only_when_nothing_was_found() {
        let e = || Some("No answer".to_string());
        assert_eq!(unless_empty(vec![1], e()), Ok(vec![1]));
        assert_eq!(unless_empty::<u8>(vec![], e()), Err("No answer".into()));
        assert_eq!(unless_empty::<u8>(vec![], None), Ok(vec![]));
    }

    #[test]
    fn a_picture_of_its_own_is_kept() {
        let mut own = video("a", "");
        own.avatar = "own.jpg".into();
        let mut items = [Item::Video(own), Item::Video(video("b", ""))];
        give_face(&mut items, "channel.jpg");
        let faces = items.map(|i| match i {
            Item::Video(v) => v.avatar,
            _ => String::new(),
        });
        assert_eq!(faces, ["own.jpg", "channel.jpg"]);
    }

    #[test]
    fn pages_are_asked_for_by_their_number() {
        assert_eq!(page_no(&Cursor::Page(7)), 7);
        assert_eq!(page_no(&Cursor::Token("next".into())), 1);
    }
}
