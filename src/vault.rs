//! The password lock. With a password set, the library is kept encrypted on disk.
//!
//! A random key encrypts the files. That key is itself encrypted with one made from the password
//! (Argon2id, slow and memory-hungry on purpose, so guessing is expensive). The password is never
//! stored, and there is no way around it: without it the files can't be read.

use chacha20poly1305::aead::{Aead, Generate, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zeroize::Zeroizing;

/// The key the files are encrypted with. Wiped from memory when the last user lets go of it.
pub type Key = Arc<Zeroizing<[u8; 32]>>;

const FILES: [&str; 2] = ["lock.json", "lock.json.bak"];
const MAGIC: &[u8; 5] = b"HTV1\n";
const NONCE: usize = 24;
const FOR_KEY: &[u8] = b"hometube key";
/// The shortest password accepted.
pub const LEAST: usize = 6;

#[derive(Debug, PartialEq)]
pub enum Refused {
    Wrong,
    Broken(String),
}

/// What is on disk about the lock. Nothing in it helps without the password.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Lock {
    version: u32,
    salt: String,
    /// How much work a guess is: memory in KiB, rounds, lanes.
    memory: u32,
    rounds: u32,
    lanes: u32,
    key: String,
    /// So the password page looks like the rest of the app.
    #[serde(default)]
    theme: String,
    #[serde(default)]
    accent: usize,
    #[serde(default)]
    zoom: f32,
}

/// How the password page looks.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Look {
    pub theme: String,
    pub accent: usize,
    pub zoom: f32,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.is_ascii() || !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// Encrypts `plain`. `what` says what it is, so one file can't be passed off as another.
pub fn seal(key: &[u8; 32], what: &[u8], plain: &[u8]) -> Vec<u8> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce: XNonce = Generate::generate();
    let body = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plain,
                aad: what,
            },
        )
        .expect("encrypting in memory");
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE + body.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&body);
    out
}

/// The opposite of `seal`; nothing when the key is wrong or a single byte was changed.
pub fn unseal(key: &[u8; 32], what: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let rest = sealed.strip_prefix(MAGIC.as_slice())?;
    let (nonce, body) = rest.split_at_checked(NONCE)?;
    let nonce = XNonce::try_from(nonce).ok()?;
    XChaCha20Poly1305::new(key.into())
        .decrypt(
            &nonce,
            Payload {
                msg: body,
                aad: what,
            },
        )
        .ok()
        .map(Zeroizing::new)
}

fn from_password(password: &str, l: &Lock) -> Option<Zeroizing<[u8; 32]>> {
    // An edited file must not make the app use up all memory.
    if l.memory > 2 * 1024 * 1024 || l.rounds > 100 || l.lanes > 64 {
        return None;
    }
    let salt = unhex(&l.salt)?;
    let params = argon2::Params::new(l.memory, l.rounds, l.lanes, Some(32)).ok()?;
    let mut out = Zeroizing::new([0u8; 32]);
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(password.as_bytes(), &salt, out.as_mut_slice())
        .ok()?;
    Some(out)
}

/// Writes a file so that after a crash either the old or the new one is there, never half of it.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    crate::util::write_private_file(&tmp, b"")?;
    let mut f = std::fs::OpenOptions::new().write(true).open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

fn read(dir: &Path) -> Option<Lock> {
    FILES.iter().find_map(|f| {
        let l: Lock = serde_json::from_slice(&std::fs::read(dir.join(f)).ok()?).ok()?;
        (l.version == 1 && !l.key.is_empty()).then_some(l)
    })
}

fn write(dir: &Path, l: &Lock) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(l).map_err(|e| e.to_string())?;
    for f in FILES {
        write_whole(&dir.join(f), &json).map_err(|e| format!("The lock couldn't be saved: {e}"))?;
    }
    Ok(())
}

pub fn is_locked(dir: &Path) -> bool {
    FILES.iter().any(|f| dir.join(f).exists())
}

pub fn look(dir: &Path) -> Look {
    read(dir)
        .map(|l| Look {
            theme: l.theme,
            accent: l.accent,
            zoom: l.zoom,
        })
        .unwrap_or_default()
}

pub fn set_look(dir: &Path, look: &Look) {
    if let Some(mut l) = read(dir) {
        if l.theme != look.theme || l.accent != look.accent || l.zoom != look.zoom {
            l.theme = look.theme.clone();
            l.accent = look.accent;
            l.zoom = look.zoom;
            let _ = write(dir, &l);
        }
    }
}

fn wrap(password: &str, key: &[u8; 32], look: &Look) -> Result<Lock, String> {
    let salt: [u8; 16] = Generate::generate();
    let mut l = Lock {
        version: 1,
        salt: hex(&salt),
        memory: if cfg!(test) { 64 } else { 128 * 1024 },
        rounds: if cfg!(test) { 1 } else { 3 },
        lanes: 1,
        key: String::new(),
        theme: look.theme.clone(),
        accent: look.accent,
        zoom: look.zoom,
    };
    let outer = from_password(password, &l).ok_or("There isn't enough free memory to do this.")?;
    l.key = hex(&seal(&outer, FOR_KEY, key));
    Ok(l)
}

