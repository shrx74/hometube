//! The page that sets up the server.

use crate::api::*;
use crate::app::{note, text_field, App, Conn};
use crate::server::{Engine, Job as Task, Progress};
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, Key, Sense, Ui};
use egui_material_icons::icons::*;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    None,
    Good,
    Bad,
    Busy,
    Todo,
    Later,
}

const GOOD: Color32 = Color32::from_rgb(0x2b, 0xa6, 0x40);

/// Under the title: which server answers, or what is being waited for.
fn headline(conn: &Conn, progress: &Progress, url: &str, backup: bool) -> String {
    match conn {
        Conn::Up(v) if backup => format!("A backup server answers: Invidious {v} at {url}"),
        Conn::Up(v) => format!("Invidious {v} at {url}"),
        Conn::Down(e) if says_why(e) => e.clone(),
        _ if progress.running => format!("{}…", progress.stage()),
        _ if progress.finished => "Waiting for the server to answer…".into(),
        _ => format!("Nothing is answering at {url} yet."),
    }
}

/// "Something answers, but it isn't Invidious" helps more than that no video server did.
fn says_why(error: &str) -> bool {
    error.starts_with("Something")
}

/// How many of the first three steps are behind us; they are all about Docker.
fn docker_steps(engine: &Engine) -> usize {
    match engine {
        Engine::Checking | Engine::Missing | Engine::NoCompose => 0,
        Engine::Stopped | Engine::Trouble(_) => 1,
        Engine::NotAllowed | Engine::NeedsRestart => 2,
        Engine::Ready(_) => 3,
    }
}

/// How far step `i` is when `done` of those for Docker are. The fourth starts the server, the
/// fifth waits for it.
fn step_mark(i: usize, done: usize, looking: bool, progress: &Progress) -> Mark {
    let started = progress.finished && progress.job == Task::Start;
    match i {
        _ if i < done => Mark::Good,
        0..=2 if looking => Mark::Busy,
        0..=2 if i == done => Mark::Todo,
        3 if done < 3 => Mark::Later,
        3 if started => Mark::Good,
        3 if progress.running => Mark::Busy,
        3 if progress.failed => Mark::Bad,
        3 => Mark::Todo,
        4 if started => Mark::Busy,
        _ => Mark::Later,
    }
}

/// What to do next about Docker, and why. Nothing once it is ready.
fn next_step(engine: &Engine) -> Option<(&'static str, &'static str)> {
    Some(match engine {
        Engine::Checking => ("Looking for Docker…", "This takes a moment."),
        Engine::Missing => (
            "Next: install Docker",
            "Docker runs the server for you. It isn't on this computer yet.",
        ),
        Engine::NoCompose => (
            "Next: add Docker's \"compose\" part",
            "Docker is here, but the part that starts several programs together is missing.",
        ),
        Engine::Stopped => (
            "Next: turn Docker on",
            "Docker is installed, but it isn't running.",
        ),
        Engine::NotAllowed => (
            "Next: allow yourself to use Docker",
            "Docker is running, but your user isn't on its list yet. No restart is needed afterwards.",
        ),
        Engine::NeedsRestart => (
            "Next: restart the computer once",
            "You are on Docker's list, but that only counts after a full restart. Logging out isn't always enough.",
        ),
        Engine::Trouble(_) => (
            "Docker isn't answering",
            "It is there, but it took too long to reply. Restarting it usually helps.",
        ),
        Engine::Ready(_) => return None,
    })
}

/// After "Check again": what is still missing.
fn still(engine: &Engine) -> &'static str {
    match engine {
        Engine::Missing => "Docker isn't installed yet.",
        Engine::NoCompose => "The \"compose\" part isn't there yet.",
        Engine::Stopped => "Docker still isn't running.",
        Engine::NotAllowed => "Your user isn't on Docker's list yet.",
        Engine::NeedsRestart => "The restart is still needed.",
        _ => "Docker still isn't answering.",
    }
}

/// What going without a server means, before somebody chooses it.
fn without_note(never: bool) -> &'static str {
    if never {
        "HomeTube then asks YouTube itself. YouTube sees your internet address and what you watch, and \"Never contact YouTube directly\" is turned off."
    } else {
        "HomeTube then asks YouTube itself. YouTube sees your internet address and what you watch."
    }
}

