//! The library while a password is set: encrypting it, making it readable again, and getting it
//! right after either was cut off.

use super::*;
use rusqlite::OpenFlags;

/// The whole database as one piece of memory.
pub(super) fn image_of(conn: &mut Connection) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
    let mut img =
        zeroize::Zeroizing::new(conn.serialize("main").map_err(|e| e.to_string())?.to_vec());
    // "Uses a write-ahead log" can't be true of a database in memory.
    if img.len() > 20 {
        img[18] = 1;
        img[19] = 1;
    }
    Ok(img)
}

pub(super) fn from_image(img: &[u8]) -> Result<Connection, String> {
    let mut conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
    conn.deserialize_read_exact("main", img, img.len(), false)
        .map_err(|e| e.to_string())?;
    Ok(conn)
}

pub(super) fn read_vault(path: &Path, key: &Key) -> Result<Connection, String> {
    let sealed = std::fs::read(path).map_err(|e| e.to_string())?;
    let img = vault::unseal(key, FOR_LIBRARY, &sealed).ok_or("The library can't be decrypted.")?;
    from_image(&img)
}

pub(super) fn write_vault(conn: &mut Connection, path: &Path, key: &Key) -> Result<(), String> {
    let img = image_of(conn)?;
    vault::write_whole(path, &vault::seal(key, FOR_LIBRARY, &img)).map_err(|e| vault::in_words(&e))
}

/// Whether a folder holds a library that is readable, or that this key opens.
pub fn can_be_read(dir: &Path, key: Option<&Key>) -> bool {
    dir.join(DB_FILE).exists() || key.is_some_and(|k| read_vault(&dir.join(VAULT_FILE), k).is_ok())
}

/// The readable library as one piece, with what its write-ahead log still holds. A damaged one
/// comes as it is.
pub(super) fn image_of_file(plain: &Path) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
    let copied = || -> rusqlite::Result<Connection> {
        let from = Connection::open_with_flags(plain, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        from.busy_timeout(Duration::from_secs(5))?;
        let mut mem = Connection::open_in_memory()?;
        rusqlite::backup::Backup::new(&from, &mut mem)?.run_to_completion(
            1000,
            Duration::ZERO,
            None,
        )?;
        Ok(mem)
    };
    match copied() {
        Ok(mut mem) => image_of(&mut mem),
        Err(e) if is_damage(&e) => std::fs::read(plain)
            .map(zeroize::Zeroizing::new)
            .map_err(|e| e.to_string()),
        Err(e) => Err(in_words(&e)),
    }
}

/// Moves a library that can't be used into the folder with the copies, so that a new one can
/// begin in its place.
pub fn put_aside(dir: &Path) -> Result<(), String> {
    let path = dir.join(DB_FILE);
    if path.exists() {
        let to = crate::backups::set_aside(dir, &path)?;
        for end in LOGS {
            let part = log_of(&path, end);
            let mut name = to.clone().into_os_string();
            name.push(end);
            // Named like the library it belongs to, or SQLite wouldn't find it.
            if part.exists() {
                std::fs::rename(&part, name).map_err(|e| e.to_string())?;
            }
        }
    }
    let path = dir.join(VAULT_FILE);
    if path.exists() {
        crate::backups::set_aside(dir, &path)?;
    }
    Ok(())
}

/// A new library that is still being written, and one that is ready to take the old one's place.
const HALF_NEW: &str = "library.half";
const READY: &str = "library.ready";

/// First step of beginning again: writes the whole new library beside the one that can't be used.
/// Whatever goes wrong, that one is still where it was.
pub fn write_beside(dir: &Path, data: &Data, key: Option<&Key>) -> Result<(), String> {
    let (half, ready) = (dir.join(HALF_NEW), dir.join(READY));
    let gone = "what doesn't go is in the way below, and then it is said";
    for old in [&half, &ready].into_iter().filter(|f| f.exists()) {
        std::fs::remove_dir_all(old).may_fail(gone);
    }
    let (db, _) = Db::open_new(&half, false, key);
    db.send(DbOp::ReplaceAll(Box::new(data.clone())));
    let saved = db.flush();
    let why = match db.closed() {
        Some(Trouble::Blocked(e)) => Some(e.clone()),
        Some(_) => Some("there is something else in its place".into()),
        None if saved => db.lost(),
        None => Some(db.trouble().unwrap_or("it can't be saved".into())),
    };
    drop(db);
    // Closing puts the log into the library. If it is still there, there was no room for that.
    let whole = !log_of(&half.join(DB_FILE), "-wal").exists();
    let why = why.or_else(|| (!whole).then(|| "the disk is full".into()));
    let done = match why {
        Some(why) => Err(why),
        None => std::fs::rename(&half, &ready).map_err(|e| vault::in_words(&e)),
    };
    if done.is_err() {
        std::fs::remove_dir_all(&half).may_fail(gone);
    }
    done
}

