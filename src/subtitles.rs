//! Fetches, converts (WebVTT → SRT), validates, and caches video subtitles on disk.

use crate::api::{Api, Caption};
use crate::downloads::Downloads;
use crate::util::MayFail;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_CACHED_SUBS: usize = 200;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
pub struct SubFetchResult {
    pub path: PathBuf,
    pub lang: String,
    pub label: String,
}

/// Resolves the on-disk subtitle cache directory (mirroring `images::cache_dir`).
pub fn cache_dir(data_dir: &Path, custom_data_dir: bool) -> PathBuf {
    if custom_data_dir {
        return data_dir.join("cache").join("subtitles");
    }
    if cfg!(target_os = "linux") {
        if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            return xdg.join("hometube").join("subtitles");
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            return home.join(".cache").join("hometube").join("subtitles");
        }
    }
    data_dir.join("cache").join("subtitles")
}

/// Normalizes a language tag for safe filenames and matching.
pub fn clean_lang(lang: &str) -> String {
    let out: String = lang
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .map(|c| c.to_ascii_lowercase())
        .take(16)
        .collect();
    if out.is_empty() {
        "en".into()
    } else {
        out
    }
}

/// Returns the cache file path for a valid 11-character video ID and language.
/// Uses a SHA-256 hash so plaintext video IDs are not exposed in filenames.
pub fn cache_file(cache: &Path, id: &str, lang: &str) -> Option<PathBuf> {
    if !crate::util::is_id(id) {
        return None;
    }
    let norm_lang = clean_lang(lang);
    let key = format!("{id}:{norm_lang}");
    let name = crate::util::hex(Sha256::digest(key.as_bytes()));
    Some(cache.join(format!("{name}.srt")))
}

/// Said when `clear_cache` couldn't remove everything.
pub const NOT_CLEARED: &str =
    "Some saved subtitles couldn't be removed. They show what you watched.";

/// Removes cached `.srt` files from `cache`, and the `.tmp` files and `tmp-` folders that stay
/// behind when the app is closed while it fetches some.
pub fn clear_cache(cache: &Path) -> bool {
    let entries = match fs::read_dir(cache) {
        Ok(all) => all,
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    };
    let mut clean = true;
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && entry.file_name().to_string_lossy().starts_with("tmp-") {
            clean &= fs::remove_dir_all(path).is_ok();
        } else if kind.is_file()
            && matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("srt" | "tmp")
            )
        {
            clean &= fs::remove_file(path).is_ok();
        }
    }
    clean
}

/// Keeps only the `max_files` newest `.srt` files in `cache`, removing older ones.
pub fn prune_cache(cache: &Path, max_files: usize) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    let mut files: Vec<(PathBuf, std::time::SystemTime)> = entries
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                return None;
            }
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("srt") {
                return None;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            Some((path, mtime))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    for (path, _) in files.into_iter().skip(max_files) {
        fs::remove_file(path)
            .may_fail("one too many does no harm, and the next time tries it again");
    }
}

fn normalize_text(input: &str) -> String {
    let stripped = input.strip_prefix('\u{feff}').unwrap_or(input);
    stripped.replace("\r\n", "\n").replace('\r', "\n")
}

