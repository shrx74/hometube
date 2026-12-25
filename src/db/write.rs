//! Writes changes into the database.

use super::*;
use rusqlite::{params, Params, Transaction};

/// Where in time something is, as a number of the database.
type At = i64;

/// Does one change, all of it or nothing where it takes several steps that belong together.
pub(super) fn apply_op(conn: &mut Connection, op: &DbOp) -> rusqlite::Result<()> {
    match op {
        DbOp::SaveSettings(s) => put_text(conn, "app", &json(s)?),
        DbOp::Keep(name, text) => put_text(conn, name, text),
        DbOp::UpsertSub(s, now) => put_sub(conn, s, *now),
        DbOp::DeleteSub(id) => delete_sub(conn, id),
        DbOp::UpsertProfile(p, pos) => put_profile(conn, p, *pos),
        DbOp::DeleteProfile(id) => delete_profile(conn, id),
        DbOp::SetProfileSub {
            profile_id,
            channel_id,
            member: true,
        } => put_member(conn, profile_id, channel_id),
        DbOp::SetProfileSub {
            profile_id,
            channel_id,
            member: false,
        } => run(
            conn,
            "DELETE FROM profile_subscriptions WHERE profile_id = ?1 AND channel_id = ?2",
            params![profile_id, channel_id],
        ),
        DbOp::UpsertHistory(h) => put_seen(conn, h),
        DbOp::UpdateHistoryPos {
            video_id,
            pos,
            watched,
        } => run(
            conn,
            "UPDATE history SET pos = ?1, watched = CASE WHEN ?2 = 1 THEN 1 ELSE watched END WHERE video_id = ?3",
            params![pos, i64::from(*watched), video_id],
        ),
        DbOp::DeleteHistory(id) => run(conn, "DELETE FROM history WHERE video_id = ?1", [id]),
        DbOp::ClearHistory => wipe(conn, "DELETE FROM history; DELETE FROM searches;"),
        DbOp::UpsertLiked(v, now) => put_liked(conn, v, *now),
        DbOp::DeleteLiked(id) => run(conn, "DELETE FROM liked WHERE video_id = ?1", [id]),
        DbOp::MoveLiked(old, v) => run(
            conn,
            "UPDATE OR REPLACE liked SET video_id = ?1, video_json = ?2 WHERE video_id = ?3",
            params![v.id, json(v)?, old],
        ),
        DbOp::UpsertLater(v, now) => put_later(conn, v, *now),
        DbOp::DeleteLater(id) => run(conn, "DELETE FROM watch_later WHERE video_id = ?1", [id]),
        DbOp::ReplaceLater(videos) => replace_later(conn, videos),
        DbOp::UpsertPlaylist {
            id,
            name,
            created_at,
        } => run(
            conn,
            "INSERT INTO playlists (id, name, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name",
            params![id, name, created_at],
        ),
        DbOp::RenamePlaylist { id, name } => run(
            conn,
            "UPDATE playlists SET name = ?1 WHERE id = ?2",
            [name, id],
        ),
        DbOp::DeletePlaylist(id) => delete_playlist(conn, id),
        DbOp::ReplacePlaylistItems {
            playlist_id,
            videos,
            now,
        } => replace_playlist(conn, playlist_id, videos, *now),
        DbOp::UpsertSearch(q, now) => put_search(conn, q, *now),
        DbOp::RemoveSearch(q) => run(conn, "DELETE FROM searches WHERE query = ?1", [q]),
        DbOp::SaveFeedCache {
            channel_id,
            videos,
            fetched_at,
            meta,
        } => put_feed(conn, channel_id, videos, *fetched_at, meta.as_ref()),
        DbOp::UpsertBlockedChannel(ch, now) => put_blocked(conn, ch, *now),
        DbOp::DeleteBlockedChannel(id) => run(
            conn,
            "DELETE FROM blocked_channels WHERE channel_id = ?1",
            [id],
        ),
        DbOp::UpsertBlockedKeyword(kw) => put_keyword(conn, kw),
        DbOp::DeleteBlockedKeyword(kw) => {
            run(conn, "DELETE FROM blocked_keywords WHERE keyword = ?1", [kw])
        }
        DbOp::UpsertSponsorAllow(ch) => put_allowed(conn, ch),
        DbOp::DeleteSponsorAllow(id) => run(
            conn,
            "DELETE FROM sponsor_allowlist WHERE channel_id = ?1",
            [id],
        ),
        DbOp::UpsertNote(n) => put_note(conn, n),
        DbOp::DeleteNote(id) => run(conn, "DELETE FROM notes WHERE id = ?1", [id]),
        DbOp::AddStat(row) => add_stat(conn, row),
        DbOp::ClearStats => wipe(conn, "DELETE FROM stats"),
        DbOp::ReplaceAll(data) => write_all_tx(conn, data),
        DbOp::Read(_) | DbOp::Flush(_) | DbOp::Shutdown => Ok(()),
    }
}

