//! One window: starting HomeTube again, or opening a link with it, hands that to the window that
//! is there already. The two talk over this computer's own network address, and a secret that only
//! this user can read keeps everybody else out.

use chacha20poly1305::aead::Generate;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

const FILE: &str = "window";
const HELLO: &str = "hometube";
const WAIT: Duration = Duration::from_millis(700);
const LONGEST: u64 = 4096;

/// Gives `what` to the window that is open, if there is one.
pub fn hand_over(dir: &Path, what: Option<&str>) -> bool {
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
    let _ = c.set_read_timeout(Some(WAIT));
    let what = what.unwrap_or_default().replace(['\n', '\r'], " ");
    if c.write_all(format!("{HELLO} {secret} {what}\n").as_bytes())
        .is_err()
    {
        return false;
    }
    let mut answer = String::new();
    let _ = BufReader::new(c.take(64)).read_line(&mut answer);
    answer.trim() == HELLO
}

/// Held by the window that is open.
pub struct Window {
    file: PathBuf,
    text: String,
    asked: Receiver<Option<String>>,
}

impl Window {
    /// Waits for others; `wake` is called when one has asked for something.
    pub fn listen(dir: &Path, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
        let secret: [u8; 24] = Generate::generate();
        let secret: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        let text = format!("{} {secret}", l.local_addr().ok()?.port());
        let file = dir.join(FILE);
        let _ = std::fs::create_dir_all(dir);
        crate::util::write_private_file(&file, &text).ok()?;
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
        Some(Self { file, text, asked })
    }

    pub fn asked(&self) -> Option<Option<String>> {
        self.asked.try_recv().ok()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // Only while it is still ours: a window opened later may have written its own.
        if std::fs::read_to_string(&self.file).is_ok_and(|t| t == self.text) {
            let _ = std::fs::remove_file(&self.file);
        }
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

    #[test]
    fn the_open_window_gets_it_and_only_from_who_knows_the_secret() {
        let d = std::env::temp_dir().join(format!("hometube-one-{}", crate::util::now_ms()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(!hand_over(&d, Some("x")), "nobody is there");
        let w = Window::listen(&d, || {}).unwrap();
        assert!(hand_over(&d, Some("https://youtu.be/abcdefghijk")));
        assert!(hand_over(&d, None));
        assert_eq!(
            w.asked.recv().unwrap().as_deref(),
            Some("https://youtu.be/abcdefghijk")
        );
        assert_eq!(w.asked.recv().unwrap(), None);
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
}
