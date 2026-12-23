//! Embedded SQLite storage engine (`library.db`, WAL mode) with background writer
//! so disk I/O never blocks the UI thread, plus lossless one-time migration from `library.json`.

use crate::api::Video;
use crate::backups::{Forget, Why};
use crate::store::{BlockedChannel, Data, List, Note, Profile, Seen, Settings, Sub};
use crate::vault::{self, Key};
use rusqlite::{params, Connection, OpenFlags};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const DB_FILE: &str = "library.db";
const LEGACY_FILE: &str = "library.json";
const LEGACY_BACKUP: &str = "library.json.bak";
/// The library while a password is set: the same database, encrypted as a whole.
const VAULT_FILE: &str = "library.vault";
const VAULT_BACKUP: &str = "library.json.bak.vault";
const FOR_LIBRARY: &[u8] = b"hometube library";
const FOR_BACKUP: &[u8] = b"hometube backup";

/// How the tables are laid out, counted up with every change to them. Up to 0.2.0 there was no
/// number, which reads as 0.
const LAYOUT: i64 = 1;

/// A question for the database, answered by the thread that owns it.
type Ask = Box<dyn FnOnce(&Connection) + Send>;

/// Metadata stored per subscribed channel for conditional RSS requests (`ETag`/`If-Modified-Since`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeedMeta {
    pub etag: String,
    pub last_modified: String,
    pub updated_at: i64,
}

/// Targeted SQLite write operations executed off the UI thread.
pub enum DbOp {
    SaveSettings(Box<Settings>),
    UpsertSub(Sub, i64),
    DeleteSub(String),
    UpsertProfile(Profile, i64),
    DeleteProfile(String),
    SetProfileSub {
        profile_id: String,
        channel_id: String,
        member: bool,
    },
    UpsertHistory(Seen),
    UpdateHistoryPos {
        video_id: String,
        pos: f64,
        watched: bool,
    },
    DeleteHistory(String),
    ClearHistory,
    UpsertLiked(Video, i64),
    DeleteLiked(String),
    UpsertLater(Video, i64),
    DeleteLater(String),
    UpsertPlaylist {
        id: String,
        name: String,
        created_at: i64,
    },
    RenamePlaylist {
        id: String,
        name: String,
    },
    DeletePlaylist(String),
    ReplacePlaylistItems {
        playlist_id: String,
        videos: Vec<Video>,
        now: i64,
    },
    UpsertSearch(String, i64),
    RemoveSearch(String),
    SaveFeedCache {
        channel_id: String,
        videos: Vec<Video>,
        fetched_at: i64,
        meta: Option<FeedMeta>,
    },
    UpsertBlockedChannel(BlockedChannel, i64),
    DeleteBlockedChannel(String),
    UpsertBlockedKeyword(String),
    DeleteBlockedKeyword(String),
    UpsertSponsorAllow(BlockedChannel),
    DeleteSponsorAllow(String),
    UpsertNote(Note),
    DeleteNote(String),
    /// The whole Watch later list in this order, after something was put back in its place.
    ReplaceLater(Vec<Video>),
    AddStat(crate::stats::Row),
    ClearStats,
    ReplaceAll(Box<Data>),
    /// Something that is written as a whole, under its name.
    Keep(&'static str, String),
    Read(Ask),
    /// Answers whether everything so far is on the disk.
    Flush(SyncSender<bool>),
    Shutdown,
}

/// Why a library isn't used. Nothing is written to it then.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// Its file can't be opened, or not for writing.
    Blocked(String),
    /// Parts of it can't be read.
    Damaged,
    /// There is none, but there are copies of one.
    Missing,
    /// A newer HomeTube made it, and may have put things in it that this one doesn't know.
    Newer,
    /// It is encrypted, but the lock that goes with it is gone.
    NoLock,
}

impl Trouble {
    fn of(e: &rusqlite::Error) -> Self {
        if is_damage(e) {
            Self::Damaged
        } else {
            Self::Blocked(in_words(e))
        }
    }
}

fn is_damage(e: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode::*;
    matches!(e.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase))
}

/// How often saving is tried again while it doesn't work.
const AGAIN: Duration = Duration::from_secs(5);

/// How the saving goes, as the app sees it.
#[derive(Default)]
struct Saving {
    /// Changes handed over so far, and how many of them are on the disk (or never will be).
    asked: AtomicU64,
    done: AtomicU64,
    /// Why it doesn't work at the moment.
    trouble: Mutex<Option<String>>,
    /// Something that can't be saved, however often it is tried.
    lost: Mutex<Option<String>>,
}

impl Saving {
    fn set(&self, trouble: Option<String>) {
        *self.trouble.lock().unwrap() = trouble;
    }
}

/// Whether the same change may well go through a little later.
fn may_pass(e: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode::*;
    matches!(
        e.sqlite_error_code(),
        Some(
            DiskFull
                | DatabaseBusy
                | DatabaseLocked
                | SystemIoFailure
                | ReadOnly
                | CannotOpen
                | PermissionDenied
                | OutOfMemory
                | FileLockingProtocolFailed
        )
    )
}

fn in_words(e: &rusqlite::Error) -> String {
    use rusqlite::ErrorCode::*;
    match e.sqlite_error_code() {
        Some(DiskFull) => "the disk is full".into(),
        Some(DatabaseBusy | DatabaseLocked) => "another program is using the library".into(),
        Some(ReadOnly | CannotOpen | PermissionDenied) => "its file can't be written".into(),
        Some(DatabaseCorrupt | NotADatabase) => {
            "its file is damaged. Restart HomeTube to mend it".into()
        }
        _ => e.to_string(),
    }
}

/// The copies HomeTube keeps of this library by itself. What the person deletes from the
/// history has to go from them too.
struct Copies {
    dir: PathBuf,
    key: Option<Key>,
    forget: Forget,
    since: Option<Instant>,
}

impl Copies {
    fn new(dir: &Path, key: Option<&Key>) -> Self {
        Self {
            dir: dir.to_path_buf(),
            key: key.cloned(),
            forget: Forget::default(),
            since: None,
        }
    }

    fn daily(&self, data: &Data) {
        // No room for a copy is no reason to bother anybody; saving itself tells about that.
        let _ = crate::backups::daily(&self.dir, self.key.as_ref(), data);
    }

    fn follow(&mut self, op: &DbOp) {
        let f = &mut self.forget;
        match op {
            DbOp::ClearHistory => f.history = true,
            DbOp::ClearStats => f.stats = true,
            DbOp::DeleteHistory(id) => {
                f.videos.insert(id.clone());
            }
            DbOp::RemoveSearch(q) => {
                f.searches.insert(q.clone());
            }
            _ => return,
        }
        self.since = Some(Instant::now());
        if self.forget.history || self.forget.stats {
            self.tidy();
        }
    }

    /// Single videos often go one after the other, so that waits for a pause.
    fn tidy_at(&self) -> Option<Instant> {
        self.since.map(|t| t + Duration::from_secs(1))
    }

    fn tidy(&mut self) {
        if self.since.take().is_some() {
            let forget = std::mem::take(&mut self.forget);
            crate::backups::forget(&self.dir, self.key.as_ref(), &forget);
        }
    }
}

/// Changes that couldn't be saved yet, in their order.
#[derive(Default)]
struct Waiting(VecDeque<DbOp>);

impl Waiting {
    /// What comes every few seconds takes the place of the one before, so a long wait stays small.
    fn push(&mut self, op: DbOp) {
        let same = match (self.0.back_mut(), &op) {
            // It is fetched again anyway.
            (_, DbOp::SaveFeedCache { .. }) => return,
            (Some(DbOp::SaveSettings(_)), DbOp::SaveSettings(_)) => true,
            (Some(DbOp::Keep(a, _)), DbOp::Keep(b, _)) => a == b,
            (
                Some(DbOp::UpdateHistoryPos {
                    video_id: a,
                    watched: before,
                    ..
                }),
                DbOp::UpdateHistoryPos {
                    video_id: b,
                    watched,
                    ..
                },
            ) => a == b && (*watched || !*before),
            _ => false,
        };
        if same {
            self.0.pop_back();
        }
        self.0.push_back(op);
    }
}

/// Does one change after the other. One that doesn't go through is tried until it does, and
/// those after it wait for their turn.
fn work(mut conn: Connection, rx: Receiver<DbOp>, saving: &Saving, mut copies: Copies) {
    let mut waiting = Waiting::default();
    let mut all_done = 0;
    // Once the file turns out to be damaged nothing more goes into it.
    let stopped = std::cell::Cell::new(false);
    let go = |conn: &mut Connection, waiting: &mut Waiting, seen: u64| -> bool {
        while let Some(op) = waiting.0.front() {
            if stopped.get() {
                return false;
            }
            match apply_op(conn, op) {
                Err(e) if is_damage(&e) => {
                    saving.set(Some(in_words(&e)));
                    stopped.set(true);
                    return false;
                }
                Err(e) if may_pass(&e) => {
                    saving.set(Some(in_words(&e)));
                    return false;
                }
                Err(e) => *saving.lost.lock().unwrap() = Some(in_words(&e)),
                Ok(()) => {}
            }
            waiting.0.pop_front();
        }
        saving.set(None);
        saving.done.store(seen, Ordering::Release);
        true
    };
    let mut next = Instant::now();
    loop {
        let until = match waiting.0.is_empty() {
            true => copies.tidy_at(),
            false => Some(next),
        };
        let op = match until {
            None => rx.recv().ok(),
            Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(op) => Some(op),
                Err(mpsc::RecvTimeoutError::Disconnected) => None,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    copies.tidy();
                    if !waiting.0.is_empty() {
                        go(&mut conn, &mut waiting, all_done);
                        next = Instant::now() + AGAIN;
                    }
                    continue;
                }
            },
        };
        match op {
            None | Some(DbOp::Shutdown) => {
                go(&mut conn, &mut waiting, all_done);
                copies.tidy();
                return;
            }
            Some(DbOp::Flush(done)) => {
                let _ = done.send(go(&mut conn, &mut waiting, all_done));
            }
            Some(DbOp::Read(ask)) => ask(&conn),
            Some(op) => {
                copies.follow(&op);
                all_done += 1;
                let first = waiting.0.is_empty();
                if first {
                    // Not through `push`, which leaves out what isn't worth waiting for.
                    waiting.0.push_back(op);
                    if !go(&mut conn, &mut waiting, all_done) {
                        next = Instant::now() + AGAIN;
                        if let Some(op) = waiting.0.pop_back() {
                            waiting.push(op);
                        }
                    }
                } else {
                    waiting.push(op);
                }
            }
        }
    }
}

pub struct Db {
    path: PathBuf,
    read_only: bool,
    tx: Option<Sender<DbOp>>,
    worker: Option<JoinHandle<()>>,
    closed: Option<Trouble>,
    locked: bool,
    saving: Arc<Saving>,
}

