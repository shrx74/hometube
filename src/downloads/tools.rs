//! yt-dlp and the other programs: finding, fetching and updating them.

use super::FRESH;
use crate::locks::Mutex;
use crate::util::MayFail;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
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
    /// Held while it is made sure that they are there. Remembers when newer ones were looked for.
    pub(super) busy: Arc<Mutex<Option<Instant>>>,
    /// Held while one is put in place.
    pub(super) writing: Arc<Mutex<()>>,
    /// How much of a program is here, and how big it is.
    pub(super) coming: Arc<Mutex<Option<(u64, u64)>>>,
}

fn github(proxy: &str) -> crate::net::Client {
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
    crate::net::Client::new(&rule, patience)
}

fn failed(why: impl std::fmt::Display) -> String {
    format!("The video helper couldn't be fetched from GitHub: {why}")
}

/// The name of the newest version of something on GitHub. The page for people says it too, and
/// unlike the interface for programs it answers more than 60 times an hour for everybody who
/// shares an internet address.
pub(crate) fn newest(repo: &str, proxy: &str) -> Result<String, String> {
    let page = format!("https://github.com/{repo}/releases/latest");
    let to = github(proxy).leads_to(&page).map_err(failed)?;
    to.as_deref()
        .and_then(tag_in)
        .map(String::from)
        .ok_or_else(|| failed("it didn't say which version is the newest"))
}

/// "https://github.com/a/b/releases/tag/1.2" → "1.2"
fn tag_in(page: &str) -> Option<&str> {
    let (_, tag) = page.split_once("/releases/tag/")?;
    let plain = |b: u8| b.is_ascii_alphanumeric() || b".-_".contains(&b);
    (!tag.is_empty() && tag.len() < 40 && tag.bytes().all(plain)).then_some(tag)
}

/// Fetches a file, and tells `along` how much of how much is here.
fn fetch(url: &str, proxy: &str, along: impl Fn(u64, u64)) -> Result<Vec<u8>, String> {
    let mut resp = github(proxy).get(url, &[], None).map_err(failed)?;
    if !resp.status().is_success() {
        return Err(failed(format!("the answer was {}", resp.status())));
    }
    let whole = resp.body().content_length().unwrap_or(0);
    let mut from = resp.body_mut().with_config().limit(200 << 20).reader();
    let (mut all, mut part) = (Vec::new(), vec![0; 64 << 10]);
    loop {
        let n = from.read(&mut part).map_err(failed)?;
        if n == 0 {
            return Ok(all);
        }
        all.extend_from_slice(&part[..n]);
        along(all.len() as u64, whole);
    }
}

/// The sum of a file in a list like "64dc23…  yt-dlp".
fn sum_of<'a>(list: &'a str, file: &str) -> Option<&'a str> {
    let mut lines = list.lines().filter_map(|l| l.split_once("  "));
    let sum = lines.find(|(_, name)| name.trim() == file)?.0;
    (sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit())).then_some(sum)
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

/// A small script engine, which yt-dlp needs to understand YouTube's player. Its makers publish
/// no list of sums, so this is always the version that was looked at, with its own sum.
const QJS: &str = "v0.19.0";

