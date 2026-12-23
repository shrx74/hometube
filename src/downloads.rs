//! Downloads: getting yt-dlp, the queue that runs it, and the folder of finished files.
//!
//! A download is made in a hidden work folder inside the chosen one and moved out only when it
//! is complete, so half a video never shows up among the finished ones.

use crate::api::{Caption, Details, Quality, Video};
use crate::sponsor::{KINDS, SKIP};
use crate::store::Settings;
use crate::util::now;
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Ids of videos that are files on this computer start with this, then the full path.
pub const FILE: &str = "file:";
/// Where the app keeps what it knows about the files, inside the download folder.
const HIDDEN: &str = ".hometube";
const VIDEO_KINDS: [&str; 9] = [
    "mp4", "mkv", "webm", "mov", "avi", "m4v", "ts", "flv", "mpg",
];
const AUDIO_KINDS: [&str; 8] = ["mp3", "m4a", "opus", "flac", "wav", "ogg", "aac", "oga"];
const FRESH: Duration = Duration::from_secs(7 * 24 * 3600);

// ---------------------------------------------------------------- options

/// Everything that can be chosen for a download.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DlOptions {
    pub audio_only: bool,
    /// Tallest picture wanted; 0 is the best there is.
    pub height: i64,
    pub cap_30: bool,
    /// "", "h264", "vp9" or "av01".
    pub codec: String,
    /// "mp4", "mkv" or "webm".
    pub container: String,
    /// "original", "mp3", "m4a", "opus", "flac" or "wav".
    pub audio_format: String,
    /// In kbit/s; 0 is the best.
    pub audio_rate: u32,
    /// Such as "es"; empty is the video's own language.
    pub audio_lang: String,
    pub subs: bool,
    /// Such as "en, fr", or "all".
    pub sub_langs: String,
    pub sub_auto: bool,
    pub sub_embed: bool,
    pub cover: bool,
    pub meta: bool,
    pub chapters: bool,
    /// 0 leaves segments alone, 1 marks them as chapters, 2 cuts them out.
    pub sponsor: u8,
    pub exact_cuts: bool,
    /// 0 title, 1 channel and title, 2 date and title.
    pub naming: u8,
    pub channel_folder: bool,
    pub playlist_folder: bool,
    // Only for one download, never remembered.
    #[serde(skip)]
    pub from: String,
    #[serde(skip)]
    pub to: String,
    #[serde(skip)]
    pub exact: String,
}

impl Default for DlOptions {
    fn default() -> Self {
        Self {
            audio_only: false,
            height: 1080,
            cap_30: false,
            codec: String::new(),
            container: "mp4".into(),
            audio_format: "mp3".into(),
            audio_rate: 0,
            audio_lang: String::new(),
            subs: false,
            sub_langs: "en".into(),
            sub_auto: true,
            sub_embed: true,
            cover: true,
            meta: true,
            chapters: true,
            sponsor: 0,
            exact_cuts: true,
            naming: 0,
            channel_folder: false,
            playlist_folder: true,
            from: String::new(),
            to: String::new(),
            exact: String::new(),
        }
    }
}

impl DlOptions {
    /// "0:10" to "1:30", or what is wrong with it.
    pub fn clip(&self) -> Result<Option<(f64, Option<f64>)>, String> {
        let read = |s: &str, name: &str| match s.trim() {
            "" => Ok(None),
            t => t
                .parse::<f64>()
                .ok()
                .filter(|n| *n >= 0.0 && n.is_finite())
                .or_else(|| crate::api::parse_clock(t))
                .map(Some)
                .ok_or(format!("The {name} time should look like 1:30.")),
        };
        let (from, to) = (read(&self.from, "start")?, read(&self.to, "end")?);
        if from.is_none() && to.is_none() {
            return Ok(None);
        }
        let a = from.unwrap_or(0.0);
        if to.is_some_and(|b| b <= a) {
            return Err("The end has to come after the start.".into());
        }
        Ok(Some((a, to)))
    }

    /// A few words for the list of running downloads.
    pub fn label(&self) -> String {
        if !self.exact.is_empty() {
            return format!("Stream {}", self.exact);
        }
        if self.audio_only {
            return match self.audio_format.as_str() {
                "original" => "Audio".into(),
                f => f.to_uppercase(),
            };
        }
        let q = match self.height {
            0 => "Best quality".into(),
            h => format!("{h}p"),
        };
        format!("{q} {}", self.container.to_uppercase())
    }
}

/// Settings of the queue as a whole, copied from the person's settings when they change.
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub at_once: usize,
    /// In KB/s; 0 is no limit.
    pub limit: u32,
    pub proxy: String,
    pub browser: String,
    pub sponsor_api: String,
    pub cut: Vec<String>,
    pub auto_update_tools: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            at_once: 0,
            limit: 0,
            proxy: String::new(),
            browser: String::new(),
            sponsor_api: String::new(),
            cut: Vec::new(),
            auto_update_tools: true,
        }
    }
}

impl Rules {
    pub fn of(s: &Settings) -> Self {
        Self {
            at_once: s.dl_at_once.clamp(1, 5),
            limit: s.dl_limit,
            proxy: s.proxy.trim().into(),
            browser: s.dl_browser.clone(),
            sponsor_api: s.sponsor_server.trim_end_matches('/').into(),
            cut: KINDS
                .iter()
                .enumerate()
                .filter(|(i, k)| {
                    s.sponsor_mode(*i) == SKIP
                        && !matches!(k.key, "poi_highlight" | "chapter" | "exclusive_access")
                })
                .map(|(_, k)| k.key.to_string())
                .collect(),
            auto_update_tools: s.auto_update_tools,
        }
    }
}

fn sub_pattern(langs: &str) -> String {
    let langs: Vec<String> = langs
        .split([',', ' '])
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect();
    if langs.is_empty() || langs.iter().any(|l| l.eq_ignore_ascii_case("all")) {
        return "all,-live_chat".into();
    }
    langs
        .iter()
        .map(|l| {
            if l.contains('-') || l.contains('*') {
                l.clone()
            } else {
                // Regional kinds and the original automatic ones, but not machine translations.
                format!("{l}(-orig|-[A-Z][A-Z])?")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// How yt-dlp is told to reach the internet, wherever it is started. It leaves parts of videos,
/// livestreams and some that come in pieces to ffmpeg, which goes around every proxy but a plain
/// HTTP one. So it gets the app's own, which leads to the real one. That also keeps the real
/// one's password out of the list of programs, which others on the computer can read. A proxy
/// that can't be used is an error: yt-dlp must not start then.
fn way_out(proxy: &str) -> Result<Vec<String>, String> {
    Ok(match crate::net::for_ffmpeg(proxy)? {
        Some(p) => vec!["--proxy".into(), p],
        None => Vec::new(),
    })
}

/// The yt-dlp options for a download. `ffmpeg` says whether joining and converting is possible.
/// Files go to the folder yt-dlp is started in. Naming that folder here wouldn't do: yt-dlp cleans
/// the names of folders it is told, so "My: videos" would become another one.
fn arguments(o: &DlOptions, r: &Rules, ffmpeg: bool) -> Result<Vec<String>, String> {
    let mut a: Vec<String> = Vec::new();
    let mut add = |x: &[&str]| a.extend(x.iter().map(|s| s.to_string()));
    let lang = o.audio_lang.trim();
    let lang_ok = !lang.is_empty() && lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let clip = o.clip()?;
    if clip.is_some() && !ffmpeg {
        return Err("Saving a part of a video needs ffmpeg, which isn't installed.".into());
    }
    if !o.exact.is_empty() {
        add(&["-f", &o.exact]);
        if !o.audio_only && ffmpeg {
            add(&["--merge-output-format", &format!("{}/mkv", o.container)]);
        }
    } else if o.audio_only {
        let f = if lang_ok {
            format!("ba[language^={lang}]/ba/b")
        } else {
            "ba/b".into()
        };
        add(&["-f", &f]);
        if o.audio_format == "m4a" {
            add(&["-S", "lang,acodec:aac"]);
        }
        if ffmpeg {
            let f = match o.audio_format.as_str() {
                "original" => "best",
                f => f,
            };
            let rate = match o.audio_rate {
                0 => "0".into(),
                n => format!("{n}K"),
            };
            add(&["-x", "--audio-format", f, "--audio-quality", &rate]);
        }
    } else {
        let mut f = String::new();
        if ffmpeg {
            if o.container == "webm" {
                if lang_ok {
                    f += &format!("bv*[ext=webm]+ba[ext=webm][language^={lang}]/");
                }
                f += "bv*[ext=webm]+ba[ext=webm]/";
            }
            if lang_ok {
                f += &format!("bv*+ba[language^={lang}]/");
            }
            f += "bv*+ba/";
        }
        f += "b";
        add(&["-f", &f]);
        // Leading entries weigh most. A codec that was asked for goes before the size, since
        // it is usually asked for because a device can't play the others.
        let mut sort = Vec::new();
        if !lang_ok {
            sort.push("lang".to_string());
        }
        if !o.codec.is_empty() {
            sort.push(format!("vcodec:{}", o.codec));
        }
        sort.push(match o.height {
            0 => "res".into(),
            h => format!("res:{h}"),
        });
        sort.push(if o.cap_30 { "fps:30" } else { "fps" }.into());
        if o.codec.is_empty() && o.container == "mp4" {
            sort.push("vcodec:h264".into());
        }
        if o.container == "mp4" {
            sort.push("acodec:aac".into());
        }
        add(&["-S", &sort.join(",")]);
        if ffmpeg {
            add(&[
                "--merge-output-format",
                &match o.container.as_str() {
                    "mkv" => "mkv".into(),
                    c => format!("{c}/mkv"),
                },
            ]);
            if o.container != "webm" {
                add(&["--remux-video", &o.container]);
            }
        }
    }
    if o.subs {
        add(&["--write-subs", "--sub-langs", &sub_pattern(&o.sub_langs)]);
        if o.sub_auto && !o.sub_langs.to_lowercase().contains("all") {
            add(&["--write-auto-subs"]);
        }
        if ffmpeg {
            add(&["--convert-subs", "srt"]);
            if o.sub_embed && !o.audio_only {
                add(&["--embed-subs"]);
            }
        }
    }
    if ffmpeg {
        // WAV has no place for a picture.
        if o.cover && !(o.audio_only && o.audio_format == "wav") {
            add(&["--embed-thumbnail"]);
        }
        if o.meta {
            add(&["--embed-metadata"]);
        }
        add(&[if o.chapters {
            "--embed-chapters"
        } else {
            "--no-embed-chapters"
        }]);
        if o.sponsor > 0 && clip.is_none() {
            add(&["--sponsorblock-api", &r.sponsor_api]);
            if o.sponsor == 1 {
                add(&["--sponsorblock-mark", "all", "--embed-chapters"]);
            } else if !r.cut.is_empty() {
                add(&["--sponsorblock-remove", &r.cut.join(",")]);
            }
        }
    }
    let mut suffix = String::new();
    if let Some((from, to)) = clip {
        let to = to.map(|t| t.to_string()).unwrap_or("inf".into());
        add(&["--download-sections", &format!("*{from}-{to}")]);
        if o.exact_cuts {
            add(&["--force-keyframes-at-cuts"]);
        }
        suffix = format!(" (part {from}-{to})");
    }
    if r.limit > 0 {
        add(&["--limit-rate", &format!("{}K", r.limit)]);
    }
    for x in way_out(&r.proxy)? {
        add(&[&x]);
    }
    if !r.browser.is_empty() {
        add(&["--cookies-from-browser", &r.browser]);
    }
    let name = match o.naming {
        1 => "%(channel,uploader|Unknown).50B - %(title).120B",
        2 => "%(upload_date>%Y-%m-%d|0000)s - %(title).140B",
        _ => "%(title).150B",
    };
    let folder = if o.channel_folder {
        "%(channel,uploader|Unknown).80B/"
    } else {
        ""
    };
    add(&[
        "--output",
        &format!("{folder}{name}{suffix}.%(ext)s"),
        "--write-thumbnail",
        "--output",
        "thumbnail:cover/%(id)s.%(ext)s",
        "--windows-filenames",
        "--concurrent-fragments",
        "4",
        // Otherwise a piece that can't be had is left out without a word.
        "--abort-on-unavailable-fragments",
        // yt-dlp keeps ffmpeg silent, but `left_out` has to hear of the pieces it can't have.
        "--downloader-args",
        "ffmpeg:-loglevel warning",
    ]);
    Ok(a)
}

// ---------------------------------------------------------------- the helper program

/// Finds a program the way a terminal would.
pub fn find_program(name: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    let found = dirs
        .into_iter()
        .map(|d| d.join(&exe))
        .find(|p| p.is_file())?;
    // From the root, as programs are also started in other folders.
    std::path::absolute(found).ok()
}

pub fn has_ffmpeg() -> bool {
    find_program("ffmpeg").is_some()
}

/// A command that doesn't open a console window of its own on Windows.
pub fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    crate::net::with_exceptions(&mut c);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

/// Our own copy of yt-dlp, checked against the sums its makers publish.
#[derive(Clone)]
struct Tools {
    dir: PathBuf,
    /// Held while tools are fetched. Remembers when an update last failed.
    busy: Arc<Mutex<Option<Instant>>>,
}

pub(crate) fn fetch_bytes(url: &str, proxy: &str) -> Result<Vec<u8>, String> {
    // Only ever asks GitHub, so the switches about YouTube have no say in it.
    let rule = crate::net::Rule {
        proxy: proxy.into(),
        youtube: false,
    };
    let patience = crate::net::Patience {
        connect: Duration::from_secs(10),
        whole: Some(Duration::from_secs(900)),
        ..Default::default()
    };
    let failed = |e: String| format!("The downloader couldn't be fetched: {e}");
    let mut resp = crate::net::Client::new(&rule, patience)
        .get(url, &[], None)
        .map_err(failed)?;
    if !resp.status().is_success() {
        return Err(failed(format!("the answer was {}", resp.status())));
    }
    let body = resp.body_mut().with_config().limit(200 << 20);
    body.read_to_vec().map_err(|e| failed(e.to_string()))
}

/// The file for this computer in yt-dlp's list of releases.
fn ytdlp_asset() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "yt-dlp_linux",
        ("linux", "aarch64") => "yt-dlp_linux_aarch64",
        ("macos", _) => "yt-dlp_macos",
        ("windows", "aarch64") => "yt-dlp_arm64.exe",
        ("windows", _) => "yt-dlp.exe",
        _ => return None,
    })
}

/// A small script engine, which yt-dlp needs to understand YouTube's player.
fn qjs_asset() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "qjs-linux-x86_64",
        ("linux", "aarch64") => "qjs-linux-aarch64",
        ("macos", "x86_64") => "qjs-darwin-x86_64",
        ("macos", _) => "qjs-darwin-arm64",
        ("windows", _) => "qjs-windows-x86_64.exe",
        _ => return None,
    })
}

struct Ready {
    program: PathBuf,
    runtimes: Vec<String>,
}

impl Tools {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.into()
        })
    }

    fn version(&self) -> Option<String> {
        self.path("yt-dlp").is_file().then(|| {
            fs::read_to_string(self.dir.join("yt-dlp.version"))
                .unwrap_or_default()
                .trim()
                .to_string()
        })
    }

    fn install(&self, repo: &str, asset: &str, name: &str, proxy: &str) -> Result<String, String> {
        let url = format!("https://api.github.com/repos/{repo}/releases/latest");
        let info: Value =
            serde_json::from_slice(&fetch_bytes(&url, proxy)?).map_err(|e| e.to_string())?;
        let tag = info["tag_name"].as_str().unwrap_or("").to_string();
        let vfile = self.dir.join(format!("{name}.version"));
        let target = self.path(name);
        if target.is_file() && fs::read_to_string(&vfile).is_ok_and(|v| v.trim() == tag) {
            // Already the newest; remember that we looked.
            let _ = fs::write(&vfile, &tag);
            return Ok(tag);
        }
        let file = info["assets"]
            .as_array()
            .and_then(|l| l.iter().find(|a| a["name"] == asset))
            .ok_or("The downloader has no version for this computer.")?;
        let sum = file["digest"]
            .as_str()
            .and_then(|d| d.strip_prefix("sha256:"))
            .ok_or("The downloader came without a checksum, so it wasn't used.")?;
        let from = file["browser_download_url"].as_str().unwrap_or("");
        let bytes = fetch_bytes(from, proxy)?;
        let got: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if got != sum {
            return Err("The downloader arrived damaged. Try again.".into());
        }
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let part = self.dir.join(format!("{name}.new"));
        fs::write(&part, &bytes).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&part, fs::Permissions::from_mode(0o755));
        }
        fs::rename(&part, &target).map_err(|e| format!("The downloader is in use: {e}"))?;
        let _ = fs::write(&vfile, &tag);
        Ok(tag)
    }

    fn update(&self, proxy: &str) -> Result<String, String> {
        let _one = self.busy.lock().unwrap();
        self.update_locked(proxy)
    }

    fn update_locked(&self, proxy: &str) -> Result<String, String> {
        let asset = ytdlp_asset().ok_or("The downloader has no version for this computer.")?;
        self.install("yt-dlp/yt-dlp", asset, "yt-dlp", proxy)
    }

    /// Makes sure yt-dlp is there and, when `auto_update` is enabled, not older than a week.
    fn ready(&self, proxy: &str, auto_update: bool) -> Result<Ready, String> {
        let mut failed = self.busy.lock().unwrap();
        let own = self.path("yt-dlp");
        let fresh = |f: &Path| {
            fs::metadata(f)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|e| e < FRESH))
        };
        let mut program = own.clone();
        if !own.is_file() {
            if !auto_update {
                program = find_program("yt-dlp").ok_or_else(|| {
                    "yt-dlp isn't installed and automatic tool updates are off in Advanced settings."
                        .to_string()
                })?;
            } else if let Err(e) = self.update_locked(proxy) {
                program = find_program("yt-dlp").ok_or(e)?;
            }
        } else if auto_update
            && !fresh(&self.dir.join("yt-dlp.version"))
            // Offline or blocked: don't make every video wait for another try.
            && failed.is_none_or(|t| t.elapsed() > Duration::from_secs(3600))
        {
            // An older one still works, so not reaching the internet is no reason to stop.
            *failed = self.update_locked(proxy).err().map(|_| Instant::now());
        }
        let mut runtimes: Vec<String> = ["deno", "node", "bun"]
            .into_iter()
            .filter_map(|n| Some(format!("{n}:{}", find_program(n)?.display())))
            .collect();
        if runtimes.is_empty() {
            let qjs = self.path("qjs");
            if auto_update && !qjs.is_file() {
                if let Some(asset) = qjs_asset() {
                    let _ = self.install("quickjs-ng/quickjs", asset, "qjs", proxy);
                }
            }
            if qjs.is_file() {
                runtimes.push(format!("quickjs:{}", qjs.display()));
            }
        }
        Ok(Ready { program, runtimes })
    }
}

