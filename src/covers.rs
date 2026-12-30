use crate::config::cache_dir;
use crossbeam_channel::{bounded, Receiver, Sender};
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use reqwest::blocking::Client;
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime};

/// Cap GPU texture memory for long-running sessions (~64 covers @ <=256x256 <= ~16 MB VRAM).
const MAX_GPU_TEXTURES: usize = 64;
const EVICT_GPU_TARGET: usize = 48;
/// Cap on-disk cover cache (~100 MB LRU).
const MAX_COVER_DISK_BYTES: u64 = 100 * 1024 * 1024;
const MAX_FAILED_URLS: usize = 512;

fn shared_cover_http() -> &'static Client {
    static HTTP: OnceLock<Client> = OnceLock::new();
    HTTP.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_secs(12))
            .pool_max_idle_per_host(4)
            .build()
            .expect("cover HTTP client")
    })
}

pub struct CoverLoaded {
    pub url: String,
    pub image: Option<ColorImage>,
}

pub struct CoverCache {
    textures: HashMap<String, TextureHandle>,
    last_used: HashMap<String, u64>,
    access_tick: u64,
    in_flight: HashSet<String>,
    failed: HashSet<String>,
    req_tx: Sender<String>,
    res_rx: Receiver<CoverLoaded>,
}

/// Upgrades low-res YouTube Music thumbnail URLs (e.g. `=w120-h120-...`) to crisp 544x544
/// so KDE lock screen, Plasma media widget, and album art look sharp.
pub fn upgrade_thumbnail_url(url: &str) -> String {
    if !(url.contains("googleusercontent.com") || url.contains("ggpht.com")) {
        return url.to_string();
    }
    if let Some(eq_idx) = url.rfind('=') {
        let suffix = &url[eq_idx + 1..];
        if suffix.contains('w') && suffix.contains('h') {
            return format!("{}=w544-h544-l90-rj", &url[..eq_idx]);
        }
    }
    url.to_string()
}

pub fn covers_dir() -> PathBuf {
    cache_dir().join("covers")
}

pub fn cached_cover_path(url: &str) -> PathBuf {
    let dir = covers_dir();
    let mut h = Sha1::new();
    h.update(url.as_bytes());
    let key = hex::encode(h.finalize());
    dir.join(format!("{key}.img"))
}

/// Returns a `file://...` URI if the cover (upgraded high-res or original) is already cached on disk.
pub fn cached_cover_file_uri(url: &str) -> Option<String> {
    let hi = upgrade_thumbnail_url(url);
    for candidate in [&hi, url] {
        let p = cached_cover_path(candidate);
        if let Ok(meta) = fs::metadata(&p) {
            if meta.len() > 256 {
                touch_mtime(&p);
                return Some(format!("file://{}", p.to_string_lossy()));
            }
        }
    }
    None
}

/// Ensures the high-res cover image for `url` is cached on disk in the background,
/// calling `on_done` once written so MPRIS2 can publish the local `file://` URI.
pub fn ensure_cover_cached_async<F>(url: String, on_done: F)
where
    F: FnOnce() + Send + 'static,
{
    let hi = upgrade_thumbnail_url(&url);
    let path = cached_cover_path(&hi);
    if fs::metadata(&path).map(|m| m.len() > 256).unwrap_or(false) {
        touch_mtime(&path);
        return;
    }
    thread::Builder::new()
        .name("vesper-mpris-art".into())
        .spawn(move || {
            let dir = covers_dir();
            let _ = fs::create_dir_all(&dir);
            let http = shared_cover_http();
            let target_url = if let Ok(r) = http.get(&hi).send() {
                if r.status().is_success() {
                    if let Ok(b) = r.bytes() {
                        if b.len() > 256 {
                            let tmp = path.with_extension("part");
                            if fs::write(&tmp, &b).is_ok() && fs::rename(&tmp, &path).is_ok() {
                                on_done();
                                return;
                            }
                        }
                    }
                }
                None
            } else {
                Some(url)
            };
            if let Some(orig) = target_url {
                let orig_path = cached_cover_path(&orig);
                if let Ok(r) = http.get(&orig).send() {
                    if r.status().is_success() {
                        if let Ok(b) = r.bytes() {
                            if b.len() > 256 && fs::write(&orig_path, &b).is_ok() {
                                on_done();
                            }
                        }
                    }
                }
            }
        })
        .ok();
}

