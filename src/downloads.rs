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
    /// More yt-dlp options, for people who know them.
    pub extra: String,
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
            extra: String::new(),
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
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rules {
    pub at_once: usize,
    /// In KB/s; 0 is no limit.
    pub limit: u32,
    pub proxy: String,
    pub browser: String,
    pub sponsor_api: String,
    pub cut: Vec<String>,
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

/// The yt-dlp options for a download. `ffmpeg` says whether joining and converting is possible.
fn arguments(o: &DlOptions, r: &Rules, work: &Path, ffmpeg: bool) -> Result<Vec<String>, String> {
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
    if !r.proxy.is_empty() {
        add(&["--proxy", &r.proxy]);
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
        "--paths",
        &work.to_string_lossy(),
        "--output",
        &format!("{folder}{name} [%(id)s]{suffix}.%(ext)s"),
        "--write-thumbnail",
        "--output",
        "thumbnail:cover/%(id)s.%(ext)s",
        "--windows-filenames",
        "--concurrent-fragments",
        "4",
    ]);
    a.extend(crate::mpv::split_shell_words(&o.extra));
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
    dirs.into_iter().map(|d| d.join(&exe)).find(|p| p.is_file())
}

pub fn has_ffmpeg() -> bool {
    find_program("ffmpeg").is_some()
}

/// A command that doesn't open a console window of its own on Windows.
pub fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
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
    busy: Arc<Mutex<()>>,
}

