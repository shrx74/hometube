//! Reads what an Invidious server answers.

use super::*;

pub(super) fn st(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

pub(super) fn num(v: &Value, key: &str) -> i64 {
    match &v[key] {
        Value::Number(n) => n.as_i64().or(n.as_f64().map(|f| f as i64)).unwrap_or(0),
        Value::String(s) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

pub(super) fn flag(v: &Value, key: &str) -> bool {
    v[key].as_bool().unwrap_or(false)
}

pub(super) fn list(v: &Value) -> &[Value] {
    v.as_array().map(|a| a.as_slice()).unwrap_or(&[])
}

pub(super) fn some(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

pub(super) fn avatar(v: &Value, base: &str) -> String {
    let all = list(&v["authorThumbnails"]);
    let best = all
        .iter()
        .find(|t| num(t, "width") >= 88)
        .or_else(|| all.last());
    best.map(|t| fix_url(base, &st(t, "url")))
        .unwrap_or_default()
}

pub(super) fn video(v: &Value, base: &str) -> Video {
    let count = v["viewCount"].as_i64();
    Video {
        id: st(v, "videoId"),
        title: st(v, "title"),
        author: st(v, "author"),
        author_id: st(v, "authorId"),
        avatar: avatar(v, base),
        verified: flag(v, "authorVerified"),
        length: num(v, "lengthSeconds"),
        views: count,
        views_text: st(v, "viewCountText"),
        published: num(v, "published"),
        published_text: st(v, "publishedText"),
        live: flag(v, "liveNow"),
        upcoming: flag(v, "isUpcoming"),
        is_short: st(v, "type").eq_ignore_ascii_case("shortVideo") || flag(v, "isShort"),
        desc: st(v, "description"),
    }
}

pub(super) fn channel(v: &Value, base: &str) -> Channel {
    Channel {
        id: st(v, "authorId"),
        name: st(v, "author"),
        handle: st(v, "channelHandle"),
        avatar: avatar(v, base),
        subs: num(v, "subCount"),
        videos: num(v, "videoCount"),
        verified: flag(v, "authorVerified"),
        desc: st(v, "description"),
        ..Default::default()
    }
}

pub(super) fn playlist(v: &Value, base: &str) -> Playlist {
    let videos: Vec<Video> = list(&v["videos"])
        .iter()
        .map(|x| video(x, base))
        .filter(|x| crate::util::is_id(&x.id))
        .collect();
    let mut thumb = fix_url(base, &st(v, "playlistThumbnail"));
    if thumb.is_empty() {
        if let Some(first) = videos.first() {
            thumb = thumb_url(base, &first.id);
        }
    }
    Playlist {
        id: st(v, "playlistId"),
        title: st(v, "title"),
        author: st(v, "author"),
        author_id: st(v, "authorId"),
        count: num(v, "videoCount").max(videos.len() as i64),
        views: num(v, "viewCount"),
        desc: st(v, "description"),
        thumb,
        videos,
    }
}

pub fn items(v: &Value, base: &str) -> Vec<Item> {
    let mut out = Vec::new();
    for x in list(v) {
        match x["type"].as_str().unwrap_or("video") {
            "channel" => out.push(Item::Channel(channel(x, base))),
            "playlist" => out.push(Item::Playlist(playlist(x, base))),
            "category" => out.extend(items(&x["contents"], base)),
            "hashtag" | "parse-error" => {}
            _ => {
                let v = video(x, base);
                if crate::util::is_id(&v.id) {
                    out.push(Item::Video(v));
                }
            }
        }
    }
    out
}

pub(super) fn comment(v: &Value, base: &str) -> Comment {
    let mut face = avatar(v, base);
    if face.is_empty() {
        face = fix_url(base, &st(v, "authorThumbnail"));
    }
    Comment {
        author: st(v, "author"),
        author_id: st(v, "authorId"),
        avatar: face,
        text: st(v, "content"),
        when: st(v, "publishedText") + if flag(v, "isEdited") { " (edited)" } else { "" },
        likes: num(v, "likeCount"),
        pinned: flag(v, "isPinned"),
        owner: flag(v, "authorIsChannelOwner"),
        hearted: v["creatorHeart"].is_object(),
        verified: flag(v, "verified"),
        replies: num(&v["replies"], "replyCount"),
        replies_token: st(&v["replies"], "continuation"),
    }
}

fn parse_audio_track(f: &Value, kind: &str, url: String) -> AudioTrack {
    let bitrate = num(f, "bitrate");
    let codec = kind
        .split("codecs=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap_or(kind)
        .to_string();
    let track_obj = &f["audioTrack"];
    let mut label = st(track_obj, "displayName");
    if label.is_empty() {
        label = st(f, "audioTrackName");
    }
    let mut lang = st(track_obj, "id");
    if lang.is_empty() {
        lang = st(f, "language");
    }
    // Strip YouTube track suffixes like "en.4" or "es-419.3" -> "en", "es-419".
    if let Some((code, _)) = lang.split_once('.') {
        lang = code.to_string();
    }
    let is_original = flag(track_obj, "audioIsDefault")
        || url.contains("original")
        || label.to_lowercase().contains("original");
    let is_drc = flag(f, "isDrc")
        || url.contains("drc%3D1")
        || url.contains("drc%253D1")
        || url.contains("drc=1")
        || st(f, "audioQuality").to_lowercase().contains("drc");
    if label.is_empty() {
        label = if !lang.is_empty() {
            lang.to_uppercase()
        } else if codec.contains("opus") {
            "Opus".into()
        } else {
            "AAC".into()
        };
    }
    AudioTrack {
        url,
        label,
        lang,
        codec,
        bitrate,
        is_original,
        is_drc,
    }
}

/// "1080p60" → 1080.
pub(super) fn label_height(label: &str) -> Option<i64> {
    let digits = label.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok()
}

pub(super) fn details(v: &Value, base: &str) -> Details {
    let live = flag(v, "liveNow");
    let mut qualities: Vec<Quality> = Vec::new();
    let mut audio_tracks: Vec<AudioTrack> = Vec::new();
    for f in list(&v["adaptiveFormats"]) {
        let kind = st(f, "type");
        let url = fix_url(base, &st(f, "url"));
        if url.is_empty() {
            continue;
        }
        if kind.starts_with("audio/") {
            let track = parse_audio_track(f, &kind, url);
            // Deduplicate tracks sharing the same language/original/drc key by keeping the best codec/bitrate.
            let key_match = |a: &AudioTrack, b: &AudioTrack| {
                a.lang == b.lang
                    && a.label == b.label
                    && a.is_original == b.is_original
                    && a.is_drc == b.is_drc
            };
            let rank =
                |t: &AudioTrack| t.bitrate / 1000 + if t.codec.contains("opus") { 40 } else { 0 };
            match audio_tracks.iter_mut().find(|t| key_match(t, &track)) {
                Some(existing) if rank(&track) > rank(existing) => *existing = track,
                Some(_) => {}
                None => audio_tracks.push(track),
            }
        } else if kind.starts_with("video/") {
            let label = st(f, "qualityLabel");
            let Some(height) = label_height(&label).filter(|h| *h != 0) else {
                continue;
            };
            // Most computers decode VP9 and H.264 in hardware; AV1 less often.
            let rank = if kind.contains("vp9") || kind.contains("vp09") {
                3
            } else if kind.contains("avc1") {
                2
            } else {
                1
            };
            let fps = num(f, "fps");
            match qualities.iter_mut().find(|q| q.label == label) {
                Some(q) if q.rank >= rank => {}
                Some(q) => {
                    q.url = url;
                    q.rank = rank;
                }
                None => qualities.push(Quality {
                    label,
                    height,
                    fps,
                    url,
                    has_audio: false,
                    rank,
                }),
            }
        }
    }
    sort_tracks(&mut audio_tracks);
    let default_audio = select_audio_track(&audio_tracks, "").map(|i| audio_tracks[i].url.clone());
    if default_audio.is_none() {
        qualities.clear();
    }
    // Ready-made streams with sound: a fallback, and the only choice for some videos.
    for f in list(&v["formatStreams"]) {
        let url = fix_url(base, &st(f, "url"));
        let label = st(f, "qualityLabel");
        let height = label_height(&label).unwrap_or(360);
        if !url.is_empty() && !qualities.iter().any(|q| q.label == label) {
            qualities.push(Quality {
                label,
                height,
                fps: num(f, "fps"),
                url,
                has_audio: true,
                rank: 0,
            });
        }
    }
    qualities.sort_by_key(|q| std::cmp::Reverse((q.height, q.fps)));

    let desc = st(v, "description");
    let length = num(v, "lengthSeconds");
    let storyboard = list(&v["storyboards"])
        .iter()
        .filter(|s| num(s, "width") >= 100 && num(s, "count") > 1)
        .min_by_key(|s| num(s, "width"))
        .map(|s| fix_url(base, &st(s, "url")));
    Details {
        video: video(v, base),
        chapters: chapters(&desc, length),
        desc,
        likes: num(v, "likeCount"),
        sub_text: st(v, "subCountText"),
        qualities,
        audio: default_audio,
        audio_tracks,
        hls: if live {
            some(fix_url(base, &st(v, "hlsUrl")))
        } else {
            None
        },
        dash: some(fix_url(base, &st(v, "dashUrl"))),
        captions: list(&v["captions"])
            .iter()
            .map(|c| Caption {
                label: st(c, "label"),
                lang: some(st(c, "language_code")).unwrap_or_else(|| st(c, "languageCode")),
                url: fix_url(base, &st(c, "url")),
            })
            .collect(),
        related: list(&v["recommendedVideos"])
            .iter()
            .map(|r| video(r, base))
            .filter(|r| crate::util::is_id(&r.id))
            .collect(),
        storyboard,
        previews: Vec::new(),
        problem: some(st(v, "error")),
        ask: false,
    }
}

fn vtt_time(s: &str) -> Option<f64> {
    let (clock, ms) = s.trim().split_once('.').unwrap_or((s.trim(), "0"));
    Some(parse_clock(clock)? + ms.parse::<f64>().ok()? / 1000.0)
}

pub fn parse_previews(text: &str, base: &str) -> Vec<Preview> {
    let mut out = Vec::new();
    let mut time = None;
    for line in text.lines() {
        if let Some((a, b)) = line.split_once("-->") {
            time = vtt_time(a).zip(vtt_time(b));
        } else if let (Some((from, to)), Some((sheet, pos))) = (time, line.split_once("#xywh=")) {
            let n: Vec<f32> = pos
                .split(',')
                .filter_map(|x| x.trim().parse().ok())
                .collect();
            if let [x, y, w, h] = n[..] {
                out.push(Preview {
                    from,
                    to,
                    sheet: fix_url(base, sheet.trim()),
                    rect: [x, y, w, h],
                });
            }
            time = None;
        }
    }
    out
}

/// Everything a server can answer, for the test with broken input.
#[cfg(test)]
pub fn read_anything(v: &Value, base: &str) {
    for x in std::iter::once(v).chain(list(v)) {
        let read = video(x, base);
        crate::util::when(&read);
        crate::util::ago(read.published);
        channel(x, base);
        playlist(x, base);
    }
    list(&v["comments"]).iter().for_each(|c| {
        comment(c, base);
    });
    let d = details(v, base);
    assert!(d.chapters.iter().all(|c| c.0.is_finite()));
}
