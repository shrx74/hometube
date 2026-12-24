//! One window: starting HomeTube again, or opening a link with it, hands that to the window that
//! is there already. The two talk over this computer's own network address, and a secret that only
//! this user can read keeps everybody else out.
//!
//! Finding each other takes a moment after a start, so there is also a lock: whoever has it is the
//! window that others look for. The system gives it back when a program ends, also after a crash.

use crate::locks::Mutex;
use crate::util::MayFail;
use chacha20poly1305::aead::Generate;
use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FILE: &str = "window";
const LOCK: &str = "window.lock";
const HELLO: &str = "hometube";
const WAIT: Duration = Duration::from_millis(700);
const LONGEST: u64 = 1 << 16;
/// How long a start waits for an earlier one that has no window yet. After that it opens its own:
/// one that hangs must not keep the person from getting any window at all.
const PATIENCE: Duration = Duration::from_secs(10);

/// The lock. Without a file on systems or disks that have no locks; then it works as if alone.
struct Claim {
    _file: Option<File>,
}

impl Claim {
    fn file(dir: &Path) -> Option<File> {
        std::fs::create_dir_all(dir).may_fail("opening the file in it then fails as well");
        let path = dir.join(LOCK);
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .ok()?;
        // Whoever can open the file can also lock it, and so keep HomeTube from starting.
        crate::util::restrict_private_file(&path);
        Some(file)
    }

    /// None while another HomeTube has it.
    fn take(dir: &Path) -> Option<Self> {
        let file = Self::file(dir);
        match file.as_ref().map(File::try_lock) {
            Some(Err(TryLockError::WouldBlock)) => None,
            Some(Ok(())) => Some(Self { _file: file }),
            _ => Some(Self { _file: None }),
        }
    }

    /// Waits until the other one is gone.
    fn wait(dir: &Path) -> Self {
        Self {
            _file: Self::file(dir).filter(|f| f.lock().is_ok()),
        }
    }
}

/// From `start` until the window is there to take it over.
static MINE: Mutex<Option<(PathBuf, Claim)>> = Mutex::new(None);

/// What a start finds.
enum Found {
    /// A window, which has been given what was asked.
    Window,
    /// Nobody else.
    Nobody(Claim),
    /// Another one that has the lock but never answered.
    Silence,
}

/// Gives `what` to the window that is open, or that is just being opened. False when there is
/// none, so that this start has to open it.
pub fn start(dir: &Path, what: Option<&str>) -> bool {
    let found = find(dir, what, PATIENCE);
    let handed_over = matches!(found, Found::Window);
    *MINE.lock() = match found {
        Found::Nobody(claim) => Some((dir.into(), claim)),
        _ => None,
    };
    handed_over
}

/// For a start that opens a window of its own in any case: others can find it if it's the first.
pub fn start_beside(dir: &Path) {
    *MINE.lock() = Claim::take(dir).map(|c| (dir.into(), c));
}

fn find(dir: &Path, what: Option<&str>, patience: Duration) -> Found {
    let end = Instant::now() + patience;
    loop {
        let claim = Claim::take(dir);
        if hand_over(dir, what) {
            return Found::Window;
        }
        if let Some(claim) = claim {
            return Found::Nobody(claim);
        }
        if Instant::now() >= end {
            return Found::Silence;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Gives `what` to the window that is open, if there is one.
fn hand_over(dir: &Path, what: Option<&str>) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join(FILE)) else {
        return false;
    };
    let Some((port, secret)) = text.trim().split_once(' ') else {
        return false;
    };
    let Ok(port) = port.parse::<u16>() else {
        return false;
    };
    let to = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut c) = TcpStream::connect_timeout(&to, WAIT) else {
        return false;
    };
    c.set_read_timeout(Some(WAIT))
        .may_fail("this start then waits as long as the other window takes");
    let what = what.unwrap_or_default().replace(['\n', '\r'], " ");
    if c.write_all(format!("{HELLO} {secret} {what}\n").as_bytes())
        .is_err()
    {
        return false;
    }
    let mut answer = String::new();
    BufReader::new(c.take(64))
        .read_line(&mut answer)
        .may_fail("half an answer isn't the right one");
    answer.trim() == HELLO
}

/// Held by the window that is open.
pub struct Window {
    file: PathBuf,
    text: String,
    asked: Receiver<Option<String>>,
    turn: Arc<Mutex<Turn>>,
}

