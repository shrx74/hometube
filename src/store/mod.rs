//! Everything the app remembers, kept locally in SQLite (`library.db`) on this computer.

mod accounts;
mod channels;
mod data;
mod history;
mod saved;
mod seen;
mod settings;

use crate::api::Video;
use crate::backups::{self, Why};
use crate::db::{Db, DbOp, FeedMeta, Trouble};
use crate::vault::{Key, NewLock};
pub use accounts::AccountMeta;
use accounts::*;
pub use channels::Blocked;
pub use data::{BlockedChannel, Data, List, Note, Profile, Removed, Seen, Sub, NOTE_LETTERS};
pub use seen::History;
use settings::UNREADABLE;
pub use settings::{landings, zoom_step, Settings, ZOOM_MAX, ZOOM_MIN};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

pub struct Store {
    pub data: Data,
    root_dir: PathBuf,
    dir: PathBuf,
    db: Db,
    read_only: bool,
    settings_dirty: bool,
    /// Why the list of profiles couldn't be saved, and when that is tried again.
    list_unsaved: Option<(String, Instant)>,
    pub active_account_id: String,
    pub accounts: Vec<AccountMeta>,
    /// Set while a password protects the library.
    key: Option<Key>,
    /// The last thing taken off Watch later, until the app has offered to put it back.
    pub removed: Option<Removed>,
    /// What the person has to know about the library, until the app has said it.
    pub to_say: Vec<String>,
}

/// Where the app keeps its files.
pub fn default_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or(home)
            .join("HomeTube")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/HomeTube")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or(home.join(".local/share"))
            .join("hometube")
    }
}

/// Default folder for saved video screenshots.
pub fn default_screenshot_dir(data_dir: &Path) -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(h) = home {
        let pics = h.join("Pictures");
        if pics.is_dir() {
            return pics.join("HomeTube");
        }
    }
    data_dir.join("screenshots")
}

impl Store {
    pub fn open(root_dir: &Path, read_only: bool, key: Option<Key>) -> Self {
        let mut notes = Vec::new();
        let mut reg = load_accounts(root_dir, key.as_ref(), read_only, &mut notes);
        if reg.accounts.is_empty() {
            reg.accounts.push(AccountMeta {
                id: "default".into(),
                name: "Default".into(),
                tint: 0,
                bio: String::new(),
            });
        }
        if reg.active.is_empty() || !reg.accounts.iter().any(|a| a.id == reg.active) {
            reg.active = reg.accounts[0].id.clone();
        }
        if let Some(key) = key.as_ref().filter(|_| !read_only) {
            // Finishes the job if the computer went off while a password was being set.
            for dir in every_dir(root_dir, &reg.accounts, Some(key)) {
                match crate::db::finish_sealing(&dir, key) {
                    Ok(said) => notes.extend(said.map(String::from)),
                    Err(e) => {
                        notes.push(format!(
                            "A part of your library isn't encrypted yet, and is still readable in HomeTube's folder. It is tried again at the next start. ({e})"
                        ));
                    }
                }
            }
        }
        let dir = account_dir(root_dir, &reg.active);
        let (db, data) = Db::open(&dir, read_only, key.as_ref());
        // Sync default account display name/tint if user previously customized their profile.
        if let Some(a) = reg.accounts.iter_mut().find(|a| a.id == reg.active) {
            if !data.settings.name.trim().is_empty() && a.name == "Default" {
                a.name = data.settings.name.trim().into();
            }
            if a.tint == 0 && data.settings.tint != 0 {
                a.tint = data.settings.tint;
            }
        }
        let mut store = Self {
            data,
            root_dir: root_dir.to_path_buf(),
            dir,
            db,
            read_only,
            settings_dirty: false,
            list_unsaved: None,
            active_account_id: reg.active,
            accounts: reg.accounts,
            key,
            removed: None,
            to_say: notes,
        };
        store.mind_unread();
        store
    }

    /// Whether there was a proxy or not is unknown, so nothing connects until somebody says.
    pub fn proxy_lost(&self) -> bool {
        self.data.settings.proxy.starts_with(UNREADABLE)
    }

