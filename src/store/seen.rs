//! The list of what was watched, newest first, and where in it each video is. Every card asks
//! about its video with every picture that is drawn, so nobody may have to look through years.

use super::Seen;
use serde::{Deserialize, Serialize, Serializer};
use std::collections::HashMap;
use std::ops::Deref;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(from = "Vec<Seen>")]
pub struct History {
    list: Vec<Seen>,
    /// How many older ones there are than this video. It stays right when a newer one comes.
    older: HashMap<String, usize>,
}

impl From<Vec<Seen>> for History {
    /// Of a video that is there twice, only the first one stays.
    fn from(mut list: Vec<Seen>) -> Self {
        let mut older = HashMap::with_capacity(list.len());
        list.retain(|h| older.insert(h.video.id.clone(), 0).is_none());
        for (n, h) in list.iter().rev().enumerate() {
            if let Some(place) = older.get_mut(&h.video.id) {
                *place = n;
            }
        }
        Self { list, older }
    }
}

impl FromIterator<Seen> for History {
    fn from_iter<I: IntoIterator<Item = Seen>>(all: I) -> Self {
        Vec::from_iter(all).into()
    }
}

impl Serialize for History {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.list.serialize(s)
    }
}

impl Deref for History {
    type Target = [Seen];

    fn deref(&self) -> &[Seen] {
        &self.list
    }
}

impl History {
    fn place(&self, id: &str) -> Option<usize> {
        self.older.get(id).map(|n| self.list.len() - 1 - n)
    }

    pub fn find(&self, id: &str) -> Option<&Seen> {
        self.place(id).map(|i| &self.list[i])
    }

    /// Changes how far a video was watched. Its id has to stay.
    pub(super) fn find_mut(&mut self, id: &str) -> Option<&mut Seen> {
        self.place(id).map(|i| &mut self.list[i])
    }

    /// Puts it first, and takes away where it was before.
    pub(super) fn put(&mut self, new: Seen) {
        self.remove(&new.video.id);
        self.older.insert(new.video.id.clone(), self.list.len());
        self.list.insert(0, new);
    }

    pub(super) fn remove(&mut self, id: &str) {
        let Some(i) = self.place(id) else { return };
        self.list.remove(i);
        self.older.remove(id);
        for newer in &self.list[..i] {
            if let Some(n) = self.older.get_mut(&newer.video.id) {
                *n -= 1;
            }
        }
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn retain(&mut self, keep: impl FnMut(&Seen) -> bool) {
        self.list.retain(keep);
        *self = std::mem::take(&mut self.list).into();
    }

    /// The pictures of the channels.
    pub fn avatars(&mut self) -> impl Iterator<Item = &mut String> {
        self.list.iter_mut().map(|h| &mut h.video.avatar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(n: u32) -> Seen {
        let mut h = Seen::default();
        h.video.id = format!("v{n}");
        h.at = n.into();
        h
    }

    fn right(h: &History) {
        assert_eq!(h.older.len(), h.len());
        for one in h.iter() {
            assert!(std::ptr::eq(h.find(&one.video.id).unwrap(), one));
        }
    }

    #[test]
    fn every_video_is_found_whatever_happened_to_the_list() {
        let mut h = History::from(vec![seen(3), seen(2), seen(3), seen(1)]);
        assert_eq!(h.len(), 3, "one was there twice");
        right(&h);
        // Always the same numbers, and all sorts of them.
        let mut dice = 7u32;
        for _ in 0..3000 {
            dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let n = (dice >> 16) % 60;
            match dice % 7 {
                0 | 1 => h.remove(&format!("v{n}")),
                2 if n == 0 => h.retain(|h| h.at % 3 != 0),
                _ => {
                    h.put(seen(n));
                    assert_eq!(h[0].at, i64::from(n));
                }
            }
            right(&h);
        }
        assert!(h.len() > 5 && h.find("v60").is_none());
        let text = serde_json::to_string(&h).unwrap();
        let back: History = serde_json::from_str(&text).unwrap();
        right(&back);
        assert_eq!(back.len(), h.len());
        h.clear();
        assert!(h.is_empty() && h.find("v1").is_none());
    }
}
