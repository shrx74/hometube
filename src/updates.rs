//! Two quiet background checks: is a newer HomeTube out, and desktop notes for new videos.

use serde_json::Value;

pub const REPO: &str = "shrx74/hometube";
pub const RELEASES: &str = "https://github.com/shrx74/hometube/releases/latest";

/// The newest published version, when it is newer than this one: (version, page address).
pub fn newer_version(proxy: &str) -> Result<Option<String>, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let bytes = crate::downloads::fetch_bytes(&url, proxy)?;
    let info: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let tag = info["tag_name"].as_str().unwrap_or("").trim();
    Ok(is_newer(tag, env!("CARGO_PKG_VERSION")).then(|| clean(tag).to_string()))
}

fn clean(v: &str) -> &str {
    v.trim().trim_start_matches(['v', 'V'])
}

/// Compares versions like "v0.2.10" and "0.2.9" number by number; anything odd is "not newer".
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let parts = |v: &str| -> Option<Vec<u64>> {
        let core = clean(v).split(['-', '+']).next()?;
        core.split('.').map(|p| p.parse().ok()).collect()
    };
    match (parts(candidate), parts(current)) {
        (Some(a), Some(b)) if !a.is_empty() => {
            let n = a.len().max(b.len());
            let get = |v: &Vec<u64>, i| v.get(i).copied().unwrap_or(0);
            (0..n)
                .map(|i| get(&a, i).cmp(&get(&b, i)))
                .find(|o| o.is_ne())
                .is_some_and(|o| o.is_gt())
        }
        _ => false,
    }
}

/// A desktop notification. Titles come from feeds, so they go in as plain arguments
/// (never through a shell) and are cut short.
#[cfg(target_os = "linux")]
pub fn notify(summary: &str, body: &str) {
    let started = crate::downloads::quiet("notify-send")
        .args(["--app-name=HomeTube", "--icon=video-x-generic", "--"])
        .args([shortened(summary, 80), shortened(body, 300)])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(child) = started {
        crate::util::let_go(child);
    }
}

/// Other systems have no program for it that is always there.
#[cfg(not(target_os = "linux"))]
pub fn notify(_summary: &str, _body: &str) {}

/// At most `most` letters, and nothing in it that isn't text.
#[cfg(any(target_os = "linux", test))]
fn shortened(s: &str, most: usize) -> String {
    let mut letters = s.chars().filter(|c| !c.is_control() || *c == '\n');
    let mut short: String = letters.by_ref().take(most).collect();
    if letters.next().is_some() {
        short.push('…');
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_title_is_cut_between_letters() {
        assert_eq!(shortened("ééé", 3), "ééé");
        assert_eq!(shortened("éééé", 3), "ééé…");
        // What isn't text doesn't count.
        assert_eq!(shortened("a\u{1b}b\0\nc", 4), "ab\nc");
        assert_eq!(shortened("", 3), "");
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("v0.2.0", "0.1.2"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("v0.1.2", "0.1.2"));
        assert!(!is_newer("0.1.1", "0.1.2"));
        assert!(!is_newer("nightly", "0.1.2"));
        assert!(!is_newer("", "0.1.2"));
        assert!(is_newer("0.2.0-beta", "0.1.2"));
    }
}
