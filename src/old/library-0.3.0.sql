PRAGMA foreign_keys=OFF;
BEGIN TRANSACTION;
CREATE TABLE settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
INSERT INTO settings VALUES('app','{"server":"http://127.0.0.1:28473","fallback_servers":[],"proxy":"socks5h://127.0.0.1:9050","strict_server_only":true,"search_suggestions":true,"rss_feeds":true,"dark":true,"theme":"nord","accent":0,"zoom":1.0,"guide_open":true,"quality":720,"autoplay":true,"volume":0.125,"volume_even":true,"muted":false,"speed":1.0,"captions":false,"theater":false,"through_server":true,"keep_history":true,"name":"","tint":0,"no_shorts":true,"home_history":false,"corner":false,"scroll_speed":1,"sponsor_block":true,"sponsor_quiet":false,"sponsor":{},"sponsor_server":"https://sponsor.ajay.app","hover_previews":true,"notify_new":true,"update_check":true,"update_seen":"","audio_lang":"","audio_only":false,"volume_boost":false,"normalize_audio":false,"caption_lang":"en","caption_size":40,"caption_bg":75,"sub_style":{"font":0,"color":0,"text_opacity":100,"bg_color":7,"edge":0,"bold":false,"position":0,"as_written":false},"auto_subtitles":true,"ext_player":"mpv","ext_player_args":"","screenshot_dir":"","screenshot_copy":false,"dearrow":false,"dearrow_titles":true,"dearrow_title_case":false,"dearrow_thumbs":false,"dearrow_server":"https://sponsor.ajay.app","hide_related":false,"hide_comments":false,"hide_chat":false,"hide_views":false,"hide_likes":false,"hide_subs":false,"hide_explore":false,"hide_logo":false,"less_motion":false,"follow_system":false,"grid_density":1,"card_faces":true,"round_corners":true,"landing":"home","keep_tabs":true,"active_profile":"","download_dir":"","dl":{"audio_only":false,"height":1080,"cap_30":false,"codec":"","container":"mp4","audio_format":"mp3","audio_rate":0,"audio_lang":"","subs":false,"sub_langs":"en","sub_auto":true,"sub_embed":true,"cover":true,"meta":true,"chapters":true,"sponsor":0,"exact_cuts":true,"naming":0,"channel_folder":false,"playlist_folder":true},"dl_ask":true,"dl_at_once":2,"dl_limit":0,"dl_browser":"","auto_update_tools":true,"stats":true,"guide_hide":[],"break_on":false,"break_every":45,"break_pause":true,"limit_day":0,"limit_shorts":0,"keys":{},"seek_small":5,"seek_big":10,"volume_step":5,"discord":false,"discord_app":"","discord_title":true,"discord_picture":true,"discord_channel":true,"discord_time":true,"discord_link":true,"lock_after":0}');
INSERT INTO settings VALUES('alerts','{"since":{},"quiet":[],"told":{},"list":[],"paused":false}');
CREATE TABLE profiles (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            color_idx INTEGER NOT NULL DEFAULT 0,
            position INTEGER NOT NULL DEFAULT 0
        );
INSERT INTO profiles VALUES('p1','Quiet',2,0);
CREATE TABLE subscriptions (
            channel_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            avatar TEXT NOT NULL DEFAULT '',
            added_at INTEGER NOT NULL DEFAULT 0
        );
INSERT INTO subscriptions VALUES('UC2222222222222222222222','O''Hara','',1798188802);
INSERT INTO subscriptions VALUES('UC1111111111111111111111','Pine & Paper','http://a/1.png',1798188801);
CREATE TABLE profile_subscriptions (
            profile_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            PRIMARY KEY (profile_id, channel_id)
        );
INSERT INTO profile_subscriptions VALUES('p1','UC2222222222222222222222');
CREATE TABLE history (
            video_id TEXT PRIMARY KEY,
            video_json TEXT NOT NULL,
            pos REAL NOT NULL DEFAULT 0.0,
            watched INTEGER NOT NULL DEFAULT 0,
            at INTEGER NOT NULL DEFAULT 0
        );
INSERT INTO history VALUES('aaaaaaaaaaa','{"id":"aaaaaaaaaaa","title":"Bridges","author":"Pine & Paper","author_id":"UC1111111111111111111111","avatar":"","verified":false,"length":120,"views":5,"views_text":"","published":0,"published_text":"","live":false,"upcoming":false,"is_short":false,"desc":""}',45.5,0,1700000000);
INSERT INTO history VALUES('bbbbbbbbbbb','{"id":"bbbbbbbbbbb","title":"Lakes","author":"Pine & Paper","author_id":"UC1111111111111111111111","avatar":"","verified":false,"length":120,"views":5,"views_text":"","published":0,"published_text":"","live":false,"upcoming":false,"is_short":false,"desc":""}',0.0,1,1600000000);
CREATE TABLE liked (
            video_id TEXT PRIMARY KEY,
            video_json TEXT NOT NULL,
            added_at INTEGER NOT NULL DEFAULT 0
        );
INSERT INTO liked VALUES('ccccccccccc','{"id":"ccccccccccc","title":"Liked \"one\"","author":"Pine & Paper","author_id":"UC1111111111111111111111","avatar":"","verified":false,"length":120,"views":5,"views_text":"","published":0,"published_text":"","live":false,"upcoming":false,"is_short":false,"desc":""}',1798188803);
CREATE TABLE watch_later (
            video_id TEXT PRIMARY KEY,
            video_json TEXT NOT NULL,
            added_at INTEGER NOT NULL DEFAULT 0
        );
