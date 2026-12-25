//! The queue, and the work on one download.

use super::answers::{
    captions_of, ffmpeg_tries_again, first_text, friendly, last_error, left_out,
    parse_ytdlp_details, previews_of, read_probe, stage_name, Probe, PIECE_MISSING,
};
use super::files::{as_asked, clear_half_made, clear_work, finish, hide, in_pieces, work_dir};
use super::folders::{clean_folder, last, missing, note_playlist, Folder};
use super::library::{is_kind, Library};
use super::options::{arguments, way_out, DlOptions, Rules};
use super::tools::{has_ffmpeg, stop, Tools};
use super::HIDDEN;
use crate::api::{Details, Video};
use crate::locks::Mutex;
use crate::util::MayFail;
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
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
    /// One that waits its turn.
    pub fn new(id: u64, video: Video, opts: DlOptions, root: PathBuf, folder: String) -> Self {
        Self {
            id,
            video,
            once: [opts.from.clone(), opts.to.clone(), opts.exact.clone()],
            opts,
            root,
            folder,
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
        }
    }

    pub fn part(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.got as f64 / self.total as f64).clamp(0.0, 1.0) as f32)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Batch {
    pub id: u64,
    pub title: String,
    pub folder: String,
    pub root: PathBuf,
    pub total: usize,
    pub done: usize,
    pub skipped: usize,
}

impl Batch {
    /// How many of its videos are here, new ones and those from before.
    pub fn here(&self) -> usize {
        self.done.saturating_add(self.skipped)
    }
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

/// Far more than anybody will ever download.
const MOST_ID: u64 = 1 << 50;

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
        let mut jobs: Vec<Job> = each(if v.is_array() { &v } else { &v["jobs"] }, &mut whole);
        let mut batches: Vec<Batch> = match &v["batches"] {
            Value::Null => Vec::new(),
            b => each(b, &mut whole),
        };
        // Numbers that were never given out. Counting on from them would go wrong.
        let before = jobs.len() + batches.len();
        jobs.retain(|j| j.id < MOST_ID);
        batches.retain(|b| b.id < MOST_ID);
        whole &= jobs.len() + batches.len() == before;
        // Without its playlist nobody would see a download, so it goes on by itself.
        for j in &mut jobs {
            j.batch_id = j.batch_id.filter(|id| batches.iter().any(|b| b.id == *id));
        }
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

impl Queue {
    fn next_id(&mut self) -> u64 {
        let id = self.next;
        self.next += 1;
        id
    }

    /// A finished one leaves the list. A playlist is news only once all of it is here.
    fn finished(&mut self, at: usize, name: String) {
        let batch = self.jobs.remove(at).batch_id;
        let Some(b) = self.batches.iter().position(|b| Some(b.id) == batch) else {
            self.news.push_back(News::Done(name));
            return;
        };
        self.batches[b].done = self.batches[b].done.saturating_add(1);
        if !self.jobs.iter().any(|j| j.batch_id == batch) {
            let b = self.batches.remove(b);
            let videos = crate::util::count(b.done, "video");
            let news = format!("{} ({videos})", b.title);
            self.news.push_back(News::Done(news));
        }
    }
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

/// How much of a download is here. Picture and sound come one after the other.
#[derive(Default)]
struct Meter {
    /// What the parts before this one weighed.
    before: u64,
    /// What all of it should weigh; 0 when nobody knows.
    expected: u64,
}

#[derive(Debug, PartialEq)]
struct Reading {
    got: u64,
    total: u64,
    speed: f64,
    eta: i64,
}

impl Meter {
    /// Reads "downloading 5000 10000 NA 512.5 9": how it goes, the bytes that are here, all
    /// bytes, all bytes as a guess, bytes in a second and seconds left.
    fn read(&mut self, said: &str) -> Reading {
        let words: Vec<&str> = said.split(' ').collect();
        let n = |i: usize| {
            words
                .get(i)
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        let here = n(1) as u64;
        let whole = if n(2) > 0.0 { n(2) } else { n(3) } as u64;
        let total = if whole > 0 || self.expected > 0 {
            self.expected.max(self.before.saturating_add(whole))
        } else {
            0
        };
        let (got, speed) = (self.before.saturating_add(here), n(4));
        let eta = if speed > 0.0 && total > got {
            ((total - got) as f64 / speed) as i64
        } else {
            n(5) as i64
        };
        if words.first() == Some(&"finished") {
            self.before = self.before.saturating_add(whole.max(here));
        }
        Reading {
            got,
            total,
            speed,
            eta,
        }
    }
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
                fs::copy(m, &copy)
                    .or_else(|_| fs::rename(m, &copy).map(|_| 0))
                    .may_fail("where neither works, the list can't be replaced either");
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
                writing: Arc::default(),
                coming: Arc::default(),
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
        self.q.lock().jobs.clone()
    }

