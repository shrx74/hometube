//! Reading what yt-dlp says.

use super::tools::{find_program, quiet};
use crate::api::{Details, Quality, Video};
use serde_json::Value;
use std::collections::HashSet;
use std::process::Stdio;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stream {
    pub id: String,
    pub label: String,
    /// What to ask yt-dlp for.
    pub pick: String,
    pub audio: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub title: String,
    pub author: String,
    pub length: i64,
    /// Heights on offer, tallest first, with the likely size of the whole file.
    pub heights: Vec<(i64, u64)>,
    pub audio_size: u64,
    pub streams: Vec<Stream>,
    pub langs: Vec<String>,
}

fn size_of_format(f: &Value) -> u64 {
    f["filesize"]
        .as_f64()
        .or(f["filesize_approx"].as_f64())
        .unwrap_or(0.0) as u64
}

/// The "p" of a picture: its shorter side, so upright videos count like lying ones.
pub(super) fn lines_of(v: &Value) -> Option<i64> {
    let h = v["height"].as_i64().filter(|h| *h > 0)?;
    Some(
        v["width"]
            .as_i64()
            .filter(|w| *w > 0)
            .map_or(h, |w| w.min(h)),
    )
}

pub fn read_probe(v: &Value) -> Probe {
    let none = Vec::new();
    let all = v["formats"].as_array().unwrap_or(&none);
    let has = |f: &Value, k: &str| f[k].as_str().is_some_and(|c| c != "none");
    // The plain files; the streamed twins of the same pictures only add noise.
    let plain = |f: &&Value| {
        f["protocol"]
            .as_str()
            .is_some_and(|p| p.starts_with("http"))
    };
    let short = |f: &Value, k: &str| {
        f[k].as_str()
            .unwrap_or("")
            .split('.')
            .next()
            .unwrap_or("")
            .to_string()
    };
    let audio_size = all
        .iter()
        .filter(plain)
        .filter(|f| has(f, "acodec") && !has(f, "vcodec"))
        .map(size_of_format)
        .max()
        .unwrap_or(0);
    let mut heights: Vec<(i64, u64)> = Vec::new();
    for f in all.iter().filter(|f| has(f, "vcodec")) {
        let Some(h) = lines_of(f) else { continue };
        let size = match size_of_format(f) {
            0 => 0,
            s if has(f, "acodec") => s,
            s => s.saturating_add(audio_size),
        };
        match heights.iter_mut().find(|x| x.0 == h) {
            Some(x) => x.1 = x.1.max(size),
            None => heights.push((h, size)),
        }
    }
    heights.sort_by_key(|h| std::cmp::Reverse(h.0));
    let mut streams: Vec<(i64, Stream)> = all
        .iter()
        .filter(plain)
        .filter(|f| has(f, "vcodec") || has(f, "acodec"))
        .map(|f| {
            let id = f["format_id"].as_str().unwrap_or("").to_string();
            let audio = !has(f, "vcodec");
            let mut parts = Vec::new();
            if audio {
                parts.push(format!("{:.0} kbps", f["tbr"].as_f64().unwrap_or(0.0)));
                parts.push(short(f, "acodec"));
                if let Some(l) = f["language"].as_str() {
                    parts.push(l.into());
                }
            } else {
                let fps = f["fps"].as_f64().unwrap_or(0.0);
                parts.push(format!("{}p{fps:.0}", lines_of(f).unwrap_or(0)));
                parts.push(short(f, "vcodec"));
                if has(f, "acodec") {
                    parts.push("with sound".into());
                }
                if let Some(d) = f["dynamic_range"].as_str().filter(|d| *d != "SDR") {
                    parts.push(d.into());
                }
            }
            parts.push(f["ext"].as_str().unwrap_or("").into());
            let size = size_of_format(f);
            if size > 0 {
                parts.push(bytes_text(size));
            }
            let pick = if audio || has(f, "acodec") {
                id.clone()
            } else {
                format!("{id}+ba/{id}")
            };
            let order = f["height"]
                .as_i64()
                .unwrap_or(0)
                .saturating_mul(100_000)
                .saturating_add(f["tbr"].as_f64().unwrap_or(0.0) as i64);
            (
                order,
                Stream {
                    label: parts.join(" · "),
                    id,
                    pick,
                    audio,
                },
            )
        })
        .collect();
    streams.sort_by_key(|s| std::cmp::Reverse(s.0));
    let mut langs: Vec<String> = v["subtitles"]
        .as_object()
        .map(|m| m.keys().filter(|k| *k != "live_chat").cloned().collect())
        .unwrap_or_default();
    langs.sort();
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Probe {
        title: s("title"),
        author: s("channel"),
        length: v["duration"].as_f64().unwrap_or(0.0) as i64,
        heights,
        audio_size,
        streams: streams.into_iter().map(|s| s.1).collect(),
        langs,
    }
}

