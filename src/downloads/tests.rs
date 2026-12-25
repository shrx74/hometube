//! A download from start to end, with a stand-in for yt-dlp.

use super::answers::left_out;
#[cfg(unix)]
use super::answers::PIECE_MISSING;
use super::files::{clear_work, delete, finish, sidecars, work_dir};
use super::library::{cover_in, local_details, measure, scan, Item, Library, Record};
use super::options::{arguments, DlOptions, Rules};
use super::queue::{BatchSummary, Downloads, Job, News, SavedQueue, State};
use super::tools::Tools;
use super::*;
use crate::api::Video;
use crate::util::now;
use eframe::egui::Context;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn finished_files_are_moved_found_and_deleted() {
    let root = std::env::temp_dir().join(format!("hometube-dl-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mut job = job(&root, 1, "");
    job.folder = "List".into();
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
    lib.shelf.lock().root = root.clone();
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
    d.library.shelf.lock().root = root.clone();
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
    let legacy_job = [Job {
        video: mk("aqz-KE-bpKQ", "Legacy"),
        state: State::Waiting,
        ..job(&root, 42, "Legacy")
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
        folder: "Series".into(),
        batch_id: Some(1),
        index: Some(1),
        index_width: 2,
        ..job(&root, 1, "Talk")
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
pub(super) fn empty(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hometube-dl-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

pub(super) fn job(root: &Path, id: u64, title: &str) -> Job {
    let video = Video {
        id: "jNQXAC9IVRw".into(),
        title: title.into(),
        ..Default::default()
    };
    Job {
        state: State::Running,
        ..Job::new(id, video, DlOptions::default(), root.into(), String::new())
    }
}

/// A download as yt-dlp leaves it in the work folder, and what it says about it.
pub(super) fn made(job: &Job, others: &[&str]) -> Value {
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

/// The folder of a playlist can be a link to another disk, where nothing can simply be renamed to.
#[cfg(target_os = "linux")]
#[test]
fn everything_of_a_video_gets_to_another_disk() {
    use std::os::unix::fs::MetadataExt;
    let root = empty("two-disks");
    let there = Path::new("/dev/shm").join(root.file_name().unwrap());
    let disk = |p: &Path| fs::metadata(p).map(|m| m.dev()).ok();
    if fs::create_dir_all(&there).is_err() || disk(&there) == disk(&root) {
        return;
    }
    std::os::unix::fs::symlink(&there, root.join("List")).unwrap();
    let mut j = job(&root, 1, "Trip");
    j.folder = "List".into();
    let info = made(&j, &["cover/a.jpg", "Trip.fr.srt"]);
    finish(&j, &info, &work_dir(&j)).unwrap();
    let mut names: Vec<String> = fs::read_dir(there.join("Trip"))
        .unwrap()
        .flatten()
        .map(|f| f.file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["Trip.fr.srt", "Trip.mp4", "cover.jpg"]);
    let _ = fs::remove_dir_all(&there);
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
    while !d.q.lock().live.is_empty() {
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
fn a_download_with_a_hole_is_not_finished() {
    let base = empty("hole");
    let root = base.join("downloads");
    let script = r#"echo '[hls @ 0x1] Segment 5 of playlist 0 failed too many times, skipping' >&2
echo x > "$dir/Talk.mp4"; says "$dir/Talk.mp4""#;
    let d = download_with(&base, &root, DlOptions::default(), script);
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

/// Like the real one: the result has its final name while it is still being made, and is taken for
/// finished when it is found.
#[cfg(unix)]
#[test]
fn what_was_half_converted_is_made_again() {
    let base = empty("half-made");
    let song = |format: &str| DlOptions {
        audio_only: true,
        audio_format: format.into(),
        ..Default::default()
    };
    for (name, o, from, to) in [
        ("mp3", song("mp3"), "webm", "mp3"),
        ("m4a", song("mp3"), "m4a", "mp3"),
        ("original", song("original"), "webm", "opus"),
        ("film", DlOptions::default(), "mkv", "mp4"),
    ] {
        let base = base.join(name);
        let root = base.join("downloads");
        let script = format!(
            r#"from="$dir/Talk.{from}"; to="$dir/Talk.{to}"
[ -e "$to" ] && {{ says "$to"; exit; }}
[ -e "$from" ] || {{ echo source > "$from"; echo half > "$to"; echo 'ERROR: stopped' >&2; exit 1; }}
echo whole > "$to"; rm "$from"; says "$to""#
        );
        let d = download_with(&base, &root, o, &script);
        assert_eq!(d.jobs()[0].state, State::Failed, "{name}");
        d.resume(d.jobs()[0].id);
        wait(&d);
        let made = scan(&root, &HashMap::new()).0;
        let text = fs::read_to_string(&made[0].path).unwrap();
        assert_eq!(text, "whole\n", "{name}");
    }
    let _ = fs::remove_dir_all(&base);
}

/// The real one says so where others tell their errors.
#[cfg(unix)]
#[test]
fn converting_is_shown_as_such() {
    let base = empty("stages");
    let script = r#"printf '\001FExtractAudio\n' >&2
while [ ! -e "$dir/go" ]; do sleep 0.02; done
echo 'ERROR: No space left on device' >&2; exit 1"#;
    let d = with_stand_in(&base, "", script);
    let root = base.join("downloads");
    d.add(some_videos(1).remove(0), DlOptions::default(), root, "")
        .unwrap();
    let since = Instant::now();
    while d.jobs()[0].stage != "Converting the audio…" {
        assert!(since.elapsed() < Duration::from_secs(10), "{:?}", d.jobs());
        std::thread::sleep(Duration::from_millis(5));
    }
    fs::write(work_dir(&d.jobs()[0]).join("go"), "").unwrap();
    wait(&d);
    assert!(d.jobs()[0].error.contains("disk is full"));
    let _ = fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[test]
fn odd_words_from_yt_dlp_do_not_stop_a_download() {
    let base = empty("odd-words");
    // Its own kind of line, but going on with a letter of two bytes, and with half of one.
    let script = r#"printf '\001\303\251\n\001\303\n\001\n'
printf '\001Pdownloading 1e30 1e30 NA -5 1e30\n\001Pfinished 1e30 NA NA NA NA\n'
printf '\001Pdownloading 1e30 1e30 NA 1 NA\n'
echo x > "$dir/Talk.mp4"; says "$dir/Talk.mp4""#;
    let root = base.join("downloads");
    let d = download_with(&base, &root, DlOptions::default(), script);
    assert!(matches!(d.news(), Some(News::Done(_))), "{:?}", d.jobs());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn videos_of_a_playlist_that_cannot_be_read_are_still_shown() {
    let data = empty("lost-playlist");
    let file = data.join("downloads.json");
    let o = DlOptions::default();
    resting(&data)
        .add_batch(some_videos(2), o, data.join("dl"), "List", false)
        .unwrap();
    let mut v: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    v["batches"][0]["total"] = "many".into();
    fs::write(&file, v.to_string()).unwrap();
    let d = resting(&data);
    assert!(d.batches().is_empty());
    // The page shows what belongs to no playlist one by one.
    let seen = d.jobs().iter().filter(|j| j.batch_id.is_none()).count();
    assert_eq!(seen, 2);
    let _ = fs::remove_dir_all(&data);
}

#[test]
fn odd_numbers_in_the_saved_list_do_no_harm() {
    let data = empty("odd-numbers");
    let file = data.join("downloads.json");
    let d = resting(&data);
    let o = DlOptions::default();
    d.add_batch(some_videos(3), o.clone(), data.join("dl"), "List", false)
        .unwrap();
    let text = fs::read_to_string(&file).unwrap();
    let mut v: Value = serde_json::from_str(&text).unwrap();
    v["jobs"][0]["index_width"] = 100_000.into();
    v["jobs"][1]["id"] = u64::MAX.into();
    v["batches"][0]["done"] = u64::MAX.into();
    fs::write(&file, v.to_string()).unwrap();
    let d = resting(&data);
    let left: Vec<String> = d.jobs().into_iter().map(|j| j.video.title).collect();
    assert_eq!(
        left,
        ["Video 0", "Video 2"],
        "the one without a real number is left out"
    );
    assert!(data.join("downloads.json.damaged").exists());
    let j = d.jobs().remove(0);
    let info = made(&j, &[]);
    finish(&j, &info, &work_dir(&j)).unwrap();
    d.add(some_videos(1).remove(0), o, data.join("dl"), "")
        .unwrap();
    let mut ids: Vec<u64> = d.jobs().iter().map(|j| j.id).collect();
    ids.dedup();
    assert_eq!(ids.len(), 3);
    // The same for the number of a playlist.
    v["batches"][0]["id"] = u64::MAX.into();
    fs::write(&file, v.to_string()).unwrap();
    assert!(resting(&data).batches().is_empty());
    let _ = fs::remove_dir_all(&data);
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
            assert!(d.q.lock().pids.is_empty(), "it really stopped");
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
    while d.q.lock().live.contains(&j.id) {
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
        writing: Arc::default(),
        coming: Arc::default(),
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
