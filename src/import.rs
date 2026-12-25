//! Import and export for subscriptions (YouTube Takeout CSV, OPML, FreeTube JSON/.db,
//! HomeTube JSON), playlists, and full library backups.

use crate::store::{Data, List, Sub};
use crate::vault::Key;
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

/// Auto-detects format and parses subscriptions from CSV, OPML/XML, FreeTube JSON/.db,
/// or HomeTube backup JSON. Never blocks on network avatar fetches.
pub fn parse_subscriptions(content: &str) -> Result<Vec<Sub>, String> {
    let trimmed = content.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err("That file is empty.".into());
    }
    if trimmed.starts_with('<') {
        return parse_opml(trimmed);
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(subs) = parse_json_or_ndjson(trimmed) {
            if !subs.is_empty() {
                return Ok(subs);
            }
        }
        return Err("No subscriptions were found in that file.".into());
    }
    let csv = parse_takeout_csv(trimmed)?;
    if csv.is_empty() {
        return Err("No subscriptions were found in that file.".into());
    }
    Ok(csv)
}

/// Parses YouTube Takeout `subscriptions.csv` (`Channel Id,Channel Url,Channel Title`).
pub fn parse_takeout_csv(content: &str) -> Result<Vec<Sub>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut lines = content.lines();
    let Some(first) = lines.next() else {
        return Ok(out);
    };
    let header = split_csv_row(first);
    let lower: Vec<String> = header.iter().map(|s| s.trim().to_lowercase()).collect();
    let has_header = lower.iter().any(|h| {
        h.contains("channel id") || h.contains("channel title") || h.contains("channel url")
    });
    let id_col = lower
        .iter()
        .position(|h| h == "channel id" || h == "id")
        .unwrap_or(0);
    let url_col = lower.iter().position(|h| h.contains("url")).unwrap_or(1);
    let name_col = lower
        .iter()
        .position(|h| h.contains("title") || h.contains("name"))
        .unwrap_or(2);

    let mut handle_row = |cols: Vec<String>| {
        let mut id = cols.get(id_col).map(|s| s.trim()).unwrap_or("").to_string();
        if id.is_empty() {
            if let Some(u) = cols.get(url_col) {
                if let Some(found) = extract_channel_id(u) {
                    id = found;
                }
            }
        }
        let name = cols
            .get(name_col)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(&id)
            .to_string();
        if !id.is_empty() && seen.insert(id.clone()) {
            out.push(Sub {
                id,
                name,
                avatar: String::new(),
            });
        }
    };

    if !has_header {
        handle_row(header);
    }
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        handle_row(split_csv_row(line));
    }
    Ok(out)
}

pub(crate) fn split_csv_row(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted => {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    quoted = false;
                }
            }
            '"' if cur.is_empty() => quoted = true,
            ',' if !quoted => {
                out.push(std::mem::take(&mut cur));
            }
            other => cur.push(other),
        }
    }
    out.push(cur);
    out
}

/// Parses Invidious / NewPipe / YouTube OPML subscription exports.
pub fn parse_opml(xml: &str) -> Result<Vec<Sub>, String> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| format!("That OPML file couldn't be read: {e}"))?;
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for node in doc.descendants() {
        if !node.has_tag_name("outline") {
            continue;
        }
        let url = node
            .attribute("xmlUrl")
            .or_else(|| node.attribute("xmlurl"))
            .or_else(|| node.attribute("htmlUrl"))
            .or_else(|| node.attribute("url"))
            .unwrap_or("");
        let Some(id) = extract_channel_id(url) else {
            continue;
        };
        let name = node
            .attribute("title")
            .or_else(|| node.attribute("text"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&id)
            .to_string();
        if seen.insert(id.clone()) {
            out.push(Sub {
                id,
                name,
                avatar: String::new(),
            });
        }
    }
    if out.is_empty() {
        return Err("No channel feeds were found in that OPML file.".into());
    }
    Ok(out)
}

