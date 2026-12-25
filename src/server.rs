//! Helps the person run Invidious on their own computer: writes its setup file and
//! starts or stops it with Docker (or Podman), only when they press the button.
//!
//! The proxy in HomeTube's settings doesn't reach this server: it asks YouTube by itself.

use crate::downloads::quiet;
use crate::locks::Mutex;
use crate::util::MayFail;
use eframe::egui::Context;
use std::collections::HashSet;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How to call Docker (or Podman) from here.
#[derive(Clone, Debug, PartialEq)]
pub struct Runner {
    program: &'static str,
    /// Joining the "docker" group only counts for logins made after it. Until then this tool
    /// opens a program with the group that the person already has.
    group_tool: Option<&'static str>,
}

/// How far the computer is with what the server needs.
#[derive(Clone, Debug, PartialEq)]
pub enum Engine {
    Checking,
    /// Neither Docker nor Podman is installed.
    Missing,
    /// Docker is there, its "compose" part isn't.
    NoCompose,
    Stopped,
    /// This user hasn't been given permission.
    NotAllowed,
    /// Permission was given, but only counts after the computer restarts.
    NeedsRestart,
    Trouble(String),
    Ready(Runner),
}

impl Engine {
    pub fn ready(&self) -> bool {
        matches!(self, Engine::Ready(_))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Job {
    #[default]
    Start,
    Stop,
    Logs,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Preparing,
    Downloading,
    Starting,
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub job: Job,
    pub running: bool,
    pub lines: Vec<String>,
    pub failed: bool,
    pub finished: bool,
    /// When the job began, then when it ended.
    pub since: Option<Instant>,
    downloaded: HashSet<String>,
    stage: Stage,
}

impl Progress {
    fn take(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let starts = |w: &[&str]| w.iter().any(|w| line.starts_with(w));
        let has = |w: &[&str]| w.iter().any(|w| line.contains(w));
        if starts(&["Container", "Network", "Volume"]) {
            self.stage = Stage::Starting;
        } else if has(&["Pull", "Download", "Extract", "Verifying"]) {
            self.stage = Stage::Downloading;
            // Layers say "Pull complete"; only a whole part says "Pulled".
            if line.ends_with("Pulled") {
                self.downloaded.insert(line.into());
            }
        }
        self.lines.push(line.into());
        let extra = self.lines.len().saturating_sub(200);
        self.lines.drain(..extra);
    }

    /// What is going on, in a few words.
    pub fn stage(&self) -> String {
        match (self.job, self.stage) {
            (Job::Stop, _) => "Stopping the server".into(),
            (Job::Logs, _) => "Reading the server's messages".into(),
            (_, Stage::Preparing) => "Preparing".into(),
            (_, Stage::Downloading) => {
                let n = (self.downloaded.len() + 1).min(3);
                format!("Downloading the server, part {n} of 3")
            }
            (_, Stage::Starting) => "Starting the server".into(),
        }
    }

    /// Why it failed, when the reason is a common one.
    pub fn reason(&self) -> Option<&'static str> {
        let all = self.lines.join("\n").to_lowercase();
        let has = |w: &[&str]| w.iter().any(|w| all.contains(w));
        if has(&["address already in use", "port is already allocated"]) {
            Some("Another program on this computer is already using port 28473. Close it, then try again.")
        } else if has(&["no space left"]) {
            Some("The disk is full. Free some space, then try again.")
        } else if has(&[
            "no such host",
            "i/o timeout",
            "tls handshake",
            "network is unreachable",
            "server misbehaving",
            "connection reset",
            "context deadline",
        ]) {
            Some("The download didn't get through. Check your internet connection, then try again. What was already downloaded is kept.")
        } else if has(&["cannot connect to the docker daemon", "permission denied"]) {
            Some("Docker stopped answering. Try again, or restart the computer.")
        } else {
            None
        }
    }
}

pub struct Helper {
    pub dir: PathBuf,
    engine: Arc<Mutex<Engine>>,
    progress: Arc<Mutex<Progress>>,
    looking: Arc<AtomicBool>,
    looked: Arc<Mutex<Option<Instant>>>,
}

/// The port on this computer, then the one inside Docker. See `api::DEFAULT_SERVER`.
const PORTS: &str = "127.0.0.1:28473:3000";
/// The same, as written before version 0.1.2.
const OLD_PORTS: &str = "127.0.0.1:3000:3000";

const COMPOSE: &str = r#"# Made by HomeTube. Runs Invidious on this computer only.
# Invidious asks YouTube from this computer's own address: HomeTube's proxy doesn't cover it.
name: hometube-invidious
services:
  invidious:
    image: quay.io/invidious/invidious:latest
    restart: unless-stopped
    ports:
      - "@PORTS@"
    environment:
      INVIDIOUS_CONFIG: |
        db:
          dbname: invidious
          user: kemal
          password: kemal
          host: invidious-db
          port: 5432
        check_tables: true
        invidious_companion:
          - private_url: "http://companion:8282/companion"
        invidious_companion_key: "@COMPANION@"
        hmac_key: "@HMAC@"
        registration_enabled: false
    healthcheck:
      test: wget -nv --tries=1 --spider http://127.0.0.1:3000/api/v1/stats || exit 1
      interval: 30s
      timeout: 5s
      retries: 2
    logging:
      options:
        max-size: "50M"
        max-file: "2"
    depends_on:
      invidious-db:
        condition: service_healthy

