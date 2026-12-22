//! Inline muted hover video previews powered by a lightweight software libmpv instance.

use crate::ahead::Ahead;
use crate::api::{is_http_url, Details, Video};
use crate::mpv::Player;
use eframe::egui;
use std::path::Path;
use std::time::{Duration, Instant};

const HOVER_DELAY: f64 = 0.55;

pub struct HoverPreview {
    disabled_for_shots: bool,
    engine: Option<Player>,
    engine_failed: bool,
    proxy: String,
    seen: Option<Video>,
    hover_id: Option<String>,
    hover_since: Option<Instant>,
    active_id: Option<String>,
    started: bool,
    tex: Option<egui::TextureHandle>,
}

impl HoverPreview {
    pub fn new(disabled_for_shots: bool) -> Self {
        Self {
            disabled_for_shots,
            engine: None,
            engine_failed: false,
            proxy: String::new(),
            seen: None,
            hover_id: None,
            hover_since: None,
            active_id: None,
            started: false,
            tex: None,
        }
    }

    pub fn begin_frame(&mut self) {
        self.seen = None;
    }

    pub fn note_hover(&mut self, v: &Video) {
        if v.upcoming || v.live {
            return;
        }
        self.seen = Some(v.clone());
    }

    /// The video under the pointer in this frame.
    pub fn pointed_at(&self) -> Option<&Video> {
        self.seen.as_ref()
    }

    pub fn set_proxy(&mut self, proxy: &str) {
        let trimmed = proxy.trim();
        self.proxy = trimmed.to_string();
        if let Some(e) = &self.engine {
            e.set_proxy(trimmed);
        }
    }

    pub fn stop(&mut self) {
        if self.forget() {
            if let Some(e) = &self.engine {
                e.stop();
            }
        }
    }

    /// True when the engine has to be told. `tick` asks in every frame, and the engine answers
    /// by asking for a new frame, so telling it each time would keep the app drawing for ever.
    fn forget(&mut self) -> bool {
        self.active_id = None;
        self.tex = None;
        std::mem::take(&mut self.started)
    }

    pub fn shutdown(&mut self) {
        self.stop();
        self.engine = None;
    }