/// Second step: moves the old library to the copies and the new one into its place. If this is
/// cut off, the next start goes on with it.
pub fn exchange(dir: &Path) -> Result<(), String> {
    // Another start may have cleared it away. The old one stays then.
    if !dir.join(READY).exists() {
        return Err("The new library is gone.".into());
    }
    let aside = put_aside(dir);
    finish_exchange(dir);
    aside
}

/// Puts a new library in its place that an exchange left waiting. One that waits beside a library
/// is of no use: the exchange hadn't begun, and it begins from the start.
pub(super) fn finish_exchange(dir: &Path) {
    let ready = dir.join(READY);
    let still = "it is tried again at the next start";
    if dir.join(HALF_NEW).exists() {
        std::fs::remove_dir_all(dir.join(HALF_NEW)).may_fail(still);
    }
    if !ready.exists() {
        return;
    }
    if ![DB_FILE, VAULT_FILE].iter().any(|f| dir.join(f).exists()) {
        for end in LOGS {
            // Of the old one. SQLite would take it for a part of the new one.
            let log = log_of(&dir.join(DB_FILE), end);
            if log.exists() && crate::backups::set_aside(dir, &log).is_err() {
                return;
            }
        }
        for f in [DB_FILE, VAULT_FILE] {
            let from = ready.join(f);
            if from.exists() && std::fs::rename(from, dir.join(f)).is_err() {
                return;
            }
        }
        vault::sync_folder_of(&ready);
    }
    std::fs::remove_dir_all(&ready).may_fail(still);
}

/// A library's file and what belongs to it, which has to go first: without the library nobody
/// would know whose it is.
fn with_logs(path: &Path) -> Vec<PathBuf> {
    let logs = LOGS.iter().map(|end| log_of(path, end));
    logs.chain([path.to_path_buf()]).collect()
}

/// Deletes a library's file and what belongs to it.
pub(super) fn remove_db(path: &Path) {
    for file in with_logs(path) {
        std::fs::remove_file(file).may_fail(
            "only some of them are there; one that stays is looked through at the next start",
        );
    }
}

/// First step of setting a password: writes the encrypted library beside the readable one and
/// reads it back. Nothing is deleted, so whatever happens the library is still there.
/// The library must not be open.
pub fn seal_dir(dir: &Path, key: &Key) -> Result<(), String> {
    let plain = dir.join(DB_FILE);
    let locked = dir.join(VAULT_FILE);
    if !plain.exists() && dir.join(LEGACY_FILE).exists() && !locked.exists() {
        drop(Db::open(dir, false, None));
    }
    if plain.exists() {
        // One that is there already is left over from a password that is gone.
        vault::write_sealed(&locked, key, FOR_LIBRARY, &image_of_file(&plain)?)?;
    } else if locked.exists() {
        return Err("There is an encrypted library that this password doesn't open.".into());
    }
    // The library from before SQLite holds the same things.
    if let Ok(bytes) = std::fs::read(dir.join(LEGACY_BACKUP)) {
        vault::write_sealed(&dir.join(VAULT_BACKUP), key, FOR_BACKUP, &bytes)?;
    }
    crate::backups::seal_all(dir, key)
}

/// Last step of setting a password, once it counts: takes the readable library away.
pub fn drop_readable(dir: &Path) -> Result<(), String> {
    let plain = dir.join(DB_FILE);
    let mut files = with_logs(&plain);
    files.push(dir.join(LEGACY_BACKUP));
    // Half of one, if HomeTube was cut off while writing it.
    files.push(dir.join(format!("{DB_FILE}.tmp")));
    files.push(dir.join(format!("{LEGACY_BACKUP}.tmp")));
    for file in files.iter().filter(|f| f.is_file()) {
        std::fs::remove_file(file).map_err(|e| e.to_string())?;
    }
    crate::backups::drop_readable(dir)
}

