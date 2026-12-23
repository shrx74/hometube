//! DeArrow: opt-in crowdsourced cleaner titles and non-clickbait thumbnails using
//! the same privacy-preserving 4-hex-char SHA-256 hash prefix lookup as SponsorBlock.

use crate::api::{Api, Fetch};
use eframe::egui::Context;
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const THUMB_CDN: &str = "https://dearrow-thumb.ajay.app/api/v1/getThumbnail";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Branding {
    pub title: Option<String>,
    pub thumbnail_time: Option<f64>,
    pub original_thumbnail: bool,
}

impl Branding {
    pub fn display_title(&self, title_case_fmt: bool) -> Option<String> {
        let raw = self.title.as_deref()?;
        if title_case_fmt {
            Some(format_title_case(raw))
        } else {
            Some(clean_casing_markers(raw))
        }
    }

    /// Returns candidate DeArrow thumbnail URLs using a custom thumbnail endpoint base URL.
    pub fn thumbnail_urls_with_base(&self, video_id: &str, base: &str) -> Vec<String> {
        if self.original_thumbnail || video_id.is_empty() {
            return Vec::new();
        }
        let base = base.trim_end_matches('/');
        let mut out = Vec::new();
        if let Some(t) = self.thumbnail_time {
            out.push(format!("{base}?videoID={video_id}&time={t:.2}"));
        }
        out.push(format!("{base}?videoID={video_id}"));
        out
    }

    /// Returns candidate DeArrow thumbnail URLs (specific timestamp first, then DeArrow auto-frame).
    pub fn thumbnail_urls(&self, video_id: &str) -> Vec<String> {
        self.thumbnail_urls_with_base(video_id, THUMB_CDN)
    }
}

