//! The password lock. With a password set, the library is kept encrypted on disk.
//!
//! A random key encrypts the files. That key is itself encrypted with one made from the password
//! (Argon2id, slow and memory-hungry on purpose, so guessing is expensive). The password is never
//! stored, and there is no way around it: without it the files can't be read.

use crate::locks::Mutex;
use crate::util::{hex, MayFail};
use chacha20poly1305::aead::{Aead, Generate, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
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
    /// A sum over the lines above, to tell a damaged file from a wrong password. Older ones have
    /// none.
    #[serde(default)]
    check: String,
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
    #[expect(
        clippy::expect_used,
        reason = "only more than 256 GB at once are refused, which no memory holds"
    )]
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

/// The name a file has while it is being written.
fn unfinished(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

/// The slow half of `write_whole`: everything is on the disk, but not under its name yet.
fn write_beside(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = unfinished(path);
    let write = || {
        crate::util::write_private_file(&tmp, b"")?;
        let mut f = std::fs::OpenOptions::new().write(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()
    };
    // Half a file only takes up room, and may be readable.
    write().inspect_err(|_| std::fs::remove_file(&tmp).may_fail(HALF))
}

const HALF: &str = "it may not even be there; the next try writes over it";

/// Makes sure that the new name of a file is on the disk too, not only what is in it.
#[cfg(unix)]
pub(crate) fn sync_folder_of(path: &Path) {
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)
            .and_then(|d| d.sync_all())
            .may_fail("some disks can't do it for a folder, and the file is there all the same");
    }
}

/// Windows has nothing like it.
#[cfg(not(unix))]
pub(crate) fn sync_folder_of(_path: &Path) {}

/// Writes a file so that after a crash either the old or the new one is there, never half of it.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_beside(path, bytes)?;
    let tmp = unfinished(path);
    std::fs::rename(&tmp, path).inspect_err(|_| std::fs::remove_file(&tmp).may_fail(HALF))?;
    sync_folder_of(path);
    Ok(())
}

pub fn in_words(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::StorageFull => "the disk is full".into(),
        _ => e.to_string(),
    }
}

/// Encrypts `plain` into a file, and says so only after reading the same back from there.
pub fn write_sealed(path: &Path, key: &Key, what: &[u8], plain: &[u8]) -> Result<(), String> {
    let holds_it = |sealed: &[u8]| {
        let back = unseal(key, what, sealed);
        back.is_some_and(|b| b.as_slice() == plain)
    };
    // From a try that was cut off. On a full disk there is no room for it twice.
    if std::fs::read(path).is_ok_and(|s| holds_it(&s)) {
        return Ok(());
    }
    write_whole(path, &seal(key, what, plain)).map_err(|e| in_words(&e))?;
    let back = std::fs::read(path).map_err(|e| e.to_string())?;
    if !holds_it(&back) {
        std::fs::remove_file(path)
            .may_fail("nobody takes it for a good one: it is read back before it counts");
        return Err("The encrypted copy didn't read back the same.".into());
    }
    Ok(())
}

impl Lock {
    /// What `check` has to be. How the page looks isn't in it: that shuts nobody out.
    fn sum(&self) -> String {
        let work = (self.version, self.memory, self.rounds, self.lanes);
        let all = format!("{work:?} {} {}", self.salt, self.key);
        hex(&Sha256::digest(all.as_bytes())[..8])
    }

    fn is_whole(&self) -> bool {
        self.check == self.sum()
    }
}

/// Only one at a time reads the files and writes them again. Otherwise closing HomeTube while the
/// password is being changed could bring the old one back.
static BUSY: Mutex<()> = Mutex::new(());

/// Both files, as far as they can be read. The main one is first.
fn read_all(dir: &Path) -> Vec<Lock> {
    let read = |f| serde_json::from_slice(&std::fs::read(dir.join(f)).ok()?).ok();
    let all = FILES.iter().filter_map(read);
    all.filter(|l: &Lock| l.version == 1 && !l.key.is_empty())
        .collect()
}

/// The one that counts.
fn read(dir: &Path) -> Option<Lock> {
    let mut all = read_all(dir);
    let whole = all.iter().position(Lock::is_whole).unwrap_or(0);
    (!all.is_empty()).then(|| all.swap_remove(whole))
}

