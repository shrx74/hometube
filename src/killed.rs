//! Kills HomeTube more than two hundred times while it is saving into a library of some
//! megabytes, and looks whether everything is still there. It takes a while and many processors, so it isn't part of the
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
use std::sync::{mpsc, Arc, Mutex};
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

fn video(id: String) -> crate::api::Video {
    crate::api::Video {
        title: format!("Video {id}"),
        desc: "What it is about. ".repeat(11),
        id,
        length: 1_000_000,
        ..Default::default()
    }
}

/// A library that takes a while to write. What the test adds has other names.
fn big(dir: &Path, key: Option<Key>) {
    let mut s = Store::open(dir, false, key);
    let list = s.new_list("Long", None);
    for n in 0..3000 {
        let v = video(format!("old{n:08}"));
        // It holds 3000 at most, and what is added has to fit in.
        if n < 2000 {
            s.saw(&v, 5.0);
        }
        s.data.later.push(v.clone());
        let l = s.data.lists.iter_mut().find(|l| l.id == list).unwrap();
        l.videos.push(v);
    }
    let all = s.data.clone();
    s.replace_all(all).unwrap();
    assert!(s.flushed());
}

/// How many changes of this test are in the library.
fn count(s: &Store) -> usize {
    s.data
        .later
        .iter()
        .filter(|v| v.id.starts_with("new"))
        .count()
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
    let v = video(format!("new{n:08}"));
    s.saw(&v, n as f64);
    s.data.settings.quality = n as i64;
    s.touch();
    if n.is_multiple_of(4) {
        // Everything deleted and written again, as when a backup is restored.
        let all = s.data.clone();
        s.replace_all(all).unwrap();
    }
    if !s.data.later.iter().any(|l| l.id == v.id) {
        s.toggle_later(&v);
    }
}

/// The program that is killed. Started by the test below. It says what it begins and when that
/// is done.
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
    assert!(s.closed().is_none());
    // Written last of all, so everything before it is complete.
    let first = count(&s) + 1;
    for n in first.. {
        if how == How::Changing {
            let new = (!s.has_password())
                .then(|| vault::prepare(&dir, PASSWORD, &Default::default()).unwrap());
            say("begin-password", n);
            match new {
                Some(new) => s.set_password(new).unwrap(),
                None => s.remove_password().unwrap(),
            }
            say("done-password", n);
        }
        // With a password nothing is written before it is asked for.
        if how == How::Open {
            say("begin", n);
            change(&mut s, n);
        } else {
            change(&mut s, n);
            say("begin", n);
        }
        assert!(s.flushed());
        say("saved", n);
    }
}

/// Everything up to `saved`, in every place it was put, and nothing damaged.
fn look(dir: &Path, how: How, saved: usize) -> Result<usize, String> {
    let s = Store::open(dir, false, key(how, dir));
    if let Some(why) = s.closed() {
        return Err(format!("the library can't be used: {why:?}"));
    }
    let d = &s.data;
    let has = count(&s);
    if has < saved {
        return Err(format!("{saved} were saved, {has} are there"));
    }
    for n in 1..=saved {
        let (channel, video) = (format!("UC{n}"), format!("new{n:08}"));
        let seen = d.history.iter().find(|h| h.video.id == video);
        let missing = [
            ("subscriptions", !d.subs.iter().any(|x| x.id == channel)),
            ("watch later", !d.later.iter().any(|v| v.id == video)),
            ("history", seen.is_none_or(|h| h.pos != n as f64)),
        ];
        if let Some((place, _)) = missing.iter().find(|m| m.1) {
            return Err(format!("number {n} of {saved} is missing in {place}"));
        }
    }
    if saved > 0 && d.settings.quality < saved as i64 {
        return Err(format!("the settings are from {}", d.settings.quality));
    }
    if d.lists.first().is_none_or(|l| l.videos.len() != 3000) {
        return Err("the long list isn't whole".into());
    }
    let left = ["library.db", "library.db-journal", "library.db-wal"];
    if vault::is_locked(dir) && left.iter().any(|f| dir.join(f).exists()) {
        return Err("a readable library is left".into());
    }
    Ok(has)
}

/// What the program was doing when it was killed.
#[derive(Default)]
struct Killed {
    saved: usize,
    saving: bool,
    password: bool,
    /// It was changing a file of the library at that moment.
    writing: bool,
}

/// Sizes and times of the files, to notice when they are being written.
fn files(dir: &Path) -> Vec<(std::ffi::OsString, u64, std::time::SystemTime)> {
    let mut all: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((e.file_name(), m.len(), m.modified().ok()?))
        })
        .collect();
    all.sort();
    all
}

