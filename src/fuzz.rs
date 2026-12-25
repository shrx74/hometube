//! Random broken input for everything that reads what others wrote: links, subtitles, feeds,
//! imported files, answers of servers and programs, and the lock file. Nothing may crash or take
//! long. Each run is the same; `FUZZ=100000 cargo test fuzz` tries more.

use serde_json::{json, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::{Duration, Instant};

const ROUNDS: u64 = 1500;
const SLOW: Duration = Duration::from_secs(2);

/// Small and always the same, so a failure comes back.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.roll() % n.max(1) as u64) as usize
    }

    fn of<'a, T>(&mut self, all: &'a [T]) -> &'a T {
        &all[self.below(all.len())]
    }
}

/// Pieces that have a meaning somewhere, and those that tend to be forgotten.
const PIECES: [&str; 48] = [
    "",
    " ",
    "\n",
    "\r\n",
    "\n\n",
    "\0",
    "\u{feff}",
    "\u{202e}",
    "é",
    "日本",
    "🎬",
    "<",
    ">",
    "</",
    "<c>",
    "&amp;",
    "&#0;",
    "&#x110000;",
    "&",
    "\"",
    "'",
    "\\",
    "%",
    "%00",
    "%f",
    "/",
    "//",
    "..",
    "../../x",
    "?t=",
    "=",
    ":",
    "://",
    "@",
    "#",
    ",",
    ";",
    "-1",
    "0",
    "inf",
    "NaN",
    "1e308",
    "99999999999999999999",
    "9223372036854775807",
    "-->",
    "00:00:01.000",
    "999999:99:99.999",
    "[",
];

fn odd_value(d: &mut Dice) -> Value {
    match d.below(16) {
        0 => Value::Null,
        1 => json!(-1),
        2 => json!(i64::MAX),
        3 => json!(i64::MIN),
        4 => json!(u64::MAX),
        5 => json!(1e308),
        6 => json!(-0.5),
        7 => json!([]),
        8 => json!({}),
        9 => json!(true),
        10 => json!(["", null, 7]),
        11 => json!("a".repeat(5000)),
        _ => json!(*d.of(&PIECES)),
    }
}

/// Puts something odd in one place of it.
fn twist(v: &mut Value, d: &mut Dice) {
    let deeper = d.below(8) > 0;
    match v {
        Value::Array(a) if deeper && !a.is_empty() => {
            let i = d.below(a.len());
            match d.below(12) {
                0 => {
                    a.remove(i);
                }
                1 => a.extend(vec![a[i].clone(); 40]),
                _ => twist(&mut a[i], d),
            }
        }
        Value::Object(o) if deeper && !o.is_empty() => {
            let i = d.below(o.len());
            let Some(key) = o.keys().nth(i).cloned() else {
                return;
            };
            if d.below(12) == 0 {
                o.remove(&key);
            } else {
                twist(&mut o[&key], d);
            }
        }
        _ => *v = odd_value(d),
    }
}

fn broken_json(seeds: &[Value], d: &mut Dice) -> Value {
    let mut v = d.of(seeds).clone();
    for _ in 0..=d.below(6) {
        twist(&mut v, d);
    }
    v
}

fn broken_bytes(seed: &[u8], d: &mut Dice) -> Vec<u8> {
    let mut b = seed.to_vec();
    for _ in 0..=d.below(8) {
        let at = d.below(b.len() + 1);
        let end = (at + d.below(30)).min(b.len());
        match d.below(6) {
            0 => {
                b.splice(at..at, d.of(&PIECES).bytes());
            }
            1 => {
                b.splice(at..end, d.of(&PIECES).bytes());
            }
            2 => {
                b.drain(at..end);
            }
            3 => {
                let part = b[at..end].repeat(1 + d.below(50));
                b.splice(at..at, part);
            }
            4 if at < b.len() => b[at] = d.roll() as u8,
            _ if d.below(6) == 0 => b.truncate(at),
            _ => {}
        }
    }
    b
}