fn is_header_keyword(line: &str, kw: &str) -> bool {
    line == kw
        || line
            .strip_prefix(kw)
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

fn is_header_line(trimmed: &str) -> bool {
    is_header_keyword(trimmed, "WEBVTT")
        || is_header_keyword(trimmed, "NOTE")
        || is_header_keyword(trimmed, "STYLE")
        || is_header_keyword(trimmed, "REGION")
        || trimmed.starts_with("Kind:")
        || trimmed.starts_with("Language:")
}

/// Whether this stood between `<` and `>` for the looks or the time, and isn't something said.
/// Reads no further than it must, as `inside` can be nearly the whole line.
fn is_tag(inside: &str) -> bool {
    let name = inside.trim_start_matches('/');
    let ends = |rest: &str| rest.is_empty() || rest.starts_with(['.', ' ', '\t']);
    let is = |k: &str| {
        let start = name.get(..k.len());
        start.is_some_and(|n| n.eq_ignore_ascii_case(k)) && ends(&name[k.len()..])
    };
    let time = |c: char| c.is_ascii_digit() || matches!(c, ':' | '.');
    let known = ["b", "i", "u", "s", "c", "v", "lang", "ruby", "rt", "font"];
    known.into_iter().any(is) || (inside.chars().all(time) && inside.contains(':'))
}

fn strip_vtt_tags(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    // Where the next `>` is. Looked for again only once that is behind, or each `<` of a long
    // line would look through all the rest.
    let mut close = line.find('>');
    while let Some(open) = line[at..].find('<').map(|i| at + i) {
        out.push_str(&line[at..open]);
        at = open + 1;
        if close.is_some_and(|c| c < at) {
            close = line[at..].find('>').map(|i| at + i);
        }
        match close.filter(|c| is_tag(&line[at..*c])) {
            Some(c) => at = c + 1,
            None => out.push('<'),
        }
    }
    out.push_str(&line[at..]);
    out
}

fn decode_entities(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        if let Some(r) = after.strip_prefix("&amp;") {
            out.push('&');
            rest = r;
        } else if let Some(r) = after.strip_prefix("&lt;") {
            out.push('<');
            rest = r;
        } else if let Some(r) = after.strip_prefix("&gt;") {
            out.push('>');
            rest = r;
        } else if let Some(r) = after.strip_prefix("&nbsp;") {
            out.push(' ');
            rest = r;
        } else if let Some(r) = after.strip_prefix("&quot;") {
            out.push('"');
            rest = r;
        } else if let Some(r) = after.strip_prefix("&#39;") {
            out.push('\'');
            rest = r;
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

fn clean_cue_line(line: &str) -> String {
    decode_entities(&strip_vtt_tags(line)).trim().to_string()
}

/// Checks whether subtitle text contains at least one timestamp cue with non-empty cue text.
/// Rejects blank `WEBVTT\n\n` replies from Invidious and header/index-only bodies.
pub fn is_valid_subtitle_text(text: &str) -> bool {
    let norm = normalize_text(text);
    let mut in_cue = false;
    for line in norm.lines() {
        let t = line.trim();
        if t.is_empty() {
            in_cue = false;
            continue;
        }
        if t.contains("-->") {
            in_cue = true;
            continue;
        }
        if in_cue
            && !is_header_line(t)
            && !t.bytes().all(|b| b.is_ascii_digit())
            && !clean_cue_line(t).is_empty()
        {
            return true;
        }
    }
    false
}

/// Returns the cached subtitle path only if it exists and passes `is_valid_subtitle_text`.
pub fn cached_path(cache: &Path, id: &str, lang: &str) -> Option<PathBuf> {
    let p = cache_file(cache, id, lang)?;
    if !p.is_file() {
        return None;
    }
    let text = fs::read_to_string(&p).ok()?;
    is_valid_subtitle_text(&text).then_some(p)
}

fn vtt_ts_to_srt(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (hms, frac) = match s.find(['.', ',']) {
        Some(idx) => (&s[..idx], &s[idx + 1..]),
        None => (s, "000"),
    };
    let parts: Vec<&str> = hms.split(':').collect();
    let (h, m, sec) = match parts.as_slice() {
        [mm, ss] => (0u32, mm.parse::<u32>().ok()?, ss.parse::<u32>().ok()?),
        [hh, mm, ss] => (
            hh.parse::<u32>().ok()?,
            mm.parse::<u32>().ok()?,
            ss.parse::<u32>().ok()?,
        ),
        _ => return None,
    };
    if m >= 60 || sec >= 60 {
        return None;
    }
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut ms = String::with_capacity(3);
    for b in frac.bytes().take(3) {
        ms.push(b as char);
    }
    while ms.len() < 3 {
        ms.push('0');
    }
    Some(format!("{h:02}:{m:02}:{sec:02},{ms}"))
}

/// Converts WebVTT subtitles to clean 1-indexed SRT. Leaves already-SRT text normalized.
pub fn vtt_to_srt(input: &str) -> String {
    let norm = normalize_text(input);
    let trimmed = norm.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if !trimmed.starts_with("WEBVTT") && trimmed.contains("-->") {
        return format!("{trimmed}\n");
    }

    let mut out = String::new();
    let mut cue_index = 0usize;
    let mut block: Vec<&str> = Vec::new();

    let flush = |block: &mut Vec<&str>, cue_index: &mut usize, out: &mut String| {
        if block.is_empty() {
            return;
        }
        let first = block[0].trim();
        if is_header_keyword(first, "WEBVTT")
            || is_header_keyword(first, "NOTE")
            || is_header_keyword(first, "STYLE")
            || is_header_keyword(first, "REGION")
        {
            block.clear();
            return;
        }
        let Some(arrow_pos) = block.iter().position(|l| l.contains("-->")) else {
            block.clear();
            return;
        };
        let timing = block[arrow_pos];
        let Some((left, right)) = timing.split_once("-->") else {
            block.clear();
            return;
        };
        let start = vtt_ts_to_srt(left);
        let end_raw = right.split_whitespace().next().unwrap_or("");
        let end = vtt_ts_to_srt(end_raw);
        let (Some(start), Some(end)) = (start, end) else {
            block.clear();
            return;
        };

        let mut lines: Vec<String> = Vec::new();
        for raw_line in &block[arrow_pos + 1..] {
            let cleaned = clean_cue_line(raw_line);
            if cleaned.is_empty() {
                continue;
            }
            if lines.last().map(String::as_str) != Some(cleaned.as_str()) {
                lines.push(cleaned);
            }
        }
        block.clear();
        if lines.is_empty() {
            return;
        }

        *cue_index += 1;
        out.push_str(&format!(
            "{cue_index}\n{start} --> {end}\n{}\n\n",
            lines.join("\n")
        ));
    };

    for line in norm.lines() {
        // Automatic subtitles begin with a line of just a space, and the first words come after it.
        let begins = !line.is_empty() && block.last().is_some_and(|l| l.contains("-->"));
        if line.trim().is_empty() && !begins {
            flush(&mut block, &mut cue_index, &mut out);
        } else {
            block.push(line);
        }
    }
    flush(&mut block, &mut cue_index, &mut out);
    out
}

fn lang_match_rank(candidate: &str, target: &str) -> Option<u8> {
    let c = candidate.trim().to_ascii_lowercase();
    let t = target.trim().to_ascii_lowercase();
    if c.is_empty() || t.is_empty() {
        return None;
    }
    if c == t {
        return Some(0);
    }
    if c.starts_with(&t) && matches!(c.as_bytes().get(t.len()), Some(b'-' | b'_')) {
        return Some(1);
    }
    None
}

fn write_atomic(dest: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            crate::lock::private_folder(parent)
                .map_err(|e| format!("Couldn't create subtitle cache folder: {e}"))?;
        }
    }
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("sub.srt");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dest.with_file_name(format!(
        ".{file_name}.{}-{}-{seq}.tmp",
        std::process::id(),
        crate::util::now_ms()
    ));
    crate::util::write_private_file(&tmp, content).map_err(|e| {
        fs::remove_file(&tmp)
            .may_fail("what went wrong first is told, and clearing takes this along");
        format!("Couldn't write subtitle cache file: {e}")
    })?;
    fs::rename(&tmp, dest).map_err(|e| {
        fs::remove_file(&tmp)
            .may_fail("what went wrong first is told, and clearing takes this along");
        format!("Couldn't save subtitle cache file: {e}")
    })?;
    Ok(())
}

fn cleanup_ytdlp_temp(raw: &Path, cache: &Path) {
    let subdir = match (raw.parent(), cache.canonicalize()) {
        (Some(parent), Ok(cache_c)) => parent
            .canonicalize()
            .ok()
            .filter(|p| p != &cache_c && p.starts_with(&cache_c)),
        _ => None,
    };
    fs::remove_file(raw).may_fail("its text is read already, and clearing takes it along");
    if let Some(dir) = subdir {
        fs::remove_dir_all(dir).may_fail("clearing takes it along");
    }
}

/// Where the server has these subtitles, best place first. YouTube often gives Invidious itself an
/// empty file or a page that says "Sorry", but not its companion, which gets the videos too.
/// Servers without one say so at once.
fn addresses(usual: &str) -> Vec<String> {
    const PATH: &str = "/api/v1/captions/";
    let companion = usual
        .split_once(PATH)
        .filter(|(server, _)| !server.ends_with("/companion"))
        .map(|(server, rest)| format!("{server}/companion{PATH}{rest}"));
    companion.into_iter().chain([usual.to_string()]).collect()
}

/// Fetches a subtitle file via cache → server captions (non-auto before auto) → yt-dlp.
pub fn fetch_subtitle(
    api: &Api,
    dl: &Downloads,
    cache: &Path,
    id: &str,
    lang: &str,
    server_captions: &[Caption],
    allow_ytdlp: bool,
) -> Result<SubFetchResult, String> {
    if !crate::util::is_id(id) {
        return Err("Invalid video ID.".into());
    }
    let norm_lang = clean_lang(lang);
    if let Some(path) = cached_path(cache, id, &norm_lang) {
        return Ok(SubFetchResult {
            path,
            lang: norm_lang.clone(),
            label: norm_lang.to_uppercase(),
        });
    }

    let mut failed = false;
    let mut candidates: Vec<(bool, u8, &Caption)> = server_captions
        .iter()
        .filter_map(|c| {
            let rank = lang_match_rank(&c.lang, &norm_lang)?;
            let is_auto = c.label.to_lowercase().contains("auto");
            Some((is_auto, rank, c))
        })
        .collect();
    candidates.sort_by_key(|(is_auto, rank, _)| (*is_auto, *rank));

    for (_, _, c) in candidates {
        for address in addresses(&c.url) {
            let text = api.own_text(&address).unwrap_or_default();
            if is_valid_subtitle_text(&text) {
                let srt = vtt_to_srt(&text);
                let dest = cache_file(cache, id, &norm_lang)
                    .ok_or_else(|| "Invalid video ID.".to_string())?;
                write_atomic(&dest, &srt)?;
                prune_cache(cache, MAX_CACHED_SUBS);
                return Ok(SubFetchResult {
                    path: dest,
                    lang: norm_lang,
                    label: c.label.clone(),
                });
            }
        }
        failed = true;
    }

    if allow_ytdlp {
        let raw = dl.fetch_subtitle_ytdlp(id, &norm_lang, cache)?;
        let read_res = fs::read_to_string(&raw)
            .map_err(|e| format!("Couldn't read downloaded subtitle file: {e}"));
        cleanup_ytdlp_temp(&raw, cache);
        let text = read_res?;
        if !is_valid_subtitle_text(&text) {
            return Err("The downloaded subtitle file was empty.".into());
        }
        let srt = vtt_to_srt(&text);
        let dest =
            cache_file(cache, id, &norm_lang).ok_or_else(|| "Invalid video ID.".to_string())?;
        write_atomic(&dest, &srt)?;
        prune_cache(cache, MAX_CACHED_SUBS);
        return Ok(SubFetchResult {
            path: dest,
            lang: norm_lang.clone(),
            label: format!("{} (yt-dlp)", norm_lang.to_uppercase()),
        });
    }

    Err(if failed {
        "This video has subtitles, but YouTube isn't giving them out right now. Try again later."
    } else {
        "This video has no subtitles in this language."
    }
    .into())
}

/// Reads a subtitle file from disk, validates it, and returns normalized SRT text.
pub fn read_as_srt(path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("Couldn't read subtitle file: {e}"))?;
    if !is_valid_subtitle_text(&text) {
        return Err("The subtitle file was empty or invalid.".into());
    }
    Ok(vtt_to_srt(&text))
}

