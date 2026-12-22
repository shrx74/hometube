//! Shows on Discord what is being watched, through the socket the Discord app opens on this
//! computer. Vesktop, Vencord and other clients open the same one. Off unless turned on.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where people make their own application, which Discord needs to know what to call this.
pub const PORTAL: &str = "https://discord.com/developers/applications";

/// Discord takes about one change every four seconds.
const PACE: Duration = Duration::from_secs(4);
const LOOK_AGAIN: Duration = Duration::from_secs(20);

/// What friends get to see.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Activity {
    pub title: String,
    pub channel: String,
    /// When the video began and will end, in seconds since 1970; nothing for livestreams' end.
    pub start: i64,
    pub end: Option<i64>,
    pub picture: String,
    pub link: String,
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
        self.state.lock().unwrap().clone()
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
        // The clock wobbles a little; only a jump is worth telling.
        let same = match (&self.shown, &now) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                (a.start - b.start).abs() <= 3
                    && a.end.is_some() == b.end.is_some()
                    && a.end.zip(b.end).is_none_or(|(x, y)| (x - y).abs() <= 3)
                    && Activity { start: b.start, end: b.end, ..a.clone() } == *b
            }
            _ => false,
        };
        if same {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(now.clone());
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
    std::fs::OpenOptions::new().read(true).write(true).open(path).ok()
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
            // 3 is "Watching".
            "type": 3,
            "details": fit(&a.title),
            "timestamps": {"start": a.start},
            "instance": false,
        });
        if let Some(end) = a.end {
            v["timestamps"]["end"] = json!(end);
        }
        if !a.channel.is_empty() {
            v["state"] = json!(fit(&a.channel));
        }
        if !a.picture.is_empty() {
            v["assets"] = json!({"large_image": a.picture, "large_text": fit(&a.title)});
        }
        if !a.link.is_empty() {
            v["buttons"] = json!([{"label": "Watch on YouTube", "url": a.link}]);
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
    let say = |s: State| *state.lock().unwrap() = s;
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
        match tell(p, wanted.as_ref(), nonce) {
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
        let _ = send(p, 1, &message(None, nonce + 1));
    }
}

fn tell(p: &mut Pipe, a: Option<&Activity>, nonce: u64) -> std::io::Result<()> {
    send(p, 1, &message(a, nonce))?;
    // Read answers up to ours, so they don't pile up.
    for _ in 0..20 {
        match receive(p) {
            Ok((1, v)) if v["nonce"].as_str() == Some(nonce.to_string().as_str()) => return Ok(()),
            Ok((2, _)) => return Err(std::io::ErrorKind::ConnectionAborted.into()),
            Ok((3, v)) => send(p, 4, &v)?,
            Ok(_) => {}
            // Some clients don't answer; that is fine.
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                return Ok(())
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    const ID: &str = "123456789012345678";

    fn activity(title: &str) -> Activity {
        Activity {
            title: title.into(),
            channel: "Pine & Paper".into(),
            start: 1000,
            end: Some(1600),
            picture: "https://i.ytimg.com/vi/x/mqdefault.jpg".into(),
            link: "https://www.youtube.com/watch?v=x".into(),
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
        let server = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let (op, hello) = receive(&mut c).unwrap();
            assert_eq!((op, hello["client_id"].as_str()), (0, Some(ID)));
            let ready = json!({"cmd": "DISPATCH", "evt": "READY", "data": {"user": {"username": "sam"}}});
            send(&mut c, 1, &ready).unwrap();
            let mut got = Vec::new();
            while let Ok((_, v)) = receive(&mut c) {
                let _ = send(&mut c, 1, &json!({"cmd": "SET_ACTIVITY", "nonce": v["nonce"]}));
                got.push(v["args"]["activity"].clone());
            }
            got
        });
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::Waiting));
        let (s, places) = (state.clone(), places_in(std::slice::from_ref(&dir)));
        let worker = std::thread::spawn(move || run(&rx, ID, &s, &places));
        tx.send(Some(activity("First"))).unwrap();
        tx.send(Some(activity("Second"))).unwrap();
        for _ in 0..100 {
            if matches!(*state.lock().unwrap(), State::On(_)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(100));
        drop(tx);
        worker.join().unwrap();
        let got = server.join().unwrap();
        assert_eq!(*state.lock().unwrap(), State::On("sam".into()));
        assert_eq!(got.len(), 2, "one note for the last video, one to take it off: {got:?}");
        assert_eq!(got[0]["details"], "Second");
        assert_eq!(got[0]["type"], 3);
        assert_eq!(got[0]["timestamps"], json!({"start": 1000, "end": 1600}));
        assert!(got[1].is_null());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_id_is_reported() {
        let dir = folder("refuse");
        let l = UnixListener::bind(dir.join("discord-ipc-3")).unwrap();
        let server = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            receive(&mut c).unwrap();
            send(&mut c, 2, &json!({"code": 4000, "message": "Invalid Client ID"})).unwrap();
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
    }
}
