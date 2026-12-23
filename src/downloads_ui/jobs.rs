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

/// What the first button of a download or a playlist does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Press {
    Pause,
    Resume,
    Retry,
}

impl Press {
    /// Pausing comes first: while anything moves, that is what somebody wants to stop.
    fn of<'a>(jobs: impl IntoIterator<Item = &'a Job>) -> Self {
        let mut press = Self::Retry;
        for j in jobs {
            match j.state {
                State::Running | State::Waiting => return Self::Pause,
                State::Paused => press = Self::Resume,
                State::Failed => {}
            }
        }
        press
    }

    fn icon(self) -> MaterialIcon {
        match self {
            Self::Pause => ICON_PAUSE,
            Self::Resume => ICON_PLAY_ARROW,
            Self::Retry => ICON_REFRESH,
        }
    }
}

/// How much of a playlist is here, counting what there is of the videos on their way.
fn list_part(b: &Batch, jobs: &[&Job]) -> f32 {
    let running = jobs.iter().filter(|j| j.state == State::Running);
    let begun: f32 = running.filter_map(|j| j.part()).sum();
    ((b.here() as f32 + begun) / b.total.max(1) as f32).clamp(0.0, 1.0)
}

/// The line below a playlist's name.
fn list_words(b: &Batch, jobs: &[&Job]) -> String {
    let mut words = vec![format!("{} of {} videos", b.here(), b.total)];
    if b.skipped > 0 {
        words.push(format!("{} skipped", b.skipped));
    }
    let failed = jobs.iter().filter(|j| j.state == State::Failed).count();
    if failed > 0 {
        words.push(format!("{failed} failed"));
    }
    if let Some(now) = jobs.iter().find(|j| j.state == State::Running) {
        if now.speed > 0.0 {
            words.push(speed_words(now));
        }
        words.push(left_words(now));
        words.push(match now.video.title.as_str() {
            "" => now.stage.clone(),
            title => title.into(),
        });
    } else if Press::of(jobs.iter().copied()) == Press::Resume {
        words.push("Paused".into());
    }
    join_dots(&words)
}

/// The line below the name of a single download.
fn job_words(j: &Job) -> String {
    let what = j.opts.label();
    match j.state {
        State::Failed => j.error.clone(),
        State::Paused => join_dots(&[what, "Paused".into()]),
        State::Waiting => join_dots(&[what, "Waiting its turn".into()]),
        State::Running if j.speed > 0.0 => {
            let got = match j.total {
                0 => bytes_text(j.got),
                all => format!("{} of {}", bytes_text(j.got), bytes_text(all)),
            };
            join_dots(&[what, got, speed_words(j), left_words(j)])
        }
        State::Running => join_dots(&[what, j.stage.clone()]),
    }
}

fn speed_words(j: &Job) -> String {
    format!("{}/s", bytes_text(j.speed as u64))
}

/// Empty when nobody knows.
fn left_words(j: &Job) -> String {
    if j.eta > 0 {
        format!("{} left", clock(j.eta as f64))
    } else {
        String::new()
    }
}

/// How full the bar is. While yt-dlp prepares something there is no speed, and what an earlier
/// part had reached says nothing.
fn bar_part(j: &Job) -> Option<f32> {
    j.part()
        .filter(|_| j.state != State::Running || j.speed > 0.0)
}

/// Where things go on the card of a download or a playlist.
struct Card {
    all: Rect,
    picture: Rect,
    bar: Rect,
}

impl Card {
    /// None when it is scrolled out of sight.
    fn show(ui: &mut Ui, pal: &Pal) -> Option<Self> {
        let width = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(width, 100.0), Sense::hover());
        if !ui.is_rect_visible(r) {
            return None;
        }
        let all = Rect::from_min_size(r.min, vec2(width, 92.0));
        ui.painter().rect_filled(all, round(12.0), pal.card);
        let picture = Rect::from_min_size(all.min + vec2(12.0, 12.0), vec2(121.0, 68.0));
        let x = picture.right() + 16.0;
        let w = (all.right() - x - 108.0).max(60.0);
        let bar = Rect::from_min_size(pos2(x, all.top() + 68.0), vec2(w, 4.0));
        Some(Self { all, picture, bar })
    }

    fn words(&self, ui: &Ui, pal: &Pal, title: &str, words: &str, failed: bool, lines: usize) {
        let (x, w) = (self.bar.left(), self.bar.width());
        text(
            ui.painter(),
            pos2(x, self.all.top() + 14.0),
            title,
            spec(medium(15.0), pal.text, w, 1, 20.0),
        );
        let ink = if failed { pal.warn } else { pal.sub };
        text(
            ui.painter(),
            pos2(x, self.all.top() + 38.0),
            words,
            spec(regular(13.0), ink, w, lines, 18.0),
        );
    }

    /// The middles of the two buttons at the end.
    fn buttons(&self) -> [egui::Pos2; 2] {
        [72.0, 30.0].map(|x| pos2(self.all.right() - x, self.all.center().y))
    }
}

