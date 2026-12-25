//! The search in the settings.

use super::TABS;
use crate::app::{note, App};
use crate::motion;
use crate::rows::*;
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Key, Rect, Sense, Ui, UiBuilder};
use egui_material_icons::icons::*;

/// The search in the settings.
#[derive(Default)]
pub struct Find {
    pub text: String,
    /// Every row there is, learned when something is typed.
    pub rows: Vec<Found>,
}

/// Other words people use for the same thing.
const ALSO: [(&str, &str); 28] = [
    ("Mode", "dark light night theme colour color"),
    ("Interface size", "zoom scale bigger smaller text dpi"),
    ("Accent color", "colour theme"),
    ("Less motion", "animations reduce effects fades"),
    ("Language", "captions cc subtitles"),
    ("Always on", "captions cc subtitles"),
    ("Lines", "captions two lines subtitles"),
    ("Text size", "captions font bigger"),
    ("Default quality", "resolution 4k hd 1080p"),
    ("Even volume", "normalize loudness sound"),
    ("Mini-player", "corner pip picture"),
    ("Password", "lock pin protect encrypt security"),
    ("Auto-lock", "idle timeout password"),
    (
        "Show what I watch",
        "discord rpc rich presence vesktop vencord status",
    ),
    ("Daily limit", "timer screen time wellbeing watching"),
    ("Daily limit for Shorts", "timer screen time wellbeing"),
    ("Strict limits", "tomorrow extra time screen time wellbeing"),
    ("Break reminder", "rest pause wellbeing timer"),
    ("Count what I watch", "statistics tracking usage"),
    ("Proxy", "tor vpn socks advanced"),
    ("Video server", "invidious advanced"),
    ("Get videos from", "youtube invidious server source direct"),
    ("Small jump", "seek skip seconds arrow"),
    ("Big jump", "seek skip seconds"),
    ("Volume steps", "sound louder"),
    ("Browser extension", "addon add-on plugin redirect firefox"),
    ("Hide Shorts", "block"),
    ("Hide Explore", "sidebar side menu topics"),
];

/// How well a row fits what is typed; nothing if it doesn't.
fn fits(row: &Found, tab: &str, words: &[String]) -> Option<u8> {
    let label = row.label.to_lowercase();
    let also = ALSO
        .iter()
        .find(|(l, _)| *l == row.label)
        .map_or("", |(_, w)| *w);
    let rest = format!("{} {} {tab} {also}", row.about, row.card).to_lowercase();
    let mut worst = 0;
    for w in words {
        let here = if label.starts_with(w.as_str()) {
            0
        } else if label.split_whitespace().any(|l| l.starts_with(w.as_str())) {
            1
        } else if label.contains(w.as_str()) {
            2
        } else if rest.split_whitespace().any(|l| l.starts_with(w.as_str())) {
            3
        } else {
            return None;
        };
        worst = worst.max(here);
    }
    Some(worst)
}

fn label_of(tab: usize) -> &'static str {
    TABS.iter().find(|t| t.id == tab).map_or("", |t| t.label)
}

/// The rows that have all the words typed, those that fit best first.
fn found(rows: &[Found], typed: &str) -> Vec<Found> {
    let typed = typed.to_lowercase();
    let words: Vec<String> = typed.split_whitespace().map(str::to_string).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(u8, &Found)> = rows
        .iter()
        .filter_map(|f| fits(f, label_of(f.tab), &words).map(|n| (n, f)))
        .collect();
    hits.sort_by_key(|(n, _)| *n);
    let mut out: Vec<Found> = Vec::new();
    for (_, f) in hits {
        if !out.iter().any(|x| x.tab == f.tab && x.label == f.label) {
            out.push(f.clone());
        }
    }
    out.truncate(30);
    out
}

/// Where a row is, for the line under it.
fn place(f: &Found) -> String {
    match label_of(f.tab) {
        t if f.card.is_empty() || t == f.card => t.to_string(),
        t => format!("{t} › {}", f.card),
    }
}

impl App {
    /// Draws every page once, unseen and untouchable, to learn what is on it.
    fn learn_settings(&mut self, ui: &mut Ui) {
        let mut s = self.store.data.settings.clone();
        // Rows that only show once something is on can be found too.
        (s.sponsor_block, s.dearrow, s.break_on, s.discord) = (true, true, true, true);
        let mut all = Vec::new();
        for tab in &TABS {
            let room = Rect::from_min_size(ui.max_rect().min, vec2(700.0, 4000.0));
            let mut c = ui.new_child(
                UiBuilder::new()
                    .max_rect(room)
                    .id_salt(("learn", tab.id))
                    .invisible(),
            );
            let mut trial = s.clone();
            all.extend(learn(tab.id, || {
                self.settings_page(&mut c, tab.id, &mut trial, &mut None)
            }));
        }
        self.prefs.find.rows = all;
    }

