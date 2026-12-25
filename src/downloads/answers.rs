//! Reading what yt-dlp says.

use super::queue::check_id;
use super::tools::{find_program, quiet};
use crate::api::{
    is_http_url, select_audio_track, sort_tracks, AudioTrack, Caption, Details, Preview, Quality,
    Video,
};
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

/// What is said while nothing can be reached. An open video asks again by itself then.
pub const OFFLINE: &str = "No internet connection.";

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
    if has(&["proxyerror", "connect to proxy", "tunnel connection failed"]) {
        return "The proxy couldn't be reached.".into();
    }
    if has(&[
        "getaddrinfo",
        "name resolution",
        "name or service not known",
        "network is unreachable",
        "timed out",
        "connection refused",
    ]) {
        return OFFLINE.into();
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

/// The first of these fields that says something.
pub(super) fn first_text(v: &Value, keys: &[&str]) -> String {
    let mut said = keys.iter().filter_map(|k| v[*k].as_str());
    said.find(|s| !s.is_empty()).unwrap_or("").to_string()
}

/// A whole number, which yt-dlp sometimes writes as "19.0".
pub(super) fn whole(v: &Value, key: &str) -> Option<i64> {
    let v = &v[key];
    v.as_i64().or_else(|| v.as_f64().map(|n| n as i64))
}

pub(super) fn chapters_of(v: &Value) -> Vec<(f64, String)> {
    let all = v["chapters"].as_array().into_iter().flatten();
    all.map(|c| {
        (
            c["start_time"].as_f64().unwrap_or(0.0),
            c["title"].as_str().unwrap_or("").to_string(),
        )
    })
    .collect()
}

/// How a stream is fetched. The player gets no other kinds.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// One plain file.
    File,
    /// A list of pieces.
    Pieces,
}

impl Way {
    fn of(protocol: &Value) -> Option<Self> {
        match protocol.as_str()? {
            "https" | "http" => Some(Way::File),
            "m3u8" | "m3u8_native" => Some(Way::Pieces),
            _ => None,
        }
    }
}

/// One of the streams yt-dlp lists, if the player can have it.
struct Offer<'a> {
    raw: &'a Value,
    url: &'a str,
    way: Way,
    height: i64,
    fps: i64,
    /// Bits in a second.
    rate: i64,
    picture: bool,
    sound: bool,
}

impl<'a> Offer<'a> {
    fn read(raw: &'a Value) -> Option<Self> {
        let codec = |k: &str| {
            raw[k]
                .as_str()
                .is_some_and(|c| !c.is_empty() && c != "none")
        };
        let rate = ["tbr", "vbr", "abr"].iter().find_map(|k| raw[*k].as_f64());
        Some(Self {
            raw,
            // Never a file on this computer, or whatever else the player could be sent to.
            url: raw["url"].as_str().filter(|u| is_http_url(u))?,
            way: Way::of(&raw["protocol"])?,
            height: raw["height"].as_i64().unwrap_or(0),
            fps: raw["fps"].as_f64().unwrap_or(30.0).round() as i64,
            rate: (rate.unwrap_or(0.0) * 1000.0) as i64,
            picture: codec("vcodec"),
            sound: codec("acodec"),
        })
    }

    fn film(&self, way: Way) -> bool {
        self.way == way && self.picture && self.height > 0
    }

    /// Where nothing at all is said about the sound, there is some.
    fn seems_to_have_sound(&self) -> bool {
        self.sound || self.raw["acodec"].is_null()
    }

    fn quality(&self, has_audio: bool) -> Quality {
        let (height, fps) = (self.height, self.fps);
        let mut q = Quality::file(self.url, height);
        if fps > 30 {
            q.label = format!("{height}p{fps}");
        }
        q.fps = fps;
        q.has_audio = has_audio;
        q
    }