/// Parses FreeTube JSON, FreeTube `.db` (NDJSON), NewPipe JSON, or HomeTube JSON backups.
pub fn parse_json_or_ndjson(content: &str) -> Result<Vec<Sub>, String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Ok(val) = serde_json::from_str::<Value>(content) {
        collect_subs_from_value(&val, &mut out, &mut seen);
        if !out.is_empty() {
            return Ok(out);
        }
    }
    // FreeTube `profiles.db` is newline-delimited JSON (one profile document per line).
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(line) {
            collect_subs_from_value(&val, &mut out, &mut seen);
        }
    }
    if out.is_empty() {
        return Err("No subscriptions were found in that JSON file.".into());
    }
    Ok(out)
}

fn collect_subs_from_value(v: &Value, out: &mut Vec<Sub>, seen: &mut HashSet<String>) {
    match v {
        Value::Array(arr) => {
            for item in arr {
                collect_subs_from_value(item, out, seen);
            }
        }
        Value::Object(map) => {
            if let Some(sub) = sub_from_object(map) {
                if seen.insert(sub.id.clone()) {
                    out.push(sub);
                }
            }
            for key in ["subscriptions", "subs", "profiles", "channels"] {
                // Invidious only names the channels.
                let ids = map.get(key).and_then(Value::as_array).into_iter().flatten();
                for id in ids.filter_map(Value::as_str) {
                    if id.starts_with("UC") && seen.insert(id.into()) {
                        out.push(Sub {
                            id: id.into(),
                            name: id.into(),
                            avatar: String::new(),
                        });
                    }
                }
                if let Some(child) = map.get(key) {
                    collect_subs_from_value(child, out, seen);
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn sub_from_object(map: &serde_json::Map<String, Value>) -> Option<Sub> {
    let mut id = map
        .get("id")
        .or_else(|| map.get("channelId"))
        .or_else(|| map.get("channel_id"))
        .or_else(|| map.get("authorId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if id.is_empty() {
        if let Some(url) = map.get("url").and_then(|v| v.as_str()) {
            id = extract_channel_id(url)?;
        }
    }
    // Avoid mistaking profile/list/video objects for channels unless they look like a channel entry.
    let looks_like_sub = map.contains_key("channelId")
        || map.contains_key("channel_id")
        || map.contains_key("authorId")
        || id.starts_with("UC")
        || (map.contains_key("id") && map.contains_key("avatar") && !map.contains_key("videos"));
    if id.is_empty() || !looks_like_sub {
        return None;
    }
    let name = map
        .get("name")
        .or_else(|| map.get("author"))
        .or_else(|| map.get("title"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();
    let mut avatar = map
        .get("avatar")
        .or_else(|| map.get("thumbnail"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if !avatar.is_empty() && !crate::api::is_http_url(&avatar) {
        avatar.clear();
    }
    Some(Sub { id, name, avatar })
}

pub fn extract_channel_id(url: &str) -> Option<String> {
    let url = url.trim();
    let fits = |c: &char| c.is_ascii_alphanumeric() || *c == '-' || *c == '_';
    for marker in ["channel_id=", "/channel/"] {
        if let Some((_, rest)) = url.split_once(marker) {
            let id: String = rest.chars().take_while(fits).collect();
            if !id.is_empty() {
                return Some(id);
            }
        }
    }
    let bare = url.starts_with("UC") && url.len() >= 16 && url.chars().all(|c| fits(&c));
    bare.then(|| url.to_string())
}

// ---------------------------------------------------------------- export

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn export_opml(subs: &[Sub]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<opml version=\"1.1\">\n  <head>\n    <title>HomeTube Subscriptions</title>\n  </head>\n  <body>\n    <outline text=\"Subscriptions\" title=\"Subscriptions\">\n",
    );
    for s in subs {
        let name = xml_escape(&s.name);
        let url = format!(
            "https://www.youtube.com/feeds/videos.xml?channel_id={}",
            xml_escape(&s.id)
        );
        out.push_str(&format!(
            "      <outline text=\"{name}\" title=\"{name}\" type=\"rss\" xmlUrl=\"{url}\"/>\n"
        ));
    }
    out.push_str("    </outline>\n  </body>\n</opml>\n");
    out
}

pub fn export_subs_json(subs: &[Sub]) -> Result<String, String> {
    serde_json::to_string_pretty(&serde_json::json!({ "subscriptions": subs }))
        .map_err(|e| e.to_string())
}

pub fn export_playlists_json(lists: &[List]) -> Result<String, String> {
    serde_json::to_string_pretty(&serde_json::json!({ "playlists": lists }))
        .map_err(|e| e.to_string())
}

/// Stands in every backup, so that no other file is taken for one.
const BACKUP: u64 = 1;

pub fn export_backup_json(data: &Data) -> Result<String, String> {
    #[derive(serde::Serialize)]
    struct Marked<'a> {
        hometube_backup: u64,
        #[serde(flatten)]
        data: &'a Data,
    }
    serde_json::to_string_pretty(&Marked {
        hometube_backup: BACKUP,
        data,
    })
    .map_err(|e| e.to_string())
}

/// Reads a backup, and nothing else: restoring replaces everything with what is in it.
pub fn parse_backup_json(content: &str) -> Result<Data, String> {
    let other = "That isn't a HomeTube backup, so nothing was changed.";
    let v: Value = serde_json::from_str(content.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("{other} ({e})"))?;
    let has = |key: &str| v.get(key).is_some_and(Value::is_array);
    match v.get("hometube_backup").and_then(Value::as_u64) {
        Some(n) if n > BACKUP => {
            return Err("That backup is from a newer HomeTube. Update this one first.".into())
        }
        Some(_) => {}
        // Up to 0.2.0 backups had no mark, but always all of these.
        None if v.get("settings").is_some_and(Value::is_object)
            && ["subs", "history", "liked", "later", "lists"]
                .into_iter()
                .all(has) => {}
        None if has("subscriptions") => {
            return Err(
                "That file has only subscriptions in it, not a whole backup. Use Import for it."
                    .into(),
            )
        }
        None if has("playlists") => {
            return Err("That file has only playlists in it, not a whole backup.".into())
        }
        None => return Err(other.into()),
    }
    Ok(crate::db::read_json(v))
}

/// What is in a library, for comparing two before one takes the other's place.
pub fn contents(d: &Data) -> String {
    use crate::util::count;
    [
        count(d.subs.len(), "subscription"),
        count(d.lists.len(), "playlist"),
        format!("{} liked", d.liked.len()),
        format!("{} to watch later", d.later.len()),
        format!("{} in the history", d.history.len()),
        count(d.notes.len(), "note"),
    ]
    .join(", ")
}

/// Whether an id is a file in the download folder. A backup may name any file, and only those
/// are the app's to open.
fn is_own_file(id: &str, root: &Path) -> bool {
    use std::path::Component;
    let Some(path) = crate::downloads::local_path(id) else {
        return false;
    };
    let plain = path
        .components()
        .all(|c| !matches!(c, Component::ParentDir | Component::CurDir));
    path.is_absolute()
        && plain
        && path != root
        && path.starts_with(root)
        // A link in there may lead somewhere else. A file that is gone leads nowhere.
        && (!path.exists() || crate::downloads::path_inside(root, path).is_some())
}

/// What `sanitize_backup` did, for telling the person.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sifted {
    /// Settings that stay as they are.
    pub kept: Vec<&'static str>,
    /// Videos that can't come along.
    pub left_out: usize,
    /// What couldn't be read.
    pub unread: usize,
}

/// Sanitizes an imported backup before applying it: strips invalid video IDs, files outside the
/// download folder `root` and non-HTTP avatars, and overwrites sensitive settings with
/// `current`'s values.
pub fn sanitize_backup(
    incoming: &mut crate::store::Data,
    current: &crate::store::Settings,
    root: &Path,
) -> Sifted {
    let mut gone = HashSet::new();
    let mut fine = |v: &crate::api::Video| {
        let fine = crate::util::is_id(&v.id) || is_own_file(&v.id, root);
        if !fine {
            gone.insert(v.id.clone());
        }
        fine
    };
    incoming.history.retain(|h| fine(&h.video));
    incoming.liked.retain(&mut fine);
    incoming.later.retain(&mut fine);
    for list in &mut incoming.lists {
        list.videos.retain(&mut fine);
    }
    incoming.alerts.list.retain(|a| fine(&a.video));
    let left_out = gone.len();
    let later: std::collections::HashSet<&str> =
        incoming.later.iter().map(|v| v.id.as_str()).collect();
    incoming
        .notes
        .retain(|n| !n.id.is_empty() && later.contains(n.video.as_str()));
    incoming.stats.retain(|r| r.amount > 0.0);
    incoming.stats.sort_by_key(|r| r.day);

    let clear_bad_avatar = |avatar: &mut String| {
        if !avatar.is_empty() && !crate::api::is_http_url(avatar) {
            avatar.clear();
        }
    };
    for sub in &mut incoming.subs {
        clear_bad_avatar(&mut sub.avatar);
    }
    for avatar in incoming.history.avatars() {
        clear_bad_avatar(avatar);
    }
    for v in &mut incoming.liked {
        clear_bad_avatar(&mut v.avatar);
    }
    for v in &mut incoming.later {
        clear_bad_avatar(&mut v.avatar);
    }
    for a in &mut incoming.alerts.list {
        clear_bad_avatar(&mut a.video.avatar);
    }
    for list in &mut incoming.lists {
        for v in &mut list.videos {
            clear_bad_avatar(&mut v.avatar);
        }
    }

    let mut kept = Vec::new();
    let s = &mut incoming.settings;
    if s.server != current.server
        || s.fallback_servers != current.fallback_servers
        || s.sponsor_server != current.sponsor_server
        || s.dearrow_server != current.dearrow_server
    {
        kept.push("server addresses");
    }
    s.server = current.server.clone();
    s.fallback_servers = current.fallback_servers.clone();
    s.sponsor_server = current.sponsor_server.clone();
    s.dearrow_server = current.dearrow_server.clone();

    if s.proxy != current.proxy {
        kept.push("proxy");
    }
    s.proxy = current.proxy.clone();

    if s.ext_player != current.ext_player || s.ext_player_args != current.ext_player_args {
        kept.push("external player command");
    }
    s.ext_player = current.ext_player.clone();
    s.ext_player_args = current.ext_player_args.clone();

    if s.download_dir != current.download_dir
        || s.screenshot_dir != current.screenshot_dir
        || s.dl_browser != current.dl_browser
    {
        kept.push("local folders & browser cookies");
    }
    s.download_dir = current.download_dir.clone();
    s.screenshot_dir = current.screenshot_dir.clone();
    s.dl_browser = current.dl_browser.clone();

    // A file can't decide to tell others what is being watched.
    if s.discord != current.discord || s.discord_app != current.discord_app {
        kept.push("Discord settings");
    }
    s.discord = current.discord;
    s.discord_app = current.discord_app.clone();
    s.discord_title = current.discord_title;
    s.discord_picture = current.discord_picture;
    s.discord_channel = current.discord_channel;
    s.discord_time = current.discord_time;
    s.discord_link = current.discord_link;

    if s.no_less_private_than(current) {
        kept.push("stricter privacy switches");
    }

    // The page with the numbers goes through every day from the first one on.
    let days = 0..=crate::stats::today() + 1;
    let before = incoming.stats.len();
    incoming
        .stats
        .retain(|r| days.contains(&r.day) && r.amount.is_finite() && r.amount >= 0.0);
    let odd = before - incoming.stats.len();
    let unread = std::mem::take(&mut incoming.unread);
    Sifted {
        kept,
        left_out,
        unread: unread.settings.len() + unread.things + odd,
    }
}

// ---------------------------------------------------------------- file dialog workers (off UI thread)

pub enum ImportOutcome {
    Brought(Box<crate::bring::Brought>),
    Backup(Box<Data>),
    Saved(String),
}

pub fn dialog_closed(asked: Instant) -> String {
    if asked.elapsed() < Duration::from_millis(300) {
        "The file window couldn't open on this desktop.".into()
    } else {
        String::new()
    }
}

/// Asks for files, or for a folder, with things from elsewhere.
pub fn pick_things(folder: bool) -> Result<ImportOutcome, String> {
    let asked = Instant::now();
    let window = rfd::FileDialog::new();
    let picked = if folder {
        let window = window.set_title("Choose the folder");
        window.pick_folder().map(|f| vec![f])
    } else {
        window
            .set_title("Choose one or more files")
            .add_filter(
                "Subscriptions, playlists and history",
                &["csv", "opml", "xml", "json", "db", "html"],
            )
            .pick_files()
    };
    let Some(picked) = picked else {
        return Err(dialog_closed(asked));
    };
    let all = crate::bring::read_files(picked)?;
    Ok(ImportOutcome::Brought(Box::new(all)))
}

pub fn pick_restore_backup(key: Option<Key>) -> Result<ImportOutcome, String> {
    let asked = Instant::now();
    let Some(path) = rfd::FileDialog::new()
        .set_title("Restore HomeTube backup")
        // HomeTube's own copies are encrypted while there is a password.
        .add_filter("HomeTube backup", &["json", "vault"])
        .pick_file()
    else {
        return Err(dialog_closed(asked));
    };
    let content = crate::backups::read(&path, key.as_ref())?;
    Ok(ImportOutcome::Backup(Box::new(parse_backup_json(
        &content,
    )?)))
}

pub fn pick_save_text(
    title: &str,
    default_name: &str,
    filter_name: &str,
    ext: &str,
    content: String,
    done_msg: &str,
) -> Result<ImportOutcome, String> {
    let asked = Instant::now();
    let Some(path) = rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(default_name)
        .add_filter(filter_name, &[ext])
        .save_file()
    else {
        return Err(dialog_closed(asked));
    };
    crate::util::write_private_file(&path, content)
        .map_err(|e| format!("Couldn't save file: {e}"))?;
    Ok(ImportOutcome::Saved(done_msg.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Video;

    #[test]
    fn a_channel_is_known_by_its_address_or_its_bare_id() {
        let id = "UCabcdefghijklmnop-_1234";
        for url in [
            format!("https://www.youtube.com/feeds/videos.xml?channel_id={id}&x=1"),
            format!("https://www.youtube.com/channel/{id}/videos"),
            format!("https://inv.example/feed/channel/{id}"),
            // Nothing behind the first, so the second counts.
            format!("https://x.example/channel/{id}?channel_id="),
            format!("  {id} "),
        ] {
            assert_eq!(extract_channel_id(&url).as_deref(), Some(id), "{url}");
        }
        for url in [
            "",
            "UC",
            "UCshort",
            "UCabcdefghijklmnop é",
            "/channel/",
            "@name",
        ] {
            assert_eq!(extract_channel_id(url), None, "{url}");
        }
    }

    #[test]
    fn what_invidious_exports_is_understood() {
        let a = format!("UC{}", "a".repeat(22));
        let text = format!(r#"{{"subscriptions":["{a}","{a}"],"watch_history":["aaaaaaaaaaa"]}}"#);
        let subs = parse_subscriptions(&text).unwrap();
        assert_eq!(subs.iter().map(|s| &s.id).collect::<Vec<_>>(), [&a]);
        // Another kind of file isn't read as a list of channels.
        assert!(parse_subscriptions(r#"{"watch_history":["aaaaaaaaaaa","b"]}"#).is_err());
    }

    #[test]
    fn takeout_csv_handles_quotes_and_commas() {
        let csv = "Channel Id,Channel Url,Channel Title\n\
                   UCaaaaaaaaaaaaaaaaaaaaaa,http://www.youtube.com/channel/UCaaaaaaaaaaaaaaaaaaaaaa,\"Smith, Jane & Co.\"\n\
                   UCbbbbbbbbbbbbbbbbbbbbbb,http://www.youtube.com/channel/UCbbbbbbbbbbbbbbbbbbbbbb,Plain Name\n";
        let subs = parse_subscriptions(csv).unwrap();
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].id, "UCaaaaaaaaaaaaaaaaaaaaaa");
        assert_eq!(subs[0].name, "Smith, Jane & Co.");
        assert_eq!(subs[1].name, "Plain Name");
    }

    #[test]
    fn opml_export_and_import_round_trip() {
        let original = vec![
            Sub {
                id: "UC1111111111111111111111".into(),
                name: "Rock & Roll <Live>".into(),
                avatar: String::new(),
            },
            Sub {
                id: "UC2222222222222222222222".into(),
                name: "Code \"Daily\"".into(),
                avatar: String::new(),
            },
        ];
        let xml = export_opml(&original);
        let back = parse_subscriptions(&xml).unwrap();
        assert_eq!(back, original);
    }

    #[test]
    fn freetube_ndjson_and_json_parse_cleanly() {
        let ndjson = r#"{"_id":"all","name":"All Channels","subscriptions":[{"id":"UCaaaaaaaaaaaaaaaaaaaaaa","name":"Alpha"},{"id":"UCbbbbbbbbbbbbbbbbbbbbbb","name":"Beta"}]}
{"_id":"tech","name":"Tech","subscriptions":[{"id":"UCaaaaaaaaaaaaaaaaaaaaaa","name":"Alpha"},{"id":"UCcccccccccccccccccccccc","name":"Gamma"}]}"#;
        let subs = parse_subscriptions(ndjson).unwrap();
        assert_eq!(subs.len(), 3);
        assert_eq!(subs[2].name, "Gamma");

        let json = export_subs_json(&subs).unwrap();
        let back = parse_subscriptions(&json).unwrap();
        assert_eq!(back.len(), 3);
    }

    #[test]
    fn backup_and_playlist_export_round_trip() {
        let mut data = Data::default();
        data.settings.name = "Sam".into();
        data.lists.push(List {
            id: "L1".into(),
            name: "Watch".into(),
            videos: vec![Video {
                id: "vid12345678".into(),
                title: "Test".into(),
                ..Default::default()
            }],
        });
        let raw = export_backup_json(&data).unwrap();
        let restored = parse_backup_json(&raw).unwrap();
        assert_eq!(restored.settings.name, "Sam");
        assert_eq!(restored.lists[0].videos[0].id, "vid12345678");

        let pl_json = export_playlists_json(&data.lists).unwrap();
        assert!(pl_json.contains("vid12345678"));
    }

    /// HomeTube's own exports lie next to the backups, and all of them are JSON.
    #[test]
    fn only_a_backup_is_taken_for_one() {
        let subs = vec![Sub {
            id: "UC1111111111111111111111".into(),
            name: "One".into(),
            avatar: String::new(),
        }];
        let lists = [List::default()];
        let refused = |text: &str| parse_backup_json(text).err();
        let said = refused(&export_subs_json(&subs).unwrap());
        assert!(said.unwrap_or_default().contains("only subscriptions"));
        let said = refused(&export_playlists_json(&lists).unwrap());
        assert!(said.unwrap_or_default().contains("only playlists"));
        for text in [
            "{}",
            "[1, 2]",
            r#"{"name": "some-website", "version": "1.0"}"#,
            r#"{"app_version": "0.27", "subscriptions": [{"url": "x", "name": "y"}]}"#,
            r#"{"settings": {"theme": "nord"}}"#,
            r#"{"hometube_backup": 2}"#,
            "not json",
        ] {
            assert!(refused(text).is_some(), "{text}");
        }
        // Today's, and those from before they had a mark.
        let data = Data {
            subs,
            ..Default::default()
        };
        let new = export_backup_json(&data).unwrap();
        assert_eq!(parse_backup_json(&new).unwrap().subs, data.subs);
        let old = serde_json::to_string(&data).unwrap();
        assert_eq!(parse_backup_json(&old).unwrap().subs, data.subs);
    }

    #[test]
    fn own_films_and_downloads_come_back() {
        let root = std::env::temp_dir().join(format!("hometube-own-{}", crate::util::now_ms()));
        std::fs::create_dir_all(root.join("Trips")).unwrap();
        std::fs::write(root.join("Trips/Lake.mp4"), "").unwrap();
        let file = |p: &Path| Video {
            id: format!("file:{}", p.display()),
            ..Default::default()
        };
        let own = file(&root.join("Trips/Lake.mp4"));
        let moved = file(&root.join("Bridges [abcdefghijk].mp4"));
        let odd = [
            file(Path::new("/etc/passwd")),
            file(&root.join("../secret.mp4")),
            file(&root),
        ];
        let mut data = Data {
            later: vec![own.clone(), moved.clone()],
            liked: odd.iter().cloned().chain([own.clone()]).collect(),
            lists: vec![List {
                id: "L".into(),
                name: "Films".into(),
                videos: vec![own.clone(), odd[0].clone()],
            }],
            notes: vec![crate::store::Note {
                id: "N".into(),
                video: own.id.clone(),
                ..Default::default()
            }],
            ..Default::default()
        };
        data.history = [&own, &moved, &odd[0]]
            .map(|v| crate::store::Seen {
                video: v.clone(),
                ..Default::default()
            })
            .into_iter()
            .collect();
        let text = export_backup_json(&data).unwrap();
        let mut back = parse_backup_json(&text).unwrap();
        let sifted = sanitize_backup(&mut back, &Default::default(), &root);
        assert_eq!(back.history.len(), 2);
        assert_eq!(back.later, [own.clone(), moved]);
        assert_eq!(back.liked, std::slice::from_ref(&own));
        assert_eq!(back.lists[0].videos, [own]);
        assert_eq!(back.notes.len(), 1);
        assert_eq!(sifted.left_out, odd.len(), "and the person is told");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_backup_with_odd_numbers_is_no_trouble() {
        let day = crate::stats::today();
        let v = serde_json::json!({
            "hometube_backup": 1,
            "settings": { "zoom": 1e300, "volume": 1e300, "theme": "nord" },
            "history": [{ "video": { "id": "abcdefghijk" }, "pos": null, "at": 5 }],
            "stats": [
                { "day": day, "kind": "video", "amount": 60.0 },
                { "day": -9_000_000_000_i64, "kind": "video", "amount": 60.0 },
                { "day": 9_000_000_000_i64, "kind": "video", "amount": 60.0 },
            ],
        });
        let current = crate::store::Settings {
            proxy: "socks5h://127.0.0.1:9050".into(),
            ..Default::default()
        };
        let mut data = parse_backup_json(&v.to_string()).unwrap();
        let sifted = sanitize_backup(&mut data, &current, Path::new("/v"));
        assert_eq!(sifted.unread, 5);
        assert_eq!((data.history.len(), data.stats.len()), (1, 1));
        assert_eq!((data.settings.zoom, data.settings.volume), (1.0, 1.0));
        // As the next start reads it.
        let text = serde_json::to_string(&data.settings).unwrap();
        let (again, bad) = crate::store::Settings::read(&text);
        assert!(bad.is_empty());
        assert_eq!((again.proxy, again.theme), (current.proxy, "nord".into()));
    }

    #[test]
    fn a_backup_makes_nothing_less_private() {
        use crate::store::Settings;
        let strict = Settings {
            proxy: "socks5h://127.0.0.1:9050".into(),
            strict_server_only: true,
            keep_history: false,
            stats: false,
            search_suggestions: false,
            update_check: false,
            lock_after: 5,
            ..Default::default()
        };
        let mut loose = Data::default();
        loose.settings.through_server = false;
        loose.settings.theme = "nord".into();
        let kept = sanitize_backup(&mut loose, &strict, Path::new("/v")).kept;
        assert_eq!(kept, ["proxy", "stricter privacy switches"]);
        let s = &loose.settings;
        assert_eq!(s.proxy, strict.proxy);
        assert!(s.strict_server_only && s.through_server);
        assert!(!s.keep_history && !s.stats && !s.search_suggestions && !s.update_check);
        assert_eq!((s.lock_after, s.theme.as_str()), (5, "nord"));

        // The other way round the backup's own choices come back.
        let mut mine = Data {
            settings: strict.clone(),
            ..Default::default()
        };
        sanitize_backup(&mut mine, &Settings::default(), Path::new("/v"));
        assert!(mine.settings.strict_server_only && !mine.settings.keep_history);
    }

    #[test]
    fn sanitize_backup_protects_settings_and_strips_unsafe_items() {
        let current = crate::store::Settings {
            server: "http://127.0.0.1:28473".into(),
            fallback_servers: vec!["https://backup.example".into()],
            sponsor_server: "https://sponsor.example".into(),
            dearrow_server: "https://dearrow.example".into(),
            proxy: "socks5://127.0.0.1:9050".into(),
            ext_player: "mpv".into(),
            ext_player_args: "--no-config".into(),
            download_dir: "/home/user/Videos".into(),
            screenshot_dir: "/home/user/Pictures".into(),
            dl_browser: "firefox".into(),
            ..Default::default()
        };

        let mut incoming = Data::default();
        incoming.settings.name = "Alex".into();
        incoming.settings.server = "https://evil.example".into();
        incoming.settings.proxy = "http://evil-proxy.example:8080".into();
        incoming.settings.ext_player = "/bin/sh".into();
        incoming.settings.download_dir = "/tmp/pwn".into();

        incoming.subs.push(Sub {
            id: "UCaaaaaaaaaaaaaaaaaaaaaa".into(),
            name: "Safe".into(),
            avatar: "file:///etc/passwd".into(),
        });
        incoming.subs.push(Sub {
            id: "UCbbbbbbbbbbbbbbbbbbbbbb".into(),
            name: "Good".into(),
            avatar: "https://cdn.example/avatar.png".into(),
        });

        let good_vid = Video {
            id: "dQw4w9WgXcQ".into(),
            title: "Valid".into(),
            avatar: "file:///etc/shadow".into(),
            ..Default::default()
        };
        let bad_vid = Video {
            id: "file:/etc/passwd".into(),
            title: "Bad".into(),
            ..Default::default()
        };
        incoming.liked = vec![good_vid.clone(), bad_vid.clone()];
        incoming.later = vec![bad_vid.clone(), good_vid.clone()];
        incoming.history = vec![
            crate::store::Seen {
                video: good_vid.clone(),
                at: 10,
                pos: 5.0,
                watched: false,
            },
            crate::store::Seen {
                video: bad_vid.clone(),
                at: 11,
                pos: 1.0,
                watched: false,
            },
        ]
        .into();
        incoming.lists.push(List {
            id: "L1".into(),
            name: "List".into(),
            videos: vec![good_vid, bad_vid],
        });

        let sifted = sanitize_backup(&mut incoming, &current, Path::new("/home/user/Videos"));
        assert_eq!(sifted.left_out, 1);
        assert_eq!(
            sifted.kept,
            vec![
                "server addresses",
                "proxy",
                "external player command",
                "local folders & browser cookies",
            ]
        );
        assert_eq!(incoming.settings.name, "Alex");
        assert_eq!(incoming.settings.server, current.server);
        assert_eq!(incoming.settings.fallback_servers, current.fallback_servers);
        assert_eq!(incoming.settings.sponsor_server, current.sponsor_server);
        assert_eq!(incoming.settings.dearrow_server, current.dearrow_server);
        assert_eq!(incoming.settings.proxy, current.proxy);
        assert_eq!(incoming.settings.ext_player, current.ext_player);
        assert_eq!(incoming.settings.ext_player_args, current.ext_player_args);
        assert_eq!(incoming.settings.download_dir, current.download_dir);
        assert_eq!(incoming.settings.screenshot_dir, current.screenshot_dir);
        assert_eq!(incoming.settings.dl_browser, current.dl_browser);

        assert_eq!(incoming.subs[0].avatar, "");
        assert_eq!(incoming.subs[1].avatar, "https://cdn.example/avatar.png");
        assert_eq!(incoming.liked.len(), 1);
        assert_eq!(incoming.liked[0].id, "dQw4w9WgXcQ");
        assert_eq!(incoming.liked[0].avatar, "");
        assert_eq!(incoming.later.len(), 1);
        assert_eq!(incoming.history.len(), 1);
        assert_eq!(incoming.lists[0].videos.len(), 1);
    }

    #[test]
    fn notifications_in_a_backup_are_looked_through_too() {
        let alert = |id: &str| crate::alerts::Alert {
            video: crate::api::Video {
                id: id.into(),
                avatar: "file:///etc/shadow".into(),
                ..Default::default()
            },
            seen: false,
            opened: false,
        };
        let mut incoming = crate::store::Data::default();
        let odd = "x|http://stranger.invalid/a.png|";
        incoming.alerts.list = vec![
            alert("dQw4w9WgXcQ"),
            alert(odd),
            alert("file:/etc/hostname"),
        ];
        let current = crate::store::Settings::default();
        let sifted = sanitize_backup(&mut incoming, &current, Path::new("/nowhere"));
        assert_eq!(sifted.left_out, 2);
        assert_eq!(incoming.alerts.list.len(), 1);
        assert_eq!(incoming.alerts.list[0].video.avatar, "");
    }
}
