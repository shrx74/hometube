//! Embedded SQLite storage engine (`library.db`, WAL mode) with background writer
//! so disk I/O never blocks the UI thread, plus lossless one-time migration from `library.json`.

use crate::api::Video;
use crate::store::{BlockedChannel, Data, List, Profile, Seen, Settings, Sub};
use rusqlite::{params, Connection, OpenFlags};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::thread::JoinHandle;

const DB_FILE: &str = "library.db";
const LEGACY_FILE: &str = "library.json";
const LEGACY_BACKUP: &str = "library.json.bak";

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
    ReplaceAll(Box<Data>),
    Flush(SyncSender<()>),
    Shutdown,
}

pub struct Db {
    path: PathBuf,
    read_only: bool,
    tx: Option<Sender<DbOp>>,
    worker: Option<JoinHandle<()>>,
}

impl Db {
    /// Opens the database (migrating `library.json` if needed) and loads all persisted data.
    /// When `read_only` is true, nothing on disk is created, migrated, or modified.
    pub fn open(dir: &Path, read_only: bool) -> (Self, Data) {
        let path = dir.join(DB_FILE);
        let legacy = dir.join(LEGACY_FILE);

        if read_only {
            let data = if path.exists() {
                open_ro(&path)
                    .ok()
                    .and_then(|c| load_all(&c).ok())
                    .unwrap_or_default()
            } else if legacy.exists() {
                parse_legacy_json(&legacy).unwrap_or_default()
            } else {
                Data::default()
            };
            return (
                Self {
                    path,
                    read_only: true,
                    tx: None,
                    worker: None,
                },
                data,
            );
        }

        let _ = std::fs::create_dir_all(dir);
        let needs_migration = !path.exists() && legacy.exists();

        let conn = match open_rw(&path) {
            Ok(c) => c,
            Err(_) => {
                // Fall back to in-memory if the folder isn't writable.
                let mem = Connection::open_in_memory().expect("in-memory sqlite");
                let _ = init_schema(&mem);
                return (
                    Self {
                        path,
                        read_only: true,
                        tx: None,
                        worker: None,
                    },
                    Data::default(),
                );
            }
        };

        if needs_migration {
            if let Some(migrated) = parse_legacy_json(&legacy) {
                if write_all_tx(&conn, &migrated).is_ok() {
                    let backup = dir.join(LEGACY_BACKUP);
                    if !backup.exists() {
                        let _ = std::fs::rename(&legacy, &backup);
                    }
                }
            }
        }

        let data = load_all(&conn).unwrap_or_default();
        drop(conn);

        let (tx, rx) = mpsc::channel::<DbOp>();
        let worker_path = path.clone();
        let worker = std::thread::spawn(move || {
            let Ok(mut conn) = open_rw(&worker_path) else {
                for op in rx {
                    if let DbOp::Flush(done) = op {
                        let _ = done.send(());
                    }
                }
                return;
            };
            for op in rx {
                match op {
                    DbOp::Shutdown => break,
                    DbOp::Flush(done) => {
                        let _ = done.send(());
                    }
                    other => {
                        let _ = apply_op(&mut conn, other);
                    }
                }
            }
        });

        (
            Self {
                path,
                read_only: false,
                tx: Some(tx),
                worker: Some(worker),
            },
            data,
        )
    }

    pub fn send(&self, op: DbOp) {
        if self.read_only {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(op);
        }
    }

    /// Waits for all queued background writes to finish committing to SQLite.
    pub fn flush(&self) {
        if self.read_only {
            return;
        }
        if let Some(tx) = &self.tx {
            let (done_tx, done_rx) = mpsc::sync_channel(1);
            if tx.send(DbOp::Flush(done_tx)).is_ok() {
                let _ = done_rx.recv();
            }
        }
    }