INSERT INTO watch_later VALUES('ddddddddddd','{"id":"ddddddddddd","title":"Later one","author":"Pine & Paper","author_id":"UC1111111111111111111111","avatar":"","verified":false,"length":120,"views":5,"views_text":"","published":0,"published_text":"","live":false,"upcoming":false,"is_short":false,"desc":""}',1798188802);
INSERT INTO watch_later VALUES('eeeeeeeeeee','{"id":"eeeeeeeeeee","title":"Later two","author":"Pine & Paper","author_id":"UC1111111111111111111111","avatar":"","verified":false,"length":120,"views":5,"views_text":"","published":0,"published_text":"","live":false,"upcoming":false,"is_short":false,"desc":""}',1798188801);
CREATE TABLE playlists (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            created_at INTEGER NOT NULL DEFAULT 0
        );
INSERT INTO playlists VALUES('L1','Evening',1798188803);
CREATE TABLE playlist_items (
            playlist_id TEXT NOT NULL,
            video_id TEXT NOT NULL,
            video_json TEXT NOT NULL,
            position INTEGER NOT NULL DEFAULT 0,
            added_at INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (playlist_id, video_id)
        );
INSERT INTO playlist_items VALUES('L1','fffffffffff','{"id":"fffffffffff","title":"First","author":"Pine & Paper","author_id":"UC1111111111111111111111","avatar":"","verified":false,"length":120,"views":5,"views_text":"","published":0,"published_text":"","live":false,"upcoming":false,"is_short":false,"desc":""}',0,1798188802);
INSERT INTO playlist_items VALUES('L1','aaaaaaaaaaa','{"id":"aaaaaaaaaaa","title":"Bridges","author":"Pine & Paper","author_id":"UC1111111111111111111111","avatar":"","verified":false,"length":120,"views":5,"views_text":"","published":0,"published_text":"","live":false,"upcoming":false,"is_short":false,"desc":""}',1,1798188802);
CREATE TABLE searches (
            query TEXT PRIMARY KEY,
            used_at INTEGER NOT NULL DEFAULT 0
        );
INSERT INTO searches VALUES('old bridges',1798188804);
INSERT INTO searches VALUES('lakes',1798188803);
CREATE TABLE feed_cache (
            channel_id TEXT NOT NULL,
            video_id TEXT NOT NULL,
            video_json TEXT NOT NULL,
            published INTEGER NOT NULL DEFAULT 0,
            fetched_at INTEGER NOT NULL DEFAULT 0,
            is_short INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (channel_id, video_id)
        );
INSERT INTO feed_cache VALUES('UC1111111111111111111111','aaaaaaaaaaa','{"id":"aaaaaaaaaaa","title":"Bridges","author":"Pine & Paper","author_id":"UC1111111111111111111111","avatar":"","verified":false,"length":120,"views":5,"views_text":"","published":0,"published_text":"","live":false,"upcoming":false,"is_short":false,"desc":""}',0,5,0);
CREATE TABLE feed_meta (
            channel_id TEXT PRIMARY KEY,
            etag TEXT NOT NULL DEFAULT '',
            last_modified TEXT NOT NULL DEFAULT '',
            updated_at INTEGER NOT NULL DEFAULT 0
        );
INSERT INTO feed_meta VALUES('UC1111111111111111111111','e','',5);
CREATE TABLE blocked_channels (
            channel_id TEXT PRIMARY KEY,
            name TEXT NOT NULL DEFAULT '',
            added_at INTEGER NOT NULL DEFAULT 0
        );
INSERT INTO blocked_channels VALUES('UC3333333333333333333333','Loud',1798188802);
CREATE TABLE blocked_keywords (
            keyword TEXT PRIMARY KEY
        );
INSERT INTO blocked_keywords VALUES('prank');
CREATE TABLE sponsor_allowlist (
            channel_id TEXT PRIMARY KEY,
            name TEXT NOT NULL DEFAULT ''
        );
INSERT INTO sponsor_allowlist VALUES('UC1111111111111111111111','Pine & Paper');
CREATE TABLE notes (
            id TEXT PRIMARY KEY,
            video_id TEXT NOT NULL,
            at REAL NOT NULL DEFAULT -1,
            text TEXT NOT NULL DEFAULT '',
            made INTEGER NOT NULL DEFAULT 0
        );
INSERT INTO notes VALUES('n1','ddddddddddd',12.0,'Look here',1700000000);
CREATE TABLE stats (
            day INTEGER NOT NULL,
            kind TEXT NOT NULL,
            key TEXT NOT NULL DEFAULT '',
            name TEXT NOT NULL DEFAULT '',
            amount REAL NOT NULL DEFAULT 0,
            PRIMARY KEY (day, kind, key)
        );
INSERT INTO stats VALUES(19000,'video','UC1111111111111111111111','Pine & Paper',60.0);
CREATE INDEX idx_history_at ON history(at DESC);
CREATE INDEX idx_playlist_items_pos ON playlist_items(playlist_id, position);
CREATE INDEX idx_feed_cache_pub ON feed_cache(published DESC);
COMMIT;
PRAGMA user_version = 1;
