//! Loads pictures in the background with a bounded on-disk LRU cache (surviving restarts)
//! and keeps recently seen GPU textures ready to draw without ever blocking the UI thread.

use crate::api::Api;
use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

const KEEP: usize = 360;
const PER_FRAME: usize = 3;
/// Default on-disk thumbnail & avatar cache cap: 250 MiB.
const DISK_CAP_BYTES: u64 = 250 * 1024 * 1024;
const EVICT_AFTER_BYTES: u64 = 16 * 1024 * 1024;

enum State {
    Waiting,
    Ready(TextureHandle),
    Failed(Instant),
}

struct Entry {
    state: State,
    used: u64,
}

struct Queue {
    jobs: Mutex<Vec<(String, u32)>>,
    more: Condvar,
    done: Mutex<Vec<(String, Option<ColorImage>)>>,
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
    read_only: bool,
    cap_bytes: u64,
    written_since_evict: AtomicU64,
    evicting: Mutex<()>,
}

impl DiskCache {
    fn new(dir: PathBuf, read_only: bool, cap_bytes: u64) -> Arc<Self> {
        if !read_only {
            let _ = std::fs::create_dir_all(&dir);
        }
        let cache = Arc::new(Self {
            dir,
            read_only,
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
        let hash = Sha256::digest(key.as_bytes());
        let mut hex = String::with_capacity(68);
        for b in hash {
            hex.push_str(&format!("{b:02x}"));
        }
        hex.push_str(".img");
        self.dir.join(hex)
    }

    fn get(&self, key: &str) -> Option<Vec<u8>> {
        let p = self.path_for(key);
        let bytes = std::fs::read(&p).ok()?;
        if !self.read_only {
            // Touch file metadata gently (best-effort LRU update) by updating mtime via OpenOptions if available.
            if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p) {
                let _ = f.set_modified(SystemTime::now());
            }
        }
        Some(bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) {
        if self.read_only || bytes.is_empty() {
            return;
        }
        let dest = self.path_for(key);
        let tmp = self.dir.join(format!(
            ".tmp-{}-{}",
            std::process::id(),
            crate::util::now_ms()
        ));
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &dest);
            let added = self
                .written_since_evict
                .fetch_add(bytes.len() as u64, Ordering::Relaxed)
                + bytes.len() as u64;
            if added >= EVICT_AFTER_BYTES {
                self.written_since_evict.store(0, Ordering::Relaxed);
                self.evict_if_needed();
            }
        }
    }

    fn evict_if_needed(&self) {
        let Ok(_guard) = self.evicting.try_lock() else {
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
    queue: Arc<Queue>,
    ctx: Context,
    pass: u64,
}

impl Images {
    pub fn new(ctx: &Context, api: &Api, disk_dir: PathBuf, read_only: bool) -> Self {
        let disk = DiskCache::new(disk_dir, read_only, DISK_CAP_BYTES);
        let queue = Arc::new(Queue {
            jobs: Mutex::new(Vec::new()),
            more: Condvar::new(),
            done: Mutex::new(Vec::new()),
        });
        for _ in 0..8 {
            let (queue, api, ctx, disk) =
                (queue.clone(), api.clone(), ctx.clone(), disk.clone());
            std::thread::spawn(move || loop {
                // Newest first: what is on screen now matters most.
                let (key, max) = {
                    let mut jobs = queue.jobs.lock().unwrap();
                    loop {
                        match jobs.pop() {
                            Some(j) => break j,
                            None => jobs = queue.more.wait(jobs).unwrap(),
                        }
                    }
                };
                let picture = if let Some(cached) = disk.get(&key) {
                    decode(&cached, max)
                } else if key.starts_with(crate::downloads::FILE) {
                    crate::downloads::cover(&key).and_then(|bytes| {
                        let img = decode(&bytes, max)?;
                        disk.put(&key, &bytes);
                        Some(img)
                    })
                } else {
                    key.split('|').find_map(|url| {
                        // "@ID" stands for that channel's picture.
                        let url = match url.strip_prefix('@') {
                            Some(id) => api.channel_face(id).ok()?,
                            None => url.into(),
                        };
                        let bytes = api.bytes(&url).ok()?;
                        let img = decode(&bytes, max)?;
                        disk.put(&key, &bytes);
                        Some(img)
                    })
                };
                queue.done.lock().unwrap().push((key, picture));
                ctx.request_repaint();
            });
        }
        Self {
            entries: HashMap::new(),
            queue,
            ctx: ctx.clone(),
            pass: 0,
        }
    }

    /// Call once per frame: takes in finished pictures and lets go of old ones.
    pub fn tick(&mut self) {
        self.pass += 1;
        let done: Vec<_> = {
            let mut d = self.queue.done.lock().unwrap();
            // A few at a time, so a screenful of pictures never holds up a frame.
            let n = d.len().min(PER_FRAME);
            d.drain(..n).collect()
        };
        if !done.is_empty() {
            self.ctx.request_repaint();
        }
        for (key, picture) in done {
            let state = match picture {
                Some(p) => State::Ready(self.ctx.load_texture(
                    key.clone(),
                    p,
                    TextureOptions::LINEAR,
                )),
                None => State::Failed(Instant::now()),
            };
            self.entries.insert(
                key,
                Entry {
                    state,
                    used: self.pass,
                },
            );
        }
        if self.entries.len() > KEEP + 60 {
            let mut ages: Vec<u64> = self.entries.values().map(|e| e.used).collect();
            ages.sort_unstable_by(|a, b| b.cmp(a));
            let limit = ages[KEEP].min(self.pass - 1);
            self.entries
                .retain(|_, e| e.used > limit || matches!(e.state, State::Waiting));
        }
    }

    /// The picture at `url` ("a|b" tries a, then b), shrunk to `max` pixels wide.
    pub fn get(&mut self, url: &str, max: u32) -> Option<TextureHandle> {
        if url.is_empty() {
            return None;
        }
        if let Some(e) = self.entries.get_mut(url) {
            e.used = self.pass;
            match &e.state {
                State::Ready(t) => return Some(t.clone()),
                State::Waiting => return None,
                State::Failed(at) if at.elapsed() < Duration::from_secs(30) => return None,
                State::Failed(_) => {}
            }
        }
        self.entries.insert(
            url.into(),
            Entry {
                state: State::Waiting,
                used: self.pass,
            },
        );
        let mut jobs = self.queue.jobs.lock().unwrap();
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
        self.entries
            .retain(|_, e| !matches!(e.state, State::Failed(_)));
    }
}

fn decode(bytes: &[u8], max: u32) -> Option<ColorImage> {
    let mut img = image::load_from_memory(bytes).ok()?;
    if img.width() < 8 {
        return None;
    }
    if img.width() > max {
        let h = (img.height() as u64 * max as u64 / img.width() as u64).max(1) as u32;
        img = img.resize_exact(max, h, image::imageops::FilterType::Triangle);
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
}
