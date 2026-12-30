use crate::config::cache_dir;
use crate::models::Track;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedTrackMeta {
    pub track: Track,
    #[serde(default)]
    pub loudness_db: Option<f32>,
    #[serde(default)]
    pub cached_unix: u64,
}

#[derive(Debug, Clone)]
pub struct CachedTrackEntry {
    pub track: Track,
    pub size_bytes: u64,
    pub cached_unix: u64,
}

#[derive(Clone)]
pub struct AudioCache {
    dir: PathBuf,
    in_flight: Arc<Mutex<HashSet<String>>>,
    index: Arc<Mutex<HashMap<String, CachedTrackMeta>>>,
}

impl AudioCache {
    pub fn new() -> Self {
        let dir = cache_dir().join("audio");
        let _ = fs::create_dir_all(&dir);
        let index = load_index(&dir);
        Self {
            dir,
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            index: Arc::new(Mutex::new(index)),
        }
    }

    #[cfg(test)]
    pub fn with_dir(dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&dir);
        let index = load_index(&dir);
        Self {
            dir,
            in_flight: Arc::new(Mutex::new(HashSet::new())),
            index: Arc::new(Mutex::new(index)),
        }
    }

    pub fn path_for(&self, video_id: &str) -> PathBuf {
        let safe: String = video_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        self.dir.join(format!("{safe}.audio"))
    }

    pub fn part_path_for(&self, video_id: &str, gen: u64) -> PathBuf {
        let safe: String = video_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        self.dir.join(format!("{safe}.{gen}.part"))
    }

    /// Atomically promotes a streamed `.part` file into `<video_id>.audio`, records metadata,
    /// and enforces LRU eviction.
    pub fn commit_streamed_part(
        &self,
        track: &Track,
        part_path: &Path,
        loudness_db: Option<f32>,
        max_mb: u64,
    ) -> Option<PathBuf> {
        if max_mb == 0 {
            let _ = fs::remove_file(part_path);
            return None;
        }
        let len = fs::metadata(part_path).ok()?.len();
        if len < 8192 {
            let _ = fs::remove_file(part_path);
            return None;
        }
        let final_path = self.path_for(&track.video_id);
        if fs::rename(part_path, &final_path).is_err() {
            let _ = fs::remove_file(part_path);
            return None;
        }
        touch_mtime(&final_path);
        self.record_meta(track, loudness_db);
        self.evict_lru(max_mb * 1024 * 1024);
        Some(final_path)
    }

    pub fn record_meta(&self, track: &Track, loudness_db: Option<f32>) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Ok(mut guard) = self.index.lock() {
            guard.insert(
                track.video_id.clone(),
                CachedTrackMeta {
                    track: track.clone(),
                    loudness_db,
                    cached_unix: now,
                },
            );
            save_index(&self.dir, &guard);
        }
    }

    /// Backfills missing `index.json` entries for legacy `.audio` files already on disk.
    /// Returns `true` if at least one cached track gained metadata.
    pub fn backfill_meta(&self, tracks: &[Track]) -> bool {
        if tracks.is_empty() {
            return false;
        }
        let Ok(mut guard) = self.index.lock() else {
            return false;
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut changed = false;
        for t in tracks {
            if t.video_id.is_empty()
                || t.video_id.starts_with("local:")
                || guard.contains_key(&t.video_id)
            {
                continue;
            }
            if self.is_cached(&t.video_id) {
                guard.insert(
                    t.video_id.clone(),
                    CachedTrackMeta {
                        track: t.clone(),
                        loudness_db: None,
                        cached_unix: now,
                    },
                );
                changed = true;
            }
        }
        if changed {
            save_index(&self.dir, &guard);
        }
        changed
    }

    pub fn get_loudness_db(&self, video_id: &str) -> Option<f32> {
        self.index
            .lock()
            .ok()
            .and_then(|g| g.get(video_id).and_then(|m| m.loudness_db))
    }

    /// Returns cached local file path if present and non-empty, updating its mtime for LRU.
    pub fn get_cached_path(&self, video_id: &str) -> Option<PathBuf> {
        let p = self.path_for(video_id);
        let meta = fs::metadata(&p).ok()?;
        if !meta.is_file() || meta.len() < 8192 {
            return None;
        }
        touch_mtime(&p);
        Some(p)
    }

    pub fn is_cached(&self, video_id: &str) -> bool {
        let p = self.path_for(video_id);
        fs::metadata(&p)
            .map(|m| m.is_file() && m.len() >= 8192)
            .unwrap_or(false)
    }

    /// Lists all valid cached `.audio` tracks sorted newest-first.
    pub fn list_cached_tracks(&self) -> Vec<CachedTrackEntry> {
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let meta_map = self.index.lock().map(|g| g.clone()).unwrap_or_default();
        let mut out = Vec::new();

        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("audio") {
                continue;
            }
            let Ok(m) = ent.metadata() else {
                continue;
            };
            if !m.is_file() || m.len() < 8192 {
                continue;
            }
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);

            if let Some(cm) = meta_map.get(stem) {
                out.push(CachedTrackEntry {
                    track: cm.track.clone(),
                    size_bytes: m.len(),
                    cached_unix: cm.cached_unix.max(mtime),
                });
            } else {
                out.push(CachedTrackEntry {
                    track: Track {
                        video_id: stem.to_string(),
                        title: format!("Cached Track ({stem})"),
                        artist: "Local Cache".into(),
                        album: String::new(),
                        duration_text: String::new(),
                        duration_secs: None,
                        thumbnail_url: None,
                        is_liked: false,
                        is_disliked: false,
                        set_video_id: None,
                        artist_browse_id: None,
                        album_browse_id: None,
                    },
                    size_bytes: m.len(),
                    cached_unix: mtime,
                });
            }
        }

        out.sort_by_key(|a| std::cmp::Reverse(a.cached_unix));
        out
    }

    pub fn remove_track(&self, video_id: &str) {
        let p = self.path_for(video_id);
        let _ = fs::remove_file(p);
        if let Ok(mut guard) = self.index.lock() {
            guard.remove(video_id);
            save_index(&self.dir, &guard);
        }
    }

    /// Download audio stream in the background into `~/.cache/vesper/audio/<video_id>.audio`
    /// using an atomic `.part` file, then enforce LRU size limit.
    pub fn download_in_background<F>(
        &self,
        track: Track,
        stream_url: String,
        user_agent: Option<String>,
        loudness_db: Option<f32>,
        max_mb: u64,
        on_done: F,
    ) where
        F: FnOnce(String, PathBuf) + Send + 'static,
    {
        let video_id = track.video_id.clone();
        if max_mb == 0 || self.is_cached(&video_id) {
            if self.is_cached(&video_id) {
                self.record_meta(&track, loudness_db);
            }
            return;
        }

        {
            let Ok(mut guard) = self.in_flight.lock() else {
                return;
            };
            if !guard.insert(video_id.clone()) {
                return; // already downloading
            }
        }

        let cache = self.clone();
        thread::Builder::new()
            .name(format!("vesper-cache-dl-{video_id}"))
            .spawn(move || {
                let result = cache.download_sync(&video_id, &stream_url, user_agent.as_deref());
                if let Ok(mut guard) = cache.in_flight.lock() {
                    guard.remove(&video_id);
                }
                if let Ok(final_path) = result {
                    cache.record_meta(&track, loudness_db);
                    cache.evict_lru(max_mb * 1024 * 1024);
                    on_done(video_id, final_path);
                }
            })
            .ok();
    }

    fn download_sync(
        &self,
        video_id: &str,
        stream_url: &str,
        user_agent: Option<&str>,
    ) -> Result<PathBuf, String> {
        let final_path = self.path_for(video_id);
        let part_path = final_path.with_extension("part");

        let client = Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(360))
            .build()
            .map_err(|e| e.to_string())?;

        let ua = user_agent
            .unwrap_or("Mozilla/5.0 (X11; Linux x86_64; rv:136.0) Gecko/20100101 Firefox/136.0");

        let mut resp = client
            .get(stream_url)
            .header("User-Agent", ua)
            .send()
            .map_err(|e| e.to_string())?;

        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }

        let mut file = File::create(&part_path).map_err(|e| e.to_string())?;
        let copied = io::copy(&mut resp, &mut file).map_err(|e| {
            let _ = fs::remove_file(&part_path);
            e.to_string()
        })?;
        file.flush().map_err(|e| e.to_string())?;
        drop(file);

        if copied < 8192 {
            let _ = fs::remove_file(&part_path);
            return Err("Downloaded audio file is too small".into());
        }

        fs::rename(&part_path, &final_path).map_err(|e| {
            let _ = fs::remove_file(&part_path);
            e.to_string()
        })?;
        touch_mtime(&final_path);
        Ok(final_path)
    }

    /// Evicts oldest-accessed `.audio` files until total cache size <= `max_bytes`.
    pub fn evict_lru(&self, max_bytes: u64) {
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut entries: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
        let mut total: u64 = 0;

        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("audio") {
                continue;
            }
            if let Ok(meta) = ent.metadata() {
                let len = meta.len();
                let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                total = total.saturating_add(len);
                entries.push((p, len, mtime));
            }
        }

        if total <= max_bytes {
            return;
        }

        entries.sort_by_key(|(_, _, mtime)| *mtime);
        let mut removed_ids = Vec::new();
        for (p, len, _) in entries {
            if total <= max_bytes {
                break;
            }
            if fs::remove_file(&p).is_ok() {
                total = total.saturating_sub(len);
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    removed_ids.push(stem.to_string());
                }
            }
        }
        if !removed_ids.is_empty() {
            if let Ok(mut guard) = self.index.lock() {
                for id in removed_ids {
                    guard.remove(&id);
                }
                save_index(&self.dir, &guard);
            }
        }
    }

    /// Returns `(file_count, total_bytes)`.
    pub fn stats(&self) -> (usize, u64) {
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return (0, 0);
        };
        let mut count = 0usize;
        let mut total = 0u64;
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) == Some("audio") {
                if let Ok(meta) = ent.metadata() {
                    count += 1;
                    total = total.saturating_add(meta.len());
                }
            }
        }
        (count, total)
    }

    pub fn clear(&self) {
        if let Ok(rd) = fs::read_dir(&self.dir) {
            for ent in rd.flatten() {
                let _ = fs::remove_file(ent.path());
            }
        }
        if let Ok(mut guard) = self.index.lock() {
            guard.clear();
        }
    }
}

