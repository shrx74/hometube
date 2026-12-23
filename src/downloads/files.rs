//! Files: moving a finished download to its place, naming and deleting.

use super::answers::{friendly, lines_of};
use super::library::{is_kind, is_media, measure, record_name, short_path, Record};
use super::options::DlOptions;
use super::queue::Job;
use super::tools::quiet;
use super::HIDDEN;
use crate::api::Video;
use crate::util::now;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Instant;

/// Whether a song has the format that was chosen. Videos may end up in another container, as not
/// every one takes everything.
pub(super) fn as_asked(o: &DlOptions, file: &Path) -> bool {
    !o.audio_only
        || !o.exact.is_empty()
        || o.audio_format == "original"
        || is_kind(file, &[&o.audio_format])
}

pub(super) fn work_dir(j: &Job) -> PathBuf {
    j.root
        .join(HIDDEN)
        .join("work")
        .join(format!("{}-{}", j.id, clean_name(&j.video.id)))
}

pub(super) fn clear_work(j: &Job) {
    let _ = fs::remove_dir_all(work_dir(j));
}

/// Whether what is left of a download is a video that comes in pieces. When yt-dlp gives one up
/// halfway, its notes and the pieces don't fit any more: going on from there gives a video with
/// holes. After a pause they do fit.
pub(super) fn in_pieces(j: &Job) -> bool {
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

#[cfg(windows)]
pub(super) fn hide(dir: &Path) {
    let _ = quiet("attrib").arg("+h").arg(dir).status();
}

/// Elsewhere the dot at the start of the name is enough.
#[cfg(not(windows))]
pub(super) fn hide(_dir: &Path) {}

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
pub(super) fn finish(job: &Job, info: &Value, work: &Path) -> Result<String, String> {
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
    use crate::downloads::tests::{empty, job, made};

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
}
