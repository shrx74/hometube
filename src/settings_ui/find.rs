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
    rows: Vec<Found>,
}

/// Other words people use for the same thing.
const ALSO: [(&str, &str); 22] = [
    ("Mode", "dark light night theme colour color"),
    ("Interface size", "zoom scale bigger smaller text dpi"),
    ("Accent color", "colour theme"),
    ("Less motion", "animations reduce effects"),
    ("Language", "captions cc subtitles"),
    ("Turn on by default", "captions cc subtitles"),
    ("Lines", "captions two lines subtitles"),
    ("Text size", "captions font bigger"),
    ("Default quality", "resolution 4k hd 1080p"),
    ("Ask for a password", "lock pin protect encrypt security"),
    ("Password", "lock pin protect encrypt security"),
    ("Lock by itself", "auto idle timeout password"),
    (
        "Show what I watch on Discord",
        "rpc rich presence vesktop vencord status",
    ),
    ("Watching per day", "limit timer screen time wellbeing"),
    ("Shorts per day", "limit timer screen time wellbeing"),
    ("Break reminder", "rest pause wellbeing timer"),
    ("Count what I watch", "statistics tracking usage"),
    ("Proxy", "tor vpn socks"),
    ("Small jump", "seek skip seconds arrow"),
    ("Big jump", "seek skip seconds"),
    ("Volume steps", "sound louder"),
    ("Explore", "sidebar side menu topics hide"),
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
            let b = hit(ui, field, "find-clear");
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
        let words: Vec<String> = self
            .prefs
            .find
            .text
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<(u8, &Found)> = self
            .prefs
            .find
            .rows
            .iter()
            .filter_map(|f| {
                let tab = TABS.iter().find(|t| t.id == f.tab).map_or("", |t| t.label);
                fits(f, tab, &words).map(|n| (n, f))
            })
            .collect();
        out.sort_by_key(|(n, _)| *n);
        let mut found: Vec<Found> = Vec::new();
        for (_, f) in out {
            if !found.iter().any(|x| x.tab == f.tab && x.label == f.label) {
                found.push(f.clone());
            }
        }
        found.truncate(30);
        found
    }

    fn open_setting(&mut self, ui: &Ui, f: &Found) {
        self.prefs.find.text.clear();
        self.prefs.tab = f.tab;
        if f.tab == 4 {
            self.refresh_account_counts();
        }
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
        panel_card(ui, &pal, title, "find-results", |ui| {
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
                let resp = hit(ui, r, ("found", f.tab, &f.label));
                let t = motion::hover(ui, resp.id, resp.hovered());
                ui.painter().rect_filled(
                    r.expand2(vec2(12.0, 0.0)),
                    round(10.0),
                    mix(pal.card, pal.fill_hover, 0.6 * t),
                );
                let tab = TABS.iter().find(|x| x.id == f.tab);
                if let Some(tab) = tab {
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
                let place = match tab.map_or("", |t| t.label) {
                    t if t == f.card => t.to_string(),
                    t => format!("{t} › {}", f.card),
                };
                text(
                    ui.painter(),
                    pos2(r.left() + 38.0, r.top() + 29.0),
                    &place,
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
        let lock = row("Ask for a password", "Before HomeTube opens");
        assert_eq!(fits(&lock, "Privacy", &words("ask")), Some(0));
        assert_eq!(fits(&lock, "Privacy", &words("pass")), Some(1));
        assert_eq!(fits(&lock, "Privacy", &words("encrypt")), Some(3));
        assert_eq!(fits(&lock, "Privacy", &words("password privacy")), Some(3));
        assert_eq!(fits(&lock, "Privacy", &words("password volume")), None);
    }
}
