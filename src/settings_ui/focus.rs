//! Settings › Distraction Free: one switch for each thing that can be hidden, then limits.

use super::{amount_row, button_row, Amount};
use crate::app::{App, Dialog};
use crate::limits;
use crate::pages::TOPICS;
use crate::rows::*;
use crate::store::Settings;
use crate::theme::Pal;
use crate::widgets::*;
use eframe::egui::{Key, Ui};
use egui_material_icons::icons::*;

/// A limit of some minutes; none is "Off".
fn limit<'a>(
    id: &'a str,
    label: &'a str,
    about: &'a str,
    steps: &'a [u32],
    now: u32,
) -> Amount<'a> {
    let shown = match now {
        0 => "Off".to_string(),
        m => crate::stats::span(m as f64 * 60.0),
    };
    Amount {
        id,
        label,
        about,
        steps,
        shown,
    }
}

/// What stands below a daily limit; `counts` is the one of today.
fn limit_about(counts: u32, waits: bool, strict: bool) -> String {
    if waits {
        let today = crate::stats::span(counts as f64 * 60.0);
        format!("From tomorrow. Today it stays at {today}.")
    } else if counts == 0 || !strict {
        "The video pauses then and you're asked".into()
    } else {
        "A stricter limit counts at once, a looser one from tomorrow".into()
    }
}

fn counted(rows: &[crate::stats::Row]) -> String {
    match rows.chunk_by(|a, b| a.day == b.day).count() {
        0 => "Nothing counted yet".into(),
        days => format!("{} counted", crate::util::count(days, "day")),
    }
}