impl Db {
    /// Opens the database (migrating `library.json` if needed) and loads all persisted data.
    /// When `read_only` is true, nothing on disk is created, migrated, or modified.
    /// With a `key` the library is the encrypted one.
    pub fn open(dir: &Path, read_only: bool, key: Option<&Key>) -> (Self, Data) {
        let exists = [DB_FILE, VAULT_FILE, LEGACY_FILE]
            .iter()
            .any(|f| dir.join(f).exists());
        if !read_only && !exists && crate::backups::any(dir) {
            return Self::not_used(dir.join(DB_FILE), Trouble::Missing, unknown());
        }
        Self::open_new(dir, read_only, key)
    }

    /// The same, but where nothing is, a new library begins without a question.
    pub fn open_new(dir: &Path, read_only: bool, key: Option<&Key>) -> (Self, Data) {
        if let Some(key) = key {
            return Self::open_vault(dir, read_only, key);
        }
        let path = dir.join(DB_FILE);
        let legacy = dir.join(LEGACY_FILE);

        let exists = path.exists();
        if !exists && dir.join(VAULT_FILE).exists() {
            // Encrypted, and the lock that goes with it is gone: never start a new one over it.
            return Self::not_used(path, Trouble::NoLock, unknown());
        }
        if exists {
            if !read_only {
                finish_cut_off(&path);
            }
            // Looked through before anything is written, not even an empty table.
            let look = open_ro(&path).map_err(|e| Trouble::of(&e));
            match look.map(|c| (view(&c), is_older(&c))) {
                Err(t) => return Self::not_used(path, t, unknown()),
                Ok(((data, Some(t)), _)) => return Self::not_used(path, t, data),
                Ok(((data, None), _)) if read_only => {
                    return (Self::without_file(path, None), data)
                }
                Ok(((data, None), true)) => {
                    let _ = crate::backups::keep(dir, None, Why::Update, &data);
                }
                Ok(_) => {}
            }
        } else if read_only {
            let data = parse_legacy_json(&legacy).unwrap_or_default();
            return (Self::without_file(path, None), data);
        }

        let _ = crate::lock::private_folder(dir);
        crate::util::restrict_private_file(&dir.join(LEGACY_BACKUP));
        let needs_migration = !exists && legacy.exists();
        let conn = match open_rw(&path) {
            Ok(c) => c,
            Err(e) => {
                if !exists {
                    // Half a new library would look like a damaged one next time.
                    remove_db(&path);
                }
                return Self::not_used(path, Trouble::of(&e), unknown());
            }
        };

        crate::util::restrict_private_file(&path);
        crate::util::restrict_private_file(&path.with_file_name(format!("{DB_FILE}-wal")));
        crate::util::restrict_private_file(&path.with_file_name(format!("{DB_FILE}-shm")));

        if needs_migration {
            if let Some(migrated) = parse_legacy_json(&legacy) {
                if write_all_tx(&conn, &migrated).is_ok() {
                    let backup = dir.join(LEGACY_BACKUP);
                    if !backup.exists() {
                        let _ = std::fs::rename(&legacy, &backup);
                    }
                    crate::util::restrict_private_file(&backup);
                }
            }
        }

        let (data, trouble) = view(&conn);
        if let Some(t) = trouble {
            return Self::not_used(path, t, data);
        }

        let (tx, rx) = mpsc::channel::<DbOp>();
        let saving = Arc::new(Saving::default());
        let seen = saving.clone();
        let copies = Copies::new(dir, None);
        let first = data.clone();
        let worker = std::thread::spawn(move || {
            copies.daily(&first);
            drop(first);
            work(conn, rx, &seen, copies);
        });

        (
            Self {
                path,
                read_only: false,
                tx: Some(tx),
                worker: Some(worker),
                closed: None,
                locked: false,
                saving,
            },
            data,
        )
    }

    fn not_used(path: PathBuf, why: Trouble, data: Data) -> (Self, Data) {
        (Self::without_file(path, Some(why)), data)
    }

    /// Nothing is written: only for looking, or because the library can't be used.
    fn without_file(path: PathBuf, closed: Option<Trouble>) -> Self {
        Self {
            path,
            read_only: true,
            tx: None,
            worker: None,
            closed,
            locked: false,
            saving: Default::default(),
        }
    }

    /// The encrypted library. It is only ever readable in memory; the file is written again,
    /// encrypted and as a whole, a moment after something changed.
    fn open_vault(dir: &Path, read_only: bool, key: &Key) -> (Self, Data) {
        let path = dir.join(VAULT_FILE);
        if !read_only {
            let _ = crate::lock::private_folder(dir);
        }
        let plain = dir.join(DB_FILE);
        // Not encrypted yet, because there was no room for that so far.
        let still_readable = !path.exists() && plain.exists();
        let conn = if path.exists() {
            match std::fs::read(&path) {
                Err(e) => return Self::not_used(path, Trouble::Blocked(e.to_string()), unknown()),
                // The key is the right one, or nobody would have come this far.
                Ok(sealed) => vault::unseal(key, FOR_LIBRARY, &sealed)
                    .ok_or_else(|| "damaged".to_string())
                    .and_then(|img| from_image(&img)),
            }
        } else if still_readable {
            image_of_file(&plain).and_then(|img| from_image(&img))
        } else {
            Connection::open_in_memory().map_err(|e| e.to_string())
        };
        let Ok(mut conn) = conn else {
            return Self::not_used(path, Trouble::Damaged, unknown());
        };
        let (mut data, mut trouble) = view(&conn);
        let older = is_older(&conn);
        if trouble.is_none() && !read_only {
            if older {
                let _ = crate::backups::keep(dir, Some(key), Why::Update, &data);
            }
            match init_schema(&conn) {
                Ok(()) => (data, trouble) = view(&conn),
                Err(e) => trouble = Some(Trouble::of(&e)),
            }
        }
        if trouble.is_some() || read_only {
            return (Self::without_file(path, trouble), data);
        }
        let (tx, rx) = mpsc::channel::<DbOp>();
        let (to, key) = (path.clone(), key.clone());
        let folder = dir.to_path_buf();
        let mut copies = Copies::new(dir, Some(&key));
        let first = data.clone();
        let saving = Arc::new(Saving::default());
        let seen = saving.clone();
        let worker = std::thread::spawn(move || {
            let unwritten = still_readable || older;
            let mut still_readable = still_readable;
            let mut asked = 0;
            let mut write = |conn: &mut Connection, asked: u64| -> Result<(), String> {
                write_vault(conn, &to, &key).inspect_err(|e| seen.set(Some(e.clone())))?;
                seen.set(None);
                seen.done.store(asked, Ordering::Release);
                if std::mem::take(&mut still_readable) && read_vault(&to, &key).is_ok() {
                    let _ = drop_readable(&folder);
                }
                Ok(())
            };
            copies.daily(&first);
            drop(first);
            // When the changes so far have to be in the file.
            let mut due = unwritten.then(Instant::now);
            loop {
                let op = match due.into_iter().chain(copies.tidy_at()).min() {
                    None => rx.recv().ok(),
                    Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now()))
                    {
                        Ok(op) => Some(op),
                        Err(mpsc::RecvTimeoutError::Disconnected) => None,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            copies.tidy();
                            if due.is_none_or(|at| at > Instant::now()) {
                                continue;
                            }
                            due = write(&mut conn, asked)
                                .err()
                                .map(|_| Instant::now() + AGAIN);
                            continue;
                        }
                    },
                };
                match op {
                    None | Some(DbOp::Shutdown) => break,
                    Some(DbOp::Flush(done)) => {
                        if due.is_some() && write(&mut conn, asked).is_ok() {
                            due = None;
                        }
                        let _ = done.send(due.is_none());
                    }
                    Some(DbOp::Read(ask)) => ask(&conn),
                    Some(op) => {
                        // Where a video is comes every few seconds; the file needn't.
                        let wait = match op {
                            DbOp::UpdateHistoryPos { .. } | DbOp::AddStat(_) => 60,
                            _ => 3,
                        };
                        copies.follow(&op);
                        asked += 1;
                        if let Err(e) = apply_op(&mut conn, &op) {
                            if is_damage(&e) {
                                // What is in memory is spoilt; the file is not.
                                seen.set(Some(in_words(&e)));
                                for op in rx {
                                    if let DbOp::Shutdown = op {
                                        break;
                                    }
                                }
                                return;
                            }
                            *seen.lost.lock().unwrap() = Some(in_words(&e));
                        }
                        let at = Instant::now() + Duration::from_secs(wait);
                        due = Some(due.map_or(at, |d| d.min(at)));
                    }
                }
            }
            if due.is_some() {
                let _ = write(&mut conn, asked);
            }
            copies.tidy();
        });
        (
            Self {
                path,
                read_only: false,
                tx: Some(tx),
                worker: Some(worker),
                closed: None,
                locked: true,
                saving,
            },
            data,
        )
    }

    /// Asks the thread that owns the encrypted library, and waits for the answer.
    fn ask<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> T + Send + 'static,
    ) -> Option<T> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.send(DbOp::Read(Box::new(move |c| {
            let _ = tx.send(f(c));
        })));
        rx.recv().ok()
    }

    /// Why the library isn't used. Nothing from this run will be kept then.
    pub fn closed(&self) -> Option<&Trouble> {
        self.closed.as_ref()
    }

    pub fn send(&self, op: DbOp) {
        if self.read_only {
            return;
        }
        if let Some(tx) = &self.tx {
            if !matches!(op, DbOp::Read(_) | DbOp::Flush(_) | DbOp::Shutdown) {
                self.saving.asked.fetch_add(1, Ordering::AcqRel);
            }
            let _ = tx.send(op);
        }
    }

    /// Waits until every change so far has been tried. False if one of them isn't saved yet.
    pub fn flush(&self) -> bool {
        let Some(tx) = self.tx.as_ref().filter(|_| !self.read_only) else {
            return true;
        };
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        tx.send(DbOp::Flush(done_tx)).is_ok() && done_rx.recv().unwrap_or(false)
    }

    /// Whether there are changes that aren't on the disk yet.
    pub fn saving(&self) -> bool {
        self.saving.asked.load(Ordering::Acquire) != self.saving.done.load(Ordering::Acquire)
    }

    /// Why saving doesn't work at the moment.
    pub fn trouble(&self) -> Option<String> {
        self.saving.trouble.lock().unwrap().clone()
    }

    /// Something that couldn't be saved and never will be, told once.
    pub fn lost(&self) -> Option<String> {
        self.saving.lost.lock().unwrap().take()
    }

    /// Reads cached subscription videos for the given channel IDs (or all cached if empty).
    pub fn load_feed_cache(&self, channel_ids: &[String]) -> Vec<Video> {
        if self.locked {
            let ids = channel_ids.to_vec();
            return self
                .ask(move |c| load_feed_cache_conn(c, &ids).unwrap_or_default())
                .unwrap_or_default();
        }
        let Ok(conn) = open_ro(&self.path) else {
            return Vec::new();
        };
        load_feed_cache_conn(&conn, channel_ids).unwrap_or_default()
    }

    /// Reads conditional HTTP headers (`ETag` / `If-Modified-Since`) for cached RSS feeds.
    pub fn load_feed_meta(&self) -> HashMap<String, FeedMeta> {
        if self.locked {
            return self
                .ask(|c| load_feed_meta_conn(c).unwrap_or_default())
                .unwrap_or_default();
        }
        let Ok(conn) = open_ro(&self.path) else {
            return HashMap::new();
        };
        load_feed_meta_conn(&conn).unwrap_or_default()
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(DbOp::Shutdown);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// The whole database as one piece of memory.
fn image_of(conn: &mut Connection) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
    let mut img =
        zeroize::Zeroizing::new(conn.serialize("main").map_err(|e| e.to_string())?.to_vec());
    // "Uses a write-ahead log" can't be true of a database in memory.
    if img.len() > 20 {
        img[18] = 1;
        img[19] = 1;
    }
    Ok(img)
}

