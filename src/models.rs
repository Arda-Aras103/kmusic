use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct YouTubeAccount {
    pub name: String,
    pub handle: String,
    pub page_id: Option<String>,
    pub is_selected: bool,
}

impl YouTubeAccount {
    pub fn display_label(&self) -> String {
        if self.handle.is_empty() {
            if self.page_id.is_some() {
                format!("{} (Brand Account)", self.name)
            } else {
                self.name.clone()
            }
        } else {
            format!("{} ({})", self.name, self.handle)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Track {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_text: String,
    pub duration_secs: Option<u64>,
    pub thumbnail_url: Option<String>,
    pub is_liked: bool,
    #[serde(default)]
    pub is_disliked: bool,
    pub set_video_id: Option<String>,
    #[serde(default)]
    pub artist_browse_id: Option<String>,
    #[serde(default)]
    pub album_browse_id: Option<String>,
}

impl Track {
    pub fn display_subtitle(&self) -> String {
        if self.album.is_empty() {
            self.artist.clone()
        } else if self.artist.is_empty() {
            self.album.clone()
        } else {
            format!("{} • {}", self.artist, self.album)
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaylistSummary {
    pub browse_id: String,
    pub playlist_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub thumbnail_url: Option<String>,
    pub is_album: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum ShelfItem {
    Track(Track),
    Playlist(PlaylistSummary),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HomeShelf {
    pub title: String,
    pub items: Vec<ShelfItem>,
}

#[derive(Debug, Clone)]
pub struct PlaylistDetail {
    pub browse_id: String,
    pub title: String,
    pub subtitle: String,
    pub thumbnail_url: Option<String>,
    pub tracks: Vec<Track>,
    pub continuation: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ArtistSummary {
    pub browse_id: String,
    pub name: String,
    pub subtitle: String,
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ArtistDetail {
    pub browse_id: String,
    pub name: String,
    pub description: String,
    pub subscribers: String,
    pub thumbnail_url: Option<String>,
    pub top_songs: Vec<Track>,
    pub albums: Vec<PlaylistSummary>,
    pub singles: Vec<PlaylistSummary>,
    pub related_artists: Vec<ArtistSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DownloadFormat {
    #[default]
    Opus,
    Mp3,
    M4a,
}

impl DownloadFormat {
    #[cfg(feature = "offline-export")]
    pub fn ext(self) -> &'static str {
        match self {
            Self::Opus => "opus",
            Self::Mp3 => "mp3",
            Self::M4a => "m4a",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Opus => "OPUS (Best quality/size)",
            Self::Mp3 => "MP3 (320 kbps)",
            Self::M4a => "M4A / AAC (256 kbps)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Opus => "OPUS",
            Self::Mp3 => "MP3",
            Self::M4a => "M4A",
        }
    }
}

pub const EQ_FREQS: [f32; 10] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EqPreset {
    #[default]
    Flat,
    BassBoost,
    Vocal,
    Rock,
    Electronic,
    LateNight,
    Custom,
}

impl EqPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::Flat => "Flat",
            Self::BassBoost => "Bass Boost",
            Self::Vocal => "Vocal & Clarity",
            Self::Rock => "Rock / Metal",
            Self::Electronic => "Electronic",
            Self::LateNight => "Late Night",
            Self::Custom => "Custom",
        }
    }

    pub fn bands_db(self) -> [f32; 10] {
        match self {
            Self::Flat => [0.0; 10],
            Self::BassBoost => [5.5, 4.5, 3.0, 1.0, 0.0, 0.0, 0.5, 1.0, 1.5, 1.5],
            Self::Vocal => [-1.5, -1.0, 0.0, 1.5, 3.0, 3.5, 2.5, 1.5, 0.5, 0.0],
            Self::Rock => [3.5, 2.5, 1.0, -1.0, -0.5, 1.0, 2.5, 3.5, 3.0, 2.0],
            Self::Electronic => [4.5, 3.5, 1.0, -1.5, -1.0, 1.0, 2.5, 3.0, 4.0, 3.5],
            Self::LateNight => [-2.5, -1.5, 0.5, 1.5, 2.0, 1.5, 0.5, -0.5, -1.5, -2.5],
            Self::Custom => [0.0; 10],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultEntry {
    pub track: Track,
    pub added_unix: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveryVault {
    #[serde(default)]
    pub liked: Vec<VaultEntry>,
    #[serde(default)]
    pub disliked: Vec<VaultEntry>,
    #[serde(default)]
    pub listened: Vec<VaultEntry>,
}

impl DiscoveryVault {
    pub fn contains_video_id(&self, video_id: &str) -> bool {
        self.liked.iter().any(|e| e.track.video_id == video_id)
            || self.disliked.iter().any(|e| e.track.video_id == video_id)
            || self.listened.iter().any(|e| e.track.video_id == video_id)
    }

    pub fn total_count(&self) -> usize {
        self.liked.len() + self.disliked.len() + self.listened.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchFilter {
    All,
    Songs,
    Videos,
    Albums,
    Playlists,
}

impl SearchFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Songs => "Songs",
            Self::Videos => "Videos",
            Self::Albums => "Albums",
            Self::Playlists => "Playlists",
        }
    }

    pub fn innertube_params(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Songs => Some("EgWKAQIIAWoMEAMQBBAJEAoQBRAV"),
            Self::Videos => Some("EgWKAQIQAWoMEAMQBBAJEAoQBRAV"),
            Self::Albums => Some("EgWKAQIYAWoMEAMQBBAJEAoQBRAV"),
            Self::Playlists => Some("EgeKAQQoAEABagwQAxAEEAkQChAFEBU="),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchResults {
    pub query: String,
    pub tracks: Vec<Track>,
    pub playlists: Vec<PlaylistSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Repeat: Off",
            Self::All => "Repeat: All",
            Self::One => "Repeat: One",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackStatus {
    Stopped,
    Loading,
    Playing,
    Paused,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
    pub time_secs: f64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LyricsData {
    pub synced: Vec<LyricLine>,
    pub plain: Option<String>,
    pub source: Option<String>,
}

impl LyricsData {
    pub fn is_empty(&self) -> bool {
        self.synced.is_empty()
            && self
                .plain
                .as_deref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true)
    }
}

#[derive(Debug, Clone)]
pub struct PlaybackSnapshot {
    pub status: PlaybackStatus,
    pub current_track: Option<Track>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub can_next: bool,
    pub can_prev: bool,
    pub is_cached_playback: bool,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Stopped,
            current_track: None,
            position_secs: 0.0,
            duration_secs: 0.0,
            volume: 0.8,
            muted: false,
            shuffle: false,
            repeat: RepeatMode::Off,
            can_next: false,
            can_prev: false,
            is_cached_playback: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PlaybackSessionState {
    #[serde(default)]
    pub queue: Vec<Track>,
    #[serde(default)]
    pub queue_index: Option<usize>,
    #[serde(default)]
    pub played_history: Vec<Track>,
    #[serde(default)]
    pub current_track: Option<Track>,
    #[serde(default)]
    pub position_secs: f64,
    #[serde(default)]
    pub duration_secs: f64,
}

fn default_true() -> bool {
    true
}

fn default_cache_max_mb() -> u64 {
    1024
}

fn default_eq_bands() -> [f32; 10] {
    [0.0; 10]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SinkPresetRule {
    pub sink_match: String,
    pub preset_name: String,
}

pub fn default_sink_preset_rules() -> Vec<SinkPresetRule> {
    vec![
        SinkPresetRule {
            sink_match: "cmf buds 2".into(),
            preset_name: "CMF-Buds-2-Clarity".into(),
        },
        SinkPresetRule {
            sink_match: "qcy".into(),
            preset_name: "QCY-H2-Pro-Balanced".into(),
        },
        SinkPresetRule {
            sink_match: "h2 pro".into(),
            preset_name: "QCY-H2-Pro-Balanced".into(),
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub volume: f32,
    pub muted: bool,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    pub close_to_tray: bool,
    pub autoplay_radio: bool,
    pub clean_home_shelves: bool,
    pub blocked_shelf_titles: Vec<String>,
    pub preferred_zen_profile: Option<String>,
    #[serde(default)]
    pub selected_page_id: Option<String>,
    pub manual_cookie_header: Option<String>,
    #[serde(default = "default_true")]
    pub audio_cache_enabled: bool,
    #[serde(default = "default_cache_max_mb")]
    pub audio_cache_max_mb: u64,
    pub language: String,
    pub country: String,
    pub liked_ids_cache: HashSet<String>,
    #[serde(default)]
    pub disliked_ids_cache: HashSet<String>,
    #[serde(default)]
    pub search_history: Vec<String>,
    #[serde(default = "default_true")]
    pub normalize_loudness: bool,
    #[serde(default = "default_true")]
    pub sponsorblock_enabled: bool,
    #[serde(default)]
    pub discovery_mode: bool,
    #[serde(default = "default_true")]
    pub vault_hide_listened_70: bool,
    #[serde(default)]
    pub eq_enabled: bool,
    #[serde(default)]
    pub eq_preset: EqPreset,
    #[serde(default = "default_eq_bands")]
    pub eq_bands_db: [f32; 10],
    #[serde(default)]
    pub download_format: DownloadFormat,
    #[serde(default)]
    pub selected_easyeffects_preset: Option<String>,
    #[serde(default = "default_true")]
    pub auto_pause_on_sink_change: bool,
    #[serde(default = "default_true")]
    pub auto_easyeffects_preset: bool,
    #[serde(default = "default_sink_preset_rules")]
    pub easyeffects_sink_rules: Vec<SinkPresetRule>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            volume: 0.80,
            muted: false,
            repeat: RepeatMode::Off,
            shuffle: false,
            close_to_tray: true,
            autoplay_radio: true,
            clean_home_shelves: true,
            // Pre-seeded from ytmusic-cleaner (matches both English & Turkish YouTube Music shelves)
            blocked_shelf_titles: vec![
                "long listens".into(),
                "trending songs for you".into(),
                "new releases".into(),
                "from the community".into(),
                "featured playlists for you".into(),
                "song mixes".into(),
                "forgotten favorites".into(),
                "uzun parçalar".into(),
                "sizin için seçilen trend şarkılar".into(),
                "yeni çıkanlar".into(),
                "topluluktan".into(),
                "sizin için öne çıkan oynatma listeleri".into(),
                "şarkı mix'leri".into(),
                "unutulan favoriler".into(),
                "202".into(),
            ],
            preferred_zen_profile: None,
            selected_page_id: None,
            manual_cookie_header: None,
            audio_cache_enabled: true,
            audio_cache_max_mb: 1024,
            language: "en".into(),
            country: "TR".into(),
            liked_ids_cache: HashSet::new(),
            disliked_ids_cache: HashSet::new(),
            search_history: Vec::new(),
            normalize_loudness: true,
            sponsorblock_enabled: true,
            discovery_mode: false,
            vault_hide_listened_70: true,
            eq_enabled: false,
            eq_preset: EqPreset::Flat,
            eq_bands_db: [0.0; 10],
            download_format: DownloadFormat::Opus,
            selected_easyeffects_preset: None,
            auto_pause_on_sink_change: true,
            auto_easyeffects_preset: true,
            easyeffects_sink_rules: default_sink_preset_rules(),
        }
    }
}

pub const MAX_SEARCH_HISTORY: usize = 15;

pub fn record_search_query(history: &mut Vec<String>, raw_query: &str) {
    let q = raw_query.trim();
    if q.is_empty() {
        return;
    }
    let lower = q.to_lowercase();
    history.retain(|existing| existing.to_lowercase() != lower);
    history.insert(0, q.to_string());
    history.truncate(MAX_SEARCH_HISTORY);
}

pub fn format_duration(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn parse_duration_text(text: &str) -> Option<u64> {
    let parts: Vec<u64> = text
        .trim()
        .split(':')
        .map(|p| p.trim().parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    match parts.as_slice() {
        [m, s] => Some(m * 60 + s),
        [h, m, s] => Some(h * 3600 + m * 60 + s),
        _ => None,
    }
}

pub fn is_shelf_blocked(title: &str, blocked_patterns: &[String]) -> bool {
    let lower = title.trim().to_lowercase();
    if lower.is_empty() {
        return false;
    }
    for pat in blocked_patterns {
        let p = pat.trim().to_lowercase();
        if p.is_empty() {
            continue;
        }
        if p == "202" {
            // Mirror ytmusic-cleaner in both English ("music in 2026") and Turkish ("2026'da müzik")
            if (lower.starts_with("202") && lower.contains("müzik"))
                || (lower.contains("202") && lower.contains("music"))
            {
                return true;
            }
        } else if lower == p || lower.contains(&p) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_and_parse_duration() {
        assert_eq!(format_duration(0.0), "0:00");
        assert_eq!(format_duration(185.7), "3:05");
        assert_eq!(format_duration(3661.0), "1:01:01");
        assert_eq!(parse_duration_text("3:45"), Some(225));
        assert_eq!(parse_duration_text("1:02:03"), Some(3723));
        assert_eq!(parse_duration_text("invalid"), None);
    }

    #[test]
    fn test_shelf_blocker_matches_ytmusic_cleaner() {
        let cfg = AppConfig::default();
        assert!(is_shelf_blocked("Uzun parçalar", &cfg.blocked_shelf_titles));
        assert!(is_shelf_blocked("Yeni çıkanlar", &cfg.blocked_shelf_titles));
        assert!(is_shelf_blocked("2026'da müzik", &cfg.blocked_shelf_titles));
        assert!(!is_shelf_blocked("Hızlı seçimler", &cfg.blocked_shelf_titles));
        assert!(!is_shelf_blocked("Tekrar dinle", &cfg.blocked_shelf_titles));
    }

    #[test]
    fn test_record_search_query_dedups_and_caps() {
        let mut h = Vec::new();
        record_search_query(&mut h, "  ");
        assert!(h.is_empty());

        record_search_query(&mut h, "Akira Yamaoka");
        record_search_query(&mut h, "Daft Punk");
        record_search_query(&mut h, "akira yamaoka");
        assert_eq!(h, vec!["akira yamaoka", "Daft Punk"]);

        for i in 0..20 {
            record_search_query(&mut h, &format!("query {i}"));
        }
        assert_eq!(h.len(), MAX_SEARCH_HISTORY);
        assert_eq!(h[0], "query 19");
    }
}
