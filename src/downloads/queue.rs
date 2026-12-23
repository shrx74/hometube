//! The queue, and the work on one download.

use super::answers::{
    ffmpeg_tries_again, friendly, last_error, left_out, parse_ytdlp_details, read_probe,
    stage_name, Probe, PIECE_MISSING,
};
use super::files::{as_asked, clean_name, clear_work, finish, hide, in_pieces, work_dir};
use super::library::Library;
use super::options::{arguments, way_out, DlOptions, Rules};
use super::tools::{has_ffmpeg, stop, Tools};
use super::HIDDEN;
use crate::api::{Details, Video};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    pub(super) once: [String; 3],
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
pub(super) struct SavedQueue {
    pub(super) jobs: Vec<Job>,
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
pub(super) struct Queue {
    jobs: Vec<Job>,
    batches: Vec<Batch>,
    pub(super) pids: HashMap<u64, u32>,
    /// Jobs with a worker thread, which may still be winding down after a pause.
    pub(super) live: HashSet<u64>,
    rules: Rules,
    next: u64,
    news: VecDeque<News>,
}

#[derive(Clone)]
pub struct Downloads {
    pub(super) q: Arc<Mutex<Queue>>,
    pub(super) tools: Tools,
    /// Where the unfinished queue is remembered; nowhere during a check.
    memory: Option<PathBuf>,
    /// Held while the queue is written, so that two at once can't mix.
    saving: Arc<Mutex<()>>,
    ctx: Context,
    pub library: Library,
    /// Off in a check that wasn't given a folder of its own.
    pub allowed: bool,
    pub(super) closing: Arc<AtomicBool>,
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

    pub(super) fn remember(&self) {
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

fn watch_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}