/// Turns SRT text into transcript lines: (start in seconds, text). Tags are dropped, and the
/// rolling repeats of auto-generated subtitles are folded into one line each.
pub fn cues(srt: &str) -> Vec<(f64, String)> {
    fn seconds(t: &str) -> Option<f64> {
        let t = t.trim().replace(',', ".");
        let mut parts = t.split(':').rev();
        let s: f64 = parts.next()?.parse().ok()?;
        let m: f64 = parts.next().unwrap_or("0").parse().ok()?;
        let h: f64 = parts.next().unwrap_or("0").parse().ok()?;
        // A broken file can say "NaN" or "inf", which nothing can jump to.
        Some(h * 3600.0 + m * 60.0 + s).filter(|t| t.is_finite() && *t >= 0.0)
    }
    fn plain(line: &str) -> String {
        strip_vtt_tags(line)
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&nbsp;", " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }
    let mut out: Vec<(f64, String)> = Vec::new();
    let mut seen_lines: Vec<String> = Vec::new();
    for block in srt.replace("\r\n", "\n").split("\n\n") {
        let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
        let Some(start) = lines
            .next()
            .and_then(|l| l.split("-->").next())
            .and_then(seconds)
        else {
            continue;
        };
        // Auto captions repeat the previous line above the new one; keep only new lines.
        let fresh: Vec<String> = lines
            .map(plain)
            .filter(|l| !l.is_empty())
            .filter(|l| !seen_lines.iter().rev().take(3).any(|s| s == l))
            .collect();
        if fresh.is_empty() {
            continue;
        }
        seen_lines.extend(fresh.iter().cloned());
        out.push((start, fresh.join(" ")));
    }
    out
}

