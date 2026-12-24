//! Reads a library: from the database, and from the text of a backup.

use super::*;
use crate::store::List;
use rusqlite::Row;

/// Reads a library row by row, and counts what can't be read.
struct Reader<'a> {
    conn: &'a Connection,
    bad: usize,
}

impl Reader<'_> {
    /// A table that isn't there yet has no rows.
    fn rows<T>(&mut self, sql: &str, one: impl Fn(&Row<'_>) -> rusqlite::Result<T>) -> Vec<T> {
        let mut out = Vec::new();
        let mut read = || -> rusqlite::Result<()> {
            let mut st = self.conn.prepare(sql)?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                match one(r) {
                    Ok(t) => out.push(t),
                    Err(_) => self.bad += 1,
                }
            }
            Ok(())
        };
        match read() {
            Err(e) if e.to_string().starts_with("no such table") => {}
            Err(_) => self.bad += 1,
            Ok(()) => {}
        }
        out
    }

    /// The settings, and what else is written as a whole under a name.
    fn texts(&mut self, data: &mut Data) {
        // Whatever it is: a text that is damaged isn't a text that isn't there.
        let rows = self.rows("SELECT key, CAST(value AS BLOB) FROM settings", |r| {
            let text: Vec<u8> = r.get(1)?;
            Ok((r.get(0)?, String::from_utf8_lossy(&text).into_owned()))
        });
        let mut kept: HashMap<String, String> = rows.into_iter().collect();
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
            None if self.bad > 0 || examine(self.conn).is_err() => {
                data.settings = unknown().settings;
            }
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
    }

    /// The groups subscriptions are in, each with its channels.
    fn groups(&mut self) -> Vec<Profile> {
        let mut channels: HashMap<String, Vec<String>> = HashMap::new();
        let members = self.rows(
            "SELECT profile_id, channel_id FROM profile_subscriptions",
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        );
        for (group, channel) in members {
            channels.entry(group).or_default().push(channel);
        }
        let mut groups = self.rows(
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
        for g in &mut groups {
            g.channels = channels.remove(&g.id).unwrap_or_default();
        }
        groups
    }

    fn playlists(&mut self) -> Vec<List> {
        let mut lists = self.rows(
            "SELECT id, name FROM playlists ORDER BY created_at DESC",
            |r| {
                Ok(List {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    videos: Vec::new(),
                })
            },
        );
        let videos = self.rows(
            "SELECT playlist_id, video_json FROM playlist_items ORDER BY playlist_id, position ASC",
            |r| Ok((r.get::<_, String>(0)?, video_at(r, 1)?)),
        );
        let place: HashMap<String, usize> = (lists.iter().enumerate())
            .map(|(i, l)| (l.id.clone(), i))
            .collect();
        for (list, video) in videos {
            if let Some(l) = place.get(&list).and_then(|i| lists.get_mut(*i)) {
                l.videos.push(video);
            }
        }
        lists
    }
}

/// The video a row holds as text.
fn video_at(r: &Row<'_>, column: usize) -> rusqlite::Result<Video> {
    let text: String = r.get(column)?;
    serde_json::from_str(&text).map_err(|e| {
        let kind = rusqlite::types::Type::Text;
        rusqlite::Error::FromSqlConversionFailure(column, kind, Box::new(e))
    })
}

fn sub_at(r: &Row<'_>) -> rusqlite::Result<Sub> {
    Ok(Sub {
        id: r.get(0)?,
        name: r.get(1)?,
        avatar: r.get(2)?,
    })
}

fn channel_at(r: &Row<'_>) -> rusqlite::Result<BlockedChannel> {
    Ok(BlockedChannel {
        id: r.get(0)?,
        name: r.get(1)?,
    })
}

fn seen_at(r: &Row<'_>) -> rusqlite::Result<Seen> {
    Ok(Seen {
        video: video_at(r, 0)?,
        pos: r.get(1)?,
        watched: r.get::<_, i64>(2)? != 0,
        at: r.get(3)?,
    })
}

fn note_at(r: &Row<'_>) -> rusqlite::Result<Note> {
    Ok(Note {
        id: r.get(0)?,
        video: r.get(1)?,
        at: r.get(2)?,
        text: r.get(3)?,
        made: r.get(4)?,
    })
}

fn stat_at(r: &Row<'_>) -> rusqlite::Result<crate::stats::Row> {
    Ok(crate::stats::Row {
        day: r.get(0)?,
        kind: r.get(1)?,
        key: r.get(2)?,
        name: r.get(3)?,
        amount: r.get(4)?,
    })
}

/// All that can be read, and how many things can't.
pub(super) fn load_all(conn: &Connection) -> (Data, usize) {
    let mut data = Data::default();
    let mut from = Reader { conn, bad: 0 };
    // First of all: what can't be read in there says something about the settings.
    from.texts(&mut data);
    data.subs = from.rows(
        "SELECT channel_id, name, avatar FROM subscriptions ORDER BY LOWER(name) ASC",
        sub_at,
    );
    data.profiles = from.groups();
    let seen = from.rows(
        "SELECT video_json, pos, watched, at FROM history ORDER BY at DESC",
        seen_at,
    );
    data.history = seen.into();
    data.liked = from.rows("SELECT video_json FROM liked ORDER BY added_at DESC", |r| {
        video_at(r, 0)
    });
    data.later = from.rows(
        "SELECT video_json FROM watch_later ORDER BY added_at DESC",
        |r| video_at(r, 0),
    );
    data.lists = from.playlists();
    data.searches = from.rows(
        "SELECT query FROM searches ORDER BY used_at DESC, rowid DESC LIMIT 40",
        |r| r.get(0),
    );
    data.blocked_channels = from.rows(
        "SELECT channel_id, name FROM blocked_channels ORDER BY added_at DESC",
        channel_at,
    );
    data.blocked_keywords = from.rows(
        "SELECT keyword FROM blocked_keywords ORDER BY LOWER(keyword) ASC",
        |r| r.get(0),
    );
    data.sponsor_allowlist = from.rows(
        "SELECT channel_id, name FROM sponsor_allowlist ORDER BY LOWER(name) ASC",
        channel_at,
    );
    data.notes = from.rows(
        "SELECT id, video_id, at, text, made FROM notes ORDER BY made ASC",
        note_at,
    );
    data.stats = from.rows(
        "SELECT day, kind, key, name, amount FROM stats ORDER BY day ASC",
        stat_at,
    );
    (data, from.bad)
}

pub(super) fn load_feed_cache_conn(
    conn: &Connection,
    channel_ids: &[String],
) -> rusqlite::Result<Vec<Video>> {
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

pub(super) fn load_feed_meta_conn(
    conn: &Connection,
) -> rusqlite::Result<HashMap<String, FeedMeta>> {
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