fn load_index(dir: &Path) -> HashMap<String, CachedTrackMeta> {
    let p = dir.join("index.json");
    let mut map: HashMap<String, CachedTrackMeta> = match fs::read_to_string(&p) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => HashMap::new(),
    };
    let before = map.len();
    map.retain(|vid, _| {
        let safe: String = vid
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        fs::metadata(dir.join(format!("{safe}.audio")))
            .map(|m| m.is_file() && m.len() >= 8192)
            .unwrap_or(false)
    });
    if map.len() != before {
        save_index(dir, &map);
    }
    map
}

fn save_index(dir: &Path, map: &HashMap<String, CachedTrackMeta>) {
    let p = dir.join("index.json");
    if let Ok(json) = serde_json::to_string(map) {
        let tmp = p.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, &p);
        }
    }
}

fn touch_mtime(path: &Path) {
    if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lru_eviction_keeps_newest_files() {
        let dir = std::env::temp_dir().join(format!("vesper_cache_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cache = AudioCache::with_dir(dir.clone());

        let f1 = cache.path_for("track_old");
        let f2 = cache.path_for("track_mid");
        let f3 = cache.path_for("track_new");

        let payload = vec![0u8; 10_000];
        fs::write(&f1, &payload).unwrap();
        std::thread::sleep(Duration::from_millis(15));
        fs::write(&f2, &payload).unwrap();
        std::thread::sleep(Duration::from_millis(15));
        fs::write(&f3, &payload).unwrap();

        std::thread::sleep(Duration::from_millis(15));
        assert!(cache.get_cached_path("track_old").is_some());

        cache.evict_lru(22_000);

        assert!(f1.is_file(), "recently accessed track_old should survive");
        assert!(!f2.is_file(), "oldest track_mid should be evicted");
        assert!(f3.is_file(), "newest track_new should survive");

        let (count, bytes) = cache.stats();
        assert_eq!(count, 2);
        assert_eq!(bytes, 20_000);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_backfill_meta_only_updates_existing_unindexed_files() {
        let dir = std::env::temp_dir().join(format!("vesper_backfill_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cache = AudioCache::with_dir(dir.clone());

        fs::write(cache.path_for("cached_id"), vec![1u8; 10_000]).unwrap();
        let t_cached = Track {
            video_id: "cached_id".into(),
            title: "Real Song".into(),
            artist: "Real Artist".into(),
            album: String::new(),
            duration_text: "3:00".into(),
            duration_secs: Some(180),
            thumbnail_url: None,
            is_liked: false,
            is_disliked: false,
            set_video_id: None,
            artist_browse_id: None,
            album_browse_id: None,
        };
        let t_missing = Track {
            video_id: "not_on_disk".into(),
            title: "Ghost".into(),
            ..t_cached.clone()
        };

        assert!(cache.backfill_meta(&[t_cached.clone(), t_missing]));
        assert!(!cache.backfill_meta(&[t_cached]));
        let listed = cache.list_cached_tracks();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].track.title, "Real Song");

        let _ = fs::remove_dir_all(&dir);
    }
}