fn from_image(img: &[u8]) -> Result<Connection, String> {
    let mut conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
    conn.deserialize_read_exact("main", img, img.len(), false)
        .map_err(|e| e.to_string())?;
    Ok(conn)
}

fn read_vault(path: &Path, key: &Key) -> Result<Connection, String> {
    let sealed = std::fs::read(path).map_err(|e| e.to_string())?;
    let img = vault::unseal(key, FOR_LIBRARY, &sealed).ok_or("The library can't be decrypted.")?;
    from_image(&img)
}

fn write_vault(conn: &mut Connection, path: &Path, key: &Key) -> Result<(), String> {
    let img = image_of(conn)?;
    vault::write_whole(path, &vault::seal(key, FOR_LIBRARY, &img)).map_err(|e| vault::in_words(&e))
}

/// Whether a folder holds a library that is readable, or that this key opens.
pub fn can_be_read(dir: &Path, key: Option<&Key>) -> bool {
    dir.join(DB_FILE).exists() || key.is_some_and(|k| read_vault(&dir.join(VAULT_FILE), k).is_ok())
}

/// The readable library as one piece, with what its write-ahead log still holds. A damaged one
/// comes as it is.
fn image_of_file(plain: &Path) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
    let copied = || -> rusqlite::Result<Connection> {
        let from = Connection::open_with_flags(plain, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        from.busy_timeout(Duration::from_secs(5))?;
        let mut mem = Connection::open_in_memory()?;
        rusqlite::backup::Backup::new(&from, &mut mem)?.run_to_completion(
            1000,
            Duration::ZERO,
            None,
        )?;
        Ok(mem)
    };
    match copied() {
        Ok(mut mem) => image_of(&mut mem),
        Err(e) if is_damage(&e) => std::fs::read(plain)
            .map(zeroize::Zeroizing::new)
            .map_err(|e| e.to_string()),
        Err(e) => Err(in_words(&e)),
    }
}

/// Moves a library that can't be used into the folder with the copies, so that a new one can
/// begin in its place.
pub fn put_aside(dir: &Path) -> Result<(), String> {
    let path = dir.join(DB_FILE);
    if path.exists() {
        let to = crate::backups::set_aside(dir, &path)?;
        for end in ["-journal", "-wal", "-shm"] {
            let part = path.with_file_name(format!("{DB_FILE}{end}"));
            let mut name = to.clone().into_os_string();
            name.push(end);
            // Named like the library it belongs to, or SQLite wouldn't find it.
            if part.exists() {
                std::fs::rename(&part, name).map_err(|e| e.to_string())?;
            }
        }
    }
    let path = dir.join(VAULT_FILE);
    if path.exists() {
        crate::backups::set_aside(dir, &path)?;
    }
    Ok(())
}

/// Deletes a library's file and what belongs to it.
fn remove_db(path: &Path) {
    for end in ["-journal", "-wal", "-shm", ""] {
        let _ = std::fs::remove_file(path.with_file_name(format!("{DB_FILE}{end}")));
    }
}

/// First step of setting a password: writes the encrypted library beside the readable one and
/// reads it back. Nothing is deleted, so whatever happens the library is still there.
/// The library must not be open.
pub fn seal_dir(dir: &Path, key: &Key) -> Result<(), String> {
    let plain = dir.join(DB_FILE);
    let locked = dir.join(VAULT_FILE);
    if !plain.exists() && dir.join(LEGACY_FILE).exists() && !locked.exists() {
        drop(Db::open(dir, false, None));
    }
    if plain.exists() {
        // One that is there already is left over from a password that is gone.
        vault::write_sealed(&locked, key, FOR_LIBRARY, &image_of_file(&plain)?)?;
    } else if locked.exists() {
        return Err("There is an encrypted library that this password doesn't open.".into());
    }
    // The library from before SQLite holds the same things.
    if let Ok(bytes) = std::fs::read(dir.join(LEGACY_BACKUP)) {
        vault::write_sealed(&dir.join(VAULT_BACKUP), key, FOR_BACKUP, &bytes)?;
    }
    crate::backups::seal_all(dir, key)
}

/// Last step of setting a password, once it counts: takes the readable library away.
pub fn drop_readable(dir: &Path) -> Result<(), String> {
    let plain = dir.join(DB_FILE);
    let mut files: Vec<PathBuf> = ["-journal", "-wal", "-shm", ""]
        .iter()
        .map(|end| plain.with_file_name(format!("{DB_FILE}{end}")))
        .collect();
    files.push(dir.join(LEGACY_BACKUP));
    // Half of one, if HomeTube was cut off while writing it.
    files.push(dir.join(format!("{DB_FILE}.tmp")));
    files.push(dir.join(format!("{LEGACY_BACKUP}.tmp")));
    for file in files.iter().filter(|f| f.is_file()) {
        std::fs::remove_file(file).map_err(|e| e.to_string())?;
    }
    crate::backups::drop_readable(dir)
}

/// What a library with a password looks like is: encrypted, and nothing readable beside it.
/// Puts that right after HomeTube was cut off, or couldn't finish, while a password was being
/// set or removed. Nothing readable goes before the same is known to be there encrypted. The
/// answer says what happened, if it was more than tidying up.
pub fn finish_sealing(dir: &Path, key: &Key) -> Result<Option<&'static str>, String> {
    let plain = dir.join(DB_FILE);
    let locked = dir.join(VAULT_FILE);
    let mut note = None;
    match (plain.exists(), locked.exists()) {
        (true, true) => match read_vault(&locked, key) {
            Ok(sealed) => {
                let image = image_of_file(&plain)?;
                if !same_content(&from_image(&image)?, &sealed) {
                    match view(&from_image(&image)?) {
                        (data, None) => crate::backups::keep(dir, Some(key), Why::Found, &data)?,
                        _ => crate::backups::keep_raw(dir, key, DB_FILE, &image)?,
                    };
                    note = Some("A readable library lay beside your encrypted one. HomeTube encrypted it and put it in the \"backups\" folder.");
                }
            }
            // From a password that is gone; the readable library is the one that was used since.
            Err(_) => {
                let aside = crate::backups::set_aside(dir, &locked)?;
                seal_dir(dir, key).inspect_err(|_| {
                    let _ = std::fs::rename(&aside, &locked);
                })?;
            }
        },
        (true, false) => seal_dir(dir, key)?,
        (false, false) if dir.join(LEGACY_FILE).exists() => seal_dir(dir, key)?,
        _ => {}
    }
    if let Ok(bytes) = std::fs::read(dir.join(LEGACY_BACKUP)) {
        vault::write_sealed(&dir.join(VAULT_BACKUP), key, FOR_BACKUP, &bytes)?;
    }
    crate::backups::seal_all(dir, key)?;
    drop_readable(dir)?;
    Ok(note)
}

/// Whether two libraries hold the same, however their files are laid out.
fn same_content(a: &Connection, b: &Connection) -> bool {
    use rusqlite::types::Value;
    fn tables(c: &Connection) -> rusqlite::Result<Vec<String>> {
        c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?
            .query_map([], |r| r.get(0))?
            .collect()
    }
    fn all(c: &Connection, table: &str) -> rusqlite::Result<Vec<Vec<Value>>> {
        let mut st = c.prepare(&format!("SELECT * FROM \"{table}\""))?;
        let n = st.column_count();
        let rows = st.query_map([], |r| (0..n).map(|i| r.get(i)).collect())?;
        rows.collect()
    }
    let compare = || -> rusqlite::Result<bool> {
        let names = tables(a)?;
        if names != tables(b)? {
            return Ok(false);
        }
        for t in &names {
            if all(a, t)? != all(b, t)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    compare().unwrap_or(false)
}

/// Makes the library in `dir` readable again. The library must not be open.
pub fn decrypt_dir(dir: &Path, key: &Key) -> Result<(), String> {
    let locked = dir.join(VAULT_FILE);
    if locked.exists() {
        let sealed = std::fs::read(&locked).map_err(|e| e.to_string())?;
        let img =
            vault::unseal(key, FOR_LIBRARY, &sealed).ok_or("The library can't be decrypted.")?;
        let plain = dir.join(DB_FILE);
        // A log from an older library must not be taken for this one's.
        for end in ["-journal", "-wal", "-shm"] {
            let log = plain.with_file_name(format!("{DB_FILE}{end}"));
            if log.exists() {
                std::fs::remove_file(&log).map_err(|e| e.to_string())?;
            }
        }
        vault::write_whole(&plain, &img).map_err(|e| vault::in_words(&e))?;
        let back = zeroize::Zeroizing::new(std::fs::read(&plain).map_err(|e| e.to_string())?);
        if *back != *img {
            return Err("The readable library didn't read back the same.".into());
        }
    }
    let old = dir.join(VAULT_BACKUP);
    if let Ok(sealed) = std::fs::read(&old) {
        if let Some(bytes) = vault::unseal(key, FOR_BACKUP, &sealed) {
            vault::write_whole(&dir.join(LEGACY_BACKUP), &bytes).map_err(|e| e.to_string())?;
        }
    }
    crate::backups::open_all(dir, key)
}

/// Deletes the encrypted library where the readable one is beside it: the last step of taking a
/// password away, and what is left when setting one didn't work.
pub fn forget_vault(dir: &Path) {
    for (sealed, plain) in [(VAULT_FILE, DB_FILE), (VAULT_BACKUP, LEGACY_BACKUP)] {
        if dir.join(plain).exists() {
            let _ = std::fs::remove_file(dir.join(sealed));
        }
    }
    crate::backups::drop_sealed(dir);
}

fn open_rw(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;",
    )?;
    init_schema(&conn)?;
    Ok(conn)
}

/// Lets SQLite put back what it was changing when HomeTube was cut off. It can't do that for
/// someone who only reads, so the library would seem to be in use by something else for ever.
fn finish_cut_off(path: &Path) {
    let journal = path.with_file_name(format!("{DB_FILE}-journal"));
    if journal.exists() {
        let _ = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .and_then(|c| c.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(())));
    }
}