fn fetch_bytes(url: &str, proxy: &str) -> Result<Vec<u8>, String> {
    let mut cfg = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(900)));
    if let Some(p) = crate::api::validate_proxy(proxy)? {
        cfg = cfg.proxy(Some(p));
    }
    let agent: ureq::Agent = cfg.build().into();
    agent
        .get(url)
        .header("User-Agent", "yt-dlp-updater")
        .call()
        .and_then(|mut r| r.body_mut().with_config().limit(200 << 20).read_to_vec())
        .map_err(|e| format!("The downloader couldn't be fetched: {e}"))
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

    /// Makes sure yt-dlp is there and not older than a week.
    fn ready(&self, proxy: &str) -> Result<Ready, String> {
        let _one = self.busy.lock().unwrap();
        let own = self.path("yt-dlp");
        let fresh = |f: &Path| {
            fs::metadata(f)
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|e| e < FRESH))
        };
        let mut program = own.clone();
        if !own.is_file() {
            if let Err(e) = self.update_locked(proxy) {
                program = find_program("yt-dlp").ok_or(e)?;
            }
        } else if !fresh(&self.dir.join("yt-dlp.version")) {
            // An older one still works, so not reaching the internet is no reason to stop.
            let _ = self.update_locked(proxy);
        }
        let mut runtimes: Vec<String> = ["deno", "node", "bun"]
            .into_iter()
            .filter_map(|n| Some(format!("{n}:{}", find_program(n)?.display())))
            .collect();
        if runtimes.is_empty() {
            let qjs = self.path("qjs");
            if !qjs.is_file() {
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
    Some(v["width"].as_i64().filter(|w| *w > 0).map_or(h, |w| w.min(h)))
}

pub fn read_probe(v: &Value) -> Probe {
    let none = Vec::new();
    let all = v["formats"].as_array().unwrap_or(&none);
    let has = |f: &Value, k: &str| f[k].as_str().is_some_and(|c| c != "none");
    // The plain files; the streamed twins of the same pictures only add noise.
    let plain = |f: &&Value| f["protocol"].as_str().is_some_and(|p| p.starts_with("http"));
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
            s => s + audio_size,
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
            let order = f["height"].as_i64().unwrap_or(0) * 100_000
                + f["tbr"].as_f64().unwrap_or(0.0) as i64;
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

pub enum News {
    Done(String),
    Failed(String),
}

#[derive(Default)]
struct Queue {
    jobs: Vec<Job>,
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
    ctx: Context,
    pub library: Library,
    /// Off in a check that wasn't given a folder of its own.
    pub allowed: bool,
    closing: Arc<AtomicBool>,
}

const MARK: char = '\u{1}';

impl Downloads {
    pub fn new(ctx: &Context, data_dir: &Path, rules: Rules, checking: bool, allowed: bool) -> Self {
        let dir = std::env::var_os("HOMETUBE_TOOLS")
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("tools"));
        let memory = (!checking).then(|| data_dir.join("downloads.json"));
        let mut q = Queue {
            rules,
            next: 1,
            ..Default::default()
        };
        if let Some(jobs) = memory
            .as_ref()
            .and_then(|m| fs::read(m).ok())
            .and_then(|b| serde_json::from_slice::<Vec<Job>>(&b).ok())
        {
            q.jobs = jobs;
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
            ctx: ctx.clone(),
            library: Library::new(ctx),
            allowed,
            closing: Arc::default(),
        }
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.q.lock().unwrap().jobs.clone()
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
        let rules = self.q.lock().unwrap().rules.clone();
        let tool = self.tools.ready(&rules.proxy)?;
        let mut c = tool.command();
        c.args(["-J", "--no-playlist", "--no-warnings"]);
        if !rules.proxy.is_empty() {
            c.args(["--proxy", &rules.proxy]);
        }
        if !rules.browser.is_empty() {
            c.args(["--cookies-from-browser", &rules.browser]);
        }
        let out = c
            .arg(watch_url(id))
            .output()
            .map_err(|e| format!("The downloader didn't start: {e}"))?;
        match serde_json::from_slice::<Value>(&out.stdout) {
            Ok(v) if v["formats"].is_array() => Ok(read_probe(&v)),
            _ => Err(friendly(last_error(&String::from_utf8_lossy(&out.stderr)))),
        }
    }

    pub fn add(&self, video: Video, opts: DlOptions, root: PathBuf, folder: &str) {
        if !self.allowed {
            return;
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
    }

    fn remember(&self) {
        let Some(m) = &self.memory else { return };
        let jobs = self.jobs();
        if let Ok(b) = serde_json::to_vec(&jobs) {
            if let Some(d) = m.parent() {
                let _ = fs::create_dir_all(d);
            }
            let part = m.with_extension("json.new");
            if fs::write(&part, b).is_ok() {
                let _ = fs::rename(&part, m);
            }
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
                        q.jobs.remove(i);
                        q.news.push_back(News::Done(name));
                        clear_work(&job);
                    }
                    Err(e) if q.jobs[i].state == State::Running => {
                        if self.closing.load(Ordering::SeqCst) {
                            q.jobs[i].state = State::Paused;
                        } else {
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
        let id = job.id;
        let rules = self.q.lock().unwrap().rules.clone();
        if self.tools.version().is_none() {
            self.change(id, |j| {
                j.stage = "Getting the downloader (first time only)…".into()
            });
        }
        let tool = self.tools.ready(&rules.proxy)?;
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
        c.args(arguments(&job.opts, &rules, &work, has_ffmpeg())?);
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
        status?;
        let info = info.ok_or_else(|| friendly(last_error(&err)))?;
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
                        let n = |i: usize| {
                            p.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0)
                        };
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

/// Moves a finished download out of its work folder and writes down what it is.
fn finish(job: &Job, info: &Value, work: &Path) -> Result<String, String> {
    let made = PathBuf::from(info["filepath"].as_str().unwrap_or(""));
    if !made.is_file() {
        return Err("The finished file went missing. Try again.".into());
    }
    let inside = made.strip_prefix(work).unwrap_or(&made);
    let mut to = job.root.clone();
    if !job.folder.is_empty() {
        to.push(&job.folder);
    }
    if let Some(p) = inside.parent() {
        to.push(p);
    }
    fs::create_dir_all(&to).map_err(|e| friendly(&e.to_string()))?;
    let stem = made
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let ext = made
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    // Never over a file that is already there.
    let mut name = stem.clone();
    let mut n = 2;
    while to.join(format!("{name}.{ext}")).exists() {
        name = format!("{stem} ({n})");
        n += 1;
    }
    let target = to.join(format!("{name}.{ext}"));
    // Subtitles first: the video appearing means that everything is there.
    if let Some(from) = made.parent() {
        for f in fs::read_dir(from).into_iter().flatten().flatten() {
            let old = f.file_name().to_string_lossy().into_owned();
            if let Some(rest) = old.strip_prefix(&stem) {
                if [".srt", ".vtt", ".ass"].iter().any(|e| rest.ends_with(e)) {
                    let _ = fs::rename(f.path(), to.join(format!("{name}{rest}")));
                }
            }
        }
    }
    let covers = job.root.join(HIDDEN).join("covers");
    let _ = fs::create_dir_all(&covers);
    for f in fs::read_dir(work.join("cover"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let _ = fs::rename(f.path(), covers.join(f.file_name()));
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
        video,
    };
    let title = record.video.title.clone();
    record.save(&job.root);
    fs::rename(&made, &target)
        .or_else(|_| fs::copy(&made, &target).map(|_| ()))
        .map_err(|e| friendly(&e.to_string()))?;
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
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub path: PathBuf,
    /// The video itself, under its "file:" id.
    pub video: Video,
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
                .find(|i| i.audio == audio && real_id(&i.video.id) == Some(youtube_id))
        };
        of(false).or(of(true)).cloned()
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
fn scan(
    root: &Path,
    known: &HashMap<(PathBuf, u64, i64), Measure>,
) -> (Vec<Item>, Vec<usize>) {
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
                if depth < 3 {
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

/// What to share or open elsewhere: a link, or the file itself.
pub fn address(id: &str) -> String {
    match (local_path(id), real_id(id)) {
        (Some(p), None) => p.display().to_string(),
        (_, Some(id)) => format!("https://youtu.be/{id}"),
        _ => String::new(),
    }
}

/// Everything the watch page needs to play a file, without asking any server.
pub fn local_details(item: Option<&Item>, video: &Video, related: Vec<Video>) -> Result<Details, String> {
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
                let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let lang = name.rsplit('.').next().unwrap_or("").to_string();
                Caption {
                    label: if lang.len() <= 10 { lang.clone() } else { "Subtitles".into() },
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

/// Deletes a download with its subtitles and what was written down about it.
pub fn delete(root: &Path, path: &Path) -> Result<(), String> {
    let subs = sidecars(path);
    fs::remove_file(path).map_err(|e| format!("The file couldn't be deleted: {e}"))?;
    for s in subs {
        let _ = fs::remove_file(s);
    }
    if let Ok(inside) = path.strip_prefix(root) {
        let name = record_name(&inside.to_string_lossy().replace('\\', "/"));
        let _ = fs::remove_file(root.join(HIDDEN).join("info").join(name));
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

/// A picture for a file: the video's own cover if we kept it, else a frame from the file.
pub fn cover(id: &str) -> Option<Vec<u8>> {
    let path = local_path(id)?;
    if let Some(yt) = real_id(id) {
        for dir in path.ancestors().skip(1).take(4) {
            for ext in ["jpg", "webp", "png"] {
                let f = dir.join(HIDDEN).join("covers").join(format!("{yt}.{ext}"));
                if let Ok(b) = fs::read(f) {
                    return Some(b);
                }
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
    fs::write(&probe, b"").map_err(|_| "Files can't be saved in that folder. Choose another one.")?;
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
        .map(|_| ())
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
        arguments(o, &r, Path::new("/w"), true).unwrap().join(" ")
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
        assert_eq!(address(f), "https://youtu.be/jNQXAC9IVRw");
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
            assert_eq!(items[0].folder, "List");
            assert_eq!(items[0].height, 240);
        }
        let (items, _) = scan(&root, &HashMap::new());
        let one = items.iter().find(|i| !i.video.id.contains("(2)")).unwrap();
        assert_eq!(sidecars(&one.path).len(), 1);
        assert_eq!(cover(&one.video.id), Some(b"c".to_vec()));
        let d = local_details(Some(one), &one.video, Vec::new()).unwrap();
        assert_eq!(d.captions[0].lang, "en");
        delete(&root, &one.path).unwrap();
        let (items, _) = scan(&root, &HashMap::new());
        assert_eq!(items.len(), 1);
        assert_eq!(sidecars(&items[0].path).len(), 1);
        let _ = fs::remove_dir_all(&root);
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
        d.add(v, opts, folder.clone(), "");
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
                let kept: Vec<Job> =
                    serde_json::from_slice(&fs::read(root.join("data/downloads.json")).unwrap())
                        .unwrap();
                assert_eq!(kept.len(), 1);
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
        assert!(i.path.ends_with("Me at the zoo [jNQXAC9IVRw].mp4"));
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
        assert!(items[0].audio && items[0].folder == "jawed");
        assert!(items[0].path.ends_with("jawed - Me at the zoo [jNQXAC9IVRw].mp3"));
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
        d.add(v, DlOptions::default(), folder.clone(), "");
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
        let out = tools.ready("").unwrap().command().arg("--version").output();
        assert!(out.unwrap().status.success());
        let _ = fs::remove_dir_all(dir);
        let d = Downloads::new(&Context::default(), &dir_none(), Rules::default(), true, true);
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
        assert_eq!(
            friendly("ERROR: [youtube] abc: Video unavailable"),
            "Video unavailable"
        );
    }
}
