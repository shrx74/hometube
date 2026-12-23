//! The thread that saves: one change after the other, tried until it goes through.

use super::*;
use crate::backups::Forget;
use crate::locks::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::Receiver;

/// How often saving is tried again while it doesn't work.
pub(super) const AGAIN: Duration = Duration::from_secs(5);

/// How the saving goes, as the app sees it.
#[derive(Default)]
pub(super) struct Saving {
    /// Changes handed over so far, and how many of them are on the disk (or never will be).
    pub(super) asked: AtomicU64,
    pub(super) done: AtomicU64,
    /// Why it doesn't work at the moment.
    pub(super) trouble: Mutex<Option<String>>,
    /// Something that can't be saved, however often it is tried.
    pub(super) lost: Mutex<Option<String>>,
}

impl Saving {
    pub(super) fn set(&self, trouble: Option<String>) {
        *self.trouble.lock() = trouble;
    }
}

/// Whether the same change may well go through a little later.
pub(super) fn may_pass(e: &rusqlite::Error) -> bool {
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

pub(super) fn in_words(e: &rusqlite::Error) -> String {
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
pub(super) struct Copies {
    dir: PathBuf,
    key: Option<Key>,
    forget: Forget,
    since: Option<Instant>,
}

impl Copies {
    pub(super) fn new(dir: &Path, key: Option<&Key>) -> Self {
        Self {
            dir: dir.to_path_buf(),
            key: key.cloned(),
            forget: Forget::default(),
            since: None,
        }
    }

    pub(super) fn daily(&self, data: &Data) {
        // No room for a copy is no reason to bother anybody; saving itself tells about that.
        let _ = crate::backups::daily(&self.dir, self.key.as_ref(), data);
    }

    pub(super) fn follow(&mut self, op: &DbOp) {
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
    pub(super) fn tidy_at(&self) -> Option<Instant> {
        self.since.map(|t| t + Duration::from_secs(1))
    }

    pub(super) fn tidy(&mut self) {
        if self.since.take().is_some() {
            let forget = std::mem::take(&mut self.forget);
            crate::backups::forget(&self.dir, self.key.as_ref(), &forget);
        }
    }
}

/// Changes that couldn't be saved yet, in their order.
#[derive(Default)]
pub(super) struct Waiting(pub(super) VecDeque<DbOp>);

impl Waiting {
    /// What comes every few seconds takes the place of the one before, so a long wait stays small.
    pub(super) fn push(&mut self, op: DbOp) {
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
pub(super) fn work(mut conn: Connection, rx: Receiver<DbOp>, saving: &Saving, mut copies: Copies) {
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
                Err(e) => *saving.lost.lock() = Some(in_words(&e)),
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