/// Whether others can find this window.
enum Turn {
    /// An earlier window is still there.
    Later,
    Found {
        _claim: Claim,
    },
    Closed,
}

impl Window {
    /// Waits for others; `wake` is called when one has asked for something.
    pub fn listen(dir: &Path, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let mine = MINE.lock().take_if(|(d, _)| d == dir);
        let claim = mine.map(|(_, c)| c).or_else(|| Claim::take(dir));
        Self::listen_with(dir, claim, wake)
    }

    fn listen_with(
        dir: &Path,
        claim: Option<Claim>,
        wake: impl Fn() + Send + 'static,
    ) -> Option<Self> {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
        let secret: [u8; 24] = Generate::generate();
        let secret = crate::util::hex(secret);
        let text = format!("{} {secret}", l.local_addr().ok()?.port());
        let file = dir.join(FILE);
        let turn = match claim {
            Some(c) => {
                std::fs::create_dir_all(dir).may_fail("writing into it then fails as well");
                crate::util::write_private_file(&file, &text).ok()?;
                Arc::new(Mutex::new(Turn::Found { _claim: c }))
            }
            // Leaves the earlier window findable, and takes its place once that one is closed.
            None => {
                let turn = Arc::new(Mutex::new(Turn::Later));
                let (dir, file) = (dir.to_path_buf(), file.clone());
                let (text, shared) = (text.clone(), turn.clone());
                std::thread::spawn(move || {
                    let claim = Claim::wait(&dir);
                    let mut turn = shared.lock();
                    if matches!(*turn, Turn::Later)
                        && crate::util::write_private_file(&file, &text).is_ok()
                    {
                        *turn = Turn::Found { _claim: claim };
                    }
                });
                turn
            }
        };
        let (tx, asked) = channel();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let Some(what) = answer(c, &secret) else {
                    continue;
                };
                if tx.send(what).is_err() {
                    break;
                }
                wake();
            }
        });
        Some(Self {
            file,
            text,
            asked,
            turn,
        })
    }

    pub fn asked(&self) -> Option<Option<String>> {
        self.asked.try_recv().ok()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let mut turn = self.turn.lock();
        // Only while it is still ours: a window of an older version may have written its own.
        if std::fs::read_to_string(&self.file).is_ok_and(|t| t == self.text) {
            std::fs::remove_file(&self.file)
                .may_fail("nobody answers there any more, so others open their own window");
        }
        // Gives the lock back, after the file is gone.
        *turn = Turn::Closed;
    }
}

