//! The profiles of the people who share HomeTube, each with a library of its own, and the list of
//! them.

use super::*;
use crate::util::MayFail;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountMeta {
    pub id: String,
    pub name: String,
    pub tint: usize,
    pub bio: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct AccountsFile {
    pub(super) active: String,
    pub(super) accounts: Vec<AccountMeta>,
}

impl Store {
    pub fn account_dir_for(&self, id: &str) -> PathBuf {
        account_dir(&self.root_dir, id)
    }

    pub fn active_account(&self) -> Option<&AccountMeta> {
        self.accounts
            .iter()
            .find(|a| a.id == self.active_account_id)
    }

    pub(super) fn save_accounts_registry(&mut self) {
        if self.read_only {
            return;
        }
        let file = AccountsFile {
            active: self.active_account_id.clone(),
            accounts: self.accounts.clone(),
        };
        self.list_unsaved = write_accounts(&self.root_dir, &file)
            .err()
            .map(|e| (e, Instant::now() + Duration::from_secs(5)));
    }

    /// Creates a new isolated user profile inheriting server/proxy/theme/zoom settings.
    pub fn create_account(&mut self, name: &str, tint: usize, bio: &str) -> String {
        let id = format!("acct_{:x}", crate::util::now_ms());
        let clean = if name.trim().is_empty() {
            "New profile".to_string()
        } else {
            name.trim().chars().take(40).collect()
        };
        let meta = AccountMeta {
            id: id.clone(),
            name: clean.clone(),
            tint,
            bio: bio.trim().chars().take(120).collect(),
        };
        self.accounts.push(meta);
        self.save_accounts_registry();

        if !self.read_only {
            if let Err(why) = self.begin_library(&id, &clean, tint) {
                // Opened later it would be an empty one, which knows no proxy either.
                self.accounts.retain(|a| a.id != id);
                self.save_accounts_registry();
                self.to_say
                    .push(format!("The profile \"{clean}\" couldn't be made: {why}."));
            }
        }
        id
    }

    /// Makes the library of a new profile. If that doesn't work, nothing of it stays.
    fn begin_library(&self, id: &str, name: &str, tint: usize) -> Result<(), String> {
        let dir = account_dir(&self.root_dir, id);
        let is_new = !dir.exists();
        let mut init = Data {
            settings: Settings::fresh(),
            ..Default::default()
        };
        // Inherit server, proxy, theme, and DPI zoom so the new profile works immediately.
        init.settings.server = self.data.settings.server.clone();
        init.settings.fallback_servers = self.data.settings.fallback_servers.clone();
        init.settings.proxy = self.data.settings.proxy.clone();
        init.settings.dark = self.data.settings.dark;
        init.settings.theme = self.data.settings.theme.clone();
        init.settings.accent = self.data.settings.accent;
        init.settings.zoom = self.data.settings.zoom;
        // What was turned off for privacy stays off, and it locks by itself just as soon.
        init.settings.no_less_private_than(&self.data.settings);
        init.settings.name = name.into();
        init.settings.tint = tint;
        let (db, _) = Db::open(&dir, false, self.key.as_ref());
        db.send(DbOp::ReplaceAll(Box::new(init)));
        let saved = db.flush();
        let why = match db.closed() {
            Some(Trouble::Blocked(e)) => Some(e.clone()),
            Some(_) => Some("there is something else in its folder".into()),
            None if saved => db.lost(),
            None => Some(db.trouble().unwrap_or("it can't be saved".into())),
        };
        drop(db);
        let Some(why) = why else {
            return Ok(());
        };
        if is_new {
            std::fs::remove_dir_all(&dir).may_fail("no list leads to what is left of it");
        }
        Err(why)
    }

    /// Updates a profile's display name, color tint, and bio.
    pub fn update_account(&mut self, id: &str, name: &str, tint: usize, bio: &str) {
        let clean: String = name.trim().chars().take(40).collect();
        let clean_bio: String = bio.trim().chars().take(120).collect();
        if let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) {
            if !clean.is_empty() {
                a.name = clean.clone();
            }
            a.tint = tint;
            a.bio = clean_bio;
        }
        if id == self.active_account_id {
            if !clean.is_empty() {
                self.data.settings.name = clean;
            }
            self.data.settings.tint = tint;
            self.touch();
        }
        self.save_accounts_registry();
    }

    /// Switches to another isolated profile, flushing the current SQLite DB first.
    pub fn switch_account(&mut self, id: &str) -> bool {
        if id == self.active_account_id || !self.accounts.iter().any(|a| a.id == id) {
            return false;
        }
        if !self.all_saved() {
            // What is still waiting would be gone with this library.
            let why = self.why_not_saved();
            self.to_say.push(why);
            return false;
        }
        let dir = account_dir(&self.root_dir, id);
        let (db, mut data) = Db::open(&dir, self.read_only, self.key.as_ref());
        if let Some(meta) = self.accounts.iter().find(|a| a.id == id) {
            if data.settings.name.trim().is_empty() {
                data.settings.name = meta.name.clone();
            }
            data.settings.tint = meta.tint;
        }
        self.db = db;
        self.dir = dir;
        self.data = data;
        self.active_account_id = id.into();
        self.settings_dirty = false;
        self.mind_unread();
        self.save_accounts_registry();
        true
    }

    /// Deletes a profile and its isolated data directory. Cannot delete the last remaining profile.
    pub fn delete_account(&mut self, id: &str) -> bool {
        // Only real profile folders inside "profiles" are ever wiped.
        if self.accounts.len() <= 1 || id == "default" || !safe_account_id(id) {
            return false;
        }
        if id == self.active_account_id {
            let fallback = self
                .accounts
                .iter()
                .find(|a| a.id != id)
                .map(|a| a.id.clone())
                .unwrap_or_else(|| "default".into());
            // Never wipe the folder that is still in use.
            if !self.switch_account(&fallback) {
                return false;
            }
        }
        let named = |a: &&AccountMeta| a.id == id;
        let name = (self.accounts.iter().find(named)).map_or(String::new(), |a| a.name.clone());
        self.accounts.retain(|a| a.id != id);
        self.save_accounts_registry();
        if !self.read_only {
            let dir = account_dir(&self.root_dir, id);
            match std::fs::remove_dir_all(&dir) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    self.to_say.push(format!(
                        "The profile \"{name}\" is gone from the list, but not all of its files could be deleted ({e}). They are in {}.",
                        dir.display()
                    ));
                }
                _ => {}
            }
        }
        true
    }

    /// Returns `(subs_count, playlists_count, history_count)` for a profile card.
    pub fn account_counts(&self, id: &str) -> (usize, usize, usize) {
        if id == self.active_account_id {
            return (
                self.data.subs.len(),
                self.data.lists.len(),
                self.data.history.len(),
            );
        }
        let dir = account_dir(&self.root_dir, id);
        let (_, data) = Db::open(&dir, true, self.key.as_ref());
        (data.subs.len(), data.lists.len(), data.history.len())
    }
}