/// An entry of the side menu that can be hidden: its id, what the switch says, and whether it is.
type Entry = (&'static str, String, bool);

/// The pages, then the topics.
fn guide_entries(s: &Settings) -> Vec<Entry> {
    let topics = TOPICS.iter().map(|t| (t.name, t.name));
    crate::app::GUIDE
        .into_iter()
        // Shorts are hidden everywhere at once, further up.
        .filter(|(id, _)| *id != "shorts" || !s.no_shorts)
        .chain(topics)
        .map(|(id, name)| {
            let hidden = s.guide_hide.iter().any(|h| h == id);
            (id, format!("Hide {name}"), hidden)
        })
        .collect()
}

/// What doesn't show. What was hidden before and isn't among the entries now stays hidden.
fn hidden(entries: &[Entry], before: &[String]) -> Vec<String> {
    let gone = |id: &&String| entries.iter().all(|e| e.0 != id.as_str());
    let kept = before.iter().filter(gone).cloned();
    entries
        .iter()
        .filter(|(_, _, hidden)| *hidden)
        .map(|(id, _, _)| id.to_string())
        .chain(kept)
        .collect()
}

/// What the menu on the left has.
fn guide_part(ui: &mut Ui, s: &mut Settings, pal: &Pal) {
    let mut on = guide_entries(s);
    let cut = on.len() - TOPICS.len();
    panel_card(ui, pal, "Side menu", "tab-guide", |ui| {
        let (pages, topics) = on.split_at_mut(cut);
        let mut items: Vec<(&str, &str, &mut bool)> = vec![("Hide Home", "", &mut s.hide_home)];
        items.extend(pages.iter_mut().map(|(_, l, v)| (l.as_str(), "", v)));
        items.push(("Hide my channels", "", &mut s.hide_channels));
        items.push(("Hide Explore", "", &mut s.hide_explore));
        toggle_grid(ui, pal, &mut items);
        if !s.hide_explore {
            sub_heading(ui, "Explore", pal);
            let mut items: Vec<(&str, &str, &mut bool)> = topics
                .iter_mut()
                .map(|(_, l, v)| (l.as_str(), "", v))
                .collect();
            toggle_grid(ui, pal, &mut items);
        }
    });
    let hide = hidden(&on, &s.guide_hide);
    if hide != s.guide_hide {
        s.guide_hide = hide;
    }
}

impl App {
    pub(super) fn tab_focus(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Videos", "tab-df-videos", |ui| {
            let mut faces = !s.card_faces;
            let mut all = [
                ("Hide Shorts", "", &mut s.no_shorts),
                ("Hide livestreams", "", &mut s.hide_live),
                ("Hide upcoming videos", "", &mut s.hide_upcoming),
                ("Hide view counts", "", &mut s.hide_views),
                ("Hide dates", "", &mut s.hide_dates),
                ("Hide lengths", "", &mut s.hide_lengths),
                ("Hide progress bars", "", &mut s.hide_progress),
                ("Hide channel pictures", "", &mut faces),
            ];
            toggle_grid(ui, &pal, &mut all);
            s.card_faces = !faces;
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Video page", "tab-df-watch", |ui| {
            let mut all = [
                ("Hide related videos", "", &mut s.hide_related),
                ("Hide comments", "", &mut s.hide_comments),
                ("Hide comment pictures", "", &mut s.hide_comment_faces),
                ("Hide live chat", "", &mut s.hide_chat),
                ("Hide description", "", &mut s.hide_description),
                ("Hide chapters", "", &mut s.hide_chapters),
                ("Hide notes", "", &mut s.hide_notes),
                ("Hide like count", "", &mut s.hide_likes),
                ("Hide like button", "", &mut s.hide_like),
                ("Hide share button", "", &mut s.hide_share),
                ("Hide download button", "", &mut s.hide_download),
                ("Hide save button", "", &mut s.hide_save),
            ];
            toggle_grid(ui, &pal, &mut all);
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Channels", "tab-df-channels", |ui| {
            let mut all = [
                ("Hide subscriber counts", "", &mut s.hide_subs),
                ("Hide Playlists tab", "", &mut s.hide_channel_lists),
            ];
            toggle_grid(ui, &pal, &mut all);
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Top bar", "tab-df-top", |ui| {
            let mut all = [
                ("Hide logo", "", &mut s.hide_logo),
                ("Hide notifications", "", &mut s.hide_bell),
            ];
            toggle_grid(ui, &pal, &mut all);
        });
        ui.add_space(16.0);
        guide_part(ui, s, &pal);

        ui.add_space(16.0);
        self.limits_cards(ui, s);

        ui.add_space(16.0);
        self.filters_card(ui);
    }

    /// Words and channels that are hidden everywhere.
    fn filters_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        panel_card(ui, &pal, "Filters", "tab-filters", |ui| {
            let mut words = std::mem::take(&mut self.prefs.keyword);
            let r = field_row(
                ui,
                "Blocked words",
                "Videos with these in the title are hidden. Enter adds one.",
                "Add a word",
                &mut words,
                &pal,
            );
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if enter && !words.trim().is_empty() {
                let kw = words.trim().to_string();
                if self.store.add_blocked_keyword(&kw) {
                    self.toast(&format!("Hiding titles with \"{kw}\""));
                }
                words.clear();
                // Ready for the next word.
                r.request_focus();
            }
            self.prefs.keyword = words;
            let kws = self.store.data.blocked_keywords.clone();
            if !kws.is_empty() {
                ui.add_space(6.0);
                if let Some(i) = tags(ui, &kws, "Allow again", &pal) {
                    self.store.remove_blocked_keyword(&kws[i]);
                }
            }
            let blocked_chs = self.store.data.blocked_channels.clone();
            if !blocked_chs.is_empty() {
                ui.add_space(8.0);
                sub_heading(ui, "Hidden channels", &pal);
                for ch in &blocked_chs {
                    if button_row(ui, &ch.name, "", (None, "Unhide", Tone::Soft), &pal) {
                        self.store.unblock_channel(&ch.id);
                    }
                }
            }
        });
    }

    /// A daily limit. A looser one says that it counts from tomorrow.
    fn limit_row(
        &mut self,
        ui: &mut Ui,
        s: &mut Settings,
        shorts: bool,
        (id, label, steps): (&str, &str, &[u32]),
    ) {
        let counts = if shorts { s.limit_shorts } else { s.limit_day };
        let about = limit_about(counts, limits::waits(s, shorts), s.limit_strict);
        let before = limits::chosen(s, shorts);
        let mut new = before;
        let row = limit(id, label, &about, steps, before);
        amount_row(ui, &row, &mut new, &self.pal);
        if new == before {
            return;
        }
        let now = ui.input(|i| i.time);
        let held = &mut self.prefs.limits_were[usize::from(shorts)];
        let was = held.filter(|(_, until)| now < *until);
        let was = was.map_or(counts, |(was, _)| was);
        *held = Some((was, now + 60.0));
        limits::choose(s, shorts, new, was, crate::stats::today());
    }

    /// Settings › Focus: limits, breaks, and whether to count at all.
    fn limits_cards(&mut self, ui: &mut Ui, s: &mut Settings) {
        let pal = self.pal;
        panel_card(ui, &pal, "Time limits & breaks", "tab-limits", |ui| {
            const DAY: [u32; 11] = [0, 15, 30, 45, 60, 90, 120, 180, 240, 300, 360];
            const SHORTS: [u32; 9] = [0, 5, 10, 15, 20, 30, 45, 60, 90];
            const BREAK: [u32; 9] = [5, 10, 15, 20, 30, 45, 60, 90, 120];
            self.limit_row(ui, s, false, ("limit-day", "Watching per day", &DAY));
            if !s.no_shorts {
                self.limit_row(ui, s, true, ("limit-shorts", "Shorts per day", &SHORTS));
            }
            if s.limit_day > 0 || s.limit_shorts > 0 {
                toggle_row(
                    ui,
                    "Strict limits",
                    "A looser limit counts from tomorrow, and there are 15 more minutes only once a day",
                    &mut s.limit_strict,
                    &pal,
                );
            }
            toggle_row(
                ui,
                "Break reminder",
                "After watching for a while without a rest",
                &mut s.break_on,
                &pal,
            );
            if s.break_on {
                amount_row(
                    ui,
                    &limit("break-every", "Remind me every", "", &BREAK, s.break_every),
                    &mut s.break_every,
                    &pal,
                );
                toggle_row(
                    ui,
                    "Pause the video for a break",
                    "",
                    &mut s.break_pause,
                    &pal,
                );
            }
        });
        ui.add_space(16.0);
        panel_card(ui, &pal, "Stats", "tab-stats", |ui| {
            toggle_row(
                ui,
                "Count what I watch",
                "Time, channels, Shorts and scrolling. Kept only on this computer.",
                &mut s.stats,
                &pal,
            );
            let b = action_row(
                ui,
                "Your stats",
                &counted(&self.store.data.stats),
                &[
                    (Some(ICON_BAR_CHART), "Open", Tone::Soft),
                    (Some(ICON_DELETE.outlined()), "Delete", Tone::Danger),
                ],
                &pal,
            );
            if b[0].clicked() {
                self.acts.push(Act::Go(Route::Stats));
            }
            if b[1].clicked() {
                self.ask.dialog = Some(Dialog::ClearStats);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_side_menu_keeps_what_was_hidden() {
        let mut s = Settings {
            guide_hide: vec!["history".into(), "Music".into()],
            no_shorts: false,
            ..Default::default()
        };
        let all = guide_entries(&s);
        assert_eq!(hidden(&all, &s.guide_hide), ["history", "Music"]);
        assert_eq!(all.len(), crate::app::GUIDE.len() + TOPICS.len());
        assert_eq!(
            all[all.len() - TOPICS.len()].0,
            TOPICS[0].name,
            "topics come last"
        );
        s.no_shorts = true;
        s.guide_hide.push("shorts".into());
        let fewer = guide_entries(&s);
        assert!(fewer.iter().all(|e| e.0 != "shorts"));
        let still = hidden(&fewer, &s.guide_hide);
        assert_eq!(
            still,
            ["history", "Music", "shorts"],
            "also while Shorts are blocked"
        );
    }

    #[test]
    fn no_limit_is_off_and_not_zero_minutes() {
        let shown = |now| limit("", "", "", &[0, 90], now).shown;
        assert_eq!(shown(0), "Off");
        assert_eq!(shown(45), "45 min");
        assert_eq!(shown(90), "1 h 30 min");
    }

    #[test]
    fn stats_are_counted_in_days() {
        let row = |day| crate::stats::Row {
            day,
            ..Default::default()
        };
        assert_eq!(counted(&[]), "Nothing counted yet");
        assert_eq!(counted(&[row(5), row(5)]), "1 day counted");
        assert_eq!(counted(&[row(5), row(5), row(9)]), "2 days counted");
    }
}
