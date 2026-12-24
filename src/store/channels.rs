//! Subscriptions, the groups they are in, hidden channels, and what was last seen of their videos.

use super::*;
use std::collections::{HashMap, HashSet};

/// The channels and words that are blocked, made ready for comparing.
pub struct Blocked<'a> {
    channels: HashSet<&'a str>,
    /// In small letters.
    words: Vec<String>,
}

impl<'a> Blocked<'a> {
    pub fn of(data: &'a Data) -> Self {
        let words = data.blocked_keywords.iter().map(|k| k.to_lowercase());
        let channels = data.blocked_channels.iter().map(|c| &*c.id);
        Self {
            channels: channels.filter(|id| !id.is_empty()).collect(),
            words: words.filter(|k| !k.is_empty()).collect(),
        }
    }

    pub fn has(&self, v: &Video) -> bool {
        if self.channels.contains(&*v.author_id) {
            return true;
        }
        if self.words.is_empty() {
            return false;
        }
        let title = v.title.to_lowercase();
        self.words.iter().any(|k| title.contains(k))
    }
}

impl Store {
    pub fn is_sub(&self, id: &str) -> bool {
        self.data.subs.iter().any(|s| s.id == id)
    }

    pub fn toggle_sub(&mut self, sub: Sub) -> bool {
        if self.is_sub(&sub.id) {
            self.data.subs.retain(|s| s.id != sub.id);
            for p in &mut self.data.profiles {
                p.channels.retain(|c| c != &sub.id);
            }
            self.db.send(DbOp::DeleteSub(sub.id));
            false
        } else {
            self.db
                .send(DbOp::UpsertSub(sub.clone(), crate::util::now()));
            let cid = sub.id.clone();
            self.data.subs.push(sub);
            self.data.subs.sort_by_key(|s| s.name.to_lowercase());
            // If an active profile is chosen, add the new channel to it automatically.
            let active = self.data.settings.active_profile.clone();
            if !active.is_empty() {
                self.set_sub_in_profile(&active, &cid, true);
            }
            true
        }
    }

    pub fn update_sub_meta(&mut self, id: &str, name: &str, avatar: &str) {
        if let Some(s) = self.data.subs.iter_mut().find(|s| s.id == id) {
            if s.name != name || s.avatar != avatar {
                s.name = name.into();
                s.avatar = avatar.into();
                self.db.send(DbOp::UpsertSub(s.clone(), crate::util::now()));
            }
        }
    }

    /// Merges imported subscriptions into the library and optionally into a specific profile.
    pub fn merge_imported_subs(&mut self, subs: Vec<Sub>, profile_id: Option<&str>) -> usize {
        let mut added = 0;
        let now = crate::util::now();
        for s in subs {
            if s.id.is_empty() {
                continue;
            }
            if !self.is_sub(&s.id) {
                self.db.send(DbOp::UpsertSub(s.clone(), now));
                self.data.subs.push(s.clone());
                added += 1;
            }
            if let Some(pid) = profile_id {
                self.set_sub_in_profile(pid, &s.id, true);
            }
        }
        self.data.subs.sort_by_key(|s| s.name.to_lowercase());
        added
    }

    pub fn active_profile(&self) -> Option<&Profile> {
        let id = &self.data.settings.active_profile;
        if id.is_empty() {
            None
        } else {
            self.data.profiles.iter().find(|p| &p.id == id)
        }
    }

    pub fn active_subs(&self) -> Vec<Sub> {
        match self.active_profile() {
            Some(p) => {
                let set: HashSet<&str> = p.channels.iter().map(String::as_str).collect();
                self.data
                    .subs
                    .iter()
                    .filter(|s| set.contains(s.id.as_str()))
                    .cloned()
                    .collect()
            }
            None => self.data.subs.clone(),
        }
    }

    pub fn create_profile(&mut self, name: &str, color_idx: usize) -> String {
        let id = format!("P{:x}", crate::util::now_ms());
        let p = Profile {
            id: id.clone(),
            name: name.trim().into(),
            color_idx,
            channels: Vec::new(),
        };
        let pos = self.data.profiles.len() as i64;
        self.data.profiles.push(p.clone());
        self.db.send(DbOp::UpsertProfile(p, pos));
        id
    }

    pub fn rename_profile(&mut self, id: &str, name: &str) {
        if let Some((pos, p)) = self
            .data
            .profiles
            .iter_mut()
            .enumerate()
            .find(|(_, p)| p.id == id)
        {
            p.name = name.trim().into();
            self.db.send(DbOp::UpsertProfile(p.clone(), pos as i64));
        }
    }

    pub fn recolor_profile(&mut self, id: &str, color_idx: usize) {
        if let Some((pos, p)) = self
            .data
            .profiles
            .iter_mut()
            .enumerate()
            .find(|(_, p)| p.id == id)
        {
            p.color_idx = color_idx;
            self.db.send(DbOp::UpsertProfile(p.clone(), pos as i64));
        }
    }

