//! Loads pictures in the background with a bounded on-disk LRU cache (surviving restarts)
//! and keeps recently seen GPU textures ready to draw without ever blocking the UI thread.

use crate::api::Api;
use crate::locks::{Condvar, Mutex};
use crate::util::MayFail;
use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const MEM_CAP_BYTES: usize = 96 * 1024 * 1024;
const MEM_LOW_BYTES: usize = 80 * 1024 * 1024;
const MAX_META_ENTRIES: usize = 1000;
const PER_FRAME: usize = 3;
/// Default on-disk thumbnail & avatar cache cap: 250 MiB.
const DISK_CAP_BYTES: u64 = 250 * 1024 * 1024;
const EVICT_AFTER_BYTES: u64 = 16 * 1024 * 1024;

/// Why it is fine when the folder for pictures can't be made.
const NOT_KEPT: &str = "pictures are then fetched again each time";

/// And when one that says what was watched can't be removed.
const STAYS: &str = "each start with a password tries again";

enum State<T = TextureHandle> {
    Waiting,
    Ready(T),
    Failed(Instant),
}

struct Entry<T = TextureHandle> {
    state: State<T>,
    used: u64,
    bytes: usize,
    /// How wide it was asked for.
    max: u32,
}

fn evict_entries_by_bytes<T>(
    entries: &mut HashMap<String, Entry<T>>,
    total_bytes: &mut usize,
    current_pass: u64,
    cap_bytes: usize,
    low_bytes: usize,
    max_meta: usize,
) {
    if *total_bytes > cap_bytes {
        let mut victims: Vec<(String, u64, usize)> = entries
            .iter()
            .filter(|(_, e)| {
                e.bytes > 0 && e.used < current_pass && !matches!(e.state, State::Waiting)
            })
            .map(|(k, e)| (k.clone(), e.used, e.bytes))
            .collect();
        victims.sort_unstable_by_key(|(_, used, _)| *used);
        for (key, _, _) in victims {
            if *total_bytes <= low_bytes {
                break;
            }
            if let Some(removed) = entries.remove(&key) {
                *total_bytes = total_bytes.saturating_sub(removed.bytes);
            }
        }
    }
    if entries.len() > max_meta {
        let mut meta_victims: Vec<(String, u64)> = entries
            .iter()
            .filter(|(_, e)| {
                e.bytes == 0 && e.used < current_pass && !matches!(e.state, State::Waiting)
            })
            .map(|(k, e)| (k.clone(), e.used))
            .collect();
        meta_victims.sort_unstable_by_key(|(_, used)| *used);
        for (key, _) in meta_victims {
            if entries.len() <= max_meta {
                break;
            }
            if let Some(removed) = entries.remove(&key) {
                *total_bytes = total_bytes.saturating_sub(removed.bytes);
            }
        }
    }
}

struct Queue {
    jobs: Mutex<Vec<(String, u32)>>,
    more: Condvar,
    /// The pictures are no longer needed; the workers go home.
    stop: AtomicBool,
    done: Mutex<Vec<(String, u32, Option<ColorImage>)>>,
}

/// Resolves the on-disk thumbnail/avatar cache directory.
pub fn cache_dir(data_dir: &Path, custom_data_dir: bool) -> PathBuf {
    if custom_data_dir {
        return data_dir.join("cache").join("thumbs");
    }
    if cfg!(target_os = "linux") {
        if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            return xdg.join("hometube").join("thumbs");
        }
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            return home.join(".cache").join("hometube").join("thumbs");
        }
    }
    data_dir.join("cache").join("thumbs")
}

struct DiskCache {
    dir: PathBuf,
    read_only: AtomicBool,
    cap_bytes: u64,
    written_since_evict: AtomicU64,
    evicting: Mutex<()>,
}