    fn track(&self) -> AudioTrack {
        let text = |k: &str| self.raw[k].as_str().unwrap_or("");
        let (lang, note) = (text("language"), text("format_note"));
        let low = note.to_lowercase();
        let is_original = low.contains("original")
            || self.raw["language_preference"].as_i64().unwrap_or(0) >= 10
            || lang.is_empty();
        let rate = ["abr", "tbr"].iter().find_map(|k| self.raw[*k].as_f64());
        AudioTrack {
            url: self.url.to_string(),
            label: if !note.is_empty() {
                note.to_string()
            } else if !lang.is_empty() {
                lang.to_uppercase()
            } else {
                "Original".into()
            },
            lang: lang.to_string(),
            codec: text("acodec").to_string(),
            bitrate: (rate.unwrap_or(0.0) * 1000.0) as i64,
            is_original,
            is_drc: low.contains("drc") || self.url.contains("drc=1"),
        }
    }
}

/// The best stream of each size, tallest first. The second half of each says whether it has
/// sound; `both` keeps one with and one without.
fn best_of_each(mut all: Vec<(&Offer, bool)>, both: bool) -> Vec<Quality> {
    all.sort_by_key(|(o, sound)| std::cmp::Reverse((o.height, o.fps, *sound, o.rate)));
    let mut seen = HashSet::new();
    all.retain(|(o, sound)| seen.insert((o.height, o.fps > 30, both && *sound)));
    all.into_iter().map(|(o, sound)| o.quality(sound)).collect()
}

/// The best track of each language, the original first.
fn audio_tracks(offers: &[Offer]) -> Vec<AudioTrack> {
    let mut tracks: Vec<AudioTrack> = Vec::new();
    let only_sound = |o: &&Offer| o.way == Way::File && o.sound && !o.picture;
    for track in offers.iter().filter(only_sound).map(Offer::track) {
        // Evened out sound is a thing of its own, not a better copy.
        let same = |t: &&mut AudioTrack| t.lang == track.lang && t.is_drc == track.is_drc;
        match tracks.iter_mut().find(same) {
            Some(known) if track.bitrate > known.bitrate => *known = track,
            Some(_) => {}
            None => tracks.push(track),
        }
    }
    sort_tracks(&mut tracks);
    tracks
}

/// What there is to play.
#[derive(Default)]
struct Streams {
    qualities: Vec<Quality>,
    audio: Option<String>,
    audio_tracks: Vec<AudioTrack>,
    hls: Option<String>,
}

fn list_of_all(v: &Value) -> Option<String> {
    let url = v["manifest_url"].as_str();
    url.filter(|u| is_http_url(u)).map(String::from)
}

/// YouTube offers each live quality twice: with sound (91-96…) and video-only (229-232, 269,
/// 270…). A silent one is used only with a separate sound stream.
fn live_streams(v: &Value, offers: &[Offer]) -> Streams {
    let hls = list_of_all(v).or_else(|| {
        let url = v["url"].as_str().filter(|u| is_http_url(u))?;
        let pieces = url.contains(".m3u8") || Way::of(&v["protocol"]) == Some(Way::Pieces);
        pieces.then(|| url.to_string())
    });
    let sound = offers
        .iter()
        .filter(|o| o.way == Way::Pieces && !o.picture && o.height <= 0)
        .max_by_key(|o| o.rate)
        .map(|o| o.url.to_string());
    let films = offers
        .iter()
        .filter(|o| o.film(Way::Pieces))
        .map(|o| (o, o.seems_to_have_sound()))
        .filter(|(_, has)| *has || sound.is_some())
        .collect();
    let qualities = best_of_each(films, false);
    Streams {
        audio: sound.filter(|_| qualities.iter().any(|q| !q.has_audio)),
        qualities,
        hls,
        ..Default::default()
    }
}

