//! Folders inside the download folder: what they show, and making, moving and deleting them.
//!
//! A download is known by its place, in the history and playlists of every profile. So before a
//! file moves, the way it goes is written down. Whoever still knows the old place finds the new one
//! with `Finder`, also when HomeTube was closed halfway.

use super::files::{clean_name, delete, is_link, path_inside, sidecars};
use super::library::{is_media, local_path, record_name, Item, Record};
use super::{FILE, HIDDEN};
use crate::api::Video;
use crate::util::MayFail;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

/// How many folders deep downloads are looked for.
pub(super) const DEEP: usize = 6;
/// How many of one's own can be in each other. A playlist, a channel and a video's own come below.
pub const OWN: usize = 3;
/// The note in a folder that is more than the place of one video.
pub(super) const NOTE: &str = ".hometube-folder";
const MOVED: &str = "moved.json";
const KEPT: usize = 2000;

/// A folder made on purpose, or for a playlist.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    /// Its place inside the download folder. Where it lies says that, not the note.
    #[serde(skip)]
    pub path: String,
    /// The person made it, so it stays when it is empty.
    pub own: bool,
    /// What belongs in it, in order, if it is a playlist.
    pub videos: Vec<Video>,
}

impl Folder {
    pub(super) fn read(dir: &Path, path: &str) -> Option<Self> {
        Self::from_note(&fs::read(dir.join(NOTE)).ok()?, path)
    }

    pub fn from_note(note: &[u8], path: &str) -> Option<Self> {
        let mut f: Self = serde_json::from_slice(note).ok()?;
        f.path = path.into();
        f.videos.retain(|v| crate::util::is_id(&v.id));
        Some(f)
    }

    fn save(&self, dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        fs::write(dir.join(NOTE), serde_json::to_vec(self)?)
    }
}

/// Writes down which videos belong in the folder of a playlist.
pub(super) fn note_playlist(root: &Path, folder: &str, videos: &[Video]) {
    let dir = place(root, folder);
    let own = Folder::read(&dir, folder).is_some_and(|f| f.own);
    let slim = |v: &Video| Video {
        id: v.id.clone(),
        title: v.title.clone(),
        author: v.author.clone(),
        length: v.length,
        ..Default::default()
    };
    let videos = videos.iter().map(slim).collect();
    let note = Folder {
        own,
        videos,
        ..Default::default()
    };
    note.save(&dir)
        .may_fail("the folder then only can't say what is missing in it");
}

/// Every part of a folder's place as a safe name.
pub fn clean_folder(path: &str) -> String {
    let parts = path.split('/').map(clean_name).filter(|p| !p.is_empty());
    parts.collect::<Vec<_>>().join("/")
}

/// The folder inside another one; "" is the download folder itself.
pub fn join(at: &str, name: &str) -> String {
    if at.is_empty() {
        name.into()
    } else {
        format!("{at}/{name}")
    }
}

pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

pub fn last(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn within(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|r| r.starts_with('/'))
}

/// The place on disk, with this system's own strokes between the folders.
/// Always inside `root`: a part that would lead out of it is left out.
fn place(root: &Path, inside: &str) -> PathBuf {
    let plain = |s: &&str| {
        let mut parts = Path::new(s).components();
        matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none()
    };
    let mut p = root.to_path_buf();
    p.extend(inside.split('/').filter(plain));
    p
}

pub fn depth(path: &str) -> usize {
    path.split('/').filter(|s| !s.is_empty()).count()
}

// ------------------------------------------------------------------ what a folder shows

/// A folder as its card shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub path: String,
    pub count: usize,
    pub size: u64,
    /// The video whose picture it has.
    pub cover: String,
}