/// What to do with an address typed as a backup server.
#[derive(Debug, PartialEq)]
enum Backup {
    /// Nothing was typed, or it is there already.
    Nothing,
    NoAddress,
    Add(String),
}

fn backup(typed: &str, have: &[String]) -> Backup {
    if typed.trim().is_empty() {
        return Backup::Nothing;
    }
    let clean = clean_address(typed);
    if clean.is_empty() {
        Backup::NoAddress
    } else if have.contains(&clean) {
        Backup::Nothing
    } else {
        Backup::Add(clean)
    }
}

impl App {
    pub(super) fn server_page(&mut self, ui: &mut Ui) {
        if self.api.is_direct() {
            return self.no_server_page(ui);
        }
        let up = matches!(self.server.conn, Conn::Up(_));
        let engine = self.server.helper.engine();
        let progress = self.server.helper.progress();
        // While this page is open it keeps looking by itself, so a finished step shows up
        // without pressing anything.
        let due = Duration::from_secs(4);
        if !up && !engine.ready() {
            let since = self.server.helper.looked().map(|t| t.elapsed());
            if since.is_some_and(|s| s > due) {
                self.server.helper.check(ui.ctx());
            }
        }
        // Keeps the times on this page counting.
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let full = ui.available_width();
            let width = full.min(760.0);
            ui.horizontal(|ui| {
                ui.add_space((full - width) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(40.0);
                    app.server_head(ui, up, &progress);
                    ui.add_space(8.0);
                    if !up {
                        note(
                            ui,
                            "Videos, search and channels come from Invidious, a small server that runs only on this computer. The app keeps checking and opens by itself once the server answers.",
                            &pal,
                        );
                        ui.add_space(20.0);
                        card(ui, &pal, "direct", |ui| app.without_card(ui));
                        ui.add_space(16.0);
                    }
                    card(ui, &pal, "helper", |ui| {
                        app.helper_card(ui, &engine, &progress, up)
                    });
                    ui.add_space(16.0);
                    card(ui, &pal, "address", |ui| app.address_card(ui));
                    ui.add_space(16.0);
                    card(ui, &pal, "fallbacks", |ui| app.backups_card(ui));
                    if up {
                        ui.add_space(16.0);
                        card(ui, &pal, "direct", |ui| app.without_card(ui));
                    }
                });
            });
        });
    }

    /// The same page while videos come from YouTube itself.
    fn no_server_page(&mut self, ui: &mut Ui) {
        self.scroll(ui, |app, ui| {
            let pal = app.pal;
            let full = ui.available_width();
            let width = full.min(760.0);
            ui.horizontal(|ui| {
                ui.add_space((full - width) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(40.0);
                    let green = Color32::from_rgb(0x1e, 0x8e, 0x3e);
                    let title = "No server is needed";
                    let about = "Videos come from YouTube directly.";
                    page_head(ui, (green, ICON_CHECK, Color32::WHITE), title, about, &pal);
                    ui.add_space(8.0);
                    card(ui, &pal, "helper", |ui| {
                        heading(ui, "Use a server of your own", &pal);
                        note(
                            ui,
                            "An Invidious server asks YouTube in place of this app. On another computer it keeps your internet address from YouTube. On this one it needs Docker and about a gigabyte, and YouTube still sees your address.",
                            &pal,
                        );
                        ui.add_space(12.0);
                        if button(ui, "Use a server", Tone::Soft, &pal) {
                            app.come_from_youtube(ui.ctx(), false);
                        }
                    });
                });
            });
        });
    }

    /// For people who don't want a server.
    fn without_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        heading(ui, "Go without a server", &pal);
        let never = self.store.data.settings.strict_server_only;
        note(ui, without_note(never), &pal);
        ui.add_space(12.0);
        if button(ui, "Use YouTube directly", Tone::Soft, &pal) {
            self.come_from_youtube(ui.ctx(), true);
        }
    }

    fn come_from_youtube(&mut self, ctx: &egui::Context, direct: bool) {
        let before = self.store.data.settings.clone();
        self.store.data.settings.come_from_youtube(direct);
        self.store.touch();
        self.settings_changed(ctx, &before);
    }

    /// Whether the server runs, and where.
    fn server_head(&self, ui: &mut Ui, up: bool, progress: &Progress) {
        let pal = self.pal;
        let (sign, title) = if up {
            let green = Color32::from_rgb(0x1e, 0x8e, 0x3e);
            let title = "Your video server is running";
            ((green, ICON_CHECK, Color32::WHITE), title)
        } else {
            ((pal.fill, ICON_DNS, pal.text), "Start your video server")
        };
        let (url, backup) = self.api.active_server();
        let about = headline(&self.server.conn, progress, &url, backup);
        page_head(ui, sign, title, &about, &pal);
    }

    /// For people who have a server already.
    fn address_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        heading(ui, "Already have a server?", &pal);
        note(ui, "Type its address here.", &pal);
        ui.add_space(12.0);
        let w = ui.available_width() - pill_width(ui, false, "Connect") - 12.0;
        let typed = &mut self.server.address;
        if address_field(
            ui,
            w,
            typed,
            DEFAULT_SERVER,
            ("Connect", Tone::Strong),
            &pal,
        ) {
            let a = self.server.address.clone();
            self.use_server(&a);
        }
        ui.add_space(4.0);
        self.tried_line(ui);
    }

    /// Servers to ask when the usual one doesn't answer.
    fn backups_card(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        heading(ui, "Backup servers", &pal);
        note(
            ui,
            "Asked in this order when the first server doesn't answer. A server that is asked learns what you look for and watch.",
            &pal,
        );
        ui.add_space(12.0);
        let mut remove = None;
        for (i, server) in self.store.data.settings.fallback_servers.iter().enumerate() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            text(
                ui.painter(),
                r.min + vec2(0.0, 10.0),
                &format!("{}. {server}", i + 1),
                spec(regular(14.0), pal.text, r.width() - 96.0, 1, 20.0),
            );
            let at = pos2(r.right() - pill_width(ui, false, "Remove"), r.top() + 2.0);
            if pill(ui, at, None, "Remove", Tone::Plain, &pal).clicked() {
                remove = Some(i);
            }
        }
        if let Some(i) = remove {
            self.store.data.settings.fallback_servers.remove(i);
            self.backups_changed();
        }
        ui.add_space(8.0);
        let w = ui.available_width() - pill_width(ui, false, "Add backup") - 12.0;
        let hint = "https://invidious.example.org";
        let typed = &mut self.server.fallback;
        if address_field(
            ui,
            w.max(160.0),
            typed,
            hint,
            ("Add backup", Tone::Soft),
            &pal,
        ) {
            let typed = std::mem::take(&mut self.server.fallback);
            match backup(&typed, &self.store.data.settings.fallback_servers) {
                Backup::Nothing => {}
                Backup::NoAddress => self.toast("That doesn't look like a server address"),
                Backup::Add(server) => {
                    self.store.data.settings.fallback_servers.push(server);
                    self.backups_changed();
                    self.check_now();
                }
            }
        }
    }

    fn backups_changed(&mut self) {
        self.store.touch();
        self.api.set_servers(self.store.data.settings.all_servers());
    }

    /// Under the address: what came of the last "Connect". Always takes the same room.
    fn tried_line(&mut self, ui: &mut Ui) {
        let pal = self.pal;
        let Some(t) = &self.server.tried else {
            return;
        };
        match t.outcome() {
            None => status(ui, Mark::Busy, &format!("Asking {}…", t.address), &pal),
            Some((_, Ok(v))) => status(
                ui,
                Mark::Good,
                &format!("Connected to Invidious {v}."),
                &pal,
            ),
            Some((at, Err(e))) => {
                let why = if says_why(e) {
                    e.clone()
                } else {
                    format!("No video server answered at {}.", t.address)
                };
                status(
                    ui,
                    Mark::Bad,
                    &format!("{why} Tried {}; still listening.", past(*at)),
                    &pal,
                )
            }
        }
    }

    fn helper_card(&mut self, ui: &mut Ui, engine: &Engine, progress: &Progress, up: bool) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        if up {
            let own = self.server.helper.set_up();
            heading(ui, "Everything is ready", &pal);
            note(
                ui,
                if own {
                    "The server starts by itself together with Docker. You can stop it here."
                } else {
                    "This server wasn't set up by this app, so it is started and stopped elsewhere."
                },
                &pal,
            );
            ui.add_space(12.0);
            if progress.running {
                status(ui, Mark::Busy, &format!("{}…", progress.stage()), &pal);
            } else if engine.ready() && own {
                if button(ui, "Stop the server", Tone::Soft, &pal) {
                    self.server.helper.stop(&ctx);
                }
                if progress.failed {
                    self.trouble(ui, progress);
                }
            }
            return;
        }

        heading(ui, "Setting up", &pal);
        ui.add_space(4.0);
        let runner = match engine {
            Engine::Ready(r) if !r.is_docker() => "Podman",
            _ => "Docker",
        };
        let done = docker_steps(engine);
        let looking = *engine == Engine::Checking;
        for (i, label) in [
            &*format!("{runner} is installed"),
            &*format!("{runner} is running"),
            "This app may use it",
            "The video server is downloaded and started",
            "The video server answers",
        ]
        .into_iter()
        .enumerate()
        {
            step_row(
                ui,
                step_mark(i, done, looking, progress),
                i + 1,
                label,
                &pal,
            );
        }
        ui.add_space(16.0);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0, pal.line);
        ui.add_space(16.0);

        if engine.ready() {
            self.start_step(ui, progress);
        } else {
            self.docker_step(ui, engine);
        }
    }

    /// The step before the server itself: getting Docker to work.
    fn docker_step(&mut self, ui: &mut Ui, engine: &Engine) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        let Some((title, about)) = next_step(engine) else {
            return;
        };
        heading(ui, title, &pal);
        note(ui, about, &pal);
        if *engine == Engine::Checking {
            return;
        }
        ui.add_space(12.0);
        if let Some(c) = crate::server::next_command(engine) {
            note(
                ui,
                "Open a terminal, paste this line, press Enter, and type your password if it asks:",
                &pal,
            );
            ui.add_space(8.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
            ui.painter().rect_filled(r, round(8.0), pal.bg);
            ui.painter().text(
                pos2(r.left() + 14.0, r.center().y),
                egui::Align2::LEFT_CENTER,
                c,
                egui::FontId::monospace(13.0),
                pal.text,
            );
            let copy = pos2(r.right() - 22.0, r.center().y);
            if icon_button(ui, copy, ICON_CONTENT_COPY.outlined(), &pal, "Copy").clicked() {
                self.acts.push(Act::Copy(c.into()));
            }
            ui.add_space(12.0);
        } else if matches!(engine, Engine::Missing | Engine::NoCompose) {
            if button(ui, "Open Docker's install page", Tone::Soft, &pal) {
                self.acts.push(Act::Browser(
                    "https://docs.docker.com/get-started/get-docker/".into(),
                ));
            }
            ui.add_space(12.0);
        }

        if button(ui, "Check again", Tone::Strong, &pal) {
            self.server.look_asked = Some(Instant::now());
            self.server.helper.check(&ctx);
            self.check_now();
        }
        ui.add_space(4.0);
        let looked = self.server.helper.looked();
        let asked = self.server.look_asked;
        let working =
            asked.is_some_and(|a| a.elapsed() < crate::app::SEEN || looked.is_none_or(|l| l < a));
        if working {
            ctx.request_repaint();
            status(ui, Mark::Busy, "Checking…", &pal);
        } else if let Some(at) = looked {
            let (mark, text) = if asked.is_some() {
                (
                    Mark::Bad,
                    format!("{} Checked {}.", still(engine), past(at)),
                )
            } else {
                (
                    Mark::None,
                    "This page also checks by itself every few seconds.".into(),
                )
            };
            status(ui, mark, &text, &pal);
        }
    }

    /// Docker works: download, start, and wait for the server.
    fn start_step(&mut self, ui: &mut Ui, progress: &Progress) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        let spent = progress.since.map(|t| t.elapsed()).unwrap_or_default();
        if progress.running {
            heading(ui, &format!("{}…", progress.stage()), &pal);
            note(
                ui,
                "The first time, this downloads about a gigabyte and can take several minutes. You can keep using the computer.",
                &pal,
            );
            ui.add_space(8.0);
            status(
                ui,
                Mark::Busy,
                &format!("Working for {}", span(spent)),
                &pal,
            );
            tail(ui, &progress.lines, 4, 4, &pal);
        } else if progress.finished && progress.job == Task::Start {
            heading(ui, "Started. Waiting for the first answer…", &pal);
            let slow = spent > Duration::from_secs(90);
            note(
                ui,
                if slow {
                    "This is taking longer than usual. The server's own messages may say why."
                } else {
                    "This usually takes less than a minute. The app opens by itself as soon as the server answers."
                },
                &pal,
            );
            ui.add_space(8.0);
            status(
                ui,
                Mark::Busy,
                &format!("Waiting for {}", span(spent)),
                &pal,
            );
            if slow {
                ui.add_space(8.0);
                if button(ui, "Show the server's messages", Tone::Soft, &pal) {
                    self.server.helper.logs(&ctx);
                }
            }
        } else if progress.finished && progress.job == Task::Logs {
            heading(ui, "The server's latest messages", &pal);
            ui.add_space(8.0);
            if progress.lines.is_empty() {
                note(ui, "It hasn't said anything yet.", &pal);
            }
            tail(ui, &progress.lines, 0, 12, &pal);
            ui.add_space(12.0);
            if button(ui, "Start it again", Tone::Strong, &pal) {
                self.start_server(&ctx);
            }
        } else if progress.failed {
            self.trouble(ui, progress);
            ui.add_space(12.0);
            if button(ui, "Try again", Tone::Strong, &pal) {
                self.start_server(&ctx);
            }
        } else {
            heading(ui, "Docker is ready. Start your server", &pal);
            note(
                ui,
                "One press does the rest. The first time, it downloads about a gigabyte, which can take several minutes.",
                &pal,
            );
            ui.add_space(12.0);
            if button(ui, "Start my server", Tone::Strong, &pal) {
                self.start_server(&ctx);
            }
        }
    }

    fn trouble(&mut self, ui: &mut Ui, progress: &Progress) {
        let pal = self.pal;
        heading(ui, "That didn't work", &pal);
        note(
            ui,
            progress
                .reason()
                .unwrap_or("Docker stopped with this message:"),
            &pal,
        );
        ui.add_space(8.0);
        tail(ui, &progress.lines, 0, 6, &pal);
    }
}