fn film_streams(v: &Value, offers: &[Offer]) -> Streams {
    let audio_tracks = audio_tracks(offers);
    let audio = select_audio_track(&audio_tracks, "")
        .and_then(|i| audio_tracks.get(i))
        .map(|t| t.url.clone());
    let mut films: Vec<_> = offers
        .iter()
        .filter(|o| o.film(Way::File) && (o.sound || audio.is_some()))
        .map(|o| (o, o.sound))
        .collect();
    if films.is_empty() {
        // Silent copies would play without sound here: only take ones with audio.
        films = offers
            .iter()
            .filter(|o| o.film(Way::Pieces) && o.seems_to_have_sound())
            .map(|o| (o, true))
            .collect();
    }
    Streams {
        hls: films.is_empty().then(|| list_of_all(v)).flatten(),
        qualities: best_of_each(films, true),
        audio,
        audio_tracks,
    }
}

/// The subtitles there are: those somebody wrote, and what YouTube heard. Translations by
/// machine are left out, as there are more than a hundred for every video.
pub fn captions_of(v: &Value) -> Vec<Caption> {
    let kinds = [("subtitles", ""), ("automatic_captions", "-orig")];
    let mut out: Vec<Caption> = Vec::new();
    for (kind, end) in kinds {
        for (lang, all) in v[kind].as_object().into_iter().flatten() {
            let Some(lang) = lang.strip_suffix(end) else {
                continue;
            };
            let vtt = all.as_array().into_iter().flatten();
            let Some(one) = vtt.into_iter().find(|f| f["ext"] == "vtt") else {
                continue;
            };
            let url = one["url"].as_str().unwrap_or("");
            if !crate::api::is_http_url(url) {
                continue;
            }
            let name = one["name"].as_str().filter(|n| !n.is_empty());
            let name = name.unwrap_or(lang);
            out.push(Caption {
                label: if end.is_empty() {
                    name.into()
                } else {
                    let name = name.trim_end_matches(" (Original)");
                    format!("{name} (auto-generated)")
                },
                lang: lang.into(),
                url: url.into(),
            });
        }
    }
    out
}

/// The little pictures above the seek bar: sheets of rows and columns, each for its own time.
pub fn previews_of(v: &Value) -> Vec<Preview> {
    let formats = v["formats"].as_array().into_iter().flatten();
    let boards = formats.filter(|f| f["format_note"] == "storyboard");
    let wide = |f: &&Value| f["width"].as_i64().unwrap_or(0);
    let Some(board) = boards.filter(|f| wide(f) <= 320).max_by_key(wide) else {
        return Vec::new();
    };
    let size = |k: &str| board[k].as_f64().filter(|n| *n >= 1.0 && *n <= 1000.0);
    let all = (size("rows"), size("columns"), size("width"), size("height"));
    let (Some(rows), Some(columns), Some(w), Some(h)) = all else {
        return Vec::new();
    };
    let each = board["fps"]
        .as_f64()
        .filter(|f| *f > 0.0001)
        .map(|f| 1.0 / f);
    let end = v["duration"].as_f64().unwrap_or(0.0);
    let (Some(each), true) = (each, end > 0.0) else {
        return Vec::new();
    };
    let (rows, columns) = (rows as usize, columns as usize);
    let sheets = board["fragments"].as_array().into_iter().flatten();
    let sheets = sheets.filter_map(|s| s["url"].as_str().filter(|u| crate::api::is_http_url(u)));
    let mut out = Vec::new();
    for (n, sheet) in sheets.enumerate() {
        for i in 0..rows * columns {
            let from = (n * rows * columns + i) as f64 * each;
            if from >= end || out.len() >= 5000 {
                return out;
            }
            let (x, y) = ((i % columns) as f64 * w, (i / columns) as f64 * h);
            out.push(Preview {
                from,
                to: (from + each).min(end),
                sheet: sheet.into(),
                rect: [x as f32, y as f32, w as f32, h as f32],
            });
        }
    }
    out
}