/// One statement. How many rows it changed doesn't matter to anybody.
fn run(conn: &Connection, sql: &str, values: impl Params) -> rusqlite::Result<()> {
    conn.execute(sql, values).map(|_| ())
}

/// How something is kept in a column of text.
fn json(what: &impl serde::Serialize) -> rusqlite::Result<String> {
    serde_json::to_string(what).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

/// Deletes, and gives back the room at once.
fn wipe(conn: &Connection, sql: &str) -> rusqlite::Result<()> {
    conn.execute_batch(sql)?;
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")
        .may_fail("the rows are deleted either way; this only makes the file smaller and wipes what is left of them in it");
    Ok(())
}

fn put_text(conn: &Connection, name: &str, text: &str) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        [name, text],
    )
}

fn put_sub(conn: &Connection, s: &Sub, now: At) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT INTO subscriptions (channel_id, name, avatar, added_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(channel_id) DO UPDATE SET name = excluded.name, avatar = excluded.avatar",
        params![s.id, s.name, s.avatar, now],
    )
}

fn delete_sub(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    for table in [
        "subscriptions",
        "profile_subscriptions",
        "feed_cache",
        "feed_meta",
    ] {
        run(
            conn,
            &format!("DELETE FROM {table} WHERE channel_id = ?1"),
            [id],
        )?;
    }
    Ok(())
}

fn put_member(conn: &Connection, profile: &str, channel: &str) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR IGNORE INTO profile_subscriptions (profile_id, channel_id) VALUES (?1, ?2)",
        [profile, channel],
    )
}

fn put_profile(conn: &mut Connection, p: &Profile, pos: i64) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    run(
        &tx,
        "INSERT INTO profiles (id, name, color_idx, position) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, color_idx = excluded.color_idx, position = excluded.position",
        params![p.id, p.name, p.color_idx as i64, pos],
    )?;
    run(
        &tx,
        "DELETE FROM profile_subscriptions WHERE profile_id = ?1",
        [&p.id],
    )?;
    for channel in &p.channels {
        put_member(&tx, &p.id, channel)?;
    }
    tx.commit()
}

fn delete_profile(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    run(
        conn,
        "DELETE FROM profile_subscriptions WHERE profile_id = ?1",
        [id],
    )?;
    run(conn, "DELETE FROM profiles WHERE id = ?1", [id])
}

fn put_seen(conn: &Connection, h: &Seen) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR REPLACE INTO history (video_id, video_json, pos, watched, at) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            h.video.id,
            json(&h.video)?,
            h.pos,
            i64::from(h.watched),
            h.at
        ],
    )
}

fn put_liked(conn: &Connection, v: &Video, at: At) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR REPLACE INTO liked (video_id, video_json, added_at) VALUES (?1, ?2, ?3)",
        params![v.id, json(v)?, at],
    )
}

fn put_later(conn: &Connection, v: &Video, at: At) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR REPLACE INTO watch_later (video_id, video_json, added_at) VALUES (?1, ?2, ?3)",
        params![v.id, json(v)?, at],
    )
}

/// Newest first, as the list is shown.
fn put_all_later(conn: &Connection, videos: &[Video]) -> rusqlite::Result<()> {
    let newest = crate::util::now();
    for (i, v) in videos.iter().enumerate().filter(|(_, v)| !v.id.is_empty()) {
        put_later(conn, v, newest - i as At)?;
    }
    Ok(())
}