/// A round sign (its colour, picture and ink), a title and one line under it.
fn page_head(
    ui: &mut Ui,
    (tint, ic, ink): (Color32, egui_material_icons::MaterialIcon, Color32),
    title: &str,
    about: &str,
    pal: &Pal,
) {
    let width = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(width, 72.0), Sense::hover());
    let c = pos2(r.left() + 28.0, r.top() + 28.0);
    ui.painter().circle_filled(c, 28.0, tint);
    icon(ui.painter(), c, ic, 28.0, ink);
    text(
        ui.painter(),
        r.min + vec2(76.0, 0.0),
        title,
        spec(bold(24.0), pal.text, width - 80.0, 1, 32.0),
    );
    text(
        ui.painter(),
        r.min + vec2(76.0, 34.0),
        about,
        spec(regular(14.0), pal.sub, width - 80.0, 1, 20.0),
    );
}

fn button(ui: &mut Ui, label: &str, tone: Tone, pal: &Pal) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    pill(ui, r.min, None, label, tone, pal).clicked()
}

/// A field for the address of a server, with a button (its words and look) after it. True when
/// that was pressed, or Enter was.
fn address_field(
    ui: &mut Ui,
    width: f32,
    typed: &mut String,
    hint: &str,
    (label, tone): (&str, Tone),
    pal: &Pal,
) -> bool {
    let f = text_field(ui, typed, hint, width, pal);
    let enter = f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let at = f.rect.right_center() + vec2(26.0, -18.0);
    pill(ui, at, None, label, tone, pal).clicked() || enter
}

