//! Tests only: the whole app without a window, driven the way a person with a keyboard, a mouse
//! or a screen reader would. The server it talks to is an invented one inside the test.

use super::{App, Dialog, Options};
use crate::widgets::{Act, Route};
use eframe::egui::accesskit::{Action, Node, NodeId, Role, Toggled};
use eframe::egui::{self, pos2, vec2, Event, Key, Modifiers, Pos2, Rect, Vec2};
use eframe::App as _;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the invented server is like.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood {
    Fine,
    /// Answers, but has nothing to give.
    Empty,
    Failing,
    /// Never answers a question about videos.
    Silent,
    /// Was started a moment ago: the part that gets videos says no the first few times.
    Starting,
}

pub fn video(n: usize) -> Value {
    json!({
        "type": "video", "title": format!("Invented video {n}"), "videoId": format!("demo{n:07}"),
        "author": format!("Channel {}", n % 3), "authorId": format!("UC{:022}", n % 3),
        "authorVerified": n.is_multiple_of(2), "description": "Made up", "viewCount": 1200 + n,
        "published": 1_700_000_000u64 + n as u64, "lengthSeconds": 60 + n, "liveNow": n == 7,
    })
}

fn answer(path: &str) -> Value {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let parts: Vec<&str> = path.trim_matches('/').split('/').skip(2).collect();
    let videos = || (0..12).map(video).collect::<Vec<_>>();
    match parts.as_slice() {
        ["search", "suggestions"] => json!({"suggestions": ["cabin", "cabin music"]}),
        ["search"] if query.contains("page=1") || !query.contains("page=") => {
            let mut all = videos();
            all.insert(
                0,
                json!({"type": "channel", "author": "Channel 1", "subCount": 1000,
                "authorId": format!("UC{:022}", 1), "description": "Quiet places"}),
            );
            all.insert(
                3,
                json!({"type": "playlist", "title": "Weekend builds", "author": "Channel 1",
                "playlistId": "PLdemo", "videoCount": 12, "videos": [video(3), video(4)]}),
            );
            all.into()
        }
        ["search"] => json!([]),
        ["videos", id] => {
            let n = id.trim_start_matches("demo").parse().unwrap_or(0);
            let mut v = video(n);
            v["likeCount"] = json!(1);
            v["subCountText"] = json!("1.2M");
            v["description"] =
                json!("See https://example.org\n0:00 Opening\n0:12 The middle\n0:30 The end");
            v["liveNow"] = json!(false);
            v["captions"] =
                json!([{"label": "English", "language_code": "en", "url": "/api/v1/captions/x"}]);
            v["recommendedVideos"] = (n + 1..n + 8).map(video).collect();
            v
        }
        ["comments", _] => {
            let one = |i: usize| {
                json!({"author": format!("@viewer{i}"), "authorId": format!("UC{:022}", 9),
                "content": "The part at 0:30 is lovely", "publishedText": "2 days ago",
                "likeCount": i, "commentId": i.to_string(),
                "replies": {"replyCount": 3, "continuation": "r1"}})
            };
            // The replies come in two parts.
            if query.contains("continuation=r") {
                let more = query.contains("=r1").then_some("r2");
                let part = if more.is_some() { 5 } else { 6 };
                return json!({"comments": [one(part)], "continuation": more});
            }
            let more = (!query.contains("continuation")).then_some("c2");
            json!({"commentCount": 30, "comments": (0..4).map(one).collect::<Vec<_>>(), "continuation": more})
        }
        ["playlists", _] => {
            json!({"title": "Weekend builds", "author": "Channel 1", "videoCount": 12, "videos": videos()})
        }
        ["channels", _, "playlists"] => {
            json!({"playlists": [{"type": "playlist", "title": "Weekend builds",
            "author": "Channel 1", "playlistId": "PLdemo", "videoCount": 12, "videos": [video(3)]}]})
        }
        ["channels", _, _] => json!({"videos": videos()}),
        ["channels", id] => json!({"author": "Channel 1", "authorId": id, "subCount": 1000,
            "description": "Quiet places.\nNew video every week.", "tabs": ["videos", "playlists"], "latestVideos": videos()}),
        _ => json!([]),
    }
}

/// Starts a server and says where it is.
fn serve(mood: Mood) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    // The second part of the replies to a comment fails the first time.
    let refused = Arc::new(AtomicBool::new(false));
    let asked = Arc::new(AtomicU32::new(0));
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let (refused, asked) = (refused.clone(), asked.clone());
            std::thread::spawn(move || {
                let mut c = c;
                let lines = BufReader::new(c.try_clone().unwrap()).lines();
                let lines = lines.map_while(Result::ok).take_while(|l| !l.is_empty());
                let lines: Vec<String> = lines.collect();
                let Some(path) = lines.first().and_then(|l| l.split(' ').nth(1)) else {
                    return;
                };
                let (mut status, mut body) = (200, answer(path));
                if path.contains("/stats") {
                    body = json!({"software": {"name": "invidious", "version": "invented"}});
                } else if !path.starts_with("/api/v1/")
                    || mood == Mood::Failing
                    || (path.contains("continuation=r2") && !refused.swap(true, Ordering::Relaxed))
                {
                    (status, body) = (500, json!({"error": "Something broke on the server"}));
                } else if mood == Mood::Empty && !path.contains("/videos/") {
                    body = json!([]);
                } else if mood == Mood::Starting
                    && path.contains("/videos/")
                    && asked.fetch_add(1, Ordering::Relaxed) < 3
                {
                    let said = "Companion is starting. Please wait until a valid potoken is found. If this process takes too long, please consult: https://docs.invidious.io/youtube-errors-explained/#po-token-initialization-taking-too-much-time-to-complete";
                    (status, body) = (500, json!({"error": said}));
                } else if mood == Mood::Silent {
                    std::thread::sleep(Duration::from_secs(60));
                }
                let body = body.to_string();
                let _ = write!(
                    c,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    at
}

/// One thing a screen reader finds on the page.
#[derive(Clone, Debug)]
pub struct Thing {
    pub id: NodeId,
    pub role: Role,
    pub name: String,
    pub on: Option<bool>,
    /// It can be pressed, also with the keyboard.
    pub press: bool,
    pub rect: Rect,
}

pub struct Robot {
    pub ctx: egui::Context,
    pub app: App,
    pub size: Vec2,
    /// What the last frame said to a screen reader.
    pub things: Vec<Thing>,
    pub focus: Option<NodeId>,
    /// Every line of letters in the last frame, and where it was drawn.
    pub words: Vec<(String, Rect)>,
    /// The window it looks at and works in.
    pub window: u64,
    /// Whether that one is told to close, as its X does.
    pub close: bool,
    dir: PathBuf,
    time: f64,
}

impl Drop for Robot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Robot {
    pub fn new(mood: Mood) -> Self {
        Self::with(mood, |_| {})
    }

    /// Starts the app on a new, empty library that `fill` puts something into.
    pub fn with(mood: Mood, fill: impl FnOnce(&mut App)) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hometube-robot-{}-{n}", std::process::id()));
        std::fs::create_dir_all(dir.join("downloads")).unwrap();
        let opts = Options {
            screenshot: Some(dir.join("never.png")),
            frames: u64::MAX,
            writes: true,
            silent: true,
            server: Some(serve(mood)),
            data_dir: Some(dir.clone()),
            download_dir: Some(dir.join("downloads")),
            open: Some("history".into()),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        crate::focus::install(&ctx);
        ctx.enable_accesskit();
        // Otherwise egui draws further windows inside the first.
        ctx.set_embed_viewports(false);
        let mut app = App::new(&ctx, None, opts, None, None);
        app.store.data.settings.no_shorts = true;
        app.store.data.settings.sponsor_block = false;
        app.store.data.settings.strict_server_only = true;
        fill(&mut app);
        let mut robot = Self {
            ctx,
            app,
            size: vec2(1440.0, 900.0),
            things: Vec::new(),
            focus: None,
            words: Vec::new(),
            window: crate::windows::FIRST,
            close: false,
            dir,
            time: 1.0,
        };
        robot.until("the server is found", |r| r.app.up());
        robot
    }

    /// Draws one frame after these events.
    pub fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            focused: true,
            ..Default::default()
        };
        let mut window = eframe::Frame::_new_kittest();
        let app = &mut self.app;
        app.logic(&self.ctx, &mut window);
        let first = self.window == crate::windows::FIRST;
        let mut mine = input.clone();
        mine.focused = first;
        if first {
            mine.events = events.clone();
        }
        let mut out = self.ctx.run_ui(mine, |ui| app.ui(ui, &mut window));
        if !first {
            out.textures_delta.clear();
            let id = crate::windows::viewport(self.window);
            let mut its = egui::RawInput {
                viewport_id: id,
                events,
                ..input
            };
            let mut info = egui::ViewportInfo::default();
            if std::mem::take(&mut self.close) {
                info.events.push(egui::ViewportEvent::Close);
            }
            its.viewports.insert(id, info);
            let number = self.window;
            out = self.ctx.run_ui(its, |ui| app.draw_window(ui, number));
        }
        out.textures_delta.clear();
        self.words.clear();
        for s in &out.shapes {
            read(&s.shape, s.clip_rect, &mut self.words);
        }
        if let Some(tree) = out.platform_output.accesskit_update {
            self.focus = Some(tree.focus);
            self.things = tree.nodes.iter().map(|(id, n)| thing(*id, n)).collect();
        }
    }

    pub fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.frame(vec![]);
        }
    }

    /// Draws until something has happened.
    pub fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let began = Instant::now();
        loop {
            self.frame(vec![]);
            if done(self) {
                break;
            }
            assert!(
                began.elapsed() < Duration::from_secs(20),
                "waited in vain until {what}: {:?}",
                self.words
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.frames(4);
    }

    pub fn go(&mut self, to: Route) {
        self.app.acts.push(Act::Go(to));
        self.frames(6);
    }

    pub fn ask(&mut self, dialog: Dialog) {
        self.app.ask.dialog = Some(dialog);
        self.frames(6);
    }

    pub fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            let held = if pressed { modifiers } else { Modifiers::NONE };
            let press = Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: held,
            };
            self.frame(vec![Event::ModifiersChanged(held), press]);
        }
        self.frames(2);
    }

    pub fn write(&mut self, words: &str) {
        self.frame(vec![Event::Text(words.into())]);
        self.frames(2);
    }

    pub fn click(&mut self, at: Pos2) {
        self.frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.frame(vec![Event::PointerMoved(pos2(1.0, 1.0))]);
        self.frames(6);
    }

    /// What goes by this name, if there is anything.
    pub fn find(&self, name: &str) -> Option<&Thing> {
        self.things.iter().find(|t| t.name == name && t.press)
    }

    /// Presses what goes by this name.
    pub fn press(&mut self, name: &str) {
        let Some(t) = self.find(name) else {
            let all: Vec<&str> = self.things.iter().map(|t| t.name.as_str()).collect();
            panic!("there is no {name:?} in {all:?}");
        };
        self.click(t.rect.center());
    }

    /// Whether these words are to be seen.
    pub fn says(&self, words: &str) -> bool {
        self.words.iter().any(|(w, _)| w.contains(words))
    }

    pub fn focused(&self) -> Option<&Thing> {
        self.things.iter().find(|t| Some(t.id) == self.focus)
    }
}

