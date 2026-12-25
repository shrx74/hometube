//! What is in the folder of finished downloads.

use super::answers::bytes_text;
use super::files::{path_inside, sidecars};
use super::folders::{Folder, DEEP};
use super::tools::{find_program, quiet};
use super::{AUDIO_KINDS, FILE, HIDDEN, VIDEO_KINDS};
use crate::api::{Caption, Details, Quality, Video};
use crate::locks::Mutex;
use crate::util::MayFail;
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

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

pub(super) fn record_name(file: &str) -> String {
    let sum = crate::util::hex(&Sha256::digest(file.as_bytes())[..10]);
    format!("{sum}.json")
}

impl Record {
    pub(super) fn write(&self, root: &Path) -> std::io::Result<()> {
        let dir = root.join(HIDDEN).join("info");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(record_name(&self.file)), serde_json::to_vec(self)?)
    }

    pub(super) fn save(&self, root: &Path) {
        self.write(root)
            .may_fail("the video is there without it, only with less known about it");
    }

    /// What the app wrote down about a file at this very place, if it made it.
    pub(super) fn of(root: &Path, path: &Path) -> Option<Self> {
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
pub(super) struct Shelf {
    pub(super) root: PathBuf,
    items: Arc<Vec<Item>>,
    folders: Arc<Vec<Folder>>,
    loaded: bool,
    busy: bool,
    again: bool,
    at: Option<Instant>,
    /// Lengths and heights of files nobody wrote down, by path, size and time.
    measured: HashMap<(PathBuf, u64, i64), Measure>,
}

#[derive(Clone)]
pub struct Library {
    pub(super) shelf: Arc<Mutex<Shelf>>,
    ctx: Context,
}

impl Library {
    pub(super) fn new(ctx: &Context) -> Self {
        Self {
            shelf: Arc::default(),
            ctx: ctx.clone(),
        }
    }

    pub fn items(&self) -> Arc<Vec<Item>> {
        self.shelf.lock().items.clone()
    }

    /// The folders that are more than the place of one video.
    pub fn folders(&self) -> Arc<Vec<Folder>> {
        self.shelf.lock().folders.clone()
    }

    pub fn loaded(&self) -> bool {
        self.shelf.lock().loaded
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

    /// How many of them are in a playlist's folder of this name, wherever that was put.
    pub fn saved_as(&self, name: &str, videos: &[Video]) -> usize {
        let part = format!("/{name}/");
        let items = self.items();
        let there = |i: &&Item| format!("/{}/", i.folder).contains(&part);
        let have: HashSet<&str> = items
            .iter()
            .filter(there)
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
        let mut s = self.shelf.lock();
        if s.root != root {
            s.root = root.into();
            s.items = Arc::default();
            s.folders = Arc::default();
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
                let mut s = me.shelf.lock();
                s.again = false;
                (s.root.clone(), s.measured.clone())
            };
            let (mut items, unknown, folders) = look_through(&root, &known);
            {
                let mut s = me.shelf.lock();
                if s.root == root {
                    s.folders = Arc::new(folders);
                }
            }
            me.put(&root, items.clone());
            // Then the slower part: asking the files themselves.
            if !unknown.is_empty() && find_program("ffprobe").is_some() {
                for (n, i) in unknown.into_iter().take(400).enumerate() {
                    let key = (items[i].path.clone(), items[i].size, items[i].added);
                    let m = measure(&key.0).unwrap_or_default();
                    items[i].video.length = m.length;
                    items[i].height = m.height;
                    me.shelf.lock().measured.insert(key, m);
                    if n % 20 == 19 {
                        me.put(&root, items.clone());
                    }
                }
                me.put(&root, items);
            }
            let mut s = me.shelf.lock();
            if s.root == root {
                s.at = Some(Instant::now());
                if !s.again {
                    s.busy = false;
                    return;
                }
            }
        });
    }

    pub(super) fn put(&self, root: &Path, items: Vec<Item>) {
        let mut s = self.shelf.lock();
        if s.root == root {
            s.items = Arc::new(items);
            s.loaded = true;
            crate::windows::wake(&self.ctx);
        }
    }
}

pub(super) fn is_kind(p: &Path, kinds: &[&str]) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| kinds.contains(&e.to_lowercase().as_str()))
}

pub fn is_audio(p: &Path) -> bool {
    is_kind(p, &AUDIO_KINDS)
}

pub(super) fn is_media(p: &Path) -> bool {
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

#[cfg(test)]
pub(super) fn scan(
    root: &Path,
    known: &HashMap<(PathBuf, u64, i64), Measure>,
) -> (Vec<Item>, Vec<usize>) {
    let (items, unknown, _) = look_through(root, known);
    (items, unknown)
}

/// Everything playable in the folder, newest first, which entries still need measuring, and the
/// folders with a note in them.
pub(super) fn look_through(
    root: &Path,
    known: &HashMap<(PathBuf, u64, i64), Measure>,
) -> (Vec<Item>, Vec<usize>, Vec<Folder>) {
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
    let (mut items, mut folders) = (Vec::new(), Vec::new());
    let mut dirs = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        let own = dir.strip_prefix(root).unwrap_or(&dir);
        let own = own.to_string_lossy().replace('\\', "/");
        if depth > 0 {
            folders.extend(Folder::read(&dir, &own));
        }
        for f in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = f.path();
            if f.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            // Links are followed for files, never for folders, which could go round in circles.
            if f.file_type().is_ok_and(|t| t.is_dir()) {
                if depth < DEEP {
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
    (items, unknown, folders)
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

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Measure {
    pub(super) length: i64,
    pub(super) height: i64,
}

pub(super) fn measure(path: &Path) -> Option<Measure> {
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
    let picture = |dir: &Path, stem: &str| {
        let mut kinds = ["jpg", "webp", "png"].iter();
        kinds.find_map(|kind| fs::read(dir.join(format!("{stem}.{kind}"))).ok())
    };
    if let Some(dir) = path.parent() {
        let own = path.file_stem().map(|s| s.to_string_lossy());
        let own = own.and_then(|stem| picture(dir, &stem));
        // In the download folder itself, a "cover" could belong to anything.
        let shared = || (Some(dir) != bound).then(|| picture(dir, "cover"))?;
        let found = own.or_else(shared);
        if found.is_some() {
            return found;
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
            let kept = picture(&dir.join(HIDDEN).join("covers"), yt);
            if kept.is_some() {
                return kept;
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