impl App {
    pub(super) fn job_list(&mut self, ui: &mut Ui, jobs: &[Job]) {
        self.job_list_head(ui, jobs);
        for b in self.downloads.batches() {
            let of_it: Vec<&Job> = jobs.iter().filter(|j| j.batch_id == Some(b.id)).collect();
            if !of_it.is_empty() {
                self.list_card(ui, &b, &of_it);
            }
        }
        for j in jobs.iter().filter(|j| j.batch_id.is_none()) {
            self.job_card(ui, j);
        }
        ui.add_space(16.0);
    }

    fn job_list_head(&mut self, ui: &mut Ui, jobs: &[Job]) {
        let pal = self.pal;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
        text(
            ui.painter(),
            r.min + vec2(0.0, 10.0),
            "In progress",
            spec(bold(20.0), pal.text, 300.0, 1, 28.0),
        );
        if jobs.len() < 2 {
            return;
        }
        let going = Press::of(jobs) == Press::Pause;
        let (ic, label) = if going {
            (ICON_PAUSE, "Pause all")
        } else {
            (ICON_PLAY_ARROW, "Resume all")
        };
        let at = pos2(r.right() - pill_width(ui, true, label), r.top() + 6.0);
        if pill(ui, at, Some(ic), label, Tone::Soft, &pal).clicked() {
            if going {
                self.pause_all(jobs);
            } else {
                self.resume_all(jobs);
            }
        }
    }

    fn pause_all(&self, jobs: &[Job]) {
        for b in self.downloads.batches() {
            self.downloads.pause_batch(b.id);
        }
        let single = jobs.iter().filter(|j| j.batch_id.is_none());
        // One that failed stays that way, so that it still says why.
        for j in single.filter(|j| Press::of([*j]) == Press::Pause) {
            self.downloads.pause(j.id);
        }
    }

    fn resume_all(&self, jobs: &[Job]) {
        for b in self.downloads.batches() {
            self.downloads.resume_batch(b.id);
        }
        for j in jobs.iter().filter(|j| j.batch_id.is_none()) {
            self.downloads.resume(j.id);
        }
    }

    fn list_card(&mut self, ui: &mut Ui, b: &Batch, jobs: &[&Job]) {
        let pal = self.pal;
        let Some(card) = Card::show(ui, &pal) else {
            return;
        };
        let tile = card.picture;
        ui.painter().rect_filled(tile, round(8.0), pal.fill_hover);
        icon(
            ui.painter(),
            tile.center(),
            ICON_PLAYLIST_PLAY,
            32.0,
            pal.text,
        );
        let title = match b.title.trim() {
            "" => "Playlist",
            _ => &b.title,
        };
        let press = Press::of(jobs.iter().copied());
        // Red only once nothing moves any more.
        let failed = press != Press::Pause && jobs.iter().any(|j| j.state == State::Failed);
        card.words(ui, &pal, title, &list_words(b, jobs), failed, 1);
        let running = jobs.iter().any(|j| j.state == State::Running);
        progress_bar(ui, card.bar, Some(list_part(b, jobs)), running, &pal);
        let [first, second] = card.buttons();
        let tip = match press {
            Press::Pause => "Pause playlist",
            Press::Resume => "Resume playlist",
            Press::Retry => "Retry failed",
        };
        let button = ui.push_id(("batch-toggle", b.id), |ui| {
            icon_button(ui, first, press.icon(), &pal, tip)
        });
        if button.inner.clicked() {
            match press {
                Press::Pause => self.downloads.pause_batch(b.id),
                Press::Resume => self.downloads.resume_batch(b.id),
                Press::Retry => {
                    for j in jobs {
                        self.downloads.resume(j.id);
                    }
                }
            }
        }
        let button = ui.push_id(("batch-cancel", b.id), |ui| {
            icon_button(ui, second, ICON_CLOSE, &pal, "Cancel playlist")
        });
        if button.inner.clicked() {
            self.downloads.cancel_batch(b.id);
        }
    }

