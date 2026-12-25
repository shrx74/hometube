use super::invidious::*;
use super::*;
use crate::locks::Mutex;

const B: &str = "http://127.0.0.1:3000";

#[test]
fn saved_pictures_follow_the_server() {
    let new = DEFAULT_SERVER;
    assert_eq!(
        moved_url(new, "http://127.0.0.1:3000/vi/a/b.jpg"),
        format!("{new}/vi/a/b.jpg")
    );
    for other in [
        "http://127.0.0.1:30001/vi/a.jpg",
        "https://a.example/vi/a.jpg",
    ] {
        assert_eq!(moved_url(new, other), other);
    }
}

#[test]
fn addresses_go_through_the_local_server() {
    assert_eq!(
        fix_url(B, "https://yt3.ggpht.com/ytc/abc=s88"),
        format!("{B}/ggpht/ytc/abc=s88")
    );
    assert_eq!(
        fix_url(B, "/videoplayback?x=1"),
        format!("{B}/videoplayback?x=1")
    );
    assert_eq!(
        fix_url(B, "http://localhost/vi/a/b.jpg"),
        format!("{B}/vi/a/b.jpg")
    );
    let direct = "https://r1---sn.googlevideo.com/videoplayback?x=1";
    assert_eq!(fix_url(B, direct), direct);
}

#[test]
fn streams_and_multi_track_audio_are_chosen_sensibly() {
    let v: Value = serde_json::json!({
        "videoId": "aaaaaaaaaaa", "title": "t", "lengthSeconds": 60, "viewCount": 5,
        "adaptiveFormats": [
            {"type": "video/mp4; codecs=\"avc1\"", "url": "/videoplayback?1", "qualityLabel": "1080p60", "fps": 60},
            {"type": "video/webm; codecs=\"vp9\"", "url": "/videoplayback?2", "qualityLabel": "1080p60", "fps": 60},
            {"type": "video/mp4; codecs=\"avc1\"", "url": "/videoplayback?3", "qualityLabel": "720p", "fps": 30},
            {"type": "audio/mp4; codecs=\"mp4a\"", "url": "/videoplayback?dub_es", "bitrate": "130000", "audioTrack": {"id": "es.3", "displayName": "Spanish"}},
            {"type": "audio/webm; codecs=\"opus\"", "url": "/videoplayback?orig_en&drc=1", "bitrate": "140000", "audioTrack": {"id": "en.4", "displayName": "English original", "audioIsDefault": true}},
            {"type": "audio/webm; codecs=\"opus\"", "url": "/videoplayback?orig_en", "bitrate": "128000", "audioTrack": {"id": "en.4", "displayName": "English original", "audioIsDefault": true}},
        ],
        "formatStreams": [{"type": "video/mp4", "url": "/videoplayback?4", "qualityLabel": "360p"}],
    });
    let d = details(&v, B);
    let labels: Vec<&str> = d.qualities.iter().map(|q| q.label.as_str()).collect();
    assert_eq!(labels, ["1080p60", "720p", "360p"]);
    assert!(d.qualities[0].url.ends_with("?2"));
    assert!(d.qualities[2].has_audio);
    // Retains all distinct audio tracks (non-DRC original, DRC original, Spanish dub).
    assert_eq!(d.audio_tracks.len(), 3);
    // Default chooses original non-DRC.
    let default_i = select_audio_track(&d.audio_tracks, "").unwrap();
    assert!(d.audio_tracks[default_i].is_original);
    assert!(!d.audio_tracks[default_i].is_drc);
    assert!(d.audio.unwrap().ends_with("?orig_en"));
    // Preferred language chooses Spanish dub over original.
    let es_i = select_audio_track(&d.audio_tracks, "es").unwrap();
    assert_eq!(d.audio_tracks[es_i].lang, "es");
    assert!(d.audio_tracks[es_i].url.ends_with("?dub_es"));
}

#[test]
fn the_original_sound_comes_first_and_the_evened_out_one_last() {
    let track = |label: &str, is_original, is_drc, bitrate| AudioTrack {
        url: String::new(),
        label: label.into(),
        lang: String::new(),
        codec: String::new(),
        bitrate,
        is_original,
        is_drc,
    };
    let mut all = [
        track("dubbed, evened out", false, true, 900),
        track("dubbed", false, false, 100),
        track("original, evened out", true, true, 900),
        track("original, small", true, false, 50),
        track("original", true, false, 100),
    ];
    sort_tracks(&mut all);
    let order = all.map(|t| t.label);
    assert_eq!(
        order,
        [
            "original",
            "original, small",
            "original, evened out",
            "dubbed",
            "dubbed, evened out"
        ]
    );
}