/// Prunes oldest cached cover files in `dir` when total size exceeds `max_bytes`.
pub fn evict_covers_disk_lru(dir: &Path, max_bytes: u64) -> usize {
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let mut total: u64 = 0;

    for ent in rd.flatten() {
        let path = ent.path();
        let ext = path.extension().and_then(|e| e.to_str());
        if ext != Some("img") && ext != Some("part") {
            continue;
        }
        if let Ok(meta) = ent.metadata() {
            if !meta.is_file() {
                continue;
            }
            let len = meta.len();
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            total = total.saturating_add(len);
            entries.push((path, len, mtime));
        }
    }

    if total <= max_bytes {
        return 0;
    }

    // Oldest first
    entries.sort_by_key(|(_, _, mtime)| *mtime);

    let mut removed = 0usize;
    for (path, len, _) in entries {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
            removed += 1;
        }
    }
    removed
}

impl CoverCache {
    pub fn new(repaint_ctx: egui::Context) -> Self {
        let (req_tx, req_rx) = bounded::<String>(256);
        let (res_tx, res_rx) = bounded::<CoverLoaded>(256);
        let disk_dir = covers_dir();
        let _ = fs::create_dir_all(&disk_dir);

        // One-time background disk LRU cleanup on startup
        let startup_dir = disk_dir.clone();
        thread::Builder::new()
            .name("vesper-cover-gc".into())
            .spawn(move || {
                let _ = evict_covers_disk_lru(&startup_dir, MAX_COVER_DISK_BYTES);
            })
            .ok();

        let disk_writes = Arc::new(AtomicUsize::new(0));

        // Spawn 2 small worker threads sharing one pooled HTTP client for snappy thumbnail loading
        for _ in 0..2 {
            let rx = req_rx.clone();
            let tx = res_tx.clone();
            let dir = disk_dir.clone();
            let ctx = repaint_ctx.clone();
            let writes = Arc::clone(&disk_writes);
            let http = shared_cover_http().clone();
            thread::Builder::new()
                .name("vesper-cover-loader".into())
                .spawn(move || {
                    while let Ok(url) = rx.recv() {
                        let (color_img, wrote_new) = load_or_fetch(&http, &dir, &url);
                        if wrote_new {
                            let n = writes.fetch_add(1, Ordering::Relaxed) + 1;
                            if n.is_multiple_of(40) {
                                let _ = evict_covers_disk_lru(&dir, MAX_COVER_DISK_BYTES);
                            }
                        }
                        let has_img = color_img.is_some();
                        let _ = tx.send(CoverLoaded {
                            url,
                            image: color_img,
                        });
                        if has_img {
                            ctx.request_repaint();
                        }
                    }
                })
                .ok();
        }

        Self {
            textures: HashMap::new(),
            last_used: HashMap::new(),
            access_tick: 0,
            in_flight: HashSet::new(),
            failed: HashSet::new(),
            req_tx,
            res_rx,
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(loaded) = self.res_rx.try_recv() {
            self.in_flight.remove(&loaded.url);
            match loaded.image {
                Some(img) => {
                    self.access_tick = self.access_tick.wrapping_add(1);
                    let tick = self.access_tick;
                    let tex = ctx.load_texture(&loaded.url, img, TextureOptions::LINEAR);
                    self.textures.insert(loaded.url.clone(), tex);
                    self.last_used.insert(loaded.url, tick);
                    self.evict_gpu_if_needed();
                }
                None => {
                    if self.failed.len() >= MAX_FAILED_URLS {
                        self.failed.clear();
                    }
                    self.failed.insert(loaded.url);
                }
            }
        }
    }

    pub fn get(&mut self, url: &str) -> Option<&TextureHandle> {
        if self.textures.contains_key(url) {
            self.access_tick = self.access_tick.wrapping_add(1);
            self.last_used.insert(url.to_string(), self.access_tick);
            return self.textures.get(url);
        }
        if !self.in_flight.contains(url)
            && !self.failed.contains(url)
            && self.req_tx.try_send(url.to_string()).is_ok()
        {
            self.in_flight.insert(url.to_string());
        }
        None
    }

    /// Releases all GPU cover textures (e.g. when minimized to system tray);
    /// covers remain cached on disk for instant reload when the window is shown again.
    pub fn clear_gpu_textures(&mut self) {
        if !self.textures.is_empty() {
            self.textures.clear();
            self.last_used.clear();
            crate::fonts::trim_heap_memory();
        }
    }

    fn evict_gpu_if_needed(&mut self) {
        if self.textures.len() <= MAX_GPU_TEXTURES {
            return;
        }
        let drop_count = self.textures.len().saturating_sub(EVICT_GPU_TARGET);
        let mut by_age: Vec<(String, u64)> = self
            .textures
            .keys()
            .map(|k| (k.clone(), self.last_used.get(k).copied().unwrap_or(0)))
            .collect();
        by_age.sort_by_key(|(_, tick)| *tick);
        for (k, _) in by_age.into_iter().take(drop_count) {
            self.textures.remove(&k);
            self.last_used.remove(&k);
        }
    }
}

fn touch_mtime(path: &Path) {
    if let Ok(f) = fs::OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(SystemTime::now());
    }
}

