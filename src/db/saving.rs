//! The thread that saves: one change after the other, tried until it goes through.

use super::*;
use crate::backups::Forget;
use crate::locks::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::Receiver;

/// How often saving is tried again while it doesn't work.
const AGAIN: Duration = Duration::from_secs(5);

pub(super) const NOBODY_WAITS: &str = "whoever asked isn't waiting for the answer any more";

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
        crate::backups::daily(&self.dir, self.key.as_ref(), data).may_fail(
            "no room for a copy is no reason to bother anybody; saving itself tells about that",
        );
    }

    pub(super) fn follow(&mut self, op: &DbOp, saving: &Saving) {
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
            self.tidy(saving);
        }
    }

    /// Single videos often go one after the other, so that waits for a pause.
    pub(super) fn tidy_at(&self) -> Option<Instant> {
        self.since.map(|t| t + Duration::from_secs(1))
    }

    pub(super) fn tidy(&mut self, saving: &Saving) {
        if self.since.take().is_some() {
            let forget = std::mem::take(&mut self.forget);
            if let Err(e) = crate::backups::forget(&self.dir, self.key.as_ref(), &forget) {
                *saving.lost.lock() = Some(format!("a backup still has what you deleted ({e})"));
            }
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

/// Why there is no change or question to go on with.
enum Pause {
    /// It is time for what was waiting.
    Over,
    /// The library is being closed.
    End,
}

/// Waits for something to do, until a moment if there is one.
fn next(rx: &Receiver<DbOp>, until: Option<Instant>) -> Result<DbOp, Pause> {
    let op = match until {
        None => rx.recv().ok(),
        Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
            Err(mpsc::RecvTimeoutError::Timeout) => return Err(Pause::Over),
            op => op.ok(),
        },
    };
    match op {
        None | Some(DbOp::Shutdown) => Err(Pause::End),
        Some(op) => Ok(op),
    }
}

/// Does one change after the other. One that doesn't go through is tried until it does, and
/// those after it wait for their turn.
pub(super) fn work(mut conn: Connection, rx: Receiver<DbOp>, saving: &Saving, mut copies: Copies) {
    let mut waiting = Waiting::default();
    let mut all_done = 0;
    // Once the file turns out to be damaged nothing more goes into it.
    let mut stopped = false;
    let mut go = |conn: &mut Connection, waiting: &mut Waiting, seen: u64| -> bool {
        if stopped {
            return false;
        }
        while let Some(op) = waiting.0.front() {
            match apply_op(conn, op) {
                Err(e) if is_damage(&e) => {
                    saving.set(Some(in_words(&e)));
                    stopped = true;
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
    let mut again = Instant::now();
    loop {
        let until = match waiting.0.is_empty() {
            true => copies.tidy_at(),
            false => Some(again),
        };
        match next(&rx, until) {
            Err(Pause::Over) => {
                copies.tidy(saving);
                if !waiting.0.is_empty() {
                    go(&mut conn, &mut waiting, all_done);
                    again = Instant::now() + AGAIN;
                }
            }
            Err(Pause::End) => {
                go(&mut conn, &mut waiting, all_done);
                copies.tidy(saving);
                return;
            }
            Ok(DbOp::Flush(done)) => {
                let saved = go(&mut conn, &mut waiting, all_done);
                done.send(saved).may_fail(NOBODY_WAITS);
            }
            Ok(DbOp::Read(ask)) => ask(&conn),
            Ok(op) => {
                copies.follow(&op, saving);
                all_done += 1;
                let first = waiting.0.is_empty();
                if first {
                    // Not through `push`, which leaves out what isn't worth waiting for.
                    waiting.0.push_back(op);
                    if !go(&mut conn, &mut waiting, all_done) {
                        again = Instant::now() + AGAIN;
                        if let Some(op) = waiting.0.pop_back() {
                            waiting.push(op);
                        }
                        if waiting.0.is_empty() {
                            // It wasn't worth waiting for, so there is nothing to tell either.
                            go(&mut conn, &mut waiting, all_done);
                        }
                    }
                } else {
                    waiting.push(op);
                }
            }
        }
    }
}

/// An encrypted library: readable in memory, and written to its file as a whole.
pub(super) struct Sealed {
    pub(super) conn: Connection,
    pub(super) path: PathBuf,
    pub(super) key: Key,
    /// The file isn't there yet, or has the layout of an older HomeTube.
    pub(super) unwritten: bool,
    /// The folder the readable library is still in, because there was no room so far to encrypt it.
    pub(super) still_readable: Option<PathBuf>,
}

impl Sealed {
    /// Writes the file with the first `asked` changes in it. Whether that worked is in `saving`.
    fn write(&mut self, asked: u64, saving: &Saving) -> bool {
        if let Err(e) = write_vault(&mut self.conn, &self.path, &self.key) {
            saving.set(Some(e));
            return false;
        }
        saving.set(None);
        saving.done.store(asked, Ordering::Release);
        if let Some(dir) = self.still_readable.take() {
            if read_vault(&self.path, &self.key).is_ok() {
                drop_readable(&dir).may_fail("the next start tries it again, and says so");
            }
        }
        true
    }
}

/// Does one change after the other in memory, and writes the file a moment after them.
pub(super) fn work_sealed(
    mut library: Sealed,
    rx: Receiver<DbOp>,
    saving: &Saving,
    mut copies: Copies,
) {
    let mut asked = 0;
    // When the changes so far have to be in the file.
    let mut due = library.unwritten.then(Instant::now);
    loop {
        let until = due.into_iter().chain(copies.tidy_at()).min();
        match next(&rx, until) {
            Err(Pause::Over) => {
                copies.tidy(saving);
                if due.is_some_and(|at| at <= Instant::now()) {
                    let written = library.write(asked, saving);
                    due = (!written).then(|| Instant::now() + AGAIN);
                }
            }
            Err(Pause::End) => break,
            Ok(DbOp::Flush(done)) => {
                if due.is_some() && library.write(asked, saving) {
                    due = None;
                }
                done.send(due.is_none()).may_fail(NOBODY_WAITS);
            }
            Ok(DbOp::Read(ask)) => ask(&library.conn),
            Ok(op) => {
                copies.follow(&op, saving);
                asked += 1;
                if let Err(e) = apply_op(&mut library.conn, &op) {
                    if is_damage(&e) {
                        // What is in memory is spoilt; the file is not.
                        saving.set(Some(in_words(&e)));
                        while !matches!(next(&rx, None), Err(Pause::End)) {}
                        return;
                    }
                    *saving.lost.lock() = Some(in_words(&e));
                }
                let at = Instant::now() + patience(&op);
                due = Some(due.map_or(at, |d| d.min(at)));
            }
        }
    }
    if due.is_some() {
        library.write(asked, saving);
    }
    copies.tidy(saving);
}

/// How long a change may wait for the file. Where a video is comes every few seconds; the file
/// needn't.
fn patience(op: &DbOp) -> Duration {
    Duration::from_secs(match op {
        DbOp::UpdateHistoryPos { .. } | DbOp::AddStat(_) => 60,
        _ => 3,
    })
}