    pub fn delete_profile(&mut self, id: &str) {
        self.data.profiles.retain(|p| p.id != id);
        if self.data.settings.active_profile == id {
            self.data.settings.active_profile.clear();
            self.touch();
        }
        self.db.send(DbOp::DeleteProfile(id.into()));
        // Those behind it have moved up.
        for (pos, p) in self.data.profiles.iter().enumerate() {
            self.db.send(DbOp::UpsertProfile(p.clone(), pos as i64));
        }
    }

    pub fn sub_in_profile(&self, profile_id: &str, channel_id: &str) -> bool {
        self.data
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .is_some_and(|p| p.channels.iter().any(|c| c == channel_id))
    }

    pub fn set_sub_in_profile(&mut self, profile_id: &str, channel_id: &str, member: bool) {
        let Some(p) = self.data.profiles.iter_mut().find(|p| p.id == profile_id) else {
            return;
        };
        let has = p.channels.iter().any(|c| c == channel_id);
        if member && !has {
            p.channels.push(channel_id.into());
            self.db.send(DbOp::SetProfileSub {
                profile_id: profile_id.into(),
                channel_id: channel_id.into(),
                member: true,
            });
        } else if !member && has {
            p.channels.retain(|c| c != channel_id);
            self.db.send(DbOp::SetProfileSub {
                profile_id: profile_id.into(),
                channel_id: channel_id.into(),
                member: false,
            });
        }
    }

    pub fn toggle_sub_in_profile(&mut self, profile_id: &str, channel_id: &str) -> bool {
        let now = !self.sub_in_profile(profile_id, channel_id);
        self.set_sub_in_profile(profile_id, channel_id, now);
        now
    }

    pub fn is_blocked_channel(&self, channel_id: &str) -> bool {
        !channel_id.is_empty()
            && self
                .data
                .blocked_channels
                .iter()
                .any(|c| c.id == channel_id)
    }

    /// Everything that is blocked, for looking at many videos in one go.
    pub fn blocked(&self) -> Blocked<'_> {
        Blocked::of(&self.data)
    }

    pub fn block_channel(&mut self, id: &str, name: &str) {
        if id.is_empty() || self.is_blocked_channel(id) {
            return;
        }
        let ch = BlockedChannel {
            id: id.into(),
            name: if name.trim().is_empty() {
                id.into()
            } else {
                name.trim().into()
            },
        };
        self.data.blocked_channels.insert(0, ch.clone());
        self.db
            .send(DbOp::UpsertBlockedChannel(ch, crate::util::now()));
    }

    pub fn unblock_channel(&mut self, id: &str) {
        self.data.blocked_channels.retain(|c| c.id != id);
        self.db.send(DbOp::DeleteBlockedChannel(id.into()));
    }

    pub fn add_blocked_keyword(&mut self, kw: &str) -> bool {
        let clean = kw.trim().to_string();
        if clean.is_empty()
            || self
                .data
                .blocked_keywords
                .iter()
                .any(|k| k.eq_ignore_ascii_case(&clean))
        {
            return false;
        }
        self.data.blocked_keywords.push(clean.clone());
        self.data.blocked_keywords.sort_by_key(|k| k.to_lowercase());
        self.db.send(DbOp::UpsertBlockedKeyword(clean));
        true
    }

    pub fn remove_blocked_keyword(&mut self, kw: &str) {
        self.data.blocked_keywords.retain(|k| k != kw);
        self.db.send(DbOp::DeleteBlockedKeyword(kw.into()));
    }

    pub fn is_sponsor_allowed(&self, channel_id: &str) -> bool {
        !channel_id.is_empty()
            && self
                .data
                .sponsor_allowlist
                .iter()
                .any(|c| c.id == channel_id)
    }

    pub fn toggle_sponsor_allow(&mut self, id: &str, name: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        if self.is_sponsor_allowed(id) {
            self.data.sponsor_allowlist.retain(|c| c.id != id);
            self.db.send(DbOp::DeleteSponsorAllow(id.into()));
            false
        } else {
            let ch = BlockedChannel {
                id: id.into(),
                name: if name.trim().is_empty() {
                    id.into()
                } else {
                    name.trim().into()
                },
            };
            self.data.sponsor_allowlist.push(ch.clone());
            self.data
                .sponsor_allowlist
                .sort_by_key(|c| c.name.to_lowercase());
            self.db.send(DbOp::UpsertSponsorAllow(ch));
            true
        }
    }

    pub fn load_feed_cache(&self, channel_ids: &[String]) -> Vec<Video> {
        self.db.load_feed_cache(channel_ids)
    }

    pub fn load_feed_meta(&self) -> HashMap<String, FeedMeta> {
        self.db.load_feed_meta()
    }

    pub fn save_feed_cache(&self, channel_id: String, videos: Vec<Video>, meta: Option<FeedMeta>) {
        self.db.send(DbOp::SaveFeedCache {
            channel_id,
            videos,
            fetched_at: crate::util::now(),
            meta,
        });
    }
}