  companion:
    image: quay.io/invidious/invidious-companion:latest
    environment:
      - SERVER_SECRET_KEY=@COMPANION@
    restart: unless-stopped
    logging:
      options:
        max-size: "50M"
        max-file: "2"
    cap_drop:
      - ALL
    read_only: true
    volumes:
      - companioncache:/var/tmp/youtubei.js:rw
    security_opt:
      - no-new-privileges:true

  invidious-db:
    # One exact version, unlike the other two: it holds the data. Stay on 14, which is what wrote it.
    image: docker.io/library/postgres:14.25@sha256:c0e9c0e9bac7e4c1834b698217a03ee5c708de30d313c84a506972de0e24b059
    restart: unless-stopped
    volumes:
      - postgresdata:/var/lib/postgresql/data
    environment:
      POSTGRES_DB: invidious
      POSTGRES_USER: kemal
      POSTGRES_PASSWORD: kemal
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U $$POSTGRES_USER -d $$POSTGRES_DB"]
      interval: 5s
      timeout: 5s
      retries: 20

volumes:
  postgresdata:
  companioncache:
"#;

/// 16 letters and digits, different on every computer.
fn secret() -> String {
    const SET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    #[cfg(unix)]
    {
        let mut buf = [0u8; 16];
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            if f.read_exact(&mut buf).is_ok() {
                return buf
                    .into_iter()
                    .map(|b| SET[(b as usize) % SET.len()] as char)
                    .collect();
            }
        }
    }
    (0..16)
        .map(|_| {
            // Each RandomState is seeded by the operating system.
            let n = std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish();
            SET[(n % SET.len() as u64) as usize] as char
        })
        .collect()
}

pub fn compose_text() -> String {
    COMPOSE
        .replace("@PORTS@", PORTS)
        .replace("@COMPANION@", &secret())
        .replace("@HMAC@", &secret())
}

/// Writes one word so that every common shell reads it back unchanged.
fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.into()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

impl Runner {
    pub fn is_docker(&self) -> bool {
        self.program == "docker"
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = match self.group_tool {
            None => {
                let mut c = quiet(self.program);
                c.args(args);
                c
            }
            Some(tool) => {
                let line: Vec<String> = std::iter::once(&self.program)
                    .chain(args)
                    .map(|w| quoted(w))
                    .collect();
                let mut c = quiet(tool);
                c.args(["docker", "-c", &line.join(" ")]);
                c
            }
        };
        c.stdin(Stdio::null());
        // Whoever uses these for a project of their own would find that stopped or changed.
        for name in ["COMPOSE_FILE", "COMPOSE_PROJECT_NAME"] {
            c.env_remove(name);
        }
        c
    }

