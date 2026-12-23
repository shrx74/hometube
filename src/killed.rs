//! Kills HomeTube's saving at random moments, two hundred times and more, and looks whether
//! everything is still there. It takes a while and many processors, so it isn't part of the
//! ordinary tests:
//!
//! ```bash
//! cargo test --locked killed::saved_things_survive_a_kill -- --ignored --nocapture
//! ```
//!
//! "Saved" is what `Store` calls saved: without a password the change went into the database,
//! with one the encrypted file that has it was written. It is about the program being killed.
//! What a power cut does is not tried here.

use crate::store::{Store, Sub};
use crate::vault::{self, Key};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const PASSWORD: &str = "a password";

/// What is killed, and what is found afterwards.
#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    Open,
    Locked,
    /// While a password is set and removed again and again.
    Changing,
}

fn key(how: How, dir: &Path) -> Option<Key> {
    match how {
        How::Open => None,
        How::Locked => Some(Arc::new(zeroize::Zeroizing::new([7; 32]))),
        How::Changing => {
            vault::is_locked(dir).then(|| vault::unlock(dir, PASSWORD).expect("the password"))
        }
    }
}

fn say(what: &str, n: usize) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{what} {n}")
        .and_then(|_| out.flush())
        .unwrap();
}

/// Changes the library in several ways that all have the number `n` in them.
fn change(s: &mut Store, n: usize) {
    // The last program may have been killed half-way through this very number.
    if !s.is_sub(&format!("UC{n}")) {
        s.toggle_sub(Sub {
            id: format!("UC{n}"),
            name: format!("Channel {n:06}"),
            avatar: String::new(),
        });
    }
    let v = crate::api::Video {
        id: format!("v{n:010}"),
        title: format!("Video {n}"),
        ..Default::default()
    };
    s.saw(&v, n as f64);
    if !s.data.later.iter().any(|l| l.id == v.id) {
        s.toggle_later(&v);
    }
    s.data.settings.quality = n as i64;
    s.touch();
    if n.is_multiple_of(25) {
        // Everything deleted and written again, as when a backup is restored.
        let all = s.data.clone();
        s.replace_all(all).unwrap();
    }
}

/// The program that is killed. Started by the test below.
#[test]
#[ignore = "is started by the test that kills it"]
fn victim() {
    let Some(dir) = std::env::var_os("KILL_DIR").map(PathBuf::from) else {
        return;
    };
    let how = match std::env::var("KILL_HOW").as_deref() {
        Ok("Open") => How::Open,
        Ok("Locked") => How::Locked,
        _ => How::Changing,
    };
    let mut s = Store::open(&dir, false, key(how, &dir));
    assert!(!s.unsaved());
    // Written last of all, so everything before it is complete.
    let first = s.data.later.len() + 1;
    say("ready", 0);
    for n in first.. {
        say("begin", n);
        change(&mut s, n);
        assert!(s.flushed());
        say("saved", n);
        if how == How::Changing {
            if s.has_password() {
                s.remove_password().unwrap();
            } else {
                let new = vault::prepare(&dir, PASSWORD, &Default::default()).unwrap();
                s.set_password(new).unwrap();
            }
        }
    }
}

/// Everything up to `saved`, in every place it was put, and nothing damaged.
fn look(dir: &Path, how: How, saved: usize) -> Result<usize, String> {
    let s = Store::open(dir, false, key(how, dir));
    if let Some(why) = s.closed() {
        return Err(format!("the library can't be used: {why:?}"));
    }
    let d = &s.data;
    let has = d.subs.len();
    if has < saved {
        return Err(format!("{saved} were saved, {has} are there"));
    }
    for n in 1..=saved {
        let (channel, video) = (format!("UC{n}"), format!("v{n:010}"));
        let seen = d.history.iter().find(|h| h.video.id == video);
        if !d.subs.iter().any(|x| x.id == channel)
            || !d.later.iter().any(|v| v.id == video)
            || seen.is_none_or(|h| h.pos != n as f64)
        {
            return Err(format!("number {n} of {saved} is missing"));
        }
    }
    if saved > 0 && d.settings.quality < saved as i64 {
        return Err(format!("the settings are from {}", d.settings.quality));
    }
    let left = dir.join("library.db").exists();
    if how == How::Changing && vault::is_locked(dir) && left {
        return Err("a readable library is left".into());
    }
    Ok(has)
}