pub fn bytes_text(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.2} GB", n / 1e9)
    } else if n >= 1e8 {
        format!("{:.0} MB", n / 1e6)
    } else if n >= 1e6 {
        format!("{:.1} MB", n / 1e6)
    } else {
        format!("{:.0} KB", (n / 1e3).ceil())
    }
}

/// yt-dlp's last words, in words that help.
pub(super) fn friendly(err: &str) -> String {
    let low = err.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| low.contains(w));
    if has(&["confirm your age", "not a bot", "age-restricted"]) {
        return "YouTube wants a signed-in viewer for this one. In Settings, Downloads, choose the browser you're signed in with.".into();
    }
    if has(&["members-only", "join this channel"]) {
        return "This video is only for the channel's members.".into();
    }
    if has(&["private video"]) {
        return "This video is private.".into();
    }
    if has(&["no space left", "disk quota"]) {
        return "The disk is full. Make some room, then try again.".into();
    }
    if has(&["permission denied", "read-only file system"]) {
        return "The download folder can't be written to. Choose another one in Settings.".into();
    }
    if has(&[
        "getaddrinfo",
        "name resolution",
        "name or service not known",
        "network is unreachable",
        "timed out",
        "connection refused",
    ]) {
        return "The internet couldn't be reached. Check the connection, then try again.".into();
    }
    if has(&["requested format is not available"]) {
        return "The chosen quality isn't available for this video. Pick another one.".into();
    }
    if has(&["cookies database", "could not copy", "failed to decrypt"]) {
        return "The browser's sign-in couldn't be read. Choose another browser in Settings, Downloads.".into();
    }
    if has(&["http error 403", "http error 429"]) {
        return "YouTube refused the download for now. Wait a little, then try again.".into();
    }
    // yt-dlp stops in one of several ways when a piece is missing.
    if has(&["unable to continue", "giving up after", ".part-frag"]) {
        return PIECE_MISSING.into();
    }
    let line = err.trim().trim_start_matches("ERROR:").trim();
    let line = match line.strip_prefix("[youtube]") {
        Some(rest) => rest.split_once(": ").map(|x| x.1).unwrap_or(rest).trim(),
        None => line,
    };
    if line.is_empty() {
        "The download stopped without saying why. Try again.".into()
    } else {
        line.chars().take(220).collect()
    }
}

pub(super) const PIECE_MISSING: &str =
    "A piece of this video couldn't be had, so it wasn't saved. Try again later.";

/// Whether ffmpeg left out a piece. It fetches parts of videos and some livestreams, and goes on
/// without what it can't have as if all were well, except for a line among many.
pub(super) fn left_out(said: &str, tries_again: impl FnOnce() -> bool) -> bool {
    said.contains("failed too many times, skipping")
        || said.contains("Failed to open fragment of playlist")
        // Newer ones say this at every try, older ones only try once.
        || said
            .lines()
            .any(|l| l.contains("Failed to open segment ") && l.contains(" of playlist "))
            && !tries_again()
}