/// The folder each video is shown in. The one HomeTube makes for a single video isn't shown.
fn homes<'a>(items: &[&'a Item], folders: &[Folder]) -> Vec<&'a str> {
    let mut all: HashMap<&str, usize> = HashMap::new();
    for i in items {
        let mut f = i.folder.as_str();
        while !f.is_empty() {
            *all.entry(f).or_default() += 1;
            f = parent(f);
        }
    }
    let noted: HashSet<&str> = folders.iter().map(|f| &*f.path).collect();
    let home = |i: &&'a Item| match i.folder.as_str() {
        f if all.get(f) == Some(&1) && !noted.contains(f) => parent(f),
        f => f,
    };
    items.iter().map(home).collect()
}

/// The folders and the videos in this one.
pub fn inside<'a>(items: &[&'a Item], folders: &[Folder], at: &str) -> (Vec<Card>, Vec<&'a Item>) {
    // Also the number of the video that gives the picture: of a playlist it is the first one.
    let mut cards: BTreeMap<String, (Card, u32)> = BTreeMap::new();
    let mut here = Vec::new();
    // The folder in `at` that leads to this one.
    let step = |to: &str| {
        let rest = match at {
            "" => to,
            _ => to.strip_prefix(at)?.strip_prefix('/')?,
        };
        let first = rest.split('/').next().filter(|s| !s.is_empty())?;
        Some(join(at, first))
    };
    for f in folders.iter().filter_map(|f| step(&f.path)) {
        cards.entry(f).or_default();
    }
    for (i, home) in items.iter().zip(homes(items, folders)) {
        if home == at {
            here.push(*i);
        } else if let Some(f) = step(home) {
            let (c, first) = cards.entry(f).or_default();
            c.count += 1;
            c.size = c.size.saturating_add(i.size);
            let n = number(i).unwrap_or(u32::MAX);
            // Without numbers it is the newest, which comes first.
            if c.cover.is_empty() || n < *first {
                (c.cover, *first) = (i.video.id.clone(), n);
            }
        }
    }
    let cards = cards.into_iter().map(|(path, (c, _))| Card { path, ..c });
    let mut cards: Vec<Card> = cards.collect();
    cards.sort_by_cached_key(|c| c.path.to_lowercase());
    (cards, here)
}

/// Everything in a folder and in those within it.
pub fn below<'a>(items: &'a [Item], at: &str) -> Vec<&'a Item> {
    items.iter().filter(|i| within(&i.folder, at)).collect()
}

/// The number of a video in its playlist, which its own folder begins with.
pub fn number(i: &Item) -> Option<u32> {
    let (n, _) = last(&i.folder).split_once(" - ")?;
    (n.len() >= 2 && n.bytes().all(|b| b.is_ascii_digit()))
        .then(|| n.parse().ok())
        .flatten()
}

/// Sorts videos the way they come in their playlist, the others behind them by name.
pub fn order(i: &Item) -> (u32, String) {
    (number(i).unwrap_or(u32::MAX), i.video.title.to_lowercase())
}

/// Which of a playlist's videos aren't on this computer, with their numbers.
pub fn missing(folder: &Folder, items: &[Item]) -> Vec<(usize, Video)> {
    let have = |v: &Video| items.iter().any(|i| i.yt_id.as_ref() == Some(&v.id));
    let all = folder.videos.iter().enumerate();
    all.filter(|(_, v)| !have(v))
        .map(|(n, v)| (n + 1, v.clone()))
        .collect()
}

/// The folders something can be put into: one's own and the playlists'.
pub fn targets(items: &[Item], folders: &[Folder]) -> Vec<String> {
    let mut out: Vec<String> = folders.iter().map(|f| f.path.clone()).collect();
    let items: Vec<&Item> = items.iter().collect();
    out.extend(homes(&items, folders).into_iter().map(String::from));
    out.retain(|p| !p.is_empty() && depth(p) <= OWN);
    out.sort_by_cached_key(|p| p.to_lowercase());
    out.dedup();
    out
}

// ------------------------------------------------------------------ the way things went

type Way = (String, String);

