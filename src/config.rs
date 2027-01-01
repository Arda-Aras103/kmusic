use crate::models::{AppConfig, DiscoveryVault, HomeShelf, PlaybackSessionState};
use directories::ProjectDirs;
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn config_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("dev", "ardaaras", "vesper") {
        let p = dirs.config_dir().to_path_buf();
        let _ = fs::create_dir_all(&p);
        return p;
    }
    let fallback = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
        .join(".config")
        .join("vesper");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

pub fn cache_dir() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("dev", "ardaaras", "vesper") {
        let p = dirs.cache_dir().to_path_buf();
        let _ = fs::create_dir_all(&p);
        return p;
    }
    let fallback = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
        .join(".cache")
        .join("vesper");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

pub fn config_file_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn state_file_path() -> PathBuf {
    config_dir().join("state.json")
}

pub fn vault_file_path() -> PathBuf {
    config_dir().join("vault.json")
}

pub fn home_cache_file_path() -> PathBuf {
    cache_dir().join("home_cache.json")
}

pub fn load_home_cache_from(path: &Path) -> Vec<HomeShelf> {
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

pub fn save_home_cache_to(path: &Path, shelves: &[HomeShelf]) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string(shelves) {
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

pub fn load_home_cache() -> Vec<HomeShelf> {
    load_home_cache_from(&home_cache_file_path())
}

pub fn save_home_cache(shelves: &[HomeShelf]) {
    save_home_cache_to(&home_cache_file_path(), shelves);
}

pub fn clear_home_cache() {
    let _ = fs::remove_file(home_cache_file_path());
}

pub fn load_config() -> AppConfig {
    let path = config_file_path();
    match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config_to(path: &Path, cfg: &AppConfig) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let tmp = path.with_extension("json.tmp");
        let mut opts = OpenOptions::new();
        opts.create(true).truncate(true).write(true);
        #[cfg(unix)]
        opts.mode(0o600);
        if let Ok(mut file) = opts.open(&tmp) {
            #[cfg(unix)]
            let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
            if file.write_all(json.as_bytes()).is_ok() {
                drop(file);
                let _ = fs::rename(&tmp, path);
            }
        }
    }
}

pub fn save_config(cfg: &AppConfig) {
    save_config_to(&config_file_path(), cfg);
}

pub fn load_session_state_from(path: &Path) -> PlaybackSessionState {
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => PlaybackSessionState::default(),
    }
}

pub fn save_session_state_to(path: &Path, state: &PlaybackSessionState) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

pub fn load_session_state() -> PlaybackSessionState {
    load_session_state_from(&state_file_path())
}

pub fn save_session_state(state: &PlaybackSessionState) {
    save_session_state_to(&state_file_path(), state);
}

pub fn load_vault() -> DiscoveryVault {
    match fs::read_to_string(vault_file_path()) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => DiscoveryVault::default(),
    }
}

pub fn save_vault(vault: &DiscoveryVault) {
    let path = vault_file_path();
    if let Ok(json) = serde_json::to_string_pretty(vault) {
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}

/// Lists available EasyEffects output presets on the local Linux host.
pub fn list_easyeffects_presets() -> Vec<String> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let dirs = [
        home.join(".config/easyeffects/output"),
        home.join(".local/share/easyeffects/output"),
        home.join(".var/app/com.github.wwmm.easyeffects/config/easyeffects/output"),
    ];
    let mut names = BTreeSet::new();
    for dir in dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.extension().and_then(|e| e.to_str()) == Some("json") {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        names.insert(stem.to_string());
                    }
                }
            }
        }
    }
    names.into_iter().collect()
}

pub fn apply_easyeffects_preset(preset_name: &str) -> Result<(), String> {
    let status = Command::new("easyeffects")
        .args(["-l", preset_name])
        .status()
        .map_err(|e| format!("Failed to run easyeffects: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Failed to load EasyEffects preset: {preset_name}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Track;

    #[test]
    fn test_session_state_round_trip() {
        let dir = std::env::temp_dir().join(format!("vesper_state_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("state.json");

        assert_eq!(
            load_session_state_from(&path),
            PlaybackSessionState::default()
        );

        let t1 = Track {
            video_id: "vid_1".into(),
            title: "空想メソロギヰ".into(),
            artist: "妖精帝國".into(),
            album: "Single".into(),
            duration_text: "4:01".into(),
            duration_secs: Some(241),
            thumbnail_url: Some("https://example.com/1.jpg".into()),
            is_liked: true,
            is_disliked: false,
            set_video_id: None,
            artist_browse_id: Some("UC123".into()),
            album_browse_id: Some("MPREb123".into()),
        };
        let t2 = Track {
            video_id: "vid_2".into(),
            title: "YIN YANG".into(),
            artist: "Motive".into(),
            album: String::new(),
            duration_text: "3:01".into(),
            duration_secs: Some(181),
            thumbnail_url: None,
            is_liked: false,
            is_disliked: false,
            set_video_id: None,
            artist_browse_id: None,
            album_browse_id: None,
        };

        let expected = PlaybackSessionState {
            queue: vec![t1.clone(), t2.clone()],
            queue_index: Some(1),
            played_history: vec![t1],
            current_track: Some(t2),
            position_secs: 74.5,
            duration_secs: 181.0,
        };

        save_session_state_to(&path, &expected);
        let loaded = load_session_state_from(&path);
        assert_eq!(loaded, expected);

        fs::write(&path, "{not valid json").unwrap();
        assert_eq!(
            load_session_state_from(&path),
            PlaybackSessionState::default()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_home_cache_round_trip() {
        use crate::models::ShelfItem;
        let dir = std::env::temp_dir().join(format!("vesper_home_cache_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("home_cache.json");

        assert!(load_home_cache_from(&path).is_empty());

        let shelves = vec![HomeShelf {
            title: "Quick picks".into(),
            items: vec![ShelfItem::Track(Track {
                video_id: "abc123".into(),
                title: "Recollect".into(),
                artist: "Konomi Suzuki".into(),
                album: "Single".into(),
                duration_text: "3:11".into(),
                duration_secs: Some(191),
                thumbnail_url: Some("https://example.com/art.jpg".into()),
                is_liked: true,
                is_disliked: false,
                set_video_id: None,
                artist_browse_id: None,
                album_browse_id: None,
            })],
        }];

        save_home_cache_to(&path, &shelves);
        let loaded = load_home_cache_from(&path);
        assert_eq!(loaded, shelves);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_save_config_permissions_0600() {
        let dir = std::env::temp_dir().join(format!("vesper_cfg_perms_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.json");

        let cfg = AppConfig {
            manual_cookie_header: Some("SAPISID=secret_value".into()),
            ..Default::default()
        };

        save_config_to(&path, &cfg);
        assert!(path.is_file());

        #[cfg(unix)]
        {
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let loaded: AppConfig = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            loaded.manual_cookie_header.as_deref(),
            Some("SAPISID=secret_value")
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
