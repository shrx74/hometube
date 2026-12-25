//! Reads what YouTube's own website gets when it asks YouTube: lists, channels, playlists,
//! comments and chats. Nothing here connects to anything.
//!
//! YouTube moves things about without a word. So this looks for the pieces it knows wherever they
//! are, and leaves out what it doesn't know.

use super::super::invidious::flag;
use super::super::*;
use super::words::*;
use serde_json::json;

/// A list, and what to ask for its next part.
#[derive(Debug, Default)]
pub(in crate::api) struct Page {
    pub items: Vec<Item>,
    pub next: Option<String>,
}

/// The first thing with this name, however deep it is.
pub(super) fn find<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m
            .get(name)
            .or_else(|| m.values().find_map(|x| find(x, name))),
        Value::Array(a) => a.iter().find_map(|x| find(x, name)),
        _ => None,
    }
}

/// Everything with this name. What is inside of one isn't looked through again.
fn find_all<'a>(v: &'a Value, name: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if k == name {
                    out.push(x);
                } else {
                    find_all(x, name, out);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| find_all(x, name, out)),
        _ => {}
    }
}

fn all<'a>(v: &'a Value, name: &str) -> Vec<&'a Value> {
    let mut out = Vec::new();
    find_all(v, name, &mut out);
    out
}

/// Whether this exact word is a value anywhere in it, as the names of badges are.
fn has_word(v: &Value, word: &str) -> bool {
    match v {
        Value::String(s) => s == word,
        Value::Array(a) => a.iter().any(|x| has_word(x, word)),
        Value::Object(m) => m.values().any(|x| has_word(x, word)),
        _ => false,
    }
}

/// Text, in any of the ways YouTube writes it.
fn text(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.into();
    }
    for one in ["simpleText", "content"] {
        if let Some(s) = v[one].as_str() {
            return s.into();
        }
    }
    list(&v["runs"])
        .iter()
        .map(|r| match r["text"].as_str() {
            Some(s) => s.to_string(),
            // A picture in a chat: an emoji, or one of the channel's own, which has only a name.
            None => {
                let e = &r["emoji"];
                let own = e["isCustomEmoji"].as_bool() == Some(true);
                let name = list(&e["shortcuts"]).first().map(st_of);
                name.filter(|_| own).unwrap_or_else(|| st(e, "emojiId"))
            }
        })
        .collect()
}

fn st_of(v: &Value) -> String {
    v.as_str().unwrap_or("").into()
}

/// The first of these that says anything.
fn first(v: &Value, names: &[&str]) -> String {
    let said = names.iter().map(|n| text(&v[*n]));
    said.into_iter().find(|s| !s.is_empty()).unwrap_or_default()
}

/// A picture out of several sizes: the first that is at least this wide, else the widest.
fn picture(v: &Value, wide: i64) -> String {
    let sizes = v["thumbnails"].as_array().or(v["sources"].as_array());
    let sizes = sizes.map(Vec::as_slice).unwrap_or(&[]);
    let best = sizes.iter().find(|t| num(t, "width") >= wide);
    let url = best.or(sizes.last()).map(|t| st(t, "url"));
    whole_address(&url.unwrap_or_default())
}

fn whole_address(url: &str) -> String {
    let url = match url.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => url.into(),
    };
    if is_http_url(&url) {
        url
    } else {
        String::new()
    }
}

/// The channel that something in here leads to.
fn channel_id(v: &Value) -> String {
    all(v, "browseId")
        .into_iter()
        .filter_map(Value::as_str)
        .find(|id| is_channel(id))
        .unwrap_or("")
        .into()
}