/// Both files or neither: a password counts from the moment one of them is in its place, so
/// nothing is moved there before everything that needs room on the disk has been written.
fn write(dir: &Path, l: &Lock) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(l).map_err(|e| e.to_string())?;
    let [main, spare] = FILES.map(|f| dir.join(f));
    let moved = |to: &Path| std::fs::rename(unfinished(to), to);
    let done = write_beside(&main, &json)
        .and_then(|_| write_beside(&spare, &json))
        .and_then(|_| {
            let before = std::fs::read(&spare).ok();
            moved(&spare)?;
            // The first file is the one that is asked, so the spare follows it back.
            moved(&main).inspect_err(|_| {
                let back = match before {
                    Some(old) => write_whole(&spare, &old),
                    None => std::fs::remove_file(&spare),
                };
                back.may_fail("the answer is already that it didn't work");
            })
        });
    if done.is_err() {
        for f in [&main, &spare] {
            std::fs::remove_file(unfinished(f)).may_fail(HALF);
        }
    }
    sync_folder_of(&main);
    done.map_err(|e| format!("The lock couldn't be saved: {}", in_words(&e)))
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
    let _busy = BUSY.lock();
    if let Some(mut l) = read(dir) {
        if l.theme != look.theme || l.accent != look.accent || l.zoom != look.zoom {
            l.theme = look.theme.clone();
            l.accent = look.accent;
            l.zoom = look.zoom;
            write(dir, &l).may_fail("it is only how the password page looks");
        }
    }
}

fn wrap(password: &str, key: &[u8; 32], look: &Look) -> Result<Lock, String> {
    let salt: [u8; 16] = Generate::generate();
    let mut l = Lock {
        version: 1,
        salt: hex(salt),
        memory: if cfg!(test) { 64 } else { 128 * 1024 },
        rounds: if cfg!(test) { 1 } else { 3 },
        lanes: 1,
        key: String::new(),
        check: String::new(),
        theme: look.theme.clone(),
        accent: look.accent,
        zoom: look.zoom,
    };
    let outer = from_password(password, &l).ok_or("There isn't enough free memory to do this.")?;
    l.key = hex(seal(&outer, FOR_KEY, key));
    l.check = l.sum();
    Ok(l)
}

/// A password that doesn't count yet: first the library has to be encrypted with its key.
pub struct NewLock {
    pub key: Key,
    lock: Lock,
}

impl NewLock {
    /// From now on the password is asked for.
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        write(dir, &self.lock)
    }
}

/// Makes the key for a first password. Nothing is written yet.
pub fn prepare(dir: &Path, password: &str, look: &Look) -> Result<NewLock, String> {
    if is_locked(dir) {
        return Err("There is already a password.".into());
    }
    let key: Zeroizing<[u8; 32]> = Zeroizing::new(Generate::generate());
    let lock = wrap(password, &key, look)?;
    Ok(NewLock {
        key: Arc::new(key),
        lock,
    })
}

pub fn unlock(dir: &Path, password: &str) -> Result<Key, Refused> {
    which(dir, password).map(|(key, _)| key)
}

/// The same for the password page, which also puts a damaged lock file right again.
pub fn open(dir: &Path, password: &str) -> Result<Key, Refused> {
    let _busy = BUSY.lock();
    let (key, mut l) = which(dir, password)?;
    let all = read_all(dir);
    if all.len() < FILES.len() || all.iter().any(|a| !a.is_whole() || a.key != l.key) {
        l.check = l.sum();
        write(dir, &l).may_fail("this one was good enough, and the next start tries it again");
    }
    Ok(key)
}

fn which(dir: &Path, password: &str) -> Result<(Key, Lock), Refused> {
    let mut all = read_all(dir);
    // One that is whole is asked alone. During a change the other can have another password.
    if let Some(whole) = all.iter().position(Lock::is_whole) {
        all = vec![all.swap_remove(whole)];
    }
    let mut why = Refused::Broken("The lock file in HomeTube's folder can't be read.".into());
    for l in all {
        match open_one(&l, password) {
            Ok(key) => return Ok((key, l)),
            Err(Refused::Wrong) => why = Refused::Wrong,
            Err(Refused::Broken(_)) => {}
        }
    }
    Err(why)
}

fn open_one(l: &Lock, password: &str) -> Result<Key, Refused> {
    let broken = || Refused::Broken(String::new());
    let outer = from_password(password, l).ok_or_else(broken)?;
    let sealed = unhex(&l.key).ok_or_else(broken)?;
    let plain = unseal(&outer, FOR_KEY, &sealed).ok_or(Refused::Wrong)?;
    let key: [u8; 32] = plain.as_slice().try_into().map_err(|_| broken())?;
    Ok(Arc::new(Zeroizing::new(key)))
}

/// Another password for the same key, so the library itself doesn't have to be written again.
pub fn change(dir: &Path, old: &str, new: &str) -> Result<(), Refused> {
    let _busy = BUSY.lock();
    let key = unlock(dir, old)?;
    let l = wrap(new, &key, &look(dir)).map_err(Refused::Broken)?;
    write(dir, &l).map_err(Refused::Broken)
}

/// Takes the lock away. Only once every library is readable again.
pub fn remove(dir: &Path) -> Result<(), String> {
    for f in FILES.map(|f| dir.join(f)).iter().filter(|f| f.exists()) {
        std::fs::remove_file(f).map_err(|e| format!("The lock couldn't be removed: {e}"))?;
    }
    sync_folder_of(&dir.join(FILES[0]));
    Ok(())
}