impl DiskCache {
    fn new(dir: PathBuf, read_only: bool, cap_bytes: u64) -> Arc<Self> {
        if !read_only {
            std::fs::create_dir_all(&dir).may_fail(NOT_KEPT);
            #[cfg(unix)]
            {
                // What was looked at is nobody else's business.
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
                    .may_fail("each picture in it is private by itself too");
            }
        }
        let cache = Arc::new(Self {
            dir,
            read_only: AtomicBool::new(read_only),
            cap_bytes,
            written_since_evict: AtomicU64::new(0),
            evicting: Mutex::new(()),
        });
        if !read_only {
            let c = cache.clone();
            std::thread::spawn(move || c.evict_if_needed());
        }
        cache
    }

    fn path_for(&self, key: &str) -> PathBuf {
        let name = crate::util::hex(Sha256::digest(key.as_bytes()));
        self.dir.join(format!("{name}.img"))
    }

    fn get(&self, key: &str) -> Option<Vec<u8>> {
        let p = self.path_for(key);
        let bytes = std::fs::read(&p).ok()?;
        if !self.read_only.load(Ordering::SeqCst) {
            // The date says when it was last seen: the oldest ones go first.
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p) {
                f.set_modified(SystemTime::now())
                    .may_fail("then the picture only goes a little earlier");
            }
        }
        Some(bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) {
        if self.read_only.load(Ordering::SeqCst) || bytes.is_empty() {
            return;
        }
        let dest = self.path_for(key);
        // Eight threads write here, sometimes in the same millisecond.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let tmp = self.dir.join(format!(
            ".tmp-{}-{}-{}",
            std::process::id(),
            crate::util::now_ms(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let kept = crate::util::write_private_file(&tmp, bytes);
        if kept.and_then(|_| std::fs::rename(&tmp, &dest)).is_err() {
            std::fs::remove_file(&tmp).may_fail("it may not have been made at all");
            return;
        }
        if self.read_only.load(Ordering::SeqCst) {
            // Set while this was being written.
            std::fs::remove_file(&dest).may_fail(STAYS);
            return;
        }
        let new = bytes.len() as u64;
        let added = self.written_since_evict.fetch_add(new, Ordering::Relaxed) + new;
        if added >= EVICT_AFTER_BYTES {
            self.written_since_evict.store(0, Ordering::Relaxed);
            self.evict_if_needed();
        }
    }

    pub fn clear(&self) {
        if !self.read_only.load(Ordering::SeqCst) {
            self.wipe();
        }
    }

    fn wipe(&self) {
        let _guard = self.evicting.lock();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for e in entries.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let p = e.path();
            let is_img = p.extension().and_then(|s| s.to_str()) == Some("img");
            let is_tmp = e.file_name().to_string_lossy().contains(".tmp-");
            if is_img || is_tmp {
                std::fs::remove_file(p).may_fail(STAYS);
            }
        }
        self.written_since_evict.store(0, Ordering::Relaxed);
    }

    fn evict_if_needed(&self) {
        let Some(_guard) = self.evicting.try_lock() else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
        let mut total: u64 = 0;
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("img") {
                continue;
            }
            if let Ok(meta) = e.metadata() {
                let len = meta.len();
                let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                total += len;
                files.push((p, len, mtime));
            }
        }
        if total <= self.cap_bytes {
            return;
        }
        // Oldest accessed/modified first (LRU).
        files.sort_by_key(|(_, _, t)| *t);
        for (p, len, _) in files {
            if total <= self.cap_bytes {
                break;
            }
            if std::fs::remove_file(&p).is_ok() {
                total = total.saturating_sub(len);
            }
        }
    }
}

pub struct Images {
    entries: HashMap<String, Entry>,
    total_bytes: usize,
    queue: Arc<Queue>,
    disk: Arc<DiskCache>,
    download_root: Arc<Mutex<PathBuf>>,
    ctx: Context,
    pass: u64,
}