fn broken_text(seeds: &[&str], d: &mut Dice) -> String {
    let seed = *d.of(seeds);
    String::from_utf8_lossy(&broken_bytes(seed.as_bytes(), d)).into_owned()
}

/// Feeds `read` with what `make` thinks up, and says what it was when that goes wrong.
fn feed<T: std::fmt::Debug>(make: impl Fn(&mut Dice) -> T, read: impl Fn(&T)) {
    let rounds = std::env::var("FUZZ").ok().and_then(|n| n.parse().ok());
    let mut d = Dice(0x9e37_79b9_7f4a_7c15);
    for round in 0..rounds.unwrap_or(ROUNDS) {
        let input = make(&mut d);
        let began = Instant::now();
        let fine = catch_unwind(AssertUnwindSafe(|| read(&input))).is_ok();
        let took = began.elapsed();
        let shown: String = format!("{input:?}").chars().take(3000).collect();
        assert!(fine, "round {round} crashed on {shown}");
        assert!(took < SLOW, "round {round} took {took:?} on {shown}");
    }
}

fn text(seeds: &'static [&'static str], read: impl Fn(&str)) {
    feed(|d| broken_text(seeds, d), |t| read(t));
}

#[test]
fn links() {
    use crate::util::{parse_link, Link};
    text(
        &[
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=1h2m3s&list=PLabc",
            "https://youtu.be/dQw4w9WgXcQ?t=42",
            "youtube.com/@name/videos",
            "https://m.youtube.com/shorts/dQw4w9WgXcQ",
            "https://yewtu.be/channel/UCaaaaaaaaaaaaaaaaaaaaaa?start=1e3",
            "https://www.youtube.com/playlist?list=PLabcdefghijklmnop",
            "http://user:pw@[::1]:3000/embed/dQw4w9WgXcQ#x",
            "hometube://www.youtube.com/results?search_query=a+%C3%A9",
            "hometube://https//youtu.be/dQw4w9WgXcQ?t=42",
        ],
        |t| {
            if crate::util::is_from_browser(t) {
                let url = crate::util::from_browser(t);
                assert!(url.is_none_or(|u| u.starts_with("https://")));
            }
            if let Some(Link::Video(id, at)) = parse_link(t) {
                assert!(crate::util::is_id(&id));
                assert!(at.is_finite() && at >= 0.0, "{at}");
            }
        },
    );
}

#[test]
fn addresses_and_proxies() {
    text(
        &[
            "socks5h://user:p%40ss@127.0.0.1:9050",
            "http://[::1]:8080/x",
            "127.0.0.1:8080",
            "https://rr1---sn-x.googlevideo.com:443/videoplayback?x=1#y",
            "CONNECT a.example:443 HTTP/1.1\r\nHost: a\r\nProxy-Authorization: Basic YTpi\r\n\r\n",
        ],
        |t| {
            let _ = crate::net::read_proxy(t);
            let _ = crate::net::validate_proxy(t);
            crate::net::normalize_proxy_url(t);
            crate::net::is_youtube(t);
            crate::net::host_of(t);
            crate::api::clean_address(t);
            crate::api::is_http_url(t);
            crate::bridge::read_anything(t.as_bytes());
        },
    );
}

const VTT: &str = "WEBVTT\nKind: captions\nLanguage: en\n\n1\n00:00:01.000 --> 00:00:04.000 align:start\n<c.red>One</c> &amp; <00:00:02.000>two\nthree\n\nNOTE x\n\n01:00:05.500 --> 01:00:07.000\n- Four\n";
const SRT: &str = "1\n00:00:01,000 --> 00:00:04,000\n<i>One</i> {\\an8}two\n\n2\n00:00:03,000 --> 00:00:06,000\nthree four five six seven eight nine ten eleven twelve\n\n";