    pub(super) fn settings_search(&mut self, ui: &mut Ui, r: Rect) {
        let pal = self.pal;
        let mut typed = std::mem::take(&mut self.prefs.find.text);
        let was_empty = typed.trim().is_empty();
        let mut field = r;
        let resp = field_at(
            ui,
            field,
            "find-setting",
            "Search settings",
            &mut typed,
            &pal,
        );
        field.min.x = field.max.x - 34.0;
        if typed.is_empty() {
            icon(ui.painter(), field.center(), ICON_SEARCH, 18.0, pal.sub);
        } else {
            let b = hit(ui, field, "find-clear").button("Clear");
            let t = motion::hover(ui, b.id, b.hovered());
            icon(
                ui.painter(),
                field.center(),
                ICON_CLOSE,
                18.0,
                mix(pal.sub, pal.text, t),
            );
            if b.clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape))) {
                typed.clear();
            }
        }
        if was_empty && !typed.trim().is_empty() {
            self.learn_settings(ui);
        }
        self.prefs.find.text = typed;
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Some(f) = self.settings_found().into_iter().next() {
                self.open_setting(ui, &f);
            }
        }
    }

    fn settings_found(&self) -> Vec<Found> {
        found(&self.prefs.find.rows, &self.prefs.find.text)
    }

    fn open_setting(&mut self, ui: &Ui, f: &Found) {
        self.open_settings_tab(f.tab);
        show_row(&f.label);
        ui.ctx().request_repaint();
    }

    pub(super) fn settings_results(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let found = self.settings_found();
        let mut open = None;
        let title = if found.is_empty() {
            "Nothing found"
        } else {
            "Results"
        };
        page_title(ui, title, &pal);
        section(ui, &pal, "", "find-results", |ui| {
            if found.is_empty() {
                note(
                    ui,
                    "Try another word, such as \"subtitles\", \"password\" or \"theme\".",
                    &pal,
                );
            }
            for (i, f) in found.iter().enumerate() {
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
                let resp = hit(ui, r, ("found", f.tab, &f.label)).button(&f.label);
                let t = motion::hover(ui, resp.id, resp.hovered());
                ui.painter().rect_filled(
                    r.expand2(vec2(12.0, 0.0)),
                    round(10.0),
                    pal.fill_hover.gamma_multiply(0.6 * t),
                );
                if let Some(tab) = TABS.iter().find(|x| x.id == f.tab) {
                    icon(
                        ui.painter(),
                        pos2(r.left() + 12.0, r.center().y),
                        tab.icon.outlined(),
                        20.0,
                        pal.sub,
                    );
                }
                let w = r.width() - 80.0;
                text(
                    ui.painter(),
                    pos2(r.left() + 38.0, r.top() + 8.0),
                    &f.label,
                    spec(medium(14.5), pal.text, w, 1, 20.0),
                );
                text(
                    ui.painter(),
                    pos2(r.left() + 38.0, r.top() + 29.0),
                    &place(f),
                    spec(regular(12.5), pal.sub, w, 1, 17.0),
                );
                icon(
                    ui.painter(),
                    pos2(r.right() - 14.0 + 3.0 * t, r.center().y),
                    ICON_CHEVRON_RIGHT,
                    20.0,
                    pal.sub.gamma_multiply(if i == 0 { 1.0 } else { t }),
                );
                if resp.clicked() {
                    open = Some(f.clone());
                }
            }
        });
        if let Some(f) = open {
            self.open_setting(ui, &f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_found_by_other_words_too() {
        let row = |label: &str, about: &str| Found {
            tab: 6,
            card: "Password".into(),
            label: label.into(),
            about: about.into(),
        };
        let words = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        let lock = row("Password", "Asked before HomeTube opens");
        assert_eq!(fits(&lock, "Privacy", &words("ask")), Some(3));
        assert_eq!(fits(&lock, "Privacy", &words("pass")), Some(0));
        assert_eq!(fits(&lock, "Privacy", &words("encrypt")), Some(3));
        assert_eq!(fits(&lock, "Privacy", &words("password privacy")), Some(3));
        assert_eq!(fits(&lock, "Privacy", &words("password volume")), None);
    }

    fn row(tab: usize, card: &str, label: &str) -> Found {
        Found {
            tab,
            card: card.into(),
            label: label.into(),
            about: String::new(),
        }
    }

    #[test]
    fn the_best_fitting_settings_come_first() {
        let rows = [
            row(1, "Theme", "Mode"),
            row(0, "General", "Block Shorts"),
            row(5, "Time limits & breaks", "Shorts per day"),
            row(5, "Time limits & breaks", "Shorts per day"),
            row(2, "Subtitles", "Language"),
        ];
        let names = |typed: &str| -> Vec<String> {
            found(&rows, typed).into_iter().map(|f| f.label).collect()
        };
        assert_eq!(names("SHORTS"), ["Shorts per day", "Block Shorts"]);
        assert_eq!(names("  shorts   day "), ["Shorts per day"]);
        assert_eq!(names("dark"), ["Mode"], "by another word for it");
        assert!(names("   ").is_empty());
        let many: Vec<Found> = (0..99)
            .map(|i| row(0, "General", &format!("Row {i}")))
            .collect();
        assert_eq!(found(&many, "row").len(), 30);
    }

    #[test]
    fn results_say_where_they_are() {
        assert_eq!(
            place(&row(2, "Subtitles", "Language")),
            "Player › Subtitles"
        );
        assert_eq!(place(&row(0, "", "Tabs")), "General", "a part with no name");
    }

    #[test]
    fn other_words_belong_to_settings_that_exist() {
        let code = [
            include_str!("general.rs"),
            include_str!("appearance.rs"),
            include_str!("playback.rs"),
            include_str!("focus.rs"),
            include_str!("shortcuts.rs"),
            include_str!("network.rs"),
            include_str!("privacy.rs"),
            include_str!("data.rs"),
            include_str!("../lock.rs"),
        ]
        .concat();
        for (label, _) in ALSO {
            assert!(code.contains(&format!("\"{label}\"")), "{label}");
        }
    }
}