fn open_ro(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(2))?;
    Ok(conn)
}

/// The tables every released version made.
const TABLES: [&str; 15] = [
    "settings",
    "profiles",
    "subscriptions",
    "profile_subscriptions",
    "history",
    "liked",
    "watch_later",
    "playlists",
    "playlist_items",
    "searches",
    "feed_cache",
    "feed_meta",
    "blocked_channels",
    "blocked_keywords",
    "sponsor_allowlist",
];
/// Those that are there in every library with a number.
const LATER_TABLES: [&str; 2] = ["notes", "stats"];

/// Whether a library is whole. One that is still empty is, too.
fn examine(conn: &Connection) -> Result<(), Trouble> {
    let look = || -> rusqlite::Result<bool> {
        let layout = layout_of(conn)?;
        if layout > LAYOUT {
            return Ok(true);
        }
        let tables = tables_in(conn)?;
        let empty =
            tables.is_empty() && layout == 0 && conn.path().is_none_or(|p| !is_blank(Path::new(p)));
        let said: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        let later = LATER_TABLES.iter().filter(|_| layout > 0);
        let all = TABLES.iter().chain(later).all(|t| tables.contains(*t));
        Ok(said == "ok" && (empty || all))
    };
    match look() {
        Ok(true) if layout_of(conn).is_ok_and(|l| l > LAYOUT) => Err(Trouble::Newer),
        Ok(true) => Ok(()),
        Ok(false) => Err(Trouble::Damaged),
        Err(e) => Err(Trouble::of(&e)),
    }
}

fn layout_of(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}

/// Whether an older HomeTube made this library, so that it is about to change.
fn is_older(conn: &Connection) -> bool {
    layout_of(conn).is_ok_and(|l| l < LAYOUT) && tables_in(conn).is_ok_and(|t| !t.is_empty())
}

/// SQLite never leaves a library with nothing at all in its file.
fn is_blank(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.metadata().is_ok_and(|m| m.len() == 0)
}

fn tables_in(conn: &Connection) -> rusqlite::Result<HashSet<String>> {
    conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?
        .query_map([], |r| r.get(0))?
        .collect()
}

/// What a library that can't be read counts as: nothing in it, and settings that give away
/// nothing, because nobody knows what was chosen.
fn unknown() -> Data {
    Data {
        settings: Settings::read("").0,
        ..Default::default()
    }
}

/// Everything in a library that can be read, and what is wrong with it.
fn view(conn: &Connection) -> (Data, Option<Trouble>) {
    let state = examine(conn);
    let (data, bad) = load_all(conn);
    match state {
        Ok(()) if bad > 0 => (data, Some(Trouble::Damaged)),
        Ok(()) => (data, None),
        Err(t) => (data, Some(t)),
    }
}