/// What a library with a password looks like is: encrypted, and nothing readable beside it.
/// Puts that right after HomeTube was cut off, or couldn't finish, while a password was being
/// set or removed. Nothing readable goes before the same is known to be there encrypted. The
/// answer says what happened, if it was more than tidying up.
pub fn finish_sealing(dir: &Path, key: &Key) -> Result<Option<&'static str>, String> {
    let plain = dir.join(DB_FILE);
    let locked = dir.join(VAULT_FILE);
    let mut note = None;
    match (plain.exists(), locked.exists()) {
        (true, true) => match read_vault(&locked, key) {
            Ok(sealed) => {
                let image = image_of_file(&plain)?;
                if !same_content(&from_image(&image)?, &sealed) {
                    match view(&from_image(&image)?) {
                        (data, None) => crate::backups::keep(dir, Some(key), Why::Found, &data)?,
                        _ => crate::backups::keep_raw(dir, key, DB_FILE, &image)?,
                    };
                    note = Some("A readable library lay beside your encrypted one. HomeTube encrypted it and put it in the \"backups\" folder.");
                }
            }
            // From a password that is gone; the readable library is the one that was used since.
            Err(_) => {
                let aside = crate::backups::set_aside(dir, &locked)?;
                seal_dir(dir, key).inspect_err(|_| {
                    std::fs::rename(&aside, &locked).may_fail(
                        "it lies in the \"backups\" folder then, and no password opens it anyway",
                    );
                })?;
            }
        },
        (true, false) => seal_dir(dir, key)?,
        (false, false) if dir.join(LEGACY_FILE).exists() => seal_dir(dir, key)?,
        _ => {}
    }
    if let Ok(bytes) = std::fs::read(dir.join(LEGACY_BACKUP)) {
        vault::write_sealed(&dir.join(VAULT_BACKUP), key, FOR_BACKUP, &bytes)?;
    }
    crate::backups::seal_all(dir, key)?;
    drop_readable(dir)?;
    Ok(note)
}

/// Whether two libraries hold the same, however their files are laid out.
pub(super) fn same_content(a: &Connection, b: &Connection) -> bool {
    use rusqlite::types::Value;
    fn tables(c: &Connection) -> rusqlite::Result<Vec<String>> {
        c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?
            .query_map([], |r| r.get(0))?
            .collect()
    }
    fn all(c: &Connection, table: &str) -> rusqlite::Result<Vec<Vec<Value>>> {
        let mut st = c.prepare(&format!("SELECT * FROM \"{table}\""))?;
        let n = st.column_count();
        let rows = st.query_map([], |r| (0..n).map(|i| r.get(i)).collect())?;
        rows.collect()
    }
    let compare = || -> rusqlite::Result<bool> {
        let names = tables(a)?;
        if names != tables(b)? {
            return Ok(false);
        }
        for t in &names {
            if all(a, t)? != all(b, t)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    compare().unwrap_or(false)
}

/// Makes the library in `dir` readable again. The library must not be open.
pub fn decrypt_dir(dir: &Path, key: &Key) -> Result<(), String> {
    let locked = dir.join(VAULT_FILE);
    if locked.exists() {
        let sealed = std::fs::read(&locked).map_err(|e| e.to_string())?;
        let img =
            vault::unseal(key, FOR_LIBRARY, &sealed).ok_or("The library can't be decrypted.")?;
        let plain = dir.join(DB_FILE);
        // A log from an older library must not be taken for this one's.
        for end in LOGS {
            let log = log_of(&plain, end);
            if log.exists() {
                std::fs::remove_file(&log).map_err(|e| e.to_string())?;
            }
        }
        vault::write_whole(&plain, &img).map_err(|e| vault::in_words(&e))?;
        let back = zeroize::Zeroizing::new(std::fs::read(&plain).map_err(|e| e.to_string())?);
        if *back != *img {
            return Err("The readable library didn't read back the same.".into());
        }
    }
    let old = dir.join(VAULT_BACKUP);
    if let Ok(sealed) = std::fs::read(&old) {
        if let Some(bytes) = vault::unseal(key, FOR_BACKUP, &sealed) {
            vault::write_whole(&dir.join(LEGACY_BACKUP), &bytes).map_err(|e| e.to_string())?;
        }
    }
    crate::backups::open_all(dir, key)
}

/// Deletes the encrypted library where the readable one is beside it: the last step of taking a
/// password away, and what is left when setting one didn't work.
pub fn forget_vault(dir: &Path) {
    for (sealed, plain) in [(VAULT_FILE, DB_FILE), (VAULT_BACKUP, LEGACY_BACKUP)] {
        if dir.join(plain).exists() {
            std::fs::remove_file(dir.join(sealed))
                .may_fail("nobody can read it, and it isn't used where there is a readable one");
        }
    }
    crate::backups::drop_sealed(dir);
}
