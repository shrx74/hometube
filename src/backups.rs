//! Copies of the library that HomeTube keeps by itself, in a folder next to it. Each is a whole
//! backup, as the "Back up" button writes it; with a password they are encrypted like the library.

use crate::store::Data;
use crate::vault::{self, Key};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const FOLDER: &str = "backups";
const SEALED: &str = "vault";
const FOR_COPY: &[u8] = b"hometube copy";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// Once a day, when HomeTube starts.
    Daily,
    /// Before a newer HomeTube changed the layout.
    Update,
    /// Before a backup took the library's place.
    Restore,
    /// A readable library that differed from the encrypted one beside it.
    Found,
}

impl Why {
    fn name(self) -> &'static str {
        match self {
            Why::Daily => "library",
            Why::Update => "before-update",
            Why::Restore => "before-restore",
            Why::Found => "found",
        }
    }

    /// How many of these are kept.
    fn most(self) -> usize {
        match self {
            Why::Daily => 5,
            Why::Update | Why::Restore | Why::Found => 3,
        }
    }
}

pub fn folder(dir: &Path) -> PathBuf {
    dir.join(FOLDER)
}

/// "2026-12-22-191055", so that names in order are times in order.
pub fn stamp(t: i64) -> String {
    let t = crate::util::local(t);
    let s = t.rem_euclid(86_400);
    // Days since 1 March of the year 0, so that a leap day comes last.
    let z = t.div_euclid(86_400) + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (m, d) = ((mp + 2) % 12 + 1, doy - (153 * mp + 2) / 5 + 1);
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}-{:02}{:02}{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

fn is_sealed(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == SEALED)
}

/// Where the encrypted copy of a readable file goes.
fn sealed_name(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(SEALED);
    path.with_file_name(name)
}

/// Every finished copy, oldest first within its kind.
fn all(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(folder(dir))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_none_or(|e| e != "tmp"))
        .collect();
    out.sort();
    out
}

fn write(path: &Path, key: Option<&Key>, text: &str) -> Result<(), String> {
    let written = match key {
        Some(k) => vault::write_whole(path, &vault::seal(k, FOR_COPY, text.as_bytes())),
        None => vault::write_whole(path, text.as_bytes()),
    };
    written.map_err(|e| e.to_string())
}