impl Ready {
    fn command(&self) -> Command {
        let mut c = quiet(&self.program);
        crate::net::without_exceptions(&mut c);
        c.args(["--ignore-config", "--encoding", "utf-8", "--no-js-runtimes"]);
        for r in &self.runtimes {
            c.args(["--js-runtimes", r]);
        }
        c.env("PYTHONIOENCODING", "utf-8").stdin(Stdio::null());
        c
    }
}

// ---------------------------------------------------------------- what a video offers

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stream {
    pub id: String,
    pub label: String,
    /// What to ask yt-dlp for.
    pub pick: String,
    pub audio: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub title: String,
    pub author: String,
    pub length: i64,
    /// Heights on offer, tallest first, with the likely size of the whole file.
    pub heights: Vec<(i64, u64)>,
    pub audio_size: u64,
    pub streams: Vec<Stream>,
    pub langs: Vec<String>,
}

fn size_of_format(f: &Value) -> u64 {
    f["filesize"]
        .as_f64()
        .or(f["filesize_approx"].as_f64())
        .unwrap_or(0.0) as u64
}

/// The "p" of a picture: its shorter side, so upright videos count like lying ones.
fn lines_of(v: &Value) -> Option<i64> {
    let h = v["height"].as_i64().filter(|h| *h > 0)?;
    Some(
        v["width"]
            .as_i64()
            .filter(|w| *w > 0)
            .map_or(h, |w| w.min(h)),
    )
}

pub fn read_probe(v: &Value) -> Probe {
    let none = Vec::new();
    let all = v["formats"].as_array().unwrap_or(&none);
    let has = |f: &Value, k: &str| f[k].as_str().is_some_and(|c| c != "none");
    // The plain files; the streamed twins of the same pictures only add noise.
    let plain = |f: &&Value| {
        f["protocol"]
            .as_str()
            .is_some_and(|p| p.starts_with("http"))
    };
    let short = |f: &Value, k: &str| {
        f[k].as_str()
            .unwrap_or("")
            .split('.')
            .next()
            .unwrap_or("")
            .to_string()
    };
    let audio_size = all
        .iter()
        .filter(plain)
        .filter(|f| has(f, "acodec") && !has(f, "vcodec"))
        .map(size_of_format)
        .max()
        .unwrap_or(0);
    let mut heights: Vec<(i64, u64)> = Vec::new();
    for f in all.iter().filter(|f| has(f, "vcodec")) {
        let Some(h) = lines_of(f) else { continue };
        let size = match size_of_format(f) {
            0 => 0,
            s if has(f, "acodec") => s,
            s => s.saturating_add(audio_size),
        };
        match heights.iter_mut().find(|x| x.0 == h) {
            Some(x) => x.1 = x.1.max(size),
            None => heights.push((h, size)),
        }
    }
    heights.sort_by_key(|h| std::cmp::Reverse(h.0));
    let mut streams: Vec<(i64, Stream)> = all
        .iter()
        .filter(plain)
        .filter(|f| has(f, "vcodec") || has(f, "acodec"))
        .map(|f| {
            let id = f["format_id"].as_str().unwrap_or("").to_string();
            let audio = !has(f, "vcodec");
            let mut parts = Vec::new();
            if audio {
                parts.push(format!("{:.0} kbps", f["tbr"].as_f64().unwrap_or(0.0)));
                parts.push(short(f, "acodec"));
                if let Some(l) = f["language"].as_str() {
                    parts.push(l.into());
                }
            } else {
                let fps = f["fps"].as_f64().unwrap_or(0.0);
                parts.push(format!("{}p{fps:.0}", lines_of(f).unwrap_or(0)));
                parts.push(short(f, "vcodec"));
                if has(f, "acodec") {
                    parts.push("with sound".into());
                }
                if let Some(d) = f["dynamic_range"].as_str().filter(|d| *d != "SDR") {
                    parts.push(d.into());
                }
            }
            parts.push(f["ext"].as_str().unwrap_or("").into());
            let size = size_of_format(f);
            if size > 0 {
                parts.push(bytes_text(size));
            }
            let pick = if audio || has(f, "acodec") {
                id.clone()
            } else {
                format!("{id}+ba/{id}")
            };
            let order = f["height"]
                .as_i64()
                .unwrap_or(0)
                .saturating_mul(100_000)
                .saturating_add(f["tbr"].as_f64().unwrap_or(0.0) as i64);
            (
                order,
                Stream {
                    label: parts.join(" · "),
                    id,
                    pick,
                    audio,
                },
            )
        })
        .collect();
    streams.sort_by_key(|s| std::cmp::Reverse(s.0));
    let mut langs: Vec<String> = v["subtitles"]
        .as_object()
        .map(|m| m.keys().filter(|k| *k != "live_chat").cloned().collect())
        .unwrap_or_default();
    langs.sort();
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Probe {
        title: s("title"),
        author: s("channel"),
        length: v["duration"].as_f64().unwrap_or(0.0) as i64,
        heights,
        audio_size,
        streams: streams.into_iter().map(|s| s.1).collect(),
        langs,
    }
}

pub fn bytes_text(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.2} GB", n / 1e9)
    } else if n >= 1e8 {
        format!("{:.0} MB", n / 1e6)
    } else if n >= 1e6 {
        format!("{:.1} MB", n / 1e6)
    } else {
        format!("{:.0} KB", (n / 1e3).ceil())
    }
}

/// yt-dlp's last words, in words that help.
fn friendly(err: &str) -> String {
    let low = err.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| low.contains(w));
    if has(&["confirm your age", "not a bot", "age-restricted"]) {
        return "YouTube wants a signed-in viewer for this one. In Settings, Downloads, choose the browser you're signed in with.".into();
    }
    if has(&["members-only", "join this channel"]) {
        return "This video is only for the channel's members.".into();
    }
    if has(&["private video"]) {
        return "This video is private.".into();
    }
    if has(&["no space left", "disk quota"]) {
        return "The disk is full. Make some room, then try again.".into();
    }
    if has(&["permission denied", "read-only file system"]) {
        return "The download folder can't be written to. Choose another one in Settings.".into();
    }
    if has(&[
        "getaddrinfo",
        "name resolution",
        "name or service not known",
        "network is unreachable",
        "timed out",
        "connection refused",
    ]) {
        return "The internet couldn't be reached. Check the connection, then try again.".into();
    }
    if has(&["requested format is not available"]) {
        return "The chosen quality isn't available for this video. Pick another one.".into();
    }
    if has(&["cookies database", "could not copy", "failed to decrypt"]) {
        return "The browser's sign-in couldn't be read. Choose another browser in Settings, Downloads.".into();
    }
    if has(&["http error 403", "http error 429"]) {
        return "YouTube refused the download for now. Wait a little, then try again.".into();
    }
    // yt-dlp stops in one of several ways when a piece is missing.
    if has(&["unable to continue", "giving up after", ".part-frag"]) {
        return PIECE_MISSING.into();
    }
    let line = err.trim().trim_start_matches("ERROR:").trim();
    let line = match line.strip_prefix("[youtube]") {
        Some(rest) => rest.split_once(": ").map(|x| x.1).unwrap_or(rest).trim(),
        None => line,
    };
    if line.is_empty() {
        "The download stopped without saying why. Try again.".into()
    } else {
        line.chars().take(220).collect()
    }
}

// ---------------------------------------------------------------- the queue

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum State {
    Waiting,
    Running,
    Paused,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub video: Video,
    pub opts: DlOptions,
    /// The clip and exact stream, which the options themselves don't remember.
    once: [String; 3],
    /// The chosen download folder, and a playlist's own folder inside it.
    pub root: PathBuf,
    pub folder: String,
    pub state: State,
    #[serde(default)]
    pub batch_id: Option<u64>,
    #[serde(default)]
    pub index: Option<usize>,
    #[serde(default)]
    pub index_width: usize,
    #[serde(skip)]
    pub got: u64,
    #[serde(skip)]
    pub total: u64,
    #[serde(skip)]
    pub speed: f64,
    #[serde(skip)]
    pub eta: i64,
    #[serde(skip)]
    pub stage: String,
    #[serde(default)]
    pub error: String,
}

