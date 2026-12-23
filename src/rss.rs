//! Fast concurrent Atom/RSS subscription feed fetcher using Invidious's proxied
//! `/feed/channel/{id}` endpoint with conditional `ETag`/`If-Modified-Since` headers
//! and cache merging.

use crate::api::{is_short, Api, CancelToken, ConditionalResponse, Video};
use crate::db::FeedMeta;
use crate::store::Sub;
use std::collections::{HashMap, HashSet};

/// Outcome of refreshing a single subscribed channel's RSS feed.
pub struct ChannelRefresh {
    pub channel_id: String,
    /// `None` means HTTP 304 Not Modified (existing cached entries stay valid).
    pub videos: Option<Vec<Video>>,
    pub meta: Option<FeedMeta>,
}

/// Fetches RSS feeds concurrently for all `subs`, using conditional headers from `meta_map`.
/// `cached` is what is known already; its videos are sorted out along the way.
pub fn fetch_all(
    api: &Api,
    subs: &[Sub],
    meta_map: &HashMap<String, FeedMeta>,
    cached: &[Video],
    cancel: &CancelToken,
) -> (Vec<ChannelRefresh>, Option<String>) {
    let jobs: Vec<Box<dyn FnOnce() -> Result<ChannelRefresh, String> + Send>> = subs
        .iter()
        .map(|s| {
            let api = api.clone();
            let sub = s.clone();
            let meta = meta_map.get(&sub.id).cloned().unwrap_or_default();
            let cancel = cancel.clone();
            let known: Vec<Video> = cached
                .iter()
                .filter(|v| v.author_id == s.id)
                .cloned()
                .collect();
            Box::new(move || {
                if cancel.is_cancelled() {
                    return Err("Cancelled".into());
                }
                fetch_channel(&api, &sub, &meta, known)
            }) as Box<dyn FnOnce() -> Result<ChannelRefresh, String> + Send>
        })
        .collect();
    Api::many_cancellable(jobs, cancel)
}

fn fetch_channel(
    api: &Api,
    sub: &Sub,
    prev: &FeedMeta,
    known: Vec<Video>,
) -> Result<ChannelRefresh, String> {
    let url = format!("{}/feed/channel/{}", api.base(), sub.id);
    let (mut fresh, mut meta, mut failed) = (Vec::new(), None, None);
    let mut unchanged = false;
    match api.get_conditional(&url, &prev.etag, &prev.last_modified, 20) {
        Ok(ConditionalResponse::NotModified) => unchanged = true,
        Ok(ConditionalResponse::Body {
            text,
            etag,
            last_modified,
        }) => match parse_atom(&text, sub) {
            Ok(videos) => {
                fresh = videos;
                // An empty answer isn't worth remembering.
                if !fresh.is_empty() && !(etag.is_empty() && last_modified.is_empty()) {
                    meta = Some(FeedMeta {
                        etag,
                        last_modified,
                        updated_at: crate::util::now(),
                    });
                }
            }
            Err(e) => failed = Some(e),
        },
        Err(e) => failed = Some(e),
    }
    let no_feed = fresh.is_empty() && !unchanged;
    let mut all = merge_videos(known, fresh, KEPT);

    // The feed doesn't say what is a Short, and sometimes comes back empty. The channel's own
    // lists fill in both, and are only asked when something is open.
    if no_feed || all.iter().any(unsettled) {
        let tabs = Tabs::fetch(api, &sub.id, &all);
        if no_feed {
            match &tabs {
                Some(t) => {
                    let have: HashSet<String> = all.iter().map(|v| v.id.clone()).collect();
                    // Their dates are rough ("5 days ago"), so known videos keep theirs.
                    let new = t.listed.iter().filter(|v| !have.contains(&v.id)).take(15);
                    let new = new.cloned().map(|mut v| {
                        v.avatar = sub.avatar.clone();
                        v
                    });
                    all = merge_videos(all.clone(), new.collect(), KEPT);
                }
                None if failed.is_some() => return Err(failed.unwrap_or_default()),
                None => {}
            }
        }
        if let Some(t) = &tabs {
            t.settle(&mut all);
        }
        // What the lists leave open is looked up by itself, a few at a time.
        for v in all.iter_mut().filter(|v| unsettled(v) && !v.live).take(6) {
            if let Ok(d) = api.details(&v.id, false) {
                let d = d.video;
                v.is_short = !d.live && !d.upcoming && (1..=LONGEST_SHORT).contains(&d.length);
                v.length = d.length;
                (v.live, v.upcoming) = (d.live, d.upcoming);
            }
        }
    }
    Ok(ChannelRefresh {
        channel_id: sub.id.clone(),
        videos: (!all.is_empty()).then_some(all),
        meta,
    })
}