fn qjs_asset() -> Option<(&'static str, &'static str)> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => (
            "qjs-linux-x86_64",
            "a3ccc5e977de30b9441a9100fa07479f2e307330d9df6cd62dec0ea7e14393cb",
        ),
        ("linux", "aarch64") => (
            "qjs-linux-aarch64",
            "c2169b136a273bd2663285eced4f6a192ed2d1786bc29e3e24b723dbd4ddbf12",
        ),
        ("macos", "x86_64") => (
            "qjs-darwin-x86_64",
            "e1238931b00aa6957cd47d87708d01004c316be42e35bc973e54b519f75ea0a1",
        ),
        ("macos", _) => (
            "qjs-darwin-arm64",
            "7d5cb645b74e3c3f69b5b3b1c0467851d8d6e597c6edff12f60492a5af09e662",
        ),
        ("windows", _) => (
            "qjs-windows-x86_64.exe",
            "b1315b129faab4fd7fa466946289f33446917476e86cbb5ad523124318e6628c",
        ),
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

    pub(super) fn is_there(&self) -> bool {
        self.path("yt-dlp").is_file()
    }

    pub(super) fn version(&self) -> Option<String> {
        self.path("yt-dlp").is_file().then(|| {
            fs::read_to_string(self.dir.join("yt-dlp.version"))
                .unwrap_or_default()
                .trim()
                .to_string()
        })
    }

    /// Fetches one program and puts it in place, if its sum is right.
    fn install(&self, from: &str, sum: &str, name: &str, proxy: &str) -> Result<(), String> {
        let bytes = fetch(from, proxy, |got, whole| {
            *self.coming.lock() = Some((got, whole));
        });
        *self.coming.lock() = None;
        let bytes = bytes?;
        if crate::util::hex(Sha256::digest(&bytes)) != sum {
            return Err("The video helper arrived damaged. Try again.".into());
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
        fs::rename(&part, self.path(name)).map_err(|e| format!("The video helper is in use: {e}"))
    }

    /// Gets the newest yt-dlp, unless that is here already. Returns its version.
    pub(super) fn update(&self, proxy: &str) -> Result<String, String> {
        const REPO: &str = "yt-dlp/yt-dlp";
        let asset = ytdlp_asset().ok_or("There is no video helper for this computer.")?;
        let _one = self.writing.lock();
        let tag = newest(REPO, proxy)?;
        let vfile = self.dir.join("yt-dlp.version");
        let have = fs::read_to_string(&vfile).is_ok_and(|v| v.trim() == tag);
        if !(have && self.path("yt-dlp").is_file()) {
            let at = format!("https://github.com/{REPO}/releases/download/{tag}");
            let sums = fetch(&format!("{at}/SHA2-256SUMS"), proxy, |_, _| {})?;
            let sums = String::from_utf8_lossy(&sums);
            let sum = sum_of(&sums, asset)
                .ok_or("The video helper came without a checksum, so it wasn't used.")?;
            self.install(&format!("{at}/{asset}"), sum, "yt-dlp", proxy)?;
        }
        // Also when nothing was new: its age says when somebody last looked.
        fs::write(&vfile, &tag).may_fail("then it looks again next time");
        Ok(tag)
    }

    /// The same beside everything else: the version from before goes on working meanwhile.
    fn update_meanwhile(&self, proxy: &str) {
        let (tools, proxy) = (self.clone(), proxy.to_string());
        std::thread::spawn(move || {
            tools
                .update(&proxy)
                .may_fail("an older one still works, and the next try is in an hour");
        });
    }

    /// Makes sure yt-dlp is there and, when `auto_update` is enabled, not older than a week.
    pub(super) fn ready(&self, proxy: &str, auto_update: bool) -> Result<Ready, String> {
        let mut looked = self.busy.lock();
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
                    "The video helper yt-dlp is missing. It is fetched once \"Check for yt-dlp updates automatically\" is on in Settings › Advanced."
                        .to_string()
                })?;
            } else if let Err(e) = self.update(proxy) {
                program = find_program("yt-dlp").ok_or(e)?;
            }
        } else if auto_update
            && !fresh(&self.dir.join("yt-dlp.version"))
            // Offline or blocked: don't make every video wait for another try.
            && looked.is_none_or(|t| t.elapsed() > Duration::from_secs(3600))
        {
            *looked = Some(Instant::now());
            self.update_meanwhile(proxy);
        }
        let mut runtimes: Vec<String> = ["deno", "node", "bun"]
            .into_iter()
            .filter_map(|n| Some(format!("{n}:{}", find_program(n)?.display())))
            .collect();
        if runtimes.is_empty() {
            let qjs = self.path("qjs");
            if auto_update && !qjs.is_file() {
                if let Some((asset, sum)) = qjs_asset() {
                    let at = "https://github.com/quickjs-ng/quickjs/releases/download";
                    self.install(&format!("{at}/{QJS}/{asset}"), sum, "qjs", proxy)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_sums_are_only_taken_when_they_look_like_it() {
        let at = "https://github.com/yt-dlp/yt-dlp/releases/tag/";
        assert_eq!(tag_in(&format!("{at}2026.12.12")), Some("2026.12.12"));
        for odd in ["", "../../x", "1/2", "a b", "%2e%2e", &"9".repeat(60)] {
            assert_eq!(tag_in(&format!("{at}{odd}")), None, "{odd}");
        }
        assert_eq!(tag_in("https://github.com/yt-dlp/yt-dlp/releases"), None);

        let (one, two) = ("a1".repeat(32), "b2".repeat(32));
        let list = format!("{one}  yt-dlp\n{two}  yt-dlp_linux\nshort  yt-dlp.exe\n");
        assert_eq!(sum_of(&list, "yt-dlp_linux"), Some(two.as_str()));
        assert_eq!(sum_of(&list, "yt-dlp"), Some(one.as_str()));
        assert_eq!(sum_of(&list, "yt-dlp.exe"), None);
        assert_eq!(sum_of(&list, "yt-dlp_macos"), None);
    }
}
