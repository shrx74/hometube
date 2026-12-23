//! Shows on Discord what is being watched, through the socket the Discord app opens on this
//! computer. Vesktop, Vencord and other clients open the same one. Off unless turned on.

use crate::api::Video;
use crate::locks::Mutex;
use crate::store::Settings;
use crate::util::MayFail;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where people make their own application, which Discord needs to know what to call this.
pub const PORTAL: &str = "https://discord.com/developers/applications";

/// HomeTube's own application there, so nobody has to make one. Not a secret: Discord shows it.
const APP: &str = "1584960985687392358";

/// The application to use: the one built in, or the person's own.
pub fn app_id(own: &str) -> &str {
    if own.is_empty() {
        APP
    } else {
        own
    }
}

/// Discord takes about one change every four seconds.
const PACE: Duration = Duration::from_secs(4);
const LOOK_AGAIN: Duration = Duration::from_secs(20);

/// What friends get to see. Whatever is empty is left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activity {
    pub title: String,
    pub channel: String,
    /// When the video began and will end, in seconds since 1970; livestreams have no end.
    pub start: Option<i64>,
    pub end: Option<i64>,
    /// The video's picture and the channel's.
    pub picture: String,
    pub face: String,
    /// The video and the channel, where everybody can open them.
    pub link: String,
    pub channel_link: String,
}

impl Activity {
    /// What may be told about a video that is `pos` of `dur` seconds in. `face` is the channel's
    /// picture as the library knows it, for a video that came without one.
    pub fn about(v: &Video, st: &Settings, pos: f64, dur: f64, face: &str) -> Self {
        let mut a = Self {
            title: "A video".into(),
            ..Default::default()
        };
        if st.discord_time {
            let speed = if v.live {
                1.0
            } else {
                st.speed.max(0.1) as f64
            };
            let start = crate::util::now().saturating_sub((pos / speed) as i64);
            a.start = Some(start);
            a.end = (!v.live && dur > 0.0).then(|| start.saturating_add((dur / speed) as i64));
        }
        // Picture, channel and link give away the title too.
        if !st.discord_title {
            return a;
        }
        a.title = v.title.clone();
        // Files that didn't come from YouTube have no page and no picture there.
        let id = crate::downloads::real_id(&v.id).filter(|id| crate::util::is_id(id));
        if let (Some(id), true) = (id, st.discord_picture) {
            a.picture = format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg");
        }
        if let (Some(id), true) = (id, st.discord_link) {
            a.link = format!("{}/watch?v={id}", crate::util::INVIDIOUS);
            if v.author_id.starts_with("UC") {
                a.channel_link = format!("{}/channel/{}", crate::util::INVIDIOUS, v.author_id);
            }
        }
        if st.discord_channel {
            a.channel = v.author.clone();
            a.face = public_face(&v.avatar);
            if a.face.is_empty() && !v.author_id.is_empty() {
                a.face = public_face(face);
            }
        }
        a
    }

    /// The clock wobbles a little; only a jump is worth telling.
    fn same(&self, b: &Self) -> bool {
        let near = |x: Option<i64>, y: Option<i64>| match (x, y) {
            (Some(x), Some(y)) => x.abs_diff(y) <= 3,
            _ => x == y,
        };
        near(self.start, b.start)
            && near(self.end, b.end)
            && Self {
                start: b.start,
                end: b.end,
                ..self.clone()
            } == *b
    }
}

