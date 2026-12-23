//! The tables of the library, how they are brought up to date, and whether a library is whole.

use super::*;
use rusqlite::OpenFlags;
use std::collections::HashSet;

pub(super) fn open_rw(path: &Path) -> rusqlite::Result<Connection> {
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
pub(super) fn finish_cut_off(path: &Path) {
    if log_of(path, "-journal").exists() {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .and_then(|c| c.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(())))
            .may_fail("the library is opened right after this, and then says what is wrong");
    }
}

pub(super) fn open_ro(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(2))?;
    Ok(conn)
}

/// The tables every released version made.
pub(super) const TABLES: [&str; 15] = [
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
pub(super) const LATER_TABLES: [&str; 2] = ["notes", "stats"];

/// Whether a library is whole. One that is still empty is, too.
pub(super) fn examine(conn: &Connection) -> Result<(), Trouble> {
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

pub(super) fn layout_of(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}

/// Whether an older HomeTube made this library, so that it is about to change.
pub(super) fn is_older(conn: &Connection) -> bool {
    layout_of(conn).is_ok_and(|l| l < LAYOUT) && tables_in(conn).is_ok_and(|t| !t.is_empty())
}

/// SQLite never leaves a library with nothing at all in its file.
pub(super) fn is_blank(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.metadata().is_ok_and(|m| m.len() == 0)
}

pub(super) fn tables_in(conn: &Connection) -> rusqlite::Result<HashSet<String>> {
    conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?
        .query_map([], |r| r.get(0))?
        .collect()
}

/// What a library that can't be read counts as: nothing in it, and settings that give away
/// nothing, because nobody knows what was chosen.
pub(super) fn unknown() -> Data {
    Data {
        settings: Settings::read("").0,
        ..Default::default()
    }
}

/// Everything in a library that can be read, and what is wrong with it.
pub(super) fn view(conn: &Connection) -> (Data, Option<Trouble>) {
    let state = examine(conn);
    let (data, bad) = load_all(conn);
    match state {
        Ok(()) if bad > 0 => (data, Some(Trouble::Damaged)),
        Ok(()) => (data, None),
        Err(t) => (data, Some(t)),
    }
}

/// Brings a library to the layout of today, all of it or nothing.
pub(super) fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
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
