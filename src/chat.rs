//! Live Chat panel for live streams: polls messages when supported by the backend,
//! pauses auto-scroll on hover, and supports collapsing/hiding.

use crate::api::{encode, fix_url, Api, Fetch};
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};
use egui_material_icons::icons::*;
use serde_json::Value;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// How many messages stay in the panel.
const KEPT: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct ChatMessage {
    pub id: String,
    pub author: String,
    pub avatar: String,
    pub text: String,
    pub owner: bool,
    pub moderator: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ChatBatch {
    pub messages: Vec<ChatMessage>,
    pub next: Option<String>,
    pub supported: bool,
}

pub struct LiveChat {
    pub video_id: String,
    pub collapsed: bool,
    pub paused_hover: bool,
    pub supported: bool,
    pub confirmed: bool,
    pub messages: Vec<ChatMessage>,
    failures: u8,
    seen: HashSet<String>,
    next: Option<String>,
    busy: Option<Fetch<ChatBatch>>,
    last_poll: Option<Instant>,
    error: Option<String>,
}

impl LiveChat {
    pub fn new(video_id: &str) -> Self {
        Self {
            video_id: video_id.into(),
            collapsed: false,
            paused_hover: false,
            supported: true,
            confirmed: false,
            messages: Vec::new(),
            failures: 0,
            seen: HashSet::new(),
            next: None,
            busy: None,
            last_poll: None,
            error: None,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.supported && self.confirmed
    }

    pub fn poll(&mut self, ctx: &egui::Context, api: &Api) {
        if let Some(res) = self.busy.as_ref().and_then(|f| f.take()) {
            self.busy = None;
            self.last_poll = Some(Instant::now());
            self.take(res);
        }
        if self.collapsed || !self.supported || self.busy.is_some() {
            return;
        }
        let due = self
            .last_poll
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(5));
        if due {
            let api = api.clone();
            let id = self.video_id.clone();
            let tok = self.next.clone();
            self.busy = Some(Fetch::run(ctx, move || {
                fetch_chat(&api, &id, tok.as_deref())
            }));
        } else if let Some(t) = self.last_poll {
            let left = Duration::from_secs(5).saturating_sub(t.elapsed());
            ctx.request_repaint_after(left);
        }
    }

    fn take(&mut self, answer: Result<ChatBatch, String>) {
        let batch = match answer {
            Ok(batch) => batch,
            Err(e) => {
                self.failures = self.failures.saturating_add(1);
                // One that worked before may come back.
                if !self.confirmed && self.failures >= 2 {
                    self.supported = false;
                }
                self.error = Some(e);
                return;
            }
        };
        self.supported = batch.supported;
        self.error = None;
        if !batch.supported {
            return;
        }
        self.confirmed = true;
        self.failures = 0;
        if batch.next.is_some() {
            self.next = batch.next;
        }
        for m in batch.messages {
            if self.seen.insert(m.id.clone()) {
                self.messages.push(m);
            }
        }
        let too_many = self.messages.len().saturating_sub(KEPT);
        self.messages.drain(..too_many);
    }

    pub fn ui(&mut self, ui: &mut Ui, cx: &mut Cx, height: f32) {
        let pal = cx.pal;
        let width = ui.available_width();
        let panel_h = if self.collapsed {
            48.0
        } else {
            height.clamp(240.0, 540.0)
        };
        let (box_rect, _) = ui.allocate_exact_size(vec2(width, panel_h), Sense::hover());
        ui.painter().rect(
            box_rect,
            round(12.0),
            pal.card,
            Stroke::new(1.0, pal.line),
            egui::StrokeKind::Inside,
        );

        let head = Rect::from_min_size(box_rect.min, vec2(width, 48.0));
        text(
            ui.painter(),
            head.min + vec2(16.0, 14.0),
            if self.paused_hover && !self.collapsed {
                "Live chat · Paused"
            } else {
                "Live chat"
            },
            spec(medium(15.0), pal.text, width - 110.0, 1, 20.0),
        );
        let toggle_label = if self.collapsed { "Show" } else { "Hide" };
        let tw = pill_width(ui, false, toggle_label);
        if pill(
            ui,
            pos2(head.right() - tw - 8.0, head.top() + 6.0),
            None,
            toggle_label,
            Tone::Plain,
            &pal,
        )
        .clicked()
        {
            self.collapsed = !self.collapsed;
        }
        if self.collapsed {
            ui.add_space(16.0);
            return;
        }

        ui.painter().hline(
            box_rect.x_range(),
            head.bottom(),
            Stroke::new(1.0, pal.line),
        );
        let body = Rect::from_min_max(pos2(box_rect.left(), head.bottom()), box_rect.max);
        self.paused_hover = ui
            .ctx()
            .pointer_hover_pos()
            .is_some_and(|p| body.contains(p));

        let mut c = ui.new_child(UiBuilder::new().max_rect(body).id_salt("live-chat-body"));
        c.set_clip_rect(body);
        if !self.supported {
            text(
                c.painter(),
                body.min + vec2(16.0, 20.0),
                "Live chat isn't provided by this Invidious server.",
                spec(regular(13.0), pal.sub, body.width() - 32.0, 3, 19.0),
            );
        } else if self.messages.is_empty() {
            let msg = match &self.error {
                Some(_) => "Waiting for live chat messages…",
                None => "Loading live chat…",
            };
            text(
                c.painter(),
                body.min + vec2(16.0, 20.0),
                msg,
                spec(regular(13.0), pal.sub, body.width() - 32.0, 2, 19.0),
            );
        } else {
            egui::ScrollArea::vertical()
                .id_salt(("live-chat-scroll", &self.video_id))
                .auto_shrink(false)
                .stick_to_bottom(!self.paused_hover)
                .show(&mut c, |ui| {
                    ui.add_space(8.0);
                    for m in &self.messages {
                        let w = body.width() - 56.0;
                        let g = galley(
                            ui.painter(),
                            &m.text,
                            &spec(regular(13.0), pal.text, w.max(80.0), 6, 18.0),
                        );
                        let h = (g.size().y + 22.0).max(38.0);
                        let (r, _) = ui.allocate_exact_size(vec2(body.width(), h), Sense::hover());
                        if !ui.is_rect_visible(r) {
                            continue;
                        }
                        let av = Rect::from_min_size(r.min + vec2(12.0, 6.0), Vec2::splat(24.0));
                        face(ui, cx, av, &m.avatar, &m.author);
                        let name_color = if m.owner {
                            owner_color(&pal)
                        } else if m.moderator {
                            pal.link
                        } else {
                            pal.sub
                        };
                        text(
                            ui.painter(),
                            r.min + vec2(44.0, 4.0),
                            &m.author,
                            spec(medium(12.0), name_color, w.max(80.0), 1, 16.0),
                        );
                        ui.painter().galley(r.min + vec2(44.0, 20.0), g, pal.text);
                    }
                    ui.add_space(8.0);
                });
        }
        if self.paused_hover && !self.messages.is_empty() {
            let badge_w = 136.0;
            let badge_r = Rect::from_min_size(
                pos2(body.center().x - badge_w / 2.0, body.bottom() - 32.0),
                vec2(badge_w, 24.0),
            );
            ui.painter()
                .rect_filled(badge_r, round(12.0), Color32::from_black_alpha(190));
            icon(
                ui.painter(),
                pos2(badge_r.left() + 14.0, badge_r.center().y),
                ICON_PAUSE,
                14.0,
                Color32::WHITE,
            );
            text(
                ui.painter(),
                pos2(badge_r.left() + 26.0, badge_r.top() + 3.0),
                "Chat paused",
                spec(medium(12.0), Color32::WHITE, 100.0, 1, 18.0),
            );
        }
        ui.add_space(16.0);
    }
}

fn is_unsupported_error(e: &str) -> bool {
    let lower = e.to_lowercase();
    [
        "404",
        "400",
        "501",
        "not found",
        "route",
        "unsupported",
        "expected value",
        "empty",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn fetch_chat(api: &Api, video_id: &str, token: Option<&str>) -> Result<ChatBatch, String> {
    let mut path = format!("livechat/{video_id}");
    if let Some(t) = token {
        path += &format!("?continuation={}", encode(t));
    }
    match api.get_json(&path, 12) {
        Ok((v, base)) => Ok(parse_chat(&v, &base)),
        Err(e) if is_unsupported_error(&e) => Ok(ChatBatch {
            messages: Vec::new(),
            next: None,
            supported: false,
        }),
        Err(e) => Err(e),
    }
}

pub fn parse_chat(v: &Value, base: &str) -> ChatBatch {
    let arr = v["comments"]
        .as_array()
        .or_else(|| v["messages"].as_array())
        .or_else(|| v.as_array());
    let mut messages = Vec::new();
    if let Some(list) = arr {
        for (i, item) in list.iter().enumerate() {
            let text = item["content"]
                .as_str()
                .or_else(|| item["message"].as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let author = item["author"].as_str().unwrap_or("Viewer").to_string();
            let id = item["id"]
                .as_str()
                .or_else(|| item["commentId"].as_str())
                .map(String::from)
                .unwrap_or_else(|| format!("{author}:{i}:{text}"));
            let avatar = item["authorThumbnails"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|t| t["url"].as_str())
                .or_else(|| item["authorThumbnail"].as_str())
                .map(|u| fix_url(base, u))
                .unwrap_or_default();
            messages.push(ChatMessage {
                id,
                author,
                avatar,
                text,
                owner: item["authorIsChannelOwner"].as_bool().unwrap_or(false),
                moderator: item["isModerator"].as_bool().unwrap_or(false),
            });
        }
    }
    let next = v["continuation"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from);
    ChatBatch {
        messages,
        next,
        supported: true,
    }
}

/// The name of whose channel it is, in a yellow that can be read.
fn owner_color(pal: &Pal) -> Color32 {
    if pal.dark {
        Color32::from_rgb(0xfb, 0xc0, 0x2d)
    } else {
        Color32::from_rgb(0x84, 0x56, 0x00)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_live_chat_payload() {
        let v = serde_json::json!({
            "continuation": "next_tok",
            "comments": [
                {"id": "m1", "author": "Host", "content": "Welcome!", "authorIsChannelOwner": true},
                {"id": "m2", "author": "Mod", "message": "Hello all", "isModerator": true}
            ]
        });
        let b = parse_chat(&v, "http://127.0.0.1:3000");
        assert!(b.supported);
        assert_eq!(b.next.as_deref(), Some("next_tok"));
        assert_eq!(b.messages.len(), 2);
        assert!(b.messages[0].owner);
        assert!(b.messages[1].moderator);
    }

    #[test]
    fn visibility_starts_false_until_confirmed() {
        let chat = LiveChat::new("jNQXAC9IVRw");
        assert!(chat.supported);
        assert!(!chat.confirmed);
        assert!(!chat.is_visible());
        assert!(is_unsupported_error("HTTP 501 Not Implemented"));
        assert!(is_unsupported_error("Route not found"));
        assert!(is_unsupported_error("EOF while parsing: empty"));
        assert!(is_unsupported_error("expected value at line 1 column 1"));
    }

    fn batch(ids: std::ops::Range<usize>, next: Option<&str>) -> Result<ChatBatch, String> {
        let messages = ids.map(|i| ChatMessage {
            id: i.to_string(),
            author: "A".into(),
            avatar: String::new(),
            text: "Hi".into(),
            owner: false,
            moderator: false,
        });
        Ok(ChatBatch {
            messages: messages.collect(),
            next: next.map(str::to_string),
            supported: true,
        })
    }

    #[test]
    fn a_message_that_comes_twice_shows_once() {
        let mut chat = LiveChat::new("a");
        chat.take(batch(0..5, Some("2")));
        chat.take(batch(3..8, None));
        let ids: Vec<&str> = chat.messages.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["0", "1", "2", "3", "4", "5", "6", "7"]);
        // An answer without a place to go on from leaves the last one.
        assert_eq!(chat.next.as_deref(), Some("2"));
    }

    #[test]
    fn a_long_chat_keeps_its_newest_messages() {
        let mut chat = LiveChat::new("a");
        chat.take(batch(0..290, None));
        assert_eq!(chat.messages.len(), 290);
        chat.take(batch(290..320, None));
        assert_eq!(chat.messages.len(), KEPT);
        assert_eq!(chat.messages[0].id, "20");
        assert_eq!(chat.messages[KEPT - 1].id, "319");
        // One that was dropped is still known.
        chat.take(batch(0..1, None));
        assert_eq!(chat.messages[0].id, "20");
    }

    #[test]
    fn a_chat_that_never_worked_is_given_up_after_two_failures() {
        let mut chat = LiveChat::new("a");
        chat.take(Err("timed out".into()));
        assert!(chat.supported);
        chat.take(Err("timed out".into()));
        assert!(!chat.supported);
    }

    #[test]
    fn a_chat_that_worked_survives_failures() {
        let mut chat = LiveChat::new("a");
        chat.take(batch(0..1, None));
        for _ in 0..300 {
            chat.take(Err("timed out".into()));
        }
        assert!(chat.is_visible());
        assert!(chat.error.is_some());
        chat.take(batch(1..2, None));
        assert!(chat.error.is_none());
        assert_eq!(chat.messages.len(), 2);
    }

    #[test]
    fn a_server_without_a_chat_hides_the_panel() {
        let mut chat = LiveChat::new("a");
        chat.take(Ok(ChatBatch::default()));
        assert!(!chat.is_visible() && !chat.supported);
    }

    #[test]
    fn messages_without_text_are_left_out_and_others_get_a_name() {
        let v = serde_json::json!([{"author": "A", "content": "  "}, {"content": " Hi "}, 7]);
        let b = parse_chat(&v, "http://127.0.0.1:3000");
        assert_eq!(b.messages.len(), 1);
        assert_eq!(b.messages[0].author, "Viewer");
        assert_eq!(b.messages[0].text, "Hi");
        assert!(!b.messages[0].id.is_empty());
        assert_eq!(b.next, None);
    }

    #[test]
    fn the_name_of_the_owner_can_be_read_in_every_theme() {
        for t in crate::theme::THEMES {
            let pal = Pal::for_theme(t.id, 0);
            for back in [pal.bg, pal.card, pal.fill] {
                let seen = crate::theme::contrast(owner_color(&pal), back);
                assert!(seen >= 4.5, "{}: {seen}", t.id);
            }
        }
    }
}