pub(super) fn ffmpeg_tries_again() -> bool {
    let Some(ffmpeg) = find_program("ffmpeg") else {
        return false;
    };
    let help = quiet(ffmpeg)
        .args(["-hide_banner", "-h", "demuxer=hls"])
        .stdin(Stdio::null())
        .output();
    help.is_ok_and(|h| String::from_utf8_lossy(&h.stdout).contains("seg_max_retry"))
}

pub(super) fn stage_name(post: &str) -> &'static str {
    match post {
        "Merger" => "Joining picture and sound…",
        "ExtractAudio" | "FFmpegExtractAudio" => "Converting the audio…",
        "VideoRemuxer" | "VideoConvertor" => "Converting the file…",
        "ModifyChapters" | "SponsorBlock" => "Handling sponsor segments…",
        "EmbedThumbnail" | "ThumbnailsConvertor" => "Adding the cover…",
        "EmbedSubtitle" | "SubtitlesConvertor" => "Adding subtitles…",
        _ => "Finishing…",
    }
}

pub(super) fn last_error(all: &str) -> &str {
    all.lines()
        .rev()
        .find(|l| l.starts_with("ERROR") && !l.contains("Interrupted"))
        .unwrap_or("")
}

fn make_quality(label: String, height: i64, fps: i64, url: String, has_audio: bool) -> Quality {
    let mut q = Quality::file(&url, height);
    q.label = label;
    q.fps = fps;
    q.has_audio = has_audio;
    q
}

fn quality_label(height: i64, fps: i64) -> String {
    if fps > 30 {
        format!("{height}p{fps}")
    } else {
        format!("{height}p")
    }
}

