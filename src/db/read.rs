//! Reads a library: from the database, and from the text of a backup.

use super::*;
use crate::store::List;

/// Reads rows one by one and counts those that can't be read. A table that isn't there yet has
/// none.
pub(super) fn rows<T>(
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
pub(super) fn video_at(r: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<Video> {
    let text: String = r.get(column)?;
    serde_json::from_str(&text).map_err(|e| {
        let kind = rusqlite::types::Type::Text;
        rusqlite::Error::FromSqlConversionFailure(column, kind, Box::new(e))
    })
}

/// All that can be read, and how many things can't.
pub(super) fn load_all(conn: &Connection) -> (Data, usize) {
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
