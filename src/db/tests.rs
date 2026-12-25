use super::*;

fn tmp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hometube-db-{tag}-{}-{}",
        crate::util::now_ms(),
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Only the videos of channels that are followed are kept.
fn follow(db: &Db, id: &str) {
    let sub = Sub {
        id: id.into(),
        ..Default::default()
    };
    db.send(DbOp::UpsertSub(sub, 1));
}

#[test]
fn migrates_legacy_json_losslessly_and_backs_up() {
    let dir = tmp_dir("mig");
    let legacy = serde_json::json!({
        "settings": { "dark": false, "quality": 1440, "name": "Alex", "zoom": 1.25 },
        "subs": [{ "id": "UC123", "name": "Tech Channel", "avatar": "http://a/1.png" }],
        "history": [{
            "video": { "id": "vid1", "title": "Hello", "length": 120 },
            "at": 1700000000,
            "pos": 45.5
        }],
        "liked": [{ "id": "vid2", "title": "Liked One", "length": 60 }],
        "later": [{ "id": "vid3", "title": "Watch Later", "length": 90 }],
        "lists": [{
            "id": "L1",
            "name": "Favorites",
            "videos": [
                { "id": "p1", "title": "First" },
                { "id": "p2", "title": "Second" }
            ]
        }],
        "searches": ["rust", "invidious"]
    });
    std::fs::write(dir.join(LEGACY_FILE), legacy.to_string()).unwrap();

    // Read-only mode must NOT migrate or rename library.json.
    let (_, ro_data) = Db::open(&dir, true, None);
    assert!(dir.join(LEGACY_FILE).exists());
    assert!(!dir.join(DB_FILE).exists());
    assert_eq!(ro_data.settings.name, "Alex");
    assert_eq!(ro_data.history[0].pos, 45.5);

    // Normal open migrates into SQLite and renames library.json -> library.json.bak.
    let (db, data) = Db::open(&dir, false, None);
    assert!(dir.join(DB_FILE).exists());
    assert!(dir.join(LEGACY_BACKUP).exists());
    assert!(!dir.join(LEGACY_FILE).exists());
    assert!(!data.settings.dark);
    assert_eq!(data.settings.quality, 1440);
    assert_eq!(data.settings.zoom, 1.25);
    assert_eq!(data.subs.len(), 1);
    assert_eq!(data.history[0].pos, 45.5);
    assert_eq!(data.lists[0].videos[0].id, "p1");
    assert_eq!(data.lists[0].videos[1].id, "p2");
    assert_eq!(data.searches, vec!["rust", "invidious"]);
    drop(db);

    // Re-opening reads straight from SQLite identically.
    let (_, again) = Db::open(&dir, false, None);
    assert_eq!(again.settings.name, "Alex");
    assert_eq!(again.history[0].pos, 45.5);
    assert_eq!(again.lists[0].videos.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn migrates_partially_corrupt_legacy_json() {
    let dir = tmp_dir("corrupt");
    let partial = serde_json::json!({
        "settings": "not-an-object",
        "subs": [
            { "id": "UCgood", "name": "Good" },
            { "broken": 123 }
        ],
        "history": [
            { "video": { "id": "v1", "title": "Kept" }, "at": 100, "pos": 12.0 },
            "bad-entry"
        ],
        "lists": [{ "id": "L1", "name": "List", "videos": [{ "id": "v2", "title": "Two" }] }]
    });
    std::fs::write(dir.join(LEGACY_FILE), partial.to_string()).unwrap();

    let (db, data) = Db::open(&dir, false, None);
    assert_eq!(data.subs.len(), 1);
    assert_eq!(data.subs[0].id, "UCgood");
    assert_eq!(data.history.len(), 1);
    assert_eq!(data.history[0].pos, 12.0);
    assert_eq!(data.lists.len(), 1);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_quiet_channel_is_found_behind_busy_ones() {
    let dir = tmp_dir("quiet");
    let (db, _) = Db::open(&dir, false, None);
    let video = |id: String, published| Video {
        id,
        published,
        ..Default::default()
    };
    follow(&db, "quiet");
    for c in 0..20 {
        follow(&db, &format!("busy{c}"));
        db.send(DbOp::SaveFeedCache {
            channel_id: format!("busy{c}"),
            videos: (0..25)
                .map(|n| video(format!("b{c}-{n}"), 1000 + n))
                .collect(),
            fetched_at: 1,
            meta: None,
        });
    }
    // Four visits of 25 new videos each; only the newest are kept.
    for round in 0..4 {
        db.send(DbOp::SaveFeedCache {
            channel_id: "quiet".into(),
            videos: (0..25)
                .map(|n| video(format!("q{round}-{n}"), round * 25 + n))
                .collect(),
            fetched_at: 1,
            meta: None,
        });
    }
    db.flush();
    let found = db.load_feed_cache(&["quiet".into()]);
    assert_eq!(found.len(), 60);
    assert_eq!(found[0].id, "q3-24");
    assert_eq!(db.load_feed_cache(&[]).len(), 400);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn says_so_when_the_library_cannot_be_opened() {
    let dir = tmp_dir("blocked");
    // A folder where the file should be.
    std::fs::create_dir_all(dir.join(DB_FILE)).unwrap();
    let (db, data) = Db::open(&dir, false, None);
    assert!(db.closed().is_some());
    assert!(data.history.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn updates_pos_and_feed_cache_and_playlists_incrementally() {
    let dir = tmp_dir("ops");
    let (db, _) = Db::open(&dir, false, None);
    let v1 = Video {
        id: "v1".into(),
        title: "One".into(),
        length: 100,
        published: 500,
        is_short: false,
        ..Default::default()
    };
    let v2 = Video {
        id: "v2".into(),
        title: "Two".into(),
        length: 200,
        published: 900,
        is_short: false,
        ..Default::default()
    };
    db.send(DbOp::UpsertHistory(Seen {
        video: v1.clone(),
        at: 10,
        pos: 5.0,
        watched: false,
    }));
    db.send(DbOp::UpdateHistoryPos {
        video_id: "v1".into(),
        pos: 96.0,
        watched: true,
    });
    follow(&db, "UC1");
    db.send(DbOp::SaveFeedCache {
        channel_id: "UC1".into(),
        videos: vec![v1.clone(), v2.clone()],
        fetched_at: 1000,
        meta: Some(FeedMeta {
            etag: "\"abc\"".into(),
            last_modified: "Mon, 01 Jan 2026 00:00:00 GMT".into(),
            updated_at: 1000,
        }),
    });
    db.send(DbOp::UpsertPlaylist {
        id: "P1".into(),
        name: "Mix".into(),
        created_at: 100,
    });
    db.send(DbOp::ReplacePlaylistItems {
        playlist_id: "P1".into(),
        videos: vec![v2.clone(), v1.clone()],
        now: 100,
    });
    db.flush();

    let cached = db.load_feed_cache(&["UC1".into()]);
    assert_eq!(cached.len(), 2);
    assert_eq!(cached[0].id, "v2"); // sorted newest first
    let meta = db.load_feed_meta();
    assert_eq!(meta["UC1"].etag, "\"abc\"");
    drop(db);

    let (_, loaded) = Db::open(&dir, false, None);
    assert_eq!(loaded.history[0].pos, 96.0);
    assert!(loaded.history[0].watched);
    assert_eq!(loaded.lists[0].videos[0].id, "v2");
    assert_eq!(loaded.lists[0].videos[1].id, "v1");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_library_can_be_locked_and_unlocked_again() {
    let dir = tmp_dir("vault");
    let secret = "Knitting for astronauts";
    let video = |id: &str| Video {
        id: id.into(),
        title: secret.into(),
        ..Default::default()
    };
    let (db, _) = Db::open(&dir, false, None);
    db.send(DbOp::UpsertLater(video("v1"), 5));
    follow(&db, "c");
    db.send(DbOp::SaveFeedCache {
        channel_id: "c".into(),
        videos: vec![video("f1")],
        fetched_at: 1,
        meta: None,
    });
    drop(db);
    std::fs::write(dir.join(LEGACY_BACKUP), secret).unwrap();

    let key: Key = std::sync::Arc::new(zeroize::Zeroizing::new([3; 32]));
    seal_dir(&dir, &key).unwrap();
    assert!(dir.join(DB_FILE).exists(), "nothing is deleted yet");
    // Again, as after a crash: nothing changes.
    assert_eq!(finish_sealing(&dir, &key), Ok(None));
    assert_eq!(finish_sealing(&dir, &key), Ok(None));
    let readable = |dir: &Path| {
        std::fs::read_dir(dir).unwrap().flatten().any(|e| {
            let bytes = std::fs::read(e.path()).unwrap_or_default();
            bytes.windows(secret.len()).any(|w| w == secret.as_bytes())
        })
    };
    assert!(!readable(&dir), "nothing readable is left on the disk");
    assert!(!dir.join(DB_FILE).exists());

    let (db, data) = Db::open(&dir, false, Some(&key));
    assert_eq!(data.later.len(), 1);
    assert_eq!(db.load_feed_cache(&[]).len(), 1);
    db.send(DbOp::UpsertLater(video("v2"), 9));
    db.send(DbOp::UpsertNote(Note {
        id: "n".into(),
        video: "v2".into(),
        at: 12.5,
        text: secret.into(),
        made: 1,
    }));
    db.flush();
    assert!(!readable(&dir));
    drop(db);

    // The wrong key opens nothing and writes nothing.
    let before = std::fs::read(dir.join(VAULT_FILE)).unwrap();
    let wrong: Key = std::sync::Arc::new(zeroize::Zeroizing::new([4; 32]));
    let (db, data) = Db::open(&dir, false, Some(&wrong));
    assert!(db.closed().is_some() && data.later.is_empty());
    db.send(DbOp::ClearHistory);
    drop(db);
    // Neither does opening it as if there were no lock.
    let (db, _) = Db::open(&dir, false, None);
    assert!(db.closed().is_some());
    drop(db);
    assert_eq!(std::fs::read(dir.join(VAULT_FILE)).unwrap(), before);

    decrypt_dir(&dir, &key).unwrap();
    forget_vault(&dir);
    let (db, data) = Db::open(&dir, false, None);
    assert_eq!(
        data.later.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        ["v2", "v1"]
    );
    assert_eq!((data.notes.len(), data.notes[0].at), (1, 12.5));
    assert_eq!(
        std::fs::read_to_string(dir.join(LEGACY_BACKUP)).unwrap(),
        secret
    );
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stats_add_up_and_can_be_deleted() {
    let dir = tmp_dir("stats");
    let row = |amount| crate::stats::Row {
        day: 3,
        kind: "video".into(),
        key: "c".into(),
        name: "C".into(),
        amount,
    };
    let (db, _) = Db::open(&dir, false, None);
    db.send(DbOp::AddStat(row(10.0)));
    db.send(DbOp::AddStat(row(5.5)));
    db.flush();
    let (_, data) = Db::open(&dir, true, None);
    assert_eq!(data.stats.len(), 1);
    assert_eq!(data.stats[0].amount, 15.5);
    db.send(DbOp::ClearStats);
    db.flush();
    assert!(Db::open(&dir, true, None).1.stats.is_empty());
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

fn search(db: &Db, q: &str) {
    db.send(DbOp::UpsertSearch(q.into(), 1));
}

#[test]
fn searches_that_no_longer_show_are_deleted() {
    let dir = tmp_dir("searches");
    let (db, _) = Db::open(&dir, false, None);
    for n in 0..60 {
        db.send(DbOp::UpsertSearch(format!("word {n}"), n));
    }
    db.flush();
    let (send, left) = std::sync::mpsc::channel();
    db.send(DbOp::Read(Box::new(move |c| {
        let n = c.query_row("SELECT count(*) FROM searches", [], |r| r.get::<_, i64>(0));
        send.send(n.unwrap()).unwrap();
    })));
    assert_eq!(left.recv().unwrap(), 40);
    drop(db);
    assert_eq!(Db::open(&dir, true, None).1.searches[0], "word 59");
    let _ = std::fs::remove_dir_all(&dir);
}

/// As if the disk was full from now on, or had room again.
fn full(db: &Db, yes: bool) {
    db.send(DbOp::Read(Box::new(move |c| {
        let most = if yes { 1 } else { 1_000_000 };
        // Never less than what is there already.
        c.query_row(&format!("PRAGMA max_page_count = {most}"), [], |_| Ok(()))
            .unwrap();
    })));
}

#[test]
fn what_a_full_disk_refused_is_saved_later() {
    let dir = tmp_dir("full");
    let (db, _) = Db::open(&dir, false, None);
    search(&db, "before");
    assert!(db.flush() && !db.saving() && db.trouble().is_none());
    full(&db, true);
    let long = "x".repeat(20_000);
    db.send(DbOp::Keep("tabs", long.clone()));
    search(&db, "after");
    assert!(!db.flush(), "it is known that this isn't saved");
    assert_eq!(db.trouble().as_deref(), Some("the disk is full"));
    assert!(db.saving());
    full(&db, false);
    assert!(db.flush());
    assert!(db.trouble().is_none() && !db.saving());
    drop(db);
    let (_, data) = Db::open(&dir, true, None);
    assert_eq!(data.tabs, long);
    assert_eq!(data.searches.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_videos_that_could_not_be_saved_are_no_lasting_trouble() {
    let dir = tmp_dir("feedbusy");
    let (db, _) = Db::open(&dir, false, None);
    follow(&db, "c");
    assert!(db.flush());
    let other = Connection::open(dir.join(DB_FILE)).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    db.send(DbOp::SaveFeedCache {
        channel_id: "c".into(),
        videos: Vec::new(),
        fetched_at: 1,
        meta: None,
    });
    let since = std::time::Instant::now();
    while db.saving() && since.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // They are simply fetched again.
    assert!(db.trouble().is_none() && !db.saving());
    drop(other);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_encrypted_library_that_cannot_be_written_is_no_secret() {
    let dir = tmp_dir("fullvault");
    let key: Key = std::sync::Arc::new(zeroize::Zeroizing::new([7; 32]));
    let (db, _) = Db::open(&dir, false, Some(&key));
    let block = dir.join("library.vault.tmp");
    std::fs::create_dir_all(&block).unwrap();
    search(&db, "one");
    assert!(!db.flush());
    assert!(db.trouble().is_some() && db.saving());
    std::fs::remove_dir(&block).unwrap();
    assert!(db.flush() && db.trouble().is_none() && !db.saving());
    drop(db);
    assert_eq!(Db::open(&dir, true, Some(&key)).1.searches, ["one"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_long_wait_stays_small() {
    let mut w = Waiting::default();
    let pos = |pos: f64, watched| DbOp::UpdateHistoryPos {
        video_id: "a".into(),
        pos,
        watched,
    };
    for i in 0..100 {
        w.push(pos(f64::from(i), i > 50));
        w.push(DbOp::SaveFeedCache {
            channel_id: "c".into(),
            videos: Vec::new(),
            fetched_at: 0,
            meta: None,
        });
    }
    assert_eq!(w.0.len(), 1);
    w.push(pos(3.0, false));
    assert_eq!(w.0.len(), 2, "that it was watched isn't forgotten");
    w.push(DbOp::ClearHistory);
    w.push(pos(4.0, false));
    assert_eq!(w.0.len(), 4, "and the order stays");
}

/// A library with enough in it to fill many pages, closed.
fn filled(dir: &Path) -> Data {
    let mut data = Data::default();
    data.settings.proxy = "socks5h://127.0.0.1:9050".into();
    data.settings.strict_server_only = true;
    let video = |i: usize| Video {
        id: format!("video{i:06}"),
        title: format!("A video with a longer name, number {i}"),
        ..Default::default()
    };
    for i in 0..150 {
        data.subs.push(Sub {
            id: format!("UC{i:022}"),
            name: format!("Channel {i:03}"),
            avatar: String::new(),
        });
        data.later.push(video(i));
        data.liked.push(video(i));
    }
    let seen = |i| Seen {
        video: video(i),
        at: i as i64,
        ..Default::default()
    };
    data.history = (0..150).map(seen).collect();
    let (db, _) = Db::open(dir, false, None);
    db.send(DbOp::ReplaceAll(Box::new(data.clone())));
    assert!(db.flush());
    db.send(DbOp::Read(Box::new(|c| {
        c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
    })));
    drop(db);
    data
}

/// Whatever part of the file is damaged, either everything is there all the same or the
/// library is known to be damaged, and then nobody writes to it.
#[test]
fn a_damaged_library_is_noticed_and_left_alone() {
    let dir = tmp_dir("damaged");
    let whole = filled(&dir);
    let path = dir.join(DB_FILE);
    let good = std::fs::read(&path).unwrap();
    let page = 4096;
    assert!(good.len() > 20 * page);
    let mut kinds: Vec<Vec<u8>> = (0..good.len() / page)
        .map(|i| {
            let mut b = good.clone();
            b[i * page..(i + 1) * page].fill(if i % 2 == 0 { 0 } else { 0xA5 });
            b
        })
        .collect();
    kinds.push(good[..good.len() / 2].to_vec());
    kinds.push(Vec::new());
    kinds.push(b"not a library at all".to_vec());
    for (i, bytes) in kinds.iter().enumerate() {
        std::fs::write(&path, bytes).unwrap();
        let (db, data) = Db::open(&dir, false, None);
        db.send(DbOp::UpsertSearch("new".into(), 1));
        let closed = db.closed().cloned();
        db.flush();
        drop(db);
        if closed.is_none() {
            assert_eq!(data.subs, whole.subs, "damage {i} hid something");
            assert_eq!(data.liked, whole.liked, "damage {i} hid something");
            assert_eq!(data.later, whole.later, "damage {i} hid something");
            assert_eq!(data.history.len(), 150, "damage {i} hid something");
            assert_eq!(data.settings, whole.settings, "damage {i} hid something");
        } else {
            assert_eq!(closed, Some(Trouble::Damaged), "damage {i}");
            assert!(
                std::fs::read(&path).unwrap() == *bytes,
                "{i} was written to"
            );
            assert!(
                data.settings.strict_server_only && !data.settings.proxy.is_empty(),
                "damage {i} made it less private"
            );
        }
        remove_db(&path);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Libraries as the released versions wrote them with their own code. 0.1.1 and 0.1.2 had
/// the same as 0.1.0, and 0.3.1 and 0.3.2 the same as 0.3.0.
const RELEASED: [(&str, &str); 3] = [
    ("0.1.0", include_str!("../old/library-0.1.0.sql")),
    ("0.2.0", include_str!("../old/library-0.2.0.sql")),
    ("0.3.0", include_str!("../old/library-0.3.0.sql")),
];

#[test]
fn a_library_of_every_released_version_comes_along() {
    for (version, sql) in RELEASED {
        let first = version == "0.1.0";
        for password in [false, true] {
            let dir = tmp_dir("released");
            let path = dir.join(DB_FILE);
            Connection::open(&path).unwrap().execute_batch(sql).unwrap();
            let key: Option<Key> =
                password.then(|| std::sync::Arc::new(zeroize::Zeroizing::new([7; 32])));
            if let Some(k) = &key {
                seal_dir(&dir, k).unwrap();
                drop_readable(&dir).unwrap();
            }
            for start in 1..=2 {
                let (db, d) = Db::open(&dir, false, key.as_ref());
                assert_eq!(db.closed(), None, "{version}, start {start}");
                assert_eq!(d.settings.proxy, "socks5h://127.0.0.1:9050");
                // As loud as 0.5 was then.
                assert_eq!((d.settings.quality, d.settings.volume), (720, 0.125));
                assert_eq!(d.settings.theme, "nord");
                // What new libraries begin with changes nothing in one from before.
                assert!(d.settings.no_shorts && !d.settings.youtube_direct);
                assert_eq!(d.settings.strict_server_only, !first);
                assert_eq!(d.settings.through_server, !first);
                assert!(d.unread.settings.is_empty());
                let names: Vec<_> = d.subs.iter().map(|s| s.name.as_str()).collect();
                assert_eq!(names, ["O'Hara", "Pine & Paper"]);
                assert_eq!(d.profiles[0].channels, ["UC2222222222222222222222"]);
                assert_eq!((d.history.len(), d.history[0].pos), (2, 45.5));
                assert!(d.history[1].watched);
                assert_eq!(d.liked[0].title, "Liked \"one\"");
                let later: Vec<_> = d.later.iter().map(|v| v.title.as_str()).collect();
                assert_eq!(later, ["Later one", "Later two"]);
                assert_eq!(d.lists[0].videos.len(), 2);
                assert_eq!(d.searches, ["old bridges", "lakes"]);
                assert_eq!(d.blocked_channels[0].name, "Loud");
                assert_eq!(d.blocked_keywords, ["prank"]);
                assert_eq!(d.sponsor_allowlist.len(), 1);
                let n = usize::from(!first);
                // What this start adds is there at the next one.
                let more = if first { start - 1 } else { 0 };
                assert_eq!((d.notes.len(), d.stats.len()), (n + more, n));
                if first {
                    db.send(DbOp::UpsertNote(Note {
                        id: format!("new{start}"),
                        ..Default::default()
                    }));
                }
                assert_eq!(db.load_feed_cache(&[]).len(), 1, "{version}");
                assert!(db.flush());
                drop(db);
                let names: Vec<_> = std::fs::read_dir(dir.join("backups"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.file_name().into_string().unwrap())
                    .collect();
                let before = names.iter().filter(|n| n.starts_with("before-update"));
                // One copy from before, not one per start; none where the layout is today's.
                assert_eq!(before.count(), usize::from(version != "0.3.0"));
                assert!(names.iter().all(|n| n.ends_with(".vault") == password));
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[test]
fn a_new_library_hides_and_limits_nothing() {
    for password in [false, true] {
        let dir = tmp_dir("fresh");
        let key: Option<Key> =
            password.then(|| std::sync::Arc::new(zeroize::Zeroizing::new([7; 32])));
        for start in 1..=2 {
            let (db, d) = Db::open(&dir, false, key.as_ref());
            let s = d.settings;
            assert_eq!((&*s.landing, s.autoplay), ("home", true), "start {start}");
            assert!(s.youtube_direct && !s.calm && !s.hide_home && !s.hide_related);
            assert!(!s.no_shorts && !s.break_on && !s.limit_strict);
            assert_eq!((s.limit_day, s.limit_shorts), (0, 0));
            db.flush();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    // One where no setting was ever changed has none written down. It isn't new for that.
    let dir = tmp_dir("untouched");
    let (db, _) = Db::open_new(&dir, false, None);
    search(&db, "old");
    drop(db);
    let (_, d) = Db::open(&dir, false, None);
    assert!(d.settings.no_shorts && !d.settings.youtube_direct);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_library_from_a_newer_version_is_only_shown() {
    for password in [false, true] {
        let dir = tmp_dir("newer");
        let key: Option<Key> =
            password.then(|| std::sync::Arc::new(zeroize::Zeroizing::new([7; 32])));
        let (db, _) = Db::open(&dir, false, None);
        search(&db, "old");
        db.send(DbOp::Read(Box::new(|c| {
            c.execute_batch(
                "CREATE TABLE of_the_future (a); PRAGMA user_version = 99;
                 PRAGMA wal_checkpoint(TRUNCATE);",
            )
            .unwrap();
        })));
        drop(db);
        let mut path = dir.join(DB_FILE);
        if let Some(k) = &key {
            seal_dir(&dir, k).unwrap();
            drop_readable(&dir).unwrap();
            path = dir.join(VAULT_FILE);
        }
        let bytes = std::fs::read(&path).unwrap();
        let (db, data) = Db::open(&dir, false, key.as_ref());
        assert_eq!(db.closed(), Some(&Trouble::Newer));
        assert_eq!(data.searches, ["old"]);
        search(&db, "new");
        db.flush();
        drop(db);
        assert!(std::fs::read(&path).unwrap() == bytes);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_change_cut_off_half_way_is_taken_back() {
    let name = format!("hometube-cut-off-{}", crate::util::now_ms());
    let base = std::env::temp_dir().join(name);
    let (dir, cut) = (base.join("whole"), base.join("cut"));
    std::fs::create_dir_all(&cut).unwrap();
    let (db, _) = Db::open(&dir, false, None);
    let sub = Sub {
        id: "UC1".into(),
        name: "Kept".into(),
        avatar: String::new(),
    };
    db.send(DbOp::ReplaceAll(Box::new(Data {
        subs: vec![sub],
        ..Default::default()
    })));
    assert!(db.flush());
    drop(db);

    // As when HomeTube is killed while the file is being changed: SQLite has written down
    // how it was before, and the next one to open it has to put that back.
    let conn = Connection::open(dir.join(DB_FILE)).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = DELETE;
         PRAGMA cache_size = 1;
         BEGIN IMMEDIATE;
         DELETE FROM subscriptions;",
    )
    .unwrap();
    // More than fits in memory, so that it goes into the file before it is finished.
    for n in 0..50 {
        conn.execute(
            "INSERT INTO searches (query, used_at) VALUES (?1, 0)",
            [format!("{n}{}", "x".repeat(4000))],
        )
        .unwrap();
    }
    for file in [DB_FILE.to_string(), format!("{DB_FILE}-journal")] {
        std::fs::copy(dir.join(&file), cut.join(&file)).unwrap();
    }
    drop(conn);

    // Its file has readable pages of the library, so it goes with the library.
    let sealed = base.join("sealed");
    std::fs::create_dir_all(&sealed).unwrap();
    let left = sealed.join(format!("{DB_FILE}-journal"));
    std::fs::copy(cut.join(format!("{DB_FILE}-journal")), &left).unwrap();
    drop_readable(&sealed).unwrap();
    assert!(!left.exists());

    let (db, data) = Db::open(&cut, false, None);
    assert!(db.closed().is_none(), "{:?}", db.closed());
    assert_eq!(data.subs.len(), 1);
    drop(db);
    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[test]
fn a_copy_that_still_knows_the_history_is_not_passed_over_in_silence() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp_dir("copy-stays");
    let (db, _) = Db::open(&dir, false, None);
    let seen = Seen {
        video: Video {
            id: "v".into(),
            ..Default::default()
        },
        pos: 1.0,
        watched: false,
        at: 1,
    };
    let data = Data {
        history: vec![seen].into(),
        ..Default::default()
    };
    let copy = crate::backups::keep(&dir, None, Why::Update, &data).unwrap();
    let before = std::fs::read(&copy).unwrap();
    let folder = crate::backups::folder(&dir);
    let set = |mode| {
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    set(0o500);
    db.send(DbOp::ClearHistory);
    db.flush();
    let said = db.lost();
    set(0o700);
    assert_eq!(std::fs::read(&copy).unwrap(), before);
    assert!(said.is_some(), "it is still in there, so it has to be said");
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}