/// Pure parser converting a `yt-dlp -J` JSON payload into `crate::api::Details`.
/// Strictly filters all stream URLs through `crate::api::is_http_url`.
pub fn parse_ytdlp_details(v: &Value, fallback_id: &str) -> Result<Details, String> {
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let num = |k: &str| v[k].as_i64().or_else(|| v[k].as_f64().map(|n| n as i64));
    let id = {
        let raw = text("id");
        if raw.is_empty() {
            fallback_id.to_string()
        } else {
            raw
        }
    };
    if !crate::util::is_id(&id) {
        return Err("That doesn't look like a valid video ID.".into());
    }
    let title = text("title");
    let author = {
        let ch = text("channel");
        if ch.is_empty() {
            text("uploader")
        } else {
            ch
        }
    };
    let author_id = {
        let cid = text("channel_id");
        if cid.is_empty() {
            text("uploader_id")
        } else {
            cid
        }
    };
    let verified = v["channel_is_verified"].as_bool().unwrap_or(false);
    let length = num("duration").unwrap_or(0);
    let live_status = v["live_status"].as_str().unwrap_or("");
    let live = v["is_live"].as_bool().unwrap_or(false) || live_status == "is_live";
    let upcoming = live_status == "is_upcoming";
    let views = if live {
        num("concurrent_view_count").or_else(|| num("view_count"))
    } else {
        num("view_count")
    };
    let published = num("timestamp")
        .or_else(|| num("release_timestamp"))
        .unwrap_or(0);
    let desc = text("description");
    let likes = num("like_count").unwrap_or(0);
    let sub_text = num("channel_follower_count")
        .filter(|n| *n > 0)
        .map(|n| format!("{} subscribers", crate::util::short(n)))
        .unwrap_or_default();
    let chapters = v["chapters"]
        .as_array()
        .filter(|arr| !arr.is_empty())
        .map(|arr| {
            arr.iter()
                .map(|c| {
                    (
                        c["start_time"].as_f64().unwrap_or(0.0),
                        c["title"].as_str().unwrap_or("").to_string(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_else(|| crate::api::chapters(&desc, length));

    let video = Video {
        id,
        title,
        author,
        author_id,
        avatar: String::new(),
        verified,
        length,
        views,
        views_text: String::new(),
        published,
        published_text: String::new(),
        live,
        upcoming,
        is_short: false,
        desc: desc.clone(),
    };

    let none = Vec::new();
    let formats = v["formats"].as_array().unwrap_or(&none);
    let has_codec =
        |f: &Value, k: &str| f[k].as_str().is_some_and(|c| !c.is_empty() && c != "none");
    fn proto(f: &Value) -> &str {
        f["protocol"].as_str().unwrap_or("")
    }
    let rate = |f: &Value| {
        f["tbr"]
            .as_f64()
            .or_else(|| f["vbr"].as_f64())
            .or_else(|| f["abr"].as_f64())
            .unwrap_or(0.0)
    };
    let is_m3u8 = |p: &str| matches!(p, "m3u8" | "m3u8_native");
    let is_plain_http = |p: &str| matches!(p, "https" | "http");

    let mut qualities: Vec<Quality> = Vec::new();
    let mut audio_tracks: Vec<crate::api::AudioTrack> = Vec::new();
    let mut audio: Option<String> = None;
    let mut hls: Option<String> = None;

    if live {
        if let Some(m) = v["manifest_url"]
            .as_str()
            .filter(|u| crate::api::is_http_url(u))
        {
            hls = Some(m.to_string());
        } else if let Some(u) = v["url"].as_str().filter(|u| {
            crate::api::is_http_url(u)
                && (u.contains(".m3u8") || is_m3u8(v["protocol"].as_str().unwrap_or("")))
        }) {
            hls = Some(u.to_string());
        }
        // YouTube offers each live quality twice: with sound (91-96…) and video-only
        // (229-232, 269, 270…). A silent one is used only with a separate sound stream.
        let live_audio = formats
            .iter()
            .filter(|f| {
                is_m3u8(proto(f))
                    && !has_codec(f, "vcodec")
                    && f["height"].as_i64().unwrap_or(0) <= 0
                    && f["url"].as_str().is_some_and(crate::api::is_http_url)
            })
            .max_by_key(|f| (rate(f) * 1000.0) as i64)
            .and_then(|f| f["url"].as_str().map(String::from));
        let mut live_q: Vec<(i64, i64, bool, i64, Quality)> = Vec::new();
        for f in formats {
            let p = proto(f);
            let url = f["url"].as_str().unwrap_or("");
            let height = f["height"].as_i64().unwrap_or(0);
            if !is_m3u8(p)
                || !has_codec(f, "vcodec")
                || height <= 0
                || !crate::api::is_http_url(url)
            {
                continue;
            }
            // Unknown audio (no codec listed at all) is taken as "has sound", like before.
            let has_a = has_codec(f, "acodec") || f["acodec"].is_null();
            let fps = f["fps"].as_f64().unwrap_or(30.0).round() as i64;
            let bps = (rate(f) * 1000.0) as i64;
            live_q.push((
                height,
                fps,
                has_a,
                bps,
                make_quality(
                    quality_label(height, fps),
                    height,
                    fps,
                    url.to_string(),
                    has_a,
                ),
            ));
        }
        live_q.sort_by_key(|q| std::cmp::Reverse((q.0, q.1, q.2, q.3)));
        let mut seen: HashSet<(i64, bool)> = HashSet::new();
        for (h, fps, has_a, _, q) in live_q {
            if !has_a && live_audio.is_none() {
                continue;
            }
            if seen.insert((h, fps > 30)) {
                qualities.push(q);
            }
        }
        if qualities.iter().any(|q| !q.has_audio) {
            audio = live_audio;
        }
    } else {
        for f in formats {
            let p = proto(f);
            let url = f["url"].as_str().unwrap_or("");
            if !is_plain_http(p) || !crate::api::is_http_url(url) {
                continue;
            }
            if has_codec(f, "acodec") && !has_codec(f, "vcodec") {
                let lang = f["language"].as_str().unwrap_or("").to_string();
                let codec = f["acodec"].as_str().unwrap_or("").to_string();
                let bitrate = (f["abr"]
                    .as_f64()
                    .or_else(|| f["tbr"].as_f64())
                    .unwrap_or(0.0)
                    * 1000.0) as i64;
                let note = f["format_note"].as_str().unwrap_or("");
                let note_low = note.to_lowercase();
                let is_original = note_low.contains("original")
                    || f["language_preference"].as_i64().unwrap_or(0) >= 10
                    || lang.is_empty();
                let is_drc = note_low.contains("drc") || url.contains("drc=1");
                let label = if !note.is_empty() {
                    note.to_string()
                } else if !lang.is_empty() {
                    lang.to_uppercase()
                } else if is_original {
                    "Original".into()
                } else {
                    "Audio".into()
                };
                let track = crate::api::AudioTrack {
                    url: url.to_string(),
                    label,
                    lang,
                    codec,
                    bitrate,
                    is_original,
                    is_drc,
                };
                match audio_tracks
                    .iter_mut()
                    .find(|t| t.lang == track.lang && t.is_drc == track.is_drc)
                {
                    Some(existing) if track.bitrate > existing.bitrate => *existing = track,
                    Some(_) => {}
                    None => audio_tracks.push(track),
                }
            }
        }
        audio_tracks.sort_by(|a, b| {
            b.is_original
                .cmp(&a.is_original)
                .then(a.is_drc.cmp(&b.is_drc))
                .then(b.bitrate.cmp(&a.bitrate))
        });
        audio =
            crate::api::select_audio_track(&audio_tracks, "").map(|i| audio_tracks[i].url.clone());

        let mut vod_q: Vec<(i64, i64, bool, i64, Quality)> = Vec::new();
        for f in formats {
            let p = proto(f);
            let url = f["url"].as_str().unwrap_or("");
            let height = f["height"].as_i64().unwrap_or(0);
            if !is_plain_http(p) || height <= 0 || !crate::api::is_http_url(url) {
                continue;
            }
            let has_v = has_codec(f, "vcodec");
            let has_a = has_codec(f, "acodec");
            if !has_v {
                continue;
            }
            if !has_a && audio.is_none() {
                continue;
            }
            let fps = f["fps"].as_f64().unwrap_or(30.0).round() as i64;
            let bps = (rate(f) * 1000.0) as i64;
            vod_q.push((
                height,
                fps,
                has_a,
                bps,
                make_quality(
                    quality_label(height, fps),
                    height,
                    fps,
                    url.to_string(),
                    has_a,
                ),
            ));
        }
        if vod_q.is_empty() {
            for f in formats {
                let p = proto(f);
                let url = f["url"].as_str().unwrap_or("");
                let height = f["height"].as_i64().unwrap_or(0);
                if !is_m3u8(p)
                    || !has_codec(f, "vcodec")
                    || height <= 0
                    || !crate::api::is_http_url(url)
                {
                    continue;
                }
                // Silent copies would play without sound here: only take ones with audio.
                if !(has_codec(f, "acodec") || f["acodec"].is_null()) {
                    continue;
                }
                let fps = f["fps"].as_f64().unwrap_or(30.0).round() as i64;
                let bps = (rate(f) * 1000.0) as i64;
                vod_q.push((
                    height,
                    fps,
                    true,
                    bps,
                    make_quality(
                        quality_label(height, fps),
                        height,
                        fps,
                        url.to_string(),
                        true,
                    ),
                ));
            }
            if vod_q.is_empty() {
                if let Some(m) = v["manifest_url"]
                    .as_str()
                    .filter(|u| crate::api::is_http_url(u))
                {
                    hls = Some(m.to_string());
                }
            }
        }
        vod_q.sort_by_key(|q| std::cmp::Reverse((q.0, q.1, q.2, q.3)));
        let mut seen: HashSet<(i64, bool, bool)> = HashSet::new();
        for (h, fps, has_a, _, q) in vod_q {
            if seen.insert((h, fps > 30, has_a)) {
                qualities.push(q);
            }
        }
    }

    Ok(Details {
        video,
        desc,
        likes,
        sub_text,
        qualities,
        audio,
        audio_tracks,
        hls,
        dash: None,
        captions: Vec::new(),
        related: Vec::new(),
        storyboard: None,
        chapters,
        problem: None,
        ask: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn probes_and_errors_read_well() {
        let v = serde_json::json!({"title": "Zoo", "duration": 19.0, "formats": [
            {"format_id": "140", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "filesize": 1000000, "tbr": 129.7, "protocol": "https"},
            {"format_id": "134", "ext": "mp4", "vcodec": "avc1.4d", "acodec": "none", "height": 360, "fps": 30, "filesize": 4000000, "protocol": "https"},
            {"format_id": "230", "ext": "mp4", "vcodec": "avc1.4d", "acodec": "none", "height": 360, "protocol": "m3u8_native"}
        ]});
        let p = read_probe(&v);
        assert_eq!(p.heights, [(360, 5_000_000)]);
        assert_eq!(p.streams.len(), 2);
        assert_eq!(p.streams[0].pick, "134+ba/134");
        assert!(friendly("ERROR: [youtube] x: Sign in to confirm your age").contains("Settings"));
        for e in [
            "ERROR: fragment 6 not found, unable to continue",
            "ERROR: \r[download] Got error: HTTP Error 404: Not Found. Giving up after 10 retries",
            "ERROR: Unable to download video: [Errno 2] No such file or directory: 'A.mp4.part-Frag1'",
        ] {
            assert!(friendly(e).contains("A piece of"), "{e}");
        }
        assert_eq!(
            friendly("ERROR: [youtube] abc: Video unavailable"),
            "Video unavailable"
        );
    }

    #[test]
    /// `HT_LIVE_JSON=/path/to/yt-dlp-J-output.json cargo test real_live_json -- --ignored`
    #[ignore]
    fn real_live_json_picks_streams_with_sound() {
        let path = std::env::var("HT_LIVE_JSON").expect("HT_LIVE_JSON");
        let v: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let d = parse_ytdlp_details(&v, "x").unwrap();
        for q in &d.qualities {
            eprintln!(
                "{} audio={} {}",
                q.label,
                q.has_audio,
                &q.url[..60.min(q.url.len())]
            );
        }
        assert!(!d.qualities.is_empty());
        assert!(d.qualities.iter().all(|q| q.has_audio || d.audio.is_some()));
    }

    #[test]
    fn evened_out_sound_does_not_replace_the_real_one() {
        let sound = |note: &str, abr: f64| {
            serde_json::json!({
                "protocol": "https", "url": format!("https://x.example/{abr}"), "language": "en",
                "acodec": "opus", "vcodec": "none", "abr": abr, "format_note": note
            })
        };
        let v = serde_json::json!({
            "id": "abcdefghijk", "title": "T", "duration": 60,
            "formats": [sound("medium", 128.0), sound("medium, DRC", 131.0)]
        });
        let d = parse_ytdlp_details(&v, "abcdefghijk").unwrap();
        assert_eq!(d.audio_tracks.len(), 2);
        assert_eq!(d.audio.as_deref(), Some("https://x.example/128"));
    }

    #[test]
    fn parse_ytdlp_details_handles_live_vod_and_unsafe_urls() {
        let live_json = serde_json::json!({
            "id": "jNQXAC9IVRw",
            "title": "Live Stream",
            "channel": "Host",
            "channel_id": "UC123",
            "channel_is_verified": true,
            "is_live": true,
            "concurrent_view_count": 4200,
            "channel_follower_count": 1_500_000,
            "manifest_url": "https://manifest.googlevideo.com/api/manifest/hls_variant/live.m3u8",
            "formats": [
                {"url": "https://example.com/720.m3u8", "protocol": "m3u8_native", "vcodec": "avc1", "acodec": "none", "height": 720, "fps": 30, "tbr": 2500.0},
                {"url": "https://example.com/1080.m3u8", "protocol": "m3u8_native", "vcodec": "avc1", "acodec": "none", "height": 1080, "fps": 60, "tbr": 5000.0},
                {"url": "file:///etc/passwd", "protocol": "m3u8_native", "vcodec": "avc1", "acodec": "none", "height": 2160, "fps": 60, "tbr": 9000.0},
                {"url": "https://example.com/sound.m3u8", "protocol": "m3u8_native", "vcodec": "none", "acodec": null}
            ]
        });
        let live = parse_ytdlp_details(&live_json, "fallback123").unwrap();
        assert!(live.video.live);
        assert_eq!(live.video.views, Some(4200));
        assert_eq!(live.sub_text, "1.5M subscribers");
        assert!(live.hls.as_deref().unwrap().contains("live.m3u8"));
        let labels: Vec<&str> = live.qualities.iter().map(|q| q.label.as_str()).collect();
        assert_eq!(labels, ["1080p60", "720p"]);
        // Video-only streams come with the separate sound stream.
        assert!(live.qualities.iter().all(|q| !q.has_audio));
        assert_eq!(
            live.audio.as_deref(),
            Some("https://example.com/sound.m3u8")
        );

        // As YouTube sends them now: each quality with and without sound; the one with sound wins.
        let pairs = serde_json::json!({
            "id": "4t4AQ15yj1M", "title": "Live", "is_live": true,
            "formats": [
                {"format_id": "269", "url": "https://e.com/269.m3u8", "protocol": "m3u8_native", "vcodec": "avc1.42C00B", "acodec": "none", "height": 144, "tbr": 269.0},
                {"format_id": "91", "url": "https://e.com/91.m3u8", "protocol": "m3u8_native", "vcodec": "avc1.42C00B", "acodec": "mp4a.40.5", "height": 144, "tbr": 269.0},
                {"format_id": "270", "url": "https://e.com/270.m3u8", "protocol": "m3u8_native", "vcodec": "avc1.640028", "acodec": "none", "height": 1080, "tbr": 4561.0},
                {"format_id": "96", "url": "https://e.com/96.m3u8", "protocol": "m3u8_native", "vcodec": "avc1.640028", "acodec": "mp4a.40.2", "height": 1080, "tbr": 4561.0}
            ]
        });
        let d = parse_ytdlp_details(&pairs, "x").unwrap();
        let urls: Vec<&str> = d.qualities.iter().map(|q| q.url.as_str()).collect();
        assert_eq!(urls, ["https://e.com/96.m3u8", "https://e.com/91.m3u8"]);
        assert!(d.qualities.iter().all(|q| q.has_audio));

        let vod_json = serde_json::json!({
            "id": "aqz-KE-bpKQ",
            "title": "Sample VOD",
            "uploader": "Creator",
            "duration": 120.0,
            "view_count": 1000,
            "like_count": 55,
            "description": "Intro",
            "chapters": [{"start_time": 0.0, "title": "Start"}],
            "formats": [
                {"url": "https://example.com/audio-en.m4a", "protocol": "https", "vcodec": "none", "acodec": "mp4a.40.2", "language": "en", "abr": 128.0},
                {"url": "https://example.com/video-1080.mp4", "protocol": "https", "vcodec": "avc1", "acodec": "none", "height": 1080, "fps": 30, "tbr": 4000.0},
                {"url": "https://example.com/muxed-360.mp4", "protocol": "https", "vcodec": "avc1", "acodec": "mp4a.40.2", "height": 360, "fps": 30, "tbr": 600.0},
                {"url": "edl://evil", "protocol": "https", "vcodec": "avc1", "acodec": "mp4a.40.2", "height": 1440, "fps": 30, "tbr": 8000.0},
                {"url": "file:///etc/shadow", "protocol": "https", "vcodec": "none", "acodec": "opus", "language": "fr", "abr": 256.0}
            ]
        });
        let vod = parse_ytdlp_details(&vod_json, "fallback123").unwrap();
        assert!(!vod.video.live);
        assert_eq!(
            vod.audio.as_deref(),
            Some("https://example.com/audio-en.m4a")
        );
        assert_eq!(vod.audio_tracks.len(), 1);
        assert_eq!(vod.chapters, vec![(0.0, "Start".into())]);
        let vod_labels: Vec<(&str, bool)> = vod
            .qualities
            .iter()
            .map(|q| (q.label.as_str(), q.has_audio))
            .collect();
        assert_eq!(vod_labels, [("1080p", false), ("360p", true)]);
    }
}