fn ways(root: &Path) -> Vec<Way> {
    let text = fs::read(root.join(HIDDEN).join(MOVED)).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn write_ways(root: &Path, all: &[Way]) -> std::io::Result<()> {
    let dir = root.join(HIDDEN);
    fs::create_dir_all(&dir)?;
    let half = dir.join(format!("{MOVED}.part"));
    fs::write(&half, serde_json::to_vec(all)?)?;
    fs::rename(half, dir.join(MOVED))
}

fn follow(ways: &[Way], from: &str) -> String {
    let mut now = from.to_string();
    for (a, b) in ways {
        if let Some(rest) = now.strip_prefix(a.as_str()).filter(|_| within(&now, a)) {
            now = format!("{b}{rest}");
        }
    }
    now
}

/// Finds downloads that were moved in HomeTube.
pub struct Finder {
    root: PathBuf,
    ways: Vec<Way>,
}

impl Finder {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.into(),
            ways: ways(root),
        }
    }

    /// Where the way log leads to from there, for the test with broken input.
    #[cfg(test)]
    pub fn leads_to(root: &Path, log: &str, from: &str) -> PathBuf {
        let ways: Vec<Way> = serde_json::from_str(log).unwrap_or_default();
        place(root, &follow(&ways, from))
    }

    /// Where a download is now, if it isn't where its id says.
    pub fn now(&self, id: &str) -> Option<String> {
        let old = local_path(id).filter(|_| !self.ways.is_empty())?;
        if fs::symlink_metadata(old).is_ok() {
            return None;
        }
        let from = old.strip_prefix(&self.root).ok()?;
        let from = from.to_string_lossy().replace('\\', "/");
        let to = place(&self.root, &follow(&self.ways, &from));
        (to != old && to.is_file()).then(|| format!("{FILE}{}", to.display()))
    }
}

// ------------------------------------------------------------------ making and moving

const GONE: &str = "That folder isn't there any more.";

/// A folder that is there, and really inside the download folder.
fn existing(root: &Path, inside: &str) -> Result<PathBuf, String> {
    let dir = place(root, inside);
    let odd = |s: &str| s.is_empty() || s.starts_with('.') || s.contains('\\');
    if !inside.is_empty() && inside.split('/').any(odd) {
        return Err(GONE.into());
    }
    let (top, real) = (fs::canonicalize(root), fs::canonicalize(&dir));
    match (top, real) {
        (Ok(top), Ok(real)) if real.starts_with(&top) && real.is_dir() => Ok(dir),
        _ => Err(GONE.into()),
    }
}

/// Makes a new folder in another one, and says where it is.
pub fn new_folder(root: &Path, at: &str, name: &str) -> Result<String, String> {
    let name = named(name)?;
    let path = join(at, &name);
    if depth(&path) > OWN {
        return Err("Folders can't go deeper than this.".into());
    }
    if at.is_empty() {
        fs::create_dir_all(root).map_err(|e| format!("The folder couldn't be made: {e}"))?;
    }
    let dir = existing(root, at)?.join(&name);
    if fs::symlink_metadata(&dir).is_ok() {
        return Err(format!("There is a \"{name}\" here already."));
    }
    let own = true;
    Folder {
        own,
        ..Default::default()
    }
    .save(&dir)
    .map_err(|e| format!("The folder couldn't be made: {e}"))?;
    Ok(path)
}

fn named(name: &str) -> Result<String, String> {
    match clean_name(name) {
        n if n.is_empty() => Err("Give the folder a name.".into()),
        n => Ok(n),
    }
}

/// Where a test ends the program in the middle of moving something.
#[cfg(test)]
fn cut_off() {
    tests::LEFT.with(|n| match n.get() {
        0 => panic!("cut off here"),
        left => n.set(left - 1),
    });
}

#[cfg(not(test))]
fn cut_off() {}