fn replace_later(conn: &mut Connection, videos: &[Video]) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    run(&tx, "DELETE FROM watch_later", [])?;
    put_all_later(&tx, videos)?;
    tx.commit()
}

fn delete_playlist(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    run(
        conn,
        "DELETE FROM playlist_items WHERE playlist_id = ?1",
        [id],
    )?;
    run(conn, "DELETE FROM playlists WHERE id = ?1", [id])
}

/// A video at a place in a playlist.
fn put_item(conn: &Connection, list: &str, v: &Video, pos: usize, at: At) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR REPLACE INTO playlist_items (playlist_id, video_id, video_json, position, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![list, v.id, json(v)?, pos as i64, at],
    )
}

fn replace_playlist(
    conn: &mut Connection,
    id: &str,
    videos: &[Video],
    now: At,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    run(
        &tx,
        "DELETE FROM playlist_items WHERE playlist_id = ?1",
        [id],
    )?;
    for (pos, v) in videos.iter().enumerate() {
        put_item(&tx, id, v, pos, now)?;
    }
    tx.commit()
}

fn put_search(conn: &Connection, q: &str, at: At) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR REPLACE INTO searches (query, used_at) VALUES (?1, ?2)",
        params![q, at],
    )?;
    // What no longer shows isn't kept either.
    run(
        conn,
        "DELETE FROM searches WHERE rowid NOT IN
           (SELECT rowid FROM searches ORDER BY used_at DESC, rowid DESC LIMIT ?1)",
        [super::SEARCHES as i64],
    )
}

/// The newest videos of a channel, as its feed gave them.
fn put_feed(
    conn: &mut Connection,
    channel: &str,
    videos: &[Video],
    fetched: At,
    meta: Option<&FeedMeta>,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    // They may come after the channel was given up.
    let followed = "SELECT EXISTS (SELECT 1 FROM subscriptions WHERE channel_id = ?1)";
    if !tx.query_row(followed, [channel], |r| r.get::<_, bool>(0))? {
        return Ok(());
    }
    for v in videos.iter().take(60) {
        run(
            &tx,
            "INSERT OR REPLACE INTO feed_cache (channel_id, video_id, video_json, published, fetched_at, is_short)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![channel, v.id, json(v)?, v.published, fetched, i64::from(v.is_short)],
        )?;
    }
    // Old videos of this channel are never shown again.
    run(
        &tx,
        "DELETE FROM feed_cache WHERE channel_id = ?1 AND video_id NOT IN
         (SELECT video_id FROM feed_cache WHERE channel_id = ?1 ORDER BY published DESC LIMIT 60)",
        [channel],
    )?;
    if let Some(m) = meta {
        run(
            &tx,
            "INSERT OR REPLACE INTO feed_meta (channel_id, etag, last_modified, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![channel, m.etag, m.last_modified, m.updated_at],
        )?;
    }
    tx.commit()
}

fn put_blocked(conn: &Connection, ch: &BlockedChannel, at: At) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR REPLACE INTO blocked_channels (channel_id, name, added_at) VALUES (?1, ?2, ?3)",
        params![ch.id, ch.name, at],
    )
}

fn put_keyword(conn: &Connection, word: &str) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR IGNORE INTO blocked_keywords (keyword) VALUES (?1)",
        [word],
    )
}

fn put_allowed(conn: &Connection, ch: &BlockedChannel) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR REPLACE INTO sponsor_allowlist (channel_id, name) VALUES (?1, ?2)",
        [&ch.id, &ch.name],
    )
}

fn put_note(conn: &Connection, n: &Note) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT OR REPLACE INTO notes (id, video_id, at, text, made) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![n.id, n.video, n.at, n.text, n.made],
    )
}

fn add_stat(conn: &Connection, r: &crate::stats::Row) -> rusqlite::Result<()> {
    run(
        conn,
        "INSERT INTO stats (day, kind, key, name, amount) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(day, kind, key) DO UPDATE SET amount = amount + excluded.amount, name = excluded.name",
        params![r.day, r.kind, r.key, r.name, r.amount],
    )
}