    /// Reads cached subscription videos for the given channel IDs (or all cached if empty).
    pub fn load_feed_cache(&self, channel_ids: &[String]) -> Vec<Video> {
        let Ok(conn) = open_ro(&self.path) else {
            return Vec::new();
        };
        load_feed_cache_conn(&conn, channel_ids).unwrap_or_default()
    }

    /// Reads conditional HTTP headers (`ETag` / `If-Modified-Since`) for cached RSS feeds.
    pub fn load_feed_meta(&self) -> HashMap<String, FeedMeta> {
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

fn open_ro(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(2))?;
    Ok(conn)
}

fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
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
        );",
    )
}

fn load_all(conn: &Connection) -> rusqlite::Result<Data> {
    let mut data = Data::default();

    if let Ok(json) = conn.query_row(
        "SELECT value FROM settings WHERE key = 'app'",
        [],
        |r| r.get::<_, String>(0),
    ) {
        if let Ok(s) = serde_json::from_str::<Settings>(&json) {
            data.settings = s;
        }
    }

    if let Ok(mut st) = conn.prepare(
        "SELECT channel_id, name, avatar FROM subscriptions ORDER BY LOWER(name) ASC",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok(Sub {
                id: r.get(0)?,
                name: r.get(1)?,
                avatar: r.get(2)?,
            })
        }) {
            data.subs = rows.flatten().collect();
        }
    }

    let mut profile_map: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(mut st) =
        conn.prepare("SELECT profile_id, channel_id FROM profile_subscriptions")
    {
        if let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        {
            for (pid, cid) in rows.flatten() {
                profile_map.entry(pid).or_default().push(cid);
            }
        }
    }
    if let Ok(mut st) = conn.prepare(
        "SELECT id, name, color_idx FROM profiles ORDER BY position ASC, LOWER(name) ASC",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            let id: String = r.get(0)?;
            Ok(Profile {
                channels: profile_map.remove(&id).unwrap_or_default(),
                id,
                name: r.get(1)?,
                color_idx: r.get::<_, i64>(2)?.max(0) as usize,
            })
        }) {
            data.profiles = rows.flatten().collect();
        }
    }

    if let Ok(mut st) = conn.prepare(
        "SELECT video_json, pos, watched, at FROM history ORDER BY at DESC LIMIT 3000",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            let vj: String = r.get(0)?;
            let pos: f64 = r.get(1)?;
            let watched: i64 = r.get(2)?;
            let at: i64 = r.get(3)?;
            Ok((vj, pos, watched != 0, at))
        }) {
            for (vj, pos, watched, at) in rows.flatten() {
                if let Ok(video) = serde_json::from_str::<Video>(&vj) {
                    data.history.push(Seen {
                        video,
                        at,
                        pos,
                        watched,
                    });
                }
            }
        }
    }

    if let Ok(mut st) =
        conn.prepare("SELECT video_json FROM liked ORDER BY added_at DESC")
    {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
            data.liked = rows
                .flatten()
                .filter_map(|vj| serde_json::from_str::<Video>(&vj).ok())
                .collect();
        }
    }

    if let Ok(mut st) =
        conn.prepare("SELECT video_json FROM watch_later ORDER BY added_at DESC")
    {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
            data.later = rows
                .flatten()
                .filter_map(|vj| serde_json::from_str::<Video>(&vj).ok())
                .collect();
        }
    }

    if let Ok(mut st) =
        conn.prepare("SELECT id, name FROM playlists ORDER BY created_at DESC")
    {
        let lists: Vec<(String, String)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|r| r.flatten().collect())
            .unwrap_or_default();
        for (id, name) in lists {
            let mut videos = Vec::new();
            if let Ok(mut ist) = conn.prepare(
                "SELECT video_json FROM playlist_items WHERE playlist_id = ?1 ORDER BY position ASC",
            ) {
                if let Ok(rows) = ist.query_map(params![id], |r| r.get::<_, String>(0)) {
                    videos = rows
                        .flatten()
                        .filter_map(|vj| serde_json::from_str::<Video>(&vj).ok())
                        .collect();
                }
            }
            data.lists.push(List { id, name, videos });
        }
    }

    if let Ok(mut st) =
        conn.prepare("SELECT query FROM searches ORDER BY used_at DESC, rowid DESC LIMIT 40")
    {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
            data.searches = rows.flatten().collect();
        }
    }

    if let Ok(mut st) = conn.prepare(
        "SELECT channel_id, name FROM blocked_channels ORDER BY added_at DESC",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok(BlockedChannel {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        }) {
            data.blocked_channels = rows.flatten().collect();
        }
    }

    if let Ok(mut st) =
        conn.prepare("SELECT keyword FROM blocked_keywords ORDER BY LOWER(keyword) ASC")
    {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
            data.blocked_keywords = rows.flatten().collect();
        }
    }

    if let Ok(mut st) = conn.prepare(
        "SELECT channel_id, name FROM sponsor_allowlist ORDER BY LOWER(name) ASC",
    ) {
        if let Ok(rows) = st.query_map([], |r| {
            Ok(BlockedChannel {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        }) {
            data.sponsor_allowlist = rows.flatten().collect();
        }
    }

    Ok(data)
}

fn load_feed_cache_conn(conn: &Connection, channel_ids: &[String]) -> rusqlite::Result<Vec<Video>> {
    let mut out = Vec::new();
    let filter: std::collections::HashSet<&str> = channel_ids.iter().map(String::as_str).collect();
    let mut st = conn.prepare(
        "SELECT channel_id, video_json FROM feed_cache ORDER BY published DESC LIMIT 400",
    )?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for (cid, vj) in rows.flatten() {
        if !filter.is_empty() && !filter.contains(cid.as_str()) {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Video>(&vj) {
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

fn apply_op(conn: &mut Connection, op: DbOp) -> rusqlite::Result<()> {
    match op {
        DbOp::SaveSettings(s) => {
            if let Ok(json) = serde_json::to_string(&*s) {
                conn.execute(
                    "INSERT OR REPLACE INTO settings (key, value) VALUES ('app', ?1)",
                    params![json],
                )?;
            }
        }
        DbOp::UpsertSub(s, now) => {
            conn.execute(
                "INSERT INTO subscriptions (channel_id, name, avatar, added_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(channel_id) DO UPDATE SET name = excluded.name, avatar = excluded.avatar",
                params![s.id, s.name, s.avatar, now],
            )?;
        }
        DbOp::DeleteSub(id) => {
            conn.execute("DELETE FROM subscriptions WHERE channel_id = ?1", params![id])?;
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
            if member {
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
                params![pos, i64::from(watched), video_id],
            )?;
        }
        DbOp::DeleteHistory(id) => {
            conn.execute("DELETE FROM history WHERE video_id = ?1", params![id])?;
        }
        DbOp::ClearHistory => {
            conn.execute("DELETE FROM history", [])?;
        }
        DbOp::UpsertLiked(v, now) => {
            if let Ok(vj) = serde_json::to_string(&v) {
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
            if let Ok(vj) = serde_json::to_string(&v) {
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
            for v in videos.iter().take(25) {
                if let Ok(vj) = serde_json::to_string(v) {
                    tx.execute(
                        "INSERT OR REPLACE INTO feed_cache (channel_id, video_id, video_json, published, fetched_at)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![channel_id, v.id, vj, v.published, fetched_at],
                    )?;
                }
            }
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
        DbOp::ReplaceAll(data) => {
            write_all_tx(conn, &data)?;
        }
        DbOp::Flush(_) | DbOp::Shutdown => {}
    }
    Ok(())
}

fn write_all_tx(conn: &Connection, data: &Data) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "DELETE FROM settings;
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
         DELETE FROM sponsor_allowlist;",
    )?;

    if let Ok(json) = serde_json::to_string(&data.settings) {
        tx.execute(
            "INSERT INTO settings (key, value) VALUES ('app', ?1)",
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
    let later_len = data.later.len() as i64;
    for (i, v) in data.later.iter().enumerate() {
        if !v.id.is_empty() {
            if let Ok(vj) = serde_json::to_string(v) {
                tx.execute(
                    "INSERT OR REPLACE INTO watch_later (video_id, video_json, added_at) VALUES (?1, ?2, ?3)",
                    params![v.id, vj, base_ts + later_len - i as i64],
                )?;
            }
        }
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
    if let Ok(d) = serde_json::from_slice::<Data>(&bytes) {
        return Some(d);
    }
    let val: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let obj = val.as_object()?;
    let mut d = Data::default();
    if let Some(v) = obj.get("settings") {
        if let Ok(s) = serde_json::from_value::<Settings>(v.clone()) {
            d.settings = s;
        }
    }
    if let Some(arr) = obj.get("subs").and_then(|v| v.as_array()) {
        d.subs = arr
            .iter()
            .filter_map(|x| serde_json::from_value::<Sub>(x.clone()).ok())
            .filter(|s| !s.id.is_empty())
            .collect();
    }
    if let Some(arr) = obj.get("history").and_then(|v| v.as_array()) {
        d.history = arr
            .iter()
            .filter_map(|x| serde_json::from_value::<Seen>(x.clone()).ok())
            .filter(|h| !h.video.id.is_empty())
            .collect();
    }
    if let Some(arr) = obj.get("liked").and_then(|v| v.as_array()) {
        d.liked = arr
            .iter()
            .filter_map(|x| serde_json::from_value::<Video>(x.clone()).ok())
            .filter(|v| !v.id.is_empty())
            .collect();
    }
    if let Some(arr) = obj.get("later").and_then(|v| v.as_array()) {
        d.later = arr
            .iter()
            .filter_map(|x| serde_json::from_value::<Video>(x.clone()).ok())
            .filter(|v| !v.id.is_empty())
            .collect();
    }
    if let Some(arr) = obj.get("lists").and_then(|v| v.as_array()) {
        d.lists = arr
            .iter()
            .filter_map(|x| serde_json::from_value::<List>(x.clone()).ok())
            .filter(|l| !l.id.is_empty())
            .collect();
    }
    if let Some(arr) = obj.get("searches").and_then(|v| v.as_array()) {
        d.searches = arr
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect();
    }
    Some(d)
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
        let (_, ro_data) = Db::open(&dir, true);
        assert!(dir.join(LEGACY_FILE).exists());
        assert!(!dir.join(DB_FILE).exists());
        assert_eq!(ro_data.settings.name, "Alex");
        assert_eq!(ro_data.history[0].pos, 45.5);

        // Normal open migrates into SQLite and renames library.json -> library.json.bak.
        let (db, data) = Db::open(&dir, false);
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
        let (_, again) = Db::open(&dir, false);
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

        let (db, data) = Db::open(&dir, false);
        assert_eq!(data.subs.len(), 1);
        assert_eq!(data.subs[0].id, "UCgood");
        assert_eq!(data.history.len(), 1);
        assert_eq!(data.history[0].pos, 12.0);
        assert_eq!(data.lists.len(), 1);
        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn updates_pos_and_feed_cache_and_playlists_incrementally() {
        let dir = tmp_dir("ops");
        let (db, _) = Db::open(&dir, false);
        let v1 = Video {
            id: "v1".into(),
            title: "One".into(),
            length: 100,
            published: 500,
            ..Default::default()
        };
        let v2 = Video {
            id: "v2".into(),
            title: "Two".into(),
            length: 200,
            published: 900,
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

        let (_, loaded) = Db::open(&dir, false);
        assert_eq!(loaded.history[0].pos, 96.0);
        assert!(loaded.history[0].watched);
        assert_eq!(loaded.lists[0].videos[0].id, "v2");
        assert_eq!(loaded.lists[0].videos[1].id, "v1");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