fn cache_path_for(dir: &Path, url: &str) -> PathBuf {
    let mut h = Sha1::new();
    h.update(url.as_bytes());
    let key = hex::encode(h.finalize());
    dir.join(format!("{key}.img"))
}

fn load_or_fetch(http: &Client, dir: &Path, url: &str) -> (Option<ColorImage>, bool) {
    let path = cache_path_for(dir, url);
    let mut wrote_new = false;
    let bytes = if let Ok(b) = fs::read(&path) {
        touch_mtime(&path);
        b
    } else {
        let Ok(resp) = http.get(url).send() else {
            return (None, false);
        };
        if !resp.status().is_success() {
            return (None, false);
        }
        let Ok(b) = resp.bytes() else {
            return (None, false);
        };
        let b = b.to_vec();
        let tmp = path.with_extension("part");
        if fs::write(&tmp, &b).is_ok() && fs::rename(&tmp, &path).is_ok() {
            wrote_new = true;
        }
        b
    };

    let Ok(img) = image::load_from_memory(&bytes) else {
        return (None, wrote_new);
    };
    let resized = if img.width() > 256 || img.height() > 256 {
        img.thumbnail(256, 256)
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    (
        Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())),
        wrote_new,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_upgrade_thumbnail_url() {
        let raw = "https://lh3.googleusercontent.com/abc123=w120-h120-l90-rj";
        assert_eq!(
            upgrade_thumbnail_url(raw),
            "https://lh3.googleusercontent.com/abc123=w544-h544-l90-rj"
        );
        let yt = "https://i.ytimg.com/vi/xyz/hqdefault.jpg";
        assert_eq!(upgrade_thumbnail_url(yt), yt);
    }

    #[test]
    fn test_evict_covers_disk_lru_removes_oldest_first() {
        let dir = std::env::temp_dir().join(format!("vesper_cover_lru_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let f1 = dir.join("old.img");
        let f2 = dir.join("mid.img");
        let f3 = dir.join("new.img");
        fs::write(&f1, vec![1u8; 600]).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&f2, vec![2u8; 600]).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&f3, vec![3u8; 600]).unwrap();

        let removed = evict_covers_disk_lru(&dir, 1000);
        assert_eq!(removed, 2);
        assert!(!f1.exists());
        assert!(!f2.exists());
        assert!(f3.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
