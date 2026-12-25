//! With answers YouTube gave in December 2026, cut down to a few entries. The people in the
//! comments and the chat are made up.

use super::*;
use crate::locks::Mutex;
use std::io::{BufRead, BufReader, Read, Write};

fn text(name: &str) -> String {
    let all = concat!(env!("CARGO_MANIFEST_DIR"), "/src/api/youtube/answers");
    std::fs::read_to_string(format!("{all}/{name}.json")).unwrap()
}

fn answer(name: &str) -> Value {
    serde_json::from_str(&text(name)).unwrap()
}

fn found(name: &str) -> Vec<Item> {
    read::page(&answer(name)).items
}

fn videos_in(name: &str) -> Vec<Video> {
    read::videos(found(name))
}

#[test]
fn a_search_finds_videos_with_everything_a_card_shows() {
    let v = &videos_in("search")[1];
    assert_eq!((v.id.as_str(), v.length), ("YE7VzlLtp-4", 597));
    assert_eq!(
        (v.title.as_str(), v.author.as_str()),
        ("Big Buck Bunny", "Blender")
    );
    assert_eq!(v.author_id, "UCSMOQeBJ2RAnuFungnQOxLg");
    assert!(v.verified && !v.live && !v.is_short);
    assert_eq!(v.views, Some(9_070_022));
    assert_eq!(v.published_text, "18 years ago");
    assert!(v.published > 0 && v.avatar.starts_with("https://yt3.ggpht.com/"));

    let live = &videos_in("search-live")[0];
    assert!(live.live && live.length == 0);
    assert_eq!(live.views, Some(5_709));

    let tagged = &videos_in("hashtag")[0];
    assert_eq!((tagged.views, tagged.length), (Some(893_252), 911));

    let Item::Channel(c) = &found("search-channel")[1] else {
        panic!("not a channel");
    };
    assert_eq!(
        (c.name.as_str(), c.handle.as_str()),
        ("Blender", "@BlenderOfficial")
    );
    assert_eq!((c.subs, c.verified), (1_260_000, true));
}

#[test]
fn a_channel_and_its_tabs_are_read() {
    let v = answer("tab-videos");
    let c = read::channel(&v).unwrap();
    assert_eq!(
        (c.name.as_str(), c.handle.as_str()),
        ("Blender", "@BlenderOfficial")
    );
    assert_eq!((c.subs, c.videos, c.verified), (1_260_000, 1_500, true));
    assert!(c.banner.contains("googleusercontent.com") && c.desc.contains("Open Source"));
    for tab in ["videos", "shorts", "streams", "playlists"] {
        assert!(c.tabs.iter().any(|t| t == tab), "{tab} in {:?}", c.tabs);
    }
    // There nobody says whose videos these are.
    let mut page = read::page(&v);
    read::sign(&mut page.items, &c);
    let one = &read::videos(page.items)[0];
    assert_eq!((one.author.as_str(), one.length), ("Blender", 28 * 60 + 1));
    assert_eq!(
        (one.avatar.as_str(), one.views),
        (c.avatar.as_str(), Some(372_000))
    );
    // The other orders are asked for with what is behind their buttons.
    assert!(read::chip(&v, "Popular").is_some() && read::chip(&v, "").is_none());

    let shorts = videos_in("tab-shorts");
    assert!(!shorts.is_empty() && shorts.iter().all(|v| v.is_short && !v.title.is_empty()));
    assert_eq!(shorts[0].views, Some(16_000));

    let lists = found("tab-playlists");
    assert_eq!(lists.len(), 7);
    let Item::Playlist(p) = &lists[0] else {
        panic!("not a playlist");
    };
    assert_eq!((p.title.as_str(), p.count), ("Blender Conference 2026", 95));
    assert!(p.thumb.starts_with("https://i.ytimg.com/vi/"));
    // A podcast is a list too.
    assert!(matches!(&lists[6], Item::Playlist(p) if p.count == 8));
}

#[test]
fn a_mix_and_what_stands_around_a_video_are_read() {
    let mix = read::mix(&answer("mix")).unwrap();
    assert!(mix.title.starts_with("Mix - Rick Astley") && mix.count == 3);
    assert_eq!(
        (mix.videos[1].author.as_str(), mix.videos[1].length),
        ("Tiffany", 266)
    );

    let d = read::around(&answer("next"), "aqz-KE-bpKQ");
    assert_eq!(
        (d.video.author.as_str(), d.video.views),
        ("Blender", Some(23_720_972))
    );
    assert!(d.video.title.starts_with("Big Buck Bunny 60fps") && d.desc.contains("bbb3d"));
    assert_eq!(d.sub_text, "1.26M subscribers");
    let next = &d.related[0];
    assert_eq!(
        (next.author.as_str(), next.length),
        ("Inner Peace Look Inside", 13_799)
    );
    assert_eq!(
        (next.views, next.published_text.as_str()),
        (Some(19_000_000), "Streamed 2y ago")
    );
    assert!(read::is_channel(&next.author_id));
}