impl Images {
    pub fn new(
        ctx: &Context,
        api: &Api,
        disk_dir: PathBuf,
        download_root: PathBuf,
        read_only: bool,
    ) -> Self {
        let disk = DiskCache::new(disk_dir, read_only, DISK_CAP_BYTES);
        let download_root = Arc::new(Mutex::new(download_root));
        let queue = Arc::new(Queue {
            jobs: Mutex::new(Vec::new()),
            more: Condvar::new(),
            stop: AtomicBool::new(false),
            done: Mutex::new(Vec::new()),
        });
        for _ in 0..8 {
            let (queue, api, ctx, disk, download_root) = (
                queue.clone(),
                api.clone(),
                ctx.clone(),
                disk.clone(),
                download_root.clone(),
            );
            std::thread::spawn(move || loop {
                // Newest first: what is on screen now matters most.
                let (key, max) = {
                    let mut jobs = queue.jobs.lock();
                    loop {
                        if queue.stop.load(Ordering::SeqCst) {
                            return;
                        }
                        match jobs.pop() {
                            Some(j) => break j,
                            None => jobs = queue.more.wait(jobs),
                        }
                    }
                };
                // A saved file that can't be read any more is fetched again.
                let saved = disk.get(&key).and_then(|cached| decode(&cached, max));
                let picture = if saved.is_some() {
                    saved
                } else if key.starts_with(crate::downloads::FILE) {
                    let root = download_root.lock().clone();
                    crate::downloads::cover_in(&root, &key).and_then(|bytes| {
                        let img = decode(&bytes, max)?;
                        disk.put(&key, &bytes);
                        Some(img)
                    })
                } else {
                    let face = key.contains("|@");
                    key.split('|').find_map(|url| {
                        // "@ID" stands for that channel's picture.
                        let url = match url.strip_prefix('@') {
                            Some(id) => api.channel_face(id).ok()?,
                            // An imported file can name any address. Asking there would tell
                            // someone else about the subscriptions; the server has them too.
                            None if face => api.at_home(url)?,
                            None => url.into(),
                        };
                        let bytes = api.bytes(&url).ok()?;
                        let img = decode(&bytes, max)?;
                        disk.put(&key, &bytes);
                        Some(img)
                    })
                };
                queue.done.lock().push((key, max, picture));
                crate::windows::wake(&ctx);
            });
        }
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            queue,
            disk,
            download_root,
            ctx: ctx.clone(),
            pass: 0,
        }
    }

    pub fn set_download_root(&self, root: PathBuf) {
        *self.download_root.lock() = root;
    }

    /// Call once per frame: takes in finished pictures and lets go of old ones.
    pub fn tick(&mut self) {
        self.pass += 1;
        let done: Vec<_> = {
            let mut d = self.queue.done.lock();
            // A few at a time, so a screenful of pictures never holds up a frame.
            let n = d.len().min(PER_FRAME);
            d.drain(..n).collect()
        };
        if !done.is_empty() {
            crate::windows::wake(&self.ctx);
        }
        for (key, max, picture) in done {
            if let (None, Some(e)) = (&picture, self.entries.get_mut(&key)) {
                // A sharper copy didn't come; the one on screen stays.
                if matches!(e.state, State::Ready(_)) {
                    continue;
                }
            }
            let (state, bytes) = match picture {
                Some(p) => {
                    let [w, h] = p.resolution();
                    let bytes = w.saturating_mul(h).saturating_mul(4);
                    let tex = self
                        .ctx
                        .load_texture(key.clone(), p, TextureOptions::LINEAR);
                    (State::Ready(tex), bytes)
                }
                None => (State::Failed(Instant::now()), 0),
            };
            if let Some(old) = self.entries.insert(
                key,
                Entry {
                    state,
                    used: self.pass,
                    bytes,
                    max,
                },
            ) {
                self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
            }
            self.total_bytes = self.total_bytes.saturating_add(bytes);
        }
        evict_entries_by_bytes(
            &mut self.entries,
            &mut self.total_bytes,
            self.pass,
            MEM_CAP_BYTES,
            MEM_LOW_BYTES,
            MAX_META_ENTRIES,
        );
    }

    /// The picture at `url` ("a|b" tries a, then b), shrunk to `max` pixels wide.
    pub fn get(&mut self, url: &str, max: u32) -> Option<TextureHandle> {
        if url.is_empty() {
            return None;
        }
        if let Some(e) = self.entries.get_mut(url) {
            e.used = self.pass;
            match &e.state {
                State::Ready(t) => {
                    let t = t.clone();
                    // It was shrunk for a smaller place. Show that one while a sharper copy is made.
                    if max > e.max + e.max / 4 && t.resolution()[0] as u32 >= e.max {
                        e.max = max;
                        self.queue.jobs.lock().push((url.into(), max));
                        self.queue.more.notify_one();
                    }
                    return Some(t);
                }
                State::Waiting => return None,
                State::Failed(at) if at.elapsed() < Duration::from_secs(30) => return None,
                State::Failed(_) => {}
            }
        }
        if let Some(old) = self.entries.insert(
            url.into(),
            Entry {
                state: State::Waiting,
                used: self.pass,
                bytes: 0,
                max,
            },
        ) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        let mut jobs = self.queue.jobs.lock();
        if url.starts_with('@') {
            // These take two questions; let everything quicker go first.
            jobs.insert(0, (url.into(), max));
        } else {
            jobs.push((url.into(), max));
        }
        drop(jobs);
        self.queue.more.notify_one();
        None
    }

    /// Forget failures, for when the server has just come back.
    pub fn forget_failures(&mut self) {
        let total = &mut self.total_bytes;
        self.entries.retain(|_, e| {
            if matches!(e.state, State::Failed(_)) {
                *total = total.saturating_sub(e.bytes);
                false
            } else {
                true
            }
        });
    }

    /// With a password set, pictures stay in memory: their files would show what was looked at.
    pub fn keep_off_disk(&mut self, on: bool) {
        self.disk.read_only.store(on, Ordering::SeqCst);
        if on {
            self.disk.wipe();
        } else {
            std::fs::create_dir_all(&self.disk.dir).may_fail(NOT_KEPT);
        }
    }

    /// Forgets every picture, also those on the disk.
    /// The window they were drawn in is gone. They are read again when they are needed.
    pub fn let_go(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
        self.queue.done.lock().clear();
    }

    pub fn clear_cache(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
        self.queue.done.lock().clear();
        self.disk.clear();
    }
}