    fn job_card(&mut self, ui: &mut Ui, j: &Job) {
        let pal = self.pal;
        let Some(card) = Card::show(ui, &pal) else {
            return;
        };
        thumb(ui, &mut cx!(self), card.picture, &j.video, 8.0);
        let title = match j.video.title.as_str() {
            "" => &j.video.id,
            title => title,
        };
        let failed = j.state == State::Failed;
        let lines = if failed { 2 } else { 1 };
        card.words(ui, &pal, title, &job_words(j), failed, lines);
        if !failed {
            let running = j.state == State::Running;
            progress_bar(ui, card.bar, bar_part(j), running, &pal);
        }
        let [first, second] = card.buttons();
        let press = Press::of([j]);
        let tip = match press {
            Press::Pause => "Pause",
            Press::Resume => "Resume",
            Press::Retry => "Try again",
        };
        if icon_button(ui, first, press.icon(), &pal, tip).clicked() {
            match press {
                Press::Pause => self.downloads.pause(j.id),
                Press::Resume | Press::Retry => self.downloads.resume(j.id),
            }
        }
        if icon_button(ui, second, ICON_CLOSE, &pal, "Cancel").clicked() {
            self.downloads.cancel(j.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(state: State) -> Job {
        let video = Video {
            title: "Talk".into(),
            ..Default::default()
        };
        let o = DlOptions::default();
        let mut j = Job::new(1, video, o, PathBuf::new(), String::new());
        j.state = state;
        j
    }

    /// One that has loaded `got` of 100 MB, and does so at 2 MB a second unless it rests.
    fn at(state: State, got: u64) -> Job {
        let mut j = job(state);
        (j.got, j.total) = (got * 1_000_000, 100_000_000);
        j.speed = if state == State::Running { 2e6 } else { 0.0 };
        j.eta = 65;
        j
    }

    fn list(total: usize, done: usize, skipped: usize) -> Batch {
        Batch {
            id: 1,
            title: "List".into(),
            folder: String::new(),
            root: PathBuf::new(),
            total,
            done,
            skipped,
        }
    }

    #[test]
    fn the_button_pauses_while_anything_moves_and_retries_only_what_failed() {
        use State::*;
        for (states, press) in [
            (&[Failed, Paused, Waiting][..], Press::Pause),
            (&[Paused, Running], Press::Pause),
            (&[Failed, Paused], Press::Resume),
            (&[Paused, Failed], Press::Resume),
            (&[Failed, Failed], Press::Retry),
        ] {
            let jobs: Vec<Job> = states.iter().map(|s| job(*s)).collect();
            assert_eq!(Press::of(&jobs), press, "{states:?}");
        }
    }

    #[test]
    fn a_playlist_counts_what_is_here_and_what_is_on_its_way() {
        let (half, paused) = (at(State::Running, 50), at(State::Paused, 50));
        let part = |b: Batch, jobs: &[&Job]| list_part(&b, jobs);
        assert_eq!(part(list(4, 1, 1), &[]), 0.5);
        assert_eq!(part(list(4, 1, 0), &[&half, &half, &paused]), 0.5);
        assert_eq!(part(list(4, 1, 0), &[&job(State::Running)]), 0.25);
        // Numbers from a damaged list.
        assert_eq!(part(list(0, 0, 0), &[]), 0.0);
        assert_eq!(part(list(1, 5, 5), &[&half]), 1.0);
    }

    #[test]
    fn numbers_from_a_damaged_list_can_be_shown() {
        let mut j = at(State::Running, 1);
        (j.got, j.total, j.speed, j.eta) = (u64::MAX, u64::MAX, f64::MAX, i64::MAX);
        assert!(!job_words(&j).is_empty());
        let b = list(usize::MAX, usize::MAX, usize::MAX);
        assert!(!list_words(&b, &[&j]).is_empty());
        assert_eq!(list_part(&b, &[&j]), 1.0);
    }

    #[test]
    fn a_playlist_says_what_goes_on_in_it() {
        let words = |b: Batch, jobs: &[&Job]| list_words(&b, jobs);
        let (failed, paused) = (job(State::Failed), job(State::Paused));
        let (waiting, running) = (job(State::Waiting), at(State::Running, 5));
        assert_eq!(words(list(3, 0, 0), &[&waiting]), "0 of 3 videos");
        assert_eq!(
            words(list(9, 1, 2), &[&failed, &paused, &running]),
            "3 of 9 videos • 2 skipped • 1 failed • 2.0 MB/s • 1:05 left • Talk"
        );
        assert_eq!(
            words(list(3, 1, 0), &[&failed, &paused]),
            "1 of 3 videos • 1 failed • Paused"
        );
        // One waits, so the list as a whole isn't paused.
        assert_eq!(words(list(3, 1, 0), &[&paused, &waiting]), "1 of 3 videos");
        let mut unnamed = job(State::Running);
        unnamed.video.title.clear();
        unnamed.stage = "Starting".into();
        assert_eq!(
            words(list(3, 0, 0), &[&unnamed]),
            "0 of 3 videos • Starting"
        );
    }

    #[test]
    fn a_download_says_only_what_is_known() {
        let mut j = at(State::Running, 5);
        assert_eq!(
            job_words(&j),
            "1080p MP4 • 5.0 MB of 100 MB • 2.0 MB/s • 1:05 left"
        );
        (j.total, j.eta) = (0, 0);
        assert_eq!(job_words(&j), "1080p MP4 • 5.0 MB • 2.0 MB/s");
        j.speed = 0.0;
        assert_eq!(job_words(&j), "1080p MP4");
        j.stage = "Converting".into();
        assert_eq!(job_words(&j), "1080p MP4 • Converting");
        j.state = State::Waiting;
        assert_eq!(job_words(&j), "1080p MP4 • Waiting its turn");
        (j.state, j.error) = (State::Failed, "No room".into());
        assert_eq!(job_words(&j), "No room");
    }

    #[test]
    fn the_bar_keeps_its_place_while_paused_and_wanders_between_parts() {
        let mut j = at(State::Running, 50);
        assert_eq!(bar_part(&j), Some(0.5));
        j.speed = 0.0;
        assert_eq!(bar_part(&j), None);
        assert_eq!(bar_part(&at(State::Paused, 50)), Some(0.5));
        assert_eq!(bar_part(&job(State::Waiting)), None);
    }
}