/// As many videos as are kept of one channel.
const KEPT: usize = 60;

/// Shorts last up to three minutes.
const LONGEST_SHORT: i64 = 180;

/// Nobody has said yet what kind of video this is.
fn unsettled(v: &Video) -> bool {
    !is_short(v) && v.length == 0 && !v.upcoming
}

/// What a channel's own lists say. "Videos" and "Live" never contain a Short, so a recent video
/// that is in neither must be one. That also works where the server can't read the Shorts list.
struct Tabs {
    listed: Vec<Video>,
    shorts: HashSet<String>,
    /// Both lists were read without gaps, back to this time.
    back_to: Option<i64>,
}

impl Tabs {
    fn fetch(api: &Api, channel: &str, all: &[Video]) -> Option<Self> {
        let (mut listed, count, mut clean) = api.whole_tab(channel, "videos").ok()?;
        let mut back_to = oldest(&listed);
        let in_list = |l: &[Video], v: &Video| l.iter().any(|x| x.id == v.id);
        let mut shorts = HashSet::new();
        if all.iter().any(|v| unsettled(v) && !in_list(&listed, v)) {
            match api.whole_tab(channel, "streams") {
                Ok((streams, _, ok)) => {
                    clean &= ok;
                    back_to = back_to.max(oldest(&streams));
                    listed.extend(streams);
                }
                Err(_) => clean = false,
            }
            // An empty or damaged list proves nothing by itself.
            if count == 0 || !clean {
                if let Ok((s, n, _)) = api.whole_tab(channel, "shorts") {
                    clean &= n > 0;
                    shorts = s.into_iter().map(|v| v.id).collect();
                } else {
                    clean = false;
                }
            }
        }
        Some(Tabs {
            listed,
            shorts,
            back_to: clean.then_some(back_to),
        })
    }

    fn settle(&self, all: &mut [Video]) {
        for v in all.iter_mut() {
            if let Some(t) = self.listed.iter().find(|t| t.id == v.id) {
                v.is_short = false;
                v.length = t.length;
                v.views = t.views.or(v.views);
                (v.live, v.upcoming) = (t.live, t.upcoming);
            } else if unsettled(v) {
                v.is_short =
                    self.shorts.contains(&v.id) || self.back_to.is_some_and(|t| v.published > t);
            }
        }
    }
}

/// How far back a list reaches. A short list is all there is.
fn oldest(list: &[Video]) -> i64 {
    if list.len() < 20 {
        return i64::MIN;
    }
    list.iter().map(|v| v.published).min().unwrap_or(i64::MIN)
}