    pub fn batches(&self) -> Vec<Batch> {
        self.q.lock().batches.clone()
    }

    /// The running, waiting or paused download of a video.
    pub fn job_for(&self, id: &str) -> Option<Job> {
        let q = self.q.lock();
        q.jobs.iter().find(|j| j.video.id == id).cloned()
    }

    pub fn news(&self) -> Option<News> {
        self.q.lock().news.pop_front()
    }

    pub fn set_rules(&self, rules: Rules) {
        self.q.lock().rules = rules;
        self.pump();
    }

    pub fn version(&self) -> Option<String> {
        self.tools.version()
    }

    pub fn update_tool(&self) -> Result<String, String> {
        let proxy = self.q.lock().rules.proxy.clone();
        self.tools.update(&proxy)
    }

    /// Fetches the video helper if it is missing, so that the first video doesn't wait for it.
    pub fn prepare(&self) {
        let rules = self.q.lock().rules.clone();
        if !self.allowed || !rules.auto_update_tools || self.tools.is_there() {
            return;
        }
        let tools = self.tools.clone();
        std::thread::spawn(move || {
            tools
                .ready(&rules.proxy, true)
                .may_fail("the first video tries again, and says what is wrong");
        });
    }

    /// While the video helper is on its way: how much of it is here, from 0 to 1.
    pub fn helper_coming(&self) -> Option<f32> {
        let (got, whole) = (*self.tools.coming.lock())?;
        Some(if whole > 0 {
            (got as f64 / whole as f64).min(1.0) as f32
        } else {
            0.0
        })
    }

    /// Has yt-dlp answer one question about a video. Runs on a background thread.
    fn ask(&self, id: &str, how: impl FnOnce(&mut Command, &Rules)) -> Result<Output, String> {
        check_id(id)?;
        let rules = self.q.lock().rules.clone();
        let way = way_out(&rules.proxy)?;
        let tool = self.tools.ready(&rules.proxy, rules.auto_update_tools)?;
        let mut c = tool.command();
        c.args(way).args(["--no-playlist", "--no-warnings"]);
        how(&mut c, &rules);
        c.args(["--", &watch_url(id)]).output().map_err(not_started)
    }

    /// Asks what a video offers.
    pub fn probe(&self, id: &str) -> Result<Probe, String> {
        let out = self.ask(id, |c, rules| {
            c.arg("-J");
            if !rules.browser.is_empty() {
                c.args(["--cookies-from-browser", &rules.browser]);
            }
        })?;
        match serde_json::from_slice::<Value>(&out.stdout) {
            Ok(v) if v["formats"].is_array() => Ok(read_probe(&v)),
            _ => Err(reason(&out)),
        }
    }

    /// Everything about a video or livestream, for when the server can't give it.
    pub fn fetch_ytdlp_details(&self, id: &str) -> Result<Details, String> {
        parse_ytdlp_details(&self.all_about(id)?, id)
    }

    /// The same with subtitles and the seek bar's pictures, for when there is no server at all.
    pub fn find(&self, id: &str) -> Result<Details, String> {
        if !self.allowed {
            return Err("Nothing is fetched from YouTube in this window.".into());
        }
        let json = self.all_about(id)?;
        let mut d = parse_ytdlp_details(&json, id)?;
        d.captions = captions_of(&json);
        d.previews = previews_of(&json);
        Ok(d)
    }

    fn all_about(&self, id: &str) -> Result<Value, String> {
        let out = self.ask(id, |c, _| {
            c.args(["-J", "--retries", "1", "--extractor-retries", "1"]);
        })?;
        let json: Value = serde_json::from_slice(&out.stdout).map_err(|_| reason(&out))?;
        if !out.status.success() && !json["formats"].is_array() && json["manifest_url"].is_null() {
            return Err(reason(&out));
        }
        Ok(json)
    }

