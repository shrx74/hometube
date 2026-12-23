//! Embedded SQLite storage engine (`library.db`, WAL mode) with background writer
//! so disk I/O never blocks the UI thread, plus lossless one-time migration from `library.json`.

mod layout;
mod read;
mod saving;
mod sealed;
mod write;

use crate::api::Video;
use crate::backups::Why;
use crate::store::{BlockedChannel, Data, Note, Profile, Seen, Settings, Sub};
use crate::vault::{self, Key};
use layout::*;
pub use read::read_json;
use read::*;
use rusqlite::Connection;
use saving::*;
use sealed::*;
pub use sealed::{
    can_be_read, decrypt_dir, drop_readable, finish_sealing, forget_vault, put_aside, seal_dir,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Sender, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use write::*;

#[cfg(test)]
mod tests;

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
                            *seen.lost.lock() = Some(in_words(&e));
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
        self.saving.trouble.lock().clone()
    }

    /// Something that couldn't be saved and never will be, told once.
    pub fn lost(&self) -> Option<String> {
        self.saving.lost.lock().take()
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