/// Parses a YouTube / Invidious Atom feed XML into `Video` entries.
pub fn parse_atom(xml: &str, sub: &Sub) -> Result<Vec<Video>, String> {
    let doc =
        roxmltree::Document::parse(xml).map_err(|e| format!("Couldn't parse RSS feed: {e}"))?;
    let feed_author = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name("author"))
        .and_then(|a| a.children().find(|n| n.has_tag_name("name")))
        .and_then(|n| n.text())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&sub.name);

    let mut out = Vec::new();
    for entry in doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("entry"))
    {
        let mut id = child_text(&entry, "videoId");
        if id.is_empty() {
            let raw = child_text(&entry, "id");
            if let Some(stripped) = raw.strip_prefix("yt:video:") {
                id = stripped.trim().to_string();
            }
        }
        if !crate::util::is_id(&id) {
            continue;
        }
        let title = child_text(&entry, "title");
        let author = entry
            .children()
            .find(|n| n.has_tag_name("author"))
            .and_then(|a| a.children().find(|n| n.has_tag_name("name")))
            .and_then(|n| n.text())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(feed_author)
            .to_string();
        let author_id = {
            let cid = child_text(&entry, "channelId");
            if cid.is_empty() {
                sub.id.clone()
            } else {
                cid
            }
        };
        let pub_str = child_text(&entry, "published");
        let published = parse_rfc3339(&pub_str).unwrap_or(0);
        let mut desc = String::new();
        let mut views = None;
        if let Some(group) = entry.children().find(|n| n.has_tag_name("group")) {
            desc = child_text(&group, "description");
            if let Some(comm) = group.children().find(|n| n.has_tag_name("community")) {
                if let Some(stats) = comm.children().find(|n| n.has_tag_name("statistics")) {
                    if let Some(v) = stats.attribute("views").and_then(|s| s.parse::<i64>().ok()) {
                        views = Some(v);
                    }
                }
            }
        }
        // Check if link points to `/shorts/` so Block Shorts catches shorts even when RSS omits duration.
        let is_shorts_link = entry
            .children()
            .filter(|n| n.has_tag_name("link"))
            .filter_map(|n| n.attribute("href"))
            .any(|h| h.contains("/shorts/"));
        out.push(Video {
            id,
            title,
            author,
            author_id,
            avatar: sub.avatar.clone(),
            verified: false,
            length: if is_shorts_link { 30 } else { 0 },
            views,
            views_text: String::new(),
            published,
            published_text: String::new(),
            live: false,
            upcoming: false,
            is_short: is_shorts_link,
            desc: desc.chars().take(200).collect(),
        });
    }
    Ok(out)
}

fn child_text(node: &roxmltree::Node<'_, '_>, local_name: &str) -> String {
    node.children()
        .find(|n| n.tag_name().name() == local_name)
        .and_then(|n| n.text())
        .map(str::trim)
        .unwrap_or("")
        .to_string()
}

/// Merges freshly fetched videos with previously cached videos, deduplicating by video ID
/// (preferring newer/richer metadata) and sorting newest-first.
pub fn merge_videos(cached: Vec<Video>, fresh: Vec<Video>, limit: usize) -> Vec<Video> {
    let mut map: HashMap<String, Video> = HashMap::new();
    for v in cached {
        if !v.id.is_empty() {
            map.insert(v.id.clone(), v);
        }
    }
    for mut v in fresh {
        if v.id.is_empty() {
            continue;
        }
        if let Some(old) = map.get(&v.id) {
            // Once the length is known, so is the kind.
            if v.length == 0 {
                v.is_short |= old.is_short;
                v.length = old.length;
            }
            if v.avatar.is_empty() && !old.avatar.is_empty() {
                v.avatar = old.avatar.clone();
            }
            if v.views.is_none() && old.views.is_some() {
                v.views = old.views;
            }
        }
        map.insert(v.id.clone(), v);
    }
    let mut all: Vec<Video> = map.into_values().collect();
    all.sort_by_key(|v| std::cmp::Reverse(v.published));
    all.truncate(limit);
    all
}