    /// Asks something short and returns the answer, or what went wrong.
    fn ask(&self, args: &[&str]) -> Result<String, String> {
        let mut c = self.command(args);
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "missing".to_string(),
            _ => e.to_string(),
        })?;
        let ended_well = wait(&mut child, Duration::from_secs(15));
        let (mut said, mut wrong) = (Vec::new(), Vec::new());
        if ended_well.is_some() {
            if let Some(mut p) = child.stdout.take() {
                p.read_to_end(&mut said)
                    .may_fail("what came until then is the answer");
            }
            if let Some(mut p) = child.stderr.take() {
                p.read_to_end(&mut wrong)
                    .may_fail("what came until then says enough");
            }
        }
        let clean = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
        match ended_well {
            None => Err("Docker took too long to answer.".into()),
            Some(true) => Ok(clean(&said)),
            Some(false) => Err(clean(&wrong)),
        }
    }
}

/// Waits for a program to end; stops it after `limit`. None when it had to be stopped.
fn wait(child: &mut Child, limit: Duration) -> Option<bool> {
    let end = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return Some(s.success()),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                child.kill().may_fail("it may have just ended by itself");
                child.wait().may_fail("its answer isn't used any more");
                return None;
            }
        }
    }
}

/// True when the system lists this user in the "docker" group.
fn listed_in_group() -> bool {
    let id = |args: &[&str]| {
        quiet("id")
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    let name = id(&["-un"]);
    !name.is_empty()
        && id(&["-nG", &name])
            .split_whitespace()
            .any(|g| g == "docker")
}

fn look() -> Engine {
    const VERSION: [&str; 3] = ["version", "--format", "{{.Server.Version}}"];
    let mut runner = Runner {
        program: "docker",
        group_tool: None,
    };
    match runner.ask(&VERSION) {
        Ok(_) => {}
        Err(e) if e == "missing" => {
            let podman = Runner {
                program: "podman",
                group_tool: None,
            };
            return match podman.ask(&["compose", "version"]) {
                Ok(_) => Engine::Ready(podman),
                Err(_) => Engine::Missing,
            };
        }
        Err(e) if e.to_lowercase().contains("permission denied") => {
            if !listed_in_group() {
                return Engine::NotAllowed;
            }
            let tool = ["sg", "newgrp"].into_iter().find(|tool| {
                let r = Runner {
                    program: "docker",
                    group_tool: Some(tool),
                };
                // A tool that ignored our words also ends well, but without an answer.
                r.ask(&VERSION).is_ok_and(|v| !v.is_empty())
            });
            match tool {
                Some(t) => runner.group_tool = Some(t),
                None => return Engine::NeedsRestart,
            }
        }
        Err(e) if e.contains("too long") => return Engine::Trouble(e),
        Err(_) => return Engine::Stopped,
    }
    match runner.ask(&["compose", "version"]) {
        Ok(_) => Engine::Ready(runner),
        Err(_) => Engine::NoCompose,
    }
}

/// The command that gets past what is missing now, on this kind of Linux.
pub fn next_command(engine: &Engine) -> Option<&'static str> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    match engine {
        Engine::Stopped => return Some("sudo systemctl enable --now docker"),
        Engine::Trouble(_) => return Some("sudo systemctl restart docker"),
        Engine::NotAllowed => return Some("sudo usermod -aG docker $USER"),
        Engine::Missing | Engine::NoCompose => {}
        _ => return None,
    }
    let os = std::fs::read_to_string("/etc/os-release")
        .unwrap_or_default()
        .to_lowercase();
    let family = |names: &[&str]| {
        os.lines()
            .filter(|l| l.starts_with("id=") || l.starts_with("id_like="))
            .any(|l| names.iter().any(|n| l.contains(n)))
    };
    if family(&["arch"]) {
        Some("sudo pacman -S --needed docker docker-compose")
    } else if family(&["ubuntu"]) {
        Some("sudo apt install docker.io docker-compose-v2")
    } else if family(&["debian"]) {
        Some("sudo apt install docker.io docker-compose")
    } else if family(&["fedora", "rhel"]) {
        Some("sudo dnf install moby-engine docker-compose")
    } else if family(&["suse"]) {
        Some("sudo zypper install docker docker-compose")
    } else {
        None
    }
}

