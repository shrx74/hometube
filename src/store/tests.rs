use super::*;

fn tmp_dir(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "hometube-store-{tag}-{}-{}",
        crate::util::now_ms(),
        std::process::id()
    ))
}

#[test]
fn remembers_between_starts() {
    let dir = tmp_dir("basic");
    let v = Video {
        id: "a".into(),
        length: 100,
        ..Default::default()
    };
    let mut s = Store::open(&dir, false, None);
    s.saw(&v, 0.0);
    s.set_pos("a", 50.0);
    assert!(s.toggle_liked(&v));
    s.save_if_needed(true);
    drop(s);

    let again = Store::open(&dir, false, None);
    assert!(again.is_liked("a"));
    assert_eq!(again.progress(&v), Some(0.5));
    assert_eq!(again.resume_at(&v), 50.0);
    assert_eq!(again.data.settings.zoom_clamped(), 1.0);
    drop(again);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zoom_defaults_clamps_and_persists() {
    let dir = tmp_dir("zoom");
    let mut s = Store::open(&dir, false, None);
    assert_eq!(s.data.settings.zoom_clamped(), 1.0);
    s.data.settings.zoom = 10.0;
    assert_eq!(s.data.settings.zoom_clamped(), ZOOM_MAX);
    s.data.settings.zoom = 0.1;
    assert_eq!(s.data.settings.zoom_clamped(), ZOOM_MIN);
    s.data.settings.zoom = f32::NAN;
    assert_eq!(s.data.settings.zoom_clamped(), 1.0);
    s.data.settings.zoom = 1.25;
    s.touch();
    s.save_if_needed(true);
    drop(s);

    let again = Store::open(&dir, false, None);
    assert_eq!(again.data.settings.zoom_clamped(), 1.25);
    drop(again);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn playlist_reordering_and_watch_state_persist() {
    let dir = tmp_dir("pl");
    let v1 = Video {
        id: "v1".into(),
        title: "First".into(),
        length: 120,
        ..Default::default()
    };
    let v2 = Video {
        id: "v2".into(),
        title: "Second".into(),
        length: 240,
        ..Default::default()
    };
    let mut s = Store::open(&dir, false, None);
    let pid = s.new_list_with_videos("My List", vec![v1.clone(), v2.clone()]);
    assert!(s.move_in_list(&pid, "v2", -1));
    s.rename_list(&pid, "Renamed List");

    assert!(!s.is_watched("v1"));
    s.set_watched(&v1, true);
    assert!(s.is_watched("v1"));
    assert_eq!(s.watched(), std::collections::HashSet::from(["v1"]));
    assert_eq!(s.progress(&v1), Some(1.0));
    s.set_watched(&v1, false);
    assert!(!s.is_watched("v1"));
    assert!(s.watched().is_empty(), "though it is still in the history");
    s.set_watched(&v2, true);
    s.save_if_needed(true);
    drop(s);

    let again = Store::open(&dir, false, None);
    assert_eq!(again.data.lists[0].name, "Renamed List");
    assert_eq!(again.data.lists[0].videos[0].id, "v2");
    assert_eq!(again.data.lists[0].videos[1].id, "v1");
    assert!(again.is_watched("v2"));
    assert!(!again.is_watched("v1"));
    drop(again);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn blocking_keywords_channels_and_profiles_work() {
    let dir = tmp_dir("filter");
    let mut s = Store::open(&dir, false, None);
    s.block_channel("UCbad", "Spammer");
    assert!(s.add_blocked_keyword("clickbait"));
    assert!(!s.add_blocked_keyword("CLICKBAIT"));

    let bad_ch = Video {
        id: "1".into(),
        title: "Normal title".into(),
        author_id: "UCbad".into(),
        ..Default::default()
    };
    let bad_kw = Video {
        id: "2".into(),
        title: "TOP 10 ClickBait Moments".into(),
        author_id: "UCok".into(),
        ..Default::default()
    };
    let good = Video {
        id: "3".into(),
        title: "Rust Async Explained".into(),
        author_id: "UCok".into(),
        ..Default::default()
    };
    assert!(s.blocked().has(&bad_ch));
    assert!(s.blocked().has(&bad_kw));
    assert!(!s.blocked().has(&good));
    // Neither an empty word nor a video without a channel blocks anything.
    s.data.blocked_keywords.push(String::new());
    s.data.blocked_channels.push(BlockedChannel::default());
    let nobody = Video {
        title: "No channel given".into(),
        ..Default::default()
    };
    assert!(!s.blocked().has(&good) && !s.blocked().has(&nobody));
    s.data.blocked_keywords.pop();
    s.data.blocked_channels.pop();

    s.toggle_sub(Sub {
        id: "UCa".into(),
        name: "Alpha".into(),
        avatar: String::new(),
    });
    s.toggle_sub(Sub {
        id: "UCb".into(),
        name: "Beta".into(),
        avatar: String::new(),
    });
    let p = s.create_profile("Tech", 2);
    s.set_sub_in_profile(&p, "UCa", true);
    s.data.settings.active_profile = p.clone();
    s.touch();
    assert_eq!(s.active_subs().len(), 1);
    assert_eq!(s.active_subs()[0].id, "UCa");
    s.save_if_needed(true);
    drop(s);

    let again = Store::open(&dir, false, None);
    assert_eq!(again.data.profiles.len(), 1);
    assert_eq!(again.active_subs().len(), 1);
    assert!(again.blocked().has(&bad_kw));
    drop(again);
    let _ = std::fs::remove_dir_all(&dir);
}

/// It opens under the same password, so it has to lock as soon as the one it was made from.
#[test]
fn a_new_profile_gives_away_no_more_than_the_one_before() {
    let dir = std::env::temp_dir().join(format!("hometube-careful-{}", crate::util::now_ms()));
    let mut s = Store::open(&dir, false, None);
    s.data.settings.lock_after = 5;
    s.data.settings.keep_history = false;
    s.data.settings.sponsor_block = false;
    let id = s.create_account("Work", 1, "");
    assert!(s.switch_account(&id));
    let new = &s.data.settings;
    assert_eq!(new.lock_after, 5);
    assert!(!new.keep_history && !new.sponsor_block);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn isolated_multi_profile_accounts_switch_and_persist() {
    let dir = tmp_dir("accounts");
    let mut s = Store::open(&dir, false, None);
    s.toggle_sub(Sub {
        id: "UCmain".into(),
        name: "Main Channel".into(),
        avatar: String::new(),
    });
    s.new_list("Main List", None);
    s.save_if_needed(true);

    let work_id = s.create_account("Work", 3, "Coding & talks");
    assert!(s.switch_account(&work_id));
    assert!(s.data.subs.is_empty());
    assert!(s.data.lists.is_empty());
    s.toggle_sub(Sub {
        id: "UCwork".into(),
        name: "Work Channel".into(),
        avatar: String::new(),
    });
    s.save_if_needed(true);

    // Switch back to default: original data is untouched and Work's sub is isolated.
    assert!(s.switch_account("default"));
    assert_eq!(s.data.subs.len(), 1);
    assert_eq!(s.data.subs[0].id, "UCmain");
    assert_eq!(s.data.lists.len(), 1);

    // Switching to Work again restores Work's isolated data.
    assert!(s.switch_account(&work_id));
    assert_eq!(s.data.subs.len(), 1);
    assert_eq!(s.data.subs[0].id, "UCwork");

    // Deleting Work switches back to default and removes its directory.
    assert!(s.delete_account(&work_id));
    assert_eq!(s.active_account_id, "default");
    assert_eq!(s.accounts.len(), 1);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn remove_search_history_item_persists() {
    let dir = tmp_dir("search-del");
    let mut s = Store::open(&dir, false, None);
    s.searched("rust gui");
    s.searched("invidious api");
    s.searched("catppuccin");
    assert_eq!(s.data.searches.len(), 3);

    s.remove_search("invidious api");
    assert_eq!(s.data.searches, vec!["catppuccin", "rust gui"]);
    s.save_if_needed(true);
    drop(s);

    let again = Store::open(&dir, false, None);
    assert_eq!(again.data.searches, vec!["catppuccin", "rust gui"]);
    drop(again);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn searched_respects_keep_history_and_clear_history_clears_searches() {
    let dir = tmp_dir("search-privacy");
    let v = Video {
        id: "vid1".into(),
        title: "Sample".into(),
        length: 60,
        ..Default::default()
    };
    let mut s = Store::open(&dir, false, None);
    assert!(s.data.settings.keep_history);
    assert!(s.data.settings.hover_previews);
    assert!(!s.data.settings.hide_logo);
    assert!(!s.data.settings.sponsor_quiet);
    assert!(!s.data.settings.strict_server_only);
    assert!(s.data.settings.search_suggestions);

    // With keep_history == true, searches are recorded.
    s.searched("recorded query");
    assert_eq!(s.data.searches, vec!["recorded query"]);

    // With keep_history == false, searches are ignored and not persisted.
    s.data.settings.keep_history = false;
    s.touch();
    s.searched("ignored query");
    assert_eq!(s.data.searches, vec!["recorded query"]);

    // Re-enable keep_history, record watch history + another search, then clear_history.
    s.data.settings.keep_history = true;
    s.touch();
    s.saw(&v, 10.0);
    s.searched("second query");
    assert_eq!(s.data.history.len(), 1);
    assert_eq!(s.data.searches, vec!["second query", "recorded query"]);

    s.clear_history();
    assert!(s.data.history.is_empty());
    assert!(s.data.searches.is_empty());
    s.save_if_needed(true);
    drop(s);

    let again = Store::open(&dir, false, None);
    assert!(again.data.history.is_empty());
    assert!(again.data.searches.is_empty());
    drop(again);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Years of videos: all of them show, also after a restart, and all of them are in a backup.
#[test]
fn a_long_history_is_kept_whole() {
    const MANY: usize = 3500;
    let dir = tmp_dir("long-history");
    let video = |n: usize| Video {
        id: format!("long{n:07}"),
        length: 100,
        ..Default::default()
    };
    let mut s = Store::open(&dir, false, None);
    let history = (0..MANY).rev().map(|n| Seen {
        video: video(n),
        at: n as i64 + 1,
        pos: 50.0,
        watched: false,
    });
    let data = Data {
        history: history.collect(),
        ..s.data.clone()
    };
    s.replace_all(data).unwrap();
    s.saw(&video(MANY), 20.0);
    s.set_watched(&video(MANY + 1), true);
    assert_eq!(s.data.history.len(), MANY + 2);
    s.save_if_needed(true);
    drop(s);

    let mut s = Store::open(&dir, false, None);
    assert_eq!(s.data.history.len(), MANY + 2);
    assert_eq!(s.data.history[MANY + 1].video.id, "long0000000");
    assert_eq!(s.resume_at(&video(0)), 50.0);
    let copy = serde_json::to_string(&s.data).unwrap();
    let copy = crate::import::parse_backup_json(&copy).unwrap();
    assert_eq!(copy.history.len(), MANY + 2);
    s.forget_seen("long0000000");
    s.save_if_needed(true);
    drop(s);
    let s = Store::open(&dir, false, None);
    assert_eq!(s.data.history.len(), MANY + 1);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reorder_in_list_moves_validates_and_persists() {
    let dir = tmp_dir("reorder");
    let v = |id: &str| Video {
        id: id.into(),
        title: id.into(),
        ..Default::default()
    };
    let mut s = Store::open(&dir, false, None);
    let pid = s.new_list_with_videos("Order", vec![v("a"), v("b"), v("c"), v("d")]);

    // Reject out-of-bounds, unknown list, and no-op moves.
    assert!(!s.reorder_in_list("missing", 0, 1));
    assert!(!s.reorder_in_list(&pid, 4, 1));
    assert!(!s.reorder_in_list(&pid, 1, 4));
    assert!(!s.reorder_in_list(&pid, 2, 2));

    // Move forward: a,b,c,d -> b,c,a,d
    assert!(s.reorder_in_list(&pid, 0, 2));
    let ids: Vec<&str> = s.data.lists[0]
        .videos
        .iter()
        .map(|x| x.id.as_str())
        .collect();
    assert_eq!(ids, vec!["b", "c", "a", "d"]);

    // Move backward: b,c,a,d -> b,d,c,a
    assert!(s.reorder_in_list(&pid, 3, 1));
    let ids: Vec<&str> = s.data.lists[0]
        .videos
        .iter()
        .map(|x| x.id.as_str())
        .collect();
    assert_eq!(ids, vec!["b", "d", "c", "a"]);

    s.save_if_needed(true);
    drop(s);

    let again = Store::open(&dir, false, None);
    let ids: Vec<&str> = again.data.lists[0]
        .videos
        .iter()
        .map(|x| x.id.as_str())
        .collect();
    assert_eq!(ids, vec!["b", "d", "c", "a"]);
    drop(again);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn is_in_list_and_is_saved_anywhere_track_later_and_lists() {
    let dir = tmp_dir("saved-anywhere");
    let v1 = Video {
        id: "v1".into(),
        ..Default::default()
    };
    let v2 = Video {
        id: "v2".into(),
        ..Default::default()
    };
    let v3 = Video {
        id: "v3".into(),
        ..Default::default()
    };
    let mut s = Store::open(&dir, false, None);
    let pid = s.new_list("Favorites", Some(&v2));
    assert!(s.find_list_by_name("  favorites  ").is_some());
    assert!(s.find_list_by_name("Other").is_none());

    s.toggle_later(&v1);
    assert!(s.is_later("v1"));
    assert!(s.is_saved_anywhere("v1"));
    assert!(!s.is_in_list(&pid, "v1"));

    assert!(s.is_in_list(&pid, "v2"));
    assert!(s.is_saved_anywhere("v2"));
    assert!(!s.is_later("v2"));

    assert!(!s.is_saved_anywhere(&v3.id));
    assert!(!s.is_in_list(&pid, &v3.id));

    s.toggle_later(&v1);
    assert!(!s.is_saved_anywhere("v1"));

    s.toggle_in_list(&pid, &v2);
    assert!(!s.is_in_list(&pid, "v2"));
    assert!(!s.is_saved_anywhere("v2"));

    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_remote_playlist_creates_then_merges_without_duplicates() {
    let dir = tmp_dir("remote-pl");
    let v = |id: &str| Video {
        id: id.into(),
        title: id.into(),
        ..Default::default()
    };
    let mut s = Store::open(&dir, false, None);

    let (id1, added1, merged1) = s.save_remote_playlist("  Rust Talks  ", vec![v("a"), v("b")]);
    assert!(!merged1);
    assert_eq!(added1, 2);

    let (id2, added2, merged2) =
        s.save_remote_playlist("rust talks", vec![v("b"), v("c"), v("a"), v("d")]);
    assert!(merged2);
    assert_eq!(id1, id2);
    assert_eq!(added2, 2);

    // Saving identical items again adds zero and stays merged.
    let (id3, added3, merged3) = s.save_remote_playlist("RUST TALKS", vec![v("a"), v("c")]);
    assert!(merged3);
    assert_eq!(id1, id3);
    assert_eq!(added3, 0);

    s.save_if_needed(true);
    drop(s);

    let again = Store::open(&dir, false, None);
    assert_eq!(again.data.lists.len(), 1);
    assert_eq!(again.data.lists[0].name, "Rust Talks");
    let ids: Vec<&str> = again.data.lists[0]
        .videos
        .iter()
        .map(|x| x.id.as_str())
        .collect();
    assert_eq!(ids, vec!["a", "b", "c", "d"]);
    drop(again);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn notes_live_on_watch_later_and_come_back_with_undo() {
    let dir = tmp_dir("notes");
    let v = |id: &str| Video {
        id: id.into(),
        title: id.into(),
        ..Default::default()
    };
    let mut s = Store::open(&dir, false, None);
    s.toggle_later(&v("a"));
    s.toggle_later(&v("b"));
    s.toggle_later(&v("c"));
    assert!(!s.add_note(&v("b"), 62.0, " the good part "));
    assert!(!s.add_note(&v("b"), -1.0, "show this to Sam"));
    assert!(
        s.add_note(&v("d"), 3.0, "new"),
        "saving a note saves the video"
    );
    let notes = s.notes_of("b");
    assert_eq!(
        (notes[0].at, notes[1].text.as_str()),
        (-1.0, "the good part")
    );

    s.removed = None;
    s.remove_from_saved("later", "b");
    assert!(s.notes_of("b").is_empty());
    let gone = s.removed.take().unwrap();
    s.put_back(gone);
    drop(s);
    let mut s = Store::open(&dir, false, None);
    let ids: Vec<_> = s.data.later.iter().map(|v| v.id.clone()).collect();
    assert_eq!(ids, ["d", "c", "b", "a"], "back in its old place");
    assert_eq!(s.notes_of("b").len(), 2);

    let id = s.notes_of("b")[1].id.clone();
    s.edit_note(&id, 65.0, "better");
    assert_eq!(s.notes_of("b")[1].text, "better");
    s.delete_note(&id);
    assert_eq!(s.notes_of("b").len(), 1);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_password_covers_every_profile() {
    let dir = tmp_dir("password");
    let mut s = Store::open(&dir, false, None);
    s.new_list("Mine", None);
    let other = s.create_account("Other", 1, "");
    let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
    s.set_password(new).unwrap();
    s.new_list("Later", None);
    let third = s.create_account("Third", 1, "");
    assert!(s.switch_account(&other));
    s.new_list("Theirs", None);
    drop(s);
    for d in [
        dir.clone(),
        account_dir(&dir, &other),
        account_dir(&dir, &third),
    ] {
        assert!(!d.join("library.db").exists(), "{d:?}");
        assert!(d.join("library.vault").exists(), "{d:?}");
    }
    let key = crate::vault::unlock(&dir, "a password").unwrap();
    let mut s = Store::open(&dir, false, Some(key));
    assert_eq!(s.data.lists[0].name, "Theirs");
    assert_eq!(s.account_counts("default").1, 2);
    s.remove_password().unwrap();
    assert!(!crate::vault::is_locked(&dir));
    s.new_list("After", None);
    drop(s);
    let mut s = Store::open(&dir, false, None);
    assert_eq!(s.data.lists.len(), 2);
    assert!(s.switch_account("default"));
    assert_eq!(s.data.lists.len(), 2);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two profiles with something in each, the second one in use.
fn two_profiles(dir: &Path) -> String {
    let mut s = Store::open(dir, false, None);
    s.new_list("Mine", None);
    let other = s.create_account("Other", 1, "");
    assert!(s.switch_account(&other));
    s.data.settings.strict_server_only = true;
    s.touch();
    s.new_list("Theirs", None);
    s.save_if_needed(true);
    other
}

/// Both libraries are whole, with the lock as it is now, and nothing says otherwise.
fn all_there(dir: &Path, password: &str) -> Result<(), String> {
    let key = crate::vault::is_locked(dir)
        .then(|| crate::vault::unlock(dir, password).map_err(|e| format!("{e:?}")))
        .transpose()?;
    let mut s = Store::open(dir, false, key);
    for want in ["Theirs", "Mine"] {
        let id = match want {
            "Mine" => "default".to_string(),
            _ => s.accounts[1].id.clone(),
        };
        s.switch_account(&id);
        let lists: Vec<_> = s.data.lists.iter().map(|l| l.name.clone()).collect();
        if s.unsaved() || lists != [want] {
            return Err(format!("{want}: {lists:?}, unsaved {}", s.unsaved()));
        }
    }
    Ok(())
}

fn set_password(s: &mut Store, dir: &Path) -> Result<(), String> {
    let new = crate::vault::prepare(dir, "a password", &Default::default())?;
    s.set_password(new)
}

/// A folder where a file has to be written, as a full disk would stop it.
fn in_the_way(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap().to_os_string();
    name.push(".tmp");
    let p = file.with_file_name(name);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn a_password_that_cannot_be_set_loses_nothing() {
    let dir = tmp_dir("nopass");
    let other = two_profiles(&dir);
    let theirs = account_dir(&dir, &other);
    // Room for the first profile but not the second, nor to undo the first.
    let a = in_the_way(&theirs.join("library.vault"));
    let b = in_the_way(&dir.join("library.db"));
    let mut s = Store::open(&dir, false, None);
    let said = set_password(&mut s, &dir);
    // Room again, and the app goes on being used.
    std::fs::remove_dir(a).unwrap();
    std::fs::remove_dir(b).unwrap();
    s.searched("something");
    drop(s);
    for start in 1..=2 {
        assert_eq!(all_there(&dir, "a password"), Ok(()), "start {start}");
    }
    assert!(said.is_err());
    assert!(!crate::vault::is_locked(&dir), "it said no");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The lock is there but the library isn't encrypted yet, and there is no room for that:
/// how an older HomeTube left it when it was cut off.
#[test]
fn a_library_without_room_to_encrypt_it_still_opens() {
    let dir = tmp_dir("noroom");
    two_profiles(&dir);
    let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
    new.save(&dir).unwrap();
    let block = in_the_way(&dir.join("library.vault"));
    assert_eq!(all_there(&dir, "a password"), Ok(()), "no room");
    std::fs::remove_dir(&block).unwrap();
    assert_eq!(all_there(&dir, "a password"), Ok(()), "room again");
    assert_eq!(all_there(&dir, "a password"), Ok(()), "once more");
    assert!(!dir.join("library.db").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Cut off after each step of setting and of removing a password.
#[test]
fn a_cut_off_password_change_leaves_everything() {
    use crate::db::{decrypt_dir, drop_readable, forget_vault, seal_dir};
    for steps in 0..=12 {
        let dir = tmp_dir(&format!("cut{steps}"));
        let other = two_profiles(&dir);
        let theirs = account_dir(&dir, &other);
        let dirs = [&dir, &theirs];
        let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
        let mut left = steps;
        let mut step = |f: &dyn Fn() -> Result<(), String>| {
            if left > 0 {
                left -= 1;
                f().unwrap();
            }
        };
        step(&|| seal_dir(dirs[0], &new.key));
        step(&|| seal_dir(dirs[1], &new.key));
        step(&|| new.save(&dir));
        step(&|| drop_readable(dirs[0]));
        step(&|| drop_readable(dirs[1]));
        step(&|| decrypt_dir(dirs[0], &new.key));
        step(&|| decrypt_dir(dirs[1], &new.key));
        step(&|| std::fs::remove_file(dir.join("lock.json")).map_err(|e| e.to_string()));
        step(&|| crate::vault::remove(&dir));
        step(&|| {
            forget_vault(dirs[0]);
            Ok(())
        });
        step(&|| {
            forget_vault(dirs[1]);
            Ok(())
        });
        assert_eq!(all_there(&dir, "a password"), Ok(()), "after {steps} steps");
        assert_eq!(all_there(&dir, "a password"), Ok(()), "{steps}, again");
        if crate::vault::is_locked(&dir) {
            let left = dirs.iter().any(|d| d.join("library.db").exists());
            assert!(!left, "readable after {steps} steps");
        } else {
            // And a password can be set from there.
            let mut s = Store::open(&dir, false, None);
            assert_eq!(set_password(&mut s, &dir), Ok(()), "after {steps} steps");
            drop(s);
            assert_eq!(
                all_there(&dir, "a password"),
                Ok(()),
                "{steps}, new password"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// An encrypted library from an earlier password, left behind when that was removed.
#[test]
fn a_left_over_encrypted_library_is_no_obstacle() {
    let dir = tmp_dir("leftover");
    two_profiles(&dir);
    let mut s = Store::open(&dir, false, None);
    set_password(&mut s, &dir).unwrap();
    let old = std::fs::read(dir.join("library.vault")).unwrap();
    s.remove_password().unwrap();
    drop(s);
    std::fs::write(dir.join("library.vault"), &old).unwrap();
    let mut s = Store::open(&dir, false, None);
    assert_eq!(set_password(&mut s, &dir), Ok(()));
    drop(s);
    assert_eq!(all_there(&dir, "a password"), Ok(()));

    // The same where an older HomeTube already locked the person out.
    let mut s = Store::open(&dir, false, crate::vault::unlock(&dir, "a password").ok());
    s.remove_password().unwrap();
    drop(s);
    std::fs::write(dir.join("library.vault"), &old).unwrap();
    let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
    new.save(&dir).unwrap();
    assert_eq!(all_there(&dir, "a password"), Ok(()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_password_that_cannot_be_removed_leaves_nothing_readable() {
    let dir = tmp_dir("stays");
    let other = two_profiles(&dir);
    let mut s = Store::open(&dir, false, None);
    set_password(&mut s, &dir).unwrap();
    let theirs = account_dir(&dir, &other);
    let block = in_the_way(&theirs.join("library.db"));
    assert!(s.remove_password().is_err());
    assert!(s.has_password() && !s.unsaved());
    drop(s);
    assert!(!dir.join("library.db").exists(), "the one already done");
    std::fs::remove_dir(block).unwrap();
    // Half a file from an older HomeTube that was cut off here.
    std::fs::write(theirs.join("library.db.tmp"), "SQLite format 3").unwrap();
    assert_eq!(all_there(&dir, "a password"), Ok(()));
    assert!(!theirs.join("library.db.tmp").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Somebody put an old copy back while a password was set.
#[test]
fn a_readable_library_beside_the_encrypted_one_is_kept_encrypted() {
    let dir = tmp_dir("beside");
    let mut s = Store::open(&dir, false, None);
    s.new_list("From the copy", None);
    s.save_if_needed(true);
    drop(s);
    let old = std::fs::read(dir.join("library.db")).unwrap();
    let mut s = Store::open(&dir, false, None);
    set_password(&mut s, &dir).unwrap();
    s.new_list("Newer", None);
    drop(s);
    std::fs::write(dir.join("library.db"), old).unwrap();
    let key = crate::vault::unlock(&dir, "a password").unwrap();
    let s = Store::open(&dir, false, Some(key));
    assert_eq!(s.data.lists.len(), 2);
    assert!(!s.to_say.is_empty(), "and says so");
    assert!(!dir.join("library.db").exists());
    let kept = copies(&dir);
    let found = kept.iter().filter(|n| n.starts_with("found-")).count();
    assert_eq!(found, 1);
    assert!(kept.iter().all(|n| n.ends_with(".vault")));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_was_there_before_a_restore_is_kept() {
    for password in [false, true] {
        let dir = tmp_dir("restore");
        let mut s = Store::open(&dir, false, None);
        s.new_list("Before", None);
        if password {
            set_password(&mut s, &dir).unwrap();
        }
        let mut new = Data::default();
        new.searches.push("from the backup".into());
        // Today's copy is made meanwhile, and isn't what this is about.
        assert!(s.all_saved());
        let _ = std::fs::remove_dir_all(dir.join("backups"));
        // Nowhere to put the copy: then nothing is replaced.
        std::fs::write(dir.join("backups"), "").unwrap();
        assert!(s.replace_all(new.clone()).is_err());
        assert_eq!(s.data.lists.len(), 1);
        std::fs::remove_file(dir.join("backups")).unwrap();

        s.replace_all(new).unwrap();
        assert_eq!((s.data.lists.len(), s.data.searches.len()), (0, 1));
        // Today's own copy may be there or on its way, too.
        let kept = copies(&dir);
        let copy = kept.iter().find(|n| n.starts_with("before-restore"));
        let copy = dir.join("backups").join(copy.unwrap());
        let raw = std::fs::read(&copy).unwrap();
        assert_eq!(raw.windows(6).any(|w| w == b"Before"), !password);
        // And it can be restored in turn.
        let text = backups::read(&copy, s.key().as_ref()).unwrap();
        s.replace_all(crate::import::parse_backup_json(&text).unwrap())
            .unwrap();
        drop(s);
        let key = password.then(|| crate::vault::unlock(&dir, "a password").unwrap());
        let s = Store::open(&dir, false, key);
        assert_eq!(s.data.lists[0].name, "Before");
        let kept = copies(&dir);
        let before = kept.iter().filter(|n| n.starts_with("before-restore"));
        assert_eq!(before.count(), 2);
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Runs SQL on a library that isn't open.
fn sql(dir: &Path, text: &str) {
    let c = rusqlite::Connection::open(dir.join("library.db")).unwrap();
    c.execute_batch(text).unwrap();
}

#[test]
fn one_bad_setting_costs_only_itself() {
    let dir = tmp_dir("badset");
    let mut s = Store::open(&dir, false, None);
    s.data.settings.theme = "nord".into();
    s.data.settings.proxy = "socks5h://127.0.0.1:9050".into();
    s.data.settings.strict_server_only = true;
    s.data.settings.keep_history = false;
    s.data.settings.dl.height = 720;
    s.touch();
    s.save_if_needed(true);
    drop(s);
    let set = |key: &str, value: &str| {
        sql(
            &dir,
            &format!("UPDATE settings SET value = json_set(value, '$.{key}', json('{value}')) WHERE key = 'app'"),
        )
    };
    for (key, value) in [
        ("zoom", "null"),
        ("zoom", "1e300"),
        ("quality", "\"best\""),
        ("dl.container", "4"),
    ] {
        set(key, value);
        let mut s = Store::open(&dir, false, None);
        let st = &s.data.settings;
        assert_eq!(st.theme, "nord", "{key}: {value}");
        assert_eq!(st.proxy, "socks5h://127.0.0.1:9050");
        assert!(st.strict_server_only && !st.keep_history);
        assert_eq!((st.zoom, st.quality, st.dl.height), (1.0, 1080, 720));
        assert!(!s.to_say.is_empty(), "and it is said");
        assert!(s.to_say[0].contains(key));
        s.save_if_needed(true);
        drop(s);
        let again = Store::open(&dir, false, None);
        assert!(again.to_say.is_empty(), "but only once");
        assert_eq!(again.data.settings.theme, "nord");
    }
    let c = rusqlite::Connection::open(dir.join("library.db")).unwrap();
    let copy: String = c
        .query_row(
            "SELECT value FROM settings WHERE key = 'app-unread'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(copy.contains("\"container\":4"), "what was there is kept");
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_cannot_be_read_is_never_less_private() {
    for (json, all) in [
        (r#"{"proxy": 9050, "theme": "nord"}"#, false),
        (r#"{"proxy": null, "theme": "nord"}"#, false),
        (r#"{"proxy": "socks5h://127.0.0.1:90"#, true),
        ("7", true),
        ("", true),
    ] {
        let (s, bad) = Settings::read(json);
        assert!(!bad.is_empty());
        assert!(
            crate::net::validate_proxy(&s.proxy).is_err(),
            "{json} became {:?}",
            s.proxy
        );
        assert_eq!(s.strict_server_only && !s.keep_history, all, "{json}");
        assert_eq!(s.lock_after > 0, all, "{json}");
    }
    let (s, _) = Settings::read(
        r#"{"strict_server_only": 1, "keep_history": "no", "lock_after": -1, "discord": 0}"#,
    );
    assert!(s.strict_server_only && !s.keep_history && !s.discord);
    assert_eq!((s.lock_after, s.proxy.as_str()), (5, ""));
    // Nothing is wrong with what isn't there.
    assert_eq!(Settings::read("{}"), (Settings::default(), Vec::new()));
}

#[test]
fn profiles_come_back_when_their_list_is_damaged() {
    let dir = tmp_dir("badacc");
    let other = two_profiles(&dir);
    let list = dir.join("accounts.json");
    let good = std::fs::read_to_string(&list).unwrap();
    let bad_tint = good.replacen("\"tint\": 1", "\"tint\": -1", 1);
    assert_ne!(good, bad_tint);
    for damaged in [&bad_tint, "{ \"active\": \"acc", "", "[]", "null"] {
        std::fs::write(&list, damaged).unwrap();
        let mut s = Store::open(&dir, false, None);
        let ids: Vec<_> = s.accounts.iter().map(|a| a.id.clone()).collect();
        assert_eq!(ids, ["default".to_string(), other.clone()], "{damaged}");
        assert_eq!(s.accounts[1].name, "Other", "{damaged}");
        assert!(!s.to_say.is_empty());
        s.switch_account(&other);
        assert_eq!(s.data.lists[0].name, "Theirs");
        drop(s);
        if !damaged.is_empty() {
            let copy = std::fs::read_to_string(dir.join("accounts.json.unread")).unwrap();
            assert_eq!(copy, *damaged);
        }
        assert!(Store::open(&dir, false, None).to_say.is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_list_of_profiles_that_could_not_be_saved_is_tried_again() {
    let dir = tmp_dir("listagain");
    let mut s = Store::open(&dir, false, None);
    let block = in_the_way(&dir.join("accounts.json"));
    s.create_account("Other", 1, "");
    assert!(s.trouble().is_some() && s.waiting());
    std::fs::remove_dir(block).unwrap();
    s.save_if_needed(true);
    assert!(s.trouble().is_none());
    drop(s);
    assert_eq!(Store::open(&dir, false, None).accounts.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_library_goes_on_with_what_is_left() {
    for password in [false, true] {
        let dir = tmp_dir("mend");
        let mut s = Store::open(&dir, false, None);
        for i in 0..200 {
            s.toggle_sub(Sub {
                id: format!("UC{i}"),
                ..Default::default()
            });
        }
        s.searched("a word");
        assert!(s.all_saved());
        drop(s);
        sql(&dir, "DROP TABLE searches;");
        if password {
            // The encrypted one holds the same damage.
            let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
            crate::db::seal_dir(&dir, &new.key).unwrap();
            new.save(&dir).unwrap();
            crate::db::drop_readable(&dir).unwrap();
        }
        let key = || password.then(|| crate::vault::unlock(&dir, "a password").unwrap());
        let mut s = Store::open(&dir, false, key());
        assert_eq!(s.closed(), Some(&Trouble::Damaged));
        assert_eq!(s.data.subs.len(), 200, "what can be read is shown");
        s.mend(None).unwrap();
        assert!(!s.unsaved());
        s.new_list("After", None);
        drop(s);
        let kept = std::fs::read_dir(dir.join("backups")).unwrap().count();
        assert!(kept > 0, "the damaged file is kept");
        let s = Store::open(&dir, false, key());
        assert!(!s.unsaved());
        assert_eq!((s.data.subs.len(), s.data.lists.len()), (200, 1));
        assert_eq!(dir.join("library.db").exists(), !password);
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn the_old_library_stays_when_the_new_one_is_gone() {
    let dir = tmp_dir("goneready");
    let mut s = Store::open(&dir, false, None);
    s.new_list("Mine", None);
    assert!(s.all_saved());
    drop(s);
    assert!(crate::db::exchange(&dir).is_err());
    let s = Store::open(&dir, false, None);
    assert!(s.data.lists.iter().any(|l| l.name == "Mine"));
}

/// Killed at any moment, or with no room on the disk: the person's words and their proxy are there
/// at the next start, or it is said that something is wrong.
#[test]
fn beginning_again_can_be_cut_off_anywhere() {
    for password in [false, true] {
        for step in 0..5 {
            let dir = tmp_dir("cutmend");
            let mut s = Store::open(&dir, false, None);
            s.data.settings.proxy = "socks5h://127.0.0.1:9050".into();
            s.touch();
            s.searched("a word");
            s.new_list("Mine", None);
            assert!(s.all_saved());
            drop(s);
            sql(&dir, "DROP TABLE searches;");
            if password {
                let new = crate::vault::prepare(&dir, "a password", &Default::default()).unwrap();
                crate::db::seal_dir(&dir, &new.key).unwrap();
                new.save(&dir).unwrap();
                crate::db::drop_readable(&dir).unwrap();
            }
            let key = password.then(|| crate::vault::unlock(&dir, "a password").unwrap());
            let mut s = Store::open(&dir, false, key.clone());
            assert_eq!(s.closed(), Some(&Trouble::Damaged));
            let file = if password {
                "library.vault"
            } else {
                "library.db"
            };
            let beside = || crate::db::write_beside(&dir, &s.data, key.as_ref()).unwrap();
            match step {
                0 => {
                    // Something is in the way of the new one, as a full disk would be.
                    std::fs::write(dir.join("library.half"), "").unwrap();
                    let said = s.mend(None).unwrap_err();
                    assert!(said.contains("nothing was changed"), "{said}");
                    std::fs::remove_file(dir.join("library.half")).unwrap();
                }
                1 => {
                    beside();
                    std::fs::rename(dir.join("library.ready"), dir.join("library.half")).unwrap();
                }
                2 => beside(),
                3 => {
                    beside();
                    crate::db::put_aside(&dir).unwrap();
                }
                _ => {
                    // Between the library and its log, which must not get into the new one.
                    beside();
                    std::fs::write(dir.join("library.db-wal"), "old").unwrap();
                    std::fs::create_dir_all(dir.join("backups")).unwrap();
                    std::fs::rename(dir.join(file), dir.join("backups/old")).unwrap();
                }
            }
            drop(s);
            let mut s = Store::open(&dir, false, key.clone());
            assert_eq!(s.closed().is_some(), step < 3, "{step}");
            if step < 3 {
                s.mend(None).unwrap();
            }
            for _ in 0..2 {
                assert_eq!(s.data.settings.proxy, "socks5h://127.0.0.1:9050");
                assert_eq!(s.data.lists.len(), 1);
                assert!(s.closed().is_none());
                drop(s);
                s = Store::open(&dir, false, key.clone());
            }
            assert!(!dir.join("library.half").exists() && !dir.join("library.ready").exists());
            assert_eq!(dir.join("library.db").exists(), !password);
            drop(s);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

fn copies(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir.join("backups"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().into_string().unwrap())
        .collect();
    out.sort();
    out
}

#[test]
fn a_copy_a_day_is_kept_and_can_take_the_place_of_a_lost_library() {
    for password in [false, true] {
        let dir = tmp_dir("daily");
        let mut s = Store::open(&dir, false, None);
        s.new_list("Mine", None);
        s.data.settings.proxy = "socks5h://127.0.0.1:9050".into();
        s.touch();
        assert!(s.all_saved());
        drop(s);
        assert!(copies(&dir).is_empty(), "nothing in it yet");
        // Older ones, of which the oldest have to go.
        std::fs::create_dir_all(dir.join("backups")).unwrap();
        for day in 10..17 {
            let old = dir.join(format!("backups/library-2020-01-{day}-101500-1.json"));
            std::fs::write(old, "{}").unwrap();
        }
        for _ in 0..3 {
            drop(Store::open(&dir, false, None));
        }
        let names = copies(&dir);
        assert_eq!(names.len(), 5, "{names:?}");
        assert_eq!(names.iter().filter(|n| n.contains("-2020-")).count(), 4);
        assert!(names[0].contains("2020-01-13"), "{names:?}");
        let mut file = "library.db";
        if password {
            let mut s = Store::open(&dir, false, None);
            set_password(&mut s, &dir).unwrap();
            drop(s);
            file = "library.vault";
            assert!(copies(&dir).iter().all(|n| n.ends_with(".vault")));
            for e in std::fs::read_dir(dir.join("backups")).unwrap().flatten() {
                let raw = std::fs::read(e.path()).unwrap();
                assert!(!raw.windows(4).any(|w| w == b"Mine" || w == b"9050"));
            }
        }
        let key = || password.then(|| crate::vault::unlock(&dir, "a password").unwrap());
        std::fs::remove_file(dir.join(file)).unwrap();
        let mut s = Store::open(&dir, false, key());
        assert_eq!(s.closed(), Some(&Trouble::Missing));
        assert!(s.proxy_lost(), "nobody knows whether there was one");
        assert!(!dir.join(file).exists(), "nothing begins without asking");
        let (copy, day) = s.newest_copy().unwrap();
        assert!(day.starts_with("20") && !day.starts_with("2020"), "{day}");
        s.mend(Some(&copy)).unwrap();
        assert_eq!(s.data.lists[0].name, "Mine");
        assert_eq!(s.data.settings.proxy, "socks5h://127.0.0.1:9050");
        drop(s);
        let s = Store::open(&dir, false, key());
        assert!(!s.unsaved());
        assert_eq!(s.data.lists[0].name, "Mine");
        drop(s);
        if password {
            let mut s = Store::open(&dir, false, key());
            s.remove_password().unwrap();
            assert!(copies(&dir).iter().all(|n| n.ends_with(".json")));
            assert!(s.newest_copy().is_some());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn what_is_deleted_from_the_history_goes_from_the_copies_too() {
    for password in [false, true] {
        let dir = tmp_dir("forget");
        let mut s = Store::open(&dir, false, None);
        for id in ["aaaaaaaaaaa", "bbbbbbbbbbb"] {
            s.saw(
                &Video {
                    id: id.into(),
                    ..Default::default()
                },
                5.0,
            );
        }
        s.searched("first word");
        s.searched("second word");
        s.new_list("Mine", None);
        if password {
            set_password(&mut s, &dir).unwrap();
        }
        drop(s);
        let key = || password.then(|| crate::vault::unlock(&dir, "a password").unwrap());
        drop(Store::open(&dir, false, key()));
        let copy = || {
            let name = &copies(&dir)[0];
            let text = backups::read(&dir.join("backups").join(name), key().as_ref());
            crate::import::parse_backup_json(&text.unwrap()).unwrap()
        };
        assert_eq!((copy().history.len(), copy().searches.len()), (2, 2));
        let mut s = Store::open(&dir, false, key());
        s.forget_seen("aaaaaaaaaaa");
        s.remove_search("first word");
        drop(s);
        let c = copy();
        assert_eq!(c.history.len(), 1);
        assert_eq!(c.history[0].video.id, "bbbbbbbbbbb");
        assert_eq!(c.searches, ["second word"]);
        let mut s = Store::open(&dir, false, key());
        s.clear_history();
        assert!(s.all_saved());
        assert!(copy().history.is_empty() && copy().searches.is_empty());
        assert_eq!(copy().lists.len(), 1, "the rest stays");
        drop(s);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The app asks for `closed` after every switch, and says what it finds.
#[test]
fn a_profile_that_cannot_be_opened_is_known_after_switching() {
    let dir = tmp_dir("blockedprofile");
    let mut s = Store::open(&dir, false, None);
    s.new_list("Mine", None);
    let other = s.create_account("Other", 1, "");
    let file = account_dir(&dir, &other).join("library.db");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir_all(&file).unwrap();
    s.switch_account(&other);
    assert!(matches!(s.closed(), Some(Trouble::Blocked(_))));
    s.switch_account("default");
    assert_eq!(s.closed(), None);
    assert_eq!(s.data.lists[0].name, "Mine");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_video_keeps_its_place_the_second_time_too() {
    let dir = tmp_dir("again");
    let mut s = Store::open(&dir, false, None);
    let v = Video {
        id: "aaaaaaaaaaa".into(),
        length: 1000,
        ..Default::default()
    };
    s.saw(&v, 0.0);
    s.set_pos(&v.id, 400.0);
    assert_eq!(s.resume_at(&v), 400.0);
    s.set_pos(&v.id, 1000.0);
    assert!(s.is_watched(&v.id));
    assert_eq!(s.resume_at(&v), 0.0, "from the beginning after the end");
    s.set_pos(&v.id, 920.0);
    assert_eq!(s.resume_at(&v), 0.0, "stopped during the credits");
    // The second time.
    s.saw(&v, 0.0);
    s.set_pos(&v.id, 300.0);
    assert_eq!(s.resume_at(&v), 300.0);
    assert!(s.is_watched(&v.id), "it stays marked as watched");
    drop(s);
    let s = Store::open(&dir, false, None);
    assert_eq!(s.resume_at(&v), 300.0);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_saved_volume_stays_as_loud_as_it_was() {
    let read = |json: &str| Settings::read(json).0;
    let old = read(r#"{"volume":0.66}"#);
    assert!((old.volume - 0.2875).abs() < 0.001, "{}", old.volume);
    // Only once.
    let again = read(&serde_json::to_string(&old).unwrap());
    assert_eq!(again.volume, old.volume);
    assert_eq!(read(r#"{"volume":1.0}"#).volume, 1.0);
    assert_eq!(read(r#"{"volume":2.0,"volume_boost":true}"#).volume, 2.0);
    assert_eq!(read("{}").volume, 1.0);
    // Also when something else in there can't be read.
    let odd = read(r#"{"volume":0.5,"zoom":null}"#);
    assert_eq!(odd.volume, 0.125);
    let v = serde_json::json!({ "settings": { "volume": 0.5 }, "subs": [] });
    assert_eq!(crate::db::read_json(v).settings.volume, 0.125);
}

/// Nobody may change what is in this folder.
#[cfg(unix)]
fn closed_to_changes(dir: &Path, closed: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if closed { 0o500 } else { 0o700 };
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_deleted_profile_whose_files_stay_is_not_passed_over_in_silence() {
    let dir = tmp_dir("undeletable");
    let mut s = Store::open(&dir, false, None);
    let other = s.create_account("Other", 1, "");
    let inside = s.account_dir_for(&other).join("inside");
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::write(inside.join("file"), "x").unwrap();
    closed_to_changes(&inside, true);
    assert!(s.delete_account(&other));
    closed_to_changes(&inside, false);
    assert_eq!(s.accounts.len(), 1, "it is gone from the list");
    assert!(inside.exists());
    assert!(
        s.to_say.iter().any(|t| t.contains("Other")),
        "and it is said"
    );
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_profile_that_cannot_be_written_never_loses_the_proxy() {
    let dir = tmp_dir("new-without-room");
    let mut s = Store::open(&dir, false, None);
    s.data.settings.proxy = "socks5://127.0.0.1:9050".into();
    let in_the_way = dir.join("profiles");
    std::fs::write(&in_the_way, "x").unwrap();
    let id = s.create_account("Other", 1, "");
    std::fs::remove_file(&in_the_way).unwrap();
    s.switch_account(&id);
    assert_eq!(s.data.settings.proxy, "socks5://127.0.0.1:9050");
    assert_eq!(s.accounts.len(), 1, "half a profile isn't one");
    assert!(!s.to_say.is_empty(), "and it is said");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_list_of_profiles_stays_until_there_is_a_copy() {
    let dir = tmp_dir("list-without-copy");
    let mut s = Store::open(&dir, false, None);
    s.create_account("Other", 1, "");
    drop(s);
    let list = dir.join("accounts.json");
    std::fs::write(&list, "{ half a list").unwrap();
    // Something is where the copy should go.
    let copy = dir.join("accounts.json.unread");
    std::fs::create_dir_all(copy.join("inside")).unwrap();
    let s = Store::open(&dir, false, None);
    assert_eq!(s.accounts.len(), 2, "they are found by their folders");
    drop(s);
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "{ half a list");
    std::fs::remove_dir_all(&copy).unwrap();
    drop(Store::open(&dir, false, None));
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "{ half a list");
    assert_ne!(std::fs::read_to_string(&list).unwrap(), "{ half a list");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_library_of_nothing_but_choices_gets_a_copy() {
    let dir = tmp_dir("choices");
    let mut s = Store::open(&dir, false, None);
    s.data.settings.proxy = "socks5h://127.0.0.1:9050".into();
    s.touch();
    assert!(s.flushed());
    drop(s);
    drop(Store::open(&dir, false, None));
    assert_eq!(copies(&dir).len(), 1);
    std::fs::remove_file(dir.join("library.db")).unwrap();
    // It doesn't begin anew without the proxy.
    assert_eq!(
        Store::open(&dir, false, None).closed(),
        Some(&Trouble::Missing)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_clock_that_was_ahead_does_not_spoil_the_copies() {
    let dir = tmp_dir("clock");
    let mut s = Store::open(&dir, false, None);
    s.new_list("Old", None);
    let old = crate::import::export_backup_json(&s.data).unwrap();
    std::fs::create_dir_all(dir.join("backups")).unwrap();
    for name in ["library-2091-01-01", "before-restore-2091-01"] {
        for n in 1..=5 {
            let file = dir.join(format!("backups/{name}-0{n}-101010-1.json"));
            std::fs::write(file, &old).unwrap();
        }
    }
    s.new_list("New", None);
    assert!(s.flushed());
    s.replace_all(Data::default()).unwrap();
    let (newest, _) = s.newest_copy().unwrap();
    assert!(std::fs::read_to_string(newest).unwrap().contains("New"));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn groups_keep_their_order_after_one_was_deleted() {
    let dir = tmp_dir("group-order");
    let mut s = Store::open(&dir, false, None);
    let make = |s: &mut Store, name| {
        std::thread::sleep(std::time::Duration::from_millis(3));
        s.create_profile(name, 0)
    };
    let first = make(&mut s, "One");
    make(&mut s, "Two");
    make(&mut s, "Zebra");
    s.delete_profile(&first);
    make(&mut s, "Alpha");
    drop(s);
    let s = Store::open(&dir, false, None);
    let names: Vec<_> = s.data.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Two", "Zebra", "Alpha"]);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_stays_of_channels_that_were_given_up() {
    let rows = |dir: &Path| {
        let c = rusqlite::Connection::open(dir.join("library.db")).unwrap();
        let both = "SELECT (SELECT count(*) FROM feed_cache) + (SELECT count(*) FROM feed_meta)";
        c.query_row(both, [], |r| r.get::<_, i64>(0)).unwrap()
    };
    let sub = || Sub {
        id: "UCa".into(),
        ..Default::default()
    };
    let video = || Video {
        id: "a".into(),
        ..Default::default()
    };
    let dir = tmp_dir("given-up");
    let mut s = Store::open(&dir, false, None);
    let feed = |s: &mut Store| {
        s.save_feed_cache("UCa".into(), vec![video()], Some(FeedMeta::default()));
        assert!(s.flushed());
        rows(&dir)
    };
    s.toggle_sub(sub());
    assert_eq!(feed(&mut s), 2);
    s.replace_all(Data::default()).unwrap();
    assert!(s.flushed());
    assert_eq!(rows(&dir), 0, "after a restore");
    assert_eq!(feed(&mut s), 0, "videos that came late");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_library_put_aside_can_be_read_without_the_password_again() {
    let dir = tmp_dir("aside");
    let mut s = Store::open(&dir, false, None);
    s.new_list("Mine", None);
    set_password(&mut s, &dir).unwrap();
    assert!(s.flushed());
    drop(s);
    let key = crate::vault::unlock(&dir, "a password").unwrap();
    crate::backups::set_aside(&dir, &dir.join("library.vault")).unwrap();
    crate::backups::open_all(&dir, &key).unwrap();
    crate::backups::drop_sealed(&dir);
    let names = copies(&dir);
    let left = names.iter().find(|n| n.starts_with("unread-")).unwrap();
    assert!(left.ends_with("library"), "{names:?}");
    let raw = std::fs::read(dir.join("backups").join(left)).unwrap();
    assert!(raw.starts_with(b"SQLite format 3"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_moved_download_keeps_its_place_everywhere() {
    let dir = std::env::temp_dir().join(format!("hometube-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let v = |id: &str| Video {
        id: id.into(),
        length: 1000,
        ..Default::default()
    };
    let (old, new) = ("file:/d/one.mp4", "file:/d/Mine/one.mp4");
    let mut s = Store::open(&dir, false, None);
    for (n, x) in [old, "aaaaaaaaaaa", "file:/d/two.mp4"]
        .into_iter()
        .enumerate()
    {
        s.saw(&v(x), 100.0);
        s.db.send(DbOp::UpsertLiked(v(x), 10 - n as i64));
        s.data.liked.push(v(x));
        s.data.later.push(v(x));
    }
    s.db.send(DbOp::ReplaceLater(s.data.later.clone()));
    let list = s.new_list("Mine", Some(&v(old)));
    s.data.notes.push(Note {
        id: "n".into(),
        video: old.into(),
        text: "Good part".into(),
        ..Default::default()
    });
    s.db.send(DbOp::UpsertNote(s.data.notes[0].clone()));
    s.follow_moved(|id| (id == old).then(|| new.into()));
    assert!(s.flushed());
    drop(s);
    let s = Store::open(&dir, false, None);
    assert_eq!(s.resume_at(&v(new)), 100.0);
    assert!(s.data.history.find(old).is_none() && s.data.history.len() == 3);
    assert_eq!(s.data.notes[0].video, new);
    let ids = |all: &[Video]| -> Vec<String> { all.iter().map(|v| v.id.clone()).collect() };
    let want = [new, "aaaaaaaaaaa", "file:/d/two.mp4"];
    assert_eq!(
        (ids(&s.data.later), ids(&s.data.liked)),
        (want.map(String::from).into(), want.map(String::from).into())
    );
    let l = s.data.lists.iter().find(|l| l.id == list).unwrap();
    assert_eq!(ids(&l.videos), [new]);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}
