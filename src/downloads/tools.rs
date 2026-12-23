//! yt-dlp and the other programs: finding, fetching and updating them.

use super::FRESH;
use crate::locks::Mutex;
use crate::util::MayFail;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
pub(super) struct Tools {
    pub(super) dir: PathBuf,
    /// Held while tools are fetched. Remembers when an update last failed.
    pub(super) busy: Arc<Mutex<Option<Instant>>>,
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

pub(super) struct Ready {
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

    pub(super) fn version(&self) -> Option<String> {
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
            fs::write(&vfile, &tag).may_fail("then it looks again next time");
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
            fs::set_permissions(&part, fs::Permissions::from_mode(0o755))
                .may_fail("on disks without such rights, every file can be started");
        }
        fs::rename(&part, &target).map_err(|e| format!("The downloader is in use: {e}"))?;
        fs::write(&vfile, &tag).may_fail("then it is fetched again next time");
        Ok(tag)
    }

    pub(super) fn update(&self, proxy: &str) -> Result<String, String> {
        let _one = self.busy.lock();
        self.update_locked(proxy)
    }

    fn update_locked(&self, proxy: &str) -> Result<String, String> {
        let asset = ytdlp_asset().ok_or("The downloader has no version for this computer.")?;
        self.install("yt-dlp/yt-dlp", asset, "yt-dlp", proxy)
    }

    /// Makes sure yt-dlp is there and, when `auto_update` is enabled, not older than a week.
    pub(super) fn ready(&self, proxy: &str, auto_update: bool) -> Result<Ready, String> {
        let mut failed = self.busy.lock();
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
                    self.install("quickjs-ng/quickjs", asset, "qjs", proxy)
                        .may_fail("many videos work without it, and yt-dlp says when one doesn't");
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
    pub(super) fn command(&self) -> Command {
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

/// Ends yt-dlp and all it has started: ffmpeg, and often a copy of itself.
#[cfg(unix)]
pub(super) fn stop(pid: u32, hard: bool) {
    let signal = if hard { libc::SIGKILL } else { libc::SIGINT };
    // SAFETY: `kill` only takes two numbers and touches none of our memory. The number is that of
    // a child that was started as a group of its own, so the app isn't part of what is stopped.
    unsafe { libc::kill(-(pid as libc::pid_t), signal) };
}

#[cfg(windows)]
pub(super) fn stop(pid: u32, _hard: bool) {
    quiet("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .status()
        .may_fail("it may have ended by itself in the meantime");
}