    /// Fetches the subtitles in one language into a new folder inside `cache_dir`. Asks only
    /// once, and `lang` can't be a list, a pattern or an option.
    pub fn fetch_subtitle_ytdlp(
        &self,
        id: &str,
        lang: &str,
        cache_dir: &Path,
    ) -> Result<PathBuf, String> {
        check_id(id)?;
        let lang = lang.trim();
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        if lang.is_empty() || lang.len() > 16 || !lang.bytes().all(plain) {
            return Err("That subtitle language isn't valid.".into());
        }
        let dir = cache_dir.join(format!(
            "tmp-{id}-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        fs::create_dir_all(&dir)
            .map_err(|e| format!("Couldn't prepare a subtitle cache folder: {e}"))?;
        let found = self.subtitle_into(&dir, id, lang);
        if found.is_err() {
            fs::remove_dir_all(&dir).may_fail("an empty folder in the cache is in nobody's way");
        }
        found
    }

    fn subtitle_into(&self, dir: &Path, id: &str, lang: &str) -> Result<PathBuf, String> {
        let out = self.ask(id, |c, _| {
            c.args(["--skip-download", "--write-subs", "--write-auto-subs"])
                .args(["--retries", "0", "--extractor-retries", "0"])
                .args(["--fragment-retries", "0", "--sub-langs", lang])
                .args(["--sub-format", "srt/vtt/best", "-o", "%(id)s.%(ext)s"])
                // Not as a part of "-o", as yt-dlp would change some folder names.
                .current_dir(dir);
        })?;
        let said = String::from_utf8_lossy(&out.stderr).to_lowercase();
        if said.contains("429") || said.contains("too many requests") {
            return Err(
                "YouTube rate-limited subtitle downloads (too many requests). Try again later."
                    .into(),
            );
        }
        let files = fs::read_dir(dir).into_iter().flatten().flatten();
        let mut files: Vec<PathBuf> = files.map(|e| e.path()).filter(|p| p.is_file()).collect();
        files.sort();
        ["srt", "vtt"]
            .iter()
            .find_map(|kind| files.iter().find(|p| is_kind(p, &[kind])))
            .cloned()
            .ok_or("No subtitles were found for that language.".into())
    }

    pub fn add(
        &self,
        video: Video,
        opts: DlOptions,
        root: PathBuf,
        folder: &str,
    ) -> Result<(), String> {
        check_id(&video.id)?;
        if !self.allowed {
            return Ok(());
        }
        {
            let mut q = self.q.lock();
            let id = q.next_id();
            q.jobs
                .push(Job::new(id, video, opts, root, clean_folder(folder)));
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
        let folder = opts.folder_for(title);
        let all: Vec<Video> = videos
            .into_iter()
            .filter(|v| crate::util::is_id(&v.id))
            .collect();
        let total = all.len();
        let mut skipped = 0usize;
        let mut candidates = Vec::new();
        for (i, v) in all.iter().cloned().enumerate() {
            let track_num = i + 1;
            if skip_existing && self.library.find_in_folder(&folder, &v.id).is_some() {
                skipped += 1;
                continue;
            }
            candidates.push((track_num, v));
        }
        if opts.playlist_folder && !title.trim().is_empty() {
            note_playlist(&root, &folder, &all);
        }
        let title = match title.trim() {
            "" => "Playlist",
            t => t,
        };
        let batch = Batch {
            title: title.into(),
            folder,
            root,
            total,
            skipped,
            ..Default::default()
        };
        Ok(self.add_numbered(batch, candidates, opts, skip_existing))
    }

    /// Gets what isn't there of a playlist that was downloaded before.
    pub fn add_missing(&self, folder: &Folder, opts: DlOptions, root: PathBuf) -> BatchSummary {
        if !self.allowed {
            return BatchSummary::default();
        }
        let gone = missing(folder, &self.library.items());
        let total = folder.videos.len();
        let batch = Batch {
            title: last(&folder.path).into(),
            folder: folder.path.clone(),
            root,
            total,
            skipped: total - gone.len(),
            ..Default::default()
        };
        self.add_numbered(batch, gone, opts, true)
    }

    /// Whether something is still on its way into this folder.
    pub fn busy_in(&self, root: &Path, folder: &str) -> bool {
        let below = |j: &Job| format!("{}/", j.folder).starts_with(&format!("{folder}/"));
        self.q
            .lock()
            .jobs
            .iter()
            .any(|j| j.root == root && below(j))
    }

    /// Queues the videos of a playlist with their numbers in it.
    fn add_numbered(
        &self,
        batch: Batch,
        candidates: Vec<(usize, Video)>,
        opts: DlOptions,
        skip_queued: bool,
    ) -> BatchSummary {
        let mut skipped = batch.skipped;
        let index_width = batch.total.to_string().len().max(2);
        let queued = {
            let mut q = self.q.lock();
            let mut to_add = Vec::new();
            for (track_num, v) in candidates {
                if skip_queued
                    && q.jobs
                        .iter()
                        .any(|j| j.video.id == v.id && j.folder == batch.folder)
                {
                    skipped += 1;
                    continue;
                }
                to_add.push((track_num, v));
            }
            if to_add.is_empty() {
                return BatchSummary { queued: 0, skipped };
            }
            let batch_id = q.next_id();
            let queued = to_add.len();
            let (root, folder) = (batch.root.clone(), batch.folder.clone());
            q.batches.push(Batch {
                id: batch_id,
                skipped,
                ..batch
            });
            for (track_num, video) in to_add {
                let id = q.next_id();
                q.jobs.push(Job {
                    batch_id: Some(batch_id),
                    index: Some(track_num),
                    index_width,
                    ..Job::new(id, video, opts.clone(), root.clone(), folder.clone())
                });
            }
            queued
        };
        self.remember();
        self.pump();
        BatchSummary { queued, skipped }
    }

    pub fn pause(&self, id: u64) {
        self.pause_where(|j| j.id == id);
    }

    pub fn pause_batch(&self, batch_id: u64) {
        self.pause_where(|j| {
            j.batch_id == Some(batch_id) && matches!(j.state, State::Waiting | State::Running)
        });
    }

    fn pause_where(&self, which: impl Fn(&Job) -> bool) {
        let mut pids = Vec::new();
        {
            let mut q = self.q.lock();
            let q = &mut *q;
            for j in q.jobs.iter_mut().filter(|j| which(j)) {
                j.state = State::Paused;
                j.speed = 0.0;
                pids.extend(q.pids.get(&j.id).copied());
            }
        }
        for p in pids {
            stop(p, false);
        }
        self.remember();
        self.pump();
    }

    pub fn resume(&self, id: u64) {
        self.resume_where(|j| j.id == id && j.state != State::Running);
    }

    pub fn resume_batch(&self, batch_id: u64) {
        self.resume_where(|j| j.batch_id == Some(batch_id) && j.state == State::Paused);
    }

    fn resume_where(&self, which: impl Fn(&Job) -> bool) {
        if !self.allowed {
            return;
        }
        for j in self.q.lock().jobs.iter_mut().filter(|j| which(j)) {
            j.state = State::Waiting;
            j.error.clear();
        }
        self.remember();
        self.pump();
    }

    pub fn cancel(&self, id: u64) {
        self.cancel_where(|j| j.id == id);
    }

    pub fn cancel_batch(&self, batch_id: u64) {
        self.cancel_where(|j| j.batch_id == Some(batch_id));
    }

    /// Stops downloads and clears away what there was of them.
    fn cancel_where(&self, which: impl Fn(&Job) -> bool) {
        let removed: Vec<(Option<u32>, Job, bool)> = {
            let mut q = self.q.lock();
            let q = &mut *q;
            let gone: Vec<Job> = q.jobs.extract_if(.., |j| which(j)).collect();
            let left = |b: &Batch| q.jobs.iter().any(|j| j.batch_id == Some(b.id));
            q.batches
                .retain(|b| left(b) || !gone.iter().any(|j| j.batch_id == Some(b.id)));
            gone.into_iter()
                .map(|j| (q.pids.get(&j.id).copied(), q.live.contains(&j.id), j))
                .map(|(pid, live, j)| (pid, j, live))
                .collect()
        };
        for (pid, job, live) in removed {
            if let Some(p) = pid {
                stop(p, false);
            }
            // A worker that is still winding down clears its own folder.
            if !live {
                clear_work(&job);
            }
        }
        self.remember();
        self.pump();
    }

    pub fn busy(&self) -> bool {
        !self.q.lock().pids.is_empty()
    }

    /// When the app closes: programs stop, and the queue is kept for next time.
    pub fn close(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.remember();
        let pids: Vec<u32> = self.q.lock().pids.values().copied().collect();
        for p in &pids {
            stop(*p, false);
        }
        let since = Instant::now();
        while !self.q.lock().pids.is_empty() && since.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(30));
        }
        for p in self.q.lock().pids.values() {
            stop(*p, true);
        }
        // Waits for a save that is still going on, and has what changed in the meantime.
        self.remember();
    }

    pub(super) fn remember(&self) {
        let Some(m) = &self.memory else { return };
        // Before looking at the queue, so the last one to write has the newest list.
        let _one = self.saving.lock();
        let saved = {
            let q = self.q.lock();
            SavedQueue {
                jobs: q.jobs.clone(),
                batches: q.batches.clone(),
            }
        };
        if let Ok(b) = serde_json::to_vec(&saved) {
            if let Some(d) = m.parent() {
                fs::create_dir_all(d).may_fail("writing the list there then fails as well");
            }
            crate::vault::write_whole(m, &b)
                .may_fail("the list from before stays, and the next change writes it again");
        }
    }

    /// Starts waiting downloads while there is room for them.
    fn pump(&self) {
        if self.closing.load(Ordering::SeqCst) {
            return;
        }
        let mut q = self.q.lock();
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
        crate::windows::wake(&self.ctx);
    }

    fn change(&self, id: u64, f: impl FnOnce(&mut Job)) {
        if let Some(j) = self.q.lock().jobs.iter_mut().find(|j| j.id == id) {
            f(j);
        }
        crate::windows::wake(&self.ctx);
    }

    fn work(&self, job: Job) {
        let result = self.run(&job);
        {
            let mut q = self.q.lock();
            q.pids.remove(&job.id);
            q.live.remove(&job.id);
            let at = q.jobs.iter().position(|j| j.id == job.id);
            match at {
                // Cancelled while it ran.
                None => clear_work(&job),
                Some(i) => match result {
                    Ok(name) => {
                        q.finished(i, name);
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
        check_id(&job.video.id)?;
        let id = job.id;
        let rules = self.q.lock().rules.clone();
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
        clear_half_made(job).map_err(|e| friendly(&e.to_string()))?;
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
            let mut q = self.q.lock();
            if !q
                .jobs
                .iter()
                .any(|j| j.id == id && j.state == State::Running)
                || self.closing.load(Ordering::SeqCst)
            {
                return Err(String::new());
            }
            let child = c.spawn().map_err(not_started)?;
            q.pids.insert(id, child.id());
            child
        };
        self.change(id, |j| j.stage = "Asking about the video…".into());
        let info = self.follow(id, &mut child);
        let status = child.wait().map_err(|e| e.to_string());
        self.q.lock().pids.remove(&id);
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
        let errors = child.stderr.take();
        std::thread::scope(|threads| {
            let heard = threads.spawn(|| self.listen(id, errors));
            let info = self.read(id, child);
            (info, heard.join().unwrap_or_default())
        })
    }

    /// Collects what goes wrong. The real yt-dlp also says here what it does with a file that it
    /// has fetched.
    fn listen(&self, id: u64, errors: Option<impl Read>) -> String {
        let mut all = String::new();
        let Some(errors) = errors else {
            return all;
        };
        for line in BufReader::new(errors).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            match line
                .trim()
                .strip_prefix(MARK)
                .and_then(|l| l.strip_prefix('F'))
            {
                Some(said) => self.now_does(id, said),
                None => all.extend([&*line, "\n"]),
            }
        }
        all
    }

    /// Shows that a file is being joined or converted, which can take a while.
    fn now_does(&self, id: u64, said: &str) {
        let stage = stage_name(said.split(' ').next().unwrap_or_default());
        self.change(id, |j| {
            j.stage = stage.into();
            j.speed = 0.0;
        });
    }

    fn read(&self, id: u64, child: &mut Child) -> Option<Value> {
        let mut info = None;
        let mut meter = Meter::default();
        if let Some(out) = child.stdout.take() {
            for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line);
                let line = line.trim_start_matches('\r').trim();
                let Some(rest) = line.strip_prefix(MARK) else {
                    continue;
                };
                // By letters: what follows the mark can be anything.
                let mut said = rest.chars();
                let (kind, rest) = (said.next(), said.as_str());
                match kind {
                    Some('I') => {
                        let v: Value = serde_json::from_str(rest).unwrap_or_default();
                        meter.expected = v["filesize_approx"].as_f64().unwrap_or(0.0) as u64;
                        // A pasted link comes without a name.
                        self.change(id, |j| {
                            if j.video.title.is_empty() {
                                j.video.title = first_text(&v, &["title"]);
                                j.video.author = first_text(&v, &["channel"]);
                                j.video.length = v["duration"].as_f64().unwrap_or(0.0) as i64;
                            }
                        });
                    }
                    Some('M') => info = serde_json::from_str(rest).ok(),
                    Some('F') => self.now_does(id, rest),
                    Some('P') => {
                        let now = meter.read(rest);
                        // Subtitles and covers report too, but are over at once.
                        self.change(id, |j| {
                            j.stage = "Downloading".into();
                            (j.got, j.total) = (now.got, now.total);
                            (j.speed, j.eta) = (now.speed, now.eta);
                        });
                    }
                    _ => {}
                }
            }
        }
        info
    }
}

pub(super) fn check_id(id: &str) -> Result<(), String> {
    match crate::util::is_id(id) {
        true => Ok(()),
        false => Err("That doesn't look like a valid video ID.".into()),
    }
}

fn not_started(e: std::io::Error) -> String {
    format!("The downloader didn't start: {e}")
}

/// Why it gave no answer.
fn reason(out: &Output) -> String {
    friendly(last_error(&String::from_utf8_lossy(&out.stderr)))
}

fn watch_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_is_counted_on_top_of_the_picture() {
        let mut m = Meter {
            expected: 1000,
            ..Default::default()
        };
        let r = m.read("downloading 200 800 NA 100 1");
        assert_eq!((r.got, r.total, r.eta), (200, 1000, 8));
        m.read("finished 800 800 NA NA NA");
        let r = m.read("downloading 50 300 NA 10 1");
        // Together they are more than yt-dlp had thought.
        assert_eq!((r.got, r.total, r.eta), (850, 1100, 25));
    }