/// Moves a file or folder with everything HomeTube knows about what is in it. When it fails, all
/// is as before. When it is broken off, the videos are in one of the two places, whole and known.
fn shift(root: &Path, from: &str, to: &str) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("Nothing was moved: {e}");
    let info = root.join(HIDDEN).join("info");
    let mut notes = Vec::new();
    for f in fs::read_dir(&info).into_iter().flatten().flatten() {
        let read = fs::read(f.path()).ok();
        let r = read.and_then(|b| serde_json::from_slice::<Record>(&b).ok());
        if let Some(r) = r.filter(|r| within(&r.file, from)) {
            let file = format!("{to}{}", &r.file[from.len()..]);
            notes.push((r.file.clone(), Record { file, ..r }));
        }
    }
    let forget = |file: &str| {
        cut_off();
        fs::remove_file(info.join(record_name(file)))
            .may_fail("a note about a file that isn't there is never shown");
    };
    let before = ways(root);
    let undo = || {
        notes.iter().for_each(|(_, new)| forget(&new.file));
        write_ways(root, &before).may_fail("a way that leads nowhere is never taken");
    };
    for (_, new) in &notes {
        cut_off();
        if let Err(e) = new.write(root) {
            undo();
            return Err(failed(e));
        }
    }
    let mut after = before.clone();
    after.push((from.into(), to.into()));
    let after = &after[after.len().saturating_sub(KEPT)..];
    cut_off();
    let done = write_ways(root, after).and_then(|()| {
        cut_off();
        fs::rename(place(root, from), place(root, to))
    });
    if let Err(e) = done {
        undo();
        return Err(failed(e));
    }
    notes.iter().for_each(|(old, _)| forget(old));
    Ok(())
}

/// A name nothing has yet: "Zoo", "Zoo (2)", …
fn free(dir: &Path, name: &str) -> String {
    let (stem, kind) = match name.rsplit_once('.') {
        Some((s, k)) if !s.is_empty() && is_media(Path::new(name)) => (s, format!(".{k}")),
        _ => (name, String::new()),
    };
    let tries = (2..).map(|n| format!("{stem} ({n}){kind}"));
    let mut all = std::iter::once(name.to_string()).chain(tries);
    all.find(|n| fs::symlink_metadata(dir.join(n)).is_err())
        .unwrap_or_else(|| name.into())
}

/// Moves a video into a folder ("" is the download folder), with all that belongs to it.
pub fn move_video(root: &Path, path: &Path, to: &str) -> Result<(), String> {
    let target = existing(root, to)?;
    if is_link(path) {
        return Err("This is only a shortcut to a file elsewhere, so it can't be moved.".into());
    }
    path_inside(root, path).ok_or("This file isn't in your download folder any more.")?;
    let inside = path.strip_prefix(root).map_err(|_| GONE)?;
    let inside = inside.to_string_lossy().replace('\\', "/");
    let (dir, file) = (parent(&inside).to_string(), last(&inside).to_string());
    if own_place(root, &dir) {
        if parent(&dir) == to {
            return Ok(());
        }
        let name = free(&target, last(&dir));
        return shift(root, &dir, &join(to, &name));
    }
    if dir == to {
        return Ok(());
    }
    let name = free(&target, &file);
    let stem = |f: &str| f.rsplit_once('.').map_or(f, |(s, _)| s).to_string();
    let (old, new) = (stem(&file), stem(&name));
    // What lies beside it goes first, and comes back if the video can't go.
    let mut gone: Vec<(PathBuf, PathBuf)> = Vec::new();
    for f in beside(path) {
        let own = f
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let there = target.join(format!("{new}{}", &own[old.len()..]));
        if fs::symlink_metadata(&there).is_err() && fs::rename(&f, &there).is_ok() {
            gone.push((f, there));
        }
    }
    shift(root, &inside, &join(to, &name)).inspect_err(|_| {
        for (from, there) in &gone {
            fs::rename(there, from).may_fail("it was moved a moment ago, so it can go back");
        }
    })
}