/// One line that says how something went. It takes the same room whatever it says.
fn status(ui: &mut Ui, mark: Mark, words: &str, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let c = pos2(r.left() + 10.0, r.center().y);
    let mut x = r.left() + 28.0;
    match mark {
        Mark::Busy => spinner(ui, c, 8.0, pal.text),
        Mark::Good => icon(ui.painter(), c, ICON_CHECK_CIRCLE, 20.0, GOOD),
        Mark::Bad => icon(ui.painter(), c, ICON_ERROR.outlined(), 20.0, pal.warn),
        _ => x = r.left(),
    }
    text(
        ui.painter(),
        pos2(x, r.center().y - 10.0),
        words,
        spec(
            regular(14.0),
            if mark == Mark::None {
                pal.sub
            } else {
                pal.text
            },
            r.right() - x,
            1,
            20.0,
        ),
    );
}

fn step_row(ui: &mut Ui, mark: Mark, n: usize, label: &str, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let c = pos2(r.left() + 12.0, r.center().y);
    match mark {
        Mark::Good => {
            ui.painter().circle_filled(c, 11.0, GOOD);
            icon(ui.painter(), c, ICON_CHECK, 16.0, Color32::WHITE);
        }
        Mark::Busy => spinner(ui, c, 10.0, pal.text),
        Mark::Bad => icon(ui.painter(), c, ICON_ERROR.outlined(), 24.0, pal.warn),
        _ => {
            let now = mark == Mark::Todo;
            let (back, ink) = if now {
                (pal.strong, pal.on_strong)
            } else {
                (pal.fill, pal.sub)
            };
            ui.painter().circle_filled(c, 11.0, back);
            ui.painter()
                .text(c, egui::Align2::CENTER_CENTER, n, medium(12.0), ink);
        }
    }
    let quiet = matches!(mark, Mark::Later);
    text(
        ui.painter(),
        pos2(r.left() + 36.0, r.center().y - 10.0),
        label,
        spec(
            if matches!(mark, Mark::Todo | Mark::Busy | Mark::Bad) {
                medium(14.0)
            } else {
                regular(14.0)
            },
            if quiet { pal.sub } else { pal.text },
            r.width() - 36.0,
            1,
            20.0,
        ),
    );
}