/// True when a server was set up for this library before, by the installer for example.
pub fn set_up_in(data_dir: &Path) -> bool {
    data_dir.join("invidious/docker-compose.yml").exists()
}

impl Helper {
    pub fn new(data_dir: &Path) -> Self {
        let dir = data_dir.join("invidious");
        // It holds the server's keys, and older versions let everybody on the computer read it.
        let file = dir.join("docker-compose.yml");
        if file.exists() {
            crate::util::restrict_private_file(&file);
        }
        Self {
            dir,
            engine: Arc::new(Mutex::new(Engine::Checking)),
            progress: Arc::default(),
            looking: Arc::default(),
            looked: Arc::default(),
        }
    }

    pub fn engine(&self) -> Engine {
        self.engine.lock().clone()
    }

    pub fn progress(&self) -> Progress {
        self.progress.lock().clone()
    }

    /// Clears what the last job said.
    pub fn settle(&self) {
        let mut p = self.progress.lock();
        if !p.running {
            *p = Progress::default();
        }
    }

    /// When the last look at Docker ended.
    pub fn looked(&self) -> Option<Instant> {
        *self.looked.lock()
    }

    /// Pretends the computer is at some step, for checking how the page looks there.
    pub fn pretend(&self, name: &str) {
        *self.engine.lock() = match name {
            "missing" => Engine::Missing,
            "compose" => Engine::NoCompose,
            "stopped" => Engine::Stopped,
            "notallowed" => Engine::NotAllowed,
            "restart" => Engine::NeedsRestart,
            _ => Engine::Ready(Runner {
                program: "docker",
                group_tool: None,
            }),
        };
        *self.looked.lock() = Some(Instant::now());
        // Holds off real looks, which would replace it.
        self.looking.store(true, Ordering::SeqCst);
        let mut p = self.progress.lock();
        p.since = Some(Instant::now());
        match name {
            "downloading" => {
                p.running = true;
                for l in [
                    "Image quay.io/invidious/invidious-companion:latest Pulled",
                    "Image quay.io/invidious/invidious:latest Pulling",
                    "4f4fb700ef54 Downloading 31.2MB / 84.6MB",
                ] {
                    p.take(l);
                }
            }
            "waiting" => p.finished = true,
            "failed" => {
                p.failed = true;
                p.take("Error response from daemon: Bind for 127.0.0.1:28473 failed: port is already allocated");
            }
            _ => {}
        }
    }

    /// Looks for Docker or Podman without changing anything.
    pub fn check(&self, ctx: &Context) {
        if self.looking.swap(true, Ordering::SeqCst) {
            return;
        }
        let (slot, ctx) = (self.engine.clone(), ctx.clone());
        let (looking, looked) = (self.looking.clone(), self.looked.clone());
        std::thread::spawn(move || {
            let found = look();
            *slot.lock() = found;
            *looked.lock() = Some(Instant::now());
            looking.store(false, Ordering::SeqCst);
            crate::windows::wake(&ctx);
        });
    }

    /// True when this app has set up a server here before.
    pub fn set_up(&self) -> bool {
        self.dir.join("docker-compose.yml").exists()
    }

    pub fn write_files(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let file = self.dir.join("docker-compose.yml");
        // Keep an existing file: its keys belong to the server that is already set up.
        // An empty one is left over from a full disk.
        if std::fs::metadata(&file).map_or(true, |m| m.len() == 0) {
            return crate::vault::write_whole(&file, compose_text().as_bytes());
        }
        let text = std::fs::read_to_string(&file)?;
        if text.contains(OLD_PORTS) {
            // Written beside it first, so that the keys can't get lost halfway.
            let new = self.dir.join("docker-compose.yml.new");
            crate::util::write_private_file(&new, text.replace(OLD_PORTS, PORTS))?;
            std::fs::rename(new, &file)?;
        }
        crate::util::restrict_private_file(&file);
        Ok(())
    }

    /// True when the server set up here answers at `api::DEFAULT_SERVER`.
    pub fn on_new_port(&self) -> bool {
        std::fs::read_to_string(self.dir.join("docker-compose.yml"))
            .is_ok_and(|t| t.contains(PORTS))
    }