/// Where everybody can see a channel's picture. Never the address of the person's own server,
/// which passes the same pictures on.
pub fn public_face(url: &str) -> String {
    const HOME: &str = "https://yt3.ggpht.com/";
    if let Some((_, rest)) = url.split_once("/ggpht/") {
        return format!("{HOME}{rest}");
    }
    let known = [HOME, "https://yt3.googleusercontent.com/"];
    if known.iter().any(|h| url.starts_with(h)) {
        url.into()
    } else {
        String::new()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Waiting,
    NoDiscord,
    On(String),
    Refused(String),
}

pub struct Discord {
    tx: Option<Sender<Option<Activity>>>,
    app: String,
    shown: Option<Activity>,
    state: Arc<Mutex<State>>,
}

impl Default for Discord {
    fn default() -> Self {
        Self {
            tx: None,
            app: String::new(),
            shown: None,
            state: Arc::new(Mutex::new(State::Waiting)),
        }
    }
}

/// An application ID is a long number.
pub fn is_app_id(s: &str) -> bool {
    (15..=22).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

impl Discord {
    pub fn state(&self) -> State {
        self.state.lock().clone()
    }

    /// Stops and takes the note off Discord.
    pub fn stop(&mut self) {
        self.tx = None;
        self.shown = None;
        self.app.clear();
    }

    pub fn show(&mut self, app: &str, now: Option<Activity>) {
        if !is_app_id(app) {
            self.stop();
            return;
        }
        if self.tx.is_none() || self.app != app {
            let (tx, rx) = channel();
            self.state = Arc::new(Mutex::new(State::Waiting));
            let (state, id) = (self.state.clone(), app.to_string());
            std::thread::spawn(move || run(&rx, &id, &state, &places()));
            self.tx = Some(tx);
            self.app = app.into();
            self.shown = None;
        }
        let same = match (&self.shown, &now) {
            (Some(a), Some(b)) => a.same(b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if same {
            return;
        }
        if let Some(tx) = &self.tx {
            tx.send(now.clone())
                .may_fail("the other end only goes when this one does");
        }
        self.shown = now;
    }
}

/// Everywhere a Discord client may have put its socket.
fn places() -> Vec<PathBuf> {
    if cfg!(windows) {
        return (0..10)
            .map(|n| PathBuf::from(format!(r"\\.\pipe\discord-ipc-{n}")))
            .collect();
    }
    let mut roots: Vec<PathBuf> = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .collect();
    roots.push("/tmp".into());
    places_in(&roots)
}

fn places_in(roots: &[PathBuf]) -> Vec<PathBuf> {
    // Flatpak and Snap keep it in a folder of their own.
    const INSIDE: [&str; 8] = [
        "",
        "app/com.discordapp.Discord",
        "app/com.discordapp.DiscordCanary",
        "app/dev.vencord.Vesktop",
        ".flatpak/com.discordapp.Discord/xdg-run",
        ".flatpak/dev.vencord.Vesktop/xdg-run",
        "snap.discord",
        "snap.discord-canary",
    ];
    let mut out = Vec::new();
    for root in roots {
        for inside in INSIDE {
            for n in 0..10 {
                let p = root.join(inside).join(format!("discord-ipc-{n}"));
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
    out
}

#[cfg(unix)]
type Pipe = std::os::unix::net::UnixStream;
#[cfg(not(unix))]
type Pipe = std::fs::File;

fn open(path: &Path) -> Option<Pipe> {
    #[cfg(unix)]
    {
        let s = Pipe::connect(path).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        s.set_write_timeout(Some(Duration::from_secs(3))).ok()?;
        Some(s)
    }
    #[cfg(not(unix))]
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .ok()
}

fn send(p: &mut Pipe, op: u32, body: &Value) -> std::io::Result<()> {
    let body = body.to_string();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body.as_bytes());
    p.write_all(&out)
}

fn receive(p: &mut Pipe) -> std::io::Result<(u32, Value)> {
    let mut head = [0u8; 8];
    p.read_exact(&mut head)?;
    let op = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
    if len > 1024 * 1024 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0u8; len];
    p.read_exact(&mut body)?;
    Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// Says hello. `Err` is Discord's reason for not wanting to.
fn connect(places: &[PathBuf], id: &str) -> Option<Result<(Pipe, String), String>> {
    for path in places {
        let Some(mut p) = open(path) else { continue };
        if send(&mut p, 0, &json!({"v": 1, "client_id": id})).is_err() {
            continue;
        }
        match receive(&mut p) {
            Ok((1, v)) if v["evt"] == "READY" => {
                let user = &v["data"]["user"];
                let name = ["global_name", "username"]
                    .iter()
                    .find_map(|k| user[k].as_str().filter(|s| !s.is_empty()))
                    .unwrap_or("Discord");
                return Some(Ok((p, name.to_string())));
            }
            Ok((2, v)) => {
                let why = v["message"].as_str().unwrap_or("Discord said no");
                return Some(Err(why.to_string()));
            }
            _ => {}
        }
    }
    None
}

/// Discord wants between 2 and 128 characters.
fn fit(s: &str) -> String {
    let mut s: String = s.trim().chars().take(128).collect();
    while s.chars().count() < 2 {
        s.push('\u{200b}');
    }
    s
}

fn message(a: Option<&Activity>, nonce: u64) -> Value {
    let activity = a.map_or(Value::Null, |a| {
        let mut v = json!({
            // 3 is "Watching"; 2 puts the title behind it instead of the name of the app.
            "type": 3,
            "status_display_type": 2,
            "details": fit(&a.title),
            "instance": false,
        });
        // Discord counts in thousandths of a second.
        for (name, at) in [("start", a.start), ("end", a.end)] {
            if let Some(at) = at {
                v["timestamps"][name] = json!(at.saturating_mul(1000));
            }
        }
        if !a.channel.is_empty() {
            v["state"] = json!(fit(&a.channel));
        }
        // The channel's picture sits in the corner of the video's, or takes its place.
        let (large, small) = if a.picture.is_empty() {
            (&a.face, &a.picture)
        } else {
            (&a.picture, &a.face)
        };
        if !large.is_empty() {
            v["assets"]["large_image"] = json!(large);
        }
        if !small.is_empty() {
            v["assets"]["small_image"] = json!(small);
            if !a.channel.is_empty() {
                v["assets"]["small_text"] = json!(fit(&a.channel));
            }
        }
        if !a.link.is_empty() {
            v["details_url"] = json!(a.link);
            v["buttons"] = json!([{"label": "Watch on Invidious", "url": a.link}]);
        }
        if !a.channel_link.is_empty() && !a.channel.is_empty() {
            v["state_url"] = json!(a.channel_link);
        }
        v
    });
    json!({
        "cmd": "SET_ACTIVITY",
        "args": {"pid": std::process::id(), "activity": activity},
        "nonce": nonce.to_string(),
    })
}

fn run(rx: &Receiver<Option<Activity>>, id: &str, state: &Mutex<State>, places: &[PathBuf]) {
    let say = |s: State| *state.lock() = s;
    let mut pipe: Option<Pipe> = None;
    let mut wanted: Option<Activity> = None;
    let mut told = true;
    let mut looked: Option<Instant> = None;
    let mut sent: Option<Instant> = None;
    let mut nonce = 0;
    loop {
        let wait = if told {
            Duration::from_secs(3600)
        } else if pipe.is_none() {
            looked.map_or(Duration::ZERO, |t| LOOK_AGAIN.saturating_sub(t.elapsed()))
        } else {
            sent.map_or(Duration::ZERO, |t| PACE.saturating_sub(t.elapsed()))
        };
        match rx.recv_timeout(wait) {
            Ok(a) => {
                wanted = a;
                told = false;
                // Nothing to take off if Discord never heard of it.
                if wanted.is_none() && pipe.is_none() {
                    told = true;
                }
                // Several changes at once: only the last one counts.
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if told {
            continue;
        }
        if pipe.is_none() {
            looked = Some(Instant::now());
            match connect(places, id) {
                Some(Ok((p, who))) => {
                    say(State::On(who));
                    pipe = Some(p);
                    sent = None;
                }
                Some(Err(why)) => {
                    say(State::Refused(why));
                    continue;
                }
                None => {
                    say(State::NoDiscord);
                    continue;
                }
            }
        }
        let Some(p) = &mut pipe else { continue };
        nonce += 1;
        sent = Some(Instant::now());
        let told_all = tell(p, wanted.as_ref(), nonce).and_then(|taken| match &wanted {
            // Not every client knows all of it; the title alone always works.
            Some(a) if !taken => {
                nonce += 1;
                let plain = Activity {
                    title: a.title.clone(),
                    ..Default::default()
                };
                tell(p, Some(&plain), nonce).map(|_| ())
            }
            _ => Ok(()),
        });
        match told_all {
            Ok(()) => told = true,
            // Discord was closed or restarted.
            Err(_) => {
                pipe = None;
                looked = None;
                say(State::Waiting);
            }
        }
    }
    if let Some(p) = &mut pipe {
        send(p, 1, &message(None, nonce + 1))
            .may_fail("Discord takes the note off itself when the connection ends");
    }
}

/// False when Discord didn't like it.
fn tell(p: &mut Pipe, a: Option<&Activity>, nonce: u64) -> std::io::Result<bool> {
    send(p, 1, &message(a, nonce))?;
    // Read answers up to ours, so they don't pile up.
    for _ in 0..20 {
        match receive(p) {
            Ok((1, v)) if v["nonce"].as_str() == Some(nonce.to_string().as_str()) => {
                return Ok(v["evt"] != "ERROR")
            }
            Ok((2, _)) => return Err(std::io::ErrorKind::ConnectionAborted.into()),
            Ok((3, v)) => send(p, 4, &v)?,
            Ok(_) => {}
            // Some clients don't answer; that is fine.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(true)
            }
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    const ID: &str = "123456789012345678";

    fn activity(title: &str) -> Activity {
        Activity {
            title: title.into(),
            channel: "Pine & Paper".into(),
            start: Some(1000),
            end: Some(1600),
            picture: "https://i.ytimg.com/vi/x/mqdefault.jpg".into(),
            face: "https://yt3.ggpht.com/abc=s88".into(),
            link: "https://redirect.invidious.io/watch?v=x".into(),
            channel_link: "https://redirect.invidious.io/channel/y".into(),
        }
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ht-discord-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("app/dev.vencord.Vesktop")).unwrap();
        d
    }

    /// Never the real Discord: a stand-in that answers the way it does.
    #[test]
    fn shows_and_clears_through_vesktops_socket() {
        let dir = folder("show");
        let l = UnixListener::bind(dir.join("app/dev.vencord.Vesktop/discord-ipc-0")).unwrap();
        let (first, arrived) = channel();
        let server = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let (op, hello) = receive(&mut c).unwrap();
            assert_eq!((op, hello["client_id"].as_str()), (0, Some(ID)));
            let ready =
                json!({"cmd": "DISPATCH", "evt": "READY", "data": {"user": {"username": "sam"}}});
            send(&mut c, 1, &ready).unwrap();
            let mut got = Vec::new();
            while let Ok((_, v)) = receive(&mut c) {
                let _ = send(
                    &mut c,
                    1,
                    &json!({"cmd": "SET_ACTIVITY", "nonce": v["nonce"]}),
                );
                got.push(v["args"]["activity"].clone());
                let _ = first.send(());
            }
            got
        });
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::Waiting));
        let (s, places) = (state.clone(), places_in(std::slice::from_ref(&dir)));
        // Both are there before anybody looks, so only the second counts.
        tx.send(Some(activity("First"))).unwrap();
        tx.send(Some(activity("Second"))).unwrap();
        let worker = std::thread::spawn(move || run(&rx, ID, &s, &places));
        arrived.recv_timeout(Duration::from_secs(20)).unwrap();
        drop(tx);
        worker.join().unwrap();
        let got = server.join().unwrap();
        assert_eq!(*state.lock(), State::On("sam".into()));
        assert_eq!(
            got.len(),
            2,
            "one note for the last video, one to take it off: {got:?}"
        );
        assert_eq!(got[0]["details"], "Second");
        assert_eq!(got[0]["type"], 3);
        assert_eq!(
            got[0]["timestamps"],
            json!({"start": 1_000_000, "end": 1_600_000})
        );
        assert_eq!(got[0]["state"], "Pine & Paper");
        assert_eq!(
            got[0]["assets"]["small_image"],
            "https://yt3.ggpht.com/abc=s88"
        );
        assert_eq!(
            got[0]["buttons"][0]["url"],
            "https://redirect.invidious.io/watch?v=x"
        );
        assert!(got[1].is_null());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A client that doesn't know the newer details still gets the title.
    #[test]
    fn what_a_client_refuses_is_left_out() {
        let dir = folder("plain");
        let l = UnixListener::bind(dir.join("discord-ipc-0")).unwrap();
        let server = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            receive(&mut c).unwrap();
            send(
                &mut c,
                1,
                &json!({"evt": "READY", "data": {"user": {"username": "sam"}}}),
            )
            .unwrap();
            let (_, a) = receive(&mut c).unwrap();
            send(&mut c, 1, &json!({"evt": "ERROR", "nonce": a["nonce"]})).unwrap();
            let (_, b) = receive(&mut c).unwrap();
            send(&mut c, 1, &json!({"evt": null, "nonce": b["nonce"]})).unwrap();
            b["args"]["activity"].clone()
        });
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::Waiting));
        let places = places_in(std::slice::from_ref(&dir));
        let worker = std::thread::spawn(move || run(&rx, ID, &state, &places));
        tx.send(Some(activity("First"))).unwrap();
        let got = server.join().unwrap();
        assert_eq!(got.as_object().unwrap().len(), 4, "only the title: {got}");
        assert_eq!(got["details"], "First");
        drop(tx);
        worker.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_what_is_switched_on_is_told_and_never_the_own_server() {
        let plain = message(
            Some(&Activity {
                title: "T1".into(),
                ..Default::default()
            }),
            1,
        );
        assert_eq!(plain["args"]["activity"].as_object().unwrap().len(), 4);
        let faced = Activity {
            picture: String::new(),
            ..activity("T1")
        };
        let m = message(Some(&faced), 1);
        assert_eq!(
            m["args"]["activity"]["assets"],
            json!({"large_image": faced.face})
        );
        assert_eq!(
            public_face("http://192.168.1.5:3000/ggpht/ab-c=s88"),
            "https://yt3.ggpht.com/ab-c=s88"
        );
        assert_eq!(
            public_face("https://yt3.ggpht.com/ab"),
            "https://yt3.ggpht.com/ab"
        );
        assert_eq!(public_face("http://192.168.1.5:3000/other/ab"), "");
        let later = Activity {
            start: Some(1002),
            end: Some(1602),
            ..activity("T1")
        };
        assert!(activity("T1").same(&later));
        assert!(!activity("T1").same(&Activity {
            start: Some(1010),
            ..later
        }));
    }

    /// Settings as 0.2.0 wrote them, and what it told Discord with them.
    #[test]
    fn an_update_tells_no_more_than_before() {
        let v = Video {
            id: "demo0000001".into(),
            title: "Why old bridges hum in the wind".into(),
            author: "Field Notes Daily".into(),
            author_id: "UCfieldnotes".into(),
            avatar: "https://yt3.ggpht.com/abc".into(),
            length: 600,
            ..Default::default()
        };
        let read = |on: bool, id: &str, title: bool, link: bool| {
            let old = json!({
                "discord": on, "discord_app": id, "discord_title": title, "discord_link": link,
            });
            Settings::read(&old.to_string()).0
        };
        // Title off: only that a video is playing and how far it is, with or without the link.
        for link in [true, false] {
            let st = read(true, ID, false, link);
            assert!(st.discord);
            let a = Activity::about(&v, &st, 60.0, 600.0, &v.avatar);
            let told = message(Some(&a), 1).to_string();
            assert_eq!(a.title, "A video");
            assert!(a.start.is_some() && a.end.is_some());
            for secret in ["bridges", "Field", "demo0000001", "fieldnotes", "ggpht"] {
                assert!(!told.contains(secret), "{secret} in {told}");
            }
        }
        // Title on: as before. The link only if it was wanted.
        let a = Activity::about(&v, &read(true, ID, true, false), 60.0, 600.0, "");
        assert_eq!((a.title.as_str(), a.link.as_str()), (v.title.as_str(), ""));
        // Turned on without an ID nothing was shown, so nothing is now.
        assert!(!read(true, "", true, true).discord);
        assert!(!read(true, "12", false, true).discord);
        // Turned on since then, it stays on without one.
        let now = Settings {
            discord: true,
            ..Default::default()
        };
        let again = Settings::read(&serde_json::to_string(&now).unwrap()).0;
        assert!(again.discord && again.discord_title);
    }

    #[test]
    fn a_wrong_id_is_reported() {
        let dir = folder("refuse");
        let l = UnixListener::bind(dir.join("discord-ipc-3")).unwrap();
        let server = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            receive(&mut c).unwrap();
            send(
                &mut c,
                2,
                &json!({"code": 4000, "message": "Invalid Client ID"}),
            )
            .unwrap();
        });
        let r = connect(&places_in(std::slice::from_ref(&dir)), ID).unwrap();
        assert_eq!(r.err().as_deref(), Some("Invalid Client ID"));
        server.join().unwrap();
        assert!(connect(&places_in(&[dir.join("nothing")]), ID).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_fits_what_discord_takes() {
        assert_eq!(fit("A").chars().count(), 2);
        assert_eq!(fit(&"x".repeat(500)).len(), 128);
        assert!(is_app_id(ID) && !is_app_id("12a") && !is_app_id(""));
        assert!(is_app_id(app_id("")), "the one built in");
        assert_eq!(app_id(ID), ID);
    }

    #[test]
    fn an_absurd_length_is_no_trouble() {
        let st = Settings {
            discord_time: true,
            ..Default::default()
        };
        let v = Video::default();
        for (pos, dur) in [(0.0, 1e300), (1e300, 1e300), (f64::MIN, f64::MAX)] {
            let a = Activity::about(&v, &st, pos, dur, "");
            assert!(message(Some(&a), 1)["args"]["activity"]["timestamps"]["end"].is_i64());
            assert!(a.same(&a.clone()));
        }
        // From one end of time to the other.
        let [early, late] = [f64::MAX, f64::MIN].map(|pos| Activity::about(&v, &st, pos, 1.0, ""));
        assert!(!early.same(&late));
    }
}
