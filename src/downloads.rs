use crate::models::{DownloadFormat, Track};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadedItem {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub format: String,
    pub size_bytes: u64,
    pub video_id: Option<String>,
    pub thumbnail_url: Option<String>,
    pub downloaded_unix: u64,
}

impl DownloadedItem {
    pub fn to_local_track(&self) -> Track {
        Track {
            video_id: format!("local:{}", self.path.to_string_lossy()),
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            duration_text: String::new(),
            duration_secs: None,
            thumbnail_url: self.thumbnail_url.clone(),
            is_liked: false,
            is_disliked: false,
            set_video_id: None,
            artist_browse_id: None,
            album_browse_id: None,
        }
    }
}

pub fn downloads_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let dir = home.join("Downloads").join("Vesper");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn sanitize_filename(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            _ if c.is_control() => ' ',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "track".into()
    } else {
        trimmed.chars().take(120).collect()
    }
}

pub fn expected_download_path(track: &Track, format: DownloadFormat) -> PathBuf {
    let dir = downloads_dir();
    let base = if track.artist.is_empty() {
        sanitize_filename(&track.title)
    } else {
        sanitize_filename(&format!("{} - {}", track.artist, track.title))
    };
    dir.join(format!("{base}.{}", format.ext()))
}

pub fn download_track_to_disk(
    track: &Track,
    source: &str,
    is_local_source: bool,
    user_agent: Option<&str>,
    format: DownloadFormat,
) -> Result<DownloadedItem, String> {
    let dir = downloads_dir();
    let base = if track.artist.is_empty() {
        sanitize_filename(&track.title)
    } else {
        sanitize_filename(&format!("{} - {}", track.artist, track.title))
    };
    let final_path = dir.join(format!("{base}.{}", format.ext()));
    let tmp_path = dir.join(format!(".{base}.part.{}", format.ext()));

    // Optionally download cover art for MP3/M4A embedding
    let cover_tmp: Option<PathBuf> = if matches!(format, DownloadFormat::Mp3 | DownloadFormat::M4a)
    {
        track.thumbnail_url.as_deref().and_then(|url| {
            let p = dir.join(format!(".{base}.cover.jpg"));
            download_cover_file(url, &p).ok().map(|_| p)
        })
    } else {
        None
    };

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-nostdin", "-hide_banner", "-loglevel", "error"]);
    if !is_local_source {
        if let Some(ua) = user_agent {
            cmd.args(["-user_agent", ua]);
        }
    }
    cmd.args(["-i", source]);
    if let Some(ref cov) = cover_tmp {
        cmd.args(["-i", &cov.to_string_lossy()]);
        cmd.args([
            "-map",
            "0:a:0",
            "-map",
            "1:v:0",
            "-c:v",
            "mjpeg",
            "-disposition:v:0",
            "attached_pic",
        ]);
    } else {
        cmd.args(["-vn"]);
    }

    match format {
        DownloadFormat::Opus => {
            cmd.args(["-c:a", "libopus", "-b:a", "160k"]);
        }
        DownloadFormat::Mp3 => {
            cmd.args(["-c:a", "libmp3lame", "-b:a", "320k", "-id3v2_version", "3"]);
        }
        DownloadFormat::M4a => {
            cmd.args(["-c:a", "aac", "-b:a", "256k", "-movflags", "+faststart"]);
        }
    }

    cmd.args([
        "-metadata",
        &format!("title={}", track.title),
        "-metadata",
        &format!("artist={}", track.artist),
    ]);
    if !track.album.is_empty() {
        cmd.args(["-metadata", &format!("album={}", track.album)]);
    }
    cmd.arg(&tmp_path);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let out = cmd
        .output()
        .map_err(|e| format!("ffmpeg indirirken hata: {e}"))?;

    if let Some(ref cov) = cover_tmp {
        let _ = fs::remove_file(cov);
    }

    if !out.status.success() {
        let _ = fs::remove_file(&tmp_path);
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Download failed: {}", stderr.trim()));
    }

    fs::rename(&tmp_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("Dosya kaydedilemedi: {e}")
    })?;

    let size_bytes = fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let item = DownloadedItem {
        path: final_path.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        album: track.album.clone(),
        format: format.short_label().to_string(),
        size_bytes,
        video_id: Some(track.video_id.clone()),
        thumbnail_url: track.thumbnail_url.clone(),
        downloaded_unix: now,
    };

    let mut idx = load_downloads_index(&dir);
    if let Some(fname) = final_path.file_name().and_then(|s| s.to_str()) {
        idx.insert(fname.to_string(), item.clone());
        save_downloads_index(&dir, &idx);
    }

    Ok(item)
}

