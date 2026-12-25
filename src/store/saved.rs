//! Liked videos, Watch later with its notes, and playlists.

use super::*;

impl Store {
    pub fn is_liked(&self, id: &str) -> bool {
        self.data.liked.iter().any(|v| v.id == id)
    }

    pub fn is_later(&self, id: &str) -> bool {
        self.data.later.iter().any(|v| v.id == id)
    }

    pub fn is_in_list(&self, list_id: &str, video_id: &str) -> bool {
        self.data
            .lists
            .iter()
            .any(|l| l.id == list_id && l.videos.iter().any(|v| v.id == video_id))
    }

    pub fn is_saved_anywhere(&self, video_id: &str) -> bool {
        self.is_later(video_id)
            || self
                .data
                .lists
                .iter()
                .any(|l| l.videos.iter().any(|v| v.id == video_id))
    }

    pub fn find_list_by_name(&self, name: &str) -> Option<&List> {
        let needle = name.trim();
        self.data
            .lists
            .iter()
            .find(|l| l.name.trim().eq_ignore_ascii_case(needle))
    }

    pub fn toggle_liked(&mut self, v: &Video) -> bool {
        if toggle(&mut self.data.liked, v) {
            self.db
                .send(DbOp::UpsertLiked(v.clone(), crate::util::now()));
            true
        } else {
            self.db.send(DbOp::DeleteLiked(v.id.clone()));
            false
        }
    }

    pub fn toggle_later(&mut self, v: &Video) -> bool {
        let at = self.data.later.iter().position(|x| x.id == v.id);
        if toggle(&mut self.data.later, v) {
            self.db
                .send(DbOp::UpsertLater(v.clone(), crate::util::now()));
            true
        } else {
            self.db.send(DbOp::DeleteLater(v.id.clone()));
            self.took_off_later(at.unwrap_or(0), v);
            false
        }
    }

    /// Notes belong to a video on Watch later, so they go with it. Remembers both for "Undo".
    fn took_off_later(&mut self, at: usize, v: &Video) {
        let (gone, kept) = std::mem::take(&mut self.data.notes)
            .into_iter()
            .partition(|n| n.video == v.id);
        self.data.notes = kept;
        for n in &gone {
            self.db.send(DbOp::DeleteNote(n.id.clone()));
        }
        self.removed = Some(Removed {
            video: Some((at, v.clone())),
            notes: gone,
        });
    }

    pub fn put_back(&mut self, r: Removed) {
        if let Some((at, v)) = r.video {
            if !self.is_later(&v.id) {
                let at = at.min(self.data.later.len());
                self.data.later.insert(at, v);
                self.db.send(DbOp::ReplaceLater(self.data.later.clone()));
            }
        }
        for n in r.notes {
            if !self.data.notes.iter().any(|x| x.id == n.id) {
                self.db.send(DbOp::UpsertNote(n.clone()));
                self.data.notes.push(n);
            }
        }
    }