/// Brings a library to the layout of today, all of it or nothing.
fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    if layout_of(conn)? == LAYOUT {
        return Ok(());
    }
    use rusqlite::{Transaction, TransactionBehavior::Immediate};
    let conn = Transaction::new_unchecked(conn, Immediate)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS profiles (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            color_idx INTEGER NOT NULL DEFAULT 0,
            position INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS subscriptions (
            channel_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            avatar TEXT NOT NULL DEFAULT '',
            added_at INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS profile_subscriptions (
            profile_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            PRIMARY KEY (profile_id, channel_id)
        );
        CREATE TABLE IF NOT EXISTS history (
            video_id TEXT PRIMARY KEY,
            video_json TEXT NOT NULL,
            pos REAL NOT NULL DEFAULT 0.0,
            watched INTEGER NOT NULL DEFAULT 0,
            at INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_history_at ON history(at DESC);
        CREATE TABLE IF NOT EXISTS liked (
            video_id TEXT PRIMARY KEY,
            video_json TEXT NOT NULL,
            added_at INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS watch_later (
            video_id TEXT PRIMARY KEY,
            video_json TEXT NOT NULL,
            added_at INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS playlists (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            created_at INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS playlist_items (
            playlist_id TEXT NOT NULL,
            video_id TEXT NOT NULL,
            video_json TEXT NOT NULL,
            position INTEGER NOT NULL DEFAULT 0,
            added_at INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (playlist_id, video_id)
        );
        CREATE INDEX IF NOT EXISTS idx_playlist_items_pos ON playlist_items(playlist_id, position);
        CREATE TABLE IF NOT EXISTS searches (
            query TEXT PRIMARY KEY,
            used_at INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS feed_cache (
            channel_id TEXT NOT NULL,
            video_id TEXT NOT NULL,
            video_json TEXT NOT NULL,
            published INTEGER NOT NULL DEFAULT 0,
            fetched_at INTEGER NOT NULL DEFAULT 0,
            is_short INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (channel_id, video_id)
        );
        CREATE INDEX IF NOT EXISTS idx_feed_cache_pub ON feed_cache(published DESC);
        CREATE TABLE IF NOT EXISTS feed_meta (
            channel_id TEXT PRIMARY KEY,
            etag TEXT NOT NULL DEFAULT '',
            last_modified TEXT NOT NULL DEFAULT '',
            updated_at INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS blocked_channels (
            channel_id TEXT PRIMARY KEY,
            name TEXT NOT NULL DEFAULT '',
            added_at INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS blocked_keywords (
            keyword TEXT PRIMARY KEY
        );
        CREATE TABLE IF NOT EXISTS sponsor_allowlist (
            channel_id TEXT PRIMARY KEY,
            name TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE IF NOT EXISTS notes (
            id TEXT PRIMARY KEY,
            video_id TEXT NOT NULL,
            at REAL NOT NULL DEFAULT -1,
            text TEXT NOT NULL DEFAULT '',
            made INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS stats (
            day INTEGER NOT NULL,
            kind TEXT NOT NULL,
            key TEXT NOT NULL DEFAULT '',
            name TEXT NOT NULL DEFAULT '',
            amount REAL NOT NULL DEFAULT 0,
            PRIMARY KEY (day, kind, key)
        );",
    )?;
    let has_is_short = {
        let mut st = conn.prepare("PRAGMA table_info(feed_cache)")?;
        let cols: Vec<String> = st
            .query_map([], |r| r.get::<_, String>(1))?
            .flatten()
            .collect();
        cols.iter().any(|c| c == "is_short")
    };
    if !has_is_short {
        conn.execute_batch(
            "ALTER TABLE feed_cache ADD COLUMN is_short INTEGER NOT NULL DEFAULT 0;
             DELETE FROM feed_meta;",
        )?;
    }
    conn.pragma_update(None, "user_version", LAYOUT)?;
    conn.commit()
}

/// Reads rows one by one and counts those that can't be read. A table that isn't there yet has
/// none.
fn rows<T>(
    conn: &Connection,
    bad: &mut usize,
    sql: &str,
    one: impl Fn(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> Vec<T> {
    let mut out = Vec::new();
    let mut read = || -> rusqlite::Result<()> {
        let mut st = conn.prepare(sql)?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            match one(r) {
                Ok(t) => out.push(t),
                Err(_) => *bad += 1,
            }
        }
        Ok(())
    };
    match read() {
        Err(e) if e.to_string().starts_with("no such table") => {}
        Err(_) => *bad += 1,
        Ok(()) => {}
    }
    out
}

/// The video a row holds as text.
fn video_at(r: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<Video> {
    let text: String = r.get(column)?;
    serde_json::from_str(&text).map_err(|e| {
        let kind = rusqlite::types::Type::Text;
        rusqlite::Error::FromSqlConversionFailure(column, kind, Box::new(e))
    })
}

/// All that can be read, and how many things can't.
fn load_all(conn: &Connection) -> (Data, usize) {
    let mut data = Data::default();
    let mut bad = 0;

    // Whatever it is: a text that is damaged isn't a text that isn't there.
    let mut kept: HashMap<String, String> = rows(
        conn,
        &mut bad,
        "SELECT key, CAST(value AS BLOB) FROM settings",
        |r| {
            let text: Vec<u8> = r.get(1)?;
            Ok((r.get(0)?, String::from_utf8_lossy(&text).into_owned()))
        },
    )
    .into_iter()
    .collect();
    match kept.remove("app") {
        Some(json) => {
            let unread;
            (data.settings, unread) = Settings::read(&json);
            if !unread.is_empty() {
                data.unread.settings = unread;
                data.unread.texts.push(("app-unread", json));
            }
        }
        // Perhaps there were none. Perhaps they are what is damaged.
        None if bad > 0 || examine(conn).is_err() => data.settings = unknown().settings,
        None => {}
    }
    data.tabs = kept.remove("tabs").unwrap_or_default();
    if let Some(json) = kept.remove("alerts") {
        let v = serde_json::from_str(&json).unwrap_or_default();
        let unread;
        (data.alerts, unread) = crate::careful::read(&v);
        if !unread.is_empty() {
            data.unread.things += unread.len();
            data.unread.texts.push(("alerts-unread", json));
        }
    }

    data.subs = rows(
        conn,
        &mut bad,
        "SELECT channel_id, name, avatar FROM subscriptions ORDER BY LOWER(name) ASC",
        |r| {
            Ok(Sub {
                id: r.get(0)?,
                name: r.get(1)?,
                avatar: r.get(2)?,
            })
        },
    );

    let mut profile_map: HashMap<String, Vec<String>> = HashMap::new();
    for (pid, cid) in rows(
        conn,
        &mut bad,
        "SELECT profile_id, channel_id FROM profile_subscriptions",
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    ) {
        profile_map.entry(pid).or_default().push(cid);
    }
    data.profiles = rows(
        conn,
        &mut bad,
        "SELECT id, name, color_idx FROM profiles ORDER BY position ASC, LOWER(name) ASC",
        |r| {
            Ok(Profile {
                id: r.get(0)?,
                name: r.get(1)?,
                color_idx: r.get::<_, i64>(2)?.max(0) as usize,
                channels: Vec::new(),
            })
        },
    );
    for p in &mut data.profiles {
        p.channels = profile_map.remove(&p.id).unwrap_or_default();
    }

    data.history = rows(
        conn,
        &mut bad,
        "SELECT video_json, pos, watched, at FROM history ORDER BY at DESC LIMIT 3000",
        |r| {
            Ok(Seen {
                video: video_at(r, 0)?,
                pos: r.get(1)?,
                watched: r.get::<_, i64>(2)? != 0,
                at: r.get(3)?,
            })
        },
    );
    data.liked = rows(
        conn,
        &mut bad,
        "SELECT video_json FROM liked ORDER BY added_at DESC",
        |r| video_at(r, 0),
    );
    data.later = rows(
        conn,
        &mut bad,
        "SELECT video_json FROM watch_later ORDER BY added_at DESC",
        |r| video_at(r, 0),
    );

    data.lists = rows(
        conn,
        &mut bad,
        "SELECT id, name FROM playlists ORDER BY created_at DESC",
        |r| {
            Ok(List {
                id: r.get(0)?,
                name: r.get(1)?,
                videos: Vec::new(),
            })
        },
    );
    let place: HashMap<String, usize> = data
        .lists
        .iter()
        .enumerate()
        .map(|(i, l)| (l.id.clone(), i))
        .collect();
    for (list, video) in rows(
        conn,
        &mut bad,
        "SELECT playlist_id, video_json FROM playlist_items ORDER BY playlist_id, position ASC",
        |r| Ok((r.get::<_, String>(0)?, video_at(r, 1)?)),
    ) {
        if let Some(i) = place.get(&list) {
            data.lists[*i].videos.push(video);
        }
    }

    data.searches = rows(
        conn,
        &mut bad,
        "SELECT query FROM searches ORDER BY used_at DESC, rowid DESC LIMIT 40",
        |r| r.get(0),
    );
    let channel = |r: &rusqlite::Row<'_>| {
        Ok(BlockedChannel {
            id: r.get(0)?,
            name: r.get(1)?,
        })
    };
    data.blocked_channels = rows(
        conn,
        &mut bad,
        "SELECT channel_id, name FROM blocked_channels ORDER BY added_at DESC",
        channel,
    );
    data.blocked_keywords = rows(
        conn,
        &mut bad,
        "SELECT keyword FROM blocked_keywords ORDER BY LOWER(keyword) ASC",
        |r| r.get(0),
    );
    data.sponsor_allowlist = rows(
        conn,
        &mut bad,
        "SELECT channel_id, name FROM sponsor_allowlist ORDER BY LOWER(name) ASC",
        channel,
    );
    data.notes = rows(
        conn,
        &mut bad,
        "SELECT id, video_id, at, text, made FROM notes ORDER BY made ASC",
        |r| {
            Ok(Note {
                id: r.get(0)?,
                video: r.get(1)?,
                at: r.get(2)?,
                text: r.get(3)?,
                made: r.get(4)?,
            })
        },
    );
    data.stats = rows(
        conn,
        &mut bad,
        "SELECT day, kind, key, name, amount FROM stats ORDER BY day ASC",
        |r| {
            Ok(crate::stats::Row {
                day: r.get(0)?,
                kind: r.get(1)?,
                key: r.get(2)?,
                name: r.get(3)?,
                amount: r.get(4)?,
            })
        },
    );
    (data, bad)
}

fn load_feed_cache_conn(conn: &Connection, channel_ids: &[String]) -> rusqlite::Result<Vec<Video>> {
    let mut out = Vec::new();
    let filter: std::collections::HashSet<&str> = channel_ids.iter().map(String::as_str).collect();
    let mut st = conn.prepare(
        "SELECT channel_id, video_json, is_short FROM feed_cache ORDER BY published DESC",
    )?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)? != 0,
        ))
    })?;
    for (cid, vj, is_short) in rows.flatten() {
        // Counted after the filter, or a group of quiet channels would come out empty.
        if out.len() >= 400 {
            break;
        }
        if !filter.is_empty() && !filter.contains(cid.as_str()) {
            continue;
        }
        if let Ok(mut v) = serde_json::from_str::<Video>(&vj) {
            v.is_short = is_short;
            out.push(v);
        }
    }
    Ok(out)
}

fn load_feed_meta_conn(conn: &Connection) -> rusqlite::Result<HashMap<String, FeedMeta>> {
    let mut map = HashMap::new();
    let mut st =
        conn.prepare("SELECT channel_id, etag, last_modified, updated_at FROM feed_meta")?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            FeedMeta {
                etag: r.get(1)?,
                last_modified: r.get(2)?,
                updated_at: r.get(3)?,
            },
        ))
    })?;
    for (cid, meta) in rows.flatten() {
        map.insert(cid, meta);
    }
    Ok(map)
}

fn apply_op(conn: &mut Connection, op: &DbOp) -> rusqlite::Result<()> {
    match op {
        DbOp::SaveSettings(s) => {
            if let Ok(json) = serde_json::to_string(s) {
                conn.execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES ('app', ?1)",
                    params![json],
                )?;
            }
        }
        DbOp::Keep(name, text) => {
            conn.execute(
                "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
                params![name, text],
            )?;
        }
        DbOp::UpsertSub(s, now) => {
            conn.execute(
                "INSERT INTO subscriptions (channel_id, name, avatar, added_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(channel_id) DO UPDATE SET name = excluded.name, avatar = excluded.avatar",
                params![s.id, s.name, s.avatar, now],
            )?;
        }
        DbOp::DeleteSub(id) => {
            conn.execute(
                "DELETE FROM subscriptions WHERE channel_id = ?1",
                params![id],
            )?;
            conn.execute(
                "DELETE FROM profile_subscriptions WHERE channel_id = ?1",
                params![id],
            )?;
            conn.execute("DELETE FROM feed_cache WHERE channel_id = ?1", params![id])?;
            conn.execute("DELETE FROM feed_meta WHERE channel_id = ?1", params![id])?;
        }
        DbOp::UpsertProfile(p, pos) => {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO profiles (id, name, color_idx, position) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, color_idx = excluded.color_idx, position = excluded.position",
                params![p.id, p.name, p.color_idx as i64, pos],
            )?;
            tx.execute(
                "DELETE FROM profile_subscriptions WHERE profile_id = ?1",
                params![p.id],
            )?;
            for cid in &p.channels {
                tx.execute(
                    "INSERT OR IGNORE INTO profile_subscriptions (profile_id, channel_id) VALUES (?1, ?2)",
                    params![p.id, cid],
                )?;
            }
            tx.commit()?;
        }
        DbOp::DeleteProfile(id) => {
            conn.execute(
                "DELETE FROM profile_subscriptions WHERE profile_id = ?1",
                params![id],
            )?;
            conn.execute("DELETE FROM profiles WHERE id = ?1", params![id])?;
        }
        DbOp::SetProfileSub {
            profile_id,
            channel_id,
            member,
        } => {
            if *member {
                conn.execute(
                    "INSERT OR IGNORE INTO profile_subscriptions (profile_id, channel_id) VALUES (?1, ?2)",
                    params![profile_id, channel_id],
                )?;
            } else {
                conn.execute(
                    "DELETE FROM profile_subscriptions WHERE profile_id = ?1 AND channel_id = ?2",
                    params![profile_id, channel_id],
                )?;
            }
        }
        DbOp::UpsertHistory(h) => {
            if let Ok(vj) = serde_json::to_string(&h.video) {
                conn.execute(
                    "INSERT OR REPLACE INTO history (video_id, video_json, pos, watched, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![h.video.id, vj, h.pos, i64::from(h.watched), h.at],
                )?;
            }
        }
        DbOp::UpdateHistoryPos {
            video_id,
            pos,
            watched,
        } => {
            conn.execute(
                "UPDATE history SET pos = ?1, watched = CASE WHEN ?2 = 1 THEN 1 ELSE watched END WHERE video_id = ?3",
                params![pos, i64::from(*watched), video_id],
            )?;
        }
        DbOp::DeleteHistory(id) => {
            conn.execute("DELETE FROM history WHERE video_id = ?1", params![id])?;
        }
        DbOp::ClearHistory => {
            conn.execute_batch("DELETE FROM history; DELETE FROM searches;")?;
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;");
        }
        DbOp::UpsertLiked(v, now) => {
            if let Ok(vj) = serde_json::to_string(v) {
                conn.execute(
                    "INSERT OR REPLACE INTO liked (video_id, video_json, added_at) VALUES (?1, ?2, ?3)",
                    params![v.id, vj, now],
                )?;
            }
        }
        DbOp::DeleteLiked(id) => {
            conn.execute("DELETE FROM liked WHERE video_id = ?1", params![id])?;
        }
        DbOp::UpsertLater(v, now) => {
            if let Ok(vj) = serde_json::to_string(v) {
                conn.execute(
                    "INSERT OR REPLACE INTO watch_later (video_id, video_json, added_at) VALUES (?1, ?2, ?3)",
                    params![v.id, vj, now],
                )?;
            }
        }
        DbOp::DeleteLater(id) => {
            conn.execute("DELETE FROM watch_later WHERE video_id = ?1", params![id])?;
        }
        DbOp::UpsertPlaylist {
            id,
            name,
            created_at,
        } => {
            conn.execute(
                "INSERT INTO playlists (id, name, created_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name",
                params![id, name, created_at],
            )?;
        }
        DbOp::RenamePlaylist { id, name } => {
            conn.execute(
                "UPDATE playlists SET name = ?1 WHERE id = ?2",
                params![name, id],
            )?;
        }
        DbOp::DeletePlaylist(id) => {
            conn.execute(
                "DELETE FROM playlist_items WHERE playlist_id = ?1",
                params![id],
            )?;
            conn.execute("DELETE FROM playlists WHERE id = ?1", params![id])?;
        }
        DbOp::ReplacePlaylistItems {
            playlist_id,
            videos,
            now,
        } => {
            let tx = conn.transaction()?;
            tx.execute(
                "DELETE FROM playlist_items WHERE playlist_id = ?1",
                params![playlist_id],
            )?;
            for (pos, v) in videos.iter().enumerate() {
                if let Ok(vj) = serde_json::to_string(v) {
                    tx.execute(
                        "INSERT OR REPLACE INTO playlist_items (playlist_id, video_id, video_json, position, added_at)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![playlist_id, v.id, vj, pos as i64, now],
                    )?;
                }
            }
            tx.commit()?;
        }
        DbOp::UpsertSearch(q, now) => {
            conn.execute(
                "INSERT OR REPLACE INTO searches (query, used_at) VALUES (?1, ?2)",
                params![q, now],
            )?;
        }
        DbOp::RemoveSearch(q) => {
            conn.execute("DELETE FROM searches WHERE query = ?1", params![q])?;
        }
        DbOp::SaveFeedCache {
            channel_id,
            videos,
            fetched_at,
            meta,
        } => {
            let tx = conn.transaction()?;
            for v in videos.iter().take(60) {
                if let Ok(vj) = serde_json::to_string(v) {
                    tx.execute(
                        "INSERT OR REPLACE INTO feed_cache (channel_id, video_id, video_json, published, fetched_at, is_short)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![channel_id, v.id, vj, v.published, fetched_at, v.is_short as i64],
                    )?;
                }
            }
            // Old videos of this channel are never shown again.
            tx.execute(
                "DELETE FROM feed_cache WHERE channel_id = ?1 AND video_id NOT IN
                 (SELECT video_id FROM feed_cache WHERE channel_id = ?1 ORDER BY published DESC LIMIT 60)",
                params![channel_id],
            )?;
            if let Some(m) = meta {
                tx.execute(
                    "INSERT OR REPLACE INTO feed_meta (channel_id, etag, last_modified, updated_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![channel_id, m.etag, m.last_modified, m.updated_at],
                )?;
            }
            tx.commit()?;
        }
        DbOp::UpsertBlockedChannel(ch, now) => {
            conn.execute(
                "INSERT OR REPLACE INTO blocked_channels (channel_id, name, added_at) VALUES (?1, ?2, ?3)",
                params![ch.id, ch.name, now],
            )?;
        }
        DbOp::DeleteBlockedChannel(id) => {
            conn.execute(
                "DELETE FROM blocked_channels WHERE channel_id = ?1",
                params![id],
            )?;
        }
        DbOp::UpsertBlockedKeyword(kw) => {
            conn.execute(
                "INSERT OR IGNORE INTO blocked_keywords (keyword) VALUES (?1)",
                params![kw],
            )?;
        }
        DbOp::DeleteBlockedKeyword(kw) => {
            conn.execute(
                "DELETE FROM blocked_keywords WHERE keyword = ?1",
                params![kw],
            )?;
        }
        DbOp::UpsertSponsorAllow(ch) => {
            conn.execute(
                "INSERT OR REPLACE INTO sponsor_allowlist (channel_id, name) VALUES (?1, ?2)",
                params![ch.id, ch.name],
            )?;
        }
        DbOp::DeleteSponsorAllow(id) => {
            conn.execute(
                "DELETE FROM sponsor_allowlist WHERE channel_id = ?1",
                params![id],
            )?;
        }
        DbOp::UpsertNote(n) => put_note(conn, n)?,
        DbOp::DeleteNote(id) => {
            conn.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
        }
        DbOp::ReplaceLater(videos) => {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM watch_later", [])?;
            put_later(&tx, videos)?;
            tx.commit()?;
        }
        DbOp::AddStat(row) => add_stat(conn, row)?,
        DbOp::ClearStats => {
            conn.execute("DELETE FROM stats", [])?;
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;");
        }
        DbOp::ReplaceAll(data) => {
            write_all_tx(conn, data)?;
        }
        DbOp::Read(_) | DbOp::Flush(_) | DbOp::Shutdown => {}
    }
    Ok(())
}