pub fn list_downloaded_files() -> Vec<DownloadedItem> {
    let dir = downloads_dir();
    let idx = load_downloads_index(&dir);
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();

    for ent in rd.flatten() {
        let p = ent.path();
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "opus" | "mp3" | "m4a" | "flac" | "ogg" | "webm") {
            continue;
        }
        let Ok(meta) = ent.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let fname = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if fname.starts_with('.') {
            continue;
        }

        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        if let Some(existing) = idx.get(&fname) {
            let mut it = existing.clone();
            it.path = p;
            it.size_bytes = meta.len();
            items.push(it);
        } else {
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Track");
            let (artist, title) = match stem.split_once(" - ") {
                Some((a, t)) => (a.trim().to_string(), t.trim().to_string()),
                None => ("Downloads".into(), stem.to_string()),
            };
            items.push(DownloadedItem {
                path: p,
                title,
                artist,
                album: String::new(),
                format: ext.to_ascii_uppercase(),
                size_bytes: meta.len(),
                video_id: None,
                thumbnail_url: None,
                downloaded_unix: mtime,
            });
        }
    }

    items.sort_by_key(|a| std::cmp::Reverse(a.downloaded_unix));
    items
}

fn delete_downloaded_file_in(dir: &Path, path: &Path) -> Result<(), String> {
    let canonical_dir =
        fs::canonicalize(dir).map_err(|e| format!("İndirme klasörü doğrulanamadı: {e}"))?;
    let canonical_path =
        fs::canonicalize(path).map_err(|e| format!("Dosya yolu doğrulanamadı: {e}"))?;
    if !canonical_path.starts_with(&canonical_dir) || canonical_path == canonical_dir {
        return Err(
            "Geçersiz silme yolu: yalnızca indirme klasöründeki dosyalar silinebilir".into(),
        );
    }
    fs::remove_file(&canonical_path).map_err(|e| format!("Dosya silinemedi: {e}"))?;
    if let Some(fname) = canonical_path.file_name().and_then(|s| s.to_str()) {
        let mut idx = load_downloads_index(&canonical_dir);
        idx.remove(fname);
        save_downloads_index(&canonical_dir, &idx);
    }
    Ok(())
}

pub fn delete_downloaded_file(path: &Path) -> Result<(), String> {
    delete_downloaded_file_in(&downloads_dir(), path)
}

fn download_cover_file(url: &str, dest: &Path) -> Result<(), String> {
    let client = Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;
    let bytes = client
        .get(url)
        .send()
        .map_err(|e| e.to_string())?
        .bytes()
        .map_err(|e| e.to_string())?;
    fs::write(dest, &bytes).map_err(|e| e.to_string())
}

fn load_downloads_index(dir: &Path) -> HashMap<String, DownloadedItem> {
    let p = dir.join(".vesper-downloads.json");
    match fs::read_to_string(p) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => HashMap::new(),
    }
}

fn save_downloads_index(dir: &Path, map: &HashMap<String, DownloadedItem>) {
    let p = dir.join(".vesper-downloads.json");
    if let Ok(json) = serde_json::to_string_pretty(map) {
        let tmp = p.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, &p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(
            sanitize_filename("Artist / Title: Best?*"),
            "Artist _ Title_ Best__"
        );
        assert_eq!(sanitize_filename("   "), "track");
    }

    #[test]
    fn test_delete_downloaded_file_rejects_path_traversal() {
        let root = std::env::temp_dir().join(format!("vesper_dl_del_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dl_dir = root.join("downloads");
        fs::create_dir_all(&dl_dir).unwrap();

        let outside = root.join("outside.txt");
        fs::write(&outside, "keep me").unwrap();

        let inside = dl_dir.join("song.opus");
        fs::write(&inside, "delete me").unwrap();

        // Reject relative traversal escaping downloads_dir
        let traversal = dl_dir.join("../outside.txt");
        assert!(delete_downloaded_file_in(&dl_dir, &traversal).is_err());
        assert!(outside.is_file());

        // Reject direct outside path
        assert!(delete_downloaded_file_in(&dl_dir, &outside).is_err());
        assert!(outside.is_file());

        // Reject deleting downloads_dir itself
        assert!(delete_downloaded_file_in(&dl_dir, &dl_dir).is_err());
        assert!(dl_dir.is_dir());

        // Reject symlink inside downloads_dir pointing outside
        #[cfg(unix)]
        {
            let link = dl_dir.join("evil_link.opus");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert!(delete_downloaded_file_in(&dl_dir, &link).is_err());
            assert!(outside.is_file());
        }

        // Allow deleting legitimate file inside downloads_dir
        assert!(delete_downloaded_file_in(&dl_dir, &inside).is_ok());
        assert!(!inside.exists());

        let _ = fs::remove_dir_all(&root);
    }
}