    /// Keeps a copy of what couldn't be read in the library, and says what it was.
    pub(super) fn mind_unread(&mut self) {
        let unread = std::mem::take(&mut self.data.unread);
        if self.read_only || self.unsaved() {
            return;
        }
        for (name, text) in unread.texts {
            self.db.send(DbOp::Keep(name, text));
        }
        if !unread.settings.is_empty() {
            // Written again, or the next start would say the same.
            self.touch();
            let mut said = format!(
                "Some settings couldn't be read: {}. They are back to the usual, or to the more private choice where that matters.",
                unread.settings.join(", ")
            );
            if self.proxy_lost() {
                said +=
                    " HomeTube connects to nothing until you have checked the proxy in Settings.";
            }
            self.to_say.push(said);
        }
    }

    pub fn has_password(&self) -> bool {
        self.key.is_some()
    }

    /// Lets go of the library's file while it is being replaced. Everything has to be in it.
    fn let_go(&mut self) -> Result<Vec<PathBuf>, String> {
        if self.read_only || self.unsaved() {
            return Err("The library can't be written right now.".into());
        }
        if !self.all_saved() {
            return Err(self.why_not_saved());
        }
        self.db = Db::open(&self.dir, true, self.key.as_ref()).0;
        Ok(every_dir(&self.root_dir, &self.accounts, self.key.as_ref()))
    }

    /// Encrypts the libraries of all profiles. The password counts only once every one of them
    /// has been written and read back, and the readable ones go after that. So whenever this is
    /// cut off, the next start finds everything: without a password before that moment, with it
    /// afterwards.
    pub fn set_password(&mut self, new: NewLock) -> Result<(), String> {
        let dirs = self.let_go()?;
        let done = dirs
            .iter()
            .try_for_each(|d| crate::db::seal_dir(d, &new.key))
            .and_then(|_| new.save(&self.root_dir));
        if done.is_ok() {
            self.key = Some(new.key);
            for d in &dirs {
                if let Err(e) = crate::db::drop_readable(d) {
                    self.to_say.push(format!(
                        "Your library is encrypted, but the readable one couldn't be deleted. HomeTube tries again at the next start. ({e})"
                    ));
                }
            }
        } else {
            dirs.iter().for_each(|d| crate::db::forget_vault(d));
        }
        self.db = Db::open(&self.dir, false, self.key.as_ref()).0;
        done.map_err(|e| format!("The password couldn't be set, so everything is as before. ({e})"))
    }

    /// Makes the libraries of all profiles readable again, then takes the password away.
    pub fn remove_password(&mut self) -> Result<(), String> {
        let Some(key) = self.key.clone() else {
            return Ok(());
        };
        let dirs = self.let_go()?;
        let done = dirs
            .iter()
            .try_for_each(|d| crate::db::decrypt_dir(d, &key))
            .and_then(|_| crate::vault::remove(&self.root_dir));
        if done.is_ok() {
            self.key = None;
            dirs.iter().for_each(|d| crate::db::forget_vault(d));
        } else {
            // The password stays, so nothing readable may.
            for d in &dirs {
                if let Err(e) = crate::db::finish_sealing(d, &key) {
                    self.to_say.push(format!(
                        "A readable copy of your library is still in HomeTube's folder. It is deleted at the next start. ({e})"
                    ));
                }
            }
        }
        self.db = Db::open(&self.dir, false, self.key.as_ref()).0;
        done.map_err(|e| format!("The password couldn't be removed, so it stays. ({e})"))
    }

    /// True when the library can't be used: this run saves nothing.
    pub fn unsaved(&self) -> bool {
        self.db.closed().is_some()
    }

    /// Why that is.
    pub fn closed(&self) -> Option<&Trouble> {
        self.db.closed()
    }

    /// The newest of HomeTube's own copies, and its day.
    pub fn newest_copy(&self) -> Option<(PathBuf, String)> {
        backups::newest(&self.dir, self.key.as_ref())
    }

