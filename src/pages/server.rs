//! The page that sets up the server.

use crate::api::*;
use crate::app::{note, text_field, App, Conn};
use crate::server::{Engine, Job as Task};
use crate::theme::*;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Color32, Key, Sense, Ui};
use egui_material_icons::icons::*;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    None,
    Good,
    Bad,
    Busy,
    Todo,
    Later,
}

const GOOD: Color32 = Color32::from_rgb(0x2b, 0xa6, 0x40);

impl App {
    pub(super) fn server_page(&mut self, ui: &mut Ui) {
        let up = match &self.server.conn {
            Conn::Up(v) => Some(v.clone()),
            _ => None,
        };
        let engine = self.server.helper.engine();
        let progress = self.server.helper.progress();
        // While this page is open it keeps looking by itself, so a finished step shows up
        // without pressing anything.
        let due = Duration::from_secs(4);
        if up.is_none() && !engine.ready() {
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
                    let (r, _) = ui.allocate_exact_size(vec2(width, 72.0), Sense::hover());
                    let c = pos2(r.left() + 28.0, r.top() + 28.0);
                    let (tint, ic) = if up.is_some() {
                        (Color32::from_rgb(0x1e, 0x8e, 0x3e), ICON_CHECK)
                    } else {
                        (pal.fill, ICON_DNS)
                    };
                    ui.painter().circle_filled(c, 28.0, tint);
                    icon(
                        ui.painter(),
                        c,
                        ic,
                        28.0,
                        if up.is_some() {
                            Color32::WHITE
                        } else {
                            pal.text
                        },
                    );
                    text(
                        ui.painter(),
                        r.min + vec2(76.0, 0.0),
                        if up.is_some() {
                            "Your video server is running"
                        } else {
                            "Start your video server"
                        },
                        spec(bold(24.0), pal.text, width - 80.0, 1, 32.0),
                    );
                    let (active_url, using_fallback) = app.api.active_server();
                    let sub = match (&up, &app.server.conn) {
                        (Some(v), _) if using_fallback => {
                            format!("Backup Invidious {v} at {active_url} (failover active)")
                        }
                        (Some(v), _) => format!("Invidious {v} at {active_url}"),
                        (_, Conn::Down(e)) if e.starts_with("Something") => e.clone(),
                        _ if progress.running => format!("{}…", progress.stage()),
                        _ if progress.finished => "Waiting for the server to answer…".into(),
                        _ => format!("Nothing is answering at {active_url} yet."),
                    };
                    text(
                        ui.painter(),
                        r.min + vec2(76.0, 34.0),
                        &sub,
                        spec(regular(14.0), pal.sub, width - 80.0, 1, 20.0),
                    );
                    ui.add_space(8.0);

                    if up.is_none() {
                        note(
                            ui,
                            "Videos, search and channels come from Invidious, a small server that runs only on this computer. The app keeps checking and opens by itself once the server answers.",
                            &pal,
                        );
                        ui.add_space(20.0);
                    }
                    card(ui, &pal, "helper", |ui| {
                        app.helper_card(ui, &engine, &progress, up.is_some())
                    });
                    ui.add_space(16.0);
                    card(ui, &pal, "address", |ui| {
                        heading(ui, "Already have a server?", &pal);
                        note(ui, "Type its address here.", &pal);
                        ui.add_space(12.0);
                        let w = ui.available_width();
                        let bw = pill_width(ui, false, "Connect");
                        let mut address = std::mem::take(&mut app.server.address);
                        let f = text_field(
                            ui,
                            &mut address,
                            crate::api::DEFAULT_SERVER,
                            w - bw - 12.0,
                            &pal,
                        );
                        let at = f.rect.right_center();
                        app.server.address = address;
                        let enter = f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if pill(
                            ui,
                            pos2(at.x + 26.0, at.y - 18.0),
                            None,
                            "Connect",
                            Tone::Strong,
                            &pal,
                        )
                        .clicked()
                            || enter
                        {
                            let a = app.server.address.clone();
                            app.use_server(&a);
                        }
                        ui.add_space(4.0);
                        app.tried_line(ui);
                    });
                    ui.add_space(16.0);
                    card(ui, &pal, "fallbacks", |ui| {
                        heading(ui, "Backup servers (failover)", &pal);
                        note(
                            ui,
                            "Optional backup Invidious addresses tried in order if your primary server is down or returns an error. Requests sent to remote backups leave your computer.",
                            &pal,
                        );
                        ui.add_space(12.0);
                        let list = app.store.data.settings.fallback_servers.clone();
                        let mut remove_i = None;
                        for (i, srv) in list.iter().enumerate() {
                            let (r, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 40.0),
                                Sense::hover(),
                            );
                            text(
                                ui.painter(),
                                r.min + vec2(0.0, 10.0),
                                &format!("{}. {srv}", i + 1),
                                spec(regular(14.0), pal.text, r.width() - 96.0, 1, 20.0),
                            );
                            let rw = pill_width(ui, false, "Remove");
                            if pill(
                                ui,
                                pos2(r.right() - rw, r.top() + 2.0),
                                None,
                                "Remove",
                                Tone::Plain,
                                &pal,
                            )
                            .clicked()
                            {
                                remove_i = Some(i);
                            }
                        }
                        if let Some(i) = remove_i {
                            app.store.data.settings.fallback_servers.remove(i);
                            app.store.touch();
                            app.api.set_servers(app.store.data.settings.all_servers());
                        }
                        ui.add_space(8.0);
                        let w = ui.available_width();
                        let bw = pill_width(ui, false, "Add backup");
                        let mut fb = std::mem::take(&mut app.server.fallback);
                        let f = text_field(
                            ui,
                            &mut fb,
                            "https://invidious.example.org",
                            (w - bw - 12.0).max(160.0),
                            &pal,
                        );
                        let at = f.rect.right_center();
                        app.server.fallback = fb;
                        let enter = f.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if pill(
                            ui,
                            pos2(at.x + 26.0, at.y - 18.0),
                            None,
                            "Add backup",
                            Tone::Soft,
                            &pal,
                        )
                        .clicked()
                            || enter
                        {
                            let raw = std::mem::take(&mut app.server.fallback);
                            let trimmed = raw.trim();
                            if !trimmed.is_empty() {
                                let clean = clean_address(trimmed);
                                if clean.is_empty() {
                                    app.toast("That doesn't look like a server address");
                                } else if !app
                                    .store
                                    .data
                                    .settings
                                    .fallback_servers
                                    .contains(&clean)
                                {
                                    app.store.data.settings.fallback_servers.push(clean);
                                    app.store.touch();
                                    app.api.set_servers(app.store.data.settings.all_servers());
                                    app.check_now();
                                }
                            }
                        }
                    });
                });
            });
        });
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
                let why = if e.starts_with("Something") {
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

    fn helper_card(
        &mut self,
        ui: &mut Ui,
        engine: &Engine,
        progress: &crate::server::Progress,
        up: bool,
    ) {
        let pal = self.pal;
        let ctx = ui.ctx().clone();
        let podman = matches!(engine, Engine::Ready(r) if !r.is_docker());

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
        // How many of the first three steps are behind us; they are all about Docker.
        let done = match engine {
            Engine::Checking | Engine::Missing | Engine::NoCompose => 0,
            Engine::Stopped | Engine::Trouble(_) => 1,
            Engine::NotAllowed | Engine::NeedsRestart => 2,
            Engine::Ready(_) => 3,
        };
        let waiting = progress.finished && progress.job == Task::Start;
        let steps = [
            if podman {
                "Podman is installed"
            } else {
                "Docker is installed"
            },
            if podman {
                "Podman is running"
            } else {
                "Docker is running"
            },
            "This app may use it",
            "The video server is downloaded and started",
            "The video server answers",
        ];
        for (i, label) in steps.iter().enumerate() {
            let mark = match (i, engine) {
                _ if i < done => Mark::Good,
                (0..=2, Engine::Checking) => Mark::Busy,
                (0..=2, _) if i == done => Mark::Todo,
                (3, Engine::Ready(_)) if waiting => Mark::Good,
                (3, Engine::Ready(_)) if progress.running => Mark::Busy,
                (3, Engine::Ready(_)) if progress.failed => Mark::Bad,
                (3, Engine::Ready(_)) => Mark::Todo,
                (4, _) if waiting => Mark::Busy,
                _ => Mark::Later,
            };
            step_row(ui, mark, i + 1, label, &pal);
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
        let (title, about) = match engine {
            Engine::Checking => (
                "Looking for Docker…",
                "This takes a moment.",
            ),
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
            Engine::Ready(_) => return,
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
            let still = match engine {
                Engine::Missing => "Docker isn't installed yet.",
                Engine::NoCompose => "The \"compose\" part isn't there yet.",
                Engine::Stopped => "Docker still isn't running.",
                Engine::NotAllowed => "Your user isn't on Docker's list yet.",
                Engine::NeedsRestart => "The restart is still needed.",
                _ => "Docker still isn't answering.",
            };
            let (mark, text) = if asked.is_some() {
                (Mark::Bad, format!("{still} Checked {}.", past(at)))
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
    fn start_step(&mut self, ui: &mut Ui, progress: &crate::server::Progress) {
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

    fn trouble(&mut self, ui: &mut Ui, progress: &crate::server::Progress) {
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

fn button(ui: &mut Ui, label: &str, tone: Tone, pal: &Pal) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    pill(ui, r.min, None, label, tone, pal).clicked()
}

/// One line that says how something went. It takes the same room whatever it says.
fn status(ui: &mut Ui, mark: Mark, words: &str, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let c = pos2(r.left() + 10.0, r.center().y);
    let mut x = r.left() + 28.0;
    match mark {
        Mark::Busy => spinner(ui, c, 8.0, pal.text),
        Mark::Good => icon(ui.painter(), c, ICON_CHECK_CIRCLE, 20.0, GOOD),
        Mark::Bad => icon(ui.painter(), c, ICON_ERROR.outlined(), 20.0, pal.red),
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
        Mark::Bad => icon(ui.painter(), c, ICON_ERROR.outlined(), 24.0, pal.red),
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
    // Keeps its height while lines come in, so nothing below it jumps.
    let shown = &lines[lines.len().saturating_sub(n)..];
    for i in 0..n.min(shown.len().max(least)) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
        if let Some(l) = shown.get(i) {
            text(
                ui.painter(),
                r.min,
                l,
                spec(egui::FontId::monospace(12.0), pal.sub, r.width(), 1, 18.0),
            );
        }
    }
}

fn span(d: Duration) -> String {
    match d.as_secs() {
        s @ 0..60 => format!("{s} s"),
        s => format!("{} min {} s", s / 60, s % 60),
    }
}

fn past(t: Instant) -> String {
    if t.elapsed() < Duration::from_secs(3) {
        "just now".into()
    } else {
        format!("{} ago", span(t.elapsed()))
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