/// Turns what `yt-dlp -J` says into what the watch page needs. Only http addresses get through.
pub fn parse_ytdlp_details(v: &Value, fallback_id: &str) -> Result<Details, String> {
    let mut id = first_text(v, &["id"]);
    if id.is_empty() {
        id = fallback_id.to_string();
    }
    check_id(&id)?;
    let num = |k: &str| whole(v, k);
    let length = num("duration").unwrap_or(0);
    let status = v["live_status"].as_str().unwrap_or("");
    let live = v["is_live"].as_bool().unwrap_or(false) || status == "is_live";
    let desc = first_text(v, &["description"]);
    let mut chapters = chapters_of(v);
    if chapters.is_empty() {
        chapters = crate::api::chapters(&desc, length);
    }
    let watching = num("concurrent_view_count").filter(|_| live);
    let formats = v["formats"].as_array().into_iter().flatten();
    let offers: Vec<Offer> = formats.filter_map(Offer::read).collect();
    let streams = if live {
        live_streams(v, &offers)
    } else {
        film_streams(v, &offers)
    };
    Ok(Details {
        video: Video {
            id,
            title: first_text(v, &["title"]),
            author: first_text(v, &["channel", "uploader"]),
            author_id: first_text(v, &["channel_id", "uploader_id"]),
            verified: v["channel_is_verified"].as_bool().unwrap_or(false),
            length,
            views: watching.or_else(|| num("view_count")),
            published: num("timestamp")
                .or_else(|| num("release_timestamp"))
                .unwrap_or(0),
            live,
            upcoming: status == "is_upcoming",
            desc: desc.clone(),
            ..Default::default()
        },
        desc,
        likes: num("like_count").unwrap_or(0),
        sub_text: num("channel_follower_count")
            .filter(|n| *n > 0)
            .map(|n| format!("{} subscribers", crate::util::short(n)))
            .unwrap_or_default(),
        qualities: streams.qualities,
        audio: streams.audio,
        audio_tracks: streams.audio_tracks,
        hls: streams.hls,
        chapters,
        ..Default::default()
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
        let refused = "Connection refused (caused by";
        assert_eq!(
            friendly(&format!("ERROR: {refused} TransportError)")),
            OFFLINE
        );
        let proxy = friendly(&format!(
            "ERROR: Unable to connect to proxy: {refused} ProxyError)"
        ));
        assert!(proxy.contains("proxy"), "{proxy}");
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
    fn subtitles_and_little_pictures_are_found() {
        let v = serde_json::json!({
            "duration": 100.0,
            "subtitles": {
                "de": [{"ext": "json3", "url": "https://s.example/x"}, {"ext": "vtt", "url": "https://s.example/de", "name": "German"}],
                "live_chat": [{"ext": "json", "url": "https://s.example/chat"}],
                "fr": [{"ext": "vtt", "url": "file:///etc/passwd"}]
            },
            "automatic_captions": {
                "en-orig": [{"ext": "vtt", "url": "https://s.example/en", "name": "English (Original)"}],
                "en": [{"ext": "vtt", "url": "https://s.example/again", "name": "English"}],
                "nl": [{"ext": "vtt", "url": "https://s.example/nl", "name": "Dutch"}]
            },
            "formats": [
                {"format_note": "storyboard", "width": 48, "height": 27, "rows": 10, "columns": 10, "fps": 1.0, "fragments": [{"url": "https://p.example/small"}]},
                {"format_note": "storyboard", "width": 160, "height": 90, "rows": 2, "columns": 3, "fps": 0.1, "fragments": [{"url": "https://p.example/0"}, {"url": "https://p.example/1"}]}
            ]
        });
        let said: Vec<_> = captions_of(&v)
            .into_iter()
            .map(|c| (c.lang, c.label))
            .collect();
        let own = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            said,
            [own("de", "German"), own("en", "English (auto-generated)")]
        );

        let all = previews_of(&v);
        assert_eq!(all.len(), 10, "no more than the video is long");
        let one = &all[7];
        assert_eq!(
            (one.from, one.to, one.sheet.as_str()),
            (70.0, 80.0, "https://p.example/1")
        );
        assert_eq!(one.rect, [160.0, 0.0, 160.0, 90.0]);
        assert!(previews_of(&serde_json::json!({})).is_empty());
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