// ------------------------------------------------------------ one line at a time

#[derive(Clone, Debug, PartialEq)]
struct Line {
    start: u64,
    end: u64,
    text: String,
}

/// Shortest time (ms) a piece of a split subtitle stays up; anything quicker can't be read.
const MIN_PIECE_MS: u64 = 700;

/// How many letters fit comfortably on one line, for a text size on the player's 720-line scale.
/// Shorts are narrow, so there a subtitle may wrap once.
pub fn line_room(size: u32, monospace: bool, short: bool) -> usize {
    let letter = size.clamp(20, 80) as f32 * if monospace { 0.62 } else { 0.5 };
    if short {
        ((355.0 / letter) as usize * 2).clamp(16, 60)
    } else {
        ((1230.0 / letter) as usize).clamp(24, 60)
    }
}

/// Chinese, Japanese and Korean letters take twice the room and may be parted anywhere.
fn is_wide(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0x20000..=0x3FFFD)
}

fn text_width(s: &str) -> usize {
    s.chars().map(|c| if is_wide(c) { 2 } else { 1 }).sum()
}

fn srt_ms(raw: &str) -> Option<u64> {
    let ts = vtt_ts_to_srt(raw)?;
    let (hms, ms) = ts.split_once(',')?;
    let mut total = 0u64;
    for part in hms.split(':') {
        total = total * 60 + part.parse::<u64>().ok()?;
    }
    Some(total * 1000 + ms.parse::<u64>().ok()?)
}

fn ms_srt(t: u64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        t / 3_600_000,
        t / 60_000 % 60,
        t / 1000 % 60,
        t % 1000
    )
}