/// Profile ids name a folder, so only plain letters, digits, `-` and `_` are allowed.
pub(super) fn safe_account_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub(super) fn account_dir(root_dir: &Path, id: &str) -> PathBuf {
    // An odd id (from an edited accounts.json) never points outside "profiles".
    if id == "default" || !safe_account_id(id) {
        root_dir.to_path_buf()
    } else {
        root_dir.join("profiles").join(id)
    }
}

/// The folders of all profiles, also of one that is on the disk but not in the list: a password
/// covers those too, unless they are encrypted with one that is gone.
pub(super) fn every_dir(
    root_dir: &Path,
    accounts: &[AccountMeta],
    key: Option<&Key>,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let listed = accounts.iter().map(|a| account_dir(root_dir, &a.id));
    let found = std::fs::read_dir(root_dir.join("profiles"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| crate::db::can_be_read(p, key));
    for dir in [root_dir.to_path_buf()]
        .into_iter()
        .chain(listed)
        .chain(found)
    {
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// Reads the list of profiles. If a part of it can't be read, the profiles whose folders are
/// still there come back all the same, and a copy of the file is kept.
pub(super) fn load_accounts(
    root_dir: &Path,
    key: Option<&Key>,
    read_only: bool,
    notes: &mut Vec<String>,
) -> AccountsFile {
    let path = root_dir.join("accounts.json");
    let bytes = match std::fs::read(&path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(Vec::new()),
    };
    let (mut reg, bad) = match &bytes {
        Some(b) => {
            let v = serde_json::from_slice(b).unwrap_or_default();
            crate::careful::read::<AccountsFile>(&v)
        }
        None => Default::default(),
    };
    let had = reg.accounts.len();
    reg.accounts
        .retain(|a| a.id == "default" || safe_account_id(&a.id));
    if bytes.is_some() && bad.is_empty() && reg.accounts.len() == had && had > 0 {
        return reg;
    }
    let found = |dir: &Path, id: &str, usual: &str| {
        crate::db::can_be_read(dir, key).then(|| {
            let data = Db::open(dir, true, key).1;
            let name = data.settings.name.trim();
            AccountMeta {
                id: id.into(),
                name: if name.is_empty() { usual } else { name }.into(),
                tint: data.settings.tint,
                bio: String::new(),
            }
        })
    };
    let before = reg.accounts.len();
    if !reg.accounts.iter().any(|a| a.id == "default") {
        if let Some(a) = found(root_dir, "default", "Default") {
            reg.accounts.insert(0, a);
        }
    }
    let mut ids: Vec<String> = std::fs::read_dir(root_dir.join("profiles"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|id| safe_account_id(id) && !reg.accounts.iter().any(|a| a.id == *id))
        .collect();
    ids.sort();
    for id in ids {
        let dir = account_dir(root_dir, &id);
        reg.accounts.extend(found(&dir, &id, "Profile"));
    }
    for a in &mut reg.accounts {
        if a.name.trim().is_empty() {
            a.name = "Profile".into();
        }
    }
    // Without a list and with one profile, this is a first start or an old library.
    if read_only || (bytes.is_none() && reg.accounts.len() <= 1) {
        return reg;
    }
    let kept = match bytes.filter(|b| !b.is_empty()) {
        Some(b) => crate::vault::write_whole(&root_dir.join("accounts.json.unread"), &b).is_ok(),
        None => true,
    };
    if reg.active.is_empty() {
        reg.active = reg.accounts.first().map_or(String::new(), |a| a.id.clone());
    }
    // Without the copy the damaged list is all there is of the names in it.
    if kept {
        write_accounts(root_dir, &reg).may_fail("the next start finds them again in the same way");
    }
    let back = reg.accounts.len() - before;
    notes.push(format!(
        "The list of profiles couldn't be read completely. {} found again by their folders. Check the names in Settings.",
        match back {
            0 => "None had to be".to_string(),
            1 => "One was".to_string(),
            n => format!("{n} were"),
        }
    ));
    reg
}

pub(super) fn write_accounts(root_dir: &Path, file: &AccountsFile) -> Result<(), String> {
    let json = serde_json::to_string_pretty(file).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(root_dir)
        .and_then(|_| crate::vault::write_whole(&root_dir.join("accounts.json"), json.as_bytes()))
        .map_err(|e| e.to_string())
}