/// Whether this folder is only there for one video, so that it goes along as a whole.
fn own_place(root: &Path, dir: &str) -> bool {
    let at = place(root, dir);
    let all = || fs::read_dir(&at).into_iter().flatten().flatten();
    let folder = |f: &fs::DirEntry| f.file_type().is_ok_and(|t| t.is_dir());
    !dir.is_empty()
        && !at.join(NOTE).exists()
        && !all().any(|f| folder(&f))
        && all().filter(|f| is_media(&f.path())).count() == 1
}

/// Subtitles and a picture that have the video's name, and not that of a longer one.
fn beside(video: &Path) -> Vec<PathBuf> {
    let stem = |p: &Path| {
        p.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let own = stem(video);
    let dir = video.parent().unwrap_or(Path::new("."));
    let files = fs::read_dir(dir).into_iter().flatten().flatten();
    let others: Vec<String> = files
        .map(|f| f.path())
        .filter(|p| p != video && is_media(p))
        .map(|p| format!("{}.", stem(&p)))
        .collect();
    let mut out = sidecars(video);
    // "Talk.mp4" must not take what belongs to "Talk.part 2.mp4", nor share with "Talk.mp3".
    out.extend(["jpg", "webp", "png"].map(|k| dir.join(format!("{own}.{k}"))));
    out.retain(|p| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        p.is_file() && !others.iter().any(|o| name.starts_with(o.as_str()))
    });
    out
}

/// Gives a folder another name and says where it is then.
pub fn rename_folder(root: &Path, from: &str, name: &str) -> Result<String, String> {
    let name = named(name)?;
    let dir = existing(root, from)?;
    let to = join(parent(from), &name);
    if to == from {
        return Ok(to);
    }
    // Only the size of its letters may be new, and some systems see no difference in that.
    let same = to.to_lowercase() == from.to_lowercase();
    if !same && fs::symlink_metadata(place(root, &to)).is_ok() {
        return Err(format!("There is a \"{name}\" here already."));
    }
    if from.is_empty() || is_link(&dir) {
        return Err(GONE.into());
    }
    shift(root, from, &to)?;
    Ok(to)
}

/// Moves a folder into another one and says where it is then.
pub fn move_folder(root: &Path, from: &str, to: &str) -> Result<String, String> {
    let dir = existing(root, from)?;
    let target = existing(root, to)?;
    if from.is_empty() || is_link(&dir) {
        return Err(GONE.into());
    }
    if within(to, from) {
        return Err("A folder can't go into itself.".into());
    }
    if parent(from) == to {
        return Ok(from.into());
    }
    if depth(to) + 1 + levels(&dir) > DEEP || depth(to) + 1 > OWN {
        return Err("Folders can't go deeper than this.".into());
    }
    let to = join(to, &free(&target, last(from)));
    shift(root, from, &to)?;
    Ok(to)
}

/// How many folders are in each other in this one.
fn levels(dir: &Path) -> usize {
    let all = fs::read_dir(dir).into_iter().flatten().flatten();
    let dirs = all.filter(|f| f.file_type().is_ok_and(|t| t.is_dir()));
    dirs.map(|f| 1 + levels(&f.path())).max().unwrap_or(0)
}

/// Deletes a folder and these videos in it. Files HomeTube doesn't know stay, and so does the
/// folder then; returns whether it is gone.
pub fn delete_folder(root: &Path, at: &str, videos: &[PathBuf]) -> Result<bool, String> {
    let dir = existing(root, at)?;
    if at.is_empty() || is_link(&dir) {
        return Err(GONE.into());
    }
    for v in videos.iter().filter(|v| v.starts_with(&dir)) {
        delete(root, v)?;
    }
    clear_empty(&dir);
    Ok(!dir.exists())
}

/// Removes the folders in here, and this one, as far as nothing is in them.
fn clear_empty(dir: &Path) {
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        if f.file_type().is_ok_and(|t| t.is_dir()) {
            clear_empty(&f.path());
        }
    }
    remove_empty(dir, true);
}