impl Job {
    pub fn part(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.got as f64 / self.total as f64).clamp(0.0, 1.0) as f32)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Batch {
    pub id: u64,
    pub title: String,
    pub folder: String,
    pub root: PathBuf,
    pub total: usize,
    pub done: usize,
    pub skipped: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatchSummary {
    pub queued: usize,
    pub skipped: usize,
}

#[derive(Default, Serialize, Deserialize)]
struct SavedQueue {
    jobs: Vec<Job>,
    #[serde(default)]
    batches: Vec<Batch>,
}

impl SavedQueue {
    /// Reads a saved list. An entry that makes no sense doesn't take the others with it; the
    /// answer's second half says whether all of it could be read.
    fn read(bytes: &[u8]) -> (Self, bool) {
        fn each<T: serde::de::DeserializeOwned>(list: &Value, whole: &mut bool) -> Vec<T> {
            let Some(list) = list.as_array() else {
                *whole = false;
                return Vec::new();
            };
            let read = list.iter().filter_map(|x| T::deserialize(x).ok());
            let read: Vec<T> = read.collect();
            *whole &= read.len() == list.len();
            read
        }
        let Ok(v) = serde_json::from_slice::<Value>(bytes) else {
            return (Self::default(), false);
        };
        let mut whole = true;
        // The first versions wrote only the downloads, without playlists.
        let jobs = each(if v.is_array() { &v } else { &v["jobs"] }, &mut whole);
        let batches = match &v["batches"] {
            Value::Null => Vec::new(),
            b => each(b, &mut whole),
        };
        (Self { jobs, batches }, whole)
    }
}

pub enum News {
    Done(String),
    Failed(String),
}

#[derive(Default)]
struct Queue {
    jobs: Vec<Job>,
    batches: Vec<Batch>,
    pids: HashMap<u64, u32>,
    /// Jobs with a worker thread, which may still be winding down after a pause.
    live: HashSet<u64>,
    rules: Rules,
    next: u64,
    news: VecDeque<News>,
}

#[derive(Clone)]
pub struct Downloads {
    q: Arc<Mutex<Queue>>,
    tools: Tools,
    /// Where the unfinished queue is remembered; nowhere during a check.
    memory: Option<PathBuf>,
    /// Held while the queue is written, so that two at once can't mix.
    saving: Arc<Mutex<()>>,
    ctx: Context,
    pub library: Library,
    /// Off in a check that wasn't given a folder of its own.
    pub allowed: bool,
    closing: Arc<AtomicBool>,
}

const MARK: char = '\u{1}';

impl Downloads {
    pub fn new(
        ctx: &Context,
        data_dir: &Path,
        rules: Rules,
        checking: bool,
        allowed: bool,
    ) -> Self {
        let dir = std::env::var_os("HOMETUBE_TOOLS")
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("tools"));
        // yt-dlp is started in another folder than the app.
        let dir = std::path::absolute(&dir).unwrap_or(dir);
        let memory = (!checking).then(|| data_dir.join("downloads.json"));
        let mut q = Queue {
            rules,
            next: 1,
            ..Default::default()
        };
        if let Some(m) = memory.as_ref().filter(|m| m.exists()) {
            let (saved, whole) = SavedQueue::read(&fs::read(m).unwrap_or_default());
            if !whole {
                // The next save replaces the list, so what couldn't be read is kept beside it.
                let copy = m.with_extension("json.damaged");
                let _ = fs::copy(m, &copy).or_else(|_| fs::rename(m, &copy).map(|_| 0));
            }
            q.jobs = saved.jobs;
            q.batches = saved.batches;
            for b in &q.batches {
                q.next = q.next.max(b.id + 1);
            }
            for j in &mut q.jobs {
                q.next = q.next.max(j.id + 1);
                [j.opts.from, j.opts.to, j.opts.exact] = j.once.clone();
                // Nothing downloads by itself after a restart; one press goes on.
                if j.state != State::Failed {
                    j.state = State::Paused;
                }
            }
        }
        Self {
            q: Arc::new(Mutex::new(q)),
            tools: Tools {
                dir,
                busy: Arc::default(),
            },
            memory,
            saving: Arc::default(),
            ctx: ctx.clone(),
            library: Library::new(ctx),
            allowed,
            closing: Arc::default(),
        }
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.q.lock().unwrap().jobs.clone()
    }

    pub fn batches(&self) -> Vec<Batch> {
        self.q.lock().unwrap().batches.clone()
    }

    /// The running, waiting or paused download of a video.
    pub fn job_for(&self, id: &str) -> Option<Job> {
        let q = self.q.lock().unwrap();
        q.jobs.iter().find(|j| j.video.id == id).cloned()
    }

    pub fn news(&self) -> Option<News> {
        self.q.lock().unwrap().news.pop_front()
    }

    pub fn set_rules(&self, rules: Rules) {
        self.q.lock().unwrap().rules = rules;
        self.pump();
    }

    pub fn version(&self) -> Option<String> {
        self.tools.version()
    }

    pub fn update_tool(&self) -> Result<String, String> {
        let proxy = self.q.lock().unwrap().rules.proxy.clone();
        self.tools.update(&proxy)
    }

    /// Asks what a video offers. Runs on a background thread.
    pub fn probe(&self, id: &str) -> Result<Probe, String> {
        if !crate::util::is_id(id) {
            return Err("That doesn't look like a valid video ID.".into());
        }
        let rules = self.q.lock().unwrap().rules.clone();
        let way = way_out(&rules.proxy)?;
        let tool = self.tools.ready(&rules.proxy, rules.auto_update_tools)?;
        let mut c = tool.command();
        c.args(way);
        c.args(["-J", "--no-playlist", "--no-warnings"]);
        if !rules.browser.is_empty() {
            c.args(["--cookies-from-browser", &rules.browser]);
        }
        let out = c
            .args(["--", &watch_url(id)])
            .output()
            .map_err(|e| format!("The downloader didn't start: {e}"))?;
        match serde_json::from_slice::<Value>(&out.stdout) {
            Ok(v) if v["formats"].is_array() => Ok(read_probe(&v)),
            _ => Err(friendly(last_error(&String::from_utf8_lossy(&out.stderr)))),
        }
    }

    /// Fetches full video or livestream details via yt-dlp as a fallback or live-stream resolver.
    pub fn fetch_ytdlp_details(&self, id: &str) -> Result<Details, String> {
        if !crate::util::is_id(id) {
            return Err("That doesn't look like a valid video ID.".into());
        }
        let rules = self.q.lock().unwrap().rules.clone();
        let way = way_out(&rules.proxy)?;
        let tool = self.tools.ready(&rules.proxy, rules.auto_update_tools)?;
        let mut c = tool.command();
        c.args(way);
        c.args([
            "-J",
            "--no-playlist",
            "--no-warnings",
            "--retries",
            "1",
            "--extractor-retries",
            "1",
        ]);
        let out = c
            .args(["--", &watch_url(id)])
            .output()
            .map_err(|e| format!("The downloader didn't start: {e}"))?;
        let stderr = String::from_utf8_lossy(&out.stderr);
        let json: Value =
            serde_json::from_slice(&out.stdout).map_err(|_| friendly(last_error(&stderr)))?;
        if !out.status.success() && !json["formats"].is_array() && json["manifest_url"].is_null() {
            return Err(friendly(last_error(&stderr)));
        }
        parse_ytdlp_details(&json, id)
    }

    /// Fetches a single subtitle language with yt-dlp into a temporary subdirectory of `cache_dir`.
    /// Never retries in a loop and refuses wildcards, lists, or flags in `lang`.
    pub fn fetch_subtitle_ytdlp(
        &self,
        id: &str,
        lang: &str,
        cache_dir: &Path,
    ) -> Result<PathBuf, String> {
        if !crate::util::is_id(id) {
            return Err("That doesn't look like a valid video ID.".into());
        }
        let lang = lang.trim();
        if lang.is_empty()
            || lang.len() > 16
            || !lang
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("That subtitle language isn't valid.".into());
        }
        let rules = self.q.lock().unwrap().rules.clone();
        let way = way_out(&rules.proxy)?;
        let temp_dir = cache_dir.join(format!(
            "tmp-{id}-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        fs::create_dir_all(&temp_dir)
            .map_err(|e| format!("Couldn't prepare a subtitle cache folder: {e}"))?;
        let tool = match self.tools.ready(&rules.proxy, rules.auto_update_tools) {
            Ok(t) => t,
            Err(e) => {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(e);
            }
        };
        let mut c = tool.command();
        c.args(way)
            .args([
                "--no-playlist",
                "--no-warnings",
                "--skip-download",
                "--retries",
                "0",
                "--extractor-retries",
                "0",
                "--fragment-retries",
                "0",
                "--write-subs",
                "--write-auto-subs",
                "--sub-langs",
                lang,
                "--sub-format",
                "srt/vtt/best",
                "-o",
                "%(id)s.%(ext)s",
            ])
            // Not as a part of "-o", as yt-dlp would change some folder names.
            .current_dir(&temp_dir);
        let out = match c.args(["--", &watch_url(id)]).output() {
            Ok(o) => o,
            Err(e) => {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(format!("The downloader didn't start: {e}"));
            }
        };
        let stderr = String::from_utf8_lossy(&out.stderr).to_lowercase();
        if stderr.contains("429") || stderr.contains("too many requests") {
            let _ = fs::remove_dir_all(&temp_dir);
            return Err(
                "YouTube rate-limited subtitle downloads (too many requests). Try again later."
                    .into(),
            );
        }
        let mut srt = None;
        let mut vtt = None;
        if let Ok(rd) = fs::read_dir(&temp_dir) {
            let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            paths.sort();
            for p in paths {
                if !p.is_file() {
                    continue;
                }
                match p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_lowercase())
                    .as_deref()
                {
                    Some("srt") if srt.is_none() => srt = Some(p),
                    Some("vtt") if vtt.is_none() => vtt = Some(p),
                    _ => {}
                }
            }
        }
        if let Some(found) = srt.or(vtt) {
            Ok(found)
        } else {
            let _ = fs::remove_dir_all(&temp_dir);
            Err("No subtitles were found for that language.".into())
        }
    }

    pub fn add(
        &self,
        video: Video,
        opts: DlOptions,
        root: PathBuf,
        folder: &str,
    ) -> Result<(), String> {
        if !crate::util::is_id(&video.id) {
            return Err("That doesn't look like a valid video ID.".into());
        }
        if !self.allowed {
            return Ok(());
        }
        {
            let mut q = self.q.lock().unwrap();
            let id = q.next;
            q.next += 1;
            q.jobs.push(Job {
                id,
                video,
                once: [opts.from.clone(), opts.to.clone(), opts.exact.clone()],
                opts,
                root,
                folder: clean_name(folder),
                state: State::Waiting,
                batch_id: None,
                index: None,
                index_width: 0,
                got: 0,
                total: 0,
                speed: 0.0,
                eta: 0,
                stage: String::new(),
                error: String::new(),
            });
        }
        self.remember();
        self.pump();
        Ok(())
    }

    pub fn add_batch(
        &self,
        videos: Vec<Video>,
        opts: DlOptions,
        root: PathBuf,
        title: &str,
        skip_existing: bool,
    ) -> Result<BatchSummary, String> {
        if !self.allowed {
            return Ok(BatchSummary::default());
        }
        let folder = if opts.playlist_folder && !title.trim().is_empty() {
            clean_name(title)
        } else {
            String::new()
        };
        let valid: Vec<Video> = videos
            .into_iter()
            .filter(|v| crate::util::is_id(&v.id))
            .collect();
        let total = valid.len();
        let index_width = total.to_string().len().max(2);
        let mut skipped = 0usize;
        let mut candidates = Vec::new();
        for (i, v) in valid.into_iter().enumerate() {
            let track_num = i + 1;
            if skip_existing && self.library.find_in_folder(&folder, &v.id).is_some() {
                skipped += 1;
                continue;
            }
            candidates.push((track_num, v));
        }
        let queued = {
            let mut q = self.q.lock().unwrap();
            let mut to_add = Vec::new();
            for (track_num, v) in candidates {
                if skip_existing
                    && q.jobs
                        .iter()
                        .any(|j| j.video.id == v.id && j.folder == folder)
                {
                    skipped += 1;
                    continue;
                }
                to_add.push((track_num, v));
            }
            if to_add.is_empty() {
                return Ok(BatchSummary { queued: 0, skipped });
            }
            let batch_id = q.next;
            q.next += 1;
            let queued = to_add.len();
            let batch_title = {
                let t = title.trim();
                if t.is_empty() {
                    "Playlist".to_string()
                } else {
                    t.to_string()
                }
            };
            q.batches.push(Batch {
                id: batch_id,
                title: batch_title,
                folder: folder.clone(),
                root: root.clone(),
                total,
                done: 0,
                skipped,
            });
            for (track_num, video) in to_add {
                let id = q.next;
                q.next += 1;
                q.jobs.push(Job {
                    id,
                    video,
                    once: [opts.from.clone(), opts.to.clone(), opts.exact.clone()],
                    opts: opts.clone(),
                    root: root.clone(),
                    folder: folder.clone(),
                    state: State::Waiting,
                    batch_id: Some(batch_id),
                    index: Some(track_num),
                    index_width,
                    got: 0,
                    total: 0,
                    speed: 0.0,
                    eta: 0,
                    stage: String::new(),
                    error: String::new(),
                });
            }
            queued
        };
        self.remember();
        self.pump();
        Ok(BatchSummary { queued, skipped })
    }

    pub fn pause_batch(&self, batch_id: u64) {
        let pids: Vec<u32> = {
            let mut q = self.q.lock().unwrap();
            let q = &mut *q;
            let mut pids = Vec::new();
            for j in &mut q.jobs {
                if j.batch_id == Some(batch_id)
                    && matches!(j.state, State::Waiting | State::Running)
                {
                    j.state = State::Paused;
                    j.speed = 0.0;
                    if let Some(p) = q.pids.get(&j.id).copied() {
                        pids.push(p);
                    }
                }
            }
            pids
        };
        for p in pids {
            stop(p, false);
        }
        self.remember();
        self.pump();
    }

    pub fn resume_batch(&self, batch_id: u64) {
        if !self.allowed {
            return;
        }
        {
            let mut q = self.q.lock().unwrap();
            for j in &mut q.jobs {
                if j.batch_id == Some(batch_id) && j.state == State::Paused {
                    j.state = State::Waiting;
                    j.error.clear();
                }
            }
        }
        self.remember();
        self.pump();
    }

    pub fn cancel_batch(&self, batch_id: u64) {
        let removed: Vec<(Option<u32>, Job, bool)> = {
            let mut q = self.q.lock().unwrap();
            let mut removed = Vec::new();
            let mut i = 0;
            while i < q.jobs.len() {
                if q.jobs[i].batch_id == Some(batch_id) {
                    let j = q.jobs.remove(i);
                    let pid = q.pids.get(&j.id).copied();
                    let live = q.live.contains(&j.id);
                    removed.push((pid, j, live));
                } else {
                    i += 1;
                }
            }
            q.batches.retain(|b| b.id != batch_id);
            removed
        };
        for (pid, job, live) in removed {
            if let Some(p) = pid {
                stop(p, false);
            }
            if !live {
                clear_work(&job);
            }
        }
        self.remember();
        self.pump();
    }

    pub fn pause(&self, id: u64) {
        let pid = {
            let mut q = self.q.lock().unwrap();
            if let Some(j) = q.jobs.iter_mut().find(|j| j.id == id) {
                j.state = State::Paused;
                j.speed = 0.0;
            }
            q.pids.get(&id).copied()
        };
        if let Some(p) = pid {
            stop(p, false);
        }
        self.remember();
        self.pump();
    }

    pub fn resume(&self, id: u64) {
        if !self.allowed {
            return;
        }
        if let Some(j) = self.q.lock().unwrap().jobs.iter_mut().find(|j| j.id == id) {
            if j.state != State::Running {
                j.state = State::Waiting;
                j.error.clear();
            }
        }
        self.remember();
        self.pump();
    }

    /// Stops a download and clears away what there was of it.
    pub fn cancel(&self, id: u64) {
        let (pid, job, live) = {
            let mut q = self.q.lock().unwrap();
            let at = q.jobs.iter().position(|j| j.id == id);
            let job = at.map(|i| q.jobs.remove(i));
            if let Some(bid) = job.as_ref().and_then(|j| j.batch_id) {
                if !q.jobs.iter().any(|j| j.batch_id == Some(bid)) {
                    q.batches.retain(|b| b.id != bid);
                }
            }
            (q.pids.get(&id).copied(), job, q.live.contains(&id))
        };
        if let Some(p) = pid {
            stop(p, false);
        }
        // A worker that is still winding down clears its own folder.
        if let Some(j) = job.filter(|_| !live) {
            clear_work(&j);
        }
        self.remember();
        self.pump();
    }

    /// When the app closes: programs stop, and the queue is kept for next time.
    pub fn busy(&self) -> bool {
        !self.q.lock().unwrap().pids.is_empty()
    }

    pub fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.remember();
        let pids: Vec<u32> = self.q.lock().unwrap().pids.values().copied().collect();
        for p in &pids {
            stop(*p, false);
        }
        let since = Instant::now();
        while !self.q.lock().unwrap().pids.is_empty() && since.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(30));
        }
        for p in self.q.lock().unwrap().pids.values() {
            stop(*p, true);
        }
        // Waits for a save that is still going on, and has what changed in the meantime.
        self.remember();
    }

    fn remember(&self) {
        let Some(m) = &self.memory else { return };
        // Before looking at the queue, so the last one to write has the newest list.
        let _one = self.saving.lock().unwrap();
        let saved = {
            let q = self.q.lock().unwrap();
            SavedQueue {
                jobs: q.jobs.clone(),
                batches: q.batches.clone(),
            }
        };
        if let Ok(b) = serde_json::to_vec(&saved) {
            if let Some(d) = m.parent() {
                let _ = fs::create_dir_all(d);
            }
            let _ = crate::vault::write_whole(m, &b);
        }
    }

    /// Starts waiting downloads while there is room for them.
    fn pump(&self) {
        if self.closing.load(Ordering::SeqCst) {
            return;
        }
        let mut q = self.q.lock().unwrap();
        while q.live.len() < q.rules.at_once.max(1) {
            let live = q.live.clone();
            let Some(j) = q
                .jobs
                .iter_mut()
                .find(|j| j.state == State::Waiting && !live.contains(&j.id))
            else {
                break;
            };
            j.state = State::Running;
            j.stage = "Getting ready…".into();
            j.speed = 0.0;
            let job = j.clone();
            q.live.insert(job.id);
            let me = self.clone();
            std::thread::spawn(move || me.work(job));
        }
        drop(q);
        self.ctx.request_repaint();
    }

    fn change(&self, id: u64, f: impl FnOnce(&mut Job)) {
        if let Some(j) = self.q.lock().unwrap().jobs.iter_mut().find(|j| j.id == id) {
            f(j);
        }
        self.ctx.request_repaint();
    }

    fn work(&self, job: Job) {
        let result = self.run(&job);
        {
            let mut q = self.q.lock().unwrap();
            q.pids.remove(&job.id);
            q.live.remove(&job.id);
            let at = q.jobs.iter().position(|j| j.id == job.id);
            match at {
                // Cancelled while it ran.
                None => clear_work(&job),
                Some(i) => match result {
                    Ok(name) => {
                        let finished = q.jobs.remove(i);
                        if let Some(bid) = finished.batch_id {
                            if let Some(b_idx) = q.batches.iter().position(|b| b.id == bid) {
                                q.batches[b_idx].done += 1;
                                let remaining = q.jobs.iter().any(|j| j.batch_id == Some(bid));
                                if !remaining {
                                    let b = q.batches.remove(b_idx);
                                    q.news.push_back(News::Done(format!(
                                        "{} ({})",
                                        b.title,
                                        crate::util::count(b.done, "video")
                                    )));
                                }
                            } else {
                                q.news.push_back(News::Done(name));
                            }
                        } else {
                            q.news.push_back(News::Done(name));
                        }
                        clear_work(&job);
                    }
                    Err(e) if q.jobs[i].state == State::Running => {
                        if self.closing.load(Ordering::SeqCst) {
                            q.jobs[i].state = State::Paused;
                        } else {
                            if in_pieces(&job) {
                                clear_work(&job);
                            }
                            q.jobs[i].state = State::Failed;
                            q.jobs[i].error = e;
                            let title = q.jobs[i].video.title.clone();
                            q.news.push_back(News::Failed(title));
                        }
                    }
                    // Paused, or already asked to go on again.
                    Err(_) => {}
                },
            }
        }
        self.remember();
        self.pump();
    }

    fn run(&self, job: &Job) -> Result<String, String> {
        if !crate::util::is_id(&job.video.id) {
            return Err("That doesn't look like a valid video ID.".into());
        }
        let id = job.id;
        let rules = self.q.lock().unwrap().rules.clone();
        // Before anything is fetched or started: this also refuses a proxy that can't be used.
        let args = arguments(&job.opts, &rules, has_ffmpeg())?;
        if self.tools.version().is_none() {
            self.change(id, |j| {
                j.stage = "Getting the downloader (first time only)…".into()
            });
        }
        let tool = self.tools.ready(&rules.proxy, rules.auto_update_tools)?;
        let work = work_dir(job);
        fs::create_dir_all(&work).map_err(|e| {
            friendly(&format!(
                "The folder {} couldn't be made: {e}",
                job.root.display()
            ))
        })?;
        hide(&job.root.join(HIDDEN));
        let mut c = tool.command();
        c.args([
            "--no-playlist",
            "--ignore-errors",
            "--newline",
            "--progress",
            "--progress-delta",
            "0.3",
            "--retries",
            "10",
            "--print",
            &format!("before_dl:{MARK}I%(.{{title,channel,duration,filesize_approx}})j"),
            "--print",
            &format!("after_move:{MARK}M%(.{{id,title,channel,channel_id,uploader,uploader_id,duration,timestamp,upload_date,view_count,like_count,description,width,height,fps,vcodec,acodec,ext,filepath,chapters,channel_is_verified}})j"),
            "--progress-template",
            &format!("download:{MARK}P%(progress.status)s %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(progress.speed)s %(progress.eta)s"),
            "--progress-template",
            &format!("postprocess:{MARK}F%(progress.postprocessor)s"),
        ]);
        c.args(args).current_dir(&work);
        c.args(["--", &watch_url(&job.video.id)]);
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            c.process_group(0);
        }
        let mut child = {
            // Under the lock, so a pause either comes before the start or finds the program.
            let mut q = self.q.lock().unwrap();
            if !q
                .jobs
                .iter()
                .any(|j| j.id == id && j.state == State::Running)
                || self.closing.load(Ordering::SeqCst)
            {
                return Err(String::new());
            }
            let child = c
                .spawn()
                .map_err(|e| format!("The downloader didn't start: {e}"))?;
            q.pids.insert(id, child.id());
            child
        };
        self.change(id, |j| j.stage = "Asking about the video…".into());
        let info = self.follow(id, &mut child);
        let status = child.wait().map_err(|e| e.to_string());
        self.q.lock().unwrap().pids.remove(&id);
        let (info, err) = info;
        let status = status?;
        let info = info.ok_or_else(|| friendly(last_error(&err)))?;
        if left_out(&err, ffmpeg_tries_again) {
            // Or trying again would find a file that looks finished.
            clear_work(job);
            return Err(PIECE_MISSING.into());
        }
        // It also goes on, and ends badly, when only the cover couldn't be added. That is fine,
        // but no file, or another kind than the song that was asked for, isn't.
        let file = work.join(info["filepath"].as_str().unwrap_or(""));
        if !status.success() && !file.is_file() {
            return Err(friendly(last_error(&err)));
        }
        if !status.success() && !as_asked(&job.opts, &file) {
            return Err(format!(
                "The sound couldn't be saved as {}. Perhaps the disk is full.",
                job.opts.audio_format.to_uppercase()
            ));
        }
        self.change(id, |j| j.stage = "Moving into your folder…".into());
        finish(job, &info, &work)
    }

    /// Reads what the program says until it ends.
    fn follow(&self, id: u64, child: &mut Child) -> (Option<Value>, String) {
        let mut errors = child.stderr.take();
        let heard = std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(e) = &mut errors {
                let _ = e.read_to_end(&mut s);
            }
            String::from_utf8_lossy(&s).into_owned()
        });
        let mut info = None;
        // Picture and sound come one after the other; `before` is what earlier parts weighed.
        let (mut before, mut expected) = (0u64, 0u64);
        if let Some(out) = child.stdout.take() {
            for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                let line = line.trim_start_matches('\r').trim();
                let Some(rest) = line.strip_prefix(MARK) else {
                    continue;
                };
                let (kind, rest) = rest.split_at(rest.len().min(1));
                match kind {
                    "I" => {
                        let v: Value = serde_json::from_str(rest).unwrap_or_default();
                        expected = v["filesize_approx"].as_f64().unwrap_or(0.0) as u64;
                        // A pasted link comes without a name.
                        self.change(id, |j| {
                            if j.video.title.is_empty() {
                                let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
                                j.video.title = text("title");
                                j.video.author = text("channel");
                                j.video.length = v["duration"].as_f64().unwrap_or(0.0) as i64;
                            }
                        });
                    }
                    "M" => info = serde_json::from_str(rest).ok(),
                    "F" => {
                        let stage = stage_name(rest);
                        self.change(id, |j| {
                            j.stage = stage.into();
                            j.speed = 0.0;
                        });
                    }
                    "P" => {
                        let p: Vec<&str> = rest.split(' ').collect();
                        let n =
                            |i: usize| p.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
                        let got = n(1) as u64;
                        let whole = if n(2) > 0.0 { n(2) } else { n(3) } as u64;
                        let done = p.first() == Some(&"finished");
                        let total = if whole > 0 || expected > 0 {
                            expected.max(before + whole)
                        } else {
                            0
                        };
                        // Subtitles and covers report too, but are over at once.
                        self.change(id, |j| {
                            j.stage = "Downloading".into();
                            j.got = before + got;
                            j.total = total;
                            j.speed = n(4);
                            j.eta = if j.speed > 0.0 && total > j.got {
                                ((total - j.got) as f64 / j.speed) as i64
                            } else {
                                n(5) as i64
                            };
                        });
                        if done {
                            before += whole.max(got);
                        }
                    }
                    _ => {}
                }
            }
        }
        (info, heard.join().unwrap_or_default())
    }
}

const PIECE_MISSING: &str =
    "A piece of this video couldn't be had, so it wasn't saved. Try again later.";

/// Whether ffmpeg left out a piece. It fetches parts of videos and some livestreams, and goes on
/// without what it can't have as if all were well, except for a line among many.
fn left_out(said: &str, tries_again: impl FnOnce() -> bool) -> bool {
    said.contains("failed too many times, skipping")
        || said.contains("Failed to open fragment of playlist")
        // Newer ones say this at every try, older ones only try once.
        || said
            .lines()
            .any(|l| l.contains("Failed to open segment ") && l.contains(" of playlist "))
            && !tries_again()
}

fn ffmpeg_tries_again() -> bool {
    let Some(ffmpeg) = find_program("ffmpeg") else {
        return false;
    };
    let help = quiet(ffmpeg)
        .args(["-hide_banner", "-h", "demuxer=hls"])
        .stdin(Stdio::null())
        .output();
    help.is_ok_and(|h| String::from_utf8_lossy(&h.stdout).contains("seg_max_retry"))
}

/// Whether a song has the format that was chosen. Videos may end up in another container, as not
/// every one takes everything.
fn as_asked(o: &DlOptions, file: &Path) -> bool {
    !o.audio_only
        || !o.exact.is_empty()
        || o.audio_format == "original"
        || is_kind(file, &[&o.audio_format])
}

fn stage_name(post: &str) -> &'static str {
    match post {
        "Merger" => "Joining picture and sound…",
        "ExtractAudio" | "FFmpegExtractAudio" => "Converting the audio…",
        "VideoRemuxer" | "VideoConvertor" => "Converting the file…",
        "ModifyChapters" | "SponsorBlock" => "Handling sponsor segments…",
        "EmbedThumbnail" | "ThumbnailsConvertor" => "Adding the cover…",
        "EmbedSubtitle" | "SubtitlesConvertor" => "Adding subtitles…",
        _ => "Finishing…",
    }
}

fn watch_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

fn last_error(all: &str) -> &str {
    all.lines()
        .rev()
        .find(|l| l.starts_with("ERROR") && !l.contains("Interrupted"))
        .unwrap_or("")
}