/// One start, one kill, which is meant to hit a save: some time after one began, or, when
/// `aimed`, right after the first file changed.
fn kill_once(dir: &Path, how: How, aimed: bool, mut roll: impl FnMut(u64) -> u64) -> Killed {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["killed::victim", "--exact", "--ignored", "--nocapture"])
        .env("KILL_DIR", dir)
        .env("KILL_HOW", format!("{how:?}"))
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let out = BufReader::new(child.stdout.take().unwrap());
    let state = Arc::new(Mutex::new(Killed::default()));
    let (tx, rx) = mpsc::channel();
    let known = state.clone();
    let reader = std::thread::spawn(move || {
        for line in out.lines().map_while(Result::ok) {
            // The first one may stand behind what the test program says itself.
            let mut words = line.rsplit(' ');
            let n: usize = words.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            let what = words.next().unwrap_or_default();
            let mut k = known.lock().unwrap();
            match what {
                "begin" | "begin-password" => {
                    k.saving = true;
                    k.password = what == "begin-password";
                    let _ = tx.send((k.password, Instant::now()));
                }
                "saved" | "done-password" => {
                    k.saving = false;
                    if what == "saved" {
                        k.saved = n;
                    }
                    let _ = tx.send((k.password, Instant::now()));
                }
                _ => {}
            }
        }
    });
    let next = || {
        rx.recv_timeout(Duration::from_secs(60))
            .expect("the program stopped by itself")
    };
    // How long a save takes is measured with the first ones.
    let mut took = [Duration::ZERO; 2];
    for _ in 0..1 + roll(3) {
        let (password, began) = next();
        took[usize::from(password)] = next().1 - began;
    }
    let (password, _) = next();
    let long = match took[usize::from(password)] {
        Duration::ZERO => took[usize::from(!password)],
        t => t,
    };
    let mut writing = false;
    if aimed {
        let before = files(dir);
        let until = Instant::now() + Duration::from_secs(2);
        while !writing && Instant::now() < until {
            writing = files(dir) != before;
        }
        std::thread::sleep(Duration::from_micros(roll(1000)));
    } else {
        std::thread::sleep(Duration::from_micros(roll(long.as_micros() as u64 + 1)));
    }
    assert!(child.try_wait().unwrap().is_none(), "it ended by itself");
    // On Linux and macOS this is SIGKILL.
    child.kill().unwrap();
    child.wait().unwrap();
    reader.join().unwrap();
    let mut k = std::mem::take(&mut *state.lock().unwrap());
    k.writing = writing && k.saving;
    k
}

/// What one kind of killing came to.
#[derive(Default)]
struct Sum {
    kills: usize,
    saving: usize,
    password: usize,
    writing: usize,
    checked: usize,
    bad: Vec<String>,
}

fn copy(from: &Path, to: &Path) {
    let _ = std::fs::remove_dir_all(to);
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        if e.path().is_file() {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

#[test]
#[ignore = "takes many processors for a while"]
fn saved_things_survive_a_kill() {
    let began = Instant::now();
    let name = format!("hometube-kill-{}", std::process::id());
    let base = std::env::temp_dir().join(name);
    big(&base.join("Open"), None);
    big(&base.join("Locked"), key(How::Locked, &base));
    for e in ["Open/library.db", "Locked/library.vault"] {
        let size = base.join(e).metadata().unwrap().len();
        println!("{e}: {:.1} MB", size as f64 / 1e6);
    }
    // Side by side, each with libraries of its own.
    let workers: Vec<_> = [How::Open, How::Locked, How::Changing]
        .repeat(4)
        .into_iter()
        .enumerate()
        .map(|(part, how)| {
            let base = base.clone();
            std::thread::spawn(move || {
                let mut dice = crate::util::now_ms() as u64 ^ ((part as u64 + 1) * 0x9E37_79B9);
                let mut roll = |most: u64| {
                    dice ^= dice << 13;
                    dice ^= dice >> 7;
                    dice ^= dice << 17;
                    dice % most
                };
                let from = base.join(if how == How::Locked { "Locked" } else { "Open" });
                let dir = base.join(format!("part-{part}"));
                let mut sum = Sum::default();
                // Only those that hit a save count for the number.
                while sum.saving < 25 && sum.kills < 100 {
                    // The next kills hit the same library, until it has been through a few.
                    if sum.kills.is_multiple_of(5) {
                        copy(&from, &dir);
                    }
                    let k = kill_once(&dir, how, sum.kills % 2 == 1, &mut roll);
                    sum.kills += 1;
                    sum.saving += usize::from(k.saving);
                    sum.password += usize::from(k.saving && k.password);
                    sum.writing += usize::from(k.writing);
                    sum.checked += k.saved;
                    if let Err(e) = look(&dir, how, k.saved) {
                        sum.bad
                            .push(format!("{how:?}, part {part}, kill {}: {e}", sum.kills));
                        // The next round begins with a library that isn't spoilt yet.
                        copy(&from, &dir);
                    }
                }
                (how, sum)
            })
        })
        .collect();
    let done: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
    let mut bad = Vec::new();
    let mut saving = 0;
    for how in [How::Open, How::Locked, How::Changing] {
        let mine = || done.iter().filter(|d| d.0 == how).map(|d| &d.1);
        let add = |f: fn(&Sum) -> usize| mine().map(f).sum::<usize>();
        println!(
            "{how:?}: {} kills, {} during a save ({} of them of the password, {} seen writing), {} saved changes looked for, {} losses",
            add(|s| s.kills),
            add(|s| s.saving),
            add(|s| s.password),
            add(|s| s.writing),
            add(|s| s.checked),
            add(|s| s.bad.len()),
        );
        saving += add(|s| s.saving);
        bad.extend(mine().flat_map(|s| s.bad.clone()));
    }
    println!(
        "{saving} during a save, {:.0} s",
        began.elapsed().as_secs_f64()
    );
    let _ = std::fs::remove_dir_all(&base);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(saving >= 200, "too few hit a save");
}