/// The last lines a program wrote.
fn tail(ui: &mut Ui, lines: &[String], least: usize, n: usize, pal: &Pal) {
    for line in last(lines, least, n) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        if let Some(l) = line {
            text(
                ui.painter(),
                r.min,
                l,
                spec(egui::FontId::monospace(12.0), pal.sub, r.width(), 1, 18.0),
            );
        }
    }
}

/// The last `n` lines, filled up to `least` with empty ones: that keeps the height while lines
/// come in, so nothing below them jumps.
fn last(lines: &[String], least: usize, n: usize) -> Vec<Option<&String>> {
    let shown = &lines[lines.len().saturating_sub(n)..];
    let rows = n.min(shown.len().max(least));
    (0..rows).map(|i| shown.get(i)).collect()
}

fn span(d: Duration) -> String {
    match d.as_secs() {
        s @ 0..60 => format!("{s} s"),
        s => format!("{} min {} s", s / 60, s % 60),
    }
}

fn past(t: Instant) -> String {
    let passed = t.elapsed();
    if passed < Duration::from_secs(3) {
        "just now".into()
    } else {
        format!("{} ago", span(passed))
    }
}

pub(super) fn card(ui: &mut Ui, pal: &Pal, id: &str, content: impl FnOnce(&mut Ui)) {
    ui.push_id(id, |ui| {
        egui::Frame::new()
            .fill(pal.card)
            .corner_radius(16)
            .inner_margin(24)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                content(ui)
            });
    });
}