    pub fn pick_preview_stream(
        d: &Details,
        through_server: bool,
        server_base: &str,
    ) -> Option<String> {
        let candidates: Vec<(&str, i64, bool)> = d
            .qualities
            .iter()
            .map(|q| (q.url.as_str(), q.height, q.has_audio))
            .collect();
        pick_stream_from(&candidates, through_server, server_base)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        ctx: &egui::Context,
        enabled: bool,
        blocked: bool,
        ahead: &Ahead,
        server: &str,
        through_server: bool,
        download_root: &Path,
    ) {
        if !enabled || blocked || self.disabled_for_shots || self.engine_failed {
            self.hover_id = None;
            self.hover_since = None;
            self.stop();
            return;
        }

        let Some(v) = self.seen.clone() else {
            self.hover_id = None;
            self.hover_since = None;
            self.stop();
            return;
        };

        if self.hover_id.as_deref() != Some(v.id.as_str()) {
            self.stop();
            self.hover_id = Some(v.id.clone());
            self.hover_since = Some(Instant::now());
        }

        let elapsed = self
            .hover_since
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        if elapsed >= HOVER_DELAY && self.active_id.as_deref() != Some(v.id.as_str()) {
            self.active_id = Some(v.id.clone());
            if self.engine.is_none() {
                match Player::new_preview(ctx) {
                    Ok(e) => {
                        if !self.proxy.is_empty() {
                            e.set_proxy(&self.proxy);
                        }
                        self.engine = Some(e);
                    }
                    Err(_) => {
                        self.engine_failed = true;
                        return;
                    }
                }
            }

            if let Some(p) = crate::downloads::local_path(&v.id) {
                if let Some(canon) = crate::downloads::path_inside(download_root, p) {
                    if !crate::downloads::is_audio(&canon) {
                        if let Some(e) = &self.engine {
                            e.load_file(&canon, 0.0, false);
                            self.started = true;
                        }
                    }
                }
            }
        }
        // The answer about it was asked for when the pointer came, and may be here by now.
        if !self.started && self.active_id.as_deref() == Some(v.id.as_str()) {
            let url = ahead
                .known(&v.id)
                .and_then(|d| Self::pick_preview_stream(d, through_server, server));
            if let (Some(url), Some(e)) = (url, &self.engine) {
                e.load(&url, None, 0.0, false);
                self.started = true;
            }
        }

        if self.started {
            if let Some(e) = &mut self.engine {
                if let Some(frame) = e.new_frame() {
                    match (frame, &mut self.tex) {
                        (Some(img), Some(t)) => t.set(img, egui::TextureOptions::LINEAR),
                        (Some(img), none) => {
                            *none = Some(ctx.load_texture(
                                "hover_preview",
                                img,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                        (None, t) => *t = None,
                    }
                }
                if e.status().loaded || self.tex.is_some() {
                    ctx.request_repaint_after(Duration::from_millis(33));
                }
            }
        } else if self.hover_id.is_some() {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    pub fn active_frame(&self, id: &str) -> Option<(&egui::TextureHandle, f64, f64)> {
        if self.started && self.active_id.as_deref() == Some(id) {
            self.tex.as_ref().map(|t| {
                let s = self.engine.as_ref().map(|e| e.status()).unwrap_or_default();
                (t, s.pos, s.dur)
            })
        } else {
            None
        }
    }
}

fn matches_server_base(url: &str, server_base: &str) -> bool {
    if !url.starts_with(server_base) {
        return false;
    }
    if server_base.ends_with('/') {
        return true;
    }
    matches!(
        url.as_bytes().get(server_base.len()).copied(),
        None | Some(b'/') | Some(b'?')
    )
}

fn pick_stream_from(
    qualities: &[(&str, i64, bool)],
    through_server: bool,
    server_base: &str,
) -> Option<String> {
    let base = server_base.trim();
    let allowed: Vec<(&str, i64, bool)> = qualities
        .iter()
        .copied()
        .filter(|(url, _, _)| {
            is_http_url(url)
                && (!through_server || base.is_empty() || matches_server_base(url, base))
        })
        .collect();

    if let Some((url, _, _)) = allowed
        .iter()
        .rev()
        .copied()
        .filter(|(_, h, has_audio)| *h <= 360 && !has_audio)
        .max_by_key(|(_, h, _)| *h)
    {
        return Some(url.to_string());
    }
    if let Some((url, _, _)) = allowed
        .iter()
        .rev()
        .copied()
        .filter(|(_, h, _)| *h <= 360)
        .max_by_key(|(_, h, _)| *h)
    {
        return Some(url.to_string());
    }
    allowed
        .iter()
        .rev()
        .copied()
        .min_by_key(|(_, h, _)| *h)
        .map(|(url, _, _)| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Quality;

    fn details_with(items: Vec<Quality>) -> Details {
        Details {
            qualities: items,
            ..Default::default()
        }
    }

    #[test]
    fn pick_preview_stream_prefers_adaptive_360p_or_lower() {
        let streams = [
            ("http://127.0.0.1:28473/v1080", 1080, false),
            ("http://127.0.0.1:28473/v360_mux", 360, true),
            ("http://127.0.0.1:28473/v240_vid", 240, false),
            ("http://127.0.0.1:28473/v360_vid", 360, false),
            ("http://127.0.0.1:28473/v144_vid", 144, false),
        ];
        assert_eq!(
            pick_stream_from(&streams, false, "").as_deref(),
            Some("http://127.0.0.1:28473/v360_vid")
        );

        let no_360_adaptive = [
            ("http://127.0.0.1:28473/v720", 720, false),
            ("http://127.0.0.1:28473/v360_mux", 360, true),
            ("http://127.0.0.1:28473/v240_vid", 240, false),
        ];
        assert_eq!(
            pick_stream_from(&no_360_adaptive, false, "").as_deref(),
            Some("http://127.0.0.1:28473/v240_vid")
        );

        let only_hd = [
            ("http://127.0.0.1:28473/v1080", 1080, false),
            ("http://127.0.0.1:28473/v720", 720, false),
        ];
        assert_eq!(
            pick_stream_from(&only_hd, false, "").as_deref(),
            Some("http://127.0.0.1:28473/v720")
        );
    }

    #[test]
    fn pick_preview_stream_enforces_server_base_when_through_server() {
        let base = "http://127.0.0.1:28473";
        let direct = details_with(vec![
            Quality::file("https://rr1.googlevideo.com/videoplayback?itag=18", 360),
            Quality::file("http://127.0.0.1:28473.evil.example/video", 360),
        ]);
        assert_eq!(HoverPreview::pick_preview_stream(&direct, true, base), None);
        assert_eq!(
            HoverPreview::pick_preview_stream(&direct, false, base).as_deref(),
            Some("https://rr1.googlevideo.com/videoplayback?itag=18")
        );

        let mixed = details_with(vec![
            Quality::file("https://rr1.googlevideo.com/videoplayback?itag=18", 360),
            Quality::file("http://127.0.0.1:28473/videoplayback?itag=18", 240),
        ]);
        assert_eq!(
            HoverPreview::pick_preview_stream(&mixed, true, base).as_deref(),
            Some("http://127.0.0.1:28473/videoplayback?itag=18")
        );
    }

    #[test]
    fn the_engine_is_told_to_stop_only_once() {
        let mut p = HoverPreview::new(false);
        p.started = true;
        assert!(p.forget());
        assert!(!p.forget());
    }

    #[test]
    #[ignore = "Requires libmpv"]
    fn nothing_is_drawn_once_the_pointer_has_left() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let ctx = egui::Context::default();
        let asked = std::sync::Arc::new(AtomicU64::new(0));
        let count = asked.clone();
        ctx.set_request_repaint_callback(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let mut p = HoverPreview::new(false);
        p.engine = Some(Player::new_preview(&ctx).unwrap());
        // As after a preview that was looked at.
        p.started = true;
        let mut late = 0;
        for i in 0..90 {
            // A few, so that egui itself has nothing left to do.
            for _ in 0..4 {
                ctx.run_ui(Default::default(), |_| {})
                    .textures_delta
                    .clear();
            }
            asked.store(0, Ordering::SeqCst);
            p.begin_frame();
            p.tick(
                &ctx,
                true,
                false,
                &Ahead::default(),
                "",
                false,
                Path::new(""),
            );
            std::thread::sleep(Duration::from_millis(16));
            if i >= 40 {
                late += asked.load(Ordering::SeqCst);
            }
        }
        assert_eq!(late, 0, "frames asked for in 50 frames of rest");
    }

    #[test]
    fn pick_preview_stream_rejects_non_http_urls() {
        let d = details_with(vec![
            Quality::file("file:///etc/passwd", 360),
            Quality::file("edl://%10%foo", 240),
            Quality::file("javascript:alert(1)", 144),
        ]);
        assert_eq!(HoverPreview::pick_preview_stream(&d, false, ""), None);
    }
}
