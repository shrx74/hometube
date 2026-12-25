//! How YouTube writes numbers and times, and the codes it takes instead of words.

/// "37,707,241 views", "1.26M subscribers", "95 videos" → the number at the front.
pub(super) fn amount(said: &str) -> Option<i64> {
    let said = said.trim();
    if said.starts_with("No ") {
        return Some(0);
    }
    let end = said
        .find(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.'))
        .unwrap_or(said.len());
    let n: f64 = said[..end].replace(',', "").parse().ok()?;
    // Only right behind the number: "3 Movies" isn't three million.
    let times = match said[end..].chars().next() {
        Some('K') => 1e3,
        Some('M') => 1e6,
        Some('B') => 1e9,
        _ => 1.0,
    };
    Some((n * times).round() as i64)
}

/// "Streamed 2y ago" or "3 months ago" → about when that was, or 0.
pub(super) fn since(said: &str, now: i64) -> i64 {
    let Some(said) = said.trim().strip_suffix(" ago") else {
        return 0;
    };
    let Some(at) = said.find(|c: char| c.is_ascii_digit()) else {
        return 0;
    };
    let said = &said[at..];
    let end = said
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(said.len());
    let Ok(n) = said[..end].parse::<i64>() else {
        return 0;
    };
    let one = match said[end..].trim() {
        u if u.starts_with("mo") => 2_592_000,
        u if u.starts_with('s') => 1,
        u if u.starts_with('m') => 60,
        u if u.starts_with('h') => 3600,
        u if u.starts_with('d') => 86_400,
        u if u.starts_with('w') => 604_800,
        u if u.starts_with('y') => 31_536_000,
        _ => return 0,
    };
    now.saturating_sub(n.saturating_mul(one)).max(0)
}

/// A code in YouTube's own packed form: numbered fields, each a number, a text or more fields.
#[derive(Default)]
struct Packed(Vec<u8>);

impl Packed {
    fn varint(&mut self, mut n: u64) {
        while n >= 0x80 {
            self.0.push(n as u8 | 0x80);
            n >>= 7;
        }
        self.0.push(n as u8);
    }

    fn number(mut self, field: u64, n: u64) -> Self {
        self.varint(field << 3);
        self.varint(n);
        self
    }

    fn bytes(mut self, field: u64, b: &[u8]) -> Self {
        self.varint(field << 3 | 2);
        self.varint(b.len() as u64);
        self.0.extend(b);
        self
    }

    fn code(&self) -> String {
        const SIGNS: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for three in self.0.chunks(3) {
            let n =
                three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
            for i in 0..4 {
                out.push(if i <= three.len() {
                    SIGNS[(n >> (18 - 6 * i)) as usize & 63] as char
                } else {
                    '='
                });
            }
        }
        out
    }
}

/// The filters of a search, from the words the pages use for them ("&type=video&date=week").
pub(super) fn filters(extra: &str) -> String {
    let (mut chosen, mut order) = (Vec::new(), None);
    for (what, which) in extra.split('&').filter_map(|p| p.split_once('=')) {
        for one in which.split(',') {
            let (field, n) = match (what, one) {
                ("sort", "views") => {
                    order = Some(3);
                    continue;
                }
                // Within the last hour isn't among the choices any more.
                ("date", "hour" | "today") => (1, 2),
                ("date", "week") => (1, 3),
                ("date", "month") => (1, 4),
                ("date", "year") => (1, 5),
                ("type", "video") => (2, 1),
                ("type", "channel") => (2, 2),
                ("type", "playlist") => (2, 3),
                ("type", "movie") => (2, 4),
                ("duration", "short") => (3, 4),
                ("duration", "medium") => (3, 5),
                ("duration", "long") => (3, 2),
                ("features", "hd") => (4, 1),
                ("features", "subtitles") => (5, 1),
                ("features", "creative_commons") => (6, 1),
                ("features", "live") => (8, 1),
                ("features", "4k") => (14, 1),
                ("features", "360") => (15, 1),
                ("features", "hdr") => (25, 1),
                _ => continue,
            };
            chosen.push((field, n));
        }
    }
    chosen.sort();
    let inner = chosen
        .into_iter()
        .fold(Packed::default(), |p, (field, n)| p.number(field, n));
    let mut all = Packed::default();
    if let Some(n) = order {
        all = all.number(1, n);
    }
    if !inner.0.is_empty() {
        all = all.bytes(2, &inner.0);
    }
    all.code()
}

/// Where the comments of a video begin.
pub(super) fn comments_of(id: &str, newest: bool) -> String {
    let what = Packed::default()
        .bytes(4, id.as_bytes())
        .number(6, newest.into())
        .number(15, 2);
    let place = Packed::default()
        .bytes(4, &what.0)
        .bytes(8, b"comments-section");
    let video = Packed::default().bytes(2, id.as_bytes());
    Packed::default()
        .bytes(2, &video.0)
        .number(3, 6)
        .bytes(6, &place.0)
        .code()
}

/// The page of a hashtag.
pub(super) fn hashtag(tag: &str) -> String {
    let what = Packed::default().bytes(1, tag.as_bytes()).number(3, 1);
    Packed::default().bytes(93, &what.0).code()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_the_way_youtube_writes_them() {
        for (said, n) in [
            ("37,707,241 views", Some(37_707_241)),
            ("1.26M subscribers", Some(1_260_000)),
            ("372K views", Some(372_000)),
            ("16 views", Some(16)),
            ("5,709 watching", Some(5_709)),
            ("No views", Some(0)),
            ("2B views", Some(2_000_000_000)),
            ("3 Movies", Some(3)),
            ("Recommended for you", None),
            ("", None),
        ] {
            assert_eq!(amount(said), n, "{said}");
        }
    }

    #[test]
    fn times_are_read_the_way_youtube_writes_them() {
        let now = 1_000_000_000;
        for (said, back) in [
            ("18h ago", 18 * 3600),
            ("5 minutes ago", 300),
            ("2mo ago", 2 * 2_592_000),
            ("1 month ago", 2_592_000),
            ("Streamed 2y ago", 2 * 31_536_000),
            ("Premiered 3 weeks ago", 3 * 604_800),
        ] {
            assert_eq!(since(said, now), now - back, "{said}");
        }
        for odd in [
            "",
            "ago",
            " ago",
            "yesterday",
            "99999999999999999999 years ago",
        ] {
            assert_eq!(since(odd, now), 0, "{odd}");
        }
        assert_eq!(since("9999999999999 years ago", now), 0);
    }

    /// Next to what YouTube's own page sent along in December 2026.
    #[test]
    fn codes_are_the_ones_youtube_uses() {
        for (extra, code) in [
            ("&type=video", "EgIQAQ=="),
            ("&type=playlist", "EgIQAw=="),
            ("&duration=long", "EgIYAg=="),
            ("&date=week", "EgIIAw=="),
            ("&features=live", "EgJAAQ=="),
            ("&features=hdr", "EgPIAQE="),
            ("&sort=views", "CAM="),
            ("", ""),
            ("&type=&nonsense", ""),
        ] {
            assert_eq!(filters(extra), code, "{extra}");
        }
        assert_eq!(filters("&type=video&date=month"), "EgQIBBAB");
        assert_eq!(hashtag("blender"), "6gULCgdibGVuZGVyGAE=");
        assert_eq!(
            comments_of("aqz-KE-bpKQ", false),
            "Eg0SC2Fxei1LRS1icEtRGAYyJSIRIgthcXotS0UtYnBLUTAAeAJCEGNvbW1lbnRzLXNlY3Rpb24="
        );
    }
}