#[test]
fn subtitles() {
    use crate::subtitles::*;
    text(&[VTT, SRT, ""], |t| {
        is_valid_subtitle_text(t);
        clean_lang(t);
        let srt = vtt_to_srt(t);
        for one in [t, &srt] {
            for (at, _) in cues(one) {
                assert!(at.is_finite() && at >= 0.0);
            }
            one_line(one, 42);
            one_line(one, 1);
        }
        for p in crate::api::parse_previews(t, "http://127.0.0.1:3000") {
            assert!(p.from.is_finite() && p.to.is_finite());
        }
        for (at, _) in crate::api::chapters(t, 600) {
            assert!(at.is_finite());
        }
    });
    text(
        &[
            "0:00 Start\n1:23 - Middle [x]\n(1:02:03) End",
            "Text\n00:00\n0:10 A\n0:20 B\n0:30 C",
        ],
        |t| {
            for length in [0, 600, i64::MAX] {
                crate::api::chapters(t, length);
            }
        },
    );
}

#[test]
fn feeds() {
    text(
        &[
            r#"<?xml version="1.0"?><feed xmlns:yt="http://www.youtube.com/xml/schemas/2015" xmlns:media="http://search.yahoo.com/mrss/" xmlns="http://www.w3.org/2005/Atom"><title>N</title><entry><id>yt:video:dQw4w9WgXcQ</id><yt:videoId>dQw4w9WgXcQ</yt:videoId><title>T &amp; U</title><link rel="alternate" href="https://www.youtube.com/shorts/dQw4w9WgXcQ"/><author><name>N</name></author><published>2026-12-20T14:30:05+00:00</published><media:group><media:description>d</media:description><media:community><media:statistics views="12"/></media:community></media:group></entry></feed>"#,
        ],
        |t| {
            if let Ok(all) = crate::rss::parse_atom(t, &Default::default()) {
                crate::rss::merge_videos(all.clone(), all, 5);
            }
        },
    );
    text(
        &["2026-12-20T14:30:05+00:00", "1970-01-01t00:00:00.5Z"],
        |t| {
            crate::util::ago(crate::rss::parse_rfc3339(t).unwrap_or(0));
        },
    );
}