fn put_note(conn: &Connection, n: &Note) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO notes (id, video_id, at, text, made) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![n.id, n.video, n.at, n.text, n.made],
    )?;
    Ok(())
}

fn add_stat(conn: &Connection, r: &crate::stats::Row) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO stats (day, kind, key, name, amount) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(day, kind, key) DO UPDATE SET amount = amount + excluded.amount, name = excluded.name",
        params![r.day, r.kind, r.key, r.name, r.amount],
    )?;
    Ok(())
}

/// Newest first, as the list is shown.
fn put_later(conn: &Connection, videos: &[Video]) -> rusqlite::Result<()> {
    let newest = crate::util::now();
    for (i, v) in videos.iter().enumerate().filter(|(_, v)| !v.id.is_empty()) {
        if let Ok(vj) = serde_json::to_string(v) {
            conn.execute(
                "INSERT OR REPLACE INTO watch_later (video_id, video_json, added_at) VALUES (?1, ?2, ?3)",
                params![v.id, vj, newest - i as i64],
            )?;
        }
    }
    Ok(())
}

fn write_all_tx(conn: &Connection, data: &Data) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "DELETE FROM settings WHERE key NOT LIKE '%-unread';
         DELETE FROM profiles;
         DELETE FROM subscriptions;
         DELETE FROM profile_subscriptions;
         DELETE FROM history;
         DELETE FROM liked;
         DELETE FROM watch_later;
         DELETE FROM playlists;
         DELETE FROM playlist_items;
         DELETE FROM searches;
         DELETE FROM blocked_channels;
         DELETE FROM blocked_keywords;
         DELETE FROM sponsor_allowlist;
         DELETE FROM notes;
         DELETE FROM stats;",
    )?;

    if let Ok(json) = serde_json::to_string(&data.settings) {
        tx.execute(
            "INSERT INTO settings (key, value) VALUES ('app', ?1)",
            params![json],
        )?;
    }
    if let Ok(json) = serde_json::to_string(&data.alerts) {
        tx.execute(
            "INSERT INTO settings (key, value) VALUES ('alerts', ?1)",
            params![json],
        )?;
    }

    let base_ts = crate::util::now();
    for (i, s) in data.subs.iter().enumerate() {
        if !s.id.is_empty() {
            tx.execute(
                "INSERT OR REPLACE INTO subscriptions (channel_id, name, avatar, added_at) VALUES (?1, ?2, ?3, ?4)",
                params![s.id, s.name, s.avatar, base_ts - i as i64],
            )?;
        }
    }
    for (pos, p) in data.profiles.iter().enumerate() {
        if !p.id.is_empty() {
            tx.execute(
                "INSERT OR REPLACE INTO profiles (id, name, color_idx, position) VALUES (?1, ?2, ?3, ?4)",
                params![p.id, p.name, p.color_idx as i64, pos as i64],
            )?;
            for cid in &p.channels {
                tx.execute(
                    "INSERT OR IGNORE INTO profile_subscriptions (profile_id, channel_id) VALUES (?1, ?2)",
                    params![p.id, cid],
                )?;
            }
        }
    }
    for h in &data.history {
        if !h.video.id.is_empty() {
            if let Ok(vj) = serde_json::to_string(&h.video) {
                tx.execute(
                    "INSERT OR REPLACE INTO history (video_id, video_json, pos, watched, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![h.video.id, vj, h.pos, i64::from(h.watched), h.at],
                )?;
            }
        }
    }
    let liked_len = data.liked.len() as i64;
    for (i, v) in data.liked.iter().enumerate() {
        if !v.id.is_empty() {
            if let Ok(vj) = serde_json::to_string(v) {
                tx.execute(
                    "INSERT OR REPLACE INTO liked (video_id, video_json, added_at) VALUES (?1, ?2, ?3)",
                    params![v.id, vj, base_ts + liked_len - i as i64],
                )?;
            }
        }
    }
    put_later(&tx, &data.later)?;
    for n in &data.notes {
        put_note(&tx, n)?;
    }
    for row in &data.stats {
        add_stat(&tx, row)?;
    }
    let list_len = data.lists.len() as i64;
    for (i, l) in data.lists.iter().enumerate() {
        if !l.id.is_empty() {
            tx.execute(
                "INSERT OR REPLACE INTO playlists (id, name, created_at) VALUES (?1, ?2, ?3)",
                params![l.id, l.name, base_ts + list_len - i as i64],
            )?;
            for (pos, v) in l.videos.iter().enumerate() {
                if !v.id.is_empty() {
                    if let Ok(vj) = serde_json::to_string(v) {
                        tx.execute(
                            "INSERT OR REPLACE INTO playlist_items (playlist_id, video_id, video_json, position, added_at)
                             VALUES (?1, ?2, ?3, ?4, ?5)",
                            params![l.id, v.id, vj, pos as i64, base_ts],
                        )?;
                    }
                }
            }
        }
    }
    let search_len = data.searches.len() as i64;
    for (i, q) in data.searches.iter().enumerate() {
        if !q.is_empty() {
            tx.execute(
                "INSERT OR REPLACE INTO searches (query, used_at) VALUES (?1, ?2)",
                params![q, base_ts + search_len - i as i64],
            )?;
        }
    }
    for (i, ch) in data.blocked_channels.iter().enumerate() {
        if !ch.id.is_empty() {
            tx.execute(
                "INSERT OR REPLACE INTO blocked_channels (channel_id, name, added_at) VALUES (?1, ?2, ?3)",
                params![ch.id, ch.name, base_ts - i as i64],
            )?;
        }
    }
    for kw in &data.blocked_keywords {
        if !kw.is_empty() {
            tx.execute(
                "INSERT OR IGNORE INTO blocked_keywords (keyword) VALUES (?1)",
                params![kw],
            )?;
        }
    }
    for ch in &data.sponsor_allowlist {
        if !ch.id.is_empty() {
            tx.execute(
                "INSERT OR REPLACE INTO sponsor_allowlist (channel_id, name) VALUES (?1, ?2)",
                params![ch.id, ch.name],
            )?;
        }
    }
    tx.commit()
}

/// Resiliently parses a legacy `library.json`, recovering valid sections even if a field is
/// missing, null, or malformed.
pub fn parse_legacy_json(path: &Path) -> Option<Data> {
    let bytes = std::fs::read(path).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v.is_object().then(|| read_json(v))
}