#[test]
fn a_label_begins_with_its_height() {
    assert_eq!(label_height("1080p60 HDR"), Some(1080));
    for odd in ["", "HD 720p", "99999999999999999999p"] {
        assert_eq!(label_height(odd), None, "{odd}");
    }
}

#[test]
fn cancelling_is_noticed() {
    let tok = CancelToken::new();
    assert!(!tok.is_cancelled());
    tok.cancel();
    assert!(tok.is_cancelled());
}

/// Answers each address by `what` and notes what was asked.
fn server(
    what: impl Fn(&str) -> (u16, &'static str) + Send + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let notes = asked.clone();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let lines: Vec<String> = BufReader::new(c.try_clone().unwrap())
                .lines()
                .map_while(Result::ok)
                .take_while(|l| !l.is_empty())
                .collect();
            let path = lines[0].split(' ').nth(1).unwrap().to_string();
            let (status, body) = what(&path);
            notes.lock().push(path);
            let _ = write!(
                c,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (at, asked)
}

#[test]
fn one_refused_video_does_not_hand_everything_to_the_backup_server() {
    let (backup, asked) = server(|_| (200, r#"{"videoId": "aaaaaaaaaaa"}"#));
    for answer in [
        r#"{"error": "Sign in to confirm you're not a bot"}"#,
        // From something in front of the server.
        "<html>Bad gateway</html>",
        "",
    ] {
        asked.lock().clear();
        let (own, _) = server(move |p| {
            if p.contains("/videos/") {
                (500, answer)
            } else {
                (200, "[]")
            }
        });
        let api = Api::with_servers(vec![own.clone(), backup.clone()], "");
        assert!(api.details("aaaaaaaaaaa", true).is_ok());
        assert_eq!(api.active_server(), (own, false), "{answer}");
        api.search("private words", "", Cursor::Page(1)).unwrap();
        assert_eq!(asked.lock().len(), 1, "only the video");
    }
    // One that is gone is still replaced.
    let api = Api::with_servers(vec!["http://127.0.0.1:9".into(), backup.clone()], "");
    let _ = api.details("aaaaaaaaaaa", true);
    assert_eq!(api.active_server(), (backup, true));
}

#[test]
fn a_saved_proxy_that_cannot_be_read_stops_requests_to_the_outside() {
    let (own, asked) = server(|_| (200, "hi"));
    let api = Api::with_servers(vec![own.clone()], "sock5://127.0.0.1:9050");
    let e = api.outside("http://outside.invalid/").unwrap_err();
    assert!(e.contains("proxy"), "{e}");
    assert!(api.outside(&own).is_ok());
    assert_eq!(asked.lock().len(), 1);
}

#[test]
fn pictures_out_of_other_files_come_from_the_own_server() {
    let (own, asked) = server(|_| (200, "hi"));
    let api = Api::with_servers(vec![own.clone()], "");
    for url in [
        "https://yt3.ggpht.com/abc=s88",
        "https://yt3.googleusercontent.com/abc=s88",
        "http://old-server.invalid/ggpht/abc=s88",
    ] {
        api.bytes(url).unwrap();
        assert_eq!(asked.lock().pop().unwrap(), "/ggpht/abc=s88");
        assert_eq!(api.at_home(url), Some(format!("{own}/ggpht/abc=s88")));
    }
    assert_eq!(api.at_home("http://elsewhere.invalid/a.jpg"), None);
    let (stranger, told) = server(|_| (200, "hi"));
    assert!(api.bytes(&format!("{stranger}/you.png")).is_err());
    assert!(api.own_text(&format!("{stranger}/words.vtt")).is_err());
    assert!(api.own_text(&format!("{own}/words.vtt")).is_ok());
    assert!(told.lock().is_empty(), "nobody else is asked");
    assert_eq!(api.at_home(&format!("{own}0/a.jpg")), None);
}

#[test]
fn better_thumbnails_come_from_dearrow_itself() {
    let (own, asked) = server(|_| (200, "hi"));
    // A proxy that nobody can use, so that nothing goes out.
    let api = Api::with_servers(vec![own], "http://127.0.0.1:9");
    let url = format!("{}?videoID=aaaaaaaaaaa", crate::dearrow::THUMB_CDN);
    assert!(api.bytes(&url).is_err());
    assert!(asked.lock().is_empty(), "the own server doesn't have them");
}

#[test]
fn a_new_proxy_that_cannot_be_read_stops_requests_to_the_outside() {
    let api = Api::with_servers(vec!["http://127.0.0.1:9".into()], "");
    assert!(api.set_proxy("couldn't be read: 5").is_err());
    let e = api.outside("http://outside.invalid/").unwrap_err();
    assert!(e.contains("proxy"), "it was tried without one: {e}");
}

#[test]
fn lists_of_pieces_are_asked_for_through_the_server() {
    let (own, _) = server(|_| {
        (
            200,
            r#"{"videoId": "aaaaaaaaaaa", "liveNow": true, "hlsUrl": "/api/manifest/hls_variant/a?b=c", "dashUrl": "/api/manifest/dash/id/a"}"#,
        )
    });
    let api = Api::with_servers(vec![own.clone()], "");
    let d = api.details("aaaaaaaaaaa", true).unwrap();
    let (dash, hls) = (d.dash.unwrap(), d.hls.unwrap());
    assert_eq!(dash, format!("{own}/api/manifest/dash/id/a?local=true"));
    assert_eq!(
        hls,
        format!("{own}/api/manifest/hls_variant/a?b=c&local=true")
    );
    assert_eq!(local_list(&own, &hls), hls);
    let d = api.details("aaaaaaaaaaa", false).unwrap();
    assert!(!d.dash.unwrap().contains("local"));
}

#[test]
fn chapters_and_previews() {
    let c = chapters("Hi\n0:00 Intro\n1:30 - Middle\n(2:05) End\nsee 9:99", 200);
    assert_eq!(
        c,
        vec![
            (0.0, "Intro".into()),
            (90.0, "Middle".into()),
            (125.0, "End".into())
        ]
    );
    assert!(chapters("1:00 only\n2:00 two\n3:00 three", 400).is_empty());
    let p = parse_previews(
        "WEBVTT\n\n00:00:00.000 --> 00:00:05.000\n/sb/i/a/b/M0.jpg?q#xywh=160,0,160,90\n",
        B,
    );
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].rect, [160.0, 0.0, 160.0, 90.0]);
    assert_eq!(p[0].to, 5.0);
}

#[test]
fn is_http_url_checks_edge_cases() {
    assert!(is_http_url("http://127.0.0.1:28473/api/v1/stats"));
    assert!(is_http_url("https://example.com/path?x=1#y"));
    assert!(is_http_url("HTTP://EXAMPLE.COM/a"));
    assert!(is_http_url("HTTPS://example.com"));
    assert!(!is_http_url(""));
    assert!(!is_http_url(" https://example.com"));
    assert!(!is_http_url("https://example.com "));
    assert!(!is_http_url("https://example.com/a\nb"));
    assert!(!is_http_url("https://example.com/a\rb"));
    assert!(!is_http_url("https://example.com/a\0b"));
    assert!(!is_http_url("https:///foo"));
    assert!(!is_http_url("https://?q=1"));
    assert!(!is_http_url("https://"));
    assert!(!is_http_url("file:///etc/passwd"));
    assert!(!is_http_url("av://lavfi:testsrc"));
}

#[test]
fn fix_url_rejects_non_http_and_accepts_safe_urls() {
    assert_eq!(fix_url(B, "file:///etc/passwd"), "");
    assert_eq!(fix_url(B, "av://lavfi:testsrc"), "");
    assert_eq!(fix_url(B, "edl://foo"), "");
    assert_eq!(fix_url("not-http", "/etc/passwd"), "");
    assert_eq!(
        fix_url(B, "http://example.com/stream"),
        "http://example.com/stream"
    );
    assert_eq!(
        fix_url(B, "https://example.com/stream"),
        "https://example.com/stream"
    );
    assert_eq!(fix_url(B, "//cdn.example/x"), "https://cdn.example/x");
    assert_eq!(
        fix_url(B, "/videoplayback?id=1"),
        format!("{B}/videoplayback?id=1")
    );
}

#[test]
fn items_validates_video_ids() {
    let data = serde_json::json!([
        {"type": "video", "videoId": "file:/etc/passwd", "title": "bad1"},
        {"type": "video", "videoId": "../secret", "title": "bad2"},
        {"type": "video", "videoId": "-exec", "title": "bad3"},
        {"type": "video", "videoId": "", "title": "bad4"},
        {"type": "video", "videoId": "dQw4w9WgXcQ", "title": "good"},
    ]);
    let parsed = items(&data, B);
    assert_eq!(parsed.len(), 1);
    match &parsed[0] {
        Item::Video(v) => assert_eq!(v.id, "dQw4w9WgXcQ"),
        other => panic!("expected video, got {other:?}"),
    }
}

#[test]
fn a_number_from_the_server_comes_with_words() {
    for status in [400, 403, 404, 418, 429, 500, 502, 503] {
        let said = answered(status);
        assert!(said.ends_with(&format!(" ({status}).")), "{said}");
    }
    let own = |s: &str| sentence(s.into());
    assert_eq!(own("Video unavailable"), "Video unavailable.");
    assert_eq!(own("Not now!"), "Not now!");
    assert_eq!(own("Gone."), "Gone.");
}