/// Sets a password for the first time and returns the new key.
pub fn create(dir: &Path, password: &str, look: &Look) -> Result<Key, String> {
    if is_locked(dir) {
        return Err("There is already a password.".into());
    }
    let key: Zeroizing<[u8; 32]> = Zeroizing::new(Generate::generate());
    write(dir, &wrap(password, &key, look)?)?;
    Ok(Arc::new(key))
}

pub fn unlock(dir: &Path, password: &str) -> Result<Key, Refused> {
    let broken = || Refused::Broken("The lock file in HomeTube's folder can't be read.".into());
    let l = read(dir).ok_or_else(broken)?;
    let outer = from_password(password, &l).ok_or_else(broken)?;
    let sealed = unhex(&l.key).ok_or_else(broken)?;
    let plain = unseal(&outer, FOR_KEY, &sealed).ok_or(Refused::Wrong)?;
    let key: [u8; 32] = plain.as_slice().try_into().map_err(|_| broken())?;
    Ok(Arc::new(Zeroizing::new(key)))
}

/// Another password for the same key, so the library itself doesn't have to be written again.
pub fn change(dir: &Path, old: &str, new: &str) -> Result<(), Refused> {
    let key = unlock(dir, old)?;
    let l = wrap(new, &key, &look(dir)).map_err(Refused::Broken)?;
    write(dir, &l).map_err(Refused::Broken)
}

/// Takes the lock away. Only once every library is readable again.
pub fn remove(dir: &Path) {
    for f in FILES {
        let _ = std::fs::remove_file(dir.join(f));
    }
}

/// Held while a locked library is open: two windows would write over each other.
pub struct Alone {
    _file: std::fs::File,
}

impl Alone {
    fn file(dir: &Path) -> Option<std::fs::File> {
        let _ = std::fs::create_dir_all(dir);
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("open.lock"))
            .ok()
    }

    pub fn take(dir: &Path) -> Option<Self> {
        let file = Self::file(dir)?;
        file.try_lock().ok()?;
        Some(Self { _file: file })
    }

    /// Without a password several windows may be open; none of them can then set one.
    pub fn share(dir: &Path) -> Option<Self> {
        let file = Self::file(dir)?;
        file.try_lock_shared().ok()?;
        Some(Self { _file: file })
    }
}

/// Where subtitles go while the library is locked with a password: a folder in memory on Linux,
/// only for this user, emptied when the app closes.
pub fn private_cache() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("hometube-{}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("hometube-vault-{tag}-{}", crate::util::now_ms()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_the_right_password_opens_it() {
        let d = dir("open");
        assert!(!is_locked(&d));
        let look = Look {
            theme: "nord".into(),
            accent: 2,
            zoom: 1.25,
        };
        let key = create(&d, "correct horse", &look).unwrap();
        assert!(is_locked(&d));
        assert_eq!(super::look(&d), look);
        assert_eq!(
            unlock(&d, "correct horse").unwrap().as_slice(),
            key.as_slice()
        );
        assert_eq!(unlock(&d, "Correct horse").unwrap_err(), Refused::Wrong);
        assert_eq!(unlock(&d, "").unwrap_err(), Refused::Wrong);
        assert!(create(&d, "another one", &look).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_password_ends_the_old_one_everywhere() {
        let d = dir("change");
        let key = create(&d, "first one", &Look::default()).unwrap();
        assert_eq!(
            change(&d, "wrong", "second one").unwrap_err(),
            Refused::Wrong
        );
        change(&d, "first one", "second one").unwrap();
        assert_eq!(unlock(&d, "second one").unwrap().as_slice(), key.as_slice());
        assert_eq!(unlock(&d, "first one").unwrap_err(), Refused::Wrong);
        // The spare copy follows, and is enough by itself.
        std::fs::remove_file(d.join(FILES[0])).unwrap();
        assert!(is_locked(&d));
        assert_eq!(unlock(&d, "first one").unwrap_err(), Refused::Wrong);
        assert!(unlock(&d, "second one").is_ok());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn changed_or_swapped_data_is_refused() {
        let key = [7u8; 32];
        let a = seal(&key, b"one", b"hello");
        assert_ne!(a, seal(&key, b"one", b"hello"));
        assert_eq!(unseal(&key, b"one", &a).unwrap().as_slice(), b"hello");
        assert!(unseal(&key, b"two", &a).is_none());
        assert!(unseal(&[8u8; 32], b"one", &a).is_none());
        for i in 0..a.len() {
            let mut b = a.clone();
            b[i] ^= 1;
            assert!(unseal(&key, b"one", &b).is_none(), "byte {i}");
        }
        assert!(unseal(&key, b"one", &a[..10]).is_none());
    }

    #[test]
    fn only_one_window_at_a_time() {
        let d = dir("alone");
        let first = Alone::take(&d);
        assert!(first.is_some());
        assert!(Alone::take(&d).is_none());
        drop(first);
        assert!(Alone::take(&d).is_some());
        let _ = std::fs::remove_dir_all(&d);
    }
}