impl Drop for Images {
    fn drop(&mut self) {
        self.queue.stop.store(true, Ordering::SeqCst);
        // Under the lock, so no worker is between looking and falling asleep.
        let _jobs = self.queue.jobs.lock();
        self.queue.more.notify_all();
    }
}

const MOST_PIXELS: u32 = 16_384;
/// Of the whole picture. Those of YouTube have 4 million at most.
const MOST_IN_ALL: u64 = 32_000_000;
/// The least that every graphics chip in use can take.
const MOST_HIGH: u64 = 4096;
const MOST_TIMES_AS_HIGH: u32 = 5;

fn decode(bytes: &[u8], max: u32) -> Option<ColorImage> {
    // A broken picture must not take its worker thread down with it.
    let mut img = std::panic::catch_unwind(|| {
        let read = || image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format();
        // Eight are read at once, and making one smaller takes several times its size again.
        let (w, h) = read().ok()?.into_dimensions().ok()?;
        if u64::from(w) * u64::from(h) > MOST_IN_ALL {
            return None;
        }
        let mut r = read().ok()?;
        // A small file can hold a picture that fills all memory.
        let mut most = image::Limits::default();
        most.max_image_width = Some(MOST_PIXELS);
        most.max_image_height = Some(MOST_PIXELS);
        most.max_alloc = Some(256 << 20);
        r.limits(most);
        r.decode().ok()
    })
    .ok()??;
    // No picture here is that narrow, and graphics chips refuse what is too long.
    if img.width() < 8 || img.height() == 0 || img.height() / img.width() >= MOST_TIMES_AS_HIGH {
        return None;
    }
    let (w, h) = (img.width() as u64, img.height() as u64);
    // The widest that fits, also when it is the height that would be too much.
    let to = w.min(max as u64).min(MOST_HIGH * w / h).max(1);
    if to < w {
        let h = (h * to / w).max(1) as u32;
        img = img.resize_exact(to as u32, h, image::imageops::FilterType::Triangle);
    }
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let pixels = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
        .collect();
    Some(ColorImage::new(size, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_pictures_are_refused_quietly() {
        assert!(decode(b"not a picture", 100).is_none());
        // Starts like a PNG and then breaks off.
        assert!(decode(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", 100).is_none());
    }

    #[test]
    fn a_picture_without_height_is_no_picture() {
        // A GIF of 10 x 0 holding a picture of 1 x 1, which not every reader minds.
        let gif = b"GIF89a\x0a\0\0\0\x80\0\0\0\0\0\xff\xff\xff\
            \x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0\x3b";
        assert!(decode(gif, 100).is_none());
        let mut real = gif.to_vec();
        real[8] = 10;
        assert!(decode(&real, 100).is_some());
    }

    #[test]
    fn what_could_not_be_kept_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("hometube-img-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = DiskCache::new(dir.clone(), false, 1000);
        // Something is in the way, so the picture can't get its name.
        std::fs::create_dir_all(cache.path_for("a")).unwrap();
        cache.put("a", b"picture");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "{left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pictures_no_graphics_chip_could_take_are_refused() {
        let png = |w, h| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_luma8(w, h)
                .write_to(&mut out, image::ImageFormat::Png)
                .unwrap();
            out.into_inner()
        };
        assert!(decode(&png(200, 40_000), 640).is_none());
        assert!(decode(&png(20_000, 200), 640).is_none());
        // Eight of these at once would need more memory than many computers have.
        assert!(decode(&png(8000, 8000), 640).is_none());
        for (w, h) in [(1280, 720), (720, 1280), (3000, 9000), (88, 88)] {
            let p = decode(&png(w, h), 4000).unwrap();
            let [pw, ph] = p.resolution();
            assert!(pw <= 4000 && ph <= 4096, "{pw} {ph}");
            assert!(
                (pw * h as usize).abs_diff(ph * w as usize) <= h as usize,
                "{pw} {ph}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn saved_pictures_are_for_this_person_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("hometube-imgmode-{}", std::process::id()));
        let cache = DiskCache::new(dir.clone(), false, u64::MAX);
        cache.put("a", &[1; 10]);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&dir), mode(&cache.path_for("a"))), (0o700, 0o600));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pictures_saved_at_the_same_moment_stay_apart() {
        let dir = std::env::temp_dir().join(format!("hometube-imgrace-{}", std::process::id()));
        let cache = DiskCache::new(dir.clone(), false, u64::MAX);
        std::thread::scope(|s| {
            for t in 0u8..8 {
                let cache = &cache;
                s.spawn(move || {
                    for n in 0..40 {
                        cache.put(&format!("{t}-{n}"), &[t + 1; 2000]);
                    }
                });
            }
        });
        for t in 0u8..8 {
            for n in 0..40 {
                assert_eq!(cache.get(&format!("{t}-{n}")), Some(vec![t + 1; 2000]));
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_cache_stores_reads_and_evicts_lru() {
        let dir = std::env::temp_dir().join(format!(
            "hometube-imgcache-{}-{}",
            crate::util::now_ms(),
            std::process::id()
        ));
        let cache = DiskCache::new(dir.clone(), false, 150);
        cache.put("a", &[1u8; 80]);
        std::thread::sleep(Duration::from_millis(20));
        cache.put("b", &[2u8; 80]);
        std::thread::sleep(Duration::from_millis(20));
        // Touch "a" so "b" becomes least recently used.
        assert_eq!(cache.get("a").unwrap().len(), 80);
        cache.evict_if_needed();
        assert!(cache.get("a").is_some());
        assert!(cache.get("b").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_cache_clear_removes_img_and_tmp_files() {
        let dir = std::env::temp_dir().join(format!(
            "hometube-imgclear-{}-{}",
            crate::util::now_ms(),
            std::process::id()
        ));
        let cache = DiskCache::new(dir.clone(), false, 1024);
        cache.put("a", &[1u8; 32]);
        let tmp = dir.join(".tmp-123-456");
        let keep = dir.join("notes.txt");
        std::fs::write(&tmp, b"tmp").unwrap();
        std::fs::write(&keep, b"keep").unwrap();

        assert!(cache.get("a").is_some());
        cache.clear();
        assert!(cache.get("a").is_none());
        assert!(!tmp.exists());
        assert!(keep.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn evict_entries_by_bytes_respects_byte_budget_for_large_and_small_entries() {
        let mut entries: HashMap<String, Entry<()>> = HashMap::new();
        let mut total = 0usize;

        // Many small entries (10 * 1 KiB = 10 KiB) fit well under a 32 KiB cap.
        for i in 0..10 {
            let bytes = 1024;
            entries.insert(
                format!("small-{i}"),
                Entry {
                    state: State::Ready(()),
                    used: i as u64 + 1,
                    bytes,
                    max: 0,
                },
            );
            total += bytes;
        }
        evict_entries_by_bytes(&mut entries, &mut total, 20, 32 * 1024, 24 * 1024, 100);
        assert_eq!(entries.len(), 10);
        assert_eq!(total, 10 * 1024);

        // Two large entries (20 KiB each) push total to 50 KiB > 32 KiB cap;
        // oldest entries are evicted until total <= 24 KiB.
        for (name, used, bytes) in [
            ("large-old", 0u64, 20 * 1024),
            ("large-new", 15u64, 20 * 1024),
        ] {
            entries.insert(
                name.into(),
                Entry {
                    state: State::Ready(()),
                    used,
                    bytes,
                    max: 0,
                },
            );
            total += bytes;
        }
        evict_entries_by_bytes(&mut entries, &mut total, 20, 32 * 1024, 24 * 1024, 100);
        assert!(total <= 24 * 1024);
        assert!(!entries.contains_key("large-old"));
        assert!(entries.contains_key("large-new"));
        // Verify tracked total stays in sync with remaining entry bytes.
        let sum: usize = entries.values().map(|e| e.bytes).sum();
        assert_eq!(total, sum);
    }

    #[test]
    fn evict_entries_by_bytes_preserves_current_pass_and_waiting_entries() {
        let mut entries: HashMap<String, Entry<()>> = HashMap::new();
        let current_pass = 10;

        entries.insert(
            "visible-large".into(),
            Entry {
                state: State::Ready(()),
                used: current_pass,
                bytes: 50 * 1024,
                max: 0,
            },
        );
        entries.insert(
            "old-evictable".into(),
            Entry {
                state: State::Ready(()),
                used: 1,
                bytes: 10 * 1024,
                max: 0,
            },
        );
        entries.insert(
            "waiting-old".into(),
            Entry {
                state: State::Waiting,
                used: 0,
                bytes: 0,
                max: 0,
            },
        );
        entries.insert(
            "failed-old".into(),
            Entry {
                state: State::Failed(Instant::now()),
                used: 1,
                bytes: 0,
                max: 0,
            },
        );
        entries.insert(
            "failed-current".into(),
            Entry {
                state: State::Failed(Instant::now()),
                used: current_pass,
                bytes: 0,
                max: 0,
            },
        );
        let mut total = 60 * 1024;

        // Byte cap forces eviction, and max_meta = 2 forces pruning old metadata.
        evict_entries_by_bytes(
            &mut entries,
            &mut total,
            current_pass,
            32 * 1024,
            16 * 1024,
            2,
        );

        assert!(entries.contains_key("visible-large"));
        assert!(!entries.contains_key("old-evictable"));
        assert!(entries.contains_key("waiting-old"));
        assert!(!entries.contains_key("failed-old"));
        assert!(entries.contains_key("failed-current"));
        assert_eq!(total, 50 * 1024);
    }
}