pub(super) fn is_channel(id: &str) -> bool {
    id.len() == 24
        && id.starts_with("UC")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(super) fn is_playlist(id: &str) -> bool {
    (2..=80).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_verified(v: &Value) -> bool {
    [
        "CHECK_CIRCLE_FILLED",
        "BADGE_STYLE_TYPE_VERIFIED",
        "AUDIO_BADGE",
        "BADGE_STYLE_TYPE_VERIFIED_ARTIST",
    ]
    .iter()
    .any(|w| has_word(v, w))
}

/// What a badge or a corner of the picture says about a video.
fn mark(v: &mut Video, said: &str) {
    if let Some(t) = parse_clock(said.trim()) {
        v.length = t as i64;
        return;
    }
    match said.trim().to_uppercase().as_str() {
        "LIVE" | "BADGE_STYLE_TYPE_LIVE_NOW" => v.live = true,
        "UPCOMING" | "PREMIERE" => v.upcoming = true,
        "SHORTS" => v.is_short = true,
        _ => {}
    }
}

/// A video as search, hashtags and older lists have it.
fn video(v: &Value) -> Option<Video> {
    let id = st(v, "videoId");
    if !crate::util::is_id(&id) {
        return None;
    }
    let by = ["longBylineText", "shortBylineText", "ownerText"];
    let owner = by.iter().map(|n| &v[*n]).find(|b| b.is_object());
    let mut out = Video {
        id,
        title: first(v, &["title", "headline"]),
        author: first(v, &by),
        author_id: owner.map(channel_id).unwrap_or_default(),
        avatar: find(&v["channelThumbnailSupportedRenderers"], "thumbnail")
            .map(|t| picture(t, 68))
            .unwrap_or_default(),
        verified: is_verified(&v["ownerBadges"]),
        views: amount(&first(v, &["viewCountText", "shortViewCountText"])),
        published_text: text(&v["publishedTimeText"]),
        desc: find(&v["detailedMetadataSnippets"], "snippetText")
            .map(text)
            .unwrap_or_default(),
        ..Default::default()
    };
    mark(&mut out, &text(&v["lengthText"]));
    for o in all(
        &v["thumbnailOverlays"],
        "thumbnailOverlayTimeStatusRenderer",
    ) {
        mark(&mut out, &text(&o["text"]));
        mark(&mut out, &st(o, "style"));
    }
    for b in all(&v["badges"], "style") {
        mark(&mut out, &st_of(b));
    }
    out.is_short |= v["navigationEndpoint"]["reelWatchEndpoint"].is_object();
    let start = num(&v["upcomingEventData"], "startTime");
    if start > 0 {
        (out.upcoming, out.published) = (true, start);
    } else {
        out.published = since(&out.published_text, crate::util::now());
    }
    Some(out)
}

/// A video or playlist as most lists have it now.
fn lockup(v: &Value) -> Option<Item> {
    let id = st(v, "contentId");
    let kind = st(v, "contentType");
    let meta = &v["metadata"]["lockupMetadataViewModel"];
    let title = text(&meta["title"]);
    let rows = list(&meta["metadata"]["contentMetadataViewModel"]["metadataRows"]);
    let badges = all(&v["contentImage"], "thumbnailBadgeViewModel");
    if ["PLAYLIST", "PODCAST", "ALBUM", "COURSE", "SHOW"]
        .iter()
        .any(|k| kind.ends_with(k))
    {
        let by = rows.iter().flat_map(|r| list(&r["metadataParts"]));
        let by = by.map(|p| &p["text"]);
        let by = by.filter(|t| text(t) != "Playlist").find_map(|t| {
            let id = channel_id(t);
            (!id.is_empty()).then(|| (text(t), id))
        });
        let (author, author_id) = by.unwrap_or_default();
        return is_playlist(&id).then(|| {
            Item::Playlist(Playlist {
                id,
                title,
                author,
                author_id,
                count: badges
                    .iter()
                    .find_map(|b| amount(&text(&b["text"])))
                    .unwrap_or(0),
                thumb: find(&v["contentImage"], "image")
                    .map(|i| picture(i, 320))
                    .unwrap_or_default(),
                ..Default::default()
            })
        });
    }
    if !(kind.ends_with("VIDEO") || kind.ends_with("SHORT")) || !crate::util::is_id(&id) {
        return None;
    }
    let mut out = Video {
        id,
        title,
        author_id: channel_id(meta),
        avatar: find(&meta["image"], "image")
            .map(|i| picture(i, 68))
            .unwrap_or_default(),
        verified: is_verified(&meta["metadata"]),
        is_short: kind.ends_with("SHORT"),
        ..Default::default()
    };
    for (i, row) in rows.iter().enumerate() {
        for part in list(&row["metadataParts"]) {
            let said = text(&part["text"]);
            let low = said.to_lowercase();
            let counted = st(&part["leadingIcon"], "name").starts_with("PLAY_ARROW");
            // The channel is first when there is one, and may have any of these words in its name.
            if i == 0 && rows.len() > 1 {
                if out.author.is_empty() {
                    out.author = said;
                }
            } else if low.ends_with(" ago") {
                out.published_text = said;
            } else if low.contains("watching") {
                (out.live, out.views) = (true, amount(&said));
            } else if low.starts_with("premieres") || low.starts_with("scheduled") {
                (out.upcoming, out.published_text) = (true, said);
            } else if counted || low.contains(" view") {
                out.views = amount(&said);
            }
        }
    }
    for b in badges {
        mark(&mut out, &text(&b["text"]));
    }
    out.published = since(&out.published_text, crate::util::now());
    Some(Item::Video(out))
}

fn short(v: &Value) -> Option<Video> {
    let id = find(&v["onTap"], "videoId").map(st_of).unwrap_or_default();
    if !crate::util::is_id(&id) {
        return None;
    }
    let said = &v["overlayMetadata"];
    // "16K views", or "16 views · 18h ago".
    let second = all(&said["secondRow"], "text");
    let second = second.into_iter().map(text).collect::<Vec<_>>().join(" · ");
    let second = [second, text(&said["secondaryText"])].join(" · ");
    let parts = || second.split('·').map(str::trim);
    let when = parts().find(|p| p.ends_with(" ago")).unwrap_or("");
    Some(Video {
        id,
        title: text(&said["primaryText"]),
        views: parts().filter(|p| p.contains("view")).find_map(amount),
        published: since(when, crate::util::now()),
        published_text: when.into(),
        is_short: true,
        ..Default::default()
    })
}

fn found_channel(v: &Value) -> Option<Channel> {
    let mut c = Channel {
        id: st(v, "channelId"),
        name: text(&v["title"]),
        avatar: picture(&v["thumbnail"], 88),
        verified: is_verified(&v["ownerBadges"]),
        desc: text(&v["descriptionSnippet"]),
        ..Default::default()
    };
    // What is in which of the two has changed before.
    for said in [&v["subscriberCountText"], &v["videoCountText"]] {
        channel_fact(&mut c, &text(said));
    }
    is_channel(&c.id).then_some(c)
}

/// "@name", "1.26M subscribers" or "1.5K videos".
fn channel_fact(c: &mut Channel, said: &str) {
    if said.starts_with('@') {
        c.handle = said.into();
    } else if said.contains("subscriber") {
        c.subs = amount(said).unwrap_or(0);
    } else if said.contains("video") {
        c.videos = amount(said).unwrap_or(0);
    }
}

fn found_playlist(v: &Value) -> Option<Playlist> {
    let id = st(v, "playlistId");
    is_playlist(&id).then(|| Playlist {
        id,
        title: text(&v["title"]),
        author: list(&v["shortBylineText"]["runs"])
            .first()
            .map(|r| st(r, "text"))
            .unwrap_or_default(),
        author_id: channel_id(&v["shortBylineText"]),
        count: num(v, "videoCount"),
        thumb: list(&v["thumbnails"])
            .first()
            .map(|t| picture(t, 320))
            .unwrap_or_default(),
        ..Default::default()
    })
}

/// One entry of a list, if this is one.
fn entry(name: &str, v: &Value) -> Option<Item> {
    match name {
        "videoRenderer"
        | "gridVideoRenderer"
        | "compactVideoRenderer"
        | "playlistVideoRenderer"
        | "playlistPanelVideoRenderer" => video(v).map(Item::Video),
        "lockupViewModel" => lockup(v),
        "shortsLockupViewModel" => short(v).map(Item::Video),
        "channelRenderer" => found_channel(v).map(Item::Channel),
        "playlistRenderer" => found_playlist(v).map(Item::Playlist),
        _ => None,
    }
}

/// What to ask for the rest of a list, if this is its last line.
fn more(v: &Value) -> Option<String> {
    let line = ["continuationItemRenderer", "continuationItemViewModel"];
    let line = line.iter().find_map(|n| v.get(*n))?;
    some(st_of(find(line, "token")?))
}

/// All entries in the order they are shown.
pub(super) fn page(v: &Value) -> Page {
    let mut out = Page::default();
    gather(v, &mut out);
    out
}

fn gather(v: &Value, out: &mut Page) {
    match v {
        Value::Array(a) => {
            let before = out.items.len();
            a.iter().for_each(|x| gather(x, out));
            // A page has several of these lines. The right one is at the end of the list itself.
            if out.next.is_none() && out.items.len() > before {
                out.next = a.last().and_then(more);
            }
        }
        Value::Object(m) => {
            for (name, x) in m {
                match entry(name, x) {
                    Some(i) => out.items.push(i),
                    None => gather(x, out),
                }
            }
        }
        _ => {}
    }
}

pub(in crate::api) fn videos(items: Vec<Item>) -> Vec<Video> {
    items
        .into_iter()
        .filter_map(|i| match i {
            Item::Video(v) => Some(v),
            _ => None,
        })
        .collect()
}

/// Why YouTube gives nothing, in its own words.
pub(super) fn refusal(v: &Value) -> Option<String> {
    let alerts = all(&v["alerts"], "alertRenderer");
    let bad = alerts.into_iter().find(|a| st(a, "type") == "ERROR")?;
    some(text(&bad["text"]))
}

pub(super) fn channel(v: &Value) -> Option<Channel> {
    let meta = find(&v["metadata"], "channelMetadataRenderer")?;
    let mut c = Channel {
        id: st(meta, "externalId"),
        name: st(meta, "title"),
        avatar: find(&v["header"], "avatarViewModel")
            .map(|a| picture(&a["image"], 160))
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| picture(&meta["avatar"], 88)),
        desc: st(meta, "description"),
        verified: is_verified(&v["header"]),
        ..Default::default()
    };
    if let Some(b) = find(&v["header"], "imageBannerViewModel") {
        c.banner = picture(&b["image"], 1060);
    }
    for row in all(&v["header"], "metadataParts") {
        for part in list(row) {
            channel_fact(&mut c, &text(&part["text"]));
        }
    }
    c.tabs = all(&v["contents"], "tabRenderer")
        .into_iter()
        .map(|t| st(t, "title").to_lowercase())
        .map(|t| if t == "live" { "streams".into() } else { t })
        .collect();
    is_channel(&c.id).then_some(c)
}

/// Videos on a channel's own page don't say whose they are.
pub(super) fn sign(items: &mut [Item], c: &Channel) {
    for i in items {
        match i {
            Item::Video(v) if v.author_id.is_empty() => {
                (v.author, v.author_id) = (c.name.clone(), c.id.clone());
                (v.avatar, v.verified) = (c.avatar.clone(), c.verified);
            }
            Item::Playlist(p) if p.author_id.is_empty() => {
                (p.author, p.author_id) = (c.name.clone(), c.id.clone());
            }
            _ => {}
        }
    }
}

/// What puts a channel's list in this order: "Latest", "Popular" or "Oldest".
pub(super) fn chip(v: &Value, name: &str) -> Option<String> {
    let chips = all(v, "chipViewModel");
    let chip = chips.into_iter().find(|c| st(c, "text") == name)?;
    some(st_of(find(&chip["tapCommand"], "token")?))
}

pub(super) fn playlist(v: &Value) -> Option<Playlist> {
    let meta = find(&v["metadata"], "playlistMetadataRenderer");
    let head = &v["header"];
    let mut p = Playlist {
        title: meta.map(|m| st(m, "title")).unwrap_or_default(),
        desc: find(&v["sidebar"], "description")
            .map(text)
            .unwrap_or_default(),
        ..Default::default()
    };
    if p.title.is_empty() {
        p.title = find(head, "dynamicTextViewModel")
            .map(|t| text(&t["text"]))
            .unwrap_or_default();
    }
    if let Some(owner) = find(&v["sidebar"], "videoOwnerRenderer") {
        p.author = text(&owner["title"]);
        p.author_id = channel_id(owner);
    }
    let parts = all(head, "metadataParts");
    for said in parts.into_iter().flat_map(list).map(|t| text(&t["text"])) {
        if said.contains(" video") {
            p.count = amount(&said).unwrap_or(0);
        } else if said.contains(" view") {
            p.views = amount(&said).unwrap_or(0);
        }
    }
    (!p.title.is_empty()).then_some(p)
}

/// A mix: a list YouTube makes up around one video.
pub(super) fn mix(v: &Value) -> Option<Playlist> {
    let p = &v["contents"]["twoColumnWatchNextResults"]["playlist"]["playlist"];
    let videos = videos(page(&p["contents"]).items);
    (!videos.is_empty()).then(|| Playlist {
        title: text(&p["title"]),
        author: text(&p["ownerName"]),
        count: videos.len() as i64,
        videos,
        ..Default::default()
    })
}

/// What stands around a video. How to play it is found by yt-dlp.
pub(super) fn around(v: &Value, id: &str) -> Details {
    let all = &v["contents"]["twoColumnWatchNextResults"];
    let mut d = Details::default();
    d.video.id = id.into();
    if let Some(one) = find(&all["results"], "videoPrimaryInfoRenderer") {
        d.video.title = text(&one["title"]);
        let views = &one["viewCount"]["videoViewCountRenderer"];
        d.video.views = amount(&text(&views["viewCount"]));
        d.video.live = flag(views, "isLive");
    }
    if let Some(two) = find(&all["results"], "videoSecondaryInfoRenderer") {
        let by = &two["owner"]["videoOwnerRenderer"];
        d.video.author = text(&by["title"]);
        d.video.author_id = channel_id(by);
        d.video.avatar = picture(&by["thumbnail"], 88);
        d.video.verified = is_verified(&by["badges"]);
        d.sub_text = text(&by["subscriberCountText"]);
        d.desc = text(&two["attributedDescription"]);
    }
    d.related = videos(page(&all["secondaryResults"]).items);
    d
}

/// Where a livestream's chat begins.
pub(super) fn chat_start(v: &Value) -> Option<String> {
    let bar = find(&v["contents"], "liveChatRenderer")?;
    some(st_of(find(&bar["continuations"], "continuation")?))
}

/// A part of a chat, written the way a server would.
pub(super) fn chat(v: &Value) -> Option<Value> {
    let part = &v["continuationContents"]["liveChatContinuation"];
    let next = find(&part["continuations"], "continuation").map(st_of)?;
    let lines = all(&part["actions"], "liveChatTextMessageRenderer");
    let lines: Vec<Value> = lines
        .into_iter()
        .map(|m| {
            json!({
                "id": st(m, "id"),
                "author": text(&m["authorName"]),
                "content": text(&m["message"]),
                "authorIsChannelOwner": has_word(&m["authorBadges"], "OWNER"),
                "isModerator": has_word(&m["authorBadges"], "MODERATOR"),
                "authorThumbnail": picture(&m["authorPhoto"], 64),
            })
        })
        .collect();
    Some(json!({ "comments": lines, "continuation": next }))
}

/// Comments, or the answers to one.
pub(super) fn comments(v: &Value) -> CommentPage {
    let told = &v["frameworkUpdates"];
    let (said, marks) = (
        all(told, "commentEntityPayload"),
        all(told, "engagementToolbarStateEntityPayload"),
    );
    let answer = ["onResponseReceivedEndpoints", "onResponseReceivedCommands"];
    let lists = answer.iter().flat_map(|n| all(&v[*n], "continuationItems"));
    let mut out = CommentPage::default();
    for line in lists.flat_map(list) {
        if let Some(head) = line.get("commentsHeaderRenderer") {
            out.total = amount(&text(&head["countText"]));
        } else if let Some(token) = more(line) {
            out.next = Some(token);
        } else if let Some(place) = find(line, "commentKey") {
            let key = place.as_str();
            let Some(c) = said.iter().find(|c| c["key"].as_str() == key) else {
                continue;
            };
            let state = c["properties"]["toolbarStateKey"].as_str();
            let state = marks.iter().find(|m| m["key"].as_str() == state);
            let mut one = comment(c);
            one.hearted =
                state.is_some_and(|m| st(m, "heartState") == "TOOLBAR_HEART_STATE_HEARTED");
            one.pinned = find(line, "pinnedText").is_some();
            one.replies_token = find(&line["commentThreadRenderer"]["replies"], "token")
                .map(st_of)
                .unwrap_or_default();
            out.comments.push(one);
        }
    }
    out
}

fn comment(c: &Value) -> Comment {
    let (by, about, counts) = (&c["author"], &c["properties"], &c["toolbar"]);
    // Channels from long ago may have no name here, only their address.
    let address = find(by, "canonicalBaseUrl").map(st_of);
    let address = address.unwrap_or_default();
    let named = address.rsplit('/').next().unwrap_or("");
    Comment {
        author: some(st(by, "displayName")).unwrap_or_else(|| named.into()),
        author_id: st(by, "channelId"),
        avatar: whole_address(&st(by, "avatarThumbnailUrl")),
        text: text(&about["content"]),
        when: st(about, "publishedTime"),
        likes: amount(&st(counts, "likeCountNotliked")).unwrap_or(0),
        owner: flag(by, "isCreator"),
        verified: flag(by, "isVerified"),
        replies: amount(&st(counts, "replyCount")).unwrap_or(0),
        ..Default::default()
    }
}

/// `["what was typed", ["one", "two"]]`
pub(super) fn suggestions(v: &Value) -> Vec<String> {
    let all = list(&v[1]).iter();
    all.filter_map(Value::as_str).map(String::from).collect()
}

/// Everything YouTube can answer, for the test with broken input.
#[cfg(test)]
pub(in crate::api) fn read_anything(v: &Value) {
    let mut found = page(v);
    if let Some(c) = channel(v) {
        sign(&mut found.items, &c);
    }
    assert!(videos(found.items)
        .iter()
        .all(|v| crate::util::is_id(&v.id)));
    around(v, "dQw4w9WgXcQ");
    playlist(v);
    mix(v);
    chat(v);
    chat_start(v);
    refusal(v);
    comments(v);
    suggestions(v);
    chip(v, "Popular");
}
