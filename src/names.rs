//! Looks up the titles of videos that came without one: Google's files have only ids for what is in
//! a playlist. One at a time and slowly, and only for the playlist that is open, because a server or
//! YouTube turns away those who ask a lot at once.

use crate::api::{Api, Fetch, Video};
use eframe::egui::Context;
use std::collections::HashSet;
use std::time::{Duration, Instant};

const BETWEEN: Duration = Duration::from_millis(1500);
/// After this many failures in a row it is not about the videos.
const ENOUGH: u32 = 3;
const REST: Duration = Duration::from_secs(120);

#[derive(Default)]
pub struct Names {
    job: Option<(String, Fetch<Video>)>,
    last: Option<Instant>,
    /// No answer came for these, so they aren't asked about again until HomeTube starts anew.
    without: HashSet<String>,
    failed: u32,
}

impl Names {
    /// Call every frame with the videos of the playlist that is open. Returns one that was found.
    pub fn look(&mut self, ctx: &Context, api: &Api, videos: &[Video]) -> Option<Video> {
        if let Some((id, job)) = self.job.take() {
            let Some(answer) = job.take() else {
                self.job = Some((id, job));
                return None;
            };
            return self.answered(id, answer);
        }
        let id = self.next(videos)?.to_string();
        let pause = if self.failed >= ENOUGH { REST } else { BETWEEN };
        if let Some(left) = self.last.and_then(|t| pause.checked_sub(t.elapsed())) {
            ctx.request_repaint_after(left);
            return None;
        }
        self.last = Some(Instant::now());
        let (api, name) = (api.clone(), id.clone());
        self.job = Some((id, Fetch::run(ctx, move || api.about(&name))));
        None
    }

    fn next<'a>(&self, videos: &'a [Video]) -> Option<&'a str> {
        let ids = videos.iter().filter(|v| v.title.is_empty()).map(|v| &*v.id);
        let mut ids = ids.filter(|id| crate::util::is_id(id));
        ids.find(|id| !self.without.contains(*id))
    }

    fn answered(&mut self, id: String, answer: Result<Video, String>) -> Option<Video> {
        match answer {
            Ok(v) if !v.title.is_empty() => {
                self.failed = 0;
                Some(Video { id, ..v })
            }
            _ => {
                self.failed += 1;
                if self.failed < ENOUGH {
                    self.without.insert(id);
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, title: &str) -> Video {
        Video {
            id: id.into(),
            title: title.into(),
            ..Default::default()
        }
    }

    #[test]
    fn only_videos_without_a_title_are_looked_up_and_each_once() {
        let mut n = Names::default();
        let all = [
            video("aaaaaaaaaaa", "Known"),
            video("file:/x", ""),
            video("bbbbbbbbbbb", ""),
            video("ccccccccccc", ""),
        ];
        assert_eq!(n.next(&all), Some("bbbbbbbbbbb"));
        // One that is gone doesn't hold up the others.
        assert!(n
            .answered("bbbbbbbbbbb".into(), Err("gone".into()))
            .is_none());
        assert_eq!(n.next(&all), Some("ccccccccccc"));
        let found = n
            .answered("ccccccccccc".into(), Ok(video("", "New")))
            .unwrap();
        assert_eq!(
            (found.id.as_str(), found.title.as_str()),
            ("ccccccccccc", "New")
        );
        // Offline: they are asked about later, all of them.
        for _ in 0..5 {
            n.answered("ddddddddddd".into(), Err("offline".into()));
        }
        assert!(n.failed >= ENOUGH && n.without.len() <= 3);
    }
}