    /// Begins a new library, with a copy or with what could be read of the damaged one. That one
    /// is kept.
    pub fn mend(&mut self, copy: Option<&Path>) -> Result<(), String> {
        let can = matches!(self.closed(), Some(Trouble::Damaged | Trouble::Missing));
        if self.read_only || !can {
            return Err("There is nothing to mend.".into());
        }
        let mut data = self.data.clone();
        if let Some(path) = copy {
            let text = backups::read(path, self.key.as_ref())?;
            data = crate::import::parse_backup_json(&text)?;
            if !self.proxy_lost() {
                data.settings = self.data.settings.clone();
            }
        }
        let not_made = |e| format!("A new library couldn't be made, so nothing was changed. ({e})");
        crate::db::write_beside(&self.dir, &data, self.key.as_ref()).map_err(not_made)?;
        let done = crate::db::exchange(&self.dir);
        self.db = Db::open(&self.dir, false, self.key.as_ref()).0;
        if self.unsaved() {
            return Err(not_made(done.err().unwrap_or_default()));
        }
        self.data = data;
        self.settings_dirty = false;
        Ok(())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Marks settings as modified; queued to SQLite asynchronously.
    pub fn touch(&mut self) {
        if !self.read_only {
            self.settings_dirty = true;
        }
    }

    pub(super) fn all_saved(&mut self) -> bool {
        self.save_if_needed(false);
        self.db.flush()
    }

    #[cfg(test)]
    pub fn flushed(&mut self) -> bool {
        self.all_saved()
    }

    pub(super) fn why_not_saved(&self) -> String {
        let why = self.trouble().unwrap_or_default();
        format!("Something isn't saved yet, so this has to wait. ({why})")
    }

    /// Why saving doesn't work at the moment. It is tried again and again.
    pub fn trouble(&self) -> Option<String> {
        let list = self.list_unsaved.as_ref().map(|(e, _)| e.clone());
        self.db.trouble().or(list)
    }

    /// Something that couldn't be saved and never will be, told once.
    pub fn lost(&self) -> Option<String> {
        self.db.lost()
    }

    pub fn save_if_needed(&mut self, now: bool) {
        if self.read_only {
            return;
        }
        if (self.list_unsaved.as_ref()).is_some_and(|(_, next)| now || Instant::now() >= *next) {
            self.save_accounts_registry();
        }
        if self.settings_dirty {
            self.settings_dirty = false;
            self.db
                .send(DbOp::SaveSettings(Box::new(self.data.settings.clone())));
        }
        if now {
            self.db.flush();
        }
    }

    pub fn save_tabs(&mut self, text: String) {
        self.data.tabs = text.clone();
        self.db.send(DbOp::Keep("tabs", text));
    }

    pub fn save_alerts(&self) {
        if let Ok(text) = serde_json::to_string(&self.data.alerts) {
            self.db.send(DbOp::Keep("alerts", text));
        }
    }

    pub fn waiting(&self) -> bool {
        !self.read_only && (self.settings_dirty || self.list_unsaved.is_some() || self.db.saving())
    }

    /// Replaces the entire library with a backup. What was there before is kept as a backup of
    /// its own first, and without that nothing is replaced.
    pub fn replace_all(&mut self, data: Data) -> Result<(), String> {
        self.put_in_place(data, Why::Restore)
    }

    /// Adds things from elsewhere, all of them or none. There is a copy from before.
    pub fn bring(
        &mut self,
        all: &crate::bring::Brought,
        picks: crate::bring::Picks,
        group: Option<&str>,
    ) -> Result<crate::bring::Added, String> {
        let mut data = self.data.clone();
        let added = all.merge(picks, group, &mut data);
        if added != Default::default() || group.is_some() {
            self.put_in_place(data, Why::Import)?;
        }
        Ok(added)
    }

    fn put_in_place(&mut self, data: Data, why: Why) -> Result<(), String> {
        if self.read_only || self.unsaved() {
            return Err("The library can't be written right now.".into());
        }
        backups::keep(&self.dir, self.key.as_ref(), why, &self.data).map_err(|e| {
            format!("A copy of your library couldn't be saved first, so nothing was changed. ({e})")
        })?;
        self.data = data;
        self.settings_dirty = false;
        self.db.send(DbOp::ReplaceAll(Box::new(self.data.clone())));
        Ok(())
    }

    /// The key of the encrypted library, for reading HomeTube's own copies of it.
    pub fn key(&self) -> Option<Key> {
        self.key.clone()
    }
}
