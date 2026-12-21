//! Import and export for subscriptions (YouTube Takeout CSV, OPML, FreeTube JSON/.db,
//! HomeTube JSON), playlists, and full library backups.

use crate::store::{Data, List, Sub};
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
    let has_header = lower
        .iter()
        .any(|h| h.contains("channel id") || h.contains("channel title") || h.contains("channel url"));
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

fn split_csv_row(line: &str) -> Vec<String> {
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
                if let Some(child) = map.get(key) {
                    collect_subs_from_value(child, out, seen);
                }
            }
        }
        _ => {}
    }
}

fn sub_from_object(map: &serde_json::Map<String, Value>) -> Option<Sub> {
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
    let avatar = map
        .get("avatar")
        .or_else(|| map.get("thumbnail"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Some(Sub { id, name, avatar })
}

pub fn extract_channel_id(url: &str) -> Option<String> {
    let url = url.trim();
    if let Some((_, q)) = url.split_once("channel_id=") {
        let id: String = q
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if !id.is_empty() {
            return Some(id);
        }
    }
    for marker in ["/channel/", "/feed/channel/"] {
        if let Some((_, rest)) = url.split_once(marker) {
            let id: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if !id.is_empty() {
                return Some(id);
            }
        }
    }
    if url.starts_with("UC")
        && url.len() >= 16
        && url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Some(url.to_string());
    }
    None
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

pub fn export_backup_json(data: &Data) -> Result<String, String> {
    serde_json::to_string_pretty(data).map_err(|e| e.to_string())
}

pub fn parse_backup_json(content: &str) -> Result<Data, String> {
    serde_json::from_str::<Data>(content.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("That backup file couldn't be read: {e}"))
}

// ---------------------------------------------------------------- file dialog workers (off UI thread)

pub enum ImportOutcome {
    Subs(Vec<Sub>),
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

pub fn pick_import_subs() -> Result<ImportOutcome, String> {
    let asked = Instant::now();
    let Some(path) = rfd::FileDialog::new()
        .set_title("Import subscriptions")
        .add_filter(
            "Subscriptions (CSV, OPML, JSON, FreeTube .db)",
            &["csv", "opml", "xml", "json", "db"],
        )
        .pick_file()
    else {
        return Err(dialog_closed(asked));
    };
    let content = read_text(&path)?;
    Ok(ImportOutcome::Subs(parse_subscriptions(&content)?))
}

pub fn pick_restore_backup() -> Result<ImportOutcome, String> {
    let asked = Instant::now();
    let Some(path) = rfd::FileDialog::new()
        .set_title("Restore HomeTube backup")
        .add_filter("JSON backup", &["json"])
        .pick_file()
    else {
        return Err(dialog_closed(asked));
    };
    let content = read_text(&path)?;
    Ok(ImportOutcome::Backup(Box::new(parse_backup_json(&content)?)))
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
    std::fs::write(&path, content).map_err(|e| format!("Couldn't save file: {e}"))?;
    Ok(ImportOutcome::Saved(done_msg.into()))
}

fn read_text(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("That file couldn't be read: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Video;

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
}