fn name_of(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

/// The copies that can take the library's place, newest first.
fn usable(dir: &Path) -> Vec<PathBuf> {
    let when = |p: &PathBuf| {
        let name = name_of(p);
        let at = name.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
        name[at..].to_string()
    };
    let mut out = all(dir);
    out.retain(|p| {
        [Why::Daily, Why::Update, Why::Restore]
            .iter()
            .any(|w| name_of(p).starts_with(w.name()))
    });
    out.sort_by_key(|p| std::cmp::Reverse(when(p)));
    out
}

pub fn any(dir: &Path) -> bool {
    !usable(dir).is_empty()
}

/// The newest copy that can be read, with its day.
pub fn newest(dir: &Path, key: Option<&Key>) -> Option<(PathBuf, String)> {
    let fine = |p: &PathBuf| {
        let text = read(p, key);
        text.is_ok_and(|t| crate::import::parse_backup_json(&t).is_ok())
    };
    let path = usable(dir).into_iter().find(fine)?;
    let name = name_of(&path);
    let at = name.find(|c: char| c.is_ascii_digit())?;
    let day = name.get(at..at + 10)?.to_string();
    Some((path, day))
}

/// Keeps a copy of the library as it is when HomeTube starts for the first time in a day.
pub fn daily(dir: &Path, key: Option<&Key>, data: &Data) -> Result<(), String> {
    let nothing = data.subs.is_empty()
        && data.history.is_empty()
        && data.liked.is_empty()
        && data.later.is_empty()
        && data.lists.is_empty();
    let now = stamp(crate::util::now());
    let today = format!("{}-{}", Why::Daily.name(), &now[..10]);
    if nothing || all(dir).iter().any(|p| name_of(p).starts_with(&today)) {
        return Ok(());
    }
    keep(dir, key, Why::Daily, data).map(|_| ())
}

/// What was deleted from the library and must not live on in the copies.
#[derive(Default)]
pub struct Forget {
    pub history: bool,
    pub stats: bool,
    pub videos: HashSet<String>,
    pub searches: HashSet<String>,
}

/// Takes it out of every copy.
pub fn forget(dir: &Path, key: Option<&Key>, what: &Forget) {
    for path in all(dir) {
        if name_of(&path).starts_with("unread") {
            // Nobody can look into these and take out one thing.
            if what.history {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        let Ok(text) = read(&path, key) else {
            continue;
        };
        let Ok(mut v) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let mut keep_in = |list: &str, keep: &dyn Fn(&Value) -> bool| {
            let Some(all) = v.get_mut(list).and_then(Value::as_array_mut) else {
                return false;
            };
            let before = all.len();
            all.retain(keep);
            all.len() != before
        };
        let videos = keep_in("history", &|h| {
            let id = h["video"]["id"].as_str().unwrap_or_default();
            !what.history && !what.videos.contains(id)
        });
        let searches = keep_in("searches", &|q| {
            !what.history && !what.searches.contains(q.as_str().unwrap_or_default())
        });
        let stats = what.stats && keep_in("stats", &|_| false);
        if videos || searches || stats {
            let new = Zeroizing::new(serde_json::to_string_pretty(&v).unwrap_or_default());
            if new.is_empty() || write(&path, key, &new).is_err() {
                // Better no copy than one that still knows.
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

/// Keeps a copy of `data`, and lets go of the oldest ones made for the same reason.
pub fn keep(dir: &Path, key: Option<&Key>, why: Why, data: &Data) -> Result<PathBuf, String> {
    let text = Zeroizing::new(crate::import::export_backup_json(data)?);
    crate::lock::private_folder(&folder(dir)).map_err(|e| e.to_string())?;
    let base = format!("{}-{}", why.name(), stamp(crate::util::now()));
    // Two within one second.
    let path = (1..)
        .map(|n| folder(dir).join(format!("{base}-{n}.json")))
        .find(|p| !p.exists() && !sealed_name(p).exists())
        .unwrap_or_default();
    let path = match key {
        Some(_) => sealed_name(&path),
        None => path,
    };
    write(&path, key, &text)?;
    let mut same = all(dir);
    same.retain(|p| name_of(p).starts_with(why.name()));
    let extra = same.len().saturating_sub(why.most());
    for old in &same[..extra] {
        let _ = std::fs::remove_file(old);
    }
    Ok(path)
}

/// The text of a copy, also of an encrypted one if the key is right.
pub fn read(path: &Path, key: Option<&Key>) -> Result<Zeroizing<String>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("That file couldn't be read: {e}"))?;
    let bytes = if is_sealed(path) {
        key.and_then(|k| vault::unseal(k, FOR_COPY, &bytes))
            .ok_or("That copy is encrypted with a password that isn't in use now.")?
    } else {
        Zeroizing::new(bytes)
    };
    String::from_utf8(bytes.to_vec())
        .map(Zeroizing::new)
        .map_err(|_| "That file isn't a HomeTube backup.".into())
}

/// Writes an encrypted copy of every readable one, and reads it back. Nothing is deleted.
pub fn seal_all(dir: &Path, key: &Key) -> Result<(), String> {
    for path in all(dir).iter().filter(|p| !is_sealed(p)) {
        let plain = Zeroizing::new(std::fs::read(path).map_err(|e| e.to_string())?);
        vault::write_sealed(&sealed_name(path), key, FOR_COPY, &plain)?;
    }
    Ok(())
}

/// Deletes the readable copies, after `seal_all`. Also what a cut-off try left half written.
pub fn drop_readable(dir: &Path) -> Result<(), String> {
    for e in std::fs::read_dir(folder(dir))
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = e.path();
        if path.is_file() && !is_sealed(&path) {
            std::fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Writes a readable copy of every encrypted one that this key opens. Nothing is deleted.
pub fn open_all(dir: &Path, key: &Key) -> Result<(), String> {
    for path in all(dir).iter().filter(|p| is_sealed(p)) {
        let sealed = std::fs::read(path).map_err(|e| e.to_string())?;
        if let Some(plain) = vault::unseal(key, FOR_COPY, &sealed) {
            vault::write_whole(&path.with_extension(""), &plain).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Deletes the encrypted copies that have a readable one beside them.
pub fn drop_sealed(dir: &Path) {
    for path in all(dir).iter().filter(|p| is_sealed(p)) {
        if path.with_extension("").exists() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Moves a library that can't be used out of the way, without changing it.
pub fn set_aside(dir: &Path, file: &Path) -> Result<PathBuf, String> {
    crate::lock::private_folder(&folder(dir)).map_err(|e| e.to_string())?;
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let to = folder(dir).join(format!("unread-{}-{name}", stamp(crate::util::now())));
    std::fs::rename(file, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

/// Keeps a file that can't be read as a library, encrypted.
pub fn keep_raw(dir: &Path, key: &Key, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    crate::lock::private_folder(&folder(dir)).map_err(|e| e.to_string())?;
    let name = format!("unread-{}-{name}", stamp(crate::util::now()));
    let path = sealed_name(&folder(dir).join(name));
    vault::write_sealed(&path, key, FOR_COPY, bytes)?;
    Ok(path)
}