/// One start, one kill. Returns the last number that was saved, and whether another was on its
/// way.
fn kill_once(dir: &Path, how: How, after: Duration) -> (usize, bool) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["killed::victim", "--exact", "--ignored", "--nocapture"])
        .env("KILL_DIR", dir)
        .env("KILL_HOW", format!("{how:?}"))
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let out = BufReader::new(child.stdout.take().unwrap());
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let (mut begun, mut saved) = (0, 0);
        for line in out.lines().map_while(Result::ok) {
            // The first one may stand behind what the test program says itself.
            let mut words = line.rsplit(' ');
            let n: usize = words.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            match words.next() {
                Some("ready") => drop(tx.send(())),
                Some("begin") => begun = n,
                Some("saved") => saved = n,
                _ => {}
            }
        }
        (begun, saved)
    });
    rx.recv_timeout(Duration::from_secs(60))
        .expect("the program didn't start");
    std::thread::sleep(after);
    assert!(child.try_wait().unwrap().is_none(), "it ended by itself");
    // On Linux and macOS this is SIGKILL.
    child.kill().unwrap();
    child.wait().unwrap();
    let (begun, saved) = reader.join().unwrap();
    (saved, begun > saved)
}

#[test]
#[ignore = "takes many processors for a while"]
fn saved_things_survive_a_kill() {
    let began = Instant::now();
    // Side by side, each with libraries of its own.
    let parts = [
        [How::Open; 4].as_slice(),
        &[How::Locked; 4],
        &[How::Changing; 2],
    ]
    .concat();
    let workers: Vec<_> = parts
        .into_iter()
        .enumerate()
        .map(|(part, how)| {
            std::thread::spawn(move || {
                let mut dice = crate::util::now_ms() as u64 ^ ((part as u64 + 1) * 0x9E37_79B9);
                let mut roll = |most: u64| {
                    dice ^= dice << 13;
                    dice ^= dice >> 7;
                    dice ^= dice << 17;
                    dice % most
                };
                let (mut during, mut bad, mut sum) = (0, Vec::new(), 0);
                let mut dir = PathBuf::new();
                for round in 0..25 {
                    // The next kills hit the same library, until it has been through a few.
                    if round % 5 == 0 {
                        let _ = std::fs::remove_dir_all(&dir);
                        let name = format!("hometube-kill-{part}-{round}-{}", std::process::id());
                        dir = std::env::temp_dir().join(name);
                        std::fs::create_dir_all(&dir).unwrap();
                    }
                    let after = Duration::from_micros(roll(250_000));
                    let (saved, busy) = kill_once(&dir, how, after);
                    during += usize::from(busy);
                    sum += saved;
                    if let Err(e) = look(&dir, how, saved) {
                        bad.push(format!("{how:?}, part {part}, round {round}: {e}"));
                        // The next round begins with a library that isn't spoilt yet.
                        let _ = std::fs::remove_dir_all(&dir);
                        std::fs::create_dir_all(&dir).unwrap();
                    }
                }
                let _ = std::fs::remove_dir_all(&dir);
                (how, during, sum, bad)
            })
        })
        .collect();
    let mut all = Vec::new();
    for how in [How::Open, How::Locked, How::Changing] {
        all.push((how, 0, 0, 0, 0));
    }
    let mut bad = Vec::new();
    for w in workers {
        let (how, during, sum, wrong) = w.join().unwrap();
        let line = all.iter_mut().find(|l| l.0 == how).unwrap();
        line.1 += 25;
        line.2 += during;
        line.3 += sum;
        line.4 += wrong.len();
        bad.extend(wrong);
    }
    for (how, kills, during, sum, wrong) in all {
        println!("{how:?}: {kills} kills, {during} of them during a save, {sum} saved changes looked for, {wrong} losses");
    }
    println!("{:.0} s", began.elapsed().as_secs_f64());
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