/// Reads a library from a backup, or from before SQLite. What can't be read is only counted.
pub fn read_json(mut v: serde_json::Value) -> Data {
    let settings = v.as_object_mut().and_then(|o| o.remove("settings"));
    let (mut d, bad) = crate::careful::read::<Data>(&v);
    if let Some(s) = settings {
        (d.settings, d.unread.settings) = Settings::read(&s.to_string());
    }
    d.unread.things = bad.len();
    d.subs.retain(|s| !s.id.is_empty());
    d.history.retain(|h| !h.video.id.is_empty());
    d.liked.retain(|v| !v.id.is_empty());
    d.later.retain(|v| !v.id.is_empty());
    d.lists.retain(|l| !l.id.is_empty());
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hometube-db-{tag}-{}-{}",
            crate::util::now_ms(),
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn migrates_legacy_json_losslessly_and_backs_up() {
        let dir = tmp_dir("mig");
        let legacy = serde_json::json!({
            "settings": { "dark": false, "quality": 1440, "name": "Alex", "zoom": 1.25 },
            "subs": [{ "id": "UC123", "name": "Tech Channel", "avatar": "http://a/1.png" }],
            "history": [{
                "video": { "id": "vid1", "title": "Hello", "length": 120 },
                "at": 1700000000,
                "pos": 45.5
            }],
            "liked": [{ "id": "vid2", "title": "Liked One", "length": 60 }],
            "later": [{ "id": "vid3", "title": "Watch Later", "length": 90 }],
            "lists": [{
                "id": "L1",
                "name": "Favorites",
                "videos": [
                    { "id": "p1", "title": "First" },
                    { "id": "p2", "title": "Second" }
                ]
            }],
            "searches": ["rust", "invidious"]
        });
        std::fs::write(dir.join(LEGACY_FILE), legacy.to_string()).unwrap();

        // Read-only mode must NOT migrate or rename library.json.
        let (_, ro_data) = Db::open(&dir, true, None);
        assert!(dir.join(LEGACY_FILE).exists());
        assert!(!dir.join(DB_FILE).exists());
        assert_eq!(ro_data.settings.name, "Alex");
        assert_eq!(ro_data.history[0].pos, 45.5);

        // Normal open migrates into SQLite and renames library.json -> library.json.bak.
        let (db, data) = Db::open(&dir, false, None);
        assert!(dir.join(DB_FILE).exists());
        assert!(dir.join(LEGACY_BACKUP).exists());
        assert!(!dir.join(LEGACY_FILE).exists());
        assert!(!data.settings.dark);
        assert_eq!(data.settings.quality, 1440);
        assert_eq!(data.settings.zoom, 1.25);
        assert_eq!(data.subs.len(), 1);
        assert_eq!(data.history[0].pos, 45.5);
        assert_eq!(data.lists[0].videos[0].id, "p1");
        assert_eq!(data.lists[0].videos[1].id, "p2");
        assert_eq!(data.searches, vec!["rust", "invidious"]);
        drop(db);

        // Re-opening reads straight from SQLite identically.
        let (_, again) = Db::open(&dir, false, None);
        assert_eq!(again.settings.name, "Alex");
        assert_eq!(again.history[0].pos, 45.5);
        assert_eq!(again.lists[0].videos.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrates_partially_corrupt_legacy_json() {
        let dir = tmp_dir("corrupt");
        let partial = serde_json::json!({
            "settings": "not-an-object",
            "subs": [
                { "id": "UCgood", "name": "Good" },
                { "broken": 123 }
            ],
            "history": [
                { "video": { "id": "v1", "title": "Kept" }, "at": 100, "pos": 12.0 },
                "bad-entry"
            ],
            "lists": [{ "id": "L1", "name": "List", "videos": [{ "id": "v2", "title": "Two" }] }]
        });
        std::fs::write(dir.join(LEGACY_FILE), partial.to_string()).unwrap();

        let (db, data) = Db::open(&dir, false, None);
        assert_eq!(data.subs.len(), 1);
        assert_eq!(data.subs[0].id, "UCgood");
        assert_eq!(data.history.len(), 1);
        assert_eq!(data.history[0].pos, 12.0);
        assert_eq!(data.lists.len(), 1);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_quiet_channel_is_found_behind_busy_ones() {
        let dir = tmp_dir("quiet");
        let (db, _) = Db::open(&dir, false, None);
        let video = |id: String, published| Video {
            id,
            published,
            ..Default::default()
        };
        for c in 0..20 {
            db.send(DbOp::SaveFeedCache {
                channel_id: format!("busy{c}"),
                videos: (0..25)
                    .map(|n| video(format!("b{c}-{n}"), 1000 + n))
                    .collect(),
                fetched_at: 1,
                meta: None,
            });
        }
        // Four visits of 25 new videos each; only the newest are kept.
        for round in 0..4 {
            db.send(DbOp::SaveFeedCache {
                channel_id: "quiet".into(),
                videos: (0..25)
                    .map(|n| video(format!("q{round}-{n}"), round * 25 + n))
                    .collect(),
                fetched_at: 1,
                meta: None,
            });
        }
        db.flush();
        let found = db.load_feed_cache(&["quiet".into()]);
        assert_eq!(found.len(), 60);
        assert_eq!(found[0].id, "q3-24");
        assert_eq!(db.load_feed_cache(&[]).len(), 400);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn says_so_when_the_library_cannot_be_opened() {
        let dir = tmp_dir("blocked");
        // A folder where the file should be.
        std::fs::create_dir_all(dir.join(DB_FILE)).unwrap();
        let (db, data) = Db::open(&dir, false, None);
        assert!(db.closed().is_some());
        assert!(data.history.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn updates_pos_and_feed_cache_and_playlists_incrementally() {
        let dir = tmp_dir("ops");
        let (db, _) = Db::open(&dir, false, None);
        let v1 = Video {
            id: "v1".into(),
            title: "One".into(),
            length: 100,
            published: 500,
            is_short: false,
            ..Default::default()
        };
        let v2 = Video {
            id: "v2".into(),
            title: "Two".into(),
            length: 200,
            published: 900,
            is_short: false,
            ..Default::default()
        };
        db.send(DbOp::UpsertHistory(Seen {
            video: v1.clone(),
            at: 10,
            pos: 5.0,
            watched: false,
        }));
        db.send(DbOp::UpdateHistoryPos {
            video_id: "v1".into(),
            pos: 96.0,
            watched: true,
        });
        db.send(DbOp::SaveFeedCache {
            channel_id: "UC1".into(),
            videos: vec![v1.clone(), v2.clone()],
            fetched_at: 1000,
            meta: Some(FeedMeta {
                etag: "\"abc\"".into(),
                last_modified: "Mon, 01 Jan 2026 00:00:00 GMT".into(),
                updated_at: 1000,
            }),
        });
        db.send(DbOp::UpsertPlaylist {
            id: "P1".into(),
            name: "Mix".into(),
            created_at: 100,
        });
        db.send(DbOp::ReplacePlaylistItems {
            playlist_id: "P1".into(),
            videos: vec![v2.clone(), v1.clone()],
            now: 100,
        });
        db.flush();

        let cached = db.load_feed_cache(&["UC1".into()]);
        assert_eq!(cached.len(), 2);
        assert_eq!(cached[0].id, "v2"); // sorted newest first
        let meta = db.load_feed_meta();
        assert_eq!(meta["UC1"].etag, "\"abc\"");
        drop(db);

        let (_, loaded) = Db::open(&dir, false, None);
        assert_eq!(loaded.history[0].pos, 96.0);
        assert!(loaded.history[0].watched);
        assert_eq!(loaded.lists[0].videos[0].id, "v2");
        assert_eq!(loaded.lists[0].videos[1].id, "v1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_library_can_be_locked_and_unlocked_again() {
        let dir = tmp_dir("vault");
        let secret = "Knitting for astronauts";
        let video = |id: &str| Video {
            id: id.into(),
            title: secret.into(),
            ..Default::default()
        };
        let (db, _) = Db::open(&dir, false, None);
        db.send(DbOp::UpsertLater(video("v1"), 5));
        db.send(DbOp::SaveFeedCache {
            channel_id: "c".into(),
            videos: vec![video("f1")],
            fetched_at: 1,
            meta: None,
        });
        drop(db);
        std::fs::write(dir.join(LEGACY_BACKUP), secret).unwrap();

        let key: Key = std::sync::Arc::new(zeroize::Zeroizing::new([3; 32]));
        seal_dir(&dir, &key).unwrap();
        assert!(dir.join(DB_FILE).exists(), "nothing is deleted yet");
        // Again, as after a crash: nothing changes.
        assert_eq!(finish_sealing(&dir, &key), Ok(None));
        assert_eq!(finish_sealing(&dir, &key), Ok(None));
        let readable = |dir: &Path| {
            std::fs::read_dir(dir).unwrap().flatten().any(|e| {
                let bytes = std::fs::read(e.path()).unwrap_or_default();
                bytes.windows(secret.len()).any(|w| w == secret.as_bytes())
            })
        };
        assert!(!readable(&dir), "nothing readable is left on the disk");
        assert!(!dir.join(DB_FILE).exists());

        let (db, data) = Db::open(&dir, false, Some(&key));
        assert_eq!(data.later.len(), 1);
        assert_eq!(db.load_feed_cache(&[]).len(), 1);
        db.send(DbOp::UpsertLater(video("v2"), 9));
        db.send(DbOp::UpsertNote(Note {
            id: "n".into(),
            video: "v2".into(),
            at: 12.5,
            text: secret.into(),
            made: 1,
        }));
        db.flush();
        assert!(!readable(&dir));
        drop(db);

        // The wrong key opens nothing and writes nothing.
        let before = std::fs::read(dir.join(VAULT_FILE)).unwrap();
        let wrong: Key = std::sync::Arc::new(zeroize::Zeroizing::new([4; 32]));
        let (db, data) = Db::open(&dir, false, Some(&wrong));
        assert!(db.closed().is_some() && data.later.is_empty());
        db.send(DbOp::ClearHistory);
        drop(db);
        // Neither does opening it as if there were no lock.
        let (db, _) = Db::open(&dir, false, None);
        assert!(db.closed().is_some());
        drop(db);
        assert_eq!(std::fs::read(dir.join(VAULT_FILE)).unwrap(), before);

        decrypt_dir(&dir, &key).unwrap();
        forget_vault(&dir);
        let (db, data) = Db::open(&dir, false, None);
        assert_eq!(
            data.later.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
            ["v2", "v1"]
        );
        assert_eq!((data.notes.len(), data.notes[0].at), (1, 12.5));
        assert_eq!(
            std::fs::read_to_string(dir.join(LEGACY_BACKUP)).unwrap(),
            secret
        );
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stats_add_up_and_can_be_deleted() {
        let dir = tmp_dir("stats");
        let row = |amount| crate::stats::Row {
            day: 3,
            kind: "video".into(),
            key: "c".into(),
            name: "C".into(),
            amount,
        };
        let (db, _) = Db::open(&dir, false, None);
        db.send(DbOp::AddStat(row(10.0)));
        db.send(DbOp::AddStat(row(5.5)));
        db.flush();
        let (_, data) = Db::open(&dir, true, None);
        assert_eq!(data.stats.len(), 1);
        assert_eq!(data.stats[0].amount, 15.5);
        db.send(DbOp::ClearStats);
        db.flush();
        assert!(Db::open(&dir, true, None).1.stats.is_empty());
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn search(db: &Db, q: &str) {
        db.send(DbOp::UpsertSearch(q.into(), 1));
    }

    /// As if the disk was full from now on, or had room again.
    fn full(db: &Db, yes: bool) {
        db.send(DbOp::Read(Box::new(move |c| {
            let most = if yes { 1 } else { 1_000_000 };
            // Never less than what is there already.
            c.query_row(&format!("PRAGMA max_page_count = {most}"), [], |_| Ok(()))
                .unwrap();
        })));
    }

    #[test]
    fn what_a_full_disk_refused_is_saved_later() {
        let dir = tmp_dir("full");
        let (db, _) = Db::open(&dir, false, None);
        search(&db, "before");
        assert!(db.flush() && !db.saving() && db.trouble().is_none());
        full(&db, true);
        let long = "x".repeat(20_000);
        db.send(DbOp::Keep("tabs", long.clone()));
        search(&db, "after");
        assert!(!db.flush(), "it is known that this isn't saved");
        assert_eq!(db.trouble().as_deref(), Some("the disk is full"));
        assert!(db.saving());
        full(&db, false);
        assert!(db.flush());
        assert!(db.trouble().is_none() && !db.saving());
        drop(db);
        let (_, data) = Db::open(&dir, true, None);
        assert_eq!(data.tabs, long);
        assert_eq!(data.searches.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_encrypted_library_that_cannot_be_written_is_no_secret() {
        let dir = tmp_dir("fullvault");
        let key: Key = std::sync::Arc::new(zeroize::Zeroizing::new([7; 32]));
        let (db, _) = Db::open(&dir, false, Some(&key));
        let block = dir.join("library.vault.tmp");
        std::fs::create_dir_all(&block).unwrap();
        search(&db, "one");
        assert!(!db.flush());
        assert!(db.trouble().is_some() && db.saving());
        std::fs::remove_dir(&block).unwrap();
        assert!(db.flush() && db.trouble().is_none() && !db.saving());
        drop(db);
        assert_eq!(Db::open(&dir, true, Some(&key)).1.searches, ["one"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_wait_stays_small() {
        let mut w = Waiting::default();
        let pos = |pos: f64, watched| DbOp::UpdateHistoryPos {
            video_id: "a".into(),
            pos,
            watched,
        };
        for i in 0..100 {
            w.push(pos(f64::from(i), i > 50));
            w.push(DbOp::SaveFeedCache {
                channel_id: "c".into(),
                videos: Vec::new(),
                fetched_at: 0,
                meta: None,
            });
        }
        assert_eq!(w.0.len(), 1);
        w.push(pos(3.0, false));
        assert_eq!(w.0.len(), 2, "that it was watched isn't forgotten");
        w.push(DbOp::ClearHistory);
        w.push(pos(4.0, false));
        assert_eq!(w.0.len(), 4, "and the order stays");
    }

    /// A library with enough in it to fill many pages, closed.
    fn filled(dir: &Path) -> Data {
        let mut data = Data::default();
        data.settings.proxy = "socks5h://127.0.0.1:9050".into();
        data.settings.strict_server_only = true;
        let video = |i: usize| Video {
            id: format!("video{i:06}"),
            title: format!("A video with a longer name, number {i}"),
            ..Default::default()
        };
        for i in 0..150 {
            data.subs.push(Sub {
                id: format!("UC{i:022}"),
                name: format!("Channel {i:03}"),
                avatar: String::new(),
            });
            data.later.push(video(i));
            data.liked.push(video(i));
            data.history.push(Seen {
                video: video(i),
                at: i as i64,
                ..Default::default()
            });
        }
        let (db, _) = Db::open(dir, false, None);
        db.send(DbOp::ReplaceAll(Box::new(data.clone())));
        assert!(db.flush());
        db.send(DbOp::Read(Box::new(|c| {
            c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                .unwrap();
        })));
        drop(db);
        data
    }

    /// Whatever part of the file is damaged, either everything is there all the same or the
    /// library is known to be damaged, and then nobody writes to it.
    #[test]
    fn a_damaged_library_is_noticed_and_left_alone() {
        let dir = tmp_dir("damaged");
        let whole = filled(&dir);
        let path = dir.join(DB_FILE);
        let good = std::fs::read(&path).unwrap();
        let page = 4096;
        assert!(good.len() > 20 * page);
        let mut kinds: Vec<Vec<u8>> = (0..good.len() / page)
            .map(|i| {
                let mut b = good.clone();
                b[i * page..(i + 1) * page].fill(if i % 2 == 0 { 0 } else { 0xA5 });
                b
            })
            .collect();
        kinds.push(good[..good.len() / 2].to_vec());
        kinds.push(Vec::new());
        kinds.push(b"not a library at all".to_vec());
        for (i, bytes) in kinds.iter().enumerate() {
            std::fs::write(&path, bytes).unwrap();
            let (db, data) = Db::open(&dir, false, None);
            db.send(DbOp::UpsertSearch("new".into(), 1));
            let closed = db.closed().cloned();
            db.flush();
            drop(db);
            if closed.is_none() {
                assert_eq!(data.subs, whole.subs, "damage {i} hid something");
                assert_eq!(data.liked, whole.liked, "damage {i} hid something");
                assert_eq!(data.later, whole.later, "damage {i} hid something");
                assert_eq!(data.history.len(), 150, "damage {i} hid something");
                assert_eq!(data.settings, whole.settings, "damage {i} hid something");
            } else {
                assert_eq!(closed, Some(Trouble::Damaged), "damage {i}");
                assert!(
                    std::fs::read(&path).unwrap() == *bytes,
                    "{i} was written to"
                );
                assert!(
                    data.settings.strict_server_only && !data.settings.proxy.is_empty(),
                    "damage {i} made it less private"
                );
            }
            remove_db(&path);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Libraries as the released versions wrote them with their own code. 0.1.1 and 0.1.2 had
    /// the same as 0.1.0.
    const RELEASED: [(&str, &str); 2] = [
        ("0.1.0", include_str!("old/library-0.1.0.sql")),
        ("0.2.0", include_str!("old/library-0.2.0.sql")),
    ];

    #[test]
    fn a_library_of_every_released_version_comes_along() {
        for (version, sql) in RELEASED {
            for password in [false, true] {
                let dir = tmp_dir("released");
                let path = dir.join(DB_FILE);
                Connection::open(&path).unwrap().execute_batch(sql).unwrap();
                let key: Option<Key> =
                    password.then(|| std::sync::Arc::new(zeroize::Zeroizing::new([7; 32])));
                if let Some(k) = &key {
                    seal_dir(&dir, k).unwrap();
                    drop_readable(&dir).unwrap();
                }
                for start in 1..=2 {
                    let (db, d) = Db::open(&dir, false, key.as_ref());
                    assert_eq!(db.closed(), None, "{version}, start {start}");
                    assert_eq!(d.settings.proxy, "socks5h://127.0.0.1:9050");
                    // As loud as 0.5 was then.
                    assert_eq!((d.settings.quality, d.settings.volume), (720, 0.125));
                    assert_eq!(d.settings.theme, "nord");
                    assert_eq!(d.settings.strict_server_only, version == "0.2.0");
                    assert_eq!(d.settings.through_server, version == "0.2.0");
                    assert!(d.unread.settings.is_empty());
                    let names: Vec<_> = d.subs.iter().map(|s| s.name.as_str()).collect();
                    assert_eq!(names, ["O'Hara", "Pine & Paper"]);
                    assert_eq!(d.profiles[0].channels, ["UC2222222222222222222222"]);
                    assert_eq!((d.history.len(), d.history[0].pos), (2, 45.5));
                    assert!(d.history[1].watched);
                    assert_eq!(d.liked[0].title, "Liked \"one\"");
                    let later: Vec<_> = d.later.iter().map(|v| v.title.as_str()).collect();
                    assert_eq!(later, ["Later one", "Later two"]);
                    assert_eq!(d.lists[0].videos.len(), 2);
                    assert_eq!(d.searches, ["old bridges", "lakes"]);
                    assert_eq!(d.blocked_channels[0].name, "Loud");
                    assert_eq!(d.blocked_keywords, ["prank"]);
                    assert_eq!(d.sponsor_allowlist.len(), 1);
                    let n = usize::from(version == "0.2.0");
                    // What this start adds is there at the next one.
                    let more = if version == "0.2.0" { 0 } else { start - 1 };
                    assert_eq!((d.notes.len(), d.stats.len()), (n + more, n));
                    if version != "0.2.0" {
                        db.send(DbOp::UpsertNote(Note {
                            id: format!("new{start}"),
                            ..Default::default()
                        }));
                    }
                    assert_eq!(db.load_feed_cache(&[]).len(), 1, "{version}");
                    assert!(db.flush());
                    drop(db);
                    let names: Vec<_> = std::fs::read_dir(dir.join("backups"))
                        .unwrap()
                        .flatten()
                        .map(|e| e.file_name().into_string().unwrap())
                        .collect();
                    let before = names.iter().filter(|n| n.starts_with("before-update"));
                    assert_eq!(before.count(), 1, "one copy from before, not one per start");
                    assert!(names.iter().all(|n| n.ends_with(".vault") == password));
                }
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    #[test]
    fn a_library_from_a_newer_version_is_only_shown() {
        for password in [false, true] {
            let dir = tmp_dir("newer");
            let key: Option<Key> =
                password.then(|| std::sync::Arc::new(zeroize::Zeroizing::new([7; 32])));
            let (db, _) = Db::open(&dir, false, None);
            search(&db, "old");
            db.send(DbOp::Read(Box::new(|c| {
                c.execute_batch(
                    "CREATE TABLE of_the_future (a); PRAGMA user_version = 99;
                     PRAGMA wal_checkpoint(TRUNCATE);",
                )
                .unwrap();
            })));
            drop(db);
            let mut path = dir.join(DB_FILE);
            if let Some(k) = &key {
                seal_dir(&dir, k).unwrap();
                drop_readable(&dir).unwrap();
                path = dir.join(VAULT_FILE);
            }
            let bytes = std::fs::read(&path).unwrap();
            let (db, data) = Db::open(&dir, false, key.as_ref());
            assert_eq!(db.closed(), Some(&Trouble::Newer));
            assert_eq!(data.searches, ["old"]);
            search(&db, "new");
            db.flush();
            drop(db);
            assert!(std::fs::read(&path).unwrap() == bytes);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_change_cut_off_half_way_is_taken_back() {
        let name = format!("hometube-cut-off-{}", crate::util::now_ms());
        let base = std::env::temp_dir().join(name);
        let (dir, cut) = (base.join("whole"), base.join("cut"));
        std::fs::create_dir_all(&cut).unwrap();
        let (db, _) = Db::open(&dir, false, None);
        let sub = Sub {
            id: "UC1".into(),
            name: "Kept".into(),
            avatar: String::new(),
        };
        db.send(DbOp::ReplaceAll(Box::new(Data {
            subs: vec![sub],
            ..Default::default()
        })));
        assert!(db.flush());
        drop(db);

        // As when HomeTube is killed while the file is being changed: SQLite has written down
        // how it was before, and the next one to open it has to put that back.
        let conn = Connection::open(dir.join(DB_FILE)).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = DELETE;
             PRAGMA cache_size = 1;
             BEGIN IMMEDIATE;
             DELETE FROM subscriptions;",
        )
        .unwrap();
        // More than fits in memory, so that it goes into the file before it is finished.
        for n in 0..50 {
            conn.execute(
                "INSERT INTO searches (query, used_at) VALUES (?1, 0)",
                [format!("{n}{}", "x".repeat(4000))],
            )
            .unwrap();
        }
        for file in [DB_FILE.to_string(), format!("{DB_FILE}-journal")] {
            std::fs::copy(dir.join(&file), cut.join(&file)).unwrap();
        }
        drop(conn);

        // Its file has readable pages of the library, so it goes with the library.
        let sealed = base.join("sealed");
        std::fs::create_dir_all(&sealed).unwrap();
        let left = sealed.join(format!("{DB_FILE}-journal"));
        std::fs::copy(cut.join(format!("{DB_FILE}-journal")), &left).unwrap();
        drop_readable(&sealed).unwrap();
        assert!(!left.exists());

        let (db, data) = Db::open(&cut, false, None);
        assert!(db.closed().is_none(), "{:?}", db.closed());
        assert_eq!(data.subs.len(), 1);
        drop(db);
        let _ = std::fs::remove_dir_all(&base);
    }
}