/// Puts `data` in the place of everything, all of it or nothing. What has no id can't be kept.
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
    put_text(&tx, "app", &json(&data.settings)?)?;
    put_text(&tx, "alerts", &json(&data.alerts)?)?;
    let now = crate::util::now();
    write_channels(&tx, data, now)?;
    write_videos(&tx, data, now)?;
    write_lists(&tx, data, now)?;
    write_choices(&tx, data, now)?;
    // The newest videos of channels that aren't followed any more.
    tx.execute_batch(
        "DELETE FROM feed_cache WHERE channel_id NOT IN (SELECT channel_id FROM subscriptions);
         DELETE FROM feed_meta WHERE channel_id NOT IN (SELECT channel_id FROM subscriptions);",
    )?;
    tx.commit()
}

/// Subscriptions and the groups they are in.
fn write_channels(tx: &Transaction<'_>, data: &Data, now: At) -> rusqlite::Result<()> {
    let subs = data.subs.iter().enumerate();
    for (i, s) in subs.filter(|(_, s)| !s.id.is_empty()) {
        run(
            tx,
            "INSERT OR REPLACE INTO subscriptions (channel_id, name, avatar, added_at) VALUES (?1, ?2, ?3, ?4)",
            params![s.id, s.name, s.avatar, now - i as At],
        )?;
    }
    let profiles = data.profiles.iter().enumerate();
    for (pos, p) in profiles.filter(|(_, p)| !p.id.is_empty()) {
        run(
            tx,
            "INSERT OR REPLACE INTO profiles (id, name, color_idx, position) VALUES (?1, ?2, ?3, ?4)",
            params![p.id, p.name, p.color_idx as i64, pos as i64],
        )?;
        for channel in &p.channels {
            put_member(tx, &p.id, channel)?;
        }
    }
    Ok(())
}

/// The history, what was liked or put on Watch later, the notes about it, and what was counted for
/// the Stats page.
fn write_videos(tx: &Transaction<'_>, data: &Data, now: At) -> rusqlite::Result<()> {
    for h in data.history.iter().filter(|h| !h.video.id.is_empty()) {
        put_seen(tx, h)?;
    }
    let newest = now + data.liked.len() as At;
    let liked = data.liked.iter().enumerate();
    for (i, v) in liked.filter(|(_, v)| !v.id.is_empty()) {
        put_liked(tx, v, newest - i as At)?;
    }
    put_all_later(tx, &data.later)?;
    for n in &data.notes {
        put_note(tx, n)?;
    }
    for row in &data.stats {
        add_stat(tx, row)?;
    }
    Ok(())
}

fn write_lists(tx: &Transaction<'_>, data: &Data, now: At) -> rusqlite::Result<()> {
    let newest = now + data.lists.len() as At;
    let lists = data.lists.iter().enumerate();
    for (i, l) in lists.filter(|(_, l)| !l.id.is_empty()) {
        run(
            tx,
            "INSERT OR REPLACE INTO playlists (id, name, created_at) VALUES (?1, ?2, ?3)",
            params![l.id, l.name, newest - i as At],
        )?;
        let videos = l.videos.iter().enumerate();
        for (pos, v) in videos.filter(|(_, v)| !v.id.is_empty()) {
            put_item(tx, &l.id, v, pos, now)?;
        }
    }
    Ok(())
}

/// Past searches, what is hidden, and the channels whose sponsors are shown.
fn write_choices(tx: &Transaction<'_>, data: &Data, now: At) -> rusqlite::Result<()> {
    let newest = now + data.searches.len() as At;
    let searches = data.searches.iter().enumerate();
    for (i, q) in searches.filter(|(_, q)| !q.is_empty()) {
        put_search(tx, q, newest - i as At)?;
    }
    let blocked = data.blocked_channels.iter().enumerate();
    for (i, ch) in blocked.filter(|(_, ch)| !ch.id.is_empty()) {
        put_blocked(tx, ch, now - i as At)?;
    }
    for word in data.blocked_keywords.iter().filter(|w| !w.is_empty()) {
        put_keyword(tx, word)?;
    }
    for ch in data.sponsor_allowlist.iter().filter(|ch| !ch.id.is_empty()) {
        put_allowed(tx, ch)?;
    }
    Ok(())
}