fn thing(id: NodeId, n: &Node) -> Thing {
    let r = n.bounds().unwrap_or_default();
    Thing {
        id,
        role: n.role(),
        name: n.label().unwrap_or_default().to_string(),
        on: n.toggled().map(|t| t == Toggled::True),
        press: n.supports_action(Action::Click) && n.supports_action(Action::Focus),
        rect: Rect::from_min_max(
            pos2(r.x0 as f32, r.y0 as f32),
            pos2(r.x1 as f32, r.y1 as f32),
        ),
    }
}

fn read(s: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
    match s {
        egui::Shape::Vec(all) => all.iter().for_each(|s| read(s, clip, out)),
        egui::Shape::Text(t) => {
            let at = t.galley.rect.translate(t.pos.to_vec2());
            if clip.intersects(at) && !t.galley.is_empty() && t.opacity_factor > 0.05 {
                // Only the part that shows.
                let cut = if t.galley.elided { "…" } else { "" };
                let words = format!("{}{cut}", t.galley.job.text);
                out.push((words, at.intersect(clip)));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(app: &mut App) {
        let v = |n: usize| crate::api::Video {
            id: format!("demo{n:07}"),
            title: format!("Invented video {n}"),
            author: format!("Channel {}", n % 3),
            author_id: format!("UC{:022}", n % 3),
            length: 60,
            ..Default::default()
        };
        for n in 0..3 {
            app.store.toggle_sub(crate::store::Sub {
                id: format!("UC{n:022}"),
                name: format!("Channel {n}"),
                avatar: String::new(),
            });
            app.store.toggle_later(&v(n));
            app.store.toggle_liked(&v(n + 3));
        }
        app.store.new_list("Rainy days", Some(&v(1)));
        app.store.add_note(&v(0), 12.0, "The joint");
        app.store.create_profile("Tech", 0);
    }

    #[test]
    fn an_import_waits_for_the_window_that_is_open() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.acts.push(Act::Note(crate::api::Video {
            id: "demo0000009".into(),
            title: "Invented video 9".into(),
            length: 60,
            ..Default::default()
        }));
        r.frames(4);
        r.write("a long thought");
        r.app.import_job = Some(crate::api::Fetch::run(&r.ctx, || {
            Ok(super::super::ImportOutcome::Brought(Default::default()))
        }));
        std::thread::sleep(Duration::from_millis(300));
        r.frames(5);
        assert_eq!(r.app.ask.text, "a long thought");
        r.app.ask.dialog = None;
        r.until("import", |r| {
            matches!(r.app.ask.dialog, Some(Dialog::Brought(_)))
        });
    }

    /// Two playlists of Google's, whose videos have no titles, and what becomes of them.
    #[test]
    fn things_from_elsewhere_are_added_and_get_their_titles() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.acts.push(Act::Import);
        r.frames(4);
        assert!(r.find("Choose files").is_some() && r.find("Choose a folder").is_some());
        r.press("Close");
        let mut all = crate::bring::Brought::default();
        let row = |n: u32| format!("demo{n:07},2024-05-01T10:00:00+00:00\n");
        assert!(all.read("Trips-videos.csv", &(row(3) + &row(4))));
        let (had, lists) = (r.app.store.data.history.len(), r.app.store.data.lists.len());
        r.app.import_job = Some(crate::api::Fetch::run(&r.ctx, move || {
            Ok(super::super::ImportOutcome::Brought(Box::new(all)))
        }));
        r.until("it asks", |r| r.find("1 playlist").is_some());
        assert!(r.find("0 channels").is_none(), "only what is there");
        r.press("Add");
        let data = &r.app.store.data;
        assert_eq!((data.lists.len(), data.history.len()), (lists + 1, had));
        let id = data.lists[0].id.clone();
        r.go(Route::List(id));
        r.until("the title is there", |r| r.says("Invented video 3"));
        assert!(
            !r.app.store.data.lists[0].videos[0].title.is_empty(),
            "and it stays"
        );
    }

    /// Making folders and moving things into them: from the menu, by dragging and several at once.
    #[test]
    fn the_browser_extension_is_saved_and_says_where() {
        let mut r = Robot::new(Mood::Fine);
        r.app.acts.push(Act::OpenSettingsTab(0));
        r.frames(6);
        r.press("Browser extension: Download extension");
        r.frames(4);
        assert!(r.says("Extension downloaded"));
        let file = r.app.download_root().join(crate::extension::FILE);
        assert!(std::fs::read(&file).unwrap().starts_with(b"PK"));
        r.press("Done");
        assert!(r.app.ask.dialog.is_none());
        // Where it can't be saved, nothing claims that it was.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        r.press("Browser extension: Download extension");
        r.frames(4);
        assert!(r.app.ask.dialog.is_none());
        assert!(r.says("couldn't be saved"));
    }

    #[test]
    fn downloads_go_into_folders() {
        let mut r = Robot::with(Mood::Fine, library);
        let root = r.app.download_root();
        for f in [
            "Trips/01 - Start/Start.mp4",
            "Trips/02 - End/End.mp4",
            "Loose.mp4",
            "Other.mp4",
        ] {
            std::fs::create_dir_all(root.join(f).parent().unwrap()).unwrap();
            std::fs::write(root.join(f), f).unwrap();
        }
        // Part by part, as Windows has another sign between them.
        let id = |f: &str| {
            let at: std::path::PathBuf =
                root.iter().chain(f.split('/').map(AsRef::as_ref)).collect();
            format!("{}{}", crate::downloads::FILE, at.display())
        };
        let loose = crate::api::Video {
            id: id("Loose.mp4"),
            length: 1000,
            ..Default::default()
        };
        r.app.store.saw(&loose, 400.0);
        r.app.downloads.library.look(&root, 0);
        r.go(Route::Downloads);
        r.until("the folder is there", |r| r.find("Trips").is_some());
        assert!(r.find("Loose").is_some() && r.find("Start").is_none());
        assert!(nameless(&r).is_empty(), "{:?}", nameless(&r));

        r.press("New folder");
        r.write("Mine");
        r.press("Create");
        r.until("it is made", |r| {
            r.find("Mine").is_some() && r.app.ask.dialog.is_none()
        });
        r.press("More for Loose");
        r.press("Move to folder");
        assert!(nameless(&r).is_empty(), "{:?}", nameless(&r));
        let line = r
            .things
            .iter()
            .find(|t| t.name == "Mine" && t.role == Role::MenuItem);
        let at = line.expect("a line for the folder").rect.center();
        r.click(at);
        r.until("it is gone from here", |r| r.find("Loose").is_none());
        let new = crate::api::Video {
            id: id("Mine/Loose.mp4"),
            ..loose.clone()
        };
        assert_eq!(
            r.app.store.resume_at(&new),
            400.0,
            "it goes on where it was left"
        );
        // The old address, from a tab or a playlist, still opens it.
        let mut old = loose;
        assert!(r.app.find_moved(&mut old) && old.id == new.id);

        // One folder dragged onto the other.
        let place = |r: &Robot, name: &str| r.find(name).unwrap().rect.center();
        let (from, to) = (place(&r, "Trips"), place(&r, "Mine"));
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        r.frame(vec![Event::PointerMoved(from)]);
        r.frame(vec![button(from, true)]);
        for part in [0.2, 0.6, 1.0] {
            r.frame(vec![Event::PointerMoved(from.lerp(to, part))]);
        }
        r.frame(vec![button(to, false)]);
        r.until("it went in", |r| r.find("Trips").is_none());
        assert!(root.join("Mine/Trips/02 - End/End.mp4").is_file());

        r.go(Route::Folder("Mine".into()));
        r.until("the folder shows what is in it", |r| {
            r.find("Trips").is_some()
        });
        r.press("Rename");
        r.press("Folder name");
        r.write("!");
        r.press("Save");
        r.until(
            "the page goes along",
            |r| matches!(&r.app.tabs.now.route, Some(Route::Folder(f)) if f != "Mine"),
        );
        let Some(Route::Folder(name)) = r.app.tabs.now.route.clone() else {
            unreachable!()
        };
        r.go(Route::Folder(format!("{name}/Trips")));
        r.until("in order", |r| {
            r.find("Play all").is_some() && r.find("Start").is_some()
        });
        let (a, b) = (place(&r, "Start"), place(&r, "End"));
        assert!(a.x < b.x || a.y < b.y, "in its own order");
        assert!(nameless(&r).is_empty(), "{:?}", nameless(&r));

        // Several at once, back to the top.
        r.press("Select");
        for name in ["Start", "End"] {
            let tick = r
                .things
                .iter()
                .find(|t| t.name == name && t.role == Role::CheckBox);
            let at = tick.expect(name).rect.center();
            r.click(at);
        }
        r.press("Move 2 videos");
        let all: Vec<_> = r
            .things
            .iter()
            .filter(|t| t.name == "Downloads" && t.role == Role::MenuItem)
            .collect();
        let at = all.last().expect("a line for the top").rect.center();
        r.click(at);
        r.go(Route::Downloads);
        r.until("they are here", |r| {
            r.find("Start").is_some() && r.find("End").is_some()
        });
        assert_eq!(r.app.downloads.library.items().len(), 4);
    }

    #[test]
    fn a_download_can_go_into_a_new_folder() {
        let mut r = Robot::with(Mood::Fine, library);
        let v = r.app.store.data.later[0].clone();
        r.app
            .acts
            .push(Act::Download(vec![v.clone()], String::new()));
        r.frames(6);
        r.press("Change the folder");
        r.press("New folder");
        r.write("Mine");
        r.press("Create");
        let sheet = |r: &Robot| r.app.saving.sheet.as_ref().map(|s| s.goes_to().to_string());
        assert_eq!(sheet(&r).as_deref(), Some("Mine"));
        assert!(nameless(&r).is_empty(), "{:?}", nameless(&r));
        assert!(r.app.download_root().join("Mine").is_dir());
        // Remembered, but not once the folder is gone.
        r.app.saving.sheet = None;
        r.app.store.data.settings.dl.into = "Mine".into();
        r.app
            .acts
            .push(Act::Download(vec![v.clone()], String::new()));
        r.frames(6);
        assert_eq!(sheet(&r).as_deref(), Some("Mine"));
        r.app.saving.sheet = None;
        std::fs::remove_dir_all(r.app.download_root().join("Mine")).unwrap();
        r.app.acts.push(Act::Download(vec![v], String::new()));
        r.frames(6);
        assert_eq!(sheet(&r).as_deref(), Some(""));
    }

    #[test]
    fn one_press_moves_a_video_one_place() {
        let mut r = Robot::with(Mood::Fine, |app| {
            let id = app.store.new_list("Long", None);
            for n in 0..40 {
                let v = crate::api::Video {
                    id: format!("demo{n:07}"),
                    title: format!("Invented video {n}"),
                    ..Default::default()
                };
                app.store.toggle_in_list(&id, &v);
            }
        });
        let id = r.app.store.data.lists[0].id.clone();
        r.go(Route::List(id));
        let place = |r: &Robot| {
            let all = &r.app.store.data.lists[0].videos;
            all.iter().position(|v| v.title == "Invented video 0")
        };
        let from = place(&r).unwrap() as i32;
        for _ in 0..200 {
            if r.focused()
                .is_some_and(|t| t.name == "Move Invented video 0")
            {
                break;
            }
            r.key(Key::Tab, Modifiers::NONE);
        }
        let (there, back) = if from == 0 {
            ([1, 2, 1], [Key::ArrowDown, Key::ArrowDown, Key::ArrowUp])
        } else {
            ([-1, -2, -1], [Key::ArrowUp, Key::ArrowUp, Key::ArrowDown])
        };
        for (key, to) in back.into_iter().zip(there) {
            r.key(key, Modifiers::NONE);
            r.frames(5);
            assert_eq!(place(&r), Some((from + to) as usize));
            assert_eq!(r.focused().unwrap().name, "Move Invented video 0");
        }
    }

    /// Each profile has a server of its own. One must never get the searches of the other.
    #[test]
    fn each_profile_talks_to_its_own_server() {
        let mut r = Robot::new(Mood::Fine);
        let ctx = r.ctx.clone();
        // As when no server is named on the command line.
        let first = r.app.opts.server.take().unwrap();
        r.app.use_server(&first);
        let mine = r.app.store.active_account_id.clone();
        let theirs = r.app.store.create_account("Second", 1, "");
        r.app.switch_account(&ctx, &theirs);
        let second = serve(Mood::Fine);
        r.app.use_server(&second);
        r.until("the second server is found", |r| r.app.up());
        for (who, server) in [(&mine, &first), (&theirs, &second)] {
            r.app.switch_account(&ctx, who);
            assert_eq!(&r.app.api.base(), server);
            assert_eq!(&r.app.server.address, server);
            r.until("it is looked at again", |r| r.app.up());
        }
    }

    #[test]
    fn a_channel_address_opens_in_the_tab_that_asked() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Later);
        let job = crate::api::Fetch::run(&r.ctx, || {
            std::thread::sleep(Duration::from_millis(300));
            Ok(format!("UC{:022}", 1))
        });
        r.app.search.resolving = Some((r.app.tabs.all[0].id, job));
        r.app.acts.push(Act::NewTab);
        r.frames(3);
        r.go(Route::History);
        r.until("resolved", |r| r.app.search.resolving.is_none());
        r.frames(3);
        assert_eq!(r.app.route(), Route::History);
        r.app.acts.push(Act::ShowTab(r.app.tabs.all[0].id));
        r.frames(3);
        assert_eq!(r.app.route(), Route::Channel(format!("UC{:022}", 1)));
    }

    #[test]
    fn videos_and_links_open_where_the_person_wants_them() {
        let mut r = Robot::with(Mood::Fine, library);
        let ctx = r.ctx.clone();
        let video = r.app.store.data.later[0].clone();
        let play = || crate::widgets::play(&video);
        let watch = Route::Watch(video.id.clone());
        let link = "hometube://www.youtube.com/watch?v=dQw4w9WgXcQ";
        let linked = Route::Watch("dQw4w9WgXcQ".into());
        let tabs = |r: &Robot| r.app.tabs.all.len();

        // As usual: a video here, a link beside it.
        r.go(Route::Later);
        r.app.acts.push(play());
        r.frames(4);
        assert_eq!((tabs(&r), r.app.route()), (1, watch.clone()));
        r.app.open_from_outside(&ctx, Some(link));
        r.frames(4);
        assert_eq!((tabs(&r), r.app.route()), (2, linked.clone()));

        // The other way round.
        r.app.store.data.settings.videos_in = "tab".into();
        r.app.store.data.settings.links_in = "here".into();
        r.app.open_from_outside(&ctx, Some(link));
        r.frames(4);
        assert_eq!((tabs(&r), r.app.route()), (2, linked.clone()));
        r.go(Route::Later);
        // Not the first one: its name is also on the tab where it plays.
        let other = r.app.store.data.later[1].clone();
        r.press(&other.title);
        r.frames(4);
        let watch_other = Route::Watch(other.id.clone());
        assert_eq!((tabs(&r), r.app.route()), (3, watch_other.clone()));

        // Without tabs everything happens here, and what was open can be had again.
        r.app.store.data.settings.links_in = "tab".into();
        assert!(r.find("New tab").is_some());
        r.app.store.data.settings.tabs = false;
        r.frames(4);
        assert_eq!((tabs(&r), r.app.route()), (1, watch_other));
        assert!(r.find("New tab").is_none());
        r.go(Route::Later);
        for act in [play(), Act::InTab(Box::new(play()), String::new())] {
            r.go(Route::Later);
            r.app.acts.push(act);
            r.frames(4);
            assert_eq!((tabs(&r), r.app.route()), (1, watch.clone()));
        }
        r.app.open_from_outside(&ctx, Some(link));
        r.app.open_from_outside(&ctx, None);
        r.key(egui::Key::T, egui::Modifiers::COMMAND);
        r.frames(4);
        assert_eq!((tabs(&r), r.app.route()), (1, linked));
        r.app.store.data.settings.tabs = true;
        r.key(
            egui::Key::T,
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        );
        r.frames(4);
        assert_eq!(tabs(&r), 2);
    }

    /// The page a window shows, and how many tabs it has.
    fn shows(r: &mut Robot, window: u64) -> Option<(Route, usize)> {
        r.app
            .in_window(window, |app| (app.route(), app.tabs.all.len()))
    }

    #[test]
    fn a_window_has_its_own_pages_and_the_library_is_shared() {
        let mut r = Robot::with(Mood::Fine, library);
        let video = r.app.store.data.later[0].clone();
        let watch = Route::Watch(video.id.clone());
        r.go(Route::Later);
        r.app
            .acts
            .push(Act::InWindow(Some(Box::new(crate::widgets::play(&video)))));
        r.frames(4);
        assert_eq!(shows(&mut r, 0), Some((Route::Later, 1)));
        assert_eq!(shows(&mut r, 1), Some((watch.clone(), 1)));
        assert_eq!(r.app.playing_in, 1);

        // It can be used like the first one.
        r.window = 1;
        r.until("the video is there", |r| r.find("Download").is_some());
        assert!(nameless(&r).is_empty(), "{:?}", nameless(&r));
        r.press("New tab");
        r.frames(4);
        assert_eq!(shows(&mut r, 1), Some((Route::Home, 2)));
        r.key(egui::Key::W, egui::Modifiers::COMMAND);
        r.frames(4);
        assert_eq!(shows(&mut r, 1), Some((watch, 1)));
        assert_eq!(shows(&mut r, 0), Some((Route::Later, 1)));

        // What is removed in one is gone in the other.
        r.app
            .in_window(1, |app| app.acts.push(Act::Go(Route::Later)));
        r.frames(6);
        let had = r.app.store.data.later.len();
        let name = format!("More for {}", video.title);
        r.press(&name);
        r.press("Remove from Watch later");
        r.frames(4);
        assert_eq!(r.app.store.data.later.len(), had - 1);
        r.window = 0;
        r.frames(4);
        assert!(!r.says(&video.title));

        // Next time there is one window with everything.
        r.app.keep_tabs(None, true);
        let kept = r.app.store.data.tabs.clone();
        assert_eq!(kept.matches("page").count(), 2, "{kept}");

        // The X closes only that window.
        r.window = 1;
        r.close = true;
        r.frame(vec![]);
        r.window = 0;
        r.frames(4);
        assert_eq!(shows(&mut r, 1), None);
        assert_eq!(shows(&mut r, 0), Some((Route::Later, 1)));
        assert_eq!((r.app.window, r.app.playing_in), (0, 0));
    }

    #[test]
    fn a_tab_moves_to_a_window_and_a_window_goes_with_its_profile() {
        let mut r = Robot::with(Mood::Fine, library);
        let ctx = r.ctx.clone();
        r.go(Route::Later);
        r.app.acts.push(Act::NewTab);
        r.frames(3);
        r.go(Route::History);
        let id = r.app.tabs.all[1].id;
        r.app.acts.push(Act::TabToWindow(id));
        r.frames(4);
        assert_eq!(shows(&mut r, 0), Some((Route::Later, 1)));
        assert_eq!(shows(&mut r, 1), Some((Route::History, 1)));

        // Links and videos can have one as well.
        r.app.store.data.settings.links_in = "window".into();
        let link = "hometube://www.youtube.com/watch?v=dQw4w9WgXcQ";
        r.app.open_from_outside(&ctx, Some(link));
        r.frames(4);
        let linked = Route::Watch("dQw4w9WgXcQ".into());
        // Behind it is the start page.
        assert_eq!(shows(&mut r, 2), Some((linked, 1)));
        for _ in 0..20 {
            r.app.acts.push(Act::InWindow(None));
        }
        r.frames(4);
        assert_eq!(r.app.others.len(), 7, "not without end");

        // Chosen in a further window: nothing of this profile stays open.
        let theirs = r.app.store.create_account("Second", 1, "");
        r.app
            .in_window(2, |app| app.acts.push(Act::SwitchAccount(theirs.clone())));
        r.window = 2;
        r.frames(1);
        r.window = 0;
        r.frames(4);
        assert_eq!(r.app.store.active_account_id, theirs);
        assert_eq!((r.app.window, r.app.others.len()), (0, 0));
        assert_eq!(r.app.tabs.all.len(), 1);
    }

    #[test]
    fn a_web_page_cannot_make_the_app_do_more_than_show_a_page() {
        let mut r = Robot::with(Mood::Fine, library);
        let ctx = r.ctx.clone();
        r.go(Route::History);
        for link in [
            "hometube://settings",
            "hometube://server",
            "hometube:///etc/passwd",
        ] {
            r.app.open_from_outside(&ctx, Some(link));
            r.frames(4);
            assert!(
                !matches!(r.app.route(), Route::Settings | Route::Server),
                "{link}"
            );
            assert!(r.app.ask.dialog.is_none(), "{link}");
        }
        let words = "hometube://www.youtube.com/results?search_query=settings";
        r.app.open_from_outside(&ctx, Some(words));
        r.frames(4);
        assert_eq!(r.app.route(), Route::Search("settings".into()));
    }

    /// Every visit makes the page anew. What was kept in mind for the one before must go, or the
    /// memory in use grows for as long as the app is open.
    #[test]
    fn pages_that_were_left_are_forgotten() {
        let mut r = Robot::with(Mood::Fine, |app| {
            library(app);
            for n in 10..60 {
                app.store.toggle_later(&crate::api::Video {
                    id: format!("demo{n:07}"),
                    title: format!("Invented video {n}"),
                    ..Default::default()
                });
            }
        });
        let mut kept = Vec::new();
        for visit in 0..60 {
            r.go(Route::Later);
            r.go(Route::Playlists);
            if visit % 20 == 19 {
                kept.push(r.ctx.data(|d| d.len()));
            }
        }
        // egui itself remembers how far each page was scrolled.
        assert!(kept[2] < kept[1] + 20 * 10, "{kept:?}");
        let rows = crate::widgets::rows_in_mind(&r.ctx);
        assert!(rows < 800, "{rows}");
    }

    /// Everything that can be pressed but doesn't say what it is.
    fn nameless(r: &Robot) -> Vec<String> {
        let unnamed = |t: &&Thing| t.press && (t.name.trim().is_empty() || t.role == Role::Unknown);
        let say = |t: &Thing| format!("{:?} {:?} {:?} at {:?}", t.id, t.role, t.name, t.rect);
        r.things.iter().filter(unnamed).map(say).collect()
    }

    #[test]
    fn a_tab_is_chosen_with_enter_and_space() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.acts.push(Act::NewTab);
        r.frames(6);
        for key in [Key::Enter, Key::Space] {
            let second = r.app.tabs.all[1].id;
            r.app.acts.push(Act::ShowTab(second));
            r.frames(6);
            let tab = r
                .things
                .iter()
                .find(|t| t.role == Role::Tab && t.name == "History");
            let focus = egui::accesskit::ActionRequest {
                action: Action::Focus,
                target_tree: egui::accesskit::TreeId::ROOT,
                target_node: tab.expect("the first tab").id,
                data: None,
            };
            r.frame(vec![Event::AccessKitActionRequest(focus)]);
            r.frames(3);
            r.key(key, Modifiers::NONE);
            assert_eq!(r.app.tabs.here, 0, "{key:?}");
        }
    }

    #[test]
    fn a_screen_reader_gets_a_name_for_everything_that_can_be_pressed() {
        let mut r = Robot::with(Mood::Fine, library);
        let list = r.app.store.data.lists[0].id.clone();
        let mut missing = Vec::new();
        let settings = (0..=11).map(|_| Route::Settings);
        for (n, page) in settings
            .chain([
                Route::Home,
                Route::Subscriptions,
                Route::Search("cabin".into()),
                Route::History,
                Route::You,
                Route::Playlists,
                Route::Later,
                Route::Liked,
                Route::List(list),
                Route::Playlist("PLdemo".into()),
                Route::Channel(format!("UC{:022}", 1)),
                Route::Downloads,
                Route::Stats,
                Route::Server,
                Route::Watch("demo0000001".into()),
            ])
            .enumerate()
        {
            r.app.prefs.tab = n;
            r.go(page.clone());
            std::thread::sleep(Duration::from_millis(300));
            r.frames(8);
            let all = nameless(&r);
            if !all.is_empty() {
                missing.push(format!(
                    "{page:?}: {} of {}\n  {}",
                    all.len(),
                    r.things.len(),
                    all.join("\n  ")
                ));
            }
        }
        assert!(missing.is_empty(), "{}", missing.join("\n"));
    }

    #[test]
    fn a_screen_reader_gets_a_name_for_everything_in_windows_and_menus() {
        let mut r = Robot::with(Mood::Fine, library);
        let v = r.app.store.data.later[0].clone();
        let list = r.app.store.data.lists[0].id.clone();
        let account = r.app.store.active_account_id.clone();
        let draft = crate::notes::Draft {
            video: v.clone(),
            id: None,
            at: 4.0,
        };
        let mut missing = Vec::new();
        let mut look = |r: &Robot, what: &str| {
            let all = nameless(r);
            if !all.is_empty() {
                missing.push(format!("{what}\n  {}", all.join("\n  ")));
            }
        };
        for (i, dialog) in [
            Dialog::SaveTo(v.clone()),
            Dialog::NewList(None),
            Dialog::RenameList(list.clone()),
            Dialog::DeleteList(list),
            Dialog::ClearHistory,
            Dialog::NewProfile,
            Dialog::NewAccount,
            Dialog::EditAccount(account.clone()),
            Dialog::DeleteAccount(account),
            Dialog::Note(Box::new(draft)),
            Dialog::ClearStats,
            Dialog::Limit(false),
            Dialog::Break(4000.0, true),
            Dialog::Notes(vec!["Something happened".into()]),
            Dialog::Extension("ht-redirect.xpi".into()),
            Dialog::Password(crate::lock::PassDo::Set),
            Dialog::Password(crate::lock::PassDo::Change),
        ]
        .into_iter()
        .enumerate()
        {
            let what = format!("window {i}");
            r.ask(dialog);
            look(&r, &what);
            r.app.ask.dialog = None;
            r.frames(4);
        }
        for button in [
            "Notifications",
            "Profile and settings",
            "More for Invented video 2",
        ] {
            r.go(Route::Later);
            r.press(button);
            assert!(r.things.iter().any(|t| t.role == Role::MenuItem) || button == "Notifications");
            look(&r, button);
            r.key(Key::Escape, Modifiers::NONE);
        }
        r.go(Route::Watch(v.id.clone()));
        r.until("the video's page is there", |r| r.find("Share").is_some());
        for button in ["Share", "Save", "More", "Download"] {
            r.press(button);
            look(&r, button);
            r.key(Key::Escape, Modifiers::NONE);
        }
        r.size = vec2(600.0, 700.0);
        r.go(Route::Later);
        r.press("Menu");
        look(&r, "the menu as a drawer");
        assert!(missing.is_empty(), "{}", missing.join("\n"));
    }

    #[test]
    fn a_long_transcript_draws_only_the_lines_in_view() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.acts.push(crate::widgets::play(&crate::api::Video {
            id: "demo0000009".into(),
            title: "Invented video 9".into(),
            length: 60,
            ..Default::default()
        }));
        r.until("video", |r| {
            let w = r.app.playing.watch.as_ref();
            w.is_some_and(|w| w.details.ready().is_some())
        });
        r.frames(60);
        let lines = (0..3000).map(|n| (n as f64 * 3.0, format!("spoken line {n}")));
        let w = r.app.playing.watch.as_mut().unwrap();
        w.transcript = Some(crate::api::Load::Ready(lines.collect()));
        r.frames(30);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, r.size)),
            ..Default::default()
        };
        let mut window = eframe::Frame::_new_kittest();
        let out = r.ctx.run_ui(input, |ui| r.app.ui(ui, &mut window));
        let spoken = |s: &egui::Shape| matches!(s, egui::Shape::Text(t) if t.galley.text().starts_with("spoken"));
        let drawn = out.shapes.iter().filter(|s| spoken(&s.shape)).count();
        assert!((1..60).contains(&drawn), "{drawn}");
    }

    #[test]
    fn a_menu_says_what_is_chosen_in_it() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.store.data.settings.landing = "subscriptions".into();
        r.app.store.data.settings.no_shorts = true;
        r.go(Route::Settings);
        let start = r
            .find("Start page: Subscriptions")
            .expect("the box of the menu")
            .clone();
        r.click(start.rect.center());
        let on = |name: &str| {
            let mut all = r.things.iter().filter(|t| t.role == Role::RadioButton);
            all.find(|t| t.name == name).and_then(|t| t.on)
        };
        assert_eq!((on("Subscriptions"), on("Home")), (Some(true), Some(false)));
        r.app.prefs.tab = 5;
        r.go(Route::Settings);
        let shorts = r.find("Hide Shorts").expect("a switch");
        assert_eq!((shorts.role, shorts.on), (Role::CheckBox, Some(true)));
    }

    #[test]
    fn a_new_key_is_only_waited_for_where_it_is_asked_for() {
        let mut r = Robot::with(Mood::Fine, |_| {});
        r.app.prefs.tab = crate::settings_ui::SHORTCUTS;
        r.go(Route::Settings);
        let of_pause =
            |t: &&Thing| t.press && t.name.starts_with("Play") && t.name.contains(": Space");
        let pause = r.things.iter().find(of_pause).expect("its key").clone();
        r.click(pause.rect.center());
        assert!(r.app.prefs.recording.is_some());
        let general = r.find("General").expect("another part").clone();
        r.click(general.rect.center());
        r.go(Route::Home);
        r.key(Key::T, Modifiers::COMMAND);
        assert_eq!(r.app.tabs.all.len(), 2);
        assert!(r.app.store.data.settings.keys.is_empty());
    }

    #[test]
    fn shortcuts_leave_the_page_behind_an_open_window_alone() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Later);
        r.ask(Dialog::NewList(None));
        for (key, m) in [
            (Key::T, Modifiers::CTRL),
            (Key::W, Modifiers::CTRL),
            (Key::ArrowLeft, Modifiers::ALT),
        ] {
            let m = if m.ctrl { m | Modifiers::COMMAND } else { m };
            r.key(key, m);
            assert_eq!(r.app.tabs.all.len(), 1, "{key:?}");
            assert_eq!(r.app.route(), Route::Later, "{key:?}");
            assert!(
                matches!(r.app.ask.dialog, Some(Dialog::NewList(_))),
                "{key:?}"
            );
        }
        r.app.ask.dialog = None;
        r.key(Key::T, Modifiers::CTRL | Modifiers::COMMAND);
        assert_eq!(
            r.app.tabs.all.len(),
            2,
            "without a window it works as before"
        );
    }

    #[test]
    fn back_brings_the_words_searched_for_too() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Search("cats".into()));
        r.go(Route::Search("dogs".into()));
        let c = r.ctx.clone();
        r.app.step(&c, true);
        r.frames(5);
        assert_eq!(r.app.search.query, "cats");
    }

    #[test]
    fn tab_gets_from_an_empty_field_to_the_next_one() {
        let mut r = Robot::with(Mood::Fine, library);
        r.ask(Dialog::Password(crate::lock::PassDo::Set));
        let name = |r: &Robot| r.focused().map(|t| t.name.clone()).unwrap_or_default();
        assert_eq!(
            name(&r),
            "New password",
            "the first has the cursor from the start"
        );
        for next in ["New password again", "Cancel", "Set password"] {
            r.key(Key::Tab, Modifiers::NONE);
            assert_eq!(name(&r), next);
        }
        for (dialog, first) in [
            (Dialog::NewList(None), "Choose a name"),
            (Dialog::NewAccount, "Profile name (e.g. Music)"),
        ] {
            r.app.ask.dialog = None;
            r.frames(3);
            r.ask(dialog);
            assert_eq!(name(&r), first);
            r.key(Key::Tab, Modifiers::NONE);
            assert_ne!(name(&r), first);
        }
    }

    #[test]
    fn the_arrows_move_a_slider_that_tab_has_chosen() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Settings);
        let before = r.app.store.data.settings.scroll_speed;
        for _ in 0..200 {
            if r.focused().is_some_and(|t| t.name == "Scroll speed") {
                break;
            }
            r.key(Key::Tab, Modifiers::NONE);
        }
        assert_eq!(r.focused().map(|t| t.role), Some(Role::Slider));
        r.key(Key::ArrowRight, Modifiers::NONE);
        let more = r.app.store.data.settings.scroll_speed;
        assert!(more > before, "{more} after {before}");
        r.key(Key::ArrowLeft, Modifiers::NONE);
        assert_eq!(r.app.store.data.settings.scroll_speed, before);
    }

    #[test]
    fn the_size_from_last_time_is_known_from_the_start() {
        let r = Robot::new(Mood::Fine);
        let last = crate::window::Geometry {
            w: 900.0,
            h: 600.0,
            maximized: true,
        };
        crate::window::save(&r.dir, last);
        let opts = Options {
            screenshot: Some(r.dir.join("never.png")),
            data_dir: Some(r.dir.clone()),
            ..Default::default()
        };
        let app = App::new(&egui::Context::default(), None, opts, None, None);
        assert_eq!(app.geometry, Some(last));
    }

    #[test]
    fn a_shortcut_is_taken_away_with_the_keyboard() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Settings);
        r.press("Shortcuts");
        for _ in 0..200 {
            if r.focused().is_some_and(|t| t.name == "Play / pause: K") {
                break;
            }
            r.key(Key::Tab, Modifiers::NONE);
        }
        r.key(Key::Delete, Modifiers::NONE);
        let play = crate::keys::ALL.iter().find(|d| d.label == "Play / pause");
        let left = crate::keys::of(&r.app.store.data.settings.keys, play.unwrap());
        assert_eq!(left, ["Space"]);
    }

    #[test]
    fn a_playlist_can_be_put_in_order_with_the_keyboard() {
        let mut r = Robot::with(Mood::Fine, |app| {
            library(app);
            let v = |n: usize| crate::api::Video {
                id: format!("demo{n:07}"),
                title: format!("Invented video {n}"),
                ..Default::default()
            };
            let id = app.store.data.lists[0].id.clone();
            app.store.toggle_in_list(&id, &v(2));
            app.store.toggle_in_list(&id, &v(3));
        });
        let order = |r: &Robot| {
            let all = r.app.store.data.lists[0].videos.iter();
            all.map(|v| v.title.replace("Invented video ", ""))
                .collect::<String>()
        };
        let before = order(&r);
        r.go(Route::List(r.app.store.data.lists[0].id.clone()));
        let first = r.app.store.data.lists[0].videos[0].title.clone();
        for _ in 0..200 {
            if r.focused()
                .is_some_and(|t| t.name == format!("Move {first}"))
            {
                break;
            }
            r.key(Key::Tab, Modifiers::NONE);
        }
        r.key(Key::ArrowDown, Modifiers::NONE);
        r.key(Key::ArrowDown, Modifiers::NONE);
        let moved = |s: &str| format!("{}{}", &s[1..], &s[..1]);
        assert_eq!(order(&r), moved(&before), "it goes along with its video");
        r.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(order(&r), moved(&before), "the end is the end");
        r.key(Key::ArrowUp, Modifiers::NONE);
        r.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(order(&r), before);
    }

    #[test]
    fn notes_can_be_changed_and_deleted_with_the_keyboard() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Later);
        for _ in 0..200 {
            if r.focused().is_some_and(|t| t.name == "Delete") {
                break;
            }
            r.key(Key::Tab, Modifiers::NONE);
        }
        r.key(Key::Enter, Modifiers::NONE);
        assert!(r.app.store.data.notes.is_empty());
    }

    #[test]
    fn links_within_a_text_are_reached_with_the_keyboard() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Watch("demo0000001".into()));
        r.until("its description is there", |r| r.says("The middle"));
        for _ in 0..200 {
            if r.focused().is_some_and(|t| t.name == "0:12") {
                break;
            }
            r.key(Key::Tab, Modifiers::NONE);
        }
        let link = r.focused().expect("the link is chosen").clone();
        assert_eq!((link.role, &*link.name), (Role::Link, "0:12"));
        let (words, all) = r
            .words
            .iter()
            .find(|(w, _)| w.contains("The middle"))
            .unwrap();
        assert!(words.starts_with("See") && all.expand(1.0).contains_rect(link.rect));
        assert!(
            link.rect.width() < 40.0,
            "only around itself: {:?}",
            link.rect
        );
    }

    #[test]
    fn a_half_typed_note_stays_out_of_other_profiles() {
        let mut r = Robot::with(Mood::Fine, library);
        r.size.y = 2500.0;
        let video = crate::api::Video {
            id: "demo0000000".into(),
            title: "Invented video 0".into(),
            length: 60,
            ..Default::default()
        };
        r.app.acts.push(crate::widgets::play(&video));
        r.until("notes", |r| r.says("Your notes"));
        let line = r
            .things
            .iter()
            .find(|t| t.name == "Add a note")
            .expect("a line");
        r.click(line.rect.center());
        r.write("secret of mine");
        let id = r.app.store.create_account("Kid", 1, "");
        let c = r.ctx.clone();
        r.app.switch_account(&c, &id);
        r.app.store.toggle_later(&video);
        r.app.acts.push(crate::widgets::play(&video));
        r.until("notes there", |r| r.says("Your notes"));
        r.frames(5);
        assert!(!r.says("secret of mine"));
    }

    #[test]
    fn an_empty_page_says_what_to_do_next_and_offers_nothing_useless() {
        let mut r = Robot::new(Mood::Empty);
        for (page, words) in [
            (Route::History, "Videos you watch show up here."),
            (Route::Later, "Choose \"Save to Watch later\""),
            (Route::Liked, "Press Like below a video"),
            (Route::Playlists, "Make one here"),
            (Route::Search("cabin".into()), "Try other words"),
            (Route::Downloads, "Press Download"),
            (Route::Stats, "Nothing watched in this time yet"),
        ] {
            r.go(page.clone());
            r.until(&format!("{page:?} says {words}"), |r| r.says(words));
            if page == Route::History {
                assert!(r.find("Clear").is_none(), "nothing to clear");
            }
            assert!(!r.says("-0"), "{page:?}");
        }
        r.go(Route::You);
        assert!(r.find("View all").is_none(), "there is nothing more to see");
        r.app.store.data.settings.keep_history = false;
        r.go(Route::History);
        assert!(r.says("Your history is paused"));
    }

    #[test]
    fn a_video_that_cannot_be_had_has_no_buttons_for_it() {
        let mut r = Robot::new(Mood::Failing);
        r.go(Route::Watch("demo0000001".into()));
        r.until("it says what went wrong", |r| r.find("Try again").is_some());
        for name in ["Like", "Download", "Save"] {
            assert!(
                r.find(name).is_none(),
                "{name}: nothing is known of the video"
            );
        }
        assert!(!r.says("?"));
    }

    #[test]
    fn a_video_begins_by_itself_once_a_new_server_is_ready() {
        let mut r = Robot::new(Mood::Starting);
        r.go(Route::Watch("demo0000001".into()));
        r.until("it says what goes on", |r| r.find("Try again").is_some());
        assert!(r.says("still getting ready"), "{:?}", r.words);
        assert!(!r.says("potoken"), "nobody knows what that is");
        r.until("the video is there", |r| r.says("Invented video 1"));
        assert!(!r.says("still getting ready"));
    }

    #[test]
    fn a_video_begins_by_itself_once_the_internet_is_back() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Watch("demo0000001".into()));
        r.until("the video is there", |r| r.says("Invented video 1"));
        let w = r.app.playing.watch.as_mut().unwrap();
        w.fail(crate::downloads::OFFLINE);
        r.until("it says why", |r| r.says("No internet connection"));
        r.until("it was asked again", |r| !r.says("No internet connection"));
        assert!(r.says("subscribers"), "the new answer is used");
    }

    /// Between YouTube and a server and back. The proxy is dead, so nobody is really asked.
    #[test]
    fn where_videos_come_from_can_be_chosen() {
        const NOWHERE: &str = "127.0.0.1:9";
        let mut r = Robot::with(Mood::Fine, |app| {
            app.downloads.allowed = false;
            app.api.set_proxy(NOWHERE).unwrap();
            app.store.data.settings.proxy = NOWHERE.into();
        });
        r.app.opts.server = None;
        r.go(Route::Server);
        assert!(r.says("Go without a server") && !r.app.api.is_direct());
        r.press("Use YouTube directly");
        assert!(
            r.app.api.is_direct() && r.app.up(),
            "there is nothing to wait for"
        );
        assert!(r.says("No server is needed"));
        assert!(!r.app.store.data.settings.strict_server_only);

        r.app.prefs.tab = 6;
        r.go(Route::Settings);
        let server_only = ["Stream through server", "Never contact YouTube directly"];
        assert!(r.says("Get videos from"), "{:?}", r.words);
        assert!(server_only.iter().all(|t| !r.says(t)));

        r.go(Route::Server);
        r.press("Use a server");
        assert!(!r.app.api.is_direct());
        r.until("the server answers again", |r| r.says("is running"));
        r.go(Route::Settings);
        assert!(server_only.iter().all(|t| r.says(t)));
    }

    #[test]
    fn what_a_deleted_profile_counted_goes_with_it() {
        let mut r = Robot::with(Mood::Fine, library);
        let id = r.app.store.create_account("Gone", 1, "");
        let c = r.ctx.clone();
        r.app.switch_account(&c, &id);
        r.frames(3);
        r.app.note_skip(400.0);
        r.ask(Dialog::DeleteAccount(id));
        r.press("Delete profile");
        r.app.keep_usage();
        let skipped = r.app.store.data.stats.iter().find(|s| s.kind == "skipped");
        assert!(skipped.is_none(), "{skipped:?}");
    }

    #[test]
    fn the_buttons_of_a_playlist_stay_on_its_cover() {
        for width in [520.0, 640.0, 880.0, 1280.0] {
            let mut r = Robot::with(Mood::Fine, library);
            r.size.x = width;
            r.go(Route::List(r.app.store.data.lists[0].id.clone()));
            r.frames(3);
            let first = r.find("Custom order").expect("below the cover").rect;
            for name in ["Play all", "Shuffle", "Download all", "Rename", "Delete"] {
                let b = r.find(name).expect(name).rect;
                assert!(b.right() < width, "{width}: {name}");
                let clear = b.bottom() < first.top() || b.right() < first.left();
                assert!(clear, "{width}: {name} at {b:?}, below it {first:?}");
                let over = |t: &&Thing| t.name != name && t.press && t.rect == b;
                assert!(!r.things.iter().any(|t| over(&t)), "{width}: {name}");
            }
        }
    }

    #[test]
    fn the_lines_below_the_settings_end_alike() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Settings);
        r.press("Search settings");
        r.write("e");
        let rows = &r.app.prefs.find.rows;
        assert!(rows.len() > 60, "{}", rows.len());
        // One sentence stands without a full stop, and several have theirs.
        let wrong = rows.iter().filter(|f| {
            let several = f.about.trim_end_matches('.').contains(". ");
            !f.about.is_empty() && f.about.ends_with('.') != several
        });
        let wrong: Vec<String> = wrong.map(|f| format!("{}: {}", f.label, f.about)).collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn extra_time_is_for_the_profile_that_took_it() {
        let mut r = Robot::with(Mood::Fine, library);
        let today = crate::stats::today();
        let extra = |r: &Robot| crate::limits::extra(&r.app.store.data.settings, false, today);
        r.app.store.data.settings.limit_day = 60;
        r.app.allow_more(false);
        assert!(extra(&r) > 0.0);
        let id = r.app.store.create_account("Kid", 1, "");
        let c = r.ctx.clone();
        r.app.switch_account(&c, &id);
        assert_eq!(extra(&r), 0.0);
    }

    #[test]
    fn a_strict_limit_offers_no_second_quarter_of_an_hour() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.store.data.settings.limit_day = 60;
        for _ in 0..2 {
            r.ask(Dialog::Limit(false));
            r.press("15 more minutes");
            assert!(r.app.ask.dialog.is_none() && !r.app.no_more(false));
        }
        r.app.store.data.settings.limit_strict = true;
        r.ask(Dialog::Limit(false));
        assert!(r.find("15 more minutes").is_none());
        r.press("Stop for today");
        assert!(r.app.ask.dialog.is_none());
    }

    #[test]
    fn nothing_the_settings_say_is_cut_off_in_a_small_window() {
        let mut r = Robot::with(Mood::Fine, library);
        r.size = vec2(400.0, 9000.0);
        // Otherwise it is the folder of this test, and how long that is differs by computer.
        r.app.prefs.screenshot_dir = "/pictures".into();
        r.go(Route::Settings);
        let mut cut = Vec::new();
        for tab in [
            "General",
            "Appearance",
            "Player",
            "Distraction Free",
            "Privacy",
            "Data",
            "Downloads",
            "Profiles",
            "SponsorBlock",
            "Network",
            "Shortcuts",
        ] {
            let t = r.find(tab).unwrap_or_else(|| panic!("no {tab}")).id;
            for _ in 0..60 {
                if r.focused().is_some_and(|f| f.id == t) {
                    break;
                }
                r.key(Key::Tab, Modifiers::NONE);
            }
            r.key(Key::Enter, Modifiers::NONE);
            r.frames(6);
            let short = r.words.iter().filter(|(w, _)| w.ends_with('…'));
            // How long the name of a profile is, is up to the person.
            let short = short.filter(|(w, _)| !w.starts_with("Tech"));
            cut.extend(short.map(|(w, _)| format!("{tab}: {w}")));
        }
        assert!(cut.is_empty(), "{}", cut.join("\n"));
    }

    #[test]
    fn a_channel_found_keeps_its_name_in_a_small_window() {
        let mut r = Robot::with(Mood::Fine, library);
        r.size = vec2(400.0, 800.0);
        r.go(Route::Search("cabin".into()));
        r.until("a channel is found", |r| r.find("Subscribed").is_some());
        let cut = r.words.iter().find(|(w, _)| w.starts_with("Channel 1"));
        assert!(cut.is_some_and(|(w, _)| !w.ends_with('…')), "{:?}", r.words);
    }

    #[test]
    fn enter_on_the_time_of_a_note_does_not_save_it() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.ask.text = "half a thought".into();
        r.app.ask.note_timed = true;
        r.ask(Dialog::Note(Box::new(crate::notes::Draft {
            video: crate::api::Video {
                id: "demo0000009".into(),
                title: "Invented video 9".into(),
                length: 60,
                ..Default::default()
            },
            id: None,
            at: 30.0,
        })));
        for _ in 0..8 {
            r.key(Key::Tab, Modifiers::NONE);
            if r.focused().is_some_and(|t| t.name.contains("0:30")) {
                break;
            }
        }
        r.key(Key::Enter, Modifiers::NONE);
        assert!(!r.app.ask.note_timed, "the time was pressed");
        assert!(r.app.ask.dialog.is_some(), "saved and closed");
    }

    #[test]
    fn a_channel_outside_the_window_opens_with_the_keyboard() {
        let mut r = Robot::with(Mood::Fine, |app| {
            for n in 0..60 {
                app.store.toggle_sub(crate::store::Sub {
                    id: format!("UC{n:022}"),
                    name: format!("Channel {n}"),
                    avatar: String::new(),
                });
            }
        });
        r.go(Route::Subscriptions);
        // The last one, far to the right. The side menu has it too, but doesn't show it.
        let far = r
            .things
            .iter()
            .filter(|t| t.name == "Channel 59" && t.press);
        let far = far.map(|t| (t.id, t.rect)).next_back().unwrap();
        assert!(far.1.left() > r.size.x, "{far:?}");
        for _ in 0..200 {
            if r.focused().is_some_and(|t| t.name == "Channel 59") {
                break;
            }
            r.key(Key::Tab, Modifiers::NONE);
        }
        r.key(Key::Enter, Modifiers::NONE);
        assert_eq!(
            r.app.tabs.now.route,
            Some(Route::Channel(format!("UC{:022}", 59)))
        );
    }

    #[test]
    fn replies_that_did_not_load_can_be_asked_for_again() {
        let mut r = Robot::with(Mood::Fine, library);
        r.size.y = 3000.0;
        r.go(Route::Watch("demo0000001".into()));
        r.until("there are comments", |r| r.find("3 replies").is_some());
        r.press("3 replies");
        r.until("there are more", |r| r.find("Show more replies").is_some());
        r.press("Show more replies");
        r.until("they fail", |r| r.says("The replies didn't load."));
        r.press("Try again");
        r.until("they are there", |r| r.says("@viewer6"));
        assert!(!r.says("didn't load"));
    }

    #[test]
    fn suggestions_stay_in_their_tab() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.search.suggestions = vec!["cats sleeping".into()];
        r.app.acts.push(Act::NewTab);
        r.frames(2);
        assert_eq!(r.app.search.suggestions, Vec::<String>::new());
    }

    #[test]
    fn a_note_takes_no_more_than_is_kept() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.acts.push(Act::Note(crate::api::Video {
            id: "demo0000002".into(),
            title: "Invented video 2".into(),
            ..Default::default()
        }));
        r.frames(6);
        r.write(&"é".repeat(2100));
        assert_eq!(r.app.ask.text.chars().count(), crate::store::NOTE_LETTERS);
    }

    #[test]
    fn undo_is_only_offered_for_its_own_message() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.store.toggle_later(&crate::api::Video {
            id: "demo0000000".into(),
            ..Default::default()
        });
        r.frames(3);
        assert!(r.says("Undo"));
        r.ask(Dialog::NewList(None));
        r.write("Later on");
        r.key(Key::Enter, Modifiers::NONE);
        assert!(r.says("created"), "{:?}", r.words);
        assert!(!r.says("Undo"));
    }

    #[test]
    fn stopping_at_the_end_and_starting_over_exclude_each_other() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.set_looping(true);
        r.app.stop_at_the_end();
        assert!(!r.app.playing.screen.looping);
        r.app.set_looping(true);
        assert!(r.app.playing.sleep.is_none());
    }

    #[test]
    fn the_settings_follow_the_profile_that_is_open() {
        let mut r = Robot::with(Mood::Fine, library);
        let other = crate::store::Settings {
            discord_app: "123456789012345678".into(),
            ..Default::default()
        };
        r.app.prefs.follow(&other);
        assert_eq!(r.app.prefs.discord_app, other.discord_app);
    }

    #[test]
    fn a_menu_shows_whole_when_there_is_room_for_it() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Later);
        r.press("More for Invented video 2");
        r.frames(20);
        let high = |line: &str| {
            let drawn = r.words.iter().find(|(w, _)| w == line);
            drawn.map(|(_, at)| at.height())
        };
        assert_eq!(high("Remove from playlist"), high("Add to queue"));
    }

    #[test]
    fn all_filters_can_be_reached_in_a_narrow_window() {
        for wide in [1440.0, 640.0, 480.0] {
            let mut r = Robot::with(Mood::Fine, library);
            r.size = vec2(wide, 800.0);
            r.go(Route::Search("cabin".into()));
            r.press("Filters");
            r.frames(20);
            for name in [
                "Any",
                "Last hour",
                "Creative Commons",
                "Relevance",
                "View count",
            ] {
                let t = r.find(name).unwrap_or_else(|| panic!("{name} at {wide}"));
                assert!(
                    t.rect.left() >= 0.0 && t.rect.right() <= wide,
                    "{name}: {t:?}"
                );
                assert!(r.says(name), "{name} at {wide}");
            }
        }
    }

    /// The window goes to the tray and comes back.
    #[cfg(unix)]
    #[test]
    fn in_the_tray_downloads_go_on_and_the_tabs_wait() {
        let mut r = Robot::with(Mood::Fine, library);
        let tool = r.dir.join("tools").join("yt-dlp");
        std::fs::create_dir_all(r.dir.join("tools")).unwrap();
        // Written by another program: one this program has open for writing can't be started.
        let write = r##"printf '#!/bin/sh\ntouch "$0.runs"; exec sleep 60' > "$1"; chmod +x "$1""##;
        let done = std::process::Command::new("sh")
            .args(["-c", write, "sh"])
            .arg(&tool)
            .status();
        assert!(done.unwrap().success());
        let (v, root) = (r.app.store.data.later[0].clone(), r.app.download_root());
        r.app
            .downloads
            .add(v, Default::default(), root, "")
            .unwrap();
        r.until("it downloads", |r| r.app.downloads.busy());
        r.go(Route::Later);
        r.app.acts.push(Act::NewTab);
        r.frames(3);
        r.go(Route::Playlists);
        let page = |r: &Robot| (r.app.tabs.all.len(), r.app.tabs.here, r.app.route().clone());
        let before = page(&r);
        assert_eq!(before.0, 2);

        let ctx = r.ctx.clone();
        r.app.go_to_tray(&ctx);
        assert!(r.app.playing.watch.is_none() && r.app.playing.engine.is_none());
        let kept = r.app.store.data.tabs.clone();
        let mut none = eframe::Frame::_new_kittest();
        for _ in 0..3 {
            drop(ctx.run_logic(&Default::default(), |ctx| r.app.logic(ctx, &mut none)));
        }
        assert!(r.app.downloads.busy(), "it goes on");
        assert_eq!(r.app.store.data.tabs, kept, "nothing takes their place");

        r.app.come_back(&ctx, None);
        r.frames(3);
        assert_eq!(page(&r), before);
        r.app.downloads.close();
    }

    #[test]
    fn a_window_that_is_hidden_is_not_counted_as_in_front() {
        let mut r = Robot::with(Mood::Fine, library);
        r.app.store.data.settings.stats = true;
        r.frames(3);
        let open = |r: &mut Robot| {
            r.app.keep_usage();
            let rows = r.app.store.data.stats.iter().filter(|s| s.kind == "open");
            rows.map(|s| s.amount).sum::<f64>()
        };
        let before = open(&mut r);
        std::thread::sleep(Duration::from_millis(500));
        let mut window = eframe::Frame::_new_kittest();
        let app = &mut r.app;
        let elsewhere = egui::RawInput {
            focused: false,
            ..Default::default()
        };
        let _ = r
            .ctx
            .run_logic(&elsewhere, |ctx| app.logic(ctx, &mut window));
        let after = open(&mut r);
        assert!(after - before < 0.2, "{before} {after}");
    }

    #[test]
    fn every_line_of_a_menu_can_be_reached_in_a_low_window() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Later);
        r.press("More for Invented video 2");
        r.size.y = 420.0;
        r.frames(3);
        let last = "Remove from playlist";
        for _ in 0..40 {
            if r.focused().is_some_and(|t| t.name == last) {
                break;
            }
            r.key(Key::ArrowDown, Modifiers::NONE);
        }
        r.frames(20);
        let drawn = r
            .words
            .iter()
            .find(|(w, _)| w == last)
            .expect("it is drawn");
        assert!(
            drawn.1.bottom() < 420.0 && drawn.1.top() > 0.0,
            "{:?}",
            drawn.1
        );
    }

    #[test]
    fn media_keys_and_news_go_on_while_the_window_is_hidden() {
        let mut r = Robot::with(Mood::Fine, library);
        let (keys, media) = crate::media::Media::fed(&r.ctx);
        r.app.media = media;
        r.app.forget_bell();
        r.app.feed.videos = crate::api::Load::Idle;
        r.app.feed.refresh = None;
        keys.send(crate::media::Cmd::Pause).unwrap();
        // While the window is minimized or covered, eframe calls `logic` and never `ui`.
        let mut window = eframe::Frame::_new_kittest();
        let app = &mut r.app;
        let _ = r
            .ctx
            .run_logic(&Default::default(), |ctx| app.logic(ctx, &mut window));
        assert!(app.media.commands().is_empty(), "the key still waits");
        assert!(
            app.feed.refresh.is_some() || !matches!(app.feed.videos, crate::api::Load::Idle),
            "no look for new videos"
        );
    }

    /// Every page the app can be on, in all tabs, also those that are a step back or closed.
    fn pages(r: &Robot) -> Vec<Route> {
        let (a, t) = (&r.app, &r.app.tabs);
        let mine = t.past.iter().chain(&t.future).chain([&t.now]);
        let all = t.all.iter().chain(t.closed.iter().map(|(_, t)| t));
        let others = all.flat_map(|t| t.past.iter().chain(&t.future).chain([&t.now]));
        let mut out: Vec<Route> = mine.chain(others).filter_map(|e| e.route.clone()).collect();
        out.push(a.landing());
        out
    }

    #[test]
    fn nothing_leads_to_a_hidden_home() {
        let mut r = Robot::with(Mood::Fine, library);
        r.go(Route::Home);
        r.go(Route::Subscriptions);
        r.app.acts.push(Act::NewTab);
        r.frames(6);
        r.go(Route::Settings);
        let before = r.app.store.data.settings.clone();
        assert!(pages(&r).contains(&Route::Home), "it was there before");
        r.app.store.data.settings.hide_home = true;
        let c = r.ctx.clone();
        r.app.settings_changed(&c, &before);
        r.frames(6);
        for size in [1440.0, 900.0] {
            r.size.x = size;
            r.frames(4);
            assert!(r.find("Home").is_none(), "not in the menu, {size} wide");
        }
        for act in [Act::Go(Route::Home), Act::NewTab, Act::Go(Route::Shorts)] {
            r.app.acts.push(act);
            r.frames(6);
            assert_eq!(r.app.route(), Route::Subscriptions);
        }
        for named in ["home", "shorts"] {
            r.go(Route::History);
            r.app.open_named(named);
            r.frames(6);
            assert_eq!(r.app.route(), Route::Subscriptions, "{named}");
        }
        let all = pages(&r);
        assert!(!all.contains(&Route::Home), "{all:?}");
    }

    /// With all of it hidden, nothing that others recommend is anywhere, unless it is asked for.
    #[test]
    fn what_is_hidden_is_hidden_on_every_page() {
        let mut r = Robot::with(Mood::Fine, |app| {
            library(app);
            let s = &mut app.store.data.settings;
            (s.hide_home, s.hide_related) = (true, true);
            (s.hide_explore, s.no_shorts) = (true, true);
        });
        let explore: Vec<&str> = crate::pages::TOPICS.iter().map(|t| t.name).collect();
        let pages = [
            Route::Subscriptions,
            Route::Search("cabin".into()),
            Route::History,
            Route::You,
            Route::Playlists,
            Route::Later,
            Route::Liked,
            Route::Channel(format!("UC{:022}", 1)),
            Route::Downloads,
            Route::Stats,
            Route::Settings,
            Route::Server,
            Route::Watch("demo0000001".into()),
        ];
        for page in pages {
            r.go(page.clone());
            std::thread::sleep(Duration::from_millis(100));
            r.frames(8);
            assert_eq!(r.app.route(), page);
            for name in explore.iter().chain(&["Home", "Shorts"]) {
                assert!(r.find(name).is_none(), "{name} on {page:?}");
            }
        }
        assert!(r.says("Invented video 1"), "the video itself is there");
        assert!(!r.says("Invented video 5"), "and none of those beside it");
    }

    #[test]
    fn each_switch_hides_its_own_part_of_the_video_page() {
        type Switch = fn(&mut crate::store::Settings) -> &mut bool;
        let all: [(&str, Switch); 11] = [
            ("Share", |s| &mut s.hide_share),
            ("Download", |s| &mut s.hide_download),
            ("Save", |s| &mut s.hide_save),
            ("1", |s| &mut s.hide_like),
            ("Notifications", |s| &mut s.hide_bell),
            ("Your notes", |s| &mut s.hide_notes),
            ("https://example.org", |s| &mut s.hide_description),
            ("The part at 0:30", |s| &mut s.hide_comments),
            ("Invented video 5", |s| &mut s.hide_related),
            ("1.2M subscribers", |s| &mut s.hide_subs),
            ("LIVE", |s| &mut s.hide_live),
        ];
        let mut r = Robot::with(Mood::Fine, library);
        r.size.y = 2000.0;
        let there =
            |r: &Robot, what: &str| r.find(what).is_some() || (what.len() > 1 && r.says(what));
        for (what, switch) in all {
            for hide in [false, true, false] {
                let before = r.app.store.data.settings.clone();
                *switch(&mut r.app.store.data.settings) = hide;
                let c = r.ctx.clone();
                r.app.settings_changed(&c, &before);
                r.go(Route::History);
                r.go(Route::Watch("demo0000001".into()));
                r.until("the answer is there", |r| {
                    let watch = r.app.playing.watch.as_ref();
                    watch.is_some_and(|w| w.details.ready().is_some())
                });
                if !hide {
                    r.until(what, |r| there(r, what));
                }
                std::thread::sleep(Duration::from_millis(60));
                r.frames(8);
                assert_eq!(there(&r, what), !hide, "{what}, hidden: {hide}");
            }
        }
    }
}