    pub fn start(&self, ctx: &Context) {
        if let Err(e) = self.write_files() {
            *self.progress.lock() = Progress {
                lines: vec![format!("The setup file couldn't be saved: {e}")],
                failed: true,
                ..Default::default()
            };
            return;
        }
        let docker = matches!(self.engine(), Engine::Ready(r) if r.is_docker());
        if docker {
            // One line per piece of news, which is what `Progress` reads.
            self.run(
                ctx,
                Job::Start,
                &["compose", "--progress", "plain", "up", "-d"],
            );
        } else {
            self.run(ctx, Job::Start, &["compose", "up", "-d"]);
        }
    }

    pub fn stop(&self, ctx: &Context) {
        self.run(ctx, Job::Stop, &["compose", "stop"]);
    }

    /// Fetches the last things the server itself wrote.
    pub fn logs(&self, ctx: &Context) {
        self.run(
            ctx,
            Job::Logs,
            &["compose", "logs", "--no-color", "--tail", "12", "invidious"],
        );
    }

    fn run(&self, ctx: &Context, job: Job, args: &'static [&'static str]) {
        let Engine::Ready(runner) = self.engine() else {
            return;
        };
        {
            let mut p = self.progress.lock();
            if p.running {
                return;
            }
            *p = Progress {
                job,
                running: true,
                since: Some(Instant::now()),
                ..Default::default()
            };
        }
        let (slot, ctx, dir) = (self.progress.clone(), ctx.clone(), self.dir.clone());
        let engine = self.engine.clone();
        std::thread::spawn(move || {
            let mut c = runner.command(args);
            c.current_dir(dir).stderr(Stdio::piped());
            c.stdout(if job == Job::Logs {
                Stdio::piped()
            } else {
                Stdio::null()
            });
            let ok = match c.spawn() {
                Ok(mut child) => {
                    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
                        child.stderr.take().map(|p| Box::new(p) as _),
                        child.stdout.take().map(|p| Box::new(p) as _),
                    ];
                    for pipe in pipes.into_iter().flatten() {
                        // Odd bytes in a line must not end the reading.
                        for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
                            slot.lock().take(&String::from_utf8_lossy(&line));
                            crate::windows::wake(&ctx);
                        }
                    }
                    child.wait().is_ok_and(|s| s.success())
                }
                Err(e) => {
                    slot.lock().lines.push(e.to_string());
                    false
                }
            };
            if !ok {
                // Docker itself may have gone away; then the page goes back to that step.
                let found = look();
                *engine.lock() = found;
            }
            {
                let mut p = slot.lock();
                p.running = false;
                p.failed = !ok;
                p.finished = ok;
                p.since = Some(Instant::now());
            }
            crate::windows::wake(&ctx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_project_of_the_person_is_left_alone() {
        for group_tool in [None, Some("sg")] {
            let docker = Runner {
                program: "docker",
                group_tool,
            };
            let c = docker.command(&["compose", "stop"]);
            for name in ["COMPOSE_FILE", "COMPOSE_PROJECT_NAME"] {
                assert!(c.get_envs().any(|e| e == (name.as_ref(), None)), "{name}");
            }
        }
    }

    #[test]
    fn an_empty_setup_file_is_written_again_and_a_full_one_kept() {
        let root = std::env::temp_dir().join(format!("hometube-empty-{}", crate::util::now_ms()));
        let h = Helper::new(&root);
        std::fs::create_dir_all(&h.dir).unwrap();
        let file = h.dir.join("docker-compose.yml");
        std::fs::write(&file, "").unwrap();
        h.write_files().unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("invidious_companion_key"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        h.write_files().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn setup_file_has_matching_keys() {
        let t = compose_text();
        assert!(!["@PORTS@", "@COMPANION@", "@HMAC@"]
            .iter()
            .any(|p| t.contains(p)));
        let key = t
            .split("invidious_companion_key: \"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap();
        assert_eq!(key.len(), 16);
        assert!(t.contains(&format!("SERVER_SECRET_KEY={key}")));
        assert_ne!(compose_text(), t);
        assert!(t.contains("HomeTube's proxy doesn't cover it"));
    }

    #[test]
    fn an_older_setup_moves_and_keeps_its_keys() {
        let root = std::env::temp_dir().join(format!("hometube-port-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let h = Helper::new(&root);
        assert!(!h.on_new_port());
        let now = compose_text();
        assert!(crate::api::DEFAULT_SERVER.ends_with(PORTS.trim_end_matches(":3000")));
        std::fs::create_dir_all(&h.dir).unwrap();
        let file = h.dir.join("docker-compose.yml");
        std::fs::write(&file, now.replace(PORTS, OLD_PORTS)).unwrap();
        assert!(!h.on_new_port());
        for _ in 0..2 {
            h.write_files().unwrap();
            assert!(h.on_new_port());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), now);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_database_has_a_fixed_version() {
        let t = compose_text();
        let images: Vec<_> = t
            .lines()
            .filter_map(|l| l.trim().strip_prefix("image: "))
            .collect();
        assert_eq!(
            images[..2],
            [
                "quay.io/invidious/invidious:latest",
                "quay.io/invidious/invidious-companion:latest"
            ]
        );
        assert_eq!(images.len(), 3);
        // Another number before the dot couldn't read the database that people already have.
        let exact = images[2]
            .strip_prefix("docker.io/library/postgres:14.")
            .expect("version 14, down to the number after the dot");
        let (minor, digest) = exact.split_once("@sha256:").unwrap();
        assert!(minor.parse::<u32>().is_ok());
        assert!(digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()));
        // The names under which Docker finds the database again.
        assert!(t.contains("\nname: hometube-invidious\n"));
        assert!(t.contains("      - postgresdata:/var/lib/postgresql/data\n"));
    }

    #[test]
    fn a_server_that_is_set_up_already_stays_as_it_is() {
        let root = std::env::temp_dir().join(format!("hometube-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let h = Helper::new(&root);
        std::fs::create_dir_all(&h.dir).unwrap();
        // As written before the database had a fixed version.
        let mut old = String::new();
        for line in compose_text().lines() {
            match line.split_once("postgres:14") {
                Some((before, _)) => old += &format!("{before}postgres:14\n"),
                None => old += &format!("{line}\n"),
            }
        }
        assert!(old.contains("image: docker.io/library/postgres:14\n"));
        let file = h.dir.join("docker-compose.yml");
        std::fs::write(&file, &old).unwrap();
        h.write_files().unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), old);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_the_servers_keys() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("hometube-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let file = root.join("invidious/docker-compose.yml");
        let mode = || std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        Helper::new(&root).write_files().unwrap();
        assert_eq!(mode(), 0o600);
        // As an older version left it: put right as soon as the app opens, not only at Start.
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let text = std::fs::read(&file).unwrap();
        Helper::new(&root);
        assert_eq!(mode(), 0o600);
        assert_eq!(std::fs::read(&file).unwrap(), text);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn words_survive_the_shell() {
        let r = Runner {
            program: "echo",
            group_tool: Some("sg"),
        };
        let c = r.command(&["{{.Server.Version}}", "it's", "up"]);
        let args: Vec<_> = c
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            ["docker", "-c", r"echo '{{.Server.Version}}' 'it'\''s' up"]
        );
    }

    #[test]
    fn progress_says_where_it_is() {
        let mut p = Progress::default();
        assert_eq!(p.stage(), "Preparing");
        p.take(" Image quay.io/invidious/invidious:latest Pulling ");
        p.take(" 1f2e3d Downloading 3MB");
        assert_eq!(p.stage(), "Downloading the server, part 1 of 3");
        p.take(" Image quay.io/invidious/invidious:latest Pulled ");
        assert_eq!(p.stage(), "Downloading the server, part 2 of 3");
        p.take(" Container hometube-invidious-companion-1 Creating ");
        assert_eq!(p.stage(), "Starting the server");
        p.take("Bind for 127.0.0.1:28473 failed: port is already allocated");
        assert!(p.reason().unwrap().contains("port 28473"));
    }
}