fn stop(pid: u32, hard: bool) {
    #[cfg(unix)]
    {
        // The whole group, since yt-dlp runs ffmpeg and a copy of itself.
        let signal = if hard { libc::SIGKILL } else { libc::SIGINT };
        unsafe { libc::kill(-(pid as libc::pid_t), signal) };
    }
    #[cfg(windows)]
    {
        let _ = hard;
        let _ = quiet("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .status();
    }
}

fn work_dir(j: &Job) -> PathBuf {
    j.root
        .join(HIDDEN)
        .join("work")
        .join(format!("{}-{}", j.id, clean_name(&j.video.id)))
}

fn clear_work(j: &Job) {
    let _ = fs::remove_dir_all(work_dir(j));
}

/// Whether what is left of a download is a video that comes in pieces. When yt-dlp gives one up
/// halfway, its notes and the pieces don't fit any more: going on from there gives a video with
/// holes. After a pause they do fit.
fn in_pieces(j: &Job) -> bool {
    let mut dirs = vec![work_dir(j)];
    while let Some(dir) = dirs.pop() {
        for f in fs::read_dir(dir).into_iter().flatten().flatten() {
            if f.file_type().is_ok_and(|t| t.is_dir()) {
                dirs.push(f.path());
            } else {
                let name = f.file_name().to_string_lossy().into_owned();
                if name.ends_with(".ytdl") || name.contains(".part-Frag") {
                    return true;
                }
            }
        }
    }
    false
}

#[allow(unused_variables)]
fn hide(dir: &Path) {
    #[cfg(windows)]
    let _ = quiet("attrib").arg("+h").arg(dir).status();
}

/// A name that is safe as one folder or file on any system.
pub fn clean_name(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => ' ',
            c => c,
        })
        .take(80)
        .collect();
    s.trim_matches([' ', '.']).to_string()
}

/// Strips a trailing ` [11-char-id]` suffix from a staged filename stem if present.
fn strip_id_suffix(stem: &str) -> String {
    if let Some(without_bracket) = stem.strip_suffix(']') {
        if let Some(open) = without_bracket.rfind(" [") {
            let maybe_id = &without_bracket[open + 2..];
            if crate::util::is_id(maybe_id) {
                return without_bracket[..open].trim().to_string();
            }
        }
    }
    stem.trim().to_string()
}

fn has_media_file(dir: &Path) -> bool {
    fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let p = e.path();
        p.is_file() && is_media(&p)
    })
}