/// Drops `{\an8}`-style placement codes some subtitle files carry.
fn strip_codes(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find("{\\") {
        out.push_str(&rest[..at]);
        match rest[at..].find('}') {
            Some(end) => rest = &rest[at + end + 1..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Cuts `text` into pieces of at most `room` letters, about equally long, at a natural spot.
fn split_text(text: &str, room: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    let mut width = text_width(rest);
    loop {
        if width <= room {
            if !rest.is_empty() {
                out.push(rest.to_string());
            }
            return out;
        }
        let goal = width as f32 / width.div_ceil(room) as f32;
        let mut best: Option<(f32, usize)> = None;
        let mut at = 0usize;
        let mut before: Option<char> = None;
        for (i, c) in rest.char_indices() {
            if at > room {
                break;
            }
            if let Some(b) = before {
                let gap = c.is_whitespace();
                let wide = is_wide(b) && is_wide(c) && !"、。，．！？」』）".contains(c);
                if gap || wide {
                    // Ending on punctuation reads better than ending in the middle of a phrase.
                    let bonus = match b {
                        '.' | '!' | '?' | '。' | '！' | '？' | '…' => 0.35,
                        ',' | ';' | ':' | '、' | '，' => 0.25,
                        _ => 0.0,
                    } * goal;
                    let miss = (at as f32 - goal).abs() - bonus;
                    if at > 0 && best.is_none_or(|(m, _)| miss < m) {
                        best = Some((miss, i));
                    }
                }
            }
            at += if is_wide(c) { 2 } else { 1 };
            before = Some(c);
        }
        // One endless word: leave it whole.
        let Some((_, i)) = best else {
            out.push(rest.to_string());
            return out;
        };
        out.push(rest[..i].trim_end().to_string());
        let next = rest[i..].trim_start();
        width -= text_width(&rest[..rest.len() - next.len()]);
        rest = next;
    }
}

/// Rewrites subtitles so that one line shows at a time.
///
/// YouTube's automatic subtitles overlap: each line begins before the last one is over, and some
/// files repeat the last line above the new one. Players stack those, so two boxes jump about.
/// Here every line ends when the next begins, repeats go, and long ones are shown in parts.
pub fn one_line(srt: &str, room: usize) -> String {
    let room = room.max(8);
    let mut raw: Vec<(u64, u64, Vec<String>)> = Vec::new();
    for block in normalize_text(srt).split("\n\n") {
        let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
        let Some((a, b)) = lines.next().and_then(|l| l.split_once("-->")) else {
            continue;
        };
        let end = b.split_whitespace().next().unwrap_or("");
        let (Some(start), Some(end)) = (srt_ms(a), srt_ms(end)) else {
            continue;
        };
        let text: Vec<String> = lines
            .map(|l| {
                let l = clean_cue_line(&strip_codes(l));
                l.split_whitespace().collect::<Vec<_>>().join(" ")
            })
            .filter(|l| !l.is_empty())
            .collect();
        if end > start && !text.is_empty() {
            raw.push((start, end, text));
        }
    }
    raw.sort_by_key(|c| c.0);

    let mut cues: Vec<Line> = Vec::new();
    let mut last_line = String::new();
    for (start, end, mut text) in raw {
        let follows = cues.last().is_some_and(|p| start <= p.end + 250);
        if follows && text[0] == last_line {
            if text.len() == 1 {
                // The same line held a little longer.
                if let Some(p) = cues.last_mut() {
                    p.end = p.end.max(end);
                }
                continue;
            }
            text.remove(0);
        }
        last_line = text.last().cloned().unwrap_or_default();
        let text = text.join(" ");
        match cues.last_mut() {
            // Two that begin (almost) together belong together, such as two people talking.
            Some(p) if start < p.start + 300 => {
                p.text.push(' ');
                p.text.push_str(&text);
                p.end = p.end.max(end);
            }
            _ => cues.push(Line { start, end, text }),
        }
    }

    let starts: Vec<u64> = cues.iter().map(|c| c.start).collect();
    for (c, next) in cues.iter_mut().zip(starts.iter().skip(1)) {
        c.end = c.end.min(*next);
    }

    // A word that would only flash by joins the line after it (or before it), if there is room.
    let mut calm: Vec<Line> = Vec::new();
    for c in cues {
        match calm.last_mut() {
            Some(p)
                if c.start <= p.end + 50
                    && (p.end - p.start < MIN_PIECE_MS || c.end - c.start < MIN_PIECE_MS)
                    && text_width(&p.text) + 1 + text_width(&c.text) <= room =>
            {
                p.text = format!("{} {}", p.text, c.text);
                p.end = c.end;
            }
            _ => calm.push(c),
        }
    }
    let cues = calm;

    let mut out = String::new();
    let mut n = 0;
    let mut put = |start: u64, end: u64, text: &str| {
        n += 1;
        out.push_str(&format!(
            "{n}\n{} --> {}\n{text}\n\n",
            ms_srt(start),
            ms_srt(end)
        ));
    };
    for c in &cues {
        let long = c.end - c.start;
        let mut pieces = split_text(&c.text, room);
        // No time to show the parts one after another: fewer, longer parts.
        let most = (long / MIN_PIECE_MS).max(1) as usize;
        if pieces.len() > most {
            pieces = split_text(&c.text, text_width(&c.text).div_ceil(most).max(room));
            if pieces.len() > most {
                pieces = vec![c.text.clone()];
            }
        }
        let total: usize = pieces.iter().map(|p| text_width(p)).sum::<usize>().max(1);
        let (mut at, mut done) = (c.start, 0usize);
        for (i, p) in pieces.iter().enumerate() {
            done += text_width(p);
            let end = if i + 1 == pieces.len() {
                c.end
            } else {
                // Counted wide, as a broken file can give times of many thousand years.
                c.start + (u128::from(long) * done as u128 / total as u128) as u64
            };
            put(at, end, p);
            at = end;
        }
    }
    out
}

#[cfg(test)]
mod one_line_tests {
    use super::*;

    fn shown(srt: &str, room: usize) -> Vec<Line> {
        let out = one_line(srt, room);
        out.split("\n\n")
            .filter(|b| !b.trim().is_empty())
            .map(|b| {
                let l: Vec<&str> = b.lines().collect();
                assert_eq!(l.len(), 3, "more than one line at once: {b}");
                let (a, e) = l[1].split_once(" --> ").unwrap();
                Line {
                    start: srt_ms(a).unwrap(),
                    end: srt_ms(e).unwrap(),
                    text: l[2].into(),
                }
            })
            .collect()
    }

    fn never_overlaps(c: &[Line]) {
        for p in c.windows(2) {
            assert!(p[0].end <= p[1].start, "{p:?}");
        }
        assert!(c.iter().all(|c| c.end > c.start));
    }

    #[test]
    fn overlapping_automatic_lines_take_turns() {
        let srt = "1\n00:00:00,120 --> 00:00:02,240\nMan gets fired, makes it a hundred times\n\n\
                   2\n00:00:01,800 --> 00:00:03,800\nworse.\n\n\
                   3\n00:00:02,240 --> 00:00:05,000\n&gt;&gt; You need to understand protocol.\n\n";
        let c = shown(srt, 60);
        never_overlaps(&c);
        // "worse." alone would flash by, so it stays with its sentence.
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].text, "Man gets fired, makes it a hundred times worse.");
        assert_eq!((c[0].start, c[0].end), (120, 2240));
        assert_eq!(c[1].text, ">> You need to understand protocol.");
    }

    #[test]
    fn times_that_make_no_sense_are_cut_up_like_others() {
        // Nearly half a million years, and enough words for many parts.
        let words = "one two three four five six seven eight nine ten ".repeat(200);
        let srt = format!("1\n00:00:00,000 --> 4294967295:00:00,000\n{words}\n\n");
        let c = shown(&srt, 24);
        never_overlaps(&c);
        assert!(c.len() > 400);
        assert_eq!(c.last().unwrap().end, 4_294_967_295 * 3_600_000);
    }

    #[test]
    fn rolling_repeats_show_once() {
        let srt = "1\n00:00:01,000 --> 00:00:03,000\nhello there\n\n\
                   2\n00:00:03,000 --> 00:00:03,010\nhello there\n\n\
                   3\n00:00:03,010 --> 00:00:05,000\nhello there\nto the cabin\n\n";
        let c = shown(srt, 60);
        never_overlaps(&c);
        let t: Vec<&str> = c.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(t, ["hello there", "to the cabin"]);
    }

    #[test]
    fn written_two_line_subtitles_are_joined_or_shown_in_parts() {
        let short = "1\n00:00:01,000 --> 00:00:03,000\nYes,\n{\\an8}<i>of course.</i>\n\n";
        assert_eq!(shown(short, 60)[0].text, "Yes, of course.");

        let long = "1\n00:00:01,000 --> 00:00:07,000\nI walked across the whole valley in a day,\n\
                    and this is everything that went wrong.\n\n";
        let c = shown(long, 50);
        never_overlaps(&c);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].text, "I walked across the whole valley in a day,");
        assert_eq!((c[0].start, c[1].end), (1000, 7000));
    }

    #[test]
    fn parts_never_flash_by_and_other_scripts_split() {
        let quick = "1\n00:00:01,000 --> 00:00:02,000\nthis one is far too quick to be cut into several parts\n\n";
        assert_eq!(shown(quick, 20).len(), 1);
        let jp = format!(
            "1\n00:00:01,000 --> 00:00:09,000\n{}\n\n",
            "日本の小さな村を歩く".repeat(4)
        );
        let c = shown(&jp, 40);
        never_overlaps(&c);
        assert!(c.len() >= 2 && c.iter().all(|c| text_width(&c.text) <= 40));
        assert_eq!(one_line("nonsense", 40), "");
    }

    /// Checks real files: HOMETUBE_SUBS=folder cargo test real_files -- --nocapture
    #[test]
    fn real_files_never_stack() {
        let Some(dir) = std::env::var_os("HOMETUBE_SUBS") else {
            return;
        };
        for f in fs::read_dir(dir).unwrap().flatten() {
            let srt = read_as_srt(&f.path()).unwrap();
            let c = shown(&srt, 60);
            never_overlaps(&c);
            let quick = c.iter().filter(|c| c.end - c.start < 500).count();
            let widest = c.iter().map(|c| text_width(&c.text)).max().unwrap_or(0);
            println!(
                "{} cues, {quick} under half a second, widest {widest}",
                c.len()
            );
        }
    }

    #[test]
    fn room_follows_the_text_size() {
        assert!(line_room(64, false, false) < line_room(40, false, false));
        assert!(line_room(40, false, true) < line_room(40, false, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_read_srt_and_fold_rolling_repeats() {
        let srt = "1\n00:00:01,000 --> 00:00:03,000\n<i>Hello</i> &amp; welcome\n\n\
                   2\n00:00:03,000 --> 00:00:05,000\nHello &amp; welcome\nto the cabin\n\n\
                   3\n01:02:03,500 --> 01:02:04,000\n\n\n";
        let c = cues(srt);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], (1.0, "Hello & welcome".to_string()));
        assert_eq!(c[1], (3.0, "to the cabin".to_string()));
        assert!(cues("nonsense").is_empty());
    }

    #[test]
    fn clean_lang_sanitizes_values() {
        assert_eq!(clean_lang(""), "en");
        assert_eq!(clean_lang("   "), "en");
        assert_eq!(clean_lang("EN-US"), "en-us");
        assert_eq!(clean_lang("../../etc"), "etc");
        assert_eq!(clean_lang("en.*"), "en");
        assert_eq!(clean_lang("en,es"), "enes");
        assert_eq!(clean_lang("!!!"), "en");
        assert_eq!(clean_lang("abcdefghijklmnopqrstuvwxyz").len(), 16);
    }

    #[test]
    fn valid_subtitle_text_filters_blank_and_headers() {
        assert!(!is_valid_subtitle_text(""));
        assert!(!is_valid_subtitle_text("WEBVTT\n\n"));
        assert!(!is_valid_subtitle_text(
            "WEBVTT\nKind: captions\nLanguage: en\n\n"
        ));
        assert!(!is_valid_subtitle_text(
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n\n"
        ));
        assert!(is_valid_subtitle_text(
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHello world"
        ));
        assert!(is_valid_subtitle_text(
            "1\n00:00:01,000 --> 00:00:02,000\nHello world\n"
        ));
    }

    /// What YouTube does to a server: the way through the companion works, the usual one gives a
    /// page or an empty file. And a server from before there was a companion.
    #[test]
    fn subtitles_come_from_whichever_part_of_the_server_has_them() {
        use std::io::{BufRead as _, BufReader, Write as _};
        let good = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHello\n";
        for (companion, usual) in [
            (good, "<html><title>Sorry...</title></html>"),
            (good, "WEBVTT\nKind: captions\nLanguage: en\n\n"),
            ("", good),
            ("", ""),
        ] {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", l.local_addr().unwrap());
            std::thread::spawn(move || {
                for mut c in l.incoming().flatten() {
                    let mut line = String::new();
                    BufReader::new(&c).read_line(&mut line).unwrap();
                    let body = if line.contains(" /companion/api/v1/captions/demo0000001?label=") {
                        companion
                    } else {
                        usual
                    };
                    let state = if body.is_empty() { "404 X" } else { "200 X" };
                    let _ = write!(
                        c,
                        "HTTP/1.1 {state}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
            });
            let dir = std::env::temp_dir().join(format!("hometube-subs-{}", crate::util::now_ms()));
            let api = Api::with_servers(vec![base.clone()], "");
            let dl = Downloads::new(&Default::default(), &dir, Default::default(), true, false);
            let list = [Caption {
                label: "English (auto-generated)".into(),
                lang: "en".into(),
                url: format!(
                    "{base}/api/v1/captions/demo0000001?label=English+%28auto-generated%29"
                ),
            }];
            let get =
                |lang: &str| fetch_subtitle(&api, &dl, &dir, "demo0000001", lang, &list, false);
            let got = get("en");
            if companion.is_empty() && usual.is_empty() {
                assert!(got.unwrap_err().contains("has subtitles, but"));
                assert!(get("de").unwrap_err().contains("no subtitles in this"));
            } else {
                assert!(read_as_srt(&got.unwrap().path).unwrap().contains("Hello"));
            }
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn automatic_subtitles_keep_their_first_words() {
        let vtt = "WEBVTT\n\n00:00:12.559 --> 00:00:14.350\n \nso<00:00:12.759><c> in</c>\n\n\
                   00:00:14.350 --> 00:00:14.360\nso in\n \n\n\
                   00:00:14.360 --> 00:00:17.029\nso in\ncollege<00:00:15.360><c> I</c>\n";
        let srt = vtt_to_srt(vtt);
        let said = [(12.559, "so in".to_string()), (14.36, "college I".into())];
        assert_eq!(cues(&srt), said);
        assert!(one_line(&srt, 40).contains("00:00:12,559 --> 00:00:14,360\nso in"));
    }

    #[test]
    fn vtt_to_srt_converts_and_cleans_cues() {
        let vtt = "\u{feff}WEBVTT\nKind: captions\nLanguage: en\n\n\
NOTE this is a comment\n\n\
STYLE\n::cue { color: white; }\n\n\
REGION\nid:r1\n\n\
cue-1\n00:01.250 --> 00:03.500 align:start position:0%\n\
Hello<00:00:02.000><c> world</c> &amp; &lt;friends&gt; &quot;ok&quot; &#39;hi&#39;&nbsp;!\n\
Hello world &amp; &lt;friends&gt; &quot;ok&quot; &#39;hi&#39;&nbsp;!\n\n\
01:02:03.400 --> 01:02:05.000\n\
<c>   </c>\n\n\
01:02:06.1 --> 01:02:08\n\
<v Speaker>Final line</v>\n";
        let srt = vtt_to_srt(vtt);
        assert_eq!(
            srt,
            "1\n00:00:01,250 --> 00:00:03,500\nHello world & <friends> \"ok\" 'hi' !\n\n\
2\n01:02:06,100 --> 01:02:08,000\nFinal line\n\n"
        );

        let already_srt = "1\r\n00:00:01,000 --> 00:00:02,000\r\nHi there\r\n";
        assert_eq!(
            vtt_to_srt(already_srt),
            "1\n00:00:01,000 --> 00:00:02,000\nHi there\n"
        );
    }

    #[test]
    fn cached_path_round_trip_and_id_check() {
        let dir = std::env::temp_dir().join(format!(
            "hometube-sub-test-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        let _ = fs::create_dir_all(&dir);
        let id = "dQw4w9WgXcQ";

        assert!(cached_path(&dir, "bad", "en").is_none());
        assert!(cache_file(&dir, "../etc/pass", "en").is_none());

        let dest = cache_file(&dir, id, "EN").unwrap();
        let name = dest.file_name().unwrap().to_string_lossy();
        assert!(!name.contains(id));
        assert!(name.ends_with(".srt"));
        write_atomic(
            &dest,
            "1\n00:00:01,000 --> 00:00:02,000\nNever gonna give you up\n",
        )
        .unwrap();
        assert_eq!(cached_path(&dir, id, "en"), Some(dest.clone()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dest), 0o600);
            let dest = dir.join("new").join("a.srt");
            write_atomic(&dest, "x").unwrap();
            assert_eq!(mode(&dir.join("new")), 0o700);
        }

        write_atomic(&dest, "WEBVTT\n\n").unwrap();
        assert!(cached_path(&dir, id, "en").is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_cache_removes_subtitles_and_what_is_left_of_fetching_them() {
        let dir = std::env::temp_dir().join(format!(
            "hometube-sub-clear-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let srt = dir.join("abc.srt");
        let tmp = dir.join(".abc.srt.1.tmp");
        let keep = dir.join("notes.txt");
        fs::write(&srt, b"sub").unwrap();
        fs::write(&tmp, b"tmp").unwrap();
        fs::write(&keep, b"keep").unwrap();
        // The app was closed while yt-dlp fetched some. The name says for which video.
        let left = dir.join("tmp-dQw4w9WgXcQ-1-2");
        fs::create_dir(&left).unwrap();
        fs::write(left.join("dQw4w9WgXcQ.en.vtt"), b"sub").unwrap();

        assert!(clear_cache(&dir));
        assert!(!srt.exists());
        assert!(!tmp.exists());
        assert!(!left.exists());
        assert!(keep.exists());

        // Missing directory is ignored safely.
        assert!(clear_cache(&dir.join("missing")));
        // What isn't a folder can't be looked through.
        assert!(!clear_cache(&keep));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_cache_keeps_only_newest_srt_files() {
        let dir = std::env::temp_dir().join(format!(
            "hometube-sub-prune-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let old = dir.join("old.srt");
        let mid = dir.join("mid.srt");
        let new = dir.join("new.srt");
        let other = dir.join("keep.txt");

        let base =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        for (path, offset) in [(&old, 10u64), (&mid, 20), (&new, 30)] {
            fs::write(path, b"sub").unwrap();
            let f = fs::OpenOptions::new().write(true).open(path).unwrap();
            f.set_modified(base + std::time::Duration::from_secs(offset))
                .unwrap();
        }
        fs::write(&other, b"keep").unwrap();

        prune_cache(&dir, 2);
        assert!(!old.exists());
        assert!(mid.exists());
        assert!(new.exists());
        assert!(other.exists());

        prune_cache(&dir, 5);
        assert!(mid.exists());
        assert!(new.exists());

        // Missing directory is ignored safely.
        prune_cache(&dir.join("missing"), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tag_goes_to_its_end_whatever_is_inside() {
        assert_eq!(strip_vtt_tags("<v Bob <b>Hello</b> <3 you"), "Hello <3 you");
        assert_eq!(
            strip_vtt_tags("a > b <i>c</i> <00:01.5>d <c"),
            "a > b c d <c"
        );
        assert_eq!(strip_vtt_tags("<bé>x</Font size=1>y"), "<bé>xy");
    }

    /// It is read on the thread that draws, so the window would stand still.
    #[test]
    fn a_line_full_of_brackets_is_read_quickly() {
        let began = std::time::Instant::now();
        for line in ["<".repeat(400_000), "<:".repeat(200_000)] {
            assert_eq!(strip_vtt_tags(&line), line);
        }
        assert!(began.elapsed().as_secs() < 2, "{:?}", began.elapsed());
    }

    #[test]
    fn long_lines_are_cut_up_quickly() {
        let words = "word ".repeat(120_000);
        let one = format!("1\n00:00:01,000 --> 00:00:09,000\n{words}\n");
        let many = "1\n00:00:01,000 --> 00:00:09,000\nsome words\n\n".repeat(40_000);
        for srt in [one, many] {
            let began = std::time::Instant::now();
            assert!(one_line(&srt, 40).contains("word"));
            assert!(began.elapsed().as_secs() < 2, "{:?}", began.elapsed());
        }
    }

    #[test]
    fn what_is_said_between_angle_brackets_stays() {
        let said = |line: &str| {
            let srt = format!("1\n00:00:01,000 --> 00:00:02,000\n{line}\n");
            cues(&srt).pop().map(|c| c.1)
        };
        for (line, want) in [
            ("I <3 you", "I <3 you"),
            ("5 < 6 and 7 > 6", "5 < 6 and 7 > 6"),
            ("<sighs> Fine.", "<sighs> Fine."),
            ("<i>Really</i> <font color=\"red\">red</font>", "Really red"),
            ("<c.colorE5E5E5>word<00:00:01.500><c> by</c>", "word by"),
            ("<v Anna>Hello", "Hello"),
        ] {
            assert_eq!(said(line).as_deref(), Some(want));
            assert_eq!(clean_cue_line(line), want);
        }
    }
}