/// Parses an RFC 3339 timestamp like `"2026-12-20T14:30:05+00:00"` or `"...Z"` into Unix seconds.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let s = s.trim();
    let (date_part, rest) = s.split_once('T').or_else(|| s.split_once('t'))?;
    let mut d = date_part.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let part = |t: &str, most: i64| t.parse().ok().filter(|n| (0..=most).contains(n));

    let (time_part, tz_offset) =
        if let Some(t) = rest.strip_suffix('Z').or_else(|| rest.strip_suffix('z')) {
            (t, 0i64)
        } else if let Some(idx) = rest.rfind(['+', '-']) {
            let t = &rest[..idx];
            let tz = &rest[idx..];
            let sign = if tz.starts_with('-') { -1 } else { 1 };
            let mut p = tz[1..].split(':');
            let th = part(p.next()?, 23)?;
            let tm = part(p.next().unwrap_or("0"), 59)?;
            (t, sign * (th * 3600 + tm * 60))
        } else {
            (rest, 0)
        };
    let time_main = time_part.split('.').next().unwrap_or(time_part);
    let mut tp = time_main.split(':');
    let hour = part(tp.next()?, 24)?;
    let min = part(tp.next()?, 59)?;
    // 60 for a leap second.
    let sec = part(tp.next().unwrap_or("0"), 60)?;

    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + min * 60 + sec - tz_offset)
}

/// Howard Hinnant's civil-from-days inverse: days since 1970-01-01.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_atom_feed_and_timestamps() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns:yt="http://www.youtube.com/xml/schemas/2015"
      xmlns:media="http://search.yahoo.com/mrss/"
      xmlns="http://www.w3.org/2005/Atom">
  <title>Tech Channel</title>
  <author><name>Tech Channel</name></author>
  <entry>
    <id>yt:video:abc12345678</id>
    <yt:videoId>abc12345678</yt:videoId>
    <yt:channelId>UCtest123</yt:channelId>
    <title>Building a Rust App</title>
    <link rel="alternate" href="https://www.youtube.com/watch?v=abc12345678"/>
    <published>2026-12-21T00:00:00+00:00</published>
    <media:group>
      <media:description>Deep dive into Rust.</media:description>
      <media:community>
        <media:statistics views="42100"/>
      </media:community>
    </media:group>
  </entry>
  <entry>
    <id>yt:video:short123456</id>
    <yt:videoId>short123456</yt:videoId>
    <title>Quick Tip</title>
    <link rel="alternate" href="https://www.youtube.com/shorts/short123456"/>
    <published>2026-12-20T12:00:00Z</published>
  </entry>
</feed>"#;
        let sub = Sub {
            id: "UCtest123".into(),
            name: "Tech Channel".into(),
            avatar: "http://127.0.0.1:3000/ggpht/a.jpg".into(),
        };
        let videos = parse_atom(xml, &sub).unwrap();
        assert_eq!(videos.len(), 2);
        assert_eq!(videos[0].id, "abc12345678");
        assert_eq!(videos[0].title, "Building a Rust App");
        assert_eq!(videos[0].views, Some(42_100));
        assert_eq!(videos[0].published, 1_797_811_200);
        assert_eq!(videos[0].desc, "Deep dive into Rust.");
        assert!(!videos[0].is_short);
        assert!(videos[1].is_short);
        assert!(is_short(&videos[1]));
    }

    #[test]
    fn skips_malformed_or_malicious_video_ids() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns:yt="http://www.youtube.com/xml/schemas/2015"
      xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <yt:videoId>file:/etc/passwd</yt:videoId>
    <title>Bad Entry</title>
    <published>2026-12-21T00:00:00Z</published>
  </entry>
  <entry>
    <yt:videoId>v1111111111</yt:videoId>
    <title>Good Entry</title>
    <published>2026-12-21T00:00:00Z</published>
  </entry>