    #[test]
    fn nothing_is_made_up_about_a_size_nobody_knows() {
        let r = Meter::default().read("downloading 200 NA NA NA NA");
        let nothing = Reading {
            got: 200,
            total: 0,
            speed: 0.0,
            eta: 0,
        };
        assert_eq!(r, nothing);
        assert_eq!(Meter::default().read("").got, 0);
        // A guess is better than nothing.
        let r = Meter::default().read("downloading 200 NA 900.5 NA 7");
        assert_eq!((r.total, r.eta), (900, 7));
    }

    #[test]
    fn huge_numbers_from_yt_dlp_stay_huge() {
        let mut m = Meter::default();
        for _ in 0..2 {
            m.read("finished 1e30 1e30 NA NA NA");
        }
        assert_eq!(m.read("downloading 5 5 NA 1 1").got, u64::MAX);
    }

    #[test]
    fn a_playlist_is_news_once_with_its_last_video() {
        for (done, says) in [
            (0, "List (2 videos)".to_string()),
            (usize::MAX, {
                // From a damaged list.
                format!("List ({} videos)", usize::MAX)
            }),
        ] {
            let job = |id| Job {
                batch_id: Some(9),
                ..Job::new(
                    id,
                    Video::default(),
                    DlOptions::default(),
                    PathBuf::new(),
                    String::new(),
                )
            };
            let mut q = Queue {
                jobs: vec![job(1), job(2)],
                batches: vec![Batch {
                    id: 9,
                    title: "List".into(),
                    folder: String::new(),
                    root: PathBuf::new(),
                    total: 2,
                    done,
                    skipped: 0,
                }],
                ..Default::default()
            };
            q.finished(0, "One".into());
            assert!(q.news.is_empty());
            q.finished(0, "Two".into());
            assert!(q.batches.is_empty());
            let news: Vec<_> = q.news.drain(..).collect();
            assert!(matches!(&news[..], [News::Done(n)] if *n == says),);
        }
    }
}