/// Removes a folder that has nothing in it but HomeTube's own note. One the person made only goes
/// when they say so.
pub(super) fn remove_empty(dir: &Path, own_too: bool) -> bool {
    let mut files = fs::read_dir(dir).into_iter().flatten().flatten();
    if let Some(f) = Folder::read(dir, "") {
        if files.any(|f| f.file_name() != NOTE) || (f.own && !own_too) {
            return false;
        }
        fs::remove_file(dir.join(NOTE)).may_fail("the folder stays then, as it isn't empty");
    }
    // One that isn't empty can't be removed.
    fs::remove_dir(dir).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::library::look_through;
    use crate::downloads::tests::empty;
    use std::cell::Cell;

    thread_local! {
        /// After how many steps moving something is cut off.
        pub static LEFT: Cell<usize> = const { Cell::new(usize::MAX) };
    }

    /// A download as HomeTube leaves it, in a folder of its own.
    fn put(root: &Path, dir: &str, id: &str, title: &str) -> PathBuf {
        let at = place(root, dir);
        fs::create_dir_all(&at).unwrap();
        for f in [
            format!("{title}.mp4"),
            format!("{title}.en.srt"),
            "cover.jpg".into(),
        ] {
            fs::write(at.join(f), title).unwrap();
        }
        let r = Record {
            file: format!("{dir}/{title}.mp4"),
            video: Video {
                id: id.into(),
                title: title.into(),
                length: 60,
                ..Default::default()
            },
            likes: 7,
            saved: crate::util::now(),
            ..Default::default()
        };
        r.write(root).unwrap();
        at.join(format!("{title}.mp4"))
    }

    const A: &str = "aaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbb";

    fn look(root: &Path) -> (Vec<Item>, Vec<Folder>) {
        let (items, _, folders) = look_through(root, &HashMap::new());
        (items, folders)
    }

    fn moved(root: &Path, id: &str) -> Option<String> {
        Finder::new(root).now(id)
    }

    fn refs(items: &[Item]) -> Vec<&Item> {
        items.iter().collect()
    }

    fn names(items: &[&Item]) -> Vec<String> {
        items.iter().map(|i| i.video.title.clone()).collect()
    }

    /// Two single videos, a playlist of two, and an empty folder.
    fn full(tag: &str) -> PathBuf {
        let root = empty(tag);
        put(&root, "Zoo", "ccccccccccc", "Zoo");
        put(&root, "Alps", "ddddddddddd", "Alps");
        let v = |id: &str| Video {
            id: id.into(),
            ..Default::default()
        };
        note_playlist(&root, "Trip", &[v(A), v(B), v("eeeeeeeeeee")]);
        put(&root, "Trip/01 - Start", A, "Start");
        put(&root, "Trip/02 - End", B, "End");
        new_folder(&root, "", "Mine").unwrap();
        root
    }

    #[test]
    fn a_folder_shows_folders_and_single_videos() {
        let root = full("shown");
        let (items, folders) = look(&root);
        let (cards, here) = inside(&refs(&items), &folders, "");
        let shown: Vec<_> = cards.iter().map(|c| (&*c.path, c.count)).collect();
        assert_eq!(shown, [("Mine", 0), ("Trip", 2)]);
        assert!(cards[1].cover.ends_with("Start.mp4"), "{}", cards[1].cover);
        assert!(cards[1].size > 0);
        let mut here = names(&here);
        here.sort();
        assert_eq!(here, ["Alps", "Zoo"]);
        let (cards, mut here) = inside(&refs(&items), &folders, "Trip");
        assert!(cards.is_empty());
        here.sort_by_key(|i| order(i));
        assert_eq!(names(&here), ["Start", "End"]);
        let trip = folders.iter().find(|f| f.path == "Trip").unwrap();
        let gone = missing(trip, &items);
        assert_eq!(
            (gone.len(), gone[0].0, &*gone[0].1.id),
            (1, 3, "eeeeeeeeeee")
        );
        assert_eq!(targets(&items, &folders), ["Mine", "Trip"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_video_moves_with_all_that_belongs_to_it() {
        let root = full("moves");
        let old = root.join("Zoo/Zoo.mp4");
        let id = format!("{FILE}{}", old.display());
        assert_eq!(moved(&root, &id), None, "it is still there");
        move_video(&root, &old, "Mine").unwrap();
        let new = place(&root, "Mine/Zoo/Zoo.mp4");
        assert_eq!(moved(&root, &id), Some(format!("{FILE}{}", new.display())));
        let (items, folders) = look(&root);
        let (_, here) = inside(&refs(&items), &folders, "Mine");
        assert_eq!((names(&here), here[0].likes), (vec!["Zoo".to_string()], 7));
        assert_eq!(sidecars(&here[0].path).len(), 1);
        // On to the playlist, back, and the folder gets another name: the first id still leads there.
        move_video(&root, &new, "Trip").unwrap();
        move_video(&root, &place(&root, "Trip/Zoo/Zoo.mp4"), "Mine").unwrap();
        assert_eq!(rename_folder(&root, "Mine", "A/B: x").unwrap(), "A_B_ x");
        let last = place(&root, "A_B_ x/Zoo/Zoo.mp4");
        assert_eq!(moved(&root, &id), Some(format!("{FILE}{}", last.display())));
        // Deleting still takes along what came with it, and leaves the person's folder.
        delete(&root, &last).unwrap();
        assert_eq!(
            fs::read_dir(root.join("A_B_ x")).unwrap().count(),
            1,
            "only the note"
        );
        assert_eq!(moved(&root, &id), None);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn single_files_move_with_their_subtitles_and_nothing_else() {
        let root = full("loose");
        for f in [
            "Talk.mp4",
            "Talk.en.srt",
            "Talk.jpg",
            "Talk.part 2.mp4",
            "Talk.part 2.en.srt",
            "x.txt",
        ] {
            fs::write(root.join(f), f).unwrap();
        }
        fs::write(root.join("Mine/Talk.mp4"), "another").unwrap();
        move_video(&root, &root.join("Talk.mp4"), "Mine").unwrap();
        let mut there: Vec<_> = fs::read_dir(root.join("Mine"))
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        there.sort();
        assert_eq!(
            there,
            [
                NOTE,
                "Talk (2).en.srt",
                "Talk (2).jpg",
                "Talk (2).mp4",
                "Talk.mp4"
            ]
        );
        assert_eq!(
            fs::read_to_string(root.join("Mine/Talk.mp4")).unwrap(),
            "another"
        );
        assert!(root.join("Talk.part 2.en.srt").exists() && root.join("x.txt").exists());
        fs::remove_dir_all(root).unwrap();
    }

    /// Whatever moment it is cut off at: both videos are there, known, and found by their old ids.
    #[test]
    fn moving_can_be_cut_off_at_any_moment() {
        let mut done = false;
        for steps in 0..20 {
            let root = full(&format!("cut-{steps}"));
            let ids: Vec<String> = look(&root).0.iter().map(|i| i.video.id.clone()).collect();
            LEFT.set(steps);
            let went = std::panic::catch_unwind(|| rename_folder(&root, "Trip", "Journey"));
            LEFT.set(usize::MAX);
            done = went.is_ok();
            let (items, folders) = look(&root);
            assert_eq!(items.len(), 4, "after {steps} steps");
            for old in ids {
                let now = moved(&root, &old).unwrap_or(old);
                let i = items
                    .iter()
                    .find(|i| i.video.id == now)
                    .expect("it is found");
                assert!(
                    i.likes == 7 && i.yt_id.is_some(),
                    "after {steps} steps: {now}"
                );
            }
            assert_eq!(folders.len(), 2);
            // And what was begun can be done again.
            if !done && place(&root, "Trip").exists() {
                rename_folder(&root, "Trip", "Journey").unwrap();
            }
            assert_eq!(
                look(&root)
                    .0
                    .iter()
                    .filter(|i| i.folder.starts_with("Journey/"))
                    .count(),
                2
            );
            fs::remove_dir_all(root).unwrap();
            if done {
                assert!(steps > 5, "it has more steps than that");
                break;
            }
        }
        assert!(done);
    }

    #[test]
    fn what_can_not_be_moved_stays_as_it_was() {
        let root = full("stays");
        let before = look(&root).0.len();
        let zoo = root.join("Zoo/Zoo.mp4");
        assert!(move_video(&root, &zoo, "Nowhere").is_err());
        assert!(move_video(&root, &zoo, "../elsewhere").is_err());
        assert!(move_video(&root, &zoo, HIDDEN).is_err());
        assert!(move_video(&root, &root.join("Zoo/other.mp4"), "Mine").is_err());
        assert!(rename_folder(&root, "Trip", "mine").is_ok() || cfg!(not(target_os = "linux")));
        let root2 = full("stays-too");
        assert!(rename_folder(&root2, "Trip", "Mine")
            .unwrap_err()
            .contains("already"));
        assert!(rename_folder(&root2, "Trip", " .. ")
            .unwrap_err()
            .contains("name"));
        assert!(rename_folder(&root2, "", "Mine").is_err());
        assert!(new_folder(&root2, "", "Trip")
            .unwrap_err()
            .contains("already"));
        assert!(new_folder(&root2, "Trip/01 - Start/x", "y").is_err());
        assert!(move_folder(&root2, "Trip", "Trip").is_err());
        assert_eq!(move_folder(&root2, "Trip", "Mine").unwrap(), "Mine/Trip");
        assert!(move_folder(&root2, "Mine", "Mine/Trip")
            .unwrap_err()
            .contains("itself"));
        assert_eq!(
            (look(&root).0.len(), look(&root2).0.len()),
            (before, before)
        );
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(root2).unwrap();
    }

    #[test]
    fn deleting_a_folder_leaves_files_that_are_not_downloads() {
        let root = full("deletes");
        let videos = |at: &str| -> Vec<PathBuf> {
            let (items, _) = look(&root);
            below(&items, at).iter().map(|i| i.path.clone()).collect()
        };
        assert!(delete_folder(&root, "Mine", &[]).unwrap());
        fs::write(root.join("Trip/02 - End/diary.txt"), "mine").unwrap();
        // Only what is in the folder, whatever else is named.
        let mut all = videos("Trip");
        all.push(root.join("Zoo/Zoo.mp4"));
        assert!(
            !delete_folder(&root, "Trip", &all).unwrap(),
            "something is left"
        );
        assert!(root.join("Trip/02 - End/diary.txt").exists());
        assert!(!root.join("Trip/01 - Start").exists() && root.join("Zoo/Zoo.mp4").exists());
        fs::remove_file(root.join("Trip/02 - End/diary.txt")).unwrap();
        assert!(delete_folder(&root, "Trip", &[]).unwrap());
        assert!(delete_folder(&root, "", &videos("")).is_err());
        assert_eq!(look(&root).0.len(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_playlist_goes_with_its_last_video() {
        let root = full("last");
        for v in ["Trip/01 - Start/Start.mp4", "Trip/02 - End/End.mp4"] {
            delete(&root, &place(&root, v)).unwrap();
        }
        assert!(!root.join("Trip").exists());
        assert!(
            root.join("Mine").exists(),
            "the person's own stays, empty as it is"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn names_of_folders_are_safe() {
        assert_eq!(clean_folder("A/../B: c/ ./.x"), "A/B_ c/x");
        assert_eq!(clean_folder("/"), "");
        assert!(within("a/b", "a") && within("a", "a") && !within("ab", "a") && within("x", ""));
        let numbered = |f: &str| {
            number(&Item {
                folder: f.into(),
                ..Default::default()
            })
        };
        assert_eq!(numbered("P/012 - x"), Some(12));
        assert_eq!(
            (numbered("P/x - 12"), numbered("7 - Up"), numbered("")),
            (None, None, None)
        );
    }
}