#[test]
fn comments_and_chats_are_read() {
    let page = read::comments(&answer("comments"));
    assert_eq!((page.total, page.comments.len()), (Some(5_287), 3));
    assert!(page.next.is_some());
    let one = &page.comments[0];
    assert_eq!(
        (one.author.as_str(), one.text.as_str()),
        ("person1", "Comment number 1")
    );
    assert_eq!(
        (one.likes, one.replies, one.when.as_str()),
        (2_000, 16, "3 years ago")
    );
    assert!(!one.replies_token.is_empty() && !one.hearted && !one.pinned);
    assert_eq!(page.comments[1].author, "@person2");

    let chat = crate::chat::parse_chat(&read::chat(&answer("chat")).unwrap(), "");
    let first = &chat.messages[0];
    assert_eq!(
        (first.author.as_str(), first.text.as_str()),
        ("@person1", "Message 1 🎧:wave:")
    );
    assert!(first.owner && first.avatar.starts_with("https://yt4.ggpht.com/"));
    assert!(chat.next.is_some() && chat.messages.len() > 1);

    assert_eq!(
        read::suggestions(&answer("suggestions"))[0],
        "blender tutorial"
    );
}

type Asked = Arc<Mutex<Vec<(String, Value)>>>;

/// Stands in for YouTube: gives these answers one after the other and notes what was asked.
fn youtube(answers: Vec<(u16, String)>) -> (YouTube, Asked) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let place = format!("http://{}", l.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let notes = asked.clone();
    std::thread::spawn(move || {
        for (status, body) in answers {
            let mut c = l.accept().unwrap().0;
            let mut from = BufReader::new(c.try_clone().unwrap());
            let (mut path, mut long) = (String::new(), 0);
            for line in from.by_ref().lines().map_while(Result::ok) {
                let line = line.to_lowercase();
                if let Some(n) = line.strip_prefix("content-length: ") {
                    long = n.parse().unwrap();
                } else if line.is_empty() {
                    break;
                } else if path.is_empty() {
                    path = line.split(' ').nth(1).unwrap().into();
                }
            }
            let mut with = vec![0; long];
            from.read_exact(&mut with).unwrap();
            notes
                .lock()
                .push((path, serde_json::from_slice(&with).unwrap()));
            write!(
                c,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let client = Client::new(&Rule::default(), Patience::default());
    (YouTube::at(client, &place), asked)
}

#[test]
fn lists_go_on_where_the_last_part_ended() {
    let part = |n: usize| {
        (200, json!({"onResponseReceivedActions": [
        {"appendContinuationItemsAction": {"continuationItems": [
            {"videoRenderer": {"videoId": format!("video{n:06}"), "title": {"simpleText": "One"}}},
            {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": format!("after{n}")}}}}
        ]}}]}).to_string())
    };
    let (yt, asked) = youtube(vec![(200, text("search")), part(2), part(3)]);
    let first = yt.search("bunny", "&type=video", Cursor::Page(1)).unwrap();
    let token = first.next.unwrap();
    let next = yt
        .search("bunny", "&type=video", Cursor::Token(token.clone()))
        .unwrap();
    assert_eq!(
        (next.items.len(), next.next.as_deref()),
        (1, Some("after2"))
    );
    yt.search("bunny", "", Cursor::Token("after2".into()))
        .unwrap();
    let asked = asked.lock();
    assert!(asked[0].0.starts_with("/search") && asked[0].1["params"] == "EgIQAQ==");
    assert_eq!(asked[1].1["continuation"], token.as_str());
    // Nothing by which the person could be known again goes along.
    for (_, with) in asked.iter() {
        let client = with["context"]["client"].as_object().unwrap();
        let sent: Vec<&str> = client.keys().map(String::as_str).collect();
        assert_eq!(sent, ["clientName", "clientVersion", "gl", "hl"]);
    }
}

#[test]
fn a_long_playlist_is_read_to_its_end() {
    let last = json!({"onResponseReceivedActions": [{"appendContinuationItemsAction": {"continuationItems": [
        {"playlistVideoRenderer": {"videoId": "lastvideo01", "title": {"simpleText": "The last"}}}
    ]}}]});
    let (yt, asked) = youtube(vec![(200, text("playlist")), (200, last.to_string())]);
    let p = yt.playlist("PLa1F2ddGya_87HJ72v_IgKUTNLIXSMfvB").unwrap();
    assert_eq!(
        (p.title.as_str(), p.author.as_str(), p.count),
        ("Blender Today LIVE", "Blender", 320)
    );
    assert_eq!(p.videos.last().unwrap().title, "The last");
    assert_eq!(p.videos.len(), 4);
    assert_eq!(
        asked.lock()[0].1["browseId"],
        "VLPLa1F2ddGya_87HJ72v_IgKUTNLIXSMfvB"
    );
    // Half of a list is better than none.
    let (yt, _) = youtube(vec![(200, text("playlist")), (500, String::new())]);
    assert_eq!(
        yt.playlist("PLa1F2ddGya_87HJ72v_IgKUTNLIXSMfvB")
            .unwrap()
            .videos
            .len(),
        3
    );
}

#[test]
fn what_goes_wrong_is_said_in_words() {
    let gone = json!({"alerts": [{"alertRenderer": {"type": "ERROR", "text": {"simpleText": "This channel does not exist."}}}]});
    let id = "UCSMOQeBJ2RAnuFungnQOxLg";
    for (status, body, why) in [
        (200, gone.to_string(), "does not exist"),
        (200, "<html>".into(), "newer HomeTube"),
        (200, "{}".into(), "newer HomeTube"),
        (429, "{}".into(), "asked too often"),
        (503, String::new(), "broken at YouTube"),
    ] {
        let (yt, _) = youtube(vec![(status, body)]);
        let e = yt.channel(id).unwrap_err();
        assert!(e.contains(why), "{status}: {e}");
    }
    let (yt, asked) = youtube(vec![]);
    for odd in ["", "../x", "UC123", "https://example.com"] {
        assert!(yt.channel(odd).is_err());
    }
    assert!(yt.playlist("a b&c").is_err());
    assert!(asked.lock().is_empty());
}

#[test]
fn a_video_that_does_not_play_can_still_be_read_about() {
    let around = || Ok(read::around(&answer("next"), "aqz-KE-bpKQ"));
    let how = || {
        let mut d = Details {
            qualities: vec![Quality::file("http://127.0.0.1/v", 360)],
            ..Default::default()
        };
        d.video.title = "From yt-dlp".into();
        Ok(d)
    };
    let d = together(around(), how()).unwrap();
    assert_eq!(
        (d.video.title.as_str(), d.video.author.as_str()),
        ("From yt-dlp", "Blender")
    );
    assert!(!d.related.is_empty() && d.problem.is_none());
    let mut live = how().unwrap();
    (live.video.live, live.video.title) = (true, "Big Buck Bunny 2026-12-25 05:30".into());
    let d = together(around(), Ok(live)).unwrap();
    assert!(
        d.video.title.starts_with("Big Buck Bunny 60fps"),
        "without the date"
    );
    let d = together(around(), Err("Private video.".into())).unwrap();
    assert_eq!(d.problem.as_deref(), Some("Private video."));
    assert!(together(Err("offline".into()), how())
        .unwrap()
        .related
        .is_empty());
    let e = together(Err("offline".into()), Err("Private video.".into()));
    assert_eq!(e.unwrap_err(), "Private video.");
}

#[test]
fn pictures_only_come_from_youtube() {
    for (saved, now) in [
        ("https://yt3.ggpht.com/a=s88", "https://yt3.ggpht.com/a=s88"),
        (
            "//yt3.googleusercontent.com/a",
            "https://yt3.googleusercontent.com/a",
        ),
        (
            "http://127.0.0.1:28473/ggpht/a=s88",
            "https://yt3.ggpht.com/a=s88",
        ),
        (
            "https://my.example/vi/abc/hq720.jpg",
            "https://i.ytimg.com/vi/abc/hq720.jpg",
        ),
        ("/vi/abc/hq720.jpg", "https://i.ytimg.com/vi/abc/hq720.jpg"),
        (
            "http://i.ytimg.com/vi/a.jpg",
            "https://i.ytimg.com/vi/a.jpg",
        ),
    ] {
        assert_eq!(picture(saved).as_deref(), Some(now), "{saved}");
    }
    for other in [
        "https://example.com/face.png",
        "https://ggpht.com.example.com/a",
        "https://notggpht.com/a",
        "file:///etc/passwd",
        "",
    ] {
        assert_eq!(picture(other), None, "{other}");
    }
}
