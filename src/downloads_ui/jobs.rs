//! Downloads on their way.

use super::*;

fn progress_bar(ui: &Ui, r: Rect, part: Option<f32>, live: bool, pal: &Pal) {
    ui.painter().rect_filled(r, round(2.0), pal.fill_hover);
    let done = match part {
        Some(p) => Rect::from_min_size(r.min, vec2(r.width() * p, r.height())),
        None if live => {
            // Something is happening, nobody knows how long: a piece that wanders.
            ui.ctx().request_repaint();
            let t = (ui.input(|i| i.time) as f32 * 0.6).fract();
            let w = r.width() * 0.25;
            Rect::from_min_size(
                pos2(r.left() + (r.width() + w) * t - w, r.top()),
                vec2(w, r.height()),
            )
            .intersect(r)
        }
        None => return,
    };
    ui.painter()
        .rect_filled(done, round(2.0), if live { pal.red } else { pal.sub });
}

impl App {
    pub(super) fn job_list(&mut self, ui: &mut Ui, jobs: &[Job]) {
        let pal = self.pal;
        let width = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(width, 48.0), Sense::hover());
        text(
            ui.painter(),
            r.min + vec2(0.0, 10.0),
            "In progress",
            spec(bold(20.0), pal.text, 300.0, 1, 28.0),
        );
        if jobs.len() > 1 {
            let going = jobs
                .iter()
                .any(|j| matches!(j.state, State::Running | State::Waiting));
            let label = if going { "Pause all" } else { "Resume all" };
            let w = pill_width(ui, true, label);
            let ic = if going { ICON_PAUSE } else { ICON_PLAY_ARROW };
            if pill(
                ui,
                pos2(r.right() - w, r.top() + 6.0),
                Some(ic),
                label,
                Tone::Soft,
                &pal,
            )
            .clicked()
            {
                let batches = self.downloads.batches();
                for b in &batches {
                    if going {
                        self.downloads.pause_batch(b.id);
                    } else {
                        self.downloads.resume_batch(b.id);
                    }
                }
                for j in jobs.iter().filter(|j| j.batch_id.is_none()) {
                    if !going {
                        self.downloads.resume(j.id);
                    } else if matches!(j.state, State::Running | State::Waiting) {
                        self.downloads.pause(j.id);
                    }
                }
            }
        }
        let batches = self.downloads.batches();
        for b in &batches {
            let batch_jobs: Vec<&Job> = jobs.iter().filter(|j| j.batch_id == Some(b.id)).collect();
            if batch_jobs.is_empty() {
                continue;
            }
            let (r, _) = ui.allocate_exact_size(vec2(width, 100.0), Sense::hover());
            if !ui.is_rect_visible(r) {
                continue;
            }
            let r = Rect::from_min_size(r.min, vec2(width, 92.0));
            ui.painter().rect_filled(r, round(12.0), pal.card);
            let tile = Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(121.0, 68.0));
            ui.painter().rect_filled(tile, round(8.0), pal.fill_hover);
            icon(
                ui.painter(),
                tile.center(),
                ICON_PLAYLIST_PLAY,
                32.0,
                pal.text,
            );
            let active_frac_sum: f32 = batch_jobs
                .iter()
                .filter(|j| j.state == State::Running)
                .map(|j| {
                    if j.total > 0 {
                        (j.got as f64 / j.total as f64).clamp(0.0, 1.0) as f32
                    } else {
                        0.0
                    }
                })
                .sum();
            let running = batch_jobs.iter().find(|j| j.state == State::Running);
            let failed = batch_jobs
                .iter()
                .filter(|j| j.state == State::Failed)
                .count();
            let paused = batch_jobs
                .iter()
                .filter(|j| j.state == State::Paused)
                .count();
            let going = batch_jobs
                .iter()
                .any(|j| matches!(j.state, State::Running | State::Waiting));
            let overall = (((b.skipped + b.done) as f32 + active_frac_sum)
                / (b.total.max(1) as f32))
                .clamp(0.0, 1.0);
            let x = tile.right() + 16.0;
            let w = (r.right() - x - 108.0).max(60.0);
            let title = if b.title.trim().is_empty() {
                "Playlist"
            } else {
                &b.title
            };
            text(
                ui.painter(),
                pos2(x, r.top() + 14.0),
                title,
                spec(medium(15.0), pal.text, w, 1, 20.0),
            );
            let mut parts = vec![format!("{} of {} videos", b.done + b.skipped, b.total)];
            if b.skipped > 0 {
                parts.push(format!("{} skipped", b.skipped));
            }
            if failed > 0 {
                parts.push(format!("{failed} failed"));
            }
            if let Some(cur) = running {
                if cur.speed > 0.0 {
                    parts.push(format!("{}/s", bytes_text(cur.speed as u64)));
                }
                if cur.eta > 0 {
                    parts.push(format!("{} left", clock(cur.eta as f64)));
                }
                if !cur.video.title.is_empty() {
                    parts.push(cur.video.title.clone());
                } else if !cur.stage.is_empty() {
                    parts.push(cur.stage.clone());
                }
            } else if paused > 0 && !going {
                parts.push("Paused".into());
            }
            let status_ink = if failed > 0 && running.is_none() && !going {
                pal.red
            } else {
                pal.sub
            };
            text(
                ui.painter(),
                pos2(x, r.top() + 38.0),
                &join_dots(&parts),
                spec(regular(13.0), status_ink, w, 1, 18.0),
            );
            let bar = Rect::from_min_size(pos2(x, r.top() + 68.0), vec2(w, 4.0));
            progress_bar(ui, bar, Some(overall), running.is_some(), &pal);
            let y = r.center().y;
            let (ic, tip) = if going {
                (ICON_PAUSE, "Pause playlist")
            } else if paused > 0 {
                (ICON_PLAY_ARROW, "Resume playlist")
            } else {
                (ICON_REFRESH, "Retry failed")
            };
            if ui
                .push_id(("batch-toggle", b.id), |ui| {
                    icon_button(ui, pos2(r.right() - 72.0, y), ic, &pal, tip)
                })
                .inner
                .clicked()
            {
                if going {
                    self.downloads.pause_batch(b.id);
                } else if paused > 0 {
                    self.downloads.resume_batch(b.id);
                } else {
                    for j in &batch_jobs {
                        if j.state == State::Failed {
                            self.downloads.resume(j.id);
                        }
                    }
                }
            }
            if ui
                .push_id(("batch-cancel", b.id), |ui| {
                    icon_button(
                        ui,
                        pos2(r.right() - 30.0, y),
                        ICON_CLOSE,
                        &pal,
                        "Cancel playlist",
                    )
                })
                .inner
                .clicked()
            {
                self.downloads.cancel_batch(b.id);
            }
        }
        for j in jobs.iter().filter(|j| j.batch_id.is_none()) {
            let (r, _) = ui.allocate_exact_size(vec2(width, 100.0), Sense::hover());
            if !ui.is_rect_visible(r) {
                continue;
            }
            let r = Rect::from_min_size(r.min, vec2(width, 92.0));
            ui.painter().rect_filled(r, round(12.0), pal.card);
            let pic = Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(121.0, 68.0));
            thumb(ui, &mut cx!(self), pic, &j.video, 8.0);
            let x = pic.right() + 16.0;
            let w = (r.right() - x - 108.0).max(60.0);
            let title = if j.video.title.is_empty() {
                &j.video.id
            } else {
                &j.video.title
            };
            text(
                ui.painter(),
                pos2(x, r.top() + 14.0),
                title,
                spec(medium(15.0), pal.text, w, 1, 20.0),
            );
            let (words, ink) = match j.state {
                State::Failed => (j.error.clone(), pal.red),
                State::Paused => (join_dots(&[j.opts.label(), "Paused".into()]), pal.sub),
                State::Waiting => (
                    join_dots(&[j.opts.label(), "Waiting its turn".into()]),
                    pal.sub,
                ),
                State::Running if j.speed > 0.0 => (
                    join_dots(&[
                        j.opts.label(),
                        if j.total > 0 {
                            format!("{} of {}", bytes_text(j.got), bytes_text(j.total))
                        } else {
                            bytes_text(j.got)
                        },
                        format!("{}/s", bytes_text(j.speed as u64)),
                        if j.eta > 0 {
                            format!("{} left", clock(j.eta as f64))
                        } else {
                            String::new()
                        },
                    ]),
                    pal.sub,
                ),
                State::Running => (join_dots(&[j.opts.label(), j.stage.clone()]), pal.sub),
            };
            let failed = j.state == State::Failed;
            text(
                ui.painter(),
                pos2(x, r.top() + 38.0),
                &words,
                spec(regular(13.0), ink, w, if failed { 2 } else { 1 }, 18.0),
            );
            if !failed {
                let bar = Rect::from_min_size(pos2(x, r.top() + 68.0), vec2(w, 4.0));
                let running = j.state == State::Running;
                let part = j.part().filter(|_| !running || j.speed > 0.0);
                progress_bar(ui, bar, part, running, &pal);
            }
            let y = r.center().y;
            let (ic, tip) = match j.state {
                State::Running | State::Waiting => (ICON_PAUSE, "Pause"),
                State::Paused => (ICON_PLAY_ARROW, "Resume"),
                State::Failed => (ICON_REFRESH, "Try again"),
            };
            if icon_button(ui, pos2(r.right() - 72.0, y), ic, &pal, tip).clicked() {
                if tip == "Pause" {
                    self.downloads.pause(j.id);
                } else {
                    self.downloads.resume(j.id);
                }
            }
            if icon_button(ui, pos2(r.right() - 30.0, y), ICON_CLOSE, &pal, "Cancel").clicked() {
                self.downloads.cancel(j.id);
            }
        }
        ui.add_space(16.0);
    }
}
