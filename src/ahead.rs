//! Asks the server about videos before they are opened: the one pointed at, the ones waiting in
//! tabs, and the one that plays next. The answer takes a second or more, so having it early is
//! most of what makes a video start quickly.

use crate::api::{Api, Details, Fetch, Load};
use eframe::egui::Context;
use std::time::{Duration, Instant};

/// Pointing at a video for this long counts as interest; passing over it doesn't.
const REST: Duration = Duration::from_millis(100);
/// Addresses last about six hours. This leaves plenty for watching.
const FRESH: Duration = Duration::from_secs(3600);
const KEPT: usize = 24;
const AT_ONCE: usize = 4;
/// A video that the server had nothing for isn't asked about again for this long.
const AGAIN: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Ahead {
    busy: Vec<(String, Fetch<Details>)>,
    known: Vec<(String, Instant, Details)>,
    over: Option<(String, Instant)>,
    nothing: Vec<(String, Instant)>,
}

fn playable(d: &Details) -> bool {
    !d.qualities.is_empty() || d.hls.is_some() || d.dash.is_some()
}

impl Ahead {
    /// Asks about a video, unless that is known or on its way.
    pub fn ask(&mut self, ctx: &Context, api: &Api, id: &str, through_server: bool) {
        if !crate::util::is_id(id)
            || crate::downloads::local_path(id).is_some()
            || self.busy.iter().any(|b| b.0 == id)
            || self.known(id).is_some()
            || self
                .nothing
                .iter()
                .any(|n| n.0 == id && n.1.elapsed() < AGAIN)
        {
            return;
        }
        if self.busy.len() >= AT_ONCE {
            self.busy.remove(0);
        }
        let (api, name) = (api.clone(), id.to_string());
        let job = Fetch::run(ctx, move || api.details(&name, through_server));
        self.busy.push((id.into(), job));
    }

    /// Call every frame with the video under the pointer. True once it has rested there.
    pub fn over(&mut self, ctx: &Context, id: Option<&str>, pressed: bool) -> bool {
        let Some(id) = id else {
            self.over = None;
            return false;
        };
        let since = match &self.over {
            Some((o, at)) if o == id => at.elapsed(),
            _ => {
                self.over = Some((id.into(), Instant::now()));
                Duration::ZERO
            }
        };
        if since < REST && !pressed {
            ctx.request_repaint_after(REST - since);
        }
        since >= REST || pressed
    }

    pub fn poll(&mut self) {
        let mut i = 0;
        while i < self.busy.len() {
            match self.busy[i].1.take() {
                Some(r) => {
                    let (id, _) = self.busy.remove(i);
                    if let Some(d) = r.ok().filter(playable) {
                        self.note(id, d);
                    } else {
                        self.nothing.retain(|n| n.0 != id && n.1.elapsed() < AGAIN);
                        self.nothing.push((id, Instant::now()));
                    }
                }
                None => i += 1,
            }
        }
    }

    fn note(&mut self, id: String, d: Details) {
        self.forget(&id);
        self.known.push((id, Instant::now(), d));
        if self.known.len() > KEPT {
            self.known.remove(0);
        }
    }

    pub fn forget(&mut self, id: &str) {
        self.known.retain(|k| k.0 != id);
    }

    /// Everything asked so far was with other settings.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn known(&self, id: &str) -> Option<&Details> {
        self.known
            .iter()
            .find(|k| k.0 == id && k.1.elapsed() < FRESH)
            .map(|k| &k.2)
    }

    /// What there is about a video that is being opened: the answer, or the wait for it.
    pub fn take(&mut self, id: &str) -> Option<Load<Details>> {
        self.poll();
        if let Some(d) = self.known(id) {
            return Some(Load::Ready(d.clone()));
        }
        let i = self.busy.iter().position(|b| b.0 == id)?;
        Some(Load::Busy(self.busy.remove(i).1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Quality;

    fn found(id: &str) -> Details {
        let mut d = Details {
            qualities: vec![Quality::file("x", 360)],
            ..Default::default()
        };
        d.video.id = id.into();
        d
    }

    #[test]
    fn answers_are_kept_and_the_oldest_make_room() {
        let mut a = Ahead::default();
        for i in 0..KEPT + 3 {
            a.note(format!("vid{i:08}"), found(&format!("vid{i:08}")));
        }
        a.note("vid00000005".into(), found("vid00000005"));
        assert_eq!(a.known.len(), KEPT);
        assert!(a.known("vid00000002").is_none());
        assert!(
            matches!(a.take("vid00000005"), Some(Load::Ready(d)) if d.video.id == "vid00000005")
        );
        assert!(a.take("vid99999999").is_none());
    }

    /// The pointer rests on a private video, and the window is drawn again and again.
    #[test]
    fn a_video_the_server_has_nothing_for_is_asked_about_once() {
        let ctx = Context::default();
        let api = Api::with_servers(vec!["http://127.0.0.1:9".into()], "");
        let mut a = Ahead::default();
        let (mut asked, mut after) = (0, 0);
        // Windows takes about two seconds to say that nobody is there.
        let since = Instant::now();
        while after < 50 {
            assert!(since.elapsed() < Duration::from_secs(60), "no answer");
            let before = a.busy.len();
            a.ask(&ctx, &api, "aaaaaaaaaaa", true);
            asked += a.busy.len() - before;
            std::thread::sleep(Duration::from_millis(2));
            a.poll();
            after += usize::from(a.busy.is_empty());
        }
        assert_eq!(asked, 1);
        a.ask(&ctx, &api, "bbbbbbbbbbb", true);
        assert_eq!(a.busy.len(), 1, "another one is");
    }

    #[test]
    fn a_wait_is_handed_over_and_useless_answers_are_not_kept() {
        let ctx = Context::default();
        let mut a = Ahead::default();
        for (id, d) in [
            ("aaaaaaaaaaa", found("aaaaaaaaaaa")),
            ("bbbbbbbbbbb", Details::default()),
        ] {
            a.busy.push((id.into(), Fetch::run(&ctx, move || Ok(d))));
        }
        while !a.busy.is_empty() {
            a.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(a.known("aaaaaaaaaaa").is_some() && a.known("bbbbbbbbbbb").is_none());
        a.busy
            .push(("ccccccccccc".into(), Fetch::run(&ctx, || Err("no".into()))));
        assert!(a.busy.len() == 1);
    }

    #[test]
    fn passing_over_a_video_is_not_interest() {
        let ctx = Context::default();
        let mut a = Ahead::default();
        assert!(!a.over(&ctx, Some("a"), false));
        assert!(!a.over(&ctx, Some("b"), false));
        assert!(a.over(&ctx, Some("b"), true));
        std::thread::sleep(REST);
        assert!(a.over(&ctx, Some("b"), false));
        assert!(!a.over(&ctx, None, true));
    }
}