    /// This video's notes: those about all of it first, then in order of their moment.
    pub fn notes_of(&self, video_id: &str) -> Vec<Note> {
        let mut out: Vec<Note> = self
            .data
            .notes
            .iter()
            .filter(|n| n.video == video_id)
            .cloned()
            .collect();
        out.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.made.cmp(&b.made)));
        out
    }

    /// Writes a note, saving the video to Watch later if it isn't there yet.
    /// Returns whether that was needed.
    pub fn add_note(&mut self, v: &Video, at: f64, text: &str) -> bool {
        let new = !v.id.is_empty() && !self.is_later(&v.id);
        if new {
            self.toggle_later(v);
        }
        let n = Note {
            id: format!("N{:x}{}", crate::util::now_ms(), self.data.notes.len()),
            video: v.id.clone(),
            at: if at.is_finite() && at >= 0.0 {
                at
            } else {
                -1.0
            },
            text: text.trim().chars().take(NOTE_LETTERS).collect(),
            made: crate::util::now(),
        };
        self.db.send(DbOp::UpsertNote(n.clone()));
        self.data.notes.push(n);
        new
    }

    pub fn edit_note(&mut self, id: &str, at: f64, text: &str) {
        if let Some(n) = self.data.notes.iter_mut().find(|n| n.id == id) {
            n.at = at;
            n.text = text.trim().chars().take(NOTE_LETTERS).collect();
            self.db.send(DbOp::UpsertNote(n.clone()));
        }
    }

    pub fn delete_note(&mut self, id: &str) {
        if let Some(i) = self.data.notes.iter().position(|n| n.id == id) {
            let n = self.data.notes.remove(i);
            self.db.send(DbOp::DeleteNote(n.id.clone()));
            self.removed = Some(Removed {
                video: None,
                notes: vec![n],
            });
        }
    }

    pub fn remove_from_saved(&mut self, list: &str, video_id: &str) {
        match list {
            "later" => {
                if let Some(v) = self.data.later.iter().find(|v| v.id == video_id).cloned() {
                    self.toggle_later(&v);
                }
            }
            "liked" => {
                self.data.liked.retain(|v| v.id != video_id);
                self.db.send(DbOp::DeleteLiked(video_id.into()));
            }
            id => {
                if let Some(l) = self.data.lists.iter_mut().find(|l| l.id == id) {
                    l.videos.retain(|v| v.id != video_id);
                    self.db.send(DbOp::ReplacePlaylistItems {
                        playlist_id: l.id.clone(),
                        videos: l.videos.clone(),
                        now: crate::util::now(),
                    });
                }
            }
        }
    }

    pub fn toggle_in_list(&mut self, list: &str, v: &Video) -> bool {
        match self.data.lists.iter_mut().find(|l| l.id == list) {
            Some(l) => {
                let on = toggle(&mut l.videos, v);
                self.db.send(DbOp::ReplacePlaylistItems {
                    playlist_id: l.id.clone(),
                    videos: l.videos.clone(),
                    now: crate::util::now(),
                });
                on
            }
            None => false,
        }
    }

    pub fn new_list(&mut self, name: &str, first: Option<&Video>) -> String {
        let videos: Vec<Video> = first.cloned().into_iter().collect();
        self.new_list_with_videos(name, videos)
    }

    pub fn new_list_with_videos(&mut self, name: &str, videos: Vec<Video>) -> String {
        let id = format!("L{:x}", crate::util::now_ms());
        let clean = name.trim().to_string();
        let now = crate::util::now();
        self.data.lists.insert(
            0,
            List {
                id: id.clone(),
                name: clean.clone(),
                videos: videos.clone(),
            },
        );
        self.db.send(DbOp::UpsertPlaylist {
            id: id.clone(),
            name: clean,
            created_at: now,
        });
        if !videos.is_empty() {
            self.db.send(DbOp::ReplacePlaylistItems {
                playlist_id: id.clone(),
                videos,
                now,
            });
        }
        id
    }

    pub fn rename_list(&mut self, id: &str, name: &str) {
        let clean = name.trim().to_string();
        if clean.is_empty() {
            return;
        }
        if let Some(l) = self.data.lists.iter_mut().find(|l| l.id == id) {
            l.name = clean.clone();
            self.db.send(DbOp::RenamePlaylist {
                id: id.into(),
                name: clean,
            });
        }
    }

    /// A title was found for a video that came without one. It is put in wherever that is saved.
    pub fn name_video(&mut self, found: &Video) {
        let now = crate::util::now();
        let nameless = |v: &&mut Video| v.id == found.id && v.title.is_empty();
        for l in &mut self.data.lists {
            if let Some(v) = l.videos.iter_mut().find(nameless) {
                *v = found.clone();
                self.db.send(DbOp::ReplacePlaylistItems {
                    playlist_id: l.id.clone(),
                    videos: l.videos.clone(),
                    now,
                });
            }
        }
        if let Some(v) = self.data.later.iter_mut().find(nameless) {
            *v = found.clone();
            self.db.send(DbOp::ReplaceLater(self.data.later.clone()));
        }
    }

    /// The ids of every file on this computer that the library knows.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        let d = &self.data;
        let lists = d.lists.iter().flat_map(|l| &l.videos);
        let videos = d.history.iter().map(|h| &h.video).chain(lists);
        let ids = videos.chain(&d.later).chain(&d.liked).map(|v| &*v.id);
        ids.chain(d.notes.iter().map(|n| &*n.video))
            .filter(|id| id.starts_with(crate::downloads::FILE))
    }

    /// Downloads that were moved keep their place in the history, the playlists and the notes.
    /// `now` says where one is, if that isn't where its id says.
    pub fn follow_moved(&mut self, now: impl Fn(&str) -> Option<String>) {
        let file = |id: &str| id.starts_with(crate::downloads::FILE);
        let new = |v: &Video| file(&v.id).then(|| now(&v.id)).flatten();
        let changed = self.data.history.iter().any(|h| new(&h.video).is_some());
        let seen = self.data.history.iter().filter(|_| changed).cloned();
        let seen: Vec<Seen> = seen.collect();
        let seen = seen.into_iter().map(|mut h| {
            if let Some(id) = new(&h.video) {
                let old = std::mem::replace(&mut h.video.id, id);
                // First the new one: broken off here, there are two and none is lost.
                let newer = self.data.history.find(&h.video.id);
                if newer.is_none_or(|n| n.at < h.at) {
                    self.db.send(DbOp::UpsertHistory(h.clone()));
                }
                self.db.send(DbOp::DeleteHistory(old));
            }
            h
        });
        let mut seen: Vec<Seen> = seen.collect();
        if changed {
            seen.sort_by_key(|h| std::cmp::Reverse(h.at));
            self.data.history = seen.into();
        }
        for n in &mut self.data.notes {
            if let Some(id) = file(&n.video).then(|| now(&n.video)).flatten() {
                n.video = id;
                self.db.send(DbOp::UpsertNote(n.clone()));
            }
        }
        let follow = |all: &mut Vec<Video>| {
            let mut any = false;
            for v in all {
                if let Some(id) = new(v) {
                    v.id = id;
                    any = true;
                }
            }
            any
        };
        if follow(&mut self.data.later) {
            self.db.send(DbOp::ReplaceLater(self.data.later.clone()));
        }
        for l in &mut self.data.lists {
            if follow(&mut l.videos) {
                self.db.send(DbOp::ReplacePlaylistItems {
                    playlist_id: l.id.clone(),
                    videos: l.videos.clone(),
                    now: crate::util::now(),
                });
            }
        }
        for v in &mut self.data.liked {
            if let Some(id) = new(v) {
                let old = std::mem::replace(&mut v.id, id);
                self.db.send(DbOp::MoveLiked(old, v.clone()));
            }
        }
    }

    pub fn delete_list(&mut self, id: &str) {
        self.data.lists.retain(|l| l.id != id);
        self.db.send(DbOp::DeletePlaylist(id.into()));
    }

    /// Reorders an item in a local playlist by moving it up (`delta = -1`) or down (`delta = 1`).
    #[cfg(test)]
    pub fn move_in_list(&mut self, list_id: &str, video_id: &str, delta: isize) -> bool {
        let Some(l) = self.data.lists.iter_mut().find(|l| l.id == list_id) else {
            return false;
        };
        let Some(idx) = l.videos.iter().position(|v| v.id == video_id) else {
            return false;
        };
        let target = idx as isize + delta;
        if target < 0 || target as usize >= l.videos.len() {
            return false;
        }
        l.videos.swap(idx, target as usize);
        self.db.send(DbOp::ReplacePlaylistItems {
            playlist_id: l.id.clone(),
            videos: l.videos.clone(),
            now: crate::util::now(),
        });
        true
    }

    /// Moves an item within a local playlist from index `from` to index `to`.
    pub fn reorder_in_list(&mut self, list_id: &str, from: usize, to: usize) -> bool {
        let Some(l) = self.data.lists.iter_mut().find(|l| l.id == list_id) else {
            return false;
        };
        if from >= l.videos.len() || to >= l.videos.len() || from == to {
            return false;
        }
        let item = l.videos.remove(from);
        l.videos.insert(to, item);
        self.db.send(DbOp::ReplacePlaylistItems {
            playlist_id: l.id.clone(),
            videos: l.videos.clone(),
            now: crate::util::now(),
        });
        true
    }

    /// Saves a remote playlist locally, merging new videos into an existing list with the same
    /// name (case-insensitive, trimmed). Returns `(list_id, added_count, merged)`.
    pub fn save_remote_playlist(
        &mut self,
        name: &str,
        videos: Vec<Video>,
    ) -> (String, usize, bool) {
        let trimmed = name.trim();
        let label = if trimmed.is_empty() {
            "Playlist"
        } else {
            trimmed
        };
        if let Some(l) = self
            .data
            .lists
            .iter_mut()
            .find(|l| l.name.trim().eq_ignore_ascii_case(label))
        {
            let mut added = 0;
            for v in videos {
                if !l.videos.iter().any(|x| x.id == v.id) {
                    l.videos.push(v);
                    added += 1;
                }
            }
            if added > 0 {
                self.db.send(DbOp::ReplacePlaylistItems {
                    playlist_id: l.id.clone(),
                    videos: l.videos.clone(),
                    now: crate::util::now(),
                });
            }
            (l.id.clone(), added, true)
        } else {
            let count = videos.len();
            let id = self.new_list_with_videos(label, videos);
            (id, count, false)
        }
    }
}

fn toggle(list: &mut Vec<Video>, v: &Video) -> bool {
    if list.iter().any(|x| x.id == v.id) {
        list.retain(|x| x.id != v.id);
        false
    } else {
        list.insert(0, v.clone());
        true
    }
}