#[test]
fn imported_files() {
    text(
        &[
            "Channel Id,Channel Url,Channel Title\nUCaaaaaaaaaaaaaaaaaaaaaa,http://www.youtube.com/channel/UCaaaaaaaaaaaaaaaaaaaaaa,\"A, \"\"b\"\"\"\n",
            r#"<opml version="1.1"><body><outline text="S"><outline text="A" type="rss" xmlUrl="https://www.youtube.com/feeds/videos.xml?channel_id=UCaaaaaaaaaaaaaaaaaaaaaa"/></outline></body></opml>"#,
            r#"{"app_version":"0.27","subscriptions":[{"service_id":0,"url":"https://www.youtube.com/channel/UCaaaaaaaaaaaaaaaaaaaaaa","name":"A"}]}"#,
            "{\"_id\":\"allChannels\",\"subscriptions\":[{\"id\":\"UCaaaaaaaaaaaaaaaaaaaaaa\",\"name\":\"A\",\"thumbnail\":\"https://yt3.ggpht.com/x\"}]}\n{\"a\":1}",
        ],
        |t| {
            let _ = crate::import::parse_subscriptions(t);
            let _ = crate::import::parse_backup_json(t);
            crate::kept::read_anything(t);
            bring(t);
        },
    );
    let settings = serde_json::to_value(crate::store::Settings::default()).unwrap();
    let video = json!({"id": "dQw4w9WgXcQ", "title": "T", "author": "A", "author_id": "UCaaaaaaaaaaaaaaaaaaaaaa", "length": 60, "published": 1});
    let backup = json!({
        "settings": settings,
        "subs": [{"id": "UCaaaaaaaaaaaaaaaaaaaaaa", "name": "A", "avatar": ""}],
        "history": [{"video": video, "at": 5, "pos": 2.5}],
        "liked": [video], "later": [video],
        "lists": [{"id": "L", "name": "L", "videos": [video]}],
        "notes": [{"id": "N", "video": "dQw4w9WgXcQ", "at": 3, "text": "t", "made": 1}],
        "stats": [{"day": 20000, "kind": "video", "key": "k", "name": "n", "amount": 3.0}],
    });
    let tabs = json!({"tabs": [{"page": "Home", "name": "x", "pinned": true, "video": video, "queue": [video], "at": 3.5}], "here": 3});
    feed(
        |d| broken_json(&[backup.clone(), tabs.clone()], d).to_string(),
        |t| {
            let _ = crate::import::parse_backup_json(t);
            crate::kept::read_anything(t);
            bring(t);
        },
    );
    let watched = json!([{"header": "YouTube", "title": "Watched A", "titleUrl": "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "subtitles": [{"name": "A", "url": "https://www.youtube.com/channel/UCaaaaaaaaaaaaaaaaaaaaaa"}], "time": "2024-05-01T10:00:00Z"}]);
    let list = json!({"_id": "x", "playlistName": "P", "videos": [{"videoId": "dQw4w9WgXcQ", "title": "T", "lengthSeconds": 60, "published": 1_700_000_000_000_i64}]});
    let seen = json!({"_id": "y", "videoId": "dQw4w9WgXcQ", "title": "T", "lengthSeconds": "60", "watchProgress": 5.5, "timeWatched": 1_700_000_000_000_i64});
    let group = json!({"_id": "z", "name": "G", "subscriptions": [{"id": "UCaaaaaaaaaaaaaaaaaaaaaa", "name": "A"}]});
    feed(
        |d| {
            broken_json(
                &[watched.clone(), list.clone(), seen.clone(), group.clone()],
                d,
            )
            .to_string()
        },
        |t| bring(t),
    );
}

/// Whatever is brought along, only real videos and channels arrive.
fn bring(text: &str) {
    use crate::util::is_id;
    let mut all = crate::bring::Brought::default();
    all.read("Some-videos.csv", text);
    let mut data = crate::store::Data::default();
    all.merge(Default::default(), Some("G"), &mut data);
    assert!(data.subs.iter().all(|s| s.id.len() == 24));
    assert!(data
        .history
        .iter()
        .all(|h| is_id(&h.video.id) && h.pos.is_finite()));
    let lists = data.lists.iter().flat_map(|l| &l.videos);
    assert!(lists.chain(&data.later).all(|v| is_id(&v.id)));
}

/// The two files that HomeTube keeps in the download folder, where other programs can write too.
#[test]
fn folders_of_downloads() {
    use crate::downloads::{Finder, Folder};
    let root = std::path::Path::new("/v/hometube");
    let inside = |to: std::path::PathBuf| {
        let rest = to.strip_prefix(root).unwrap_or_else(|_| panic!("{to:?}"));
        let plain = |c| matches!(c, std::path::Component::Normal(_));
        assert!(rest.components().all(plain), "{to:?}");
    };
    for log in [
        r#"[["a","../../etc"]]"#,
        r#"[["a","/etc"]]"#,
        r#"[["a","b/../../c"],["b","./x"]]"#,
        r#"[["a","C:/x"],["C:","..\\.."]]"#,
    ] {
        inside(Finder::leads_to(root, log, "a/film.mp4"));
    }
    text(
        &[
            r#"[["a","b"],["b/film.mp4","c/d/film.mp4"],["c","a"]]"#,
            r#"{"own":true,"videos":[{"id":"dQw4w9WgXcQ","title":"T","length":60}]}"#,
        ],
        |t| {
            inside(Finder::leads_to(root, t, "a/film.mp4"));
            if let Some(f) = Folder::from_note(t.as_bytes(), "a") {
                assert!(f.videos.iter().all(|v| crate::util::is_id(&v.id)));
            }
        },
    );
}

#[test]
fn answers_of_the_server() {
    let video = json!({
        "type": "video", "videoId": "dQw4w9WgXcQ", "title": "T", "author": "A", "authorId": "UCaaaaaaaaaaaaaaaaaaaaaa",
        "authorVerified": true, "lengthSeconds": 60, "viewCount": 12, "viewCountText": "12", "published": 1_700_000_000,
        "publishedText": "1 day ago", "liveNow": false, "premiereTimestamp": 0,
        "videoThumbnails": [{"quality": "medium", "url": "/vi/x/m.jpg", "width": 320, "height": 180}],
        "authorThumbnails": [{"url": "https://yt3.ggpht.com/x=s48", "width": 48, "height": 48}],
    });
    let mut details = video.clone();
    let more = json!({
        "description": "0:00 A\n0:10 B\n0:20 C", "likeCount": 5, "subCountText": "1.2M", "hlsUrl": "/api/manifest/hls/x", "dashUrl": "/api/manifest/dash/x",
        "adaptiveFormats": [
            {"type": "video/mp4; codecs=\"avc1.64\"", "url": "/videoplayback?a", "itag": "137", "qualityLabel": "1080p60", "fps": 60, "bitrate": "900000", "size": "1920x1080", "clen": "5"},
            {"type": "audio/mp4; codecs=\"mp4a\"", "url": "/videoplayback?b", "itag": "140", "bitrate": "128000", "audioTrack": {"id": "en.4", "displayName": "English", "audioIsDefault": true}},
        ],
        "formatStreams": [{"type": "video/mp4", "url": "/latest_version?x", "itag": "18", "qualityLabel": "360p", "resolution": "360p"}],
        "captions": [{"label": "English", "language_code": "en", "url": "/api/v1/captions/x"}],
        "storyboards": [{"url": "/api/v1/storyboards/x", "width": 160, "height": 90, "count": 12, "interval": 5000}],
        "recommendedVideos": [video], "musicTracks": [{"song": "s", "artist": "a"}],
    });
    for (k, v) in more.as_object().unwrap() {
        details[k] = v.clone();
    }
    let seeds = [
        details,
        json!([video, {"type": "channel", "author": "A", "authorId": "UCaaaaaaaaaaaaaaaaaaaaaa", "subCount": 5, "authorThumbnails": []}, {"type": "playlist", "title": "P", "playlistId": "PL1", "videoCount": 3, "videos": [video]}]),
        json!({"author": "A", "authorId": "UCaaaaaaaaaaaaaaaaaaaaaa", "authorBanners": [{"url": "/b"}], "subCount": 4, "joined": 1, "tabs": ["videos"], "latestVideos": [video], "videos": [video], "title": "P", "playlistId": "PL1"}),
        json!({"commentCount": 5, "continuation": "x", "comments": [{"author": "a", "authorId": "UCaaaaaaaaaaaaaaaaaaaaaa", "authorThumbnails": [], "content": "x", "contentHtml": "<b>x</b>", "published": 5, "publishedText": "now", "likeCount": 2, "isPinned": true, "replies": {"replyCount": 3, "continuation": "y"}, "creatorHeart": {"creatorName": "z"}}]}),
        json!([{"videoID": "dQw4w9WgXcQ", "segments": [{"UUID": "u", "category": "sponsor", "actionType": "skip", "segment": [1.5, 9.0], "description": "d", "votes": 1}]}]),
        json!({"dQw4w9WgXcQ": {"titles": [{"title": ">T", "original": false, "votes": 3, "locked": true}], "thumbnails": [{"timestamp": 5.5, "original": false, "votes": 1, "locked": false}], "randomTime": 0.4, "videoDuration": 50.0}}),
    ];
    feed(
        |d| broken_json(&seeds, d),
        |v| {
            crate::api::read_anything(v, "http://127.0.0.1:3000");
            crate::chat::parse_chat(v, "http://127.0.0.1:3000");
            crate::sponsor::read(v, "dQw4w9WgXcQ");
            crate::dearrow::parse_branding(v, "dQw4w9WgXcQ");
        },
    );
}

#[test]
fn answers_of_youtube() {
    let all = concat!(env!("CARGO_MANIFEST_DIR"), "/src/api/youtube/answers");
    let seeds: Vec<Value> = std::fs::read_dir(all)
        .unwrap()
        .map(|f| std::fs::read(f.unwrap().path()).unwrap())
        .map(|b| serde_json::from_slice(&b).unwrap())
        .collect();
    feed(|d| broken_json(&seeds, d), crate::api::read_anything_direct);
}

#[test]
fn answers_of_yt_dlp() {
    let info = json!({
        "id": "dQw4w9WgXcQ", "title": "T", "channel": "A", "channel_id": "UCaaaaaaaaaaaaaaaaaaaaaa", "duration": 60.5, "is_live": false, "live_status": "not_live",
        "formats": [
            {"format_id": "137", "url": "https://a/v", "protocol": "https", "vcodec": "avc1.6", "acodec": "none", "height": 1080, "width": 1920, "fps": 30, "tbr": 900.5, "filesize": 500, "ext": "mp4", "dynamic_range": "HDR"},
            {"format_id": "140", "url": "https://a/a", "protocol": "https", "vcodec": "none", "acodec": "mp4a", "abr": 128.0, "language": "en", "filesize_approx": 50.5, "ext": "m4a"},
            {"format_id": "sb0", "format_note": "storyboard", "url": "https://a/b", "width": 160, "height": 90, "rows": 5, "columns": 5, "fps": 0.5, "fragments": [{"url": "https://a/b0"}, {"url": "https://a/b1"}]},
            {"format_id": "95", "url": "https://a/l.m3u8", "protocol": "m3u8_native", "vcodec": "avc1", "acodec": "mp4a", "height": 720, "tbr": 100},
        ],
        "subtitles": {"en": [{"ext": "vtt", "url": "https://a/s"}], "live_chat": []},
        "automatic_captions": {"en-orig": [{"ext": "vtt", "url": "https://a/o", "name": "English (Original)"}], "de": [{"ext": "vtt", "url": "https://a/d"}]},
    });
    feed(
        |d| broken_json(std::slice::from_ref(&info), d),
        |v| {
            crate::downloads::read_probe(v);
            let _ = crate::downloads::parse_ytdlp_details(v, "dQw4w9WgXcQ");
            crate::downloads::captions_of(v);
            assert!(crate::downloads::previews_of(v).len() <= 5000);
        },
    );
}

#[test]
fn the_lock_file() {
    let dir = std::env::temp_dir().join(format!("hometube-fuzz-lock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let lock = json!({"version": 1, "salt": "00112233445566778899aabbccddeeff", "memory": 8, "rounds": 1, "lanes": 1, "key": "00".repeat(72), "theme": "dark", "accent": 2, "zoom": 1.0});
    let whole = lock.to_string();
    feed(
        |d| {
            if d.below(2) == 0 {
                broken_json(std::slice::from_ref(&lock), d)
                    .to_string()
                    .into_bytes()
            } else {
                broken_bytes(whole.as_bytes(), d)
            }
        },
        |b| {
            std::fs::write(dir.join("lock.json"), b).unwrap();
            assert!(crate::vault::is_locked(&dir));
            crate::vault::look(&dir);
            // What asks for a lot of work is right to take long.
            let v: Value = serde_json::from_slice(b).unwrap_or_default();
            let big = |k: &str, most: f64| v[k].as_f64().is_some_and(|n| n > most);
            if !(big("memory", 9000.0) || big("rounds", 3.0) || big("lanes", 8.0)) {
                assert!(crate::vault::unlock(&dir, "a password").is_err());
            }
            crate::vault::unseal(&[7; 32], b"library", b);
        },
    );
    let _ = std::fs::remove_dir_all(&dir);
}