/// Moves a finished download out of its work folder and writes down what it is.
fn finish(job: &Job, info: &Value, work: &Path) -> Result<String, String> {
    // yt-dlp says where it is seen from the work folder. Anywhere else, nobody would find it.
    let inside = info["filepath"]
        .as_str()
        .and_then(|f| path_inside(work, &work.join(f)))
        .and_then(|f| {
            Some(
                f.strip_prefix(fs::canonicalize(work).ok()?)
                    .ok()?
                    .to_owned(),
            )
        })
        .ok_or("The finished file went missing. Try again.")?;
    let made = work.join(&inside);
    let mut base_dir = job.root.clone();
    let folder = clean_name(&job.folder);
    if !folder.is_empty() {
        base_dir.push(&folder);
    }
    if let Some(p) = inside.parent() {
        if !p.as_os_str().is_empty() {
            base_dir.push(p);
        }
    }
    let made_stem = made
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let ext = made
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let base_stem = {
        let stripped = strip_id_suffix(&made_stem);
        let trimmed = stripped.trim_matches([' ', '.']);
        if !trimmed.is_empty() {
            trimmed.to_string()
        } else {
            let fallback = clean_name(&job.video.title);
            if fallback.is_empty() {
                "Video".to_string()
            } else {
                fallback
            }
        }
    };
    let dir_name = if let Some(idx) = job.index {
        let w = job.index_width.max(2);
        format!("{idx:0w$} - {base_stem}")
    } else {
        base_stem.clone()
    };
    let target_filename = if ext.is_empty() {
        base_stem.clone()
    } else {
        format!("{base_stem}.{ext}")
    };
    // Avoid colliding with an existing per-video folder that already contains a media file.
    let mut chosen_dir = dir_name.clone();
    let mut n = 2;
    loop {
        let candidate = base_dir.join(&chosen_dir);
        if !candidate.exists()
            || (!has_media_file(&candidate) && !candidate.join(&target_filename).exists())
        {
            break;
        }
        chosen_dir = format!("{dir_name} ({n})");
        n += 1;
    }
    let dest_dir = base_dir.join(&chosen_dir);
    fs::create_dir_all(&dest_dir).map_err(|e| friendly(&e.to_string()))?;
    let target = dest_dir.join(&target_filename);
    // What goes beside the video is written down, so that deleting the video takes these files
    // along and no others. A file that is there already may be the person's own, and stays.
    let mut beside: Vec<String> = Vec::new();
    let free = |name: &str| fs::symlink_metadata(dest_dir.join(name)).is_err();
    // Subtitles first: the video appearing means that everything is there.
    if let Some(from) = made.parent() {
        for f in fs::read_dir(from).into_iter().flatten().flatten() {
            let old = f.file_name().to_string_lossy().into_owned();
            if let Some(rest) = old.strip_prefix(&made_stem) {
                if !rest.starts_with('.') {
                    continue;
                }
                let Some((lang_part, sub_ext)) = rest.rsplit_once('.') else {
                    continue;
                };
                if sub_ext.eq_ignore_ascii_case("vtt") {
                    if let Ok(text) = fs::read_to_string(f.path()) {
                        let srt = crate::subtitles::vtt_to_srt(&text);
                        let name = format!("{base_stem}{lang_part}.srt");
                        if free(&name) && fs::write(dest_dir.join(&name), srt).is_ok() {
                            let _ = fs::remove_file(f.path());
                            beside.push(name);
                        }
                        continue;
                    }
                } else if !sub_ext.eq_ignore_ascii_case("srt")
                    && !sub_ext.eq_ignore_ascii_case("ass")
                {
                    continue;
                }
                let name = format!("{base_stem}{rest}");
                if free(&name) && fs::rename(f.path(), dest_dir.join(&name)).is_ok() {
                    beside.push(name);
                }
            }
        }
    }
    for f in fs::read_dir(work.join("cover"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let p = f.path();
        if !p.is_file() {
            continue;
        }
        let cover_ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let name = format!("cover.{cover_ext}");
        if !cover_ext.is_empty() && free(&name) && fs::rename(&p, dest_dir.join(&name)).is_ok() {
            beside.push(name);
        }
    }
    let text = |k: &str| info[k].as_str().unwrap_or("").to_string();
    let num = |k: &str| info[k].as_f64().map(|n| n as i64);
    let pick = |a: String, b: &str| if a.is_empty() { b.to_string() } else { a };
    let clip = job.opts.clip().ok().flatten();
    let mut video = Video {
        id: job.video.id.clone(),
        title: pick(text("title"), &job.video.title),
        author: pick(text("channel"), &pick(text("uploader"), &job.video.author)),
        author_id: pick(text("channel_id"), &job.video.author_id),
        verified: info["channel_is_verified"].as_bool().unwrap_or(false) || job.video.verified,
        length: num("duration").unwrap_or(job.video.length),
        views: num("view_count").or(job.video.views),
        published: num("timestamp").unwrap_or(job.video.published),
        desc: text("description"),
        ..Default::default()
    };
    let cut = clip.is_some() || job.opts.sponsor == 2;
    if cut {
        // Shorter than the original now, so measure it.
        if let Some(l) = measure(&made).map(|m| m.length) {
            video.length = l;
        }
    }
    let record = Record {
        file: target
            .strip_prefix(&job.root)
            .unwrap_or(&target)
            .to_string_lossy()
            .replace('\\', "/"),
        height: if job.opts.audio_only {
            0
        } else {
            lines_of(info).unwrap_or(0)
        },
        likes: num("like_count").unwrap_or(0),
        chapters: if cut {
            Vec::new()
        } else {
            info["chapters"]
                .as_array()
                .map(|l| {
                    l.iter()
                        .map(|c| {
                            (
                                c["start_time"].as_f64().unwrap_or(0.0),
                                c["title"].as_str().unwrap_or("").to_string(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        },
        cut,
        saved: now(),
        beside: Some(beside),
        video,
    };
    let title = record.video.title.clone();
    record.save(&job.root);
    fs::rename(&made, &target)
        .or_else(|_| fs::copy(&made, &target).map(|_| ()))
        .map_err(|e| {
            // The next try makes these again.
            for f in record.beside.iter().flatten() {
                let _ = fs::remove_file(dest_dir.join(f));
            }
            friendly(&e.to_string())
        })?;
    Ok(title)
}

// ---------------------------------------------------------------- finished files

/// What the app remembers about a file it made, kept next to the files themselves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// Path inside the download folder.
    pub file: String,
    pub video: Video,
    pub height: i64,
    pub likes: i64,
    pub chapters: Vec<(f64, String)>,
    /// Parts were left out, so times from elsewhere no longer fit.
    pub cut: bool,
    pub saved: i64,
    /// Names of the files made along with it, in the same folder. Older ones don't say.
    pub beside: Option<Vec<String>>,
}

fn record_name(file: &str) -> String {
    let sum: String = Sha256::digest(file.as_bytes())
        .iter()
        .take(10)
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{sum}.json")
}

impl Record {
    fn save(&self, root: &Path) {
        let dir = root.join(HIDDEN).join("info");
        let _ = fs::create_dir_all(&dir);
        if let Ok(b) = serde_json::to_vec(self) {
            let _ = fs::write(dir.join(record_name(&self.file)), b);
        }
    }

    /// What the app wrote down about a file at this very place, if it made it.
    fn of(root: &Path, path: &Path) -> Option<Self> {
        let inside = path.strip_prefix(root).ok()?;
        let inside = inside.to_string_lossy().replace('\\', "/");
        let file = root.join(HIDDEN).join("info").join(record_name(&inside));
        let r: Self = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        (r.file == inside).then_some(r)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub path: PathBuf,
    /// The video itself, under its "file:" id.
    pub video: Video,
    /// The original 11-character YouTube video ID, if known.
    pub yt_id: Option<String>,
    pub audio: bool,
    pub size: u64,
    pub height: i64,
    pub added: i64,
    pub likes: i64,
    pub chapters: Vec<(f64, String)>,
    pub cut: bool,
    pub folder: String,
}

impl Item {
    /// The video as its card shows it: what the file is instead of how often it was watched.
    pub fn card(&self) -> Video {
        let kind = self
            .path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_uppercase();
        let what = if self.height > 0 {
            format!("{}p {kind}", self.height)
        } else {
            kind
        };
        Video {
            views: None,
            views_text: format!("{what} • {}", bytes_text(self.size)),
            published: self.added,
            published_text: String::new(),
            ..self.video.clone()
        }
    }
}

#[derive(Default)]
struct Shelf {
    root: PathBuf,
    items: Arc<Vec<Item>>,
    loaded: bool,
    busy: bool,
    again: bool,
    at: Option<Instant>,
    /// Lengths and heights of files nobody wrote down, by path, size and time.
    measured: HashMap<(PathBuf, u64, i64), Measure>,
}

#[derive(Clone)]
pub struct Library {
    shelf: Arc<Mutex<Shelf>>,
    ctx: Context,
}

impl Library {
    fn new(ctx: &Context) -> Self {
        Self {
            shelf: Arc::default(),
            ctx: ctx.clone(),
        }
    }

    pub fn items(&self) -> Arc<Vec<Item>> {
        self.shelf.lock().unwrap().items.clone()
    }

    pub fn loaded(&self) -> bool {
        self.shelf.lock().unwrap().loaded
    }

    pub fn find(&self, youtube_id: &str) -> Option<Item> {
        if youtube_id.is_empty() {
            return None;
        }
        let items = self.items();
        let of = |audio: bool| {
            items
                .iter()
                .find(|i| i.audio == audio && i.yt_id.as_deref() == Some(youtube_id))
        };
        of(false).or(of(true)).cloned()
    }

    pub fn find_in_folder(&self, folder: &str, youtube_id: &str) -> Option<Item> {
        if youtube_id.is_empty() {
            return None;
        }
        let prefix = (!folder.is_empty()).then(|| format!("{folder}/"));
        let in_folder = |i: &&Item| match &prefix {
            None => true,
            Some(pfx) => i.folder == folder || i.folder.starts_with(pfx.as_str()),
        };
        let items = self.items();
        let of = |audio: bool| {
            items
                .iter()
                .filter(in_folder)
                .find(|i| i.audio == audio && i.yt_id.as_deref() == Some(youtube_id))
        };
        of(false).or(of(true)).cloned()
    }

    /// How many of these videos are already saved in a folder ("" is anywhere).
    pub fn saved_in_folder(&self, folder: &str, videos: &[Video]) -> usize {
        let items = self.items();
        let prefix = format!("{folder}/");
        let have: HashSet<&str> = items
            .iter()
            .filter(|i| folder.is_empty() || i.folder == folder || i.folder.starts_with(&prefix))
            .filter_map(|i| i.yt_id.as_deref())
            .collect();
        videos.iter().filter(|v| have.contains(&*v.id)).count()
    }

    pub fn yt_id_for(&self, id: &str) -> Option<String> {
        if crate::util::is_id(id) {
            return Some(id.to_string());
        }
        self.items()
            .iter()
            .find(|i| i.video.id == id)
            .and_then(|i| i.yt_id.clone())
            .or_else(|| real_id(id).map(str::to_string))
    }

    /// Looks through the folder again if the last look is older than `seconds`.
    pub fn look(&self, root: &Path, seconds: u64) {
        let mut s = self.shelf.lock().unwrap();
        if s.root != root {
            s.root = root.into();
            s.items = Arc::default();
            s.loaded = false;
            s.at = None;
        }
        if s.at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(seconds))
        {
            return;
        }
        if s.busy {
            s.again |= seconds == 0;
            return;
        }
        s.busy = true;
        drop(s);
        let me = self.clone();
        std::thread::spawn(move || loop {
            let (root, known) = {
                let mut s = me.shelf.lock().unwrap();
                s.again = false;
                (s.root.clone(), s.measured.clone())
            };
            let (mut items, unknown) = scan(&root, &known);
            me.put(&root, items.clone());
            // Then the slower part: asking the files themselves.
            if !unknown.is_empty() && find_program("ffprobe").is_some() {
                for (n, i) in unknown.into_iter().take(400).enumerate() {
                    let key = (items[i].path.clone(), items[i].size, items[i].added);
                    let m = measure(&key.0).unwrap_or_default();
                    items[i].video.length = m.length;
                    items[i].height = m.height;
                    me.shelf.lock().unwrap().measured.insert(key, m);
                    if n % 20 == 19 {
                        me.put(&root, items.clone());
                    }
                }
                me.put(&root, items);
            }
            let mut s = me.shelf.lock().unwrap();
            if s.root == root {
                s.at = Some(Instant::now());
                if !s.again {
                    s.busy = false;
                    return;
                }
            }
        });
    }

    fn put(&self, root: &Path, items: Vec<Item>) {
        let mut s = self.shelf.lock().unwrap();
        if s.root == root {
            s.items = Arc::new(items);
            s.loaded = true;
            self.ctx.request_repaint();
        }
    }
}

fn is_kind(p: &Path, kinds: &[&str]) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| kinds.contains(&e.to_lowercase().as_str()))
}

pub fn is_audio(p: &Path) -> bool {
    is_kind(p, &AUDIO_KINDS)
}

fn is_media(p: &Path) -> bool {
    is_kind(p, &VIDEO_KINDS) || is_kind(p, &AUDIO_KINDS)
}

/// A path as people write it, with "~" for their own folder.
pub fn short_path(p: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home.as_ref().and_then(|h| p.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => p.display().to_string(),
    }
}

/// Everything playable in the folder, newest first, and which entries still need measuring.
fn scan(root: &Path, known: &HashMap<(PathBuf, u64, i64), Measure>) -> (Vec<Item>, Vec<usize>) {
    let mut records: HashMap<String, Record> = HashMap::new();
    for f in fs::read_dir(root.join(HIDDEN).join("info"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if let Some(r) = fs::read(f.path())
            .ok()
            .and_then(|b| serde_json::from_slice::<Record>(&b).ok())
        {
            records.insert(r.file.clone(), r);
        }
    }
    let by_id: HashMap<&str, &Record> = records.values().map(|r| (&*r.video.id, r)).collect();
    let mut items = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        for f in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = f.path();
            if f.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            // Links are followed for files, never for folders, which could go round in circles.
            if f.file_type().is_ok_and(|t| t.is_dir()) {
                if depth < 4 {
                    dirs.push((path, depth + 1));
                }
                continue;
            }
            let audio = is_kind(&path, &AUDIO_KINDS);
            if !audio && !is_kind(&path, &VIDEO_KINDS) || items.len() >= 5000 {
                continue;
            }
            let Ok(m) = fs::metadata(&path) else { continue };
            let inside = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let changed = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let id = format!("{FILE}{}", path.display());
            let found = records.get(&inside);
            // A renamed file keeps the video's id in its name, which is enough to know it again.
            let r = found.or_else(|| by_id.get(real_id(&id)?).copied());
            let mut it = Item {
                audio,
                size: m.len(),
                added: changed,
                folder: inside
                    .rsplit_once('/')
                    .map(|x| x.0.to_string())
                    .unwrap_or_default(),
                ..Default::default()
            };
            match r {
                Some(r) => {
                    it.video = r.video.clone();
                    it.likes = r.likes;
                    it.chapters = r.chapters.clone();
                    it.cut = r.cut;
                    if found.is_some() {
                        it.height = r.height;
                        it.added = r.saved;
                    } else {
                        it.video.length = 0;
                    }
                }
                None => it.video.title = title_from(&path),
            }
            it.yt_id = r
                .and_then(|rec| crate::util::is_id(&rec.video.id).then(|| rec.video.id.clone()))
                .or_else(|| real_id(&id).map(str::to_string));
            it.video.id = id;
            if let Some(m) = known.get(&(path.clone(), it.size, it.added)) {
                it.video.length = m.length;
                it.height = m.height;
            }
            it.path = path;
            items.push(it);
        }
    }
    items.sort_by(|a, b| b.added.cmp(&a.added).then(a.path.cmp(&b.path)));
    let unknown = items
        .iter()
        .enumerate()
        .filter(|(_, i)| {
            i.video.length <= 0 && !known.contains_key(&(i.path.clone(), i.size, i.added))
        })
        .map(|(n, _)| n)
        .collect();
    (items, unknown)
}

fn title_from(path: &Path) -> String {
    let s = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    match s.rfind(" [") {
        Some(i) if i > 0 && id_in(&s).is_some() => s[..i].into(),
        _ => s,
    }
}

/// The YouTube id in a name like "Title [aaaaaaaaaaa]".
fn id_in(name: &str) -> Option<&str> {
    let mut at = name.len();
    while let Some(i) = name[..at].rfind('[') {
        let inside = name[i + 1..].split(']').next().unwrap_or("");
        if crate::util::is_id(inside) && name[i + 1..].len() > inside.len() {
            return Some(inside);
        }
        at = i;
    }
    None
}

/// The file behind a "file:" id.
pub fn local_path(id: &str) -> Option<&Path> {
    id.strip_prefix(FILE).map(Path::new)
}

/// The id YouTube knows a video by, also for a downloaded one if its name says so.
pub fn real_id(id: &str) -> Option<&str> {
    match id.strip_prefix(FILE) {
        None => (!id.is_empty()).then_some(id),
        Some(p) => id_in(p.rsplit(['/', '\\']).next().unwrap_or(p)),
    }
}

/// The online version of a video, for playlists and links. Other files stay as they are.
pub fn online(v: &Video) -> Video {
    let mut v = v.clone();
    if v.id.starts_with(FILE) {
        if let Some(id) = real_id(&v.id).map(str::to_string) {
            v.id = id;
        }
    }
    v
}

/// Everything the watch page needs to play a file, without asking any server.
pub fn local_details(
    item: Option<&Item>,
    video: &Video,
    related: Vec<Video>,
) -> Result<Details, String> {
    let path = local_path(&video.id).ok_or("That isn't a file.")?;
    if !path.is_file() {
        return Err("This file isn't in your download folder any more.".into());
    }
    let v = item.map(|i| i.video.clone()).unwrap_or(video.clone());
    let height = item.map(|i| i.height).unwrap_or(0);
    let url = path.to_string_lossy().into_owned();
    Ok(Details {
        desc: v.desc.clone(),
        likes: item.map(|i| i.likes).unwrap_or(0),
        qualities: vec![Quality::file(&url, height)],
        captions: sidecars(path)
            .into_iter()
            .map(|p| {
                let name = p
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let lang = name.rsplit('.').next().unwrap_or("").to_string();
                Caption {
                    label: if lang.len() <= 10 {
                        lang.clone()
                    } else {
                        "Subtitles".into()
                    },
                    lang,
                    url: p.to_string_lossy().into_owned(),
                }
            })
            .collect(),
        related,
        chapters: item.map(|i| i.chapters.clone()).unwrap_or_default(),
        video: v,
        ..Default::default()
    })
}

/// Subtitle files that belong to a video file.
pub fn sidecars(path: &Path) -> Vec<PathBuf> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut out: Vec<PathBuf> = fs::read_dir(path.parent().unwrap_or(Path::new(".")))
        .into_iter()
        .flatten()
        .flatten()
        .map(|f| f.path())
        .filter(|p| {
            is_kind(p, &["srt", "vtt", "ass"])
                && p.file_name().is_some_and(|n| {
                    n.to_string_lossy()
                        .strip_prefix(&*stem)
                        .is_some_and(|r| r.starts_with('.'))
                })
        })
        .collect();
    out.sort();
    out
}

fn make_quality(label: String, height: i64, fps: i64, url: String, has_audio: bool) -> Quality {
    let mut q = Quality::file(&url, height);
    q.label = label;
    q.fps = fps;
    q.has_audio = has_audio;
    q
}

fn quality_label(height: i64, fps: i64) -> String {
    if fps > 30 {
        format!("{height}p{fps}")
    } else {
        format!("{height}p")
    }
}

/// Pure parser converting a `yt-dlp -J` JSON payload into `crate::api::Details`.
/// Strictly filters all stream URLs through `crate::api::is_http_url`.
pub fn parse_ytdlp_details(v: &Value, fallback_id: &str) -> Result<Details, String> {
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let num = |k: &str| v[k].as_i64().or_else(|| v[k].as_f64().map(|n| n as i64));
    let id = {
        let raw = text("id");
        if raw.is_empty() {
            fallback_id.to_string()
        } else {
            raw
        }
    };
    if !crate::util::is_id(&id) {
        return Err("That doesn't look like a valid video ID.".into());
    }
    let title = text("title");
    let author = {
        let ch = text("channel");
        if ch.is_empty() {
            text("uploader")
        } else {
            ch
        }
    };
    let author_id = {
        let cid = text("channel_id");
        if cid.is_empty() {
            text("uploader_id")
        } else {
            cid
        }
    };
    let verified = v["channel_is_verified"].as_bool().unwrap_or(false);
    let length = num("duration").unwrap_or(0);
    let live_status = v["live_status"].as_str().unwrap_or("");
    let live = v["is_live"].as_bool().unwrap_or(false) || live_status == "is_live";
    let upcoming = live_status == "is_upcoming";
    let views = if live {
        num("concurrent_view_count").or_else(|| num("view_count"))
    } else {
        num("view_count")
    };
    let published = num("timestamp")
        .or_else(|| num("release_timestamp"))
        .unwrap_or(0);
    let desc = text("description");
    let likes = num("like_count").unwrap_or(0);
    let sub_text = num("channel_follower_count")
        .filter(|n| *n > 0)
        .map(|n| format!("{} subscribers", crate::util::short(n)))
        .unwrap_or_default();
    let chapters = v["chapters"]
        .as_array()
        .filter(|arr| !arr.is_empty())
        .map(|arr| {
            arr.iter()
                .map(|c| {
                    (
                        c["start_time"].as_f64().unwrap_or(0.0),
                        c["title"].as_str().unwrap_or("").to_string(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_else(|| crate::api::chapters(&desc, length));

    let video = Video {
        id,
        title,
        author,
        author_id,
        avatar: String::new(),
        verified,
        length,
        views,
        views_text: String::new(),
        published,
        published_text: String::new(),
        live,
        upcoming,
        is_short: false,
        desc: desc.clone(),
    };

    let none = Vec::new();
    let formats = v["formats"].as_array().unwrap_or(&none);
    let has_codec =
        |f: &Value, k: &str| f[k].as_str().is_some_and(|c| !c.is_empty() && c != "none");
    fn proto(f: &Value) -> &str {
        f["protocol"].as_str().unwrap_or("")
    }
    let rate = |f: &Value| {
        f["tbr"]
            .as_f64()
            .or_else(|| f["vbr"].as_f64())
            .or_else(|| f["abr"].as_f64())
            .unwrap_or(0.0)
    };
    let is_m3u8 = |p: &str| matches!(p, "m3u8" | "m3u8_native");
    let is_plain_http = |p: &str| matches!(p, "https" | "http");

    let mut qualities: Vec<Quality> = Vec::new();
    let mut audio_tracks: Vec<crate::api::AudioTrack> = Vec::new();
    let mut audio: Option<String> = None;
    let mut hls: Option<String> = None;

    if live {
        if let Some(m) = v["manifest_url"]
            .as_str()
            .filter(|u| crate::api::is_http_url(u))
        {
            hls = Some(m.to_string());
        } else if let Some(u) = v["url"].as_str().filter(|u| {
            crate::api::is_http_url(u)
                && (u.contains(".m3u8") || is_m3u8(v["protocol"].as_str().unwrap_or("")))
        }) {
            hls = Some(u.to_string());
        }
        // YouTube offers each live quality twice: with sound (91-96…) and video-only
        // (229-232, 269, 270…). A silent one is used only with a separate sound stream.
        let live_audio = formats
            .iter()
            .filter(|f| {
                is_m3u8(proto(f))
                    && !has_codec(f, "vcodec")
                    && f["height"].as_i64().unwrap_or(0) <= 0
                    && f["url"].as_str().is_some_and(crate::api::is_http_url)
            })
            .max_by_key(|f| (rate(f) * 1000.0) as i64)
            .and_then(|f| f["url"].as_str().map(String::from));
        let mut live_q: Vec<(i64, i64, bool, i64, Quality)> = Vec::new();
        for f in formats {
            let p = proto(f);
            let url = f["url"].as_str().unwrap_or("");
            let height = f["height"].as_i64().unwrap_or(0);
            if !is_m3u8(p)
                || !has_codec(f, "vcodec")
                || height <= 0
                || !crate::api::is_http_url(url)
            {
                continue;
            }
            // Unknown audio (no codec listed at all) is taken as "has sound", like before.
            let has_a = has_codec(f, "acodec") || f["acodec"].is_null();
            let fps = f["fps"].as_f64().unwrap_or(30.0).round() as i64;
            let bps = (rate(f) * 1000.0) as i64;
            live_q.push((
                height,
                fps,
                has_a,
                bps,
                make_quality(
                    quality_label(height, fps),
                    height,
                    fps,
                    url.to_string(),
                    has_a,
                ),
            ));
        }
        live_q.sort_by_key(|q| std::cmp::Reverse((q.0, q.1, q.2, q.3)));
        let mut seen: HashSet<(i64, bool)> = HashSet::new();
        for (h, fps, has_a, _, q) in live_q {
            if !has_a && live_audio.is_none() {
                continue;
            }
            if seen.insert((h, fps > 30)) {
                qualities.push(q);
            }
        }
        if qualities.iter().any(|q| !q.has_audio) {
            audio = live_audio;
        }
    } else {
        for f in formats {
            let p = proto(f);
            let url = f["url"].as_str().unwrap_or("");
            if !is_plain_http(p) || !crate::api::is_http_url(url) {
                continue;
            }
            if has_codec(f, "acodec") && !has_codec(f, "vcodec") {
                let lang = f["language"].as_str().unwrap_or("").to_string();
                let codec = f["acodec"].as_str().unwrap_or("").to_string();
                let bitrate = (f["abr"]
                    .as_f64()
                    .or_else(|| f["tbr"].as_f64())
                    .unwrap_or(0.0)
                    * 1000.0) as i64;
                let note = f["format_note"].as_str().unwrap_or("");
                let note_low = note.to_lowercase();
                let is_original = note_low.contains("original")
                    || f["language_preference"].as_i64().unwrap_or(0) >= 10
                    || lang.is_empty();
                let is_drc = note_low.contains("drc") || url.contains("drc=1");
                let label = if !note.is_empty() {
                    note.to_string()
                } else if !lang.is_empty() {
                    lang.to_uppercase()
                } else if is_original {
                    "Original".into()
                } else {
                    "Audio".into()
                };
                let track = crate::api::AudioTrack {
                    url: url.to_string(),
                    label,
                    lang,
                    codec,
                    bitrate,
                    is_original,
                    is_drc,
                };
                match audio_tracks
                    .iter_mut()
                    .find(|t| t.lang == track.lang && t.is_drc == track.is_drc)
                {
                    Some(existing) if track.bitrate > existing.bitrate => *existing = track,
                    Some(_) => {}
                    None => audio_tracks.push(track),
                }
            }
        }
        audio_tracks.sort_by(|a, b| {
            b.is_original
                .cmp(&a.is_original)
                .then(a.is_drc.cmp(&b.is_drc))
                .then(b.bitrate.cmp(&a.bitrate))
        });
        audio =
            crate::api::select_audio_track(&audio_tracks, "").map(|i| audio_tracks[i].url.clone());

        let mut vod_q: Vec<(i64, i64, bool, i64, Quality)> = Vec::new();
        for f in formats {
            let p = proto(f);
            let url = f["url"].as_str().unwrap_or("");
            let height = f["height"].as_i64().unwrap_or(0);
            if !is_plain_http(p) || height <= 0 || !crate::api::is_http_url(url) {
                continue;
            }
            let has_v = has_codec(f, "vcodec");
            let has_a = has_codec(f, "acodec");
            if !has_v {
                continue;
            }
            if !has_a && audio.is_none() {
                continue;
            }
            let fps = f["fps"].as_f64().unwrap_or(30.0).round() as i64;
            let bps = (rate(f) * 1000.0) as i64;
            vod_q.push((
                height,
                fps,
                has_a,
                bps,
                make_quality(
                    quality_label(height, fps),
                    height,
                    fps,
                    url.to_string(),
                    has_a,
                ),
            ));
        }
        if vod_q.is_empty() {
            for f in formats {
                let p = proto(f);
                let url = f["url"].as_str().unwrap_or("");
                let height = f["height"].as_i64().unwrap_or(0);
                if !is_m3u8(p)
                    || !has_codec(f, "vcodec")
                    || height <= 0
                    || !crate::api::is_http_url(url)
                {
                    continue;
                }
                // Silent copies would play without sound here: only take ones with audio.
                if !(has_codec(f, "acodec") || f["acodec"].is_null()) {
                    continue;
                }
                let fps = f["fps"].as_f64().unwrap_or(30.0).round() as i64;
                let bps = (rate(f) * 1000.0) as i64;
                vod_q.push((
                    height,
                    fps,
                    true,
                    bps,
                    make_quality(
                        quality_label(height, fps),
                        height,
                        fps,
                        url.to_string(),
                        true,
                    ),
                ));
            }
            if vod_q.is_empty() {
                if let Some(m) = v["manifest_url"]
                    .as_str()
                    .filter(|u| crate::api::is_http_url(u))
                {
                    hls = Some(m.to_string());
                }
            }
        }
        vod_q.sort_by_key(|q| std::cmp::Reverse((q.0, q.1, q.2, q.3)));
        let mut seen: HashSet<(i64, bool, bool)> = HashSet::new();
        for (h, fps, has_a, _, q) in vod_q {
            if seen.insert((h, fps > 30, has_a)) {
                qualities.push(q);
            }
        }
    }

    Ok(Details {
        video,
        desc,
        likes,
        sub_text,
        qualities,
        audio,
        audio_tracks,
        hls,
        dash: None,
        captions: Vec::new(),
        related: Vec::new(),
        storyboard: None,
        chapters,
        problem: None,
        ask: false,
    })
}

/// Returns the canonicalized path only if `path` is an existing regular file strictly inside `root`.
pub fn path_inside(root: &Path, path: &Path) -> Option<PathBuf> {
    let canon_root = fs::canonicalize(root).ok()?;
    let canon_path = fs::canonicalize(path).ok()?;
    if canon_path.starts_with(&canon_root) && canon_path != canon_root && canon_path.is_file() {
        Some(canon_path)
    } else {
        None
    }
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// The cover and subtitles the app made along with a video, which go when it goes. Whatever else
/// lies beside it may be the person's own, and so may one of these that was changed since.
fn came_along(root: &Path, video: &Path) -> Vec<PathBuf> {
    let (Some(r), Some(dir)) = (Record::of(root, video), video.parent()) else {
        return Vec::new();
    };
    let media: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p != video && p.is_file() && is_media(p))
        .collect();
    let mut since = i64::MIN;
    let names = r.beside.unwrap_or_else(|| {
        // From before the names were written down: only what is named the way the app does it
        // and was made while the video was downloading.
        since = r.saved - 24 * 3600;
        // "Talk.mp4" must not take "Talk.part 2.en.srt" that belongs to "Talk.part 2.mp4".
        let others: Vec<String> = media
            .iter()
            .filter_map(|p| p.file_stem().map(|s| format!("{}.", s.to_string_lossy())))
            .collect();
        let mut names: Vec<String> = sidecars(video)
            .iter()
            .map(|p| p.file_name().unwrap_or_default().to_string_lossy().into())
            .filter(|n: &String| !others.iter().any(|o| n.starts_with(o.as_str())))
            .collect();
        if dir != root {
            names.extend(["jpg", "webp", "png"].map(|e| format!("cover.{e}")));
        }
        names
    });
    names
        .into_iter()
        // Only names, never a way to another folder.
        .filter(|n| Path::new(n).file_name() == Some(n.as_ref()))
        // Other videos in the folder may show the same cover.
        .filter(|n| media.is_empty() || !n.starts_with("cover."))
        .map(|n| dir.join(n))
        .filter(|p| {
            fs::symlink_metadata(p).is_ok_and(|m| {
                let changed = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(i64::MAX, |d| d.as_secs() as i64);
                m.is_file() && changed >= since && changed <= r.saved + 2
            })
        })
        .collect()
}

/// What to say before `delete`: every file that goes.
pub fn delete_question(root: &Path, path: &Path) -> String {
    let name = |p: &Path| {
        let n = p.file_name().unwrap_or_default();
        n.to_string_lossy().into_owned()
    };
    let mut text = format!("\"{}\"\n{}\n\n", name(path), short_path(path));
    if is_link(path) {
        text += "Only this shortcut is removed. The file it leads to stays.";
        return text;
    }
    text += "This file is removed from your computer for good.";
    let (Ok(root), Some(video)) = (fs::canonicalize(root), path_inside(root, path)) else {
        return text;
    };
    let stem = video.file_stem().unwrap_or_default().to_string_lossy();
    let (mut goes, mut langs) = (Vec::new(), Vec::new());
    for f in came_along(&root, &video).iter().map(|p| name(p)) {
        // There can be a hundred subtitles, so of those only the language is said.
        let lang = f
            .strip_prefix(&*stem)
            .and_then(|r| r.strip_prefix('.'))
            .and_then(|r| r.rsplit_once('.'))
            .map(|(lang, _)| lang.to_string());
        match lang {
            Some(l) => langs.push(l),
            None => goes.push(f),
        }
    }
    if !langs.is_empty() {
        goes.push(format!("its subtitles ({})", langs.join(", ")));
    }
    if !goes.is_empty() {
        text += &format!(" So is what came with it: {}.", goes.join(" and "));
    }
    text
}

/// Deletes a download with the cover and subtitles that came with it, what the app knows about
/// it, and the folders made for it if nothing else is in them.
pub fn delete(root: &Path, path: &Path) -> Result<(), String> {
    const OUTSIDE: &str = "Refused to delete a file outside the download folder.";
    let failed = |e: std::io::Error| format!("The file couldn't be deleted: {e}");
    let root =
        fs::canonicalize(root).map_err(|e| format!("Download folder isn't available: {e}"))?;
    if is_link(path) {
        // Only the shortcut itself. What it leads to wasn't chosen.
        let dir = path.parent().and_then(|p| fs::canonicalize(p).ok());
        dir.filter(|d| d.starts_with(&root)).ok_or(OUTSIDE)?;
        return fs::remove_file(path).map_err(failed);
    }
    let video = path_inside(&root, path).ok_or(OUTSIDE)?;
    let along = came_along(&root, &video);
    let ours = Record::of(&root, &video);
    fs::remove_file(&video).map_err(failed)?;
    for f in along {
        let _ = fs::remove_file(f);
    }
    if let Some(r) = ours {
        let info = root.join(HIDDEN).join("info");
        let _ = fs::remove_file(info.join(record_name(&r.file)));
        // The video's own folder and the playlist's. One that isn't empty can't be removed.
        for dir in video.ancestors().skip(1).take(2) {
            if dir == root || !dir.starts_with(&root) || fs::remove_dir(dir).is_err() {
                break;
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default)]
struct Measure {
    length: i64,
    height: i64,
}

fn measure(path: &Path) -> Option<Measure> {
    let out = quiet(find_program("ffprobe")?)
        .args(["-v", "error", "-of", "json", "-show_entries"])
        .arg("format=duration:stream=height,codec_type:stream_disposition=attached_pic")
        .arg("-i")
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let height = v["streams"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        .filter_map(|s| s["height"].as_i64())
        .max()
        .unwrap_or(0);
    let length = v["format"]["duration"]
        .as_str()
        .and_then(|d| d.parse::<f64>().ok())
        .unwrap_or(0.0);
    Some(Measure {
        length: length.round() as i64,
        height,
    })
}

/// A picture for a downloaded file, strictly enforcing that the file lives inside `root`.
pub fn cover_in(root: &Path, key: &str) -> Option<Vec<u8>> {
    let canon_root = fs::canonicalize(root).ok()?;
    let path = local_path(key)?;
    let canon = path_inside(root, path)?;
    cover_file(&canon, real_id(key), Some(&canon_root))
}

/// A picture for a file: the video's own cover if we kept it, else a frame from the file.
#[cfg(test)]
pub fn cover(id: &str) -> Option<Vec<u8>> {
    let path = local_path(id)?;
    cover_file(path, real_id(id), None)
}

fn cover_file(path: &Path, yt: Option<&str>, bound: Option<&Path>) -> Option<Vec<u8>> {
    if let Some(parent) = path.parent() {
        if let Some(stem) = path.file_stem() {
            let stem = stem.to_string_lossy();
            for ext in ["jpg", "webp", "png"] {
                let f = parent.join(format!("{stem}.{ext}"));
                if let Ok(b) = fs::read(f) {
                    return Some(b);
                }
            }
        }
        if path.parent() != bound {
            for ext in ["jpg", "webp", "png"] {
                let f = parent.join(format!("cover.{ext}"));
                if let Ok(b) = fs::read(f) {
                    return Some(b);
                }
            }
        }
    }
    if let Some(yt) = yt.filter(|id| crate::util::is_id(id)) {
        for (checked, dir) in path.ancestors().skip(1).enumerate() {
            if let Some(root) = bound {
                if !dir.starts_with(root) {
                    break;
                }
            } else if checked >= 4 {
                break;
            }
            for ext in ["jpg", "webp", "png"] {
                let f = dir.join(HIDDEN).join("covers").join(format!("{yt}.{ext}"));
                if let Ok(b) = fs::read(f) {
                    return Some(b);
                }
            }
            if bound == Some(dir) {
                break;
            }
        }
    }
    if !path.is_file() {
        return None;
    }
    let ffmpeg = find_program("ffmpeg")?;
    // Some way in, past black openings; short files and songs give their first picture.
    ["5", "0"].into_iter().find_map(|at| {
        let out = quiet(&ffmpeg)
            .args(["-v", "error", "-ss", at, "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-vf", "scale=720:-2", "-f", "image2pipe"])
            .args(["-c:v", "mjpeg", "-"])
            .stdin(Stdio::null())
            .output()
            .ok()?;
        (out.stdout.len() > 100).then_some(out.stdout)
    })
}

// ---------------------------------------------------------------- the folder

/// The folder used until another is chosen: "hometube" inside the person's videos.
pub fn default_folder() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    let videos = if cfg!(target_os = "macos") {
        home.join("Movies")
    } else if cfg!(windows) {
        home.join("Videos")
    } else {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        fs::read_to_string(config.join("user-dirs.dirs"))
            .ok()
            .and_then(|t| xdg_videos(&t, &home))
            .unwrap_or_else(|| home.join("Videos"))
    };
    videos.join("hometube")
}

fn xdg_videos(text: &str, home: &Path) -> Option<PathBuf> {
    let v = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("XDG_VIDEOS_DIR="))?
        .trim()
        .trim_matches('"');
    let p = match v.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(v),
    };
    (p.is_absolute() && p != home).then_some(p)
}

/// Asks for a folder, and makes sure files can be put there.
pub fn choose_folder(now: &Path) -> Result<PathBuf, String> {
    let asked = Instant::now();
    let mut d = rfd::FileDialog::new().set_title("Choose where downloads go");
    if let Some(at) = now.ancestors().find(|p| p.is_dir()) {
        d = d.set_directory(at);
    }
    let Some(p) = d.pick_folder() else {
        return Err(crate::import::dialog_closed(asked));
    };
    let probe = p.join(".hometube-check");
    fs::write(&probe, b"")
        .map_err(|_| "Files can't be saved in that folder. Choose another one.")?;
    let _ = fs::remove_file(probe);
    Ok(p)
}

/// Opens the system's file manager at a file or folder.
pub fn reveal(path: &Path) -> Result<(), String> {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    if !dir.is_dir() {
        return Err("The folder is made with your first download.".into());
    }
    let mut c = if cfg!(target_os = "macos") {
        let mut c = quiet("open");
        if path.is_file() {
            c.arg("-R").arg(path);
        } else {
            c.arg(dir);
        }
        c
    } else if cfg!(windows) {
        let mut c = quiet("explorer");
        c.arg(dir);
        c
    } else {
        let mut c = quiet("xdg-open");
        c.arg(dir);
        c
    };
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(crate::util::let_go)
        .map_err(|e| format!("The folder couldn't be opened: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(o: &DlOptions) -> String {
        let r = Rules {
            sponsor_api: "https://s".into(),
            cut: vec!["sponsor".into(), "intro".into()],
            ..Default::default()
        };
        arguments(o, &r, true).unwrap().join(" ")
    }

    #[test]
    fn options_become_arguments() {
        let a = args(&DlOptions::default());
        assert!(a.contains("res:1080") && a.contains("--merge-output-format mp4/mkv"));
        assert!(!a.contains("--write-subs") && !a.contains("sponsorblock"));
        let a = args(&DlOptions {
            audio_only: true,
            audio_format: "mp3".into(),
            audio_rate: 192,
            ..Default::default()
        });
        assert!(a.contains("-x --audio-format mp3 --audio-quality 192K"));
        let a = args(&DlOptions {
            subs: true,
            sponsor: 2,
            from: "1:30".into(),
            ..Default::default()
        });
        assert!(a.contains("en(-orig|-[A-Z][A-Z])?") && a.contains("*90-inf"));
        // Segment times don't fit a part of a video.
        assert!(!a.contains("sponsorblock"));
        let a = args(&DlOptions {
            sponsor: 2,
            ..Default::default()
        });
        assert!(a.contains("--sponsorblock-remove sponsor,intro"));
    }

    #[test]
    fn clips_are_checked() {
        let clip = |a: &str, b: &str| {
            DlOptions {
                from: a.into(),
                to: b.into(),
                ..Default::default()
            }
            .clip()
        };
        assert_eq!(clip("", ""), Ok(None));
        assert_eq!(clip("0:10", "1:05"), Ok(Some((10.0, Some(65.0)))));
        assert_eq!(clip("12.5", ""), Ok(Some((12.5, None))));
        assert!(clip("1:00", "0:10").is_err());
        assert!(clip("soon", "").is_err());
    }

    #[test]
    fn ids_in_file_names() {
        assert_eq!(real_id("jNQXAC9IVRw"), Some("jNQXAC9IVRw"));
        let f = "file:/v/hometube/Me [at] the zoo [jNQXAC9IVRw] (2).mp4";
        assert_eq!(real_id(f), Some("jNQXAC9IVRw"));
        assert_eq!(real_id("file:/v/[jNQXAC9IVRw]/holiday.mp4"), None);
        assert_eq!(real_id("file:/v/broken [jNQXAC9IVRw"), None);
        assert_eq!(title_from(Path::new("/v/Zoo [jNQXAC9IVRw].mp4")), "Zoo");
        assert_eq!(title_from(Path::new("/v/Trip [2024].mp4")), "Trip [2024]");
    }

    // Only Linux has this file, and its paths don't count as whole ones on Windows.
    #[cfg(unix)]
    #[test]
    fn the_videos_folder_is_found() {
        let home = Path::new("/home/a");
        let t = "# x\nXDG_VIDEOS_DIR=\"$HOME/Filme\"\n";
        assert_eq!(xdg_videos(t, home), Some("/home/a/Filme".into()));
        assert_eq!(xdg_videos("XDG_VIDEOS_DIR=\"$HOME/\"", home), None);
    }

    #[test]
    fn finished_files_are_moved_found_and_deleted() {
        let root = std::env::temp_dir().join(format!("hometube-dl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let job = Job {
            id: 1,
            video: Video {
                id: "jNQXAC9IVRw".into(),
                ..Default::default()
            },
            opts: DlOptions::default(),
            once: Default::default(),
            root: root.clone(),
            folder: "List".into(),
            state: State::Running,
            batch_id: None,
            index: None,
            index_width: 0,
            got: 0,
            total: 0,
            speed: 0.0,
            eta: 0,
            stage: String::new(),
            error: String::new(),
        };
        let work = work_dir(&job);
        for round in 1..=2 {
            fs::create_dir_all(work.join("cover")).unwrap();
            let made = work.join("Zoo [jNQXAC9IVRw].mp4");
            fs::write(&made, b"x").unwrap();
            fs::write(work.join("Zoo [jNQXAC9IVRw].en.srt"), b"s").unwrap();
            fs::write(work.join("cover/jNQXAC9IVRw.jpg"), b"c").unwrap();
            let info = serde_json::json!({"title": "Zoo", "duration": 19, "height": 240,
                "filepath": made.to_str().unwrap()});
            assert_eq!(finish(&job, &info, &work).unwrap(), "Zoo");
            clear_work(&job);
            let (items, unknown) = scan(&root, &HashMap::new());
            assert_eq!(items.len(), round, "a second copy never replaces the first");
            assert!(unknown.is_empty());
            assert_eq!(items[0].height, 240);
            assert_eq!(items[0].yt_id.as_deref(), Some("jNQXAC9IVRw"));
        }
        assert!(root.join("List/Zoo/Zoo.mp4").is_file());
        assert!(root.join("List/Zoo/Zoo.en.srt").is_file());
        assert!(root.join("List/Zoo/cover.jpg").is_file());
        assert!(root.join("List/Zoo (2)/Zoo.mp4").is_file());
        assert!(root.join("List/Zoo (2)/Zoo.en.srt").is_file());
        assert!(root.join("List/Zoo (2)/cover.jpg").is_file());

        let (items, _) = scan(&root, &HashMap::new());
        let lib = Library::new(&Context::default());
        lib.shelf.lock().unwrap().root = root.clone();
        lib.put(&root, items.clone());
        assert!(lib.find("jNQXAC9IVRw").is_some());
        assert!(lib.find_in_folder("List", "jNQXAC9IVRw").is_some());
        assert!(lib.find_in_folder("Other", "jNQXAC9IVRw").is_none());

        let one = items.iter().find(|i| !i.folder.contains("(2)")).unwrap();
        assert_eq!(one.folder, "List/Zoo");
        assert_eq!(lib.yt_id_for(&one.video.id), Some("jNQXAC9IVRw".into()));
        assert_eq!(sidecars(&one.path).len(), 1);
        assert_eq!(cover(&one.video.id), Some(b"c".to_vec()));
        assert_eq!(cover_in(&root, &one.video.id), Some(b"c".to_vec()));
        let d = local_details(Some(one), &one.video, Vec::new()).unwrap();
        assert_eq!(d.captions[0].lang, "en");

        delete(&root, &one.path).unwrap();
        assert!(
            !root.join("List/Zoo").exists(),
            "empty per-video folder removed"
        );
        let (items, _) = scan(&root, &HashMap::new());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].folder, "List/Zoo (2)");
        assert_eq!(sidecars(&items[0].path).len(), 1);

        delete(&root, &items[0].path).unwrap();
        assert!(!root.join("List/Zoo (2)").exists());
        assert!(!root.join("List").exists(), "empty playlist folder removed");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_flat_downloads_remain_discoverable_playable_and_deletable() {
        let root = std::env::temp_dir().join(format!(
            "hometube-dl-legacy-{}-{}",
            crate::util::now_ms(),
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(HIDDEN).join("covers")).unwrap();
        let video = root.join("Old [jNQXAC9IVRw].mp4");
        let sub = root.join("Old [jNQXAC9IVRw].en.srt");
        let cov = root.join(HIDDEN).join("covers").join("jNQXAC9IVRw.jpg");
        fs::write(&video, b"v").unwrap();
        fs::write(&sub, b"s").unwrap();
        fs::write(&cov, b"legacy-cover").unwrap();
        let record = Record {
            file: "Old [jNQXAC9IVRw].mp4".into(),
            video: Video {
                id: "jNQXAC9IVRw".into(),
                title: "Old".into(),
                length: 19,
                ..Default::default()
            },
            saved: now(),
            ..Default::default()
        };
        record.save(&root);

        let (items, _) = scan(&root, &HashMap::new());
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.path, video, "legacy file is never moved");
        assert_eq!(item.folder, "");
        assert_eq!(item.yt_id.as_deref(), Some("jNQXAC9IVRw"));
        assert_eq!(sidecars(&item.path), vec![sub.clone()]);
        assert_eq!(
            cover_in(&root, &item.video.id),
            Some(b"legacy-cover".to_vec())
        );
        let d = local_details(Some(item), &item.video, Vec::new()).unwrap();
        assert_eq!(d.captions[0].lang, "en");

        delete(&root, &item.path).unwrap();
        assert!(!video.exists());
        assert!(!sub.exists());
        assert!(root.is_dir(), "root download folder is never removed");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn playlist_batch_numbers_and_skips_existing() {
        let base = std::env::temp_dir().join(format!(
            "hometube-dl-batch-{}-{}",
            crate::util::now_ms(),
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let data = base.join("data");
        let root = base.join("videos");
        let d = Downloads::new(&Context::default(), &data, Rules::default(), false, true);
        d.closing.store(true, Ordering::SeqCst);

        let existing_item = Item {
            path: root.join("My Playlist/01 - First/First.mp4"),
            video: Video {
                id: format!(
                    "{FILE}{}",
                    root.join("My Playlist/01 - First/First.mp4").display()
                ),
                title: "First".into(),
                ..Default::default()
            },
            yt_id: Some("jNQXAC9IVRw".into()),
            folder: "My Playlist/01 - First".into(),
            ..Default::default()
        };
        d.library.shelf.lock().unwrap().root = root.clone();
        d.library.put(&root, vec![existing_item]);

        let mk = |id: &str, title: &str| Video {
            id: id.into(),
            title: title.into(),
            ..Default::default()
        };
        let list = vec![
            mk("jNQXAC9IVRw", "First"),
            mk("aqz-KE-bpKQ", "Second"),
            mk("dQw4w9WgXcQ", "Third"),
            mk("not-valid", "Invalid"),
        ];
        let summary = d
            .add_batch(
                list.clone(),
                DlOptions::default(),
                root.clone(),
                "My Playlist",
                true,
            )
            .unwrap();
        assert_eq!(
            summary,
            BatchSummary {
                queued: 2,
                skipped: 1
            }
        );

        let jobs = d.jobs();
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].index, Some(2));
        assert_eq!(jobs[0].index_width, 2);
        assert_eq!(jobs[1].index, Some(3));
        assert_eq!(jobs[1].index_width, 2);

        let batches = d.batches();
        assert_eq!(batches.len(), 1);
        let bid = batches[0].id;
        assert_eq!(batches[0].total, 3);
        assert_eq!(batches[0].done, 0);
        assert_eq!(batches[0].skipped, 1);

        // Adding again skips the one in the library and the two already queued.
        let again = d
            .add_batch(
                list,
                DlOptions::default(),
                root.clone(),
                "My Playlist",
                true,
            )
            .unwrap();
        assert_eq!(
            again,
            BatchSummary {
                queued: 0,
                skipped: 3
            }
        );
        assert_eq!(d.batches().len(), 1);

        // Reload persists both jobs and batches.
        let reloaded = Downloads::new(&Context::default(), &data, Rules::default(), false, true);
        assert_eq!(reloaded.batches().len(), 1);
        assert_eq!(reloaded.jobs().len(), 2);
        assert_eq!(reloaded.jobs()[0].index, Some(2));

        // Pause, resume, and cancel batch.
        d.pause_batch(bid);
        assert!(d.jobs().iter().all(|j| j.state == State::Paused));
        d.resume_batch(bid);
        assert!(d.jobs().iter().all(|j| j.state == State::Waiting));
        d.cancel_batch(bid);
        assert!(d.jobs().is_empty());
        assert!(d.batches().is_empty());

        // Legacy Vec<Job> downloads.json still loads cleanly.
        let legacy_job = vec![Job {
            id: 42,
            video: mk("aqz-KE-bpKQ", "Legacy"),
            opts: DlOptions::default(),
            once: Default::default(),
            root: root.clone(),
            folder: String::new(),
            state: State::Waiting,
            batch_id: None,
            index: None,
            index_width: 0,
            got: 0,
            total: 0,
            speed: 0.0,
            eta: 0,
            stage: String::new(),
            error: String::new(),
        }];
        fs::write(
            data.join("downloads.json"),
            serde_json::to_vec(&legacy_job).unwrap(),
        )
        .unwrap();
        let legacy_dl = Downloads::new(&Context::default(), &data, Rules::default(), false, true);
        assert_eq!(legacy_dl.jobs().len(), 1);
        assert_eq!(legacy_dl.jobs()[0].state, State::Paused);
        assert!(legacy_dl.batches().is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn vtt_sidecars_convert_to_srt_in_finish() {
        let root = std::env::temp_dir().join(format!(
            "hometube-dl-vtt-{}-{}",
            crate::util::now_ms(),
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let job = Job {
            id: 1,
            video: Video {
                id: "jNQXAC9IVRw".into(),
                title: "Talk".into(),
                ..Default::default()
            },
            opts: DlOptions::default(),
            once: Default::default(),
            root: root.clone(),
            folder: "Series".into(),
            state: State::Running,
            batch_id: Some(1),
            index: Some(1),
            index_width: 2,
            got: 0,
            total: 0,
            speed: 0.0,
            eta: 0,
            stage: String::new(),
            error: String::new(),
        };
        let work = work_dir(&job);
        fs::create_dir_all(work.join("cover")).unwrap();
        let made = work.join("Talk.mp4");
        fs::write(&made, b"video").unwrap();
        fs::write(
            work.join("Talk.en.vtt"),
            "WEBVTT\n\n00:00:01.000 --> 00:00:03.500\nHello world\n",
        )
        .unwrap();
        fs::write(work.join("cover/jNQXAC9IVRw.webp"), b"img").unwrap();
        let info = serde_json::json!({
            "title": "Talk",
            "duration": 10,
            "height": 720,
            "filepath": made.to_str().unwrap()
        });
        assert_eq!(finish(&job, &info, &work).unwrap(), "Talk");
        clear_work(&job);

        let dest = root.join("Series/01 - Talk");
        assert!(dest.join("Talk.mp4").is_file());
        assert!(dest.join("cover.webp").is_file());
        assert!(!dest.join("Talk.en.vtt").exists());
        let srt = fs::read_to_string(dest.join("Talk.en.srt")).unwrap();
        assert!(!srt.contains("WEBVTT"));
        assert!(srt.contains("00:00:01,000 --> 00:00:03,500"));
        assert!(srt.contains("Hello world"));
        let _ = fs::remove_dir_all(&root);
    }

    /// An empty folder for one test.
    fn empty(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hometube-dl-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn job(root: &Path, id: u64, title: &str) -> Job {
        Job {
            id,
            video: Video {
                id: "jNQXAC9IVRw".into(),
                title: title.into(),
                ..Default::default()
            },
            opts: DlOptions::default(),
            once: Default::default(),
            root: root.into(),
            folder: String::new(),
            state: State::Running,
            batch_id: None,
            index: None,
            index_width: 0,
            got: 0,
            total: 0,
            speed: 0.0,
            eta: 0,
            stage: String::new(),
            error: String::new(),
        }
    }

    /// A download as yt-dlp leaves it in the work folder, and what it says about it.
    fn made(job: &Job, others: &[&str]) -> Value {
        let work = work_dir(job);
        fs::create_dir_all(work.join("cover")).unwrap();
        for f in others {
            fs::write(work.join(f), b"from yt-dlp").unwrap();
        }
        let video = work.join(format!("{}.mp4", job.video.title));
        fs::write(&video, b"video").unwrap();
        serde_json::json!({"title": job.video.title, "duration": 19, "height": 240,
            "filepath": video.to_str().unwrap()})
    }

    #[test]
    fn deleting_a_video_leaves_the_persons_own_files() {
        let root = empty("own-files");
        fs::create_dir_all(root.join("Trip")).unwrap();
        let own = [
            "holiday.jpg",
            "holiday.png",
            "holiday.en.srt",
            "Trip/cover.jpg",
            "Trip/film.srt",
        ];
        for f in own.iter().chain(&["holiday.mp4", "Trip/film.mkv"]) {
            fs::write(root.join(f), b"mine").unwrap();
        }
        delete(&root, &root.join("holiday.mp4")).unwrap();
        delete(&root, &root.join("Trip/film.mkv")).unwrap();
        assert!(!root.join("holiday.mp4").exists() && !root.join("Trip/film.mkv").exists());
        let gone: Vec<_> = own.iter().filter(|f| !root.join(f).exists()).collect();
        assert!(gone.is_empty(), "deleted along with the video: {gone:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_download_never_replaces_or_claims_the_persons_own_files() {
        let root = empty("own-cover");
        fs::create_dir_all(root.join("Trip")).unwrap();
        fs::write(root.join("Trip/cover.jpg"), b"mine").unwrap();
        fs::write(root.join("Trip/Trip.en.srt"), b"mine").unwrap();
        let j = job(&root, 1, "Trip");
        let info = made(&j, &["cover/a.jpg", "Trip.en.srt", "Trip.fr.srt"]);
        finish(&j, &info, &work_dir(&j)).unwrap();
        let read = |f: &str| fs::read(root.join("Trip").join(f)).ok();
        assert_eq!(read("cover.jpg").as_deref(), Some(&b"mine"[..]));
        assert_eq!(read("Trip.en.srt").as_deref(), Some(&b"mine"[..]));
        assert!(read("Trip.fr.srt").is_some());
        delete(&root, &root.join("Trip/Trip.mp4")).unwrap();
        assert!(read("Trip.mp4").is_none() && read("Trip.fr.srt").is_none());
        assert_eq!(read("cover.jpg").as_deref(), Some(&b"mine"[..]));
        assert_eq!(read("Trip.en.srt").as_deref(), Some(&b"mine"[..]));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_question_names_everything_that_goes() {
        let root = empty("question");
        let j = job(&root, 1, "Zoo");
        let info = made(&j, &["cover/a.jpg", "Zoo.en.srt", "Zoo.pt-BR.srt"]);
        finish(&j, &info, &work_dir(&j)).unwrap();
        fs::write(root.join("Zoo/notes.txt"), b"mine").unwrap();
        fs::write(root.join("Zoo/Zoo.jpg"), b"mine").unwrap();
        let video = root.join("Zoo/Zoo.mp4");
        let q = delete_question(&root, &video);
        assert!(q.contains("\"Zoo.mp4\"") && q.contains("cover.jpg"), "{q}");
        assert!(q.contains("en") && q.contains("pt-BR"), "{q}");
        assert!(!q.contains("notes.txt") && !q.contains("Zoo.jpg"), "{q}");
        delete(&root, &video).unwrap();
        let mut left: Vec<_> = fs::read_dir(root.join("Zoo"))
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["Zoo.jpg", "notes.txt"]);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("Zoo/Zoo.jpg", root.join("link.mp4")).unwrap();
            assert!(delete_question(&root, &root.join("link.mp4")).contains("shortcut"));
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn older_downloads_take_only_what_was_made_with_them() {
        let root = empty("older");
        let j = job(&root, 1, "Zoo");
        let info = made(&j, &["cover/a.jpg", "Zoo.en.srt"]);
        finish(&j, &info, &work_dir(&j)).unwrap();
        let video = fs::canonicalize(root.join("Zoo/Zoo.mp4")).unwrap();
        let top = fs::canonicalize(&root).unwrap();
        // As versions before this one wrote it down.
        let mut r = Record::of(&top, &video).unwrap();
        r.beside = None;
        r.save(&root);
        fs::write(root.join("Zoo/Zoo.jpg"), b"mine").unwrap();
        assert_eq!(came_along(&top, &video).len(), 2);
        // Put there or changed later, or there long before: not the app's.
        for saved in [r.saved - 3600, r.saved + 2 * 24 * 3600] {
            let r = Record { saved, ..r.clone() };
            r.save(&root);
            assert!(came_along(&top, &video).is_empty());
        }
        // A list that was tampered with doesn't lead anywhere else.
        r.beside = Some(vec!["../elsewhere.jpg".into(), "..".into(), "".into()]);
        r.save(&root);
        fs::write(root.join("elsewhere.jpg"), b"mine").unwrap();
        assert!(came_along(&top, &video).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn deleting_a_shortcut_leaves_the_original() {
        use std::os::unix::fs::symlink;
        let base = empty("shortcut");
        let root = base.join("downloads");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("sub/original.mp4"), b"v").unwrap();
        fs::write(base.join("elsewhere.mp4"), b"v").unwrap();
        symlink("sub/original.mp4", root.join("inside.mp4")).unwrap();
        symlink(base.join("elsewhere.mp4"), root.join("outside.mp4")).unwrap();
        for link in ["inside.mp4", "outside.mp4"] {
            delete(&root, &root.join(link)).unwrap();
            assert!(fs::symlink_metadata(root.join(link)).is_err(), "{link}");
        }
        assert!(root.join("sub/original.mp4").is_file());
        assert!(base.join("elsewhere.mp4").is_file());
        // A shortcut that lies outside is none of the app's business.
        symlink("downloads/sub/original.mp4", base.join("link.mp4")).unwrap();
        assert!(delete(&root, &root.join("../link.mp4")).is_err());
        assert!(fs::symlink_metadata(base.join("link.mp4")).is_ok());
        let _ = fs::remove_dir_all(&base);
    }

    /// The queue as the app has it, but nothing in it starts.
    fn resting(data: &Path) -> Downloads {
        let d = Downloads::new(&Context::default(), data, Rules::default(), false, true);
        d.closing.store(true, Ordering::SeqCst);
        d
    }

    fn some_videos(n: usize) -> Vec<Video> {
        (0..n)
            .map(|i| Video {
                id: format!("a{i:010}"),
                title: format!("Video {i}"),
                desc: "x".repeat(500),
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn the_list_survives_many_saves_at_once() {
        let data = empty("saves");
        for round in 0..20 {
            let d = resting(&data);
            d.add_batch(
                some_videos(100),
                DlOptions::default(),
                data.join("dl"),
                "List",
                false,
            )
            .unwrap();
            let ids: Vec<u64> = d.jobs().iter().map(|j| j.id).collect();
            // As when the app closes: several end in the same moment, and each one saves.
            std::thread::scope(|s| {
                for id in &ids[..5] {
                    let d = &d;
                    s.spawn(move || d.cancel(*id));
                }
            });
            let kept = resting(&data);
            assert_eq!(kept.jobs().len(), 95, "round {round}");
            assert_eq!(kept.batches().len(), 1);
            kept.cancel_batch(kept.batches()[0].id);
        }
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn one_bad_entry_keeps_the_rest_of_the_list() {
        let data = empty("bad-entry");
        let file = data.join("downloads.json");
        let d = resting(&data);
        d.add_batch(
            some_videos(5),
            DlOptions::default(),
            data.join("dl"),
            "List",
            false,
        )
        .unwrap();
        let text = fs::read_to_string(&file).unwrap();
        let mut v: Value = serde_json::from_str(&text).unwrap();
        v["jobs"][2]["state"] = "Sleeping".into();
        let bad = v.to_string();
        fs::write(&file, &bad).unwrap();
        let d = resting(&data);
        let titles: Vec<String> = d.jobs().into_iter().map(|j| j.video.title).collect();
        assert_eq!(titles, ["Video 0", "Video 1", "Video 3", "Video 4"]);
        assert_eq!(d.batches().len(), 1);
        d.remember();
        let copy = fs::read_to_string(data.join("downloads.json.damaged")).unwrap();
        assert_eq!(copy, bad, "what couldn't be read is still there");
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn a_damaged_list_is_kept_as_a_copy() {
        let data = empty("bad-list");
        let copy = data.join("downloads.json.damaged");
        // A list that is whole, or not there yet, leaves no copy.
        let d = resting(&data);
        d.add_batch(
            some_videos(3),
            DlOptions::default(),
            data.join("dl"),
            "List",
            false,
        )
        .unwrap();
        assert_eq!(resting(&data).jobs().len(), 3);
        assert!(!copy.exists());
        let whole = fs::read(data.join("downloads.json")).unwrap();
        for bad in [&whole[..whole.len() / 2], b"", b"null", b"{\"jobs\":7}"] {
            fs::write(data.join("downloads.json"), bad).unwrap();
            let d = resting(&data);
            assert!(d.jobs().is_empty());
            d.remember();
            assert!(fs::read(&copy).is_ok_and(|c| c == bad));
        }
        let _ = fs::remove_dir_all(&data);
    }

    /// The queue with a stand-in for yt-dlp, a script that knows `says` and `$dir`, the folder it
    /// was told to work in. Like the real one, it cleans the names of folders it is given. What
    /// it was asked is noted beside it.
    #[cfg(unix)]
    fn with_stand_in(base: &Path, proxy: &str, script: &str) -> Downloads {
        let tools = base.join("tools");
        fs::create_dir_all(&tools).unwrap();
        let text = format!(
            r#"#!/bin/sh
echo "$@" >> "$0.asked"
dir=.
while [ $# -gt 0 ]; do
  [ "$1" = --paths ] && dir=$(printf %s "$2" | sed -E 's/[:?"]/#/g; s/[. ](\/|$)/#\1/g; s#\$HOME#/home#')
  shift
done
mkdir -p "$dir"
says() {{ printf '\001M{{"title":"Talk","filepath":"%s"}}\n' "$1"; }}
{script}
"#
        );
        // Written by another program: one this program has open for writing can't be started, and
        // tests running beside this one may hold on to it for a moment.
        let write = r#"printf %s "$1" > "$2" && chmod +x "$2""#;
        let done = Command::new("sh")
            .args(["-c", write, "sh", &text])
            .arg(tools.join("yt-dlp"))
            .status();
        assert!(done.unwrap().success());
        let rules = Rules {
            auto_update_tools: false,
            proxy: proxy.into(),
            ..Default::default()
        };
        let mut d = Downloads::new(&Context::default(), &base.join("data"), rules, false, true);
        d.tools.dir = tools;
        d
    }

    #[cfg(unix)]
    fn wait(d: &Downloads) {
        let since = Instant::now();
        while !d.q.lock().unwrap().live.is_empty() {
            assert!(since.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[cfg(unix)]
    fn download_with(base: &Path, root: &Path, opts: DlOptions, script: &str) -> Downloads {
        let d = with_stand_in(base, "", script);
        let v = job(root, 1, "Talk").video;
        d.add(v, opts, root.into(), "").unwrap();
        wait(&d);
        d
    }

    #[test]
    fn a_part_of_a_video_never_goes_around_the_proxy() {
        let ask = |proxy: &str, from: &str| {
            let r = Rules {
                proxy: proxy.into(),
                ..Default::default()
            };
            let o = DlOptions {
                from: from.into(),
                ..Default::default()
            };
            arguments(&o, &r, true)
        };
        for proxy in ["socks5://me:secret@127.0.0.1:9", "socks4://127.0.0.1:9"] {
            // Whole videos too: some come in pieces that yt-dlp leaves to ffmpeg.
            for from in ["0:10", ""] {
                let a = ask(proxy, from).unwrap();
                let at = a
                    .iter()
                    .position(|x| x == "--proxy")
                    .expect("no proxy at all");
                assert!(a[at + 1].starts_with("http://"), "{}", a[at + 1]);
                assert!(!a.join(" ").contains("socks"));
            }
        }
        assert!(!ask("", "0:10").unwrap().contains(&"--proxy".to_string()));
        for proxy in ["sock5://127.0.0.1:9", "://", "a b", "https://127.0.0.1:9"] {
            assert!(ask(proxy, "0:10").is_err(), "{proxy}");
        }
    }

    /// Everything that starts yt-dlp, one after the other, and what came of it.
    #[cfg(unix)]
    fn ask_everything(base: &Path, proxy: &str) -> (Vec<String>, String) {
        let d = with_stand_in(base, proxy, "exit 1");
        let id = "jNQXAC9IVRw";
        let mut errors = vec![
            d.probe(id).unwrap_err(),
            d.fetch_ytdlp_details(id).unwrap_err(),
            d.fetch_subtitle_ytdlp(id, "en", &base.join("subs"))
                .unwrap_err(),
        ];
        let root = base.join("downloads");
        let v = job(&root, 1, "Talk").video;
        d.add(v, DlOptions::default(), root, "").unwrap();
        wait(&d);
        errors.push(d.jobs()[0].error.clone());
        let asked = fs::read_to_string(base.join("tools/yt-dlp.asked")).unwrap_or_default();
        (errors, asked)
    }

    #[cfg(unix)]
    #[test]
    fn yt_dlp_does_not_start_with_a_proxy_nobody_can_read() {
        let base = empty("bad-proxy");
        let (errors, asked) = ask_everything(&base, "sock5://127.0.0.1:9");
        assert_eq!(asked, "", "it was started");
        for e in errors {
            assert!(e.contains("Invalid proxy address"), "{e}");
        }
        assert!(fs::read_dir(base.join("subs")).map_or(true, |mut d| d.next().is_none()));
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn the_password_of_the_proxy_is_not_in_the_list_of_programs() {
        for proxy in [
            "http://me:secret@127.0.0.1:9",
            "socks5://me:secret@127.0.0.1:9",
        ] {
            let base = empty("password");
            let (_, asked) = ask_everything(&base, proxy);
            assert_eq!(asked.lines().count(), 4);
            assert!(
                asked.lines().all(|l| l.contains("--proxy http://")),
                "{asked}"
            );
            assert!(!asked.contains("secret"), "{asked}");
            let _ = fs::remove_dir_all(&base);
        }
    }

    #[cfg(unix)]
    #[test]
    fn downloads_arrive_in_folders_with_any_name() {
        let base = empty("names");
        for name in [
            "Plain",
            "My: videos",
            "What?",
            "a \"b\" c",
            "Etc.",
            "trail ",
            "$HOME films",
            "~",
            "~old",
            "50% off %(title)s",
            "-x",
            "a: b/c",
            "日本: x",
        ] {
            let root = base.join(name);
            let d = download_with(
                &base,
                &root,
                DlOptions::default(),
                r#"echo x > "$dir/Talk.mp4"; says "$dir/Talk.mp4""#,
            );
            assert!(
                matches!(d.news(), Some(News::Done(_))),
                "{name}: {:?}",
                d.jobs()
            );
            assert!(root.join("Talk/Talk.mp4").is_file(), "not in {name:?}");
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_missing_piece_stops_the_download() {
        for o in [
            DlOptions::default(),
            DlOptions {
                audio_only: true,
                ..Default::default()
            },
        ] {
            let a = arguments(&o, &Rules::default(), true).unwrap();
            assert!(a.contains(&"--abort-on-unavailable-fragments".to_string()));
            assert!(a.contains(&"ffmpeg:-loglevel warning".to_string()));
        }
    }

    #[test]
    fn a_piece_that_ffmpeg_leaves_out_is_noticed() {
        let tried = "[hls @ 0x1] Failed to open segment 5 of playlist 0\n";
        let gone = "[hls @ 0x1] Segment 5 of playlist 0 failed too many times, skipping\n";
        assert!(left_out(&format!("{tried}{tried}{gone}"), || true));
        assert!(left_out(
            "[dash @ 0x1] Failed to open fragment of playlist\n",
            || true
        ));
        // It was there at the second try, but older ones have none.
        assert!(!left_out(tried, || true));
        assert!(left_out(tried, || false));
        for fine in [
            "",
            "[http @ 0x1] HTTP error 404 Not Found",
            "Opening 'g1.ts'",
        ] {
            assert!(!left_out(fine, || false), "{fine}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_part_with_a_hole_is_not_a_finished_download() {
        let base = empty("hole");
        let root = base.join("downloads");
        let part = DlOptions {
            from: "0:05".into(),
            to: "0:50".into(),
            ..Default::default()
        };
        let script = r#"echo '[hls @ 0x1] Segment 5 of playlist 0 failed too many times, skipping' >&2
echo x > "$dir/Talk.mp4"; says "$dir/Talk.mp4""#;
        let d = download_with(&base, &root, part, script);
        let jobs = d.jobs();
        assert_eq!(jobs[0].error, PIECE_MISSING);
        assert!(
            !work_dir(&jobs[0]).exists(),
            "or it would count as finished"
        );
        assert!(scan(&root, &HashMap::new()).0.is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_conversion_is_not_a_finished_download() {
        let base = empty("conversion");
        let music = DlOptions {
            audio_only: true,
            ..Default::default()
        };
        let run = |name: &str, opts: &DlOptions, script: &str| {
            let base = base.join(name);
            let root = base.join("downloads");
            let d = download_with(&base, &root, opts.clone(), script);
            let saved = scan(&root, &HashMap::new()).0.len();
            (d.jobs().first().map(|j| j.error.clone()), saved)
        };
        // Asked for an MP3. The real one says this too, then goes on with the file it has.
        let failed = "echo 'ERROR: Postprocessing: Conversion failed!' >&2; exit 1";
        let video = format!(r#"echo x > "$dir/Talk.mp4"; says "$dir/Talk.mp4"; {failed}"#);
        let (error, saved) = run("video", &music, &video);
        assert!(error.is_some_and(|e| e.contains("saved as MP3")));
        assert_eq!(saved, 0);
        // The song is there, only something small like its cover went wrong.
        let song = format!(r#"echo x > "$dir/Talk.mp3"; says "$dir/Talk.mp3"; {failed}"#);
        assert_eq!(run("song", &music, &song), (None, 1));
        assert_eq!(run("film", &DlOptions::default(), &video), (None, 1));
        // Nothing was made: the reason is worth more than "went missing".
        let none = r#"says "$dir/Talk.mp4"; echo 'ERROR: No space left on device' >&2; exit 1"#;
        let (error, _) = run("none", &DlOptions::default(), none);
        assert!(error.is_some_and(|e| e.contains("disk is full")));
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn trying_again_starts_a_video_in_pieces_from_the_beginning() {
        let base = empty("pieces");
        for (name, more, kept) in [("whole", "", true), ("pieces", "Talk.mp4.ytdl", false)] {
            let root = base.join(name).join("downloads");
            let script = format!(
                r#"for f in Talk.mp4.part {more}; do echo x > "$dir/$f"; done
echo 'ERROR: fragment 6 not found, unable to continue' >&2; exit 1"#
            );
            let o = DlOptions::default();
            let d = download_with(&base.join(name), &root, o, &script);
            let part = work_dir(&d.jobs()[0]).join("Talk.mp4.part");
            assert_eq!(part.exists(), kept, "{name}");
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_file_in_another_place_is_not_a_finished_download() {
        let base = empty("elsewhere");
        let j = job(&base.join("downloads"), 1, "Talk");
        made(&j, &[]);
        fs::write(base.join("Talk.mp4"), b"video").unwrap();
        let info = serde_json::json!({"title": "Talk", "filepath": base.join("Talk.mp4")});
        let e = finish(&j, &info, &work_dir(&j)).unwrap_err();
        assert!(e.contains("went missing"), "{e}");
        assert!(base.join("Talk.mp4").is_file());
        assert!(scan(&j.root, &HashMap::new()).0.is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    /// Really downloads a 19-second video, so it needs the internet:
    /// `cargo test real_ -- --ignored`
    fn real(tag: &str, opts: DlOptions, hiccup: bool) -> (PathBuf, Vec<Item>) {
        let root = std::env::temp_dir().join(format!("hometube-{tag}-{}", std::process::id()));
        let rules = Rules {
            at_once: 1,
            // Slow enough to be caught halfway.
            limit: if hiccup { 60 } else { 0 },
            sponsor_api: "https://sponsor.ajay.app".into(),
            ..Default::default()
        };
        let d = Downloads::new(&Context::default(), &root.join("data"), rules, false, true);
        let v = Video {
            id: "jNQXAC9IVRw".into(),
            ..Default::default()
        };
        let folder = root.join("videos");
        d.add(v, opts, folder.clone(), "").unwrap();
        let since = Instant::now();
        let mut paused = false;
        loop {
            std::thread::sleep(Duration::from_millis(50));
            assert!(since.elapsed() < Duration::from_secs(50), "{:?}", d.jobs());
            match d.news() {
                Some(News::Done(t)) => break assert_eq!(t, "Me at the zoo"),
                Some(News::Failed(_)) => panic!("{:?}", d.jobs()),
                None => {}
            }
            let j = d.jobs();
            if hiccup && !paused && j.first().is_some_and(|j| j.got > 50_000) {
                paused = true;
                assert_eq!(j[0].video.title, "Me at the zoo");
                assert!(j[0].total >= j[0].got);
                d.pause(j[0].id);
                std::thread::sleep(Duration::from_millis(1500));
                assert_eq!(d.jobs()[0].state, State::Paused);
                assert!(d.q.lock().unwrap().pids.is_empty(), "it really stopped");
                assert!(work_dir(&j[0]).is_dir(), "what was there is kept");
                // As after closing the app: the list is still there, and paused.
                let kept: SavedQueue =
                    serde_json::from_slice(&fs::read(root.join("data/downloads.json")).unwrap())
                        .unwrap();
                assert_eq!(kept.jobs.len(), 1);
                d.set_rules(Rules {
                    at_once: 1,
                    ..Default::default()
                });
                d.resume(j[0].id);
            }
        }
        assert_eq!(paused, hiccup);
        assert!(d.jobs().is_empty());
        let (items, _) = scan(&folder, &HashMap::new());
        (root, items)
    }

    #[test]
    #[ignore]
    fn real_video_with_subtitles_after_a_pause() {
        let o = DlOptions {
            subs: true,
            ..Default::default()
        };
        let (root, items) = real("video", o, true);
        let i = &items[0];
        assert!(i.path.ends_with("Me at the zoo/Me at the zoo.mp4"));
        assert_eq!((i.height, i.video.length), (240, 19));
        assert_eq!(i.video.author, "jawed");
        assert!(!sidecars(&i.path).is_empty(), "subtitles");
        assert!(cover(&i.video.id).is_some(), "cover");
        let m = measure(&i.path).unwrap();
        assert_eq!((m.height, m.length), (240, 19));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore]
    fn real_music() {
        let o = DlOptions {
            audio_only: true,
            channel_folder: true,
            naming: 1,
            ..Default::default()
        };
        let (root, items) = real("music", o, false);
        assert!(items[0].audio && items[0].folder == "jawed/jawed - Me at the zoo");
        assert!(items[0].path.ends_with("jawed - Me at the zoo.mp3"));
        assert_eq!(measure(&items[0].path).unwrap().height, 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore]
    fn real_part_as_mkv() {
        let o = DlOptions {
            from: "0:05".into(),
            to: "0:10".into(),
            container: "mkv".into(),
            sponsor: 2,
            ..Default::default()
        };
        let (root, items) = real("part", o, false);
        assert!(items[0].cut && (4..=6).contains(&items[0].video.length));
        assert!(items[0].path.extension().unwrap() == "mkv");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore]
    fn real_webm_with_sponsor_chapters_and_cancel() {
        let o = DlOptions {
            container: "webm".into(),
            sponsor: 1,
            codec: "vp9".into(),
            ..Default::default()
        };
        let (root, items) = real("webm", o, false);
        assert!(items[0].path.extension().unwrap() == "webm");
        let rules = Rules {
            at_once: 1,
            limit: 30,
            ..Default::default()
        };
        let d = Downloads::new(&Context::default(), &root.join("data"), rules, true, true);
        let v = Video {
            id: "jNQXAC9IVRw".into(),
            ..Default::default()
        };
        let folder = root.join("other");
        d.add(v, DlOptions::default(), folder.clone(), "").unwrap();
        let since = Instant::now();
        while d.jobs()[0].got == 0 {
            assert!(since.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(50));
        }
        let j = d.jobs()[0].clone();
        d.cancel(j.id);
        while d.q.lock().unwrap().live.contains(&j.id) {
            assert!(since.elapsed() < Duration::from_secs(40));
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!work_dir(&j).exists(), "nothing is left behind");
        assert!(scan(&folder, &HashMap::new()).0.is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    #[ignore]
    fn real_tool_is_fetched_and_asked() {
        let dir = std::env::temp_dir().join(format!("hometube-tool-{}", std::process::id()));
        let tools = Tools {
            dir: dir.clone(),
            busy: Arc::default(),
        };
        assert_eq!(tools.version(), None);
        let v = tools.update("").unwrap();
        assert_eq!(tools.version(), Some(v));
        let out = tools
            .ready("", true)
            .unwrap()
            .command()
            .arg("--version")
            .output();
        assert!(out.unwrap().status.success());
        let _ = fs::remove_dir_all(dir);
        let d = Downloads::new(
            &Context::default(),
            &dir_none(),
            Rules::default(),
            true,
            true,
        );
        let p = d.probe("jNQXAC9IVRw").unwrap();
        assert_eq!((p.heights[0].0, p.length), (240, 19));
        assert!(p.heights[0].1 > 100_000 && p.langs.contains(&"en".to_string()));
        assert!(d.probe("aaaaaaaaaaa").unwrap_err().contains("unavailable"));
    }

    fn dir_none() -> PathBuf {
        std::env::temp_dir().join("hometube-none")
    }

    #[test]
    fn probes_and_errors_read_well() {
        let v = serde_json::json!({"title": "Zoo", "duration": 19.0, "formats": [
            {"format_id": "140", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "filesize": 1000000, "tbr": 129.7, "protocol": "https"},
            {"format_id": "134", "ext": "mp4", "vcodec": "avc1.4d", "acodec": "none", "height": 360, "fps": 30, "filesize": 4000000, "protocol": "https"},
            {"format_id": "230", "ext": "mp4", "vcodec": "avc1.4d", "acodec": "none", "height": 360, "protocol": "m3u8_native"}
        ]});
        let p = read_probe(&v);
        assert_eq!(p.heights, [(360, 5_000_000)]);
        assert_eq!(p.streams.len(), 2);
        assert_eq!(p.streams[0].pick, "134+ba/134");
        assert!(friendly("ERROR: [youtube] x: Sign in to confirm your age").contains("Settings"));
        for e in [
            "ERROR: fragment 6 not found, unable to continue",
            "ERROR: \r[download] Got error: HTTP Error 404: Not Found. Giving up after 10 retries",
            "ERROR: Unable to download video: [Errno 2] No such file or directory: 'A.mp4.part-Frag1'",
        ] {
            assert!(friendly(e).contains("A piece of"), "{e}");
        }
        assert_eq!(
            friendly("ERROR: [youtube] abc: Video unavailable"),
            "Video unavailable"
        );
    }

    #[test]
    fn delete_enforces_root_containment() {
        let base = std::env::temp_dir().join(format!(
            "hometube-dl-contain-{}-{}",
            crate::util::now_ms(),
            std::process::id()
        ));
        let root = base.join("downloads");
        fs::create_dir_all(&root).unwrap();
        let outside = base.join("outside.mp4");
        fs::write(&outside, b"keep").unwrap();

        // Reject traversal via ../
        let traversal = root.join("../outside.mp4");
        assert!(delete(&root, &traversal).is_err());
        assert!(outside.exists());

        // Reject symlink escaping root
        #[cfg(unix)]
        {
            let link = root.join("escape.mp4");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert!(path_inside(&root, &link).is_none());
            delete(&root, &link).unwrap();
            assert!(outside.exists() && fs::symlink_metadata(&link).is_err());
        }

        // A file inside root is deleted; a subtitle nobody wrote down stays
        let inside = root.join("clip [jNQXAC9IVRw].mp4");
        let sub = root.join("clip [jNQXAC9IVRw].en.srt");
        fs::write(&inside, b"v").unwrap();
        fs::write(&sub, b"s").unwrap();
        delete(&root, &inside).unwrap();
        assert!(!inside.exists());
        assert!(sub.exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    /// `HT_LIVE_JSON=/path/to/yt-dlp-J-output.json cargo test real_live_json -- --ignored`
    #[ignore]
    fn real_live_json_picks_streams_with_sound() {
        let path = std::env::var("HT_LIVE_JSON").expect("HT_LIVE_JSON");
        let v: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let d = parse_ytdlp_details(&v, "x").unwrap();
        for q in &d.qualities {
            eprintln!(
                "{} audio={} {}",
                q.label,
                q.has_audio,
                &q.url[..60.min(q.url.len())]
            );
        }
        assert!(!d.qualities.is_empty());
        assert!(d.qualities.iter().all(|q| q.has_audio || d.audio.is_some()));
    }

    #[test]
    fn evened_out_sound_does_not_replace_the_real_one() {
        let sound = |note: &str, abr: f64| {
            serde_json::json!({
                "protocol": "https", "url": format!("https://x.example/{abr}"), "language": "en",
                "acodec": "opus", "vcodec": "none", "abr": abr, "format_note": note
            })
        };
        let v = serde_json::json!({
            "id": "abcdefghijk", "title": "T", "duration": 60,
            "formats": [sound("medium", 128.0), sound("medium, DRC", 131.0)]
        });
        let d = parse_ytdlp_details(&v, "abcdefghijk").unwrap();
        assert_eq!(d.audio_tracks.len(), 2);
        assert_eq!(d.audio.as_deref(), Some("https://x.example/128"));
    }

    #[test]
    fn parse_ytdlp_details_handles_live_vod_and_unsafe_urls() {
        let live_json = serde_json::json!({
            "id": "jNQXAC9IVRw",
            "title": "Live Stream",
            "channel": "Host",
            "channel_id": "UC123",
            "channel_is_verified": true,
            "is_live": true,
            "concurrent_view_count": 4200,
            "channel_follower_count": 1_500_000,
            "manifest_url": "https://manifest.googlevideo.com/api/manifest/hls_variant/live.m3u8",
            "formats": [
                {"url": "https://example.com/720.m3u8", "protocol": "m3u8_native", "vcodec": "avc1", "acodec": "none", "height": 720, "fps": 30, "tbr": 2500.0},
                {"url": "https://example.com/1080.m3u8", "protocol": "m3u8_native", "vcodec": "avc1", "acodec": "none", "height": 1080, "fps": 60, "tbr": 5000.0},
                {"url": "file:///etc/passwd", "protocol": "m3u8_native", "vcodec": "avc1", "acodec": "none", "height": 2160, "fps": 60, "tbr": 9000.0},
                {"url": "https://example.com/sound.m3u8", "protocol": "m3u8_native", "vcodec": "none", "acodec": null}
            ]
        });
        let live = parse_ytdlp_details(&live_json, "fallback123").unwrap();
        assert!(live.video.live);
        assert_eq!(live.video.views, Some(4200));
        assert_eq!(live.sub_text, "1.5M subscribers");
        assert!(live.hls.as_deref().unwrap().contains("live.m3u8"));
        let labels: Vec<&str> = live.qualities.iter().map(|q| q.label.as_str()).collect();
        assert_eq!(labels, ["1080p60", "720p"]);
        // Video-only streams come with the separate sound stream.
        assert!(live.qualities.iter().all(|q| !q.has_audio));
        assert_eq!(
            live.audio.as_deref(),
            Some("https://example.com/sound.m3u8")
        );

        // As YouTube sends them now: each quality with and without sound; the one with sound wins.
        let pairs = serde_json::json!({
            "id": "4t4AQ15yj1M", "title": "Live", "is_live": true,
            "formats": [
                {"format_id": "269", "url": "https://e.com/269.m3u8", "protocol": "m3u8_native", "vcodec": "avc1.42C00B", "acodec": "none", "height": 144, "tbr": 269.0},
                {"format_id": "91", "url": "https://e.com/91.m3u8", "protocol": "m3u8_native", "vcodec": "avc1.42C00B", "acodec": "mp4a.40.5", "height": 144, "tbr": 269.0},
                {"format_id": "270", "url": "https://e.com/270.m3u8", "protocol": "m3u8_native", "vcodec": "avc1.640028", "acodec": "none", "height": 1080, "tbr": 4561.0},
                {"format_id": "96", "url": "https://e.com/96.m3u8", "protocol": "m3u8_native", "vcodec": "avc1.640028", "acodec": "mp4a.40.2", "height": 1080, "tbr": 4561.0}
            ]
        });
        let d = parse_ytdlp_details(&pairs, "x").unwrap();
        let urls: Vec<&str> = d.qualities.iter().map(|q| q.url.as_str()).collect();
        assert_eq!(urls, ["https://e.com/96.m3u8", "https://e.com/91.m3u8"]);
        assert!(d.qualities.iter().all(|q| q.has_audio));

        let vod_json = serde_json::json!({
            "id": "aqz-KE-bpKQ",
            "title": "Sample VOD",
            "uploader": "Creator",
            "duration": 120.0,
            "view_count": 1000,
            "like_count": 55,
            "description": "Intro",
            "chapters": [{"start_time": 0.0, "title": "Start"}],
            "formats": [
                {"url": "https://example.com/audio-en.m4a", "protocol": "https", "vcodec": "none", "acodec": "mp4a.40.2", "language": "en", "abr": 128.0},
                {"url": "https://example.com/video-1080.mp4", "protocol": "https", "vcodec": "avc1", "acodec": "none", "height": 1080, "fps": 30, "tbr": 4000.0},
                {"url": "https://example.com/muxed-360.mp4", "protocol": "https", "vcodec": "avc1", "acodec": "mp4a.40.2", "height": 360, "fps": 30, "tbr": 600.0},
                {"url": "edl://evil", "protocol": "https", "vcodec": "avc1", "acodec": "mp4a.40.2", "height": 1440, "fps": 30, "tbr": 8000.0},
                {"url": "file:///etc/shadow", "protocol": "https", "vcodec": "none", "acodec": "opus", "language": "fr", "abr": 256.0}
            ]
        });
        let vod = parse_ytdlp_details(&vod_json, "fallback123").unwrap();
        assert!(!vod.video.live);
        assert_eq!(
            vod.audio.as_deref(),
            Some("https://example.com/audio-en.m4a")
        );
        assert_eq!(vod.audio_tracks.len(), 1);
        assert_eq!(vod.chapters, vec![(0.0, "Start".into())]);
        let vod_labels: Vec<(&str, bool)> = vod
            .qualities
            .iter()
            .map(|q| (q.label.as_str(), q.has_audio))
            .collect();
        assert_eq!(vod_labels, [("1080p", false), ("360p", true)]);
    }
}