fn answer(mut c: TcpStream, secret: &str) -> Option<Option<String>> {
    c.set_read_timeout(Some(WAIT)).ok()?;
    c.set_write_timeout(Some(WAIT)).ok()?;
    let mut line = String::new();
    BufReader::new((&c).take(LONGEST))
        .read_line(&mut line)
        .ok()?;
    let rest = line
        .strip_suffix('\n')?
        .strip_prefix(HELLO)?
        .strip_prefix(' ')?;
    let what = rest.strip_prefix(secret)?.strip_prefix(' ')?.trim();
    c.write_all(format!("{HELLO}\n").as_bytes()).ok()?;
    Some((!what.is_empty()).then(|| what.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    const SOON: Duration = Duration::from_millis(300);
    const LONG: Duration = Duration::from_secs(5);
    /// Tells a test that it is the other program, and which folder to use.
    const ASK: &str = "HOMETUBE_TEST_ONE";

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hometube-one-{tag}-{}", crate::util::now_ms()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_open_window_gets_it_and_only_from_who_knows_the_secret() {
        let d = dir("secret");
        assert!(!hand_over(&d, Some("x")), "nobody is there");
        let w = Window::listen(&d, || {}).unwrap();
        assert!(hand_over(&d, Some("https://youtu.be/abcdefghijk")));
        assert!(hand_over(&d, None));
        assert_eq!(
            w.asked.recv_timeout(LONG).unwrap().as_deref(),
            Some("https://youtu.be/abcdefghijk")
        );
        assert_eq!(w.asked.recv_timeout(LONG).unwrap(), None);
        let long = format!("https://youtu.be/abcdefghijk?{}", "x".repeat(20_000));
        assert!(hand_over(&d, Some(&long)));
        assert_eq!(w.asked.recv_timeout(LONG).unwrap(), Some(long));
        // Somebody who only guesses.
        let port = w.text.split(' ').next().unwrap().to_string();
        std::fs::write(d.join(FILE), format!("{port} {}", "0".repeat(48))).unwrap();
        assert!(!hand_over(&d, Some("bad")));
        assert!(w.asked().is_none());
        std::fs::write(d.join(FILE), &w.text).unwrap();
        drop(w);
        assert!(!d.join(FILE).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Runs one test of this file once more, as a program of its own, and tells it `d`.
    fn other_program(test: &str, d: &Path) -> std::process::Child {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("one::tests::{test}")])
            .env(ASK, d)
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    fn wait_for(file: &Path) {
        let end = Instant::now() + LONG;
        while !file.exists() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn two_starts_at_the_same_moment_give_one_window() {
        const LINK: &str = "https://youtu.be/abcdefghijk";
        // One of the two programs that the lines below start.
        if let Some(d) = std::env::var_os(ASK).map(PathBuf::from) {
            wait_for(&d.join("go"));
            let end = if start(&d, Some(LINK)) {
                "handed over".to_string()
            } else {
                // The app needs a moment before it can listen.
                std::thread::sleep(Duration::from_millis(100));
                let w = Window::listen(&d, || {}).unwrap();
                let asked = w.asked.recv_timeout(LONG).ok().flatten();
                format!("window, asked for {asked:?}")
            };
            std::fs::write(d.join(format!("end-{}", std::process::id())), end).unwrap();
            return;
        }
        for round in 0..25 {
            let d = dir("both");
            let test = "two_starts_at_the_same_moment_give_one_window";
            let mut both = [other_program(test, &d), other_program(test, &d)];
            std::fs::write(d.join("go"), "").unwrap();
            let mut ends = both.each_mut().map(|p| {
                assert!(p.wait().unwrap().success());
                std::fs::read_to_string(d.join(format!("end-{}", p.id()))).unwrap()
            });
            ends.sort();
            let window = format!("window, asked for {:?}", Some(LINK));
            assert_eq!(ends, ["handed over", &window], "round {round}");
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn each_folder_has_its_own_window() {
        let (a, b) = (dir("a"), dir("b"));
        let first = find(&a, None, SOON);
        assert!(matches!(first, Found::Nobody(_)));
        assert!(matches!(find(&b, None, SOON), Found::Nobody(_)));
        assert!(matches!(find(&a, None, SOON), Found::Silence));
        for d in [a, b] {
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn a_crashed_start_does_not_block_the_next() {
        // The other program, which gets no further than taking the lock.
        if let Some(d) = std::env::var_os(ASK).map(PathBuf::from) {
            let _claim = Claim::take(&d).expect("nobody else is there");
            std::fs::write(d.join("ready"), "").unwrap();
            std::thread::sleep(LONG);
            return;
        }
        let d = dir("crash");
        let mut other = other_program("a_crashed_start_does_not_block_the_next", &d);
        wait_for(&d.join("ready"));
        let during = find(&d, None, SOON);
        // Not asked to stop but killed, with the file of a window that is gone left behind.
        other.kill().unwrap();
        other.wait().unwrap();
        std::fs::write(d.join(FILE), format!("9 {}", "0".repeat(48))).unwrap();
        assert!(matches!(during, Found::Silence));
        assert!(matches!(find(&d, None, LONG), Found::Nobody(_)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_window_beside_the_first_does_not_hide_it() {
        let d = dir("beside");
        let first = Window::listen_with(&d, Claim::take(&d), || {}).unwrap();
        let later = Window::listen_with(&d, Claim::take(&d), || {}).unwrap();
        assert!(hand_over(&d, Some("one")));
        assert_eq!(
            first.asked.recv_timeout(LONG).unwrap().as_deref(),
            Some("one")
        );
        drop(later);
        assert!(hand_over(&d, Some("two")), "still there");
        assert_eq!(
            first.asked.recv_timeout(LONG).unwrap().as_deref(),
            Some("two")
        );
        // Once the first is closed, the one that is left can be found.
        let later = Window::listen_with(&d, Claim::take(&d), || {}).unwrap();
        drop(first);
        wait_for(&d.join(FILE));
        assert!(matches!(find(&d, Some("three"), LONG), Found::Window));
        assert_eq!(
            later.asked.recv_timeout(LONG).unwrap().as_deref(),
            Some("three")
        );
        drop(later);
        let _ = std::fs::remove_dir_all(&d);
    }
}
