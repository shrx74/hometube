//! Windows about the time spent watching.

use super::{either, note, one, title, two, App, Then, WIDE};
use crate::calm;
use crate::lock::Since;
use crate::theme::{regular, spec, text};
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Sense, Ui};
use std::time::Duration;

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
        let stop = if self.had_more(shorts) {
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

    /// Home can be opened only after a moment. The way out is there at once, and is the bigger one.
    pub(super) fn ask_look(&mut self, ui: &mut Ui, since: &Since) -> Then {
        let pal = self.pal;
        title(ui, "Look around for a while?", &pal);
        note(
            ui,
            "Home opens for 15 minutes and goes away again by itself.",
            &pal,
        );
        ui.add_space(16.0);
        let (r, _) = ui.allocate_exact_size(vec2(WIDE, 36.0), Sense::hover());
        let no = "Not now";
        let at = pos2(r.right() - pill_width(ui, false, no), r.top());
        let left = calm::seconds_left(since.awake());
        if pill(ui, at, None, no, Tone::Strong, &pal).clicked() {
            return Then::Close;
        }
        if left > 0 {
            let words = format!("Opens in {left}");
            let look = spec(regular(14.0), pal.sub, 160.0, 1, 20.0);
            text(ui.painter(), r.min + vec2(16.0, 8.0), &words, look);
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else if pill(ui, r.min, None, "Open Home", Tone::Plain, &pal).clicked() {
            self.look_around();
            return Then::Close;
        }
        Then::Stay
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
