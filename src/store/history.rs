//! What was watched and searched for, how far, and the numbers for the Stats page.

use super::*;
use std::collections::HashSet;

/// Whether it was seen to its end, or nearly.
fn was_watched(h: &Seen) -> bool {
    h.watched || (h.video.length > 0 && h.pos >= h.video.length as f64 * 0.9)
}

impl Store {
    pub fn count(&mut self, rows: Vec<crate::stats::Row>) {
        for r in rows {
            self.db.send(DbOp::AddStat(r.clone()));
            crate::stats::merge(&mut self.data.stats, r);
        }
    }

    pub fn clear_stats(&mut self) {
        self.data.stats.clear();
        self.db.send(DbOp::ClearStats);
    }

    pub fn saw(&mut self, video: &Video, pos: f64) {
        if !self.data.settings.keep_history || video.id.is_empty() {
            return;
        }
        let prev_watched = self
            .data
            .history
            .iter()
            .find(|h| h.video.id == video.id)
            .is_some_and(|h| h.watched);
        let watched = prev_watched || (video.length > 0 && pos >= video.length as f64 * 0.9);
        self.data.history.retain(|h| h.video.id != video.id);
        let mut video = video.clone();
        video.desc = video.desc.chars().take(200).collect();
        let entry = Seen {
            video,
            at: crate::util::now(),
            pos,
            watched,
        };
        self.db.send(DbOp::UpsertHistory(entry.clone()));
        self.data.history.insert(0, entry);
        self.data.history.truncate(3000);
    }

    /// Cheap O(1) SQLite row update for playback position; never rewrites the whole library.
    pub fn set_pos(&mut self, id: &str, pos: f64) {
        if let Some(h) = self.data.history.iter_mut().find(|h| h.video.id == id) {
            if (h.pos - pos).abs() > 4.0 {
                h.pos = pos;
                let reached_end = h.video.length > 0 && pos >= h.video.length as f64 * 0.9;
                if reached_end {
                    h.watched = true;
                }
                self.db.send(DbOp::UpdateHistoryPos {
                    video_id: id.into(),
                    pos,
                    watched: h.watched,
                });
            }
        }
    }

    pub fn is_watched(&self, id: &str) -> bool {
        self.data
            .history
            .iter()
            .any(|h| h.video.id == id && was_watched(h))
    }

    /// The ids of everything that was watched, for asking about many videos in one go.
    pub fn watched(&self) -> HashSet<&str> {
        let all = self.data.history.iter().filter(|h| was_watched(h));
        all.map(|h| &*h.video.id).collect()
    }

    pub fn set_watched(&mut self, video: &Video, watched: bool) {
        if video.id.is_empty() {
            return;
        }
        if watched {
            let pos = if video.length > 0 {
                video.length as f64
            } else {
                1.0
            };
            self.data.history.retain(|h| h.video.id != video.id);
            let mut v = video.clone();
            v.desc = v.desc.chars().take(200).collect();
            let entry = Seen {
                video: v,
                at: crate::util::now(),
                pos,
                watched: true,
            };
            self.db.send(DbOp::UpsertHistory(entry.clone()));
            self.data.history.insert(0, entry);
            self.data.history.truncate(3000);
        } else if let Some(h) = self
            .data
            .history
            .iter_mut()
            .find(|h| h.video.id == video.id)
        {
            h.watched = false;
            h.pos = 0.0;
            self.db.send(DbOp::UpsertHistory(h.clone()));
        }
    }

    pub fn forget_seen(&mut self, id: &str) {
        self.data.history.retain(|h| h.video.id != id);
        self.db.send(DbOp::DeleteHistory(id.into()));
    }

    pub fn clear_history(&mut self) {
        self.data.history.clear();
        for q in self.data.searches.drain(..) {
            self.db.send(DbOp::RemoveSearch(q));
        }
        self.db.send(DbOp::ClearHistory);
    }

    /// How far into the video the person got, 0 to 1.
    pub fn progress(&self, v: &Video) -> Option<f32> {
        let h = self.data.history.iter().find(|h| h.video.id == v.id)?;
        if h.watched {
            return Some(1.0);
        }
        if v.length <= 0 {
            return None;
        }
        Some((h.pos / v.length as f64).clamp(0.0, 1.0) as f32)
    }

    pub fn resume_at(&self, v: &Video) -> f64 {
        let Some(h) = self.data.history.iter().find(|h| h.video.id == v.id) else {
            return 0.0;
        };
        let len = v.length.max(h.video.length) as f64;
        // After it was watched once, its place from 90 percent on is only where it ended.
        let end = if h.watched { 0.9 } else { 0.95 };
        if h.pos > 10.0 && h.pos < len * end {
            h.pos
        } else {
            0.0
        }
    }

    pub fn searched(&mut self, q: &str) {
        if !self.data.settings.keep_history {
            return;
        }
        self.data.searches.retain(|s| s != q);
        self.data.searches.insert(0, q.into());
        self.data.searches.truncate(crate::db::SEARCHES);
        self.db
            .send(DbOp::UpsertSearch(q.into(), crate::util::now()));
    }

    pub fn remove_search(&mut self, q: &str) {
        let before = self.data.searches.len();
        self.data.searches.retain(|s| s != q);
        if self.data.searches.len() != before {
            self.db.send(DbOp::RemoveSearch(q.into()));
        }
    }

    /// The best channel picture known for this channel, when a list came without one.
    pub fn known_avatar(&self, channel: &str) -> String {
        self.data
            .subs
            .iter()
            .find(|s| s.id == channel)
            .map(|s| s.avatar.clone())
            .unwrap_or_default()
    }
}
