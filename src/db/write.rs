//! Writes changes into the database.

use super::*;
use rusqlite::params;

pub(super) fn apply_op(conn: &mut Connection, op: &DbOp) -> rusqlite::Result<()> {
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

pub(super) fn put_note(conn: &Connection, n: &Note) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO notes (id, video_id, at, text, made) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![n.id, n.video, n.at, n.text, n.made],
    )?;
    Ok(())
}

pub(super) fn add_stat(conn: &Connection, r: &crate::stats::Row) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO stats (day, kind, key, name, amount) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(day, kind, key) DO UPDATE SET amount = amount + excluded.amount, name = excluded.name",
        params![r.day, r.kind, r.key, r.name, r.amount],
    )?;
    Ok(())
}

/// Newest first, as the list is shown.
pub(super) fn put_later(conn: &Connection, videos: &[Video]) -> rusqlite::Result<()> {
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

pub(super) fn write_all_tx(conn: &Connection, data: &Data) -> rusqlite::Result<()> {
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