</feed>"#;
        let sub = Sub {
            id: "UCtest123".into(),
            name: "Tech Channel".into(),
            avatar: String::new(),
        };
        let videos = parse_atom(xml, &sub).unwrap();
        assert_eq!(videos.len(), 1);
        assert_eq!(videos[0].id, "v1111111111");
    }

    fn at(id: &str, published: i64, length: i64) -> Video {
        Video {
            id: id.into(),
            published,
            length,
            ..Default::default()
        }
    }

    #[test]
    fn what_the_video_list_leaves_out_is_a_short() {
        let mut all = vec![
            at("long", 90, 0),
            at("short", 80, 0),
            at("stream", 70, 0),
            at("old", 5, 0),
        ];
        // Marked wrongly before; the list knows better.
        all[0].is_short = true;
        let mut tabs = Tabs {
            listed: vec![at("long", 91, 1500), at("stream", 71, 9000)],
            shorts: HashSet::new(),
            back_to: Some(10),
        };
        tabs.settle(&mut all);
        let kinds: Vec<(bool, i64)> = all.iter().map(|v| (v.is_short, v.length)).collect();
        assert_eq!(kinds, [(false, 1500), (true, 0), (false, 9000), (false, 0)]);
        assert!(unsettled(&all[3]), "older than the list reaches");

        // A list with gaps proves nothing; the Shorts list still does.
        tabs.back_to = None;
        tabs.shorts.insert("b".into());
        let mut all = vec![at("a", 80, 0), at("b", 80, 0)];
        tabs.settle(&mut all);
        assert!(!all[0].is_short && all[1].is_short);
    }

    #[test]
    fn a_known_length_corrects_an_old_mark() {
        let mut old = at("a", 80, 0);
        old.is_short = true;
        assert!(merge_videos(vec![old.clone()], vec![at("a", 80, 0)], 9)[0].is_short);
        assert!(!merge_videos(vec![old], vec![at("a", 80, 1500)], 9)[0].is_short);
    }

    #[test]
    fn merges_cached_and_fresh_preserving_metadata() {
        let cached = vec![
            Video {
                id: "v1111111111".into(),
                title: "Old Title".into(),
                length: 620,
                published: 100,
                avatar: "http://a/1.png".into(),
                is_short: false,
                ..Default::default()
            },
            Video {
                id: "v2222222222".into(),
                title: "Older".into(),
                published: 50,
                is_short: false,
                ..Default::default()
            },
        ];
        let fresh = vec![
            Video {
                id: "v1111111111".into(),
                title: "Updated Title".into(),
                length: 0,
                published: 100,
                views: Some(900),
                is_short: false,
                ..Default::default()
            },
            Video {
                id: "v3333333333".into(),
                title: "Newest".into(),
                published: 200,
                is_short: false,
                ..Default::default()
            },
        ];
        let merged = merge_videos(cached, fresh, 10);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].id, "v3333333333");
        assert_eq!(merged[1].id, "v1111111111");
        assert_eq!(merged[1].title, "Updated Title");
        assert_eq!(merged[1].length, 620); // preserved from cache
        assert_eq!(merged[1].views, Some(900)); // updated from fresh
        assert_eq!(merged[2].id, "v2222222222");
    }

    /// Sorts the feed of real channels through a real server.
    /// `HT_SERVER=http://127.0.0.1:3000 HT_CHANNELS=UC…,UC… cargo test real_feed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_feed_knows_its_shorts() {
        let api = Api::with_servers(vec![std::env::var("HT_SERVER").unwrap()], "");
        let subs: Vec<Sub> = std::env::var("HT_CHANNELS")
            .unwrap()
            .split(',')
            .map(|id| Sub {
                id: id.into(),
                name: id.into(),
                avatar: String::new(),
            })
            .collect();
        let mut cached = Vec::new();
        for round in 1..=2 {
            let t = std::time::Instant::now();
            let (got, err) = fetch_all(
                &api,
                &subs,
                &HashMap::new(),
                &cached,
                &CancelToken::default(),
            );
            println!("round {round}: {:.1}s {err:?}", t.elapsed().as_secs_f64());
            cached = got
                .into_iter()
                .flat_map(|c| c.videos.unwrap_or_default())
                .collect();
        }
        for v in &cached {
            println!(
                "{} {:>6}s {:.50}",
                if is_short(v) { "SHORT" } else { "video" },
                v.length,
                v.title
            );
        }
        assert!(!cached.iter().any(|v| unsettled(v) && !v.live));
    }
}
