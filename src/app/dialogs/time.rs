//! Windows about the time spent watching.

use super::{either, note, one, title, two, App, Then};
use crate::widgets::*;
use eframe::egui::Ui;

impl App {
    pub(super) fn ask_clear_stats(&mut self, ui: &mut Ui) -> Then {
        let pal = self.pal;
        title(ui, "Delete your stats?", &pal);
        note(
            ui,
            "Everything counted so far goes away and can't be brought back. Your history and playlists stay.",
            &pal,
        );
        let Some(yes) = two(ui, "Delete stats", true, &pal) else {
            return Then::Stay;
        };
        if yes {
            self.forget_usage();
            self.toast("Stats deleted");
        }
        Then::Close
    }

    pub(super) fn tell_limit(&mut self, ui: &mut Ui, shorts: bool) -> Then {
        let pal = self.pal;
        title(ui, "That's your limit for today", &pal);
        note(ui, &self.limit_words(shorts), &pal);
        let enough = "Stop for today";
        let stop = if self.no_more(shorts) {
            one(ui, enough, &pal).then_some(true)
        } else {
            either(ui, "15 more minutes", enough, &pal)
        };
        let Some(stop) = stop else {
            return Then::Stay;
        };
        if stop {
            self.with_stage(ui.ctx(), |app| {
                if app.route() == Route::Shorts {
                    app.acts.push(Act::Go(app.landing()));
                }
            });
        } else {
            self.allow_more(shorts);
            self.with_stage(ui.ctx(), |app| {
                if app.status().paused {
                    app.toggle_pause();
                }
            });
        }
        Then::Close
    }

    /// `paused` is whether the video was paused for this.
    pub(super) fn tell_break(&mut self, ui: &mut Ui, watched: f64, paused: bool) -> Then {
        let pal = self.pal;
        title(ui, "Time for a break", &pal);
        let span = crate::stats::span(watched);
        note(
            ui,
            &format!(
                "You've been watching for {span}. Stand up, look out of a window, drink something."
            ),
            &pal,
        );
        let Some(rest) = either(ui, "Keep watching", "Take a break", &pal) else {
            return Then::Stay;
        };
        self.with_stage(ui.ctx(), |app| {
            if after_break(rest, paused, app.status().paused) {
                app.toggle_pause();
            }
        });
        Then::Close
    }
}

/// Whether the video has to be paused or go on after the answer. One that the person paused
/// themselves stays paused.
fn after_break(rest: bool, paused_for_it: bool, still: bool) -> bool {
    if rest {
        !still
    } else {
        paused_for_it && still
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_break_only_undoes_its_own_pause() {
        assert!(after_break(true, false, false), "plays on, so pause it");
        assert!(!after_break(true, true, true), "rests already");
        assert!(after_break(false, true, true), "goes on");
        assert!(!after_break(false, false, true), "paused by hand");
        assert!(!after_break(false, true, false), "plays again already");
    }
}