/// Held while a locked library is open: two windows would write over each other.
pub struct Alone {
    _file: std::fs::File,
}

impl Alone {
    fn file(dir: &Path) -> Option<std::fs::File> {
        std::fs::create_dir_all(dir).may_fail("without the folder the file can't be opened either");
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

    fn create(dir: &Path, password: &str, look: &Look) -> Result<Key, String> {
        let new = prepare(dir, password, look)?;
        new.save(dir)?;
        Ok(new.key)
    }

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

    /// Something is in the way of the spare file, as a full disk would be.
    #[test]
    fn a_password_that_could_not_be_saved_does_not_count() {
        let d = dir("half");
        let block = d.join("lock.json.bak.tmp");
        std::fs::create_dir_all(&block).unwrap();
        assert!(create(&d, "first one", &Look::default()).is_err());
        assert!(!is_locked(&d), "it said no, so nothing may ask for it");

        std::fs::remove_dir(&block).unwrap();
        create(&d, "first one", &Look::default()).unwrap();
        std::fs::create_dir_all(&block).unwrap();
        assert!(change(&d, "first one", "second one").is_err());
        assert!(unlock(&d, "first one").is_ok(), "the old one still works");
        assert!(unlock(&d, "second one").is_err());
        std::fs::remove_file(d.join(FILES[0])).unwrap();
        assert!(unlock(&d, "first one").is_ok(), "with the spare too");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Changes a letter of what `name` says in one of the two files.
    fn damage(d: &Path, file: &str, name: &str) {
        let text = std::fs::read_to_string(d.join(file)).unwrap();
        let at = text.find(&format!("\"{name}\": \"")).unwrap() + name.len() + 5 + 14;
        let other = if &text[at..=at] == "0" { "1" } else { "0" };
        let text = format!("{}{other}{}", &text[..at], &text[at + 1..]);
        std::fs::write(d.join(file), text).unwrap();
    }

    #[test]
    fn one_damaged_letter_does_not_shut_the_person_out() {
        for name in ["key", "salt"] {
            for file in FILES {
                for older in [false, true] {
                    let d = dir("letter");
                    let key = create(&d, "first one", &Look::default()).unwrap();
                    if older {
                        // As files are that an older HomeTube wrote.
                        for f in FILES {
                            let mut l: Lock =
                                serde_json::from_slice(&std::fs::read(d.join(f)).unwrap()).unwrap();
                            l.check.clear();
                            std::fs::write(d.join(f), serde_json::to_vec_pretty(&l).unwrap())
                                .unwrap();
                        }
                    }
                    damage(&d, file, name);
                    assert_eq!(unlock(&d, "wrong one").unwrap_err(), Refused::Wrong);
                    let got = open(&d, "first one").unwrap();
                    assert_eq!(got.as_slice(), key.as_slice());
                    // How the page looks is saved when HomeTube closes. The damage mustn't spread.
                    let look = Look {
                        accent: 3,
                        ..Default::default()
                    };
                    set_look(&d, &look);
                    for f in FILES {
                        let e = dir("alone-again");
                        std::fs::copy(d.join(f), e.join(FILES[0])).unwrap();
                        assert!(unlock(&e, "first one").is_ok(), "{name} {file} {older} {f}");
                        let _ = std::fs::remove_dir_all(&e);
                    }
                    let _ = std::fs::remove_dir_all(&d);
                }
            }
        }
    }

    /// For a moment the two files belong to different passwords.
    #[test]
    fn a_cut_off_change_leaves_one_password_that_counts() {
        let (d, e) = (dir("cutchange"), dir("cutchange-new"));
        create(&d, "first one", &Look::default()).unwrap();
        for f in FILES {
            std::fs::copy(d.join(f), e.join(f)).unwrap();
        }
        change(&e, "first one", "second one").unwrap();
        std::fs::copy(e.join(FILES[1]), d.join(FILES[1])).unwrap();
        assert_eq!(unlock(&d, "second one").unwrap_err(), Refused::Wrong);
        assert!(unlock(&d, "first one").is_ok());
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&e);
    }

    /// HomeTube is closed, or locked, while the new password is being worked out.
    #[test]
    fn closing_does_not_bring_the_old_password_back() {
        let d = dir("race");
        create(&d, "password 0", &Look::default()).unwrap();
        for i in 0..200 {
            let (old, new) = (format!("password {i}"), format!("password {}", i + 1));
            std::thread::scope(|s| {
                s.spawn(|| change(&d, &old, &new).unwrap());
                for n in 0..4 {
                    let look = Look {
                        accent: i * 4 + n,
                        ..Default::default()
                    };
                    set_look(&d, &look);
                }
            });
            assert!(unlock(&d, &new).is_ok(), "{i}");
        }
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
