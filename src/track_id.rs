use serde_json::Value;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SONGREC_FLATPAK_ID: &str = "re.fossplant.songrec";

fn track_id_dir_in(base_cache: &Path) -> Result<PathBuf, String> {
    let dir = base_cache.join("track_id");
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create track_id cache dir: {e}"))?;
    #[cfg(unix)]
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("Failed to set track_id dir permissions: {e}"))?;
    Ok(dir)
}

fn track_id_dir() -> Result<PathBuf, String> {
    track_id_dir_in(&crate::config::cache_dir())
}

fn flatpak_filesystem_arg(track_dir: &Path) -> String {
    format!("--filesystem={}:ro", track_dir.display())
}

#[derive(Debug, Clone)]
pub struct TrackIdMatch {
    pub title: String,
    pub artist: String,
    pub cover_url: Option<String>,
}

impl TrackIdMatch {
    pub fn search_query(&self) -> String {
        if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} {}", self.artist, self.title)
        }
    }
}

enum SongRecBackend {
    Native(PathBuf),
    Flatpak,
    UvRecognizer(PathBuf),
}

fn find_songrec_backend() -> Option<SongRecBackend> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let candidates = [
        home.join(".local/bin/songrec"),
        home.join(".cargo/bin/songrec"),
        PathBuf::from("/usr/local/bin/songrec"),
        PathBuf::from("/usr/bin/songrec"),
    ];
    for c in candidates {
        if c.is_file() {
            return Some(SongRecBackend::Native(c));
        }
    }
    if let Ok(o) = Command::new("which").arg("songrec").output() {
        if o.status.success() {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !s.is_empty() {
                return Some(SongRecBackend::Native(PathBuf::from(s)));
            }
        }
    }
    if let Ok(o) = Command::new("flatpak")
        .args(["info", SONGREC_FLATPAK_ID])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
    {
        if o.success() {
            return Some(SongRecBackend::Flatpak);
        }
    }
    let uv_candidates = [
        PathBuf::from("/usr/bin/uv"),
        home.join(".local/bin/uv"),
        PathBuf::from("/usr/local/bin/uv"),
    ];
    for uv in uv_candidates {
        if uv.is_file() {
            return Some(SongRecBackend::UvRecognizer(uv));
        }
    }
    None
}

pub fn is_songrec_available() -> bool {
    find_songrec_backend().is_some()
}

/// Captures 8.5 seconds from the PipeWire/PulseAudio default output monitor (system audio)
/// and recognizes the playing track via SongRec (native binary/Flatpak) or uv with the Python recognizer.
pub fn recognize_system_audio() -> Result<TrackIdMatch, String> {
    let backend = find_songrec_backend().ok_or_else(|| {
        "No audio recognizer found (install songrec or uv)".to_string()
    })?;

    let monitor = detect_default_monitor();
    let track_dir = track_id_dir()?;
    let cache_tmp = track_dir.join(format!(
        "track_id_{}_{}.wav",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));

    let rec_out = Command::new("ffmpeg")
        .args([
            "-y",
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "pulse",
            "-i",
            &monitor,
            "-t",
            "8.5",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-f",
            "wav",
        ])
        .arg(&cache_tmp)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Failed to capture system audio (ffmpeg): {e}"))?;

    if !rec_out.status.success() {
        let _ = fs::remove_file(&cache_tmp);
        let err = String::from_utf8_lossy(&rec_out.stderr);
        return Err(format!("Failed to record system audio ({monitor}): {}", err.trim()));
    }

    let mut cmd = match backend {
        SongRecBackend::Native(bin) => {
            let mut c = Command::new(bin);
            c.arg("audio-file-to-recognized-song").arg(&cache_tmp);
            c
        }
        SongRecBackend::Flatpak => {
            let fs_arg = flatpak_filesystem_arg(&track_dir);
            let mut c = Command::new("flatpak");
            c.args([
                "run",
                &fs_arg,
                SONGREC_FLATPAK_ID,
                "audio-file-to-recognized-song",
            ])
            .arg(&cache_tmp);
            c
        }
        SongRecBackend::UvRecognizer(uv_bin) => {
            let mut c = Command::new(uv_bin);
            c.args([
                "run",
                "--quiet",
                "--with",
                "shazamio",
                "python3",
                "-c",
                "import asyncio,json,sys; from shazamio import Shazam; print(json.dumps(asyncio.run(Shazam(segment_duration_seconds=8).recognize(sys.argv[1]))))",
            ])
            .arg(&cache_tmp);
            c
        }
    };

    let out = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| {
            let _ = fs::remove_file(&cache_tmp);
            format!("Failed to run recognizer: {e}")
        })?;

    let _ = fs::remove_file(&cache_tmp);

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Recognizer error: {}", err.trim()));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_songrec_json(&stdout)
}

fn detect_default_monitor() -> String {
    if let Ok(out) = Command::new("pactl").arg("get-default-sink").output() {
        if out.status.success() {
            let sink = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !sink.is_empty() {
                return format!("{sink}.monitor");
            }
        }
    }
    "@DEFAULT_MONITOR@".into()
}

fn parse_songrec_json(raw: &str) -> Result<TrackIdMatch, String> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|_| "Failed to parse track recognition response".to_string())?;
    let track = val.get("track").ok_or_else(|| {
        "No song match found. Make sure audio is playing and try again.".to_string()
    })?;

    let title = track
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if title.is_empty() {
        return Err("No song match found.".into());
    }
    let artist = track
        .get("subtitle")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let cover_url = track
        .pointer("/images/coverart")
        .or_else(|| track.pointer("/images/background"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    Ok(TrackIdMatch {
        title,
        artist,
        cover_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_songrec_json_match_and_no_match() {
        let ok_json = r#"{"track":{"title":"Instant Crush","subtitle":"Daft Punk","images":{"coverart":"https://img/a.jpg"}}}"#;
        let m = parse_songrec_json(ok_json).expect("should match");
        assert_eq!(m.title, "Instant Crush");
        assert_eq!(m.artist, "Daft Punk");
        assert_eq!(m.search_query(), "Daft Punk Instant Crush");
        assert_eq!(m.cover_url.as_deref(), Some("https://img/a.jpg"));

        assert!(parse_songrec_json(r#"{"matches":[]}"#).is_err());
    }

    #[test]
    fn test_track_id_isolated_dir_and_flatpak_mount() {
        let base = std::env::temp_dir().join(format!("vesper_track_id_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let dir = track_id_dir_in(&base).expect("should create track_id subdir");
        assert_eq!(dir, base.join("track_id"));
        assert_ne!(dir, base);
        assert!(dir.is_dir());

        #[cfg(unix)]
        {
            let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        let fs_arg = flatpak_filesystem_arg(&dir);
        assert_eq!(fs_arg, format!("--filesystem={}:ro", dir.display()));
        assert!(fs_arg.ends_with("/track_id:ro"));

        let _ = fs::remove_dir_all(&base);
    }
}