fn heading(ui: &mut Ui, s: &str, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    text(
        ui.painter(),
        r.min,
        s,
        spec(medium(18.0), pal.text, r.width(), 1, 26.0),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(set: impl FnOnce(&mut Progress)) -> Progress {
        let mut p = Progress::default();
        set(&mut p);
        p
    }

    fn marks(done: usize, looking: bool, p: &Progress) -> [Mark; 5] {
        std::array::from_fn(|i| step_mark(i, done, looking, p))
    }

    #[test]
    fn one_step_at_a_time_is_to_do() {
        use Mark::*;
        let idle = Progress::default();
        assert_eq!(marks(0, true, &idle), [Busy, Busy, Busy, Later, Later]);
        assert_eq!(marks(0, false, &idle), [Todo, Later, Later, Later, Later]);
        assert_eq!(marks(2, false, &idle), [Good, Good, Todo, Later, Later]);
        assert_eq!(marks(3, false, &idle), [Good, Good, Good, Todo, Later]);
    }

    #[test]
    fn starting_the_server_shows_how_it_goes() {
        use Mark::*;
        let last = |p: &Progress| [step_mark(3, 3, false, p), step_mark(4, 3, false, p)];
        assert_eq!(last(&progress(|p| p.running = true)), [Busy, Later]);
        assert_eq!(last(&progress(|p| p.failed = true)), [Bad, Later]);
        assert_eq!(last(&progress(|p| p.finished = true)), [Good, Busy]);
        // Having read its messages doesn't mean it was started.
        let read = progress(|p| (p.finished, p.job) = (true, Task::Logs));
        assert_eq!(last(&read), [Todo, Later]);
    }

    #[test]
    fn every_trouble_with_docker_says_what_to_do() {
        let all = [
            Engine::Missing,
            Engine::NoCompose,
            Engine::Stopped,
            Engine::NotAllowed,
            Engine::NeedsRestart,
            Engine::Trouble("slow".into()),
        ];
        for (i, e) in all.iter().enumerate() {
            let (title, about) = next_step(e).unwrap();
            assert!(!title.is_empty() && !about.is_empty());
            assert_eq!(docker_steps(e), [0, 0, 1, 2, 2, 1][i], "{e:?}");
            for other in &all[..i] {
                assert_ne!(next_step(other), next_step(e));
                assert_ne!(still(other), still(e));
            }
        }
    }

    #[test]
    fn the_title_says_which_server_answers() {
        let idle = Progress::default();
        let says = |conn: &Conn, p: &Progress, backup| headline(conn, p, "http://a", backup);
        let up = Conn::Up("2.1".into());
        assert_eq!(says(&up, &idle, false), "Invidious 2.1 at http://a");
        assert!(says(&up, &idle, true)
            .starts_with("A backup server answers: Invidious 2.1 at http://a"));
        let down = Conn::Down("No answer".into());
        assert_eq!(
            says(&down, &idle, false),
            "Nothing is answering at http://a yet."
        );
        assert_eq!(
            says(&down, &progress(|p| p.running = true), false),
            "Preparing…"
        );
        let done = progress(|p| p.finished = true);
        assert_eq!(
            says(&down, &done, false),
            "Waiting for the server to answer…"
        );
        let other = Conn::Down("Something answers here, but it isn't Invidious.".into());
        assert!(says(&other, &done, false).starts_with("Something answers"));
    }

    #[test]
    fn a_backup_server_is_added_once() {
        let have = ["http://a".to_string()];
        assert_eq!(backup("  ", &have), Backup::Nothing);
        assert_eq!(backup("http://a/", &have), Backup::Nothing);
        assert_eq!(backup(" a ", &have), Backup::Nothing);
        assert_eq!(backup("https://b/", &have), Backup::Add("https://b".into()));
        assert_eq!(backup("ftp://b", &have), Backup::NoAddress);
    }

    #[test]
    fn a_growing_output_keeps_its_height() {
        let lines = ["a", "b", "c"].map(String::from);
        let shown = |have: usize, least, n| -> Vec<Option<&str>> {
            let l = last(&lines[..have], least, n);
            l.into_iter().map(|l| l.map(String::as_str)).collect()
        };
        assert_eq!(shown(3, 0, 2), [Some("b"), Some("c")]);
        assert_eq!(shown(1, 3, 3), [Some("a"), None, None]);
        assert_eq!(shown(0, 0, 12), []);
        assert_eq!(shown(3, 9, 2).len(), 2, "never more than there is room for");
    }

    #[test]
    fn waiting_times_are_short() {
        assert_eq!(span(Duration::from_millis(59_900)), "59 s");
        assert_eq!(span(Duration::from_secs(60)), "1 min 0 s");
        assert_eq!(span(Duration::from_secs(3725)), "62 min 5 s");
        assert_eq!(past(Instant::now()), "just now");
    }
}
