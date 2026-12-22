//! Fast concurrent Atom/RSS subscription feed fetcher using Invidious's proxied
//! `/feed/channel/{id}` endpoint with conditional `ETag`/`If-Modified-Since` headers
//! and cache merging.

use crate::api::{is_short, Api, CancelToken, ConditionalResponse, Cursor, Item, Video};
use crate::db::FeedMeta;
use crate::store::Sub;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

/// Outcome of refreshing a single subscribed channel's RSS feed.
pub struct ChannelRefresh {
    pub channel_id: String,
    /// `None` means HTTP 304 Not Modified (existing cached entries stay valid).
    pub videos: Option<Vec<Video>>,
    pub meta: Option<FeedMeta>,
}

/// Fetches RSS feeds concurrently for all `subs`, using conditional headers from `meta_map`.
pub fn fetch_all(
    api: &Api,
    subs: &[Sub],
    meta_map: &HashMap<String, FeedMeta>,
    cancel: &CancelToken,
) -> (Vec<ChannelRefresh>, Option<String>) {
    let jobs: Vec<Box<dyn FnOnce() -> Result<ChannelRefresh, String> + Send>> = subs
        .iter()
        .map(|s| {
            let api = api.clone();
            let sub = s.clone();
            let meta = meta_map.get(&sub.id).cloned().unwrap_or_default();
            let cancel = cancel.clone();
            Box::new(move || {
                if cancel.is_cancelled() {
                    return Err("Cancelled".into());
                }
                fetch_channel(&api, &sub, &meta)
            }) as Box<dyn FnOnce() -> Result<ChannelRefresh, String> + Send>
        })
        .collect();
    Api::many_cancellable(jobs, cancel)
}

fn fetch_channel(api: &Api, sub: &Sub, prev: &FeedMeta) -> Result<ChannelRefresh, String> {
    let url = format!("{}/feed/channel/{}", api.base(), sub.id);
    match api.get_conditional(&url, &prev.etag, &prev.last_modified, 20)? {
        ConditionalResponse::NotModified => Ok(ChannelRefresh {
            channel_id: sub.id.clone(),
            videos: None,
            meta: None,
        }),
        ConditionalResponse::Body {
            text,
            etag,
            last_modified,
        } => {
            let mut videos = parse_atom(&text, sub)?;
            if api.no_shorts.load(Ordering::Relaxed) && !videos.is_empty() {
                let short_ids: HashSet<String> = api
                    .channel_tab(&sub.id, "shorts", "newest", Cursor::Page(1))
                    .map(|(items, _)| {
                        items
                            .into_iter()
                            .filter_map(|it| match it {
                                Item::Video(v) => Some(v.id),
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                for v in &mut videos {
                    if short_ids.contains(&v.id) || is_short(v) {
                        v.is_short = true;
                    }
                }
            }
            let meta = if !etag.is_empty() || !last_modified.is_empty() {
                Some(FeedMeta {
                    etag,
                    last_modified,
                    updated_at: crate::util::now(),
                })
            } else {
                None
            };
            Ok(ChannelRefresh {
                channel_id: sub.id.clone(),
                videos: Some(videos),
                meta,
            })
        }
    }
}

/// Parses a YouTube / Invidious Atom feed XML into `Video` entries.
pub fn parse_atom(xml: &str, sub: &Sub) -> Result<Vec<Video>, String> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| format!("Couldn't parse RSS feed: {e}"))?;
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
            if v.length == 0 && old.length > 0 {
                v.length = old.length;
            }
            if v.avatar.is_empty() && !old.avatar.is_empty() {
                v.avatar = old.avatar.clone();
            }
            if v.views.is_none() && old.views.is_some() {
                v.views = old.views;
            }
            v.is_short |= old.is_short;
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
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    let (time_part, tz_offset) = if let Some(t) = rest.strip_suffix('Z').or_else(|| rest.strip_suffix('z')) {
        (t, 0i64)
    } else if let Some(idx) = rest.rfind(['+', '-']) {
        let t = &rest[..idx];
        let tz = &rest[idx..];
        let sign = if tz.starts_with('-') { -1 } else { 1 };
        let mut p = tz[1..].split(':');
        let th: i64 = p.next()?.parse().ok()?;
        let tm: i64 = p.next().unwrap_or("0").parse().ok()?;
        (t, sign * (th * 3600 + tm * 60))
    } else {
        (rest, 0)
    };
    let time_main = time_part.split('.').next().unwrap_or(time_part);
    let mut tp = time_main.split(':');
    let hour: i64 = tp.next()?.parse().ok()?;
    let min: i64 = tp.next()?.parse().ok()?;
    let sec: i64 = tp.next().unwrap_or("0").parse().ok()?;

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
}