/// Removes DeArrow's `>` verbatim-casing prefix (e.g. `>iPhone` -> `iPhone`).
fn clean_casing_markers(s: &str) -> String {
    s.split_whitespace()
        .map(|w| w.strip_prefix('>').unwrap_or(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Cleans an ALL-CAPS clickbait original title when DeArrow has no crowdsourced title yet.
pub fn maybe_clean_original_title(title: &str) -> Option<String> {
    let letters: Vec<char> = title.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() < 8 {
        return None;
    }
    let uppers = letters.iter().filter(|c| c.is_uppercase()).count();
    if uppers * 100 / letters.len() >= 60 {
        Some(title_case(title, true))
    } else {
        None
    }
}

/// Whether an entry stands for what the video itself has.
fn original(entry: &Value) -> bool {
    entry["original"].as_bool().unwrap_or(false)
}

/// The entry people like best among those that `fit`. A locked one was settled by a moderator, so
/// votes don't count against it.
fn favourite(entries: &Value, fit: impl Fn(&Value) -> bool) -> Option<&Value> {
    let rank = |t: &Value| {
        (
            t["locked"].as_bool().unwrap_or(false),
            t["votes"].as_i64().unwrap_or(0),
        )
    };
    entries
        .as_array()?
        .iter()
        .filter(|t| fit(t) && (rank(t).0 || rank(t).1 >= 0))
        .max_by_key(|t| rank(t))
}

/// Parses a DeArrow `/api/branding/{prefix}` JSON response for a specific `video_id`.
pub fn parse_branding(v: &Value, video_id: &str) -> Option<Branding> {
    let entry = v.get(video_id)?;
    let title = favourite(&entry["titles"], |t| !original(t))
        .and_then(|t| t["title"].as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let (mut thumbnail_time, original_thumbnail) = favourite(&entry["thumbnails"], |_| true)
        .map(|t| (t["timestamp"].as_f64(), original(t)))
        .unwrap_or((None, false));

    // Fall back to DeArrow's `randomTime * videoDuration` when no community thumbnail exists.
    if thumbnail_time.is_none() && !original_thumbnail {
        if let (Some(rt), Some(dur)) = (
            entry["randomTime"].as_f64(),
            entry["videoDuration"].as_f64(),
        ) {
            if rt > 0.0 && dur > 1.0 {
                thumbnail_time = Some((rt * dur).clamp(0.5, dur - 0.5));
            }
        }
    }

    if title.is_none() && thumbnail_time.is_none() && !original_thumbnail {
        return None;
    }
    Some(Branding {
        title,
        thumbnail_time,
        original_thumbnail,
    })
}

/// Formats a title into clean title case while preserving `>verbatim` words, acronyms (`API`, `4K`),
/// and keeping short connector words lowercase in the middle of a title.
pub fn format_title_case(s: &str) -> String {
    title_case(s, false)
}

/// `shouted`: capitals say nothing about a word, as all of the title is in them. Only what can't
/// be read aloud, like "TV" or "PS5", is taken for a short name then.
fn title_case(s: &str, shouted: bool) -> String {
    const MINOR: [&str; 16] = [
        "a", "an", "and", "as", "at", "but", "by", "for", "in", "nor", "of", "on", "or", "the",
        "to", "with",
    ];
    let words: Vec<&str> = s.split_whitespace().collect();
    let len = words.len();
    let mut out = Vec::with_capacity(len);
    for (i, w) in words.into_iter().enumerate() {
        if let Some(verbatim) = w.strip_prefix('>') {
            out.push(verbatim.to_string());
            continue;
        }
        let letters: Vec<char> = w.chars().filter(|c| c.is_alphabetic()).collect();
        let has_digit = w.chars().any(|c| c.is_ascii_digit());
        let is_short_acronym = !letters.is_empty()
            && letters.len() <= 4
            && (letters.len() >= 2 || has_digit)
            && letters.iter().all(|c| c.is_uppercase())
            && (!shouted || has_digit || !letters.iter().any(|c| "AEIOUY".contains(*c)));
        let has_mixed_case =
            w.chars().any(|c| c.is_lowercase()) && w.chars().skip(1).any(|c| c.is_uppercase());
        if is_short_acronym || has_mixed_case {
            out.push(w.to_string());
            continue;
        }
        let lower = w.to_lowercase();
        if i > 0 && i + 1 < len && MINOR.contains(&lower.as_str()) {
            out.push(lower);
        } else {
            let mut chars = lower.chars();
            let cap = match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            };
            out.push(cap);
        }
    }
    out.join(" ")
}

/// Fetches DeArrow branding for a single video using its 4-hex-char SHA-256 hash prefix.
pub fn fetch_branding(api: &Api, server: &str, video_id: &str) -> Result<Option<Branding>, String> {
    let url = format!(
        "{}/api/branding/{}",
        crate::sponsor::address(server),
        crate::sponsor::hash_start(video_id)
    );
    let text = api.outside(&url)?;
    if text.trim().is_empty() {
        return Ok(None);
    }
    let val: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(parse_branding(&val, video_id))
}

/// Live connectivity test against a well-known video (`dQw4w9WgXcQ`) for the Settings UI.
pub fn test_connection(api: &Api, server: &str) -> Result<String, String> {
    match fetch_branding(api, server, "dQw4w9WgXcQ")? {
        Some(b) => {
            let t = b.display_title(false).unwrap_or_else(|| "Connected".into());
            Ok(format!("DeArrow is working (sample: \"{t}\")"))
        }
        None => Ok("Connected to DeArrow server (no entry returned for sample)".into()),
    }
}

enum CacheEntry {
    Ready(Option<Branding>),
    Failed(Instant),
}

/// Non-blocking in-memory DeArrow cache for the UI.
#[derive(Default)]
pub struct DeArrowCache {
    entries: HashMap<String, CacheEntry>,
    pending: HashMap<String, Fetch<Option<Branding>>>,
}

impl DeArrowCache {
    pub fn tick(&mut self) {
        let mut done = Vec::new();
        for (id, fetch) in &self.pending {
            if let Some(res) = fetch.take() {
                done.push((id.clone(), res));
            }
        }
        for (id, res) in done {
            self.pending.remove(&id);
            match res {
                Ok(branding) => {
                    self.entries.insert(id, CacheEntry::Ready(branding));
                }
                Err(_) => {
                    self.entries.insert(id, CacheEntry::Failed(Instant::now()));
                }
            }
        }
    }

    pub fn get(
        &mut self,
        ctx: &Context,
        api: &Api,
        server: &str,
        video_id: &str,
    ) -> Option<&Branding> {
        if video_id.is_empty() || video_id.starts_with(crate::downloads::FILE) {
            return None;
        }
        match self.entries.get(video_id) {
            Some(CacheEntry::Ready(b)) => return b.as_ref(),
            Some(CacheEntry::Failed(at)) if at.elapsed() < Duration::from_secs(30) => return None,
            _ => {}
        }
        if !self.pending.contains_key(video_id) && self.pending.len() < 16 {
            let api = api.clone();
            let server = server.to_string();
            let id = video_id.to_string();
            self.pending.insert(
                id.clone(),
                Fetch::run(ctx, move || fetch_branding(&api, &server, &id)),
            );
        }
        None
    }

    /// Returns `(checked_count, improved_count)` for status display in Settings.
    pub fn stats(&self) -> (usize, usize) {
        let mut checked = 0;
        let mut improved = 0;
        for e in self.entries.values() {
            if let CacheEntry::Ready(opt) = e {
                checked += 1;
                if let Some(b) = opt {
                    if b.title.is_some() || (!b.original_thumbnail && b.thumbnail_time.is_some()) {
                        improved += 1;
                    }
                }
            }
        }
        (checked, improved)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.pending.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dearrow_branding_response() {
        let payload = serde_json::json!({
            "vid12345678": {
                "titles": [
                    {"title": "Old Clickbait", "original": true, "votes": 10, "locked": false},
                    {"title": "building a quiet >iMac for 4K editing", "original": false, "votes": 5, "locked": false},
                    {"title": "Low votes", "original": false, "votes": -2, "locked": false}
                ],
                "thumbnails": [
                    {"timestamp": 42.5, "original": false, "votes": 3, "locked": false}
                ]
            }
        });
        let b = parse_branding(&payload, "vid12345678").unwrap();
        assert_eq!(
            b.display_title(false).as_deref(),
            Some("building a quiet iMac for 4K editing")
        );
        assert_eq!(
            b.display_title(true).as_deref(),
            Some("Building a Quiet iMac for 4K Editing")
        );
        assert_eq!(b.thumbnail_time, Some(42.5));
        let urls = b.thumbnail_urls("vid12345678");
        assert!(urls[0].contains("videoID=vid12345678&time=42.50"));
        assert!(urls[1].ends_with("videoID=vid12345678"));
    }

    #[test]
    fn uses_random_time_and_respects_original_thumbnail() {
        let rand_payload = serde_json::json!({
            "rnd12345678": {
                "titles": [],
                "thumbnails": [],
                "randomTime": 0.5,
                "videoDuration": 200
            }
        });
        let b = parse_branding(&rand_payload, "rnd12345678").unwrap();
        assert_eq!(b.thumbnail_time, Some(100.0));
        assert!(!b.thumbnail_urls("rnd12345678").is_empty());

        let orig_payload = serde_json::json!({
            "abc12345678": {
                "titles": [],
                "thumbnails": [
                    {"timestamp": null, "original": true, "votes": 4, "locked": true}
                ]
            }
        });
        let b2 = parse_branding(&orig_payload, "abc12345678").unwrap();
        assert!(b2.original_thumbnail);
        assert!(b2.thumbnail_urls("abc12345678").is_empty());

        assert_eq!(
            maybe_clean_original_title("I BUILT A MASSIVE PC!!").as_deref(),
            Some("I Built a Massive PC!!")
        );
    }

    fn entry(name: &str, votes: i64, locked: bool, original: bool) -> Value {
        serde_json::json!({"title": name, "votes": votes, "locked": locked, "original": original})
    }

    fn title_from(titles: Vec<Value>) -> Option<String> {
        parse_branding(&serde_json::json!({"a": {"titles": titles}}), "a")?.title
    }

    #[test]
    fn a_locked_title_beats_votes_and_a_disliked_one_never_shows() {
        let liked = entry("Liked", 50, false, false);
        let locked = entry("Locked", -3, true, false);
        let disliked = entry("Disliked", -1, false, false);
        let own = entry("Own", 900, true, true);
        let all = vec![locked, liked.clone(), own.clone()];
        assert_eq!(title_from(all).as_deref(), Some("Locked"));
        let some = vec![liked, disliked.clone(), own.clone()];
        assert_eq!(title_from(some).as_deref(), Some("Liked"));
        assert_eq!(title_from(vec![disliked, own]), None);
    }

    #[test]
    fn an_empty_title_counts_as_none() {
        assert_eq!(title_from(vec![entry("  ", 5, false, false)]), None);
    }

    #[test]
    fn a_picked_moment_stays_inside_the_video() {
        let at = |part: f64, length: f64| {
            let v = serde_json::json!({"a": {"randomTime": part, "videoDuration": length}});
            parse_branding(&v, "a").and_then(|b| b.thumbnail_time)
        };
        assert_eq!(at(0.5, 100.0), Some(50.0));
        assert_eq!(at(1.0, 100.0), Some(99.5));
        assert_eq!(at(7.0, 100.0), Some(99.5));
        assert_eq!(at(0.001, 100.0), Some(0.5));
        assert_eq!(at(0.5, 1.0), None);
        assert_eq!(at(-0.5, 100.0), None);
    }

    #[test]
    fn title_case_keeps_names_and_short_words() {
        for (from, to) in [
            ("the end of the world", "The End of the World"),
            ("what is it for", "What Is It For"),
            ("a 4K TV with HDMI", "A 4K TV with HDMI"),
            ("my >eBay story", "My eBay Story"),
            ("  élan   vital ", "Élan Vital"),
            ("", ""),
        ] {
            assert_eq!(format_title_case(from), to);
        }
    }

    #[test]
    fn only_titles_that_shout_are_calmed_down() {
        assert_eq!(maybe_clean_original_title("Building a cabin"), None);
        assert_eq!(maybe_clean_original_title("NASA TV"), None);
        assert_eq!(
            maybe_clean_original_title("ABSOLUTELY MASSIVE CABIN").as_deref(),
            Some("Absolutely Massive Cabin")
        );
        for (from, to) in [
            (
                "THIS IS THE END OF OUR CABIN",
                "This Is the End of Our Cabin",
            ),
            ("I BOUGHT A TV AND A PS5!", "I Bought a TV and a PS5!"),
        ] {
            assert_eq!(maybe_clean_original_title(from).as_deref(), Some(to));
        }
    }

    /// A server that isn't there, in case something is asked after all.
    fn nobody() -> Api {
        Api::with_servers(vec!["http://127.0.0.1:9".into()], "")
    }

    #[test]
    fn files_and_nameless_videos_are_never_asked_about() {
        let mut cache = DeArrowCache::default();
        let (ctx, api) = (Context::default(), nobody());
        let file = format!("{}/home/me/secret.mp4", crate::downloads::FILE);
        for id in ["", &file] {
            assert!(cache.get(&ctx, &api, "http://127.0.0.1:9", id).is_none());
        }
        assert!(cache.pending.is_empty());
    }

    #[test]
    fn an_answer_is_kept_and_a_failure_waits_before_the_next_try() {
        let mut cache = DeArrowCache::default();
        let (ctx, api) = (Context::default(), nobody());
        let known = Branding {
            title: Some("Calm".into()),
            ..Default::default()
        };
        cache
            .entries
            .insert("known".into(), CacheEntry::Ready(Some(known)));
        cache.entries.insert("none".into(), CacheEntry::Ready(None));
        cache
            .entries
            .insert("bad".into(), CacheEntry::Failed(Instant::now()));
        let title = |c: &mut DeArrowCache, id| {
            let b = c.get(&ctx, &api, "http://127.0.0.1:9", id);
            b.and_then(|b| b.title.clone())
        };
        assert_eq!(title(&mut cache, "known").as_deref(), Some("Calm"));
        assert_eq!(title(&mut cache, "none"), None);
        assert_eq!(title(&mut cache, "bad"), None);
        assert!(cache.pending.is_empty());
        assert_eq!(cache.stats(), (2, 1));
    }
}
