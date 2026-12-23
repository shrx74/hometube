//! SponsorBlock: parts of a video marked by viewers as sponsors, intros, highlights,
//! muted segments, full-video labels, and community chapters.
//! Only the first four hex characters of the video's SHA-256 hash are sent, so the service
//! cannot tell which video is being watched. Data is CC BY-NC-SA 4.0 from https://sponsor.ajay.app.

use crate::api::Api;
use eframe::egui::Color32;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const SERVER: &str = "https://sponsor.ajay.app";

pub const OFF: u8 = 0;
pub const SHOW: u8 = 1;
pub const SKIP: u8 = 2;

pub const POI_COLOR: Color32 = Color32::from_rgb(0xff, 0x16, 0x84);

pub struct Kind {
    pub key: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub said: &'static str,
    pub color: Color32,
    pub usual: u8,
}

const fn kind(
    key: &'static str,
    label: &'static str,
    about: &'static str,
    said: &'static str,
    c: [u8; 3],
    usual: u8,
) -> Kind {
    Kind {
        key,
        label,
        about,
        said,
        color: Color32::from_rgb(c[0], c[1], c[2]),
        usual,
    }
}

pub const KINDS: [Kind; 9] = [
    kind(
        "sponsor",
        "Sponsors",
        "Paid promotion and direct ads.",
        "Sponsor",
        [0x00, 0xd4, 0x00],
        SKIP,
    ),
    kind(
        "selfpromo",
        "Self-promotion",
        "Merch, donations and shout-outs.",
        "Self-promotion",
        [0xff, 0xff, 0x00],
        SKIP,
    ),
    kind(
        "interaction",
        "Reminders",
        "\"Like, subscribe and hit the bell.\"",
        "Reminder",
        [0xcc, 0x00, 0xff],
        SKIP,
    ),
    kind(
        "intro",
        "Intros",
        "Opening animations and pauses.",
        "Intro",
        [0x00, 0xff, 0xff],
        SHOW,
    ),
    kind(
        "outro",
        "End cards and credits",
        "After the content is over.",
        "Credits",
        [0x02, 0x02, 0xed],
        SHOW,
    ),
    kind(
        "preview",
        "Previews and recaps",
        "Clips of what is coming or came before.",
        "Preview",
        [0x00, 0x8f, 0xd6],
        SHOW,
    ),
    kind(
        "hook",
        "Hooks and greetings",
        "Teasers and hellos before the start.",
        "Greeting",
        [0x39, 0x56, 0x99],
        SHOW,
    ),
    kind(
        "music_offtopic",
        "Talking in music videos",
        "The parts that aren't the song.",
        "Non-music part",
        [0xff, 0x99, 0x00],
        SKIP,
    ),
    kind(
        "filler",
        "Tangents and jokes",
        "Off-topic parts. Skipping these is drastic.",
        "Tangent",
        [0x73, 0x00, 0xff],
        OFF,
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Skip,
    Mute,
    Poi,
    Full,
    Chapter,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub action: Action,
    /// Index in `KINDS` when applicable (`Skip`, `Mute`, `Full`).
    pub kind: Option<usize>,
    pub from: f64,
    pub to: f64,
    pub description: String,
}

impl Segment {
    pub fn color(&self) -> Color32 {
        match self.action {
            Action::Poi => POI_COLOR,
            _ => self
                .kind
                .and_then(|i| KINDS.get(i))
                .map(|k| k.color)
                .unwrap_or(Color32::from_gray(0x88)),
        }
    }

    pub fn label(&self) -> &str {
        if !self.description.is_empty() {
            return &self.description;
        }
        match self.action {
            Action::Poi => "Highlight",
            Action::Chapter => "Chapter",
            _ => self
                .kind
                .and_then(|i| KINDS.get(i))
                .map(|k| k.said)
                .unwrap_or("Segment"),
        }
    }
}

/// Extracts sorted community chapters from SponsorBlock `chapter` segments.
pub fn community_chapters(segments: &[Segment]) -> Vec<(f64, String)> {
    let mut out: Vec<(f64, String)> = segments
        .iter()
        .filter(|s| s.action == Action::Chapter && !s.description.trim().is_empty())
        .map(|s| (s.from.max(0.0), s.description.trim().to_string()))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.dedup_by(|a, b| (a.0 - b.0).abs() < 0.5);
    out
}

/// Returns the timestamp of the first highlight (`poi`) marker, if present.
pub fn highlight_time(segments: &[Segment]) -> Option<f64> {
    segments
        .iter()
        .find(|s| s.action == Action::Poi)
        .map(|s| s.from)
}

/// Returns labels for any `full`-video SponsorBlock markings (e.g. full-video sponsor/selfpromo).
pub fn full_labels(segments: &[Segment]) -> Vec<(String, Color32)> {
    let mut out = Vec::new();
    for s in segments.iter().filter(|s| s.action == Action::Full) {
        let label = s.label().to_string();
        if !out.iter().any(|(l, _)| l == &label) {
            out.push((label, s.color()));
        }
    }
    out
}

pub fn read(v: &Value, id: &str) -> Vec<Segment> {
    let empty = Vec::new();
    let mut out: Vec<Segment> = v
        .as_array()
        .unwrap_or(&empty)
        .iter()
        // The answer covers every video whose hash starts alike; keep only ours.
        .filter(|x| x["videoID"] == id)
        .flat_map(|x| x["segments"].as_array().unwrap_or(&empty))
        .filter_map(|s| {
            let action = match s["actionType"].as_str()? {
                "skip" => Action::Skip,
                "mute" => Action::Mute,
                "poi" => Action::Poi,
                "full" => Action::Full,
                "chapter" => Action::Chapter,
                _ => return None,
            };
            let cat = s["category"].as_str().unwrap_or("");
            let kind = KINDS.iter().position(|k| k.key == cat);
            let description = s["description"].as_str().unwrap_or("").trim().to_string();
            let from = s["segment"][0].as_f64().unwrap_or(0.0);
            let to = s["segment"][1].as_f64().unwrap_or(from);

            match action {
                Action::Skip | Action::Mute => {
                    let k = kind?;
                    (to - from >= 0.5).then_some(Segment {
                        action,
                        kind: Some(k),
                        from,
                        to,
                        description,
                    })
                }
                Action::Poi => (cat == "poi_highlight" || kind.is_some()).then_some(Segment {
                    action,
                    kind,
                    from: from.max(0.0),
                    to: from.max(0.0),
                    description,
                }),
                Action::Full => {
                    let k = kind?;
                    Some(Segment {
                        action,
                        kind: Some(k),
                        from: 0.0,
                        to: 0.0,
                        description,
                    })
                }
                Action::Chapter => (!description.is_empty()).then_some(Segment {
                    action,
                    kind: None,
                    from: from.max(0.0),
                    to: to.max(from.max(0.0)),
                    description,
                }),
            }
        })
        .collect();
    out.sort_by(|a, b| a.from.total_cmp(&b.from));
    out
}

/// The address of the server the person chose, or else the usual one.
pub fn address(server: &str) -> &str {
    match server.trim().trim_end_matches('/') {
        "" => SERVER,
        own => own,
    }
}

/// All that is ever sent about a video: many others have the same four characters.
pub fn hash_start(id: &str) -> String {
    let hash = Sha256::digest(id.as_bytes());
    format!("{:02x}{:02x}", hash[0], hash[1])
}

impl Api {
    pub fn segments(&self, server: &str, id: &str) -> Result<Vec<Segment>, String> {
        let mut cats: Vec<String> = KINDS.iter().map(|k| format!("%22{}%22", k.key)).collect();
        cats.push("%22poi_highlight%22".into());
        cats.push("%22chapter%22".into());
        let actions = "%5B%22skip%22,%22mute%22,%22poi%22,%22full%22,%22chapter%22%5D";
        let url = format!(
            "{}/api/skipSegments/{}?actionTypes={actions}&categories=%5B{}%5D",
            address(server),
            hash_start(id),
            cats.join(",")
        );
        let text = self.outside(&url)?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(read(&v, id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_this_video_and_all_action_types() {
        let v = serde_json::json!([
            {"videoID": "other", "segments": [
                {"category": "sponsor", "actionType": "skip", "segment": [1, 9]}]},
            {"videoID": "mine", "segments": [
                {"category": "outro", "actionType": "skip", "segment": [50.5, 60]},
                {"category": "sponsor", "actionType": "skip", "segment": [5, 12.25]},
                {"category": "sponsor", "actionType": "mute", "segment": [20, 30]},
                {"category": "poi_highlight", "actionType": "poi", "segment": [42.0, 42.0]},
                {"category": "selfpromo", "actionType": "full", "segment": [0, 0]},
                {"category": "chapter", "actionType": "chapter", "segment": [0, 20], "description": "Opening"},
                {"category": "chapter", "actionType": "chapter", "segment": [20, 60], "description": "Main Part"},
                {"category": "unheard_of", "actionType": "skip", "segment": [30, 40]}
            ]}
        ]);
        let s = read(&v, "mine");
        assert_eq!(s.len(), 7);
        assert_eq!(s.iter().filter(|x| x.action == Action::Skip).count(), 2);
        assert_eq!(s.iter().filter(|x| x.action == Action::Mute).count(), 1);
        assert_eq!(highlight_time(&s), Some(42.0));
        assert_eq!(full_labels(&s).len(), 1);
        assert_eq!(full_labels(&s)[0].0, "Self-promotion");
        let chs = community_chapters(&s);
        assert_eq!(
            chs,
            vec![(0.0, "Opening".into()), (20.0, "Main Part".into())]
        );
    }

    fn segment(action: Action, from: f64, description: &str) -> Segment {
        Segment {
            action,
            kind: None,
            from,
            to: from,
            description: description.into(),
        }
    }

    #[test]
    fn only_four_characters_of_the_hash_are_sent() {
        assert_eq!(hash_start("dQw4w9WgXcQ"), "5f6b");
        assert_eq!(hash_start("").len(), 4);
    }

    #[test]
    fn an_empty_address_means_the_usual_server() {
        assert_eq!(address("  "), SERVER);
        assert_eq!(address("/"), SERVER);
        assert_eq!(address(" http://10.0.0.2:81/ "), "http://10.0.0.2:81");
    }

    #[test]
    fn parts_too_short_or_backwards_are_not_skipped() {
        let part = |a: f64, b: f64| serde_json::json!({"category": "sponsor", "actionType": "skip", "segment": [a, b]});
        let v = serde_json::json!([{"videoID": "a", "segments": [
            part(1.0, 1.4), part(9.0, 2.0), part(3.0, 3.5),
            {"category": "sponsor", "actionType": "skip"},
        ]}]);
        let s = read(&v, "a");
        assert_eq!(s.len(), 1);
        assert_eq!((s[0].from, s[0].to), (3.0, 3.5));
    }

    #[test]
    fn a_chapter_never_ends_before_it_starts() {
        let v = serde_json::json!([{"videoID": "a", "segments": [
            {"category": "chapter", "actionType": "chapter", "segment": [-5, -9], "description": "Early"},
            {"category": "chapter", "actionType": "chapter", "segment": [30, 10], "description": "Late"},
            {"category": "chapter", "actionType": "chapter", "segment": [40, 50], "description": "  "},
        ]}]);
        let s = read(&v, "a");
        let times: Vec<_> = s.iter().map(|s| (s.from, s.to)).collect();
        assert_eq!(times, [(0.0, 0.0), (30.0, 30.0)]);
    }

    #[test]
    fn chapters_come_in_order_and_two_at_one_place_become_one() {
        let s = [
            segment(Action::Chapter, 60.0, "End"),
            segment(Action::Chapter, 10.3, "Same"),
            segment(Action::Chapter, 10.0, " Middle "),
            segment(Action::Skip, 5.0, "No chapter"),
        ];
        assert_eq!(
            community_chapters(&s),
            [(10.0, "Middle".to_string()), (60.0, "End".to_string())]
        );
    }

    #[test]
    fn a_label_for_the_whole_video_shows_once() {
        let mut s = segment(Action::Full, 0.0, "");
        s.kind = Some(0);
        let all = [s.clone(), s, segment(Action::Full, 0.0, "")];
        let labels: Vec<String> = full_labels(&all).into_iter().map(|l| l.0).collect();
        assert_eq!(labels, ["Sponsor", "Segment"]);
    }
}
