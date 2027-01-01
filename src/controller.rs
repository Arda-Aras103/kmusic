use crate::audio::{AudioEngine, AudioEvent, StreamCacheTarget};
use crate::audio_cache::{AudioCache, CachedTrackEntry};
use crate::config::{
    apply_easyeffects_preset, clear_home_cache, list_easyeffects_presets, load_config,
    load_home_cache, load_session_state, load_vault, save_config, save_home_cache,
    save_session_state, save_vault,
};
use crate::cookies::{discover_browser_profiles, load_best_cookies, BrowserProfile};
use crate::downloads::{
    delete_downloaded_file, download_track_to_disk, expected_download_path, list_downloaded_files,
    DownloadedItem,
};
use crate::innertube::InnerTubeClient;
use crate::lyrics::fetch_lyrics_with_fallback;
use crate::models::{
    record_search_query, AppConfig, ArtistDetail, DiscoveryVault, DownloadFormat, EqPreset,
    HomeShelf, LyricsData, PlaybackSessionState, PlaybackSnapshot, PlaybackStatus, PlaylistDetail,
    PlaylistSummary, RepeatMode, SearchFilter, SearchResults, Track, VaultEntry, YouTubeAccount,
};
use crate::mpris::{spawn_mpris_server, ExternalControl, MprisEvent};
use crate::resolver::{compute_loudness_gain, ResolvedStream, StreamResolver};
use crate::track_id::{is_songrec_available, recognize_system_audio, TrackIdMatch};
use crate::sponsorblock::{SkipSegment, SponsorBlockClient};
use crossbeam_channel::{select, tick, unbounded, Receiver, Sender};
use eframe::egui;
use rand::seq::SliceRandom;
use std::collections::HashSet;
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LockResult, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultBucket {
    Liked,
    Disliked,
    Listened,
}

#[derive(Debug, Clone)]
pub enum AppCommand {
    LoadHome,
    LoadLibrary,
    LoadLiked,
    LoadHistory,
    LoadPlaylist(String),
    LoadArtist(String),
    LoadMorePlaylist {
        browse_id: String,
        continuation: String,
    },
    Search {
        query: String,
        filter: SearchFilter,
    },
    PlayTrack {
        track: Track,
        replace_queue: Option<Vec<Track>>,
        start_index: Option<usize>,
    },
    PlayNext(Track),
    PlayQueueIndex(usize),
    PlayFromHistory(usize),
    ClearPlayedHistory,
    PrefetchTrack(String),
    AddToQueue(Track),
    RemoveFromQueue(usize),
    MoveQueueItem {
        from: usize,
        to: usize,
    },
    DeduplicateQueue,
    ClearQueue,
    RemoveSearchHistory(String),
    ClearSearchHistory,
    StartRadio(Track),
    TogglePlayPause,
    Next,
    Previous,
    Seek(f64),
    SetVolume(f32),
    ToggleMute,
    ToggleShuffle,
    CycleRepeat,
    ToggleAutoplay,
    ToggleDiscoveryMode,
    ToggleLike(Track),
    ToggleDislike(Track),
    VaultRemove(String),
    VaultClearBucket(VaultBucket),
    SyncVaultFromAccount,
    CreatePlaylist {
        title: String,
        description: String,
        privacy: String,
    },
    AddTrackToPlaylist {
        playlist_id: String,
        playlist_title: String,
        track: Track,
    },
    RemoveTrackFromPlaylist {
        playlist_id: String,
        video_id: String,
        set_video_id: String,
        track_title: String,
    },
    SaveQueueAsPlaylist {
        title: String,
        privacy: String,
    },
    DownloadTrack {
        track: Track,
        format: DownloadFormat,
    },
    DownloadPlaylist {
        title: String,
        tracks: Vec<Track>,
        format: DownloadFormat,
    },
    RefreshOfflineLibrary,
    PlayLocalFile(DownloadedItem),
    DeleteDownloadedFile(PathBuf),
    RemoveCachedTrack(String),
    SetEq {
        enabled: bool,
        preset: EqPreset,
        bands_db: [f32; 10],
    },
    ApplyEasyEffectsPreset(String),
    StartTrackId,
    ClearTrackId,
    LoadLyrics(String),
    RefreshLyrics(String),
    ReloadAuth {
        preferred_profile: Option<String>,
        manual_cookie: Option<String>,
    },
    SelectAccount(Option<String>),
    ClearAudioCache,
    UpdateConfig(AppConfig),
    HideWindow,
    ShowToast(String),
    Quit,
}

#[derive(Debug, Clone)]
pub struct SharedAppState {
    pub config: AppConfig,
    pub auth_label: String,
    pub is_authenticated: bool,
    pub browser_profiles: Vec<BrowserProfile>,
    pub accounts: Vec<YouTubeAccount>,
    pub active_page_id: Option<String>,

    pub audio_cache_count: usize,
    pub audio_cache_bytes: u64,
    pub cached_tracks: Arc<Vec<CachedTrackEntry>>,
    pub downloaded_files: Arc<Vec<DownloadedItem>>,
    pub downloading_ids: HashSet<String>,
    pub bulk_download_progress: Option<(usize, usize, String)>,

    pub home_shelves: Arc<Vec<HomeShelf>>,
    pub home_loading: bool,

    pub library_playlists: Arc<Vec<PlaylistSummary>>,
    pub library_loading: bool,

    pub active_playlist: Option<Arc<PlaylistDetail>>,
    pub playlist_loading: bool,

    pub active_artist: Option<Arc<ArtistDetail>>,
    pub artist_loading: bool,

    pub search_results: Option<Arc<SearchResults>>,
    pub search_loading: bool,

    pub queue: Vec<Track>,
    pub queue_index: Option<usize>,
    pub played_history: Vec<Track>,
    pub forward_history: Vec<Track>,
    unshuffled_queue: Option<Vec<Track>>,
    pub playback: PlaybackSnapshot,

    pub lyrics_video_id: Option<String>,
    pub lyrics: LyricsData,
    pub lyrics_loading: bool,

    pub liked_ids: HashSet<String>,
    pub disliked_ids: HashSet<String>,
    pub vault: Arc<DiscoveryVault>,
    pub vault_syncing: bool,

    pub easyeffects_presets: Vec<String>,
    pub track_id_available: bool,
    pub track_id_listening: bool,
    pub track_id_result: Option<TrackIdMatch>,

    pub status_toast: Option<String>,
    pub error_toast: Option<String>,
    pub window_visible: bool,
    pub should_quit: bool,
}

impl SharedAppState {
    fn new(config: AppConfig, auth_label: String, is_authenticated: bool) -> Self {
        let liked_ids = config.liked_ids_cache.clone();
        let disliked_ids = config.disliked_ids_cache.clone();
        let vol = config.volume;
        let muted = config.muted;
        let shuffle = config.shuffle;
        let repeat = config.repeat;
        let active_page_id = config.selected_page_id.clone();
        Self {
            config,
            auth_label,
            is_authenticated,
            browser_profiles: discover_browser_profiles(),
            accounts: Vec::new(),
            active_page_id,
            audio_cache_count: 0,
            audio_cache_bytes: 0,
            cached_tracks: Arc::new(Vec::new()),
            downloaded_files: Arc::new(Vec::new()),
            downloading_ids: HashSet::new(),
            bulk_download_progress: None,
            home_shelves: Arc::new(Vec::new()),
            home_loading: false,
            library_playlists: Arc::new(Vec::new()),
            library_loading: false,
            active_playlist: None,
            playlist_loading: false,
            active_artist: None,
            artist_loading: false,
            search_results: None,
            search_loading: false,
            queue: Vec::new(),
            queue_index: None,
            played_history: Vec::new(),
            forward_history: Vec::new(),
            unshuffled_queue: None,
            playback: PlaybackSnapshot {
                volume: vol,
                muted,
                shuffle,
                repeat,
                ..Default::default()
            },
            lyrics_video_id: None,
            lyrics: LyricsData::default(),
            lyrics_loading: false,
            liked_ids,
            disliked_ids,
            vault: Arc::new(DiscoveryVault::default()),
            vault_syncing: false,
            easyeffects_presets: list_easyeffects_presets(),
            track_id_available: is_songrec_available(),
            track_id_listening: false,
            track_id_result: None,
            status_toast: None,
            error_toast: None,
            window_visible: true,
            should_quit: false,
        }
    }

    pub fn is_hidden_by_discovery(&self, video_id: &str) -> bool {
        if !self.config.discovery_mode {
            return false;
        }
        self.vault.contains_video_id(video_id)
            || self.liked_ids.contains(video_id)
            || self.disliked_ids.contains(video_id)
    }

    pub fn to_session_state(&self) -> PlaybackSessionState {
        const PERSIST_HISTORY_MAX: usize = 30;
        let hist_start = self
            .played_history
            .len()
            .saturating_sub(PERSIST_HISTORY_MAX);
        PlaybackSessionState {
            queue: self.queue.clone(),
            queue_index: self.queue_index,
            played_history: self.played_history[hist_start..].to_vec(),
            current_track: self.playback.current_track.clone(),
            position_secs: self.playback.position_secs.max(0.0),
            duration_secs: self.playback.duration_secs.max(0.0),
        }
    }

    fn sync_track_rating(&self, track: &mut Track) {
        track.is_liked = self.liked_ids.contains(&track.video_id);
        track.is_disliked = self.disliked_ids.contains(&track.video_id);
    }

    fn apply_restored_session(&mut self, session: PlaybackSessionState, audio_cache: &AudioCache) {
        self.played_history = session.played_history;
        let mut queue = session.queue;
        let mut queue_index = session.queue_index.filter(|&i| i < queue.len());
        let restored_track = queue_index
            .and_then(|i| queue.get(i).cloned())
            .or(session.current_track);

        if let Some(mut track) = restored_track {
            self.sync_track_rating(&mut track);
            if queue.is_empty() {
                queue.push(track.clone());
                queue_index = Some(0);
            } else if queue_index.is_none() {
                queue_index = Some(0);
            }
            let dur = if session.duration_secs > 0.0 {
                session.duration_secs
            } else {
                track.duration_secs.unwrap_or(0) as f64
            };
            let pos = if dur > 0.0 {
                session.position_secs.clamp(0.0, dur)
            } else {
                session.position_secs.max(0.0)
            };
            let is_cached = track.video_id.starts_with("local:")
                || (self.config.audio_cache_enabled
                    && audio_cache.get_cached_path(&track.video_id).is_some());

            self.queue = queue;
            self.queue_index = queue_index;
            self.playback.status = PlaybackStatus::Paused;
            self.playback.current_track = Some(track);
            self.playback.position_secs = pos;
            self.playback.duration_secs = dur;
            self.playback.is_cached_playback = is_cached;
        } else {
            self.queue = queue;
            self.queue_index = queue_index;
        }

        let len = self.queue.len();
        let idx = self.queue_index.unwrap_or(0);
        self.playback.can_next = !self.forward_history.is_empty()
            || (len > 1 && (idx + 1 < len || self.config.repeat == RepeatMode::All));
        self.playback.can_prev = !self.played_history.is_empty() || len > 0;
    }

    pub fn move_queue_item(&mut self, from: usize, to: usize) -> bool {
        if from >= self.queue.len() || to >= self.queue.len() || from == to {
            return false;
        }
        let item = self.queue.remove(from);
        self.queue.insert(to, item);
        if let Some(cur) = self.queue_index {
            self.queue_index = Some(if cur == from {
                to
            } else if from < cur && cur <= to {
                cur - 1
            } else if to <= cur && cur < from {
                cur + 1
            } else {
                cur
            });
        }
        self.refresh_can_nav();
        true
    }

    /// Removes duplicate `video_id` entries from `queue` (and `unshuffled_queue` if active)
    /// while always preserving the currently playing track and updating `queue_index`.
    pub fn deduplicate_queue(&mut self) -> usize {
        if self.queue.len() <= 1 {
            return 0;
        }
        let orig_len = self.queue.len();
        let cur_idx = self.queue_index.filter(|&i| i < orig_len);
        let cur_vid = cur_idx.map(|i| self.queue[i].video_id.clone());

        let mut seen: HashSet<String> = HashSet::with_capacity(orig_len);
        if let Some(ref vid) = cur_vid {
            seen.insert(vid.clone());
        }

        let mut deduped: Vec<Track> = Vec::with_capacity(orig_len);
        let mut new_cur_idx: Option<usize> = None;
        for (idx, track) in self.queue.drain(..).enumerate() {
            if cur_idx == Some(idx) {
                new_cur_idx = Some(deduped.len());
                deduped.push(track);
            } else if seen.insert(track.video_id.clone()) {
                deduped.push(track);
            }
        }
        let removed = orig_len.saturating_sub(deduped.len());
        self.queue = deduped;
        self.queue_index = new_cur_idx;

        if let Some(ref mut unshuf) = self.unshuffled_queue {
            let mut seen_u = HashSet::with_capacity(unshuf.len());
            unshuf.retain(|t| seen_u.insert(t.video_id.clone()));
        }
        self.refresh_can_nav();
        removed
    }

    pub fn refresh_can_nav(&mut self) {
        let len = self.queue.len();
        let idx = self.queue_index.unwrap_or(0);
        self.playback.can_next = !self.forward_history.is_empty()
            || (len > 1 && (idx + 1 < len || self.config.repeat == RepeatMode::All));
        self.playback.can_prev = !self.played_history.is_empty() || len > 0;
    }

    /// Push the currently playing track onto `played_history` unless it matches `incoming_vid`
    /// or is already the latest entry on the stack.
    pub fn record_current_to_history(&mut self, incoming_vid: Option<&str>) {
        const MAX_PLAYED_HISTORY: usize = 100;
        let Some(cur) = self.playback.current_track.clone() else {
            return;
        };
        if incoming_vid == Some(cur.video_id.as_str()) {
            return;
        }
        if self
            .played_history
            .last()
            .map(|t| t.video_id == cur.video_id)
            .unwrap_or(false)
        {
            return;
        }
        self.played_history.push(cur);
        if self.played_history.len() > MAX_PLAYED_HISTORY {
            let excess = self.played_history.len() - MAX_PLAYED_HISTORY;
            self.played_history.drain(0..excess);
        }
    }

    /// Apply real Fisher-Yates shuffle (keeping the currently playing track at index 0 and
    /// saving the original order) or restore the original order when disabling shuffle.
    pub fn apply_shuffle_state(&mut self, enable: bool) {
        if enable {
            if self.queue.len() > 1 {
                if self.unshuffled_queue.is_none() {
                    self.unshuffled_queue = Some(self.queue.clone());
                }
                let cur = self
                    .queue_index
                    .unwrap_or(0)
                    .min(self.queue.len().saturating_sub(1));
                let cur_track = self.queue.remove(cur);
                let mut rng = rand::thread_rng();
                self.queue.shuffle(&mut rng);
                self.queue.insert(0, cur_track);
                self.queue_index = Some(0);
            }
        } else if let Some(orig) = self.unshuffled_queue.take() {
            let cur_vid = self
                .playback
                .current_track
                .as_ref()
                .map(|t| t.video_id.clone())
                .or_else(|| {
                    self.queue_index
                        .and_then(|i| self.queue.get(i))
                        .map(|t| t.video_id.clone())
                });
            self.queue = orig;
            self.queue_index = cur_vid
                .as_deref()
                .and_then(|vid| self.queue.iter().position(|t| t.video_id == vid))
                .or_else(|| (!self.queue.is_empty()).then_some(0));
        }
        self.refresh_can_nav();
    }

    /// Replace queue for a new `PlayTrack` selection, respecting `config.shuffle` with true
    /// Fisher-Yates shuffling while keeping the chosen track at index 0.
    pub fn set_queue_for_play(
        &mut self,
        track: Track,
        replace_queue: Option<Vec<Track>>,
        start_index: Option<usize>,
    ) -> usize {
        self.record_current_to_history(Some(&track.video_id));
        self.forward_history.clear();

        if let Some(mut list) = replace_queue {
            if list.is_empty() {
                list.push(track);
            }
            let raw_idx = start_index.unwrap_or(0).min(list.len().saturating_sub(1));
            if self.config.shuffle && list.len() > 1 {
                self.unshuffled_queue = Some(list.clone());
                let first = list.remove(raw_idx);
                let mut rng = rand::thread_rng();
                list.shuffle(&mut rng);
                list.insert(0, first);
                self.queue = list;
                self.queue_index = Some(0);
                self.refresh_can_nav();
                0
            } else {
                self.unshuffled_queue = None;
                self.queue = list;
                self.queue_index = Some(raw_idx);
                self.refresh_can_nav();
                raw_idx
            }
        } else {
            self.unshuffled_queue = None;
            self.queue = vec![track];
            self.queue_index = Some(0);
            self.refresh_can_nav();
            0
        }
    }

    /// Step backward using real `played_history` (saving current track to `forward_history`),
    /// falling back to `queue_index - 1` only when session history is empty.
    pub fn step_previous(&mut self) -> Option<usize> {
        if let Some(prev_track) = self.played_history.pop() {
            if let Some(cur_track) = self.playback.current_track.clone() {
                if cur_track.video_id != prev_track.video_id
                    && self
                        .forward_history
                        .last()
                        .map(|t| t.video_id != cur_track.video_id)
                        .unwrap_or(true)
                {
                    self.forward_history.push(cur_track);
                }
            }
            let target_idx = if let Some(found) = self
                .queue
                .iter()
                .position(|t| t.video_id == prev_track.video_id)
            {
                found
            } else {
                let insert_at = self.queue_index.unwrap_or(0).min(self.queue.len());
                self.queue.insert(insert_at, prev_track);
                insert_at
            };
            self.queue_index = Some(target_idx);
            self.refresh_can_nav();
            return Some(target_idx);
        }

        let cur = self.queue_index?;
        let fallback = if cur > 0 {
            Some(cur - 1)
        } else if self.config.repeat == RepeatMode::All && !self.queue.is_empty() {
            Some(self.queue.len() - 1)
        } else if !self.queue.is_empty() {
            Some(0)
        } else {
            None
        };
        if let Some(i) = fallback {
            self.queue_index = Some(i);
            self.refresh_can_nav();
        }
        fallback
    }

    /// Step forward: consumes `forward_history` first (when returning from `Previous`),
    /// otherwise advances linearly through the (already-shuffled if enabled) queue.
    pub fn step_next(&mut self, from_eof: bool) -> NextStep {
        if let Some(fwd_track) = self.forward_history.pop() {
            self.record_current_to_history(Some(&fwd_track.video_id));
            let target_idx = if let Some(found) = self
                .queue
                .iter()
                .position(|t| t.video_id == fwd_track.video_id)
            {
                found
            } else {
                let insert_at = self
                    .queue_index
                    .map(|c| (c + 1).min(self.queue.len()))
                    .unwrap_or(self.queue.len());
                self.queue.insert(insert_at, fwd_track);
                insert_at
            };
            self.queue_index = Some(target_idx);
            self.refresh_can_nav();
            return NextStep::PlayIndex(target_idx);
        }

        if self.queue.is_empty() {
            return NextStep::Stop;
        }
        let cur = self.queue_index.unwrap_or(0);
        if cur + 1 < self.queue.len() {
            let next_vid = self.queue[cur + 1].video_id.clone();
            self.record_current_to_history(Some(&next_vid));
            self.queue_index = Some(cur + 1);
            self.refresh_can_nav();
            NextStep::PlayIndex(cur + 1)
        } else if self.config.repeat == RepeatMode::All {
            let last_vid = self.queue.get(cur).map(|t| t.video_id.clone());
            self.record_current_to_history(None);
            if self.config.shuffle && self.queue.len() > 1 {
                let mut rng = rand::thread_rng();
                self.queue.shuffle(&mut rng);
                if last_vid.as_deref() == self.queue.first().map(|t| t.video_id.as_str()) {
                    self.queue.swap(0, 1);
                }
            }
            self.queue_index = Some(0);
            self.refresh_can_nav();
            NextStep::PlayIndex(0)
        } else if from_eof && self.config.autoplay_radio {
            if let Some(seed) = self.queue.get(cur).map(|t| t.video_id.clone()) {
                NextStep::FetchRadio(seed)
            } else {
                NextStep::Stop
            }
        } else {
            NextStep::Stop
        }
    }

    /// Play a track from `played_history` (by index) without wiping the current `Up Next` queue.
    pub fn play_from_history(&mut self, hist_idx: usize) -> Option<usize> {
        let track = self.played_history.get(hist_idx)?.clone();
        self.record_current_to_history(Some(&track.video_id));
        self.forward_history.clear();
        let target_idx = if let Some(found) = self
            .queue
            .iter()
            .position(|t| t.video_id == track.video_id)
        {
            found
        } else {
            let insert_at = self
                .queue_index
                .map(|c| (c + 1).min(self.queue.len()))
                .unwrap_or(0);
            self.queue.insert(insert_at, track.clone());
            if let Some(ref mut orig) = self.unshuffled_queue {
                orig.push(track);
            }
            insert_at
        };
        self.queue_index = Some(target_idx);
        self.refresh_can_nav();
        Some(target_idx)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NextStep {
    PlayIndex(usize),
    FetchRadio(String),
    Stop,
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn vault_upsert(bucket: &mut Vec<VaultEntry>, track: &Track) {
    bucket.retain(|e| e.track.video_id != track.video_id);
    bucket.insert(
        0,
        VaultEntry {
            track: track.clone(),
            added_unix: now_unix(),
        },
    );
}

/// Merges remotely fetched liked & disliked tracks into the local Discovery Vault and ID sets.
/// Preserves existing local entries at the top and appends unseen account tracks in order.
/// Returns `(added_liked, added_disliked)`.
pub fn merge_synced_vault(
    vault: &mut DiscoveryVault,
    liked_ids: &mut HashSet<String>,
    disliked_ids: &mut HashSet<String>,
    remote_liked: Vec<Track>,
    remote_disliked: Vec<Track>,
) -> (usize, usize) {
    let ts = now_unix();
    let mut existing_liked: HashSet<String> =
        vault.liked.iter().map(|e| e.track.video_id.clone()).collect();
    let mut added_liked = 0usize;

    for mut t in remote_liked {
        if t.video_id.is_empty() || t.video_id.starts_with("local:") {
            continue;
        }
        t.is_liked = true;
        t.is_disliked = false;
        liked_ids.insert(t.video_id.clone());
        disliked_ids.remove(&t.video_id);
        vault.disliked.retain(|e| e.track.video_id != t.video_id);
        vault.listened.retain(|e| e.track.video_id != t.video_id);
        if existing_liked.insert(t.video_id.clone()) {
            vault.liked.push(VaultEntry {
                track: t,
                added_unix: ts,
            });
            added_liked += 1;
        }
    }

    let mut existing_disliked: HashSet<String> = vault
        .disliked
        .iter()
        .map(|e| e.track.video_id.clone())
        .collect();
    let mut added_disliked = 0usize;

    for mut t in remote_disliked {
        if t.video_id.is_empty()
            || t.video_id.starts_with("local:")
            || liked_ids.contains(&t.video_id)
        {
            continue;
        }
        t.is_liked = false;
        t.is_disliked = true;
        disliked_ids.insert(t.video_id.clone());
        vault.listened.retain(|e| e.track.video_id != t.video_id);
        if existing_disliked.insert(t.video_id.clone()) {
            vault.disliked.push(VaultEntry {
                track: t,
                added_unix: ts,
            });
            added_disliked += 1;
        }
    }

    (added_liked, added_disliked)
}

enum WorkerResult {
    AccountsDetected {
        accounts: Vec<YouTubeAccount>,
        selected_page_id: Option<String>,
    },
    AudioCached {
        video_id: String,
        count: usize,
        bytes: u64,
        cached_tracks: Vec<CachedTrackEntry>,
    },
    Home(Result<Vec<HomeShelf>, String>),
    Library(Result<Vec<PlaylistSummary>, String>),
    Playlist(Result<PlaylistDetail, String>),
    Artist(Result<ArtistDetail, String>),
    PlaylistMore {
        browse_id: String,
        res: Result<(Vec<Track>, Option<String>), String>,
    },
    Search(Result<SearchResults, String>),
    StreamResolved {
        req_id: u64,
        track: Track,
        start_secs: f64,
        res: Result<ResolvedStream, String>,
    },
    SponsorSegments {
        video_id: String,
        segments: Vec<SkipSegment>,
    },
    RadioAppended(Result<Vec<Track>, String>),
    Lyrics {
        video_id: String,
        res: Result<LyricsData, String>,
    },
    LikeResult {
        video_id: String,
        liked: bool,
        res: Result<(), String>,
    },
    DislikeResult {
        video_id: String,
        disliked: bool,
        res: Result<(), String>,
    },
    PlaylistCreated {
        title: String,
        res: Result<String, String>,
    },
    AddedToPlaylist {
        playlist_title: String,
        track_title: String,
        res: Result<(), String>,
    },
    RemovedFromPlaylist {
        playlist_id: String,
        video_id: String,
        set_video_id: String,
        track_title: String,
        res: Result<(), String>,
    },
    QueueSavedAsPlaylist {
        title: String,
        count: usize,
        res: Result<String, String>,
    },
    TrackDownloaded {
        video_id: String,
        res: Result<DownloadedItem, String>,
    },
    BulkDownloadProgress {
        done: usize,
        total: usize,
        skipped: usize,
        failed: usize,
        label: String,
        finished: bool,
    },
    TrackIdFinished(Result<TrackIdMatch, String>),
    VaultSynced(Result<(Vec<Track>, Vec<Track>), String>),
}

/// Thread-safe state store that caches an immutable `Arc<SharedAppState>` snapshot
/// so UI frames reuse the existing `Arc` in O(1) with zero heap cloning when nothing changed.
pub struct StateStore {
    inner: RwLock<SharedAppState>,
    cached: RwLock<Arc<SharedAppState>>,
    dirty: AtomicBool,
}

pub struct StateWriteGuard<'a> {
    dirty: &'a AtomicBool,
    guard: RwLockWriteGuard<'a, SharedAppState>,
}

impl Deref for StateWriteGuard<'_> {
    type Target = SharedAppState;
    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl DerefMut for StateWriteGuard<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard
    }
}

impl Drop for StateWriteGuard<'_> {
    fn drop(&mut self) {
        // `Drop::drop` executes while `self.guard` (exclusive write lock) is still held.
        self.dirty.store(true, Ordering::Release);
    }
}

impl StateStore {
    pub fn new(initial: SharedAppState) -> Self {
        let snap = Arc::new(initial.clone());
        Self {
            inner: RwLock::new(initial),
            cached: RwLock::new(snap),
            dirty: AtomicBool::new(false),
        }
    }

    pub fn read(&self) -> LockResult<RwLockReadGuard<'_, SharedAppState>> {
        self.inner.read()
    }

    pub fn write(&self) -> Result<StateWriteGuard<'_>, ()> {
        self.inner
            .write()
            .map(|guard| StateWriteGuard {
                dirty: &self.dirty,
                guard,
            })
            .map_err(|_| ())
    }

    pub fn snapshot(&self) -> Arc<SharedAppState> {
        if !self.dirty.load(Ordering::Acquire) {
            if let Ok(cached) = self.cached.read() {
                return Arc::clone(&*cached);
            }
        }
        if let Ok(guard) = self.inner.read() {
            self.dirty.store(false, Ordering::Release);
            let fresh = Arc::new(guard.clone());
            if let Ok(mut cached) = self.cached.write() {
                *cached = Arc::clone(&fresh);
            }
            return fresh;
        }
        self.cached
            .read()
            .map(|c| Arc::clone(&*c))
            .unwrap_or_else(|e| Arc::clone(&*e.into_inner()))
    }
}

pub struct AppControllerHandle {
    pub cmd_tx: Sender<AppCommand>,
    pub state: Arc<StateStore>,
}

pub fn start_controller(
    egui_ctx: egui::Context,
    initial_uri: Option<String>,
) -> AppControllerHandle {
    let config = load_config();
    let auth = load_best_cookies(
        config.preferred_zen_profile.as_deref(),
        config.manual_cookie_header.as_deref(),
    );
    let auth_label = auth.source_label.clone();
    let is_auth = auth.is_authenticated();

    let audio_cache = AudioCache::new();
    let (init_cache_cnt, init_cache_bytes) = audio_cache.stats();
    let saved_session = load_session_state();
    let saved_vault = load_vault();
    let cached_home = load_home_cache();

    let mut initial_state = SharedAppState::new(config.clone(), auth_label, is_auth);
    initial_state.audio_cache_count = init_cache_cnt;
    initial_state.audio_cache_bytes = init_cache_bytes;
    initial_state.cached_tracks = Arc::new(audio_cache.list_cached_tracks());
    initial_state.downloaded_files = Arc::new(list_downloaded_files());
    initial_state.vault = Arc::new(saved_vault);
    initial_state.home_shelves = Arc::new(cached_home);
    initial_state.apply_restored_session(saved_session, &audio_cache);

    let initial_playback = initial_state.playback.clone();
    let state = Arc::new(StateStore::new(initial_state));
    let mpris_snap = Arc::new(RwLock::new(initial_playback));

    let (cmd_tx, cmd_rx) = unbounded::<AppCommand>();
    let (ext_tx, ext_rx) = unbounded::<ExternalControl>();
    let (audio_tx, audio_rx) = unbounded::<AudioEvent>();
    let (worker_tx, worker_rx) = unbounded::<WorkerResult>();

    let innertube = InnerTubeClient::new(
        auth,
        config.selected_page_id.clone(),
        config.language.clone(),
        config.country.clone(),
    );
    let resolver = StreamResolver::new();
    resolver.prewarm_async();
    let sponsorblock = SponsorBlockClient::new();
    let audio = AudioEngine::new(
        config.volume,
        config.muted,
        config.eq_enabled,
        config.eq_bands_db,
        audio_tx,
    );
    let mpris_tx = spawn_mpris_server(Arc::clone(&mpris_snap), ext_tx.clone());
    crate::system_audio::spawn_sink_watcher(ext_tx);

    let state_bg = Arc::clone(&state);
    let cmd_tx_init = cmd_tx.clone();

    thread::Builder::new()
        .name("vesper-controller".into())
        .spawn(move || {
            let mut ctrl = Controller {
                state: state_bg,
                mpris_snap,
                mpris_tx,
                innertube,
                resolver,
                sponsorblock,
                audio,
                audio_cache,
                worker_tx,
                egui_ctx,
                play_req_seq: 0,
                active_stream: None,
                active_audio_gen: 0,
                has_active_audio: false,
                last_state_save: Instant::now(),
                active_skip_video_id: None,
                active_skip_segments: Vec::new(),
                skipped_segment_indices: HashSet::new(),
                listened_logged_vid: None,
                retry_state: None,
                track_id_notify_desktop: false,
                was_playing_last_sync: false,
            };

            ctrl.sync_playback_outputs(None);
            if ctrl.innertube.is_authenticated() {
                ctrl.spawn_account_detect();
            } else {
                ctrl.handle_command(AppCommand::LoadHome);
            }
            if let Some(uri) = initial_uri {
                ctrl.handle_external(ExternalControl::OpenUri(uri));
            }

            ctrl.run_loop(cmd_rx, ext_rx, audio_rx, worker_rx);
        })
        .expect("failed to spawn controller thread");

    AppControllerHandle {
        cmd_tx: cmd_tx_init,
        state,
    }
}

struct ActiveStreamMeta {
    video_id: String,
    url: String,
    user_agent: Option<String>,
    loudness_db: Option<f32>,
}

struct Controller {
    state: Arc<StateStore>,
    mpris_snap: Arc<RwLock<PlaybackSnapshot>>,
    mpris_tx: tokio::sync::mpsc::UnboundedSender<MprisEvent>,
    innertube: InnerTubeClient,
    resolver: StreamResolver,
    sponsorblock: SponsorBlockClient,
    audio: AudioEngine,
    audio_cache: AudioCache,
    worker_tx: Sender<WorkerResult>,
    egui_ctx: egui::Context,
    play_req_seq: u64,
    active_stream: Option<ActiveStreamMeta>,
    active_audio_gen: u64,
    has_active_audio: bool,
    last_state_save: Instant,
    active_skip_video_id: Option<String>,
    active_skip_segments: Vec<SkipSegment>,
    skipped_segment_indices: HashSet<usize>,
    listened_logged_vid: Option<String>,
    /// Tracks automatic 2-stage stream error recovery: `(video_id, stage)`
    /// stage 1 = rotated verified VISIONOS visitorData, stage 2 = yt-dlp fallback.
    retry_state: Option<(String, u8)>,
    /// Whether the active Track ID recognition was triggered externally (shortcut/CLI).
    track_id_notify_desktop: bool,
    /// Tracks playback transitions so auto-EasyEffects preset sync runs on play start without spamming.
    was_playing_last_sync: bool,
}

impl Controller {
    fn run_loop(
        &mut self,
        cmd_rx: Receiver<AppCommand>,
        ext_rx: Receiver<ExternalControl>,
        audio_rx: Receiver<AudioEvent>,
        worker_rx: Receiver<WorkerResult>,
    ) {
        let ticker = tick(Duration::from_millis(200));

        loop {
            select! {
                recv(cmd_rx) -> msg => {
                    match msg {
                        Ok(cmd) => {
                            if matches!(cmd, AppCommand::Quit) {
                                self.shutdown();
                                break;
                            }
                            self.handle_command(cmd);
                        }
                        Err(_) => break,
                    }
                }
                recv(ext_rx) -> msg => {
                    if let Ok(ev) = msg {
                        if matches!(ev, ExternalControl::Quit) {
                            self.shutdown();
                            break;
                        }
                        self.handle_external(ev);
                    }
                }
                recv(audio_rx) -> msg => {
                    if let Ok(ev) = msg {
                        self.handle_audio_event(ev);
                    }
                }
                recv(worker_rx) -> msg => {
                    if let Ok(res) = msg {
                        self.handle_worker_result(res);
                    }
                }
                recv(ticker) -> _ => {
                    self.tick_position();
                }
            }
        }
    }

    fn persist_session_state(&mut self) {
        if let Ok(s) = self.state.read() {
            save_session_state(&s.to_session_state());
        }
        self.last_state_save = Instant::now();
    }

    fn shutdown(&mut self) {
        static SHUTDOWN_FALLBACK_ARMED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);

        let live_pos = if self.has_active_audio {
            Some(self.audio.position_secs())
        } else {
            None
        };
        self.audio.stop();
        self.has_active_audio = false;
        if let Ok(mut s) = self.state.write() {
            if let Some(p) = live_pos {
                s.playback.position_secs = p;
            }
            s.should_quit = true;
            s.config.liked_ids_cache = s.liked_ids.clone();
            s.config.disliked_ids_cache = s.disliked_ids.clone();
            save_config(&s.config);
            save_session_state(&s.to_session_state());
            save_vault(&s.vault);
        }
        self.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::Close);
        self.egui_ctx.request_repaint();

        // Safety net: on Wayland when the window is hidden/minimized to tray, winit/eframe may
        // not pump the Close viewport command promptly. State is already flushed and audio stopped,
        // so exit cleanly after a short grace window if the main event loop hasn't terminated.
        if !SHUTDOWN_FALLBACK_ARMED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let _ = thread::Builder::new()
                .name("vesper-exit-guard".into())
                .spawn(|| {
                    thread::sleep(Duration::from_millis(1200));
                    std::process::exit(0);
                });
        }
    }

    fn request_ui_repaint(&self) {
        if self.state.read().map(|s| s.window_visible).unwrap_or(true) {
            self.egui_ctx.request_repaint();
        }
    }

    fn sync_playback_outputs(&mut self, seeked_to: Option<f64>) {
        let (snap, auto_ee, ee_rules) = self
            .state
            .read()
            .map(|s| {
                let mut pb = s.playback.clone();
                if let Some(ref mut ct) = pb.current_track {
                    s.sync_track_rating(ct);
                }
                (
                    pb,
                    s.config.auto_easyeffects_preset,
                    s.config.easyeffects_sink_rules.clone(),
                )
            })
            .unwrap_or_else(|_| (PlaybackSnapshot::default(), false, Vec::new()));

        if let Ok(mut ms) = self.mpris_snap.write() {
            *ms = snap.clone();
        }
        let _ = self.mpris_tx.send(MprisEvent::StateChanged);
        if let Some(pos) = seeked_to {
            let _ = self.mpris_tx.send(MprisEvent::Seeked(pos));
        }

        // Cache crisp 544x544 cover art locally so MPRIS2 serves `file://` to KDE lock screen & Plasma widgets
        if let Some(art_url) = snap
            .current_track
            .as_ref()
            .and_then(|t| t.thumbnail_url.clone())
        {
            if crate::covers::cached_cover_file_uri(&art_url).is_none() {
                let mpris_tx = self.mpris_tx.clone();
                crate::covers::ensure_cover_cached_async(art_url, move || {
                    let _ = mpris_tx.send(MprisEvent::StateChanged);
                });
            }
        }

        // Auto-select matching EasyEffects headphone preset when playback starts
        let is_now_playing = snap.status == PlaybackStatus::Playing;
        if is_now_playing && !self.was_playing_last_sync && auto_ee && !ee_rules.is_empty() {
            thread::spawn(move || {
                let _ = crate::system_audio::sync_easyeffects_for_current_sink_with_rules(&ee_rules);
            });
        }
        self.was_playing_last_sync = is_now_playing;

        let label = match &snap.current_track {
            Some(t) if !t.artist.is_empty() => format!("{} — {}", t.title, t.artist),
            Some(t) => t.title.clone(),
            None => "Stopped".into(),
        };
        let is_playing = matches!(
            snap.status,
            PlaybackStatus::Playing | PlaybackStatus::Loading
        );
        let _ = self.mpris_tx.send(MprisEvent::UpdateTray {
            now_playing: label,
            is_playing,
        });

        self.request_ui_repaint();
    }

    fn tick_position(&mut self) {
        let (is_playing, sb_enabled, hide_70, cur_track, dur) = self
            .state
            .read()
            .map(|s| {
                (
                    s.playback.status == PlaybackStatus::Playing,
                    s.config.sponsorblock_enabled,
                    s.config.vault_hide_listened_70,
                    s.playback.current_track.clone(),
                    s.playback.duration_secs,
                )
            })
            .unwrap_or((false, false, false, None, 0.0));
        if !is_playing {
            return;
        }
        let pos = self.audio.position_secs();
        let visible = if let Ok(mut s) = self.state.write() {
            s.playback.position_secs = pos;
            s.window_visible
        } else {
            false
        };
        if let Ok(mut ms) = self.mpris_snap.write() {
            ms.position_secs = pos;
        }

        // SponsorBlock: skip music_offtopic segments automatically
        if sb_enabled {
            if let Some(ref ct) = cur_track {
                if self.active_skip_video_id.as_deref() == Some(ct.video_id.as_str()) {
                    let mut jump_to: Option<(usize, f64)> = None;
                    for (idx, seg) in self.active_skip_segments.iter().enumerate() {
                        if !self.skipped_segment_indices.contains(&idx)
                            && pos >= seg.start
                            && pos < seg.end - 0.6
                        {
                            jump_to = Some((idx, seg.end));
                            break;
                        }
                    }
                    if let Some((idx, target)) = jump_to {
                        self.skipped_segment_indices.insert(idx);
                        if dur > 0.0 && target >= dur - 1.5 {
                            self.advance_track(true);
                        } else {
                            if let Ok(mut s) = self.state.write() {
                                s.status_toast =
                                    Some("SponsorBlock: skipped non-music segment".into());
                            }
                            self.handle_command(AppCommand::Seek(target));
                        }
                        return;
                    }
                }
            }
        }

        // Discovery Vault: auto-record tracks listened >= 70%
        if hide_70 && dur >= 30.0 && pos / dur >= 0.70 {
            if let Some(ref ct) = cur_track {
                if !ct.video_id.starts_with("local:")
                    && self.listened_logged_vid.as_deref() != Some(ct.video_id.as_str())
                {
                    self.listened_logged_vid = Some(ct.video_id.clone());
                    if let Ok(mut s) = self.state.write() {
                        let already_rated = s.vault.liked.iter().any(|e| e.track.video_id == ct.video_id)
                            || s.vault.disliked.iter().any(|e| e.track.video_id == ct.video_id);
                        if !already_rated {
                            let vault = Arc::make_mut(&mut s.vault);
                            vault_upsert(&mut vault.listened, ct);
                            save_vault(&s.vault);
                        }
                    }
                }
            }
        }

        if self.last_state_save.elapsed() >= Duration::from_secs(10) {
            self.persist_session_state();
        }
        if visible {
            self.request_ui_repaint();
        }
    }

    fn handle_external(&mut self, ev: ExternalControl) {
        match ev {
            ExternalControl::Play => {
                let status = self
                    .state
                    .read()
                    .map(|s| s.playback.status)
                    .unwrap_or(PlaybackStatus::Stopped);
                if matches!(status, PlaybackStatus::Paused | PlaybackStatus::Stopped) {
                    self.handle_command(AppCommand::TogglePlayPause);
                }
            }
            ExternalControl::Pause => {
                let playing = self
                    .state
                    .read()
                    .map(|s| s.playback.status == PlaybackStatus::Playing)
                    .unwrap_or(false);
                if playing {
                    self.handle_command(AppCommand::TogglePlayPause);
                }
            }
            ExternalControl::PlayPause => self.handle_command(AppCommand::TogglePlayPause),
            ExternalControl::Stop => {
                self.audio.stop();
                self.has_active_audio = false;
                if let Ok(mut s) = self.state.write() {
                    s.playback.status = PlaybackStatus::Stopped;
                    s.playback.position_secs = 0.0;
                }
                self.persist_session_state();
                self.sync_playback_outputs(None);
            }
            ExternalControl::Next => self.handle_command(AppCommand::Next),
            ExternalControl::Previous => self.handle_command(AppCommand::Previous),
            ExternalControl::SeekOffset(delta) => {
                let cur = self.audio.position_secs();
                self.handle_command(AppCommand::Seek((cur + delta).max(0.0)));
            }
            ExternalControl::SetPosition(pos) => self.handle_command(AppCommand::Seek(pos)),
            ExternalControl::SetVolume(vol) => self.handle_command(AppCommand::SetVolume(vol)),
            ExternalControl::SetShuffle(enabled) => {
                let changed = if let Ok(mut s) = self.state.write() {
                    if s.config.shuffle != enabled {
                        s.config.shuffle = enabled;
                        s.playback.shuffle = enabled;
                        s.apply_shuffle_state(enabled);
                        save_config(&s.config);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed {
                    self.persist_session_state();
                    self.prefetch_upcoming_tracks();
                    self.sync_playback_outputs(None);
                }
            }
            ExternalControl::SetLoopStatus(mode) => {
                let changed = if let Ok(mut s) = self.state.write() {
                    if s.config.repeat != mode {
                        s.config.repeat = mode;
                        s.playback.repeat = mode;
                        s.refresh_can_nav();
                        save_config(&s.config);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if changed {
                    self.sync_playback_outputs(None);
                }
            }
            ExternalControl::ShowWindow => {
                if let Ok(mut s) = self.state.write() {
                    s.window_visible = true;
                }
                let ctx = self.egui_ctx.clone();
                thread::spawn(move || {
                    if !crate::system_audio::control_kwin_window(
                        crate::system_audio::KWinWindowAction::ShowAndRaise,
                    ) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                    ctx.request_repaint();
                });
            }
            ExternalControl::HideWindow => {
                if let Ok(mut s) = self.state.write() {
                    s.window_visible = false;
                }
                let ctx = self.egui_ctx.clone();
                thread::spawn(move || {
                    if !crate::system_audio::control_kwin_window(
                        crate::system_audio::KWinWindowAction::HideToTray,
                    ) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                });
            }
            ExternalControl::ToggleWindow => {
                let next_vis = if let Ok(mut s) = self.state.write() {
                    s.window_visible = !s.window_visible;
                    s.window_visible
                } else {
                    true
                };
                let ctx = self.egui_ctx.clone();
                thread::spawn(move || {
                    if !crate::system_audio::control_kwin_window(
                        crate::system_audio::KWinWindowAction::Toggle,
                    ) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(!next_vis));
                        if next_vis {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        }
                    }
                    if next_vis {
                        ctx.request_repaint();
                    }
                });
            }
            ExternalControl::LikeCurrent => {
                let info = self.state.read().ok().and_then(|s| {
                    let t = s.playback.current_track.clone()?;
                    let currently_liked = s.liked_ids.contains(&t.video_id) || t.is_liked;
                    Some((t, currently_liked))
                });
                if let Some((track, currently_liked)) = info {
                    let title = track.title.clone();
                    self.handle_command(AppCommand::ToggleLike(track));
                    let msg = if currently_liked {
                        format!("Removed like: {title}")
                    } else {
                        format!("Liked & vaulted: {title}")
                    };
                    let icon = if currently_liked {
                        "emblem-remove"
                    } else {
                        "emblem-favorite"
                    };
                    crate::system_audio::show_kde_osd(icon, &msg);
                } else {
                    crate::system_audio::show_kde_osd("audio-volume-muted", "No track playing");
                }
            }
            ExternalControl::DislikeCurrent => {
                let info = self.state.read().ok().and_then(|s| {
                    let t = s.playback.current_track.clone()?;
                    let currently_disliked = s.disliked_ids.contains(&t.video_id);
                    Some((t, currently_disliked))
                });
                if let Some((track, currently_disliked)) = info {
                    let title = track.title.clone();
                    self.handle_command(AppCommand::ToggleDislike(track));
                    let msg = if currently_disliked {
                        format!("Removed dislike: {title}")
                    } else {
                        format!("Disliked & skipped: {title}")
                    };
                    crate::system_audio::show_kde_osd("dialog-cancel", &msg);
                } else {
                    crate::system_audio::show_kde_osd("audio-volume-muted", "No track playing");
                }
            }
            ExternalControl::StartTrackId => {
                self.track_id_notify_desktop = true;
                crate::system_audio::show_desktop_notification(
                    "Vesper Track ID",
                    "Listening to system audio (~8s)...",
                    "audio-input-microphone",
                );
                self.handle_command(AppCommand::StartTrackId);
            }
            ExternalControl::OpenUri(uri) => {
                if let Some(vid) = extract_youtube_video_id(&uri) {
                    let track = Track {
                        video_id: vid,
                        title: "YouTube Music Track".into(),
                        artist: "Loading...".into(),
                        album: String::new(),
                        duration_text: String::new(),
                        duration_secs: None,
                        thumbnail_url: None,
                        is_liked: false,
                        is_disliked: false,
                        set_video_id: None,
                        artist_browse_id: None,
                        album_browse_id: None,
                    };
                    self.handle_command(AppCommand::PlayTrack {
                        track,
                        replace_queue: None,
                        start_index: None,
                    });
                    crate::system_audio::show_kde_osd(
                        "media-playback-start",
                        "Opening track in Vesper",
                    );
                } else if let Some(list_id) = extract_youtube_playlist_id(&uri) {
                    let browse = if list_id.starts_with("VL") || list_id.starts_with("MPREb_") {
                        list_id
                    } else {
                        format!("VL{list_id}")
                    };
                    self.handle_command(AppCommand::LoadPlaylist(browse));
                    self.handle_external(ExternalControl::ShowWindow);
                }
            }
            ExternalControl::SinkDisconnectedToSpeaker => {
                let (should_pause, is_playing) = self
                    .state
                    .read()
                    .map(|s| {
                        (
                            s.config.auto_pause_on_sink_change,
                            s.playback.status == PlaybackStatus::Playing,
                        )
                    })
                    .unwrap_or((false, false));
                if should_pause && is_playing {
                    self.handle_command(AppCommand::TogglePlayPause);
                    crate::system_audio::show_kde_osd(
                        "audio-volume-muted",
                        "Headphones disconnected — Vesper paused",
                    );
                }
            }
            ExternalControl::ActiveSinkChanged(_desc) => {
                let (auto_ee, is_playing, ee_rules) = self
                    .state
                    .read()
                    .map(|s| {
                        (
                            s.config.auto_easyeffects_preset,
                            s.playback.status == PlaybackStatus::Playing,
                            s.config.easyeffects_sink_rules.clone(),
                        )
                    })
                    .unwrap_or((false, false, Vec::new()));
                if auto_ee && is_playing && !ee_rules.is_empty() {
                    thread::spawn(move || {
                        let _ = crate::system_audio::sync_easyeffects_for_current_sink_with_rules(
                            &ee_rules,
                        );
                    });
                }
            }
            ExternalControl::Quit => {}
        }
    }

    fn handle_audio_event(&mut self, ev: AudioEvent) {
        match ev {
            AudioEvent::TrackFinished { generation } => {
                if generation != self.active_audio_gen {
                    return;
                }
                self.has_active_audio = false;
                let repeat = self
                    .state
                    .read()
                    .map(|s| s.config.repeat)
                    .unwrap_or(RepeatMode::Off);
                if repeat == RepeatMode::One {
                    if let Some(idx) = self.state.read().ok().and_then(|s| s.queue_index) {
                        self.play_queue_index(idx);
                        return;
                    }
                }
                self.advance_track(true);
            }
            AudioEvent::Error {
                generation,
                message,
                had_audio,
            } => {
                if generation != self.active_audio_gen {
                    return;
                }
                self.has_active_audio = false;

                // Automatic 2-stage recovery if stream failed before producing audio:
                // Stage 1 (on HTTP 403): rotate to a freshly verified HTTP-200 visitorData & retry VISIONOS
                // Stage 2 (if still failing or non-403): fall back to yt-dlp
                if !had_audio {
                    let retry_target = self.state.read().ok().and_then(|s| {
                        let t = s.playback.current_track.clone()?;
                        if t.video_id.starts_with("local:") || s.playback.is_cached_playback {
                            return None;
                        }
                        let cur_stage = match self.retry_state {
                            Some((ref v, st)) if v == &t.video_id => st,
                            _ => 0,
                        };
                        if cur_stage >= 2 {
                            return None;
                        }
                        Some((t, s.playback.position_secs, cur_stage))
                    });
                    if let Some((track, pos, cur_stage)) = retry_target {
                        let is_403 = message.contains("403");
                        if cur_stage == 0 && is_403 {
                            self.retry_state = Some((track.video_id.clone(), 1));
                            self.resolver.rotate_visitor_data();
                            if let Ok(mut s) = self.state.write() {
                                s.playback.status = PlaybackStatus::Loading;
                                s.status_toast = Some("Refreshing stream session...".into());
                            }
                            self.sync_playback_outputs(None);
                            self.start_rotate_and_play(track, pos);
                            return;
                        } else {
                            self.retry_state = Some((track.video_id.clone(), 2));
                            self.resolver.invalidate(&track.video_id);
                            if let Ok(mut s) = self.state.write() {
                                s.playback.status = PlaybackStatus::Loading;
                                s.status_toast =
                                    Some("Trying fallback stream resolver (yt-dlp)...".into());
                            }
                            self.sync_playback_outputs(None);
                            self.start_fallback_resolve_and_play(track, pos);
                            return;
                        }
                    }
                } else if message.contains("Stream read error")
                    || message.contains("HTTP 403")
                    || message.contains("HTTP 410")
                    || message.contains("connection error")
                {
                    // Mid-track recovery (e.g. expired URL after long pause): re-resolve once & resume at `pos`
                    let resume_target = self.state.read().ok().and_then(|s| {
                        let t = s.playback.current_track.clone()?;
                        if t.video_id.starts_with("local:") || s.playback.is_cached_playback {
                            return None;
                        }
                        let cur_stage = match self.retry_state {
                            Some((ref v, st)) if v == &t.video_id => st,
                            _ => 0,
                        };
                        if cur_stage >= 3 {
                            return None;
                        }
                        Some((t, s.playback.position_secs))
                    });
                    if let Some((track, pos)) = resume_target {
                        self.retry_state = Some((track.video_id.clone(), 3));
                        self.resolver.invalidate(&track.video_id);
                        if let Ok(mut s) = self.state.write() {
                            s.playback.status = PlaybackStatus::Loading;
                            s.status_toast = Some("Reconnecting audio stream...".into());
                        }
                        self.sync_playback_outputs(None);
                        self.start_resolve_and_play(track, pos);
                        return;
                    }
                }

                if let Ok(mut s) = self.state.write() {
                    s.playback.status = PlaybackStatus::Stopped;
                    s.error_toast = Some(message);
                }
                self.persist_session_state();
                self.sync_playback_outputs(None);
            }
            AudioEvent::StreamCached {
                video_id,
                part_path,
                loudness_db,
            } => {
                let (track_opt, max_mb) = self
                    .state
                    .read()
                    .ok()
                    .map(|s| {
                        let t = s
                            .playback
                            .current_track
                            .as_ref()
                            .filter(|c| c.video_id == video_id)
                            .cloned()
                            .or_else(|| s.queue.iter().find(|c| c.video_id == video_id).cloned());
                        (t, s.config.audio_cache_max_mb)
                    })
                    .unwrap_or((None, 0));
                if let Some(track) = track_opt {
                    if self
                        .audio_cache
                        .commit_streamed_part(&track, &part_path, loudness_db, max_mb)
                        .is_some()
                    {
                        let (count, bytes) = self.audio_cache.stats();
                        let cached_tracks = self.audio_cache.list_cached_tracks();
                        if let Ok(mut s) = self.state.write() {
                            s.audio_cache_count = count;
                            s.audio_cache_bytes = bytes;
                            s.cached_tracks = Arc::new(cached_tracks);
                            if s.playback
                                .current_track
                                .as_ref()
                                .map(|t| t.video_id == video_id)
                                .unwrap_or(false)
                            {
                                s.playback.is_cached_playback = true;
                            }
                        }
                        self.request_ui_repaint();
                    }
                } else {
                    let _ = std::fs::remove_file(part_path);
                }
            }
        }
    }

    fn handle_command(&mut self, cmd: AppCommand) {
        match cmd {
            AppCommand::LoadHome => {
                let (blocked, clean) = if let Ok(mut s) = self.state.write() {
                    s.home_loading = true;
                    s.error_toast = None;
                    (
                        s.config.blocked_shelf_titles.clone(),
                        s.config.clean_home_shelves,
                    )
                } else {
                    return;
                };
                self.request_ui_repaint();
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                thread::spawn(move || {
                    let res = client.fetch_home(&blocked, clean);
                    let _ = tx.send(WorkerResult::Home(res));
                });
            }
            AppCommand::LoadLibrary => {
                if let Ok(mut s) = self.state.write() {
                    s.library_loading = true;
                }
                self.request_ui_repaint();
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                thread::spawn(move || {
                    let _ = tx.send(WorkerResult::Library(client.fetch_library_playlists()));
                });
            }
            AppCommand::LoadLiked => {
                self.handle_command(AppCommand::LoadPlaylist("VLLM".into()));
            }
            AppCommand::LoadHistory => {
                if let Ok(mut s) = self.state.write() {
                    s.playlist_loading = true;
                    s.error_toast = None;
                }
                self.request_ui_repaint();
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                thread::spawn(move || {
                    let _ = tx.send(WorkerResult::Playlist(client.fetch_history()));
                });
            }
            AppCommand::LoadPlaylist(browse_id) => {
                if let Ok(mut s) = self.state.write() {
                    s.playlist_loading = true;
                    s.error_toast = None;
                }
                self.request_ui_repaint();
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                thread::spawn(move || {
                    let _ = tx.send(WorkerResult::Playlist(client.fetch_playlist(&browse_id)));
                });
            }
            AppCommand::LoadArtist(browse_id) => {
                if let Ok(mut s) = self.state.write() {
                    s.artist_loading = true;
                    s.active_artist = None;
                    s.error_toast = None;
                }
                self.request_ui_repaint();
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                thread::spawn(move || {
                    let _ = tx.send(WorkerResult::Artist(client.fetch_artist(&browse_id)));
                });
            }
            AppCommand::LoadMorePlaylist {
                browse_id,
                continuation,
            } => {
                if let Ok(mut s) = self.state.write() {
                    s.playlist_loading = true;
                }
                self.request_ui_repaint();
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                thread::spawn(move || {
                    let res = client.fetch_playlist_continuation(&continuation);
                    let _ = tx.send(WorkerResult::PlaylistMore { browse_id, res });
                });
            }
            AppCommand::Search { query, filter } => {
                let trimmed = query.trim().to_string();
                if trimmed.is_empty() {
                    return;
                }
                if let Ok(mut s) = self.state.write() {
                    s.search_loading = true;
                    s.error_toast = None;
                    record_search_query(&mut s.config.search_history, &trimmed);
                    save_config(&s.config);
                }
                self.request_ui_repaint();
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                thread::spawn(move || {
                    let _ = tx.send(WorkerResult::Search(client.search(&trimmed, filter)));
                });
            }
            AppCommand::PlayTrack {
                track,
                replace_queue,
                start_index,
            } => {
                let target_idx = if let Ok(mut s) = self.state.write() {
                    s.set_queue_for_play(track.clone(), replace_queue, start_index)
                } else {
                    return;
                };
                self.play_queue_index(target_idx);
                let should_radio = !track.video_id.starts_with("local:")
                    && self
                        .state
                        .read()
                        .map(|s| s.queue.len() <= 1 && s.config.autoplay_radio)
                        .unwrap_or(false);
                if should_radio {
                    self.spawn_radio_fetch(track.video_id);
                }
            }
            AppCommand::PlayNext(track) => {
                if let Ok(mut s) = self.state.write() {
                    let insert_at = match s.queue_index {
                        Some(cur) if cur < s.queue.len() => cur + 1,
                        _ => 0,
                    };
                    s.queue.insert(insert_at, track.clone());
                    if let Some(ref mut orig) = s.unshuffled_queue {
                        orig.push(track.clone());
                    }
                    s.status_toast = Some(format!("Playing next: {}", track.title));
                    s.refresh_can_nav();
                }
                self.persist_session_state();
                self.prefetch_upcoming_tracks();
                self.sync_playback_outputs(None);
            }
            AppCommand::PlayQueueIndex(idx) => {
                let valid = if let Ok(mut s) = self.state.write() {
                    if idx < s.queue.len() {
                        let incoming = s.queue[idx].video_id.clone();
                        s.record_current_to_history(Some(&incoming));
                        s.forward_history.clear();
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if valid {
                    self.play_queue_index(idx);
                }
            }
            AppCommand::PlayFromHistory(hist_idx) => {
                let target = self
                    .state
                    .write()
                    .ok()
                    .and_then(|mut s| s.play_from_history(hist_idx));
                if let Some(idx) = target {
                    self.play_queue_index(idx);
                }
            }
            AppCommand::ClearPlayedHistory => {
                if let Ok(mut s) = self.state.write() {
                    s.played_history.clear();
                    s.forward_history.clear();
                    s.refresh_can_nav();
                }
                self.sync_playback_outputs(None);
            }
            AppCommand::PrefetchTrack(video_id) => {
                if !video_id.starts_with("local:") && !self.audio_cache.is_cached(&video_id) {
                    let cookies_file = self.innertube.auth_snapshot().netscape_file;
                    self.resolver.prefetch_async(video_id, cookies_file);
                }
            }
            AppCommand::AddToQueue(track) => {
                if let Ok(mut s) = self.state.write() {
                    s.queue.push(track.clone());
                    if let Some(ref mut orig) = s.unshuffled_queue {
                        orig.push(track.clone());
                    }
                    s.status_toast = Some(format!("Added to queue: {}", track.title));
                    s.refresh_can_nav();
                }
                self.persist_session_state();
                self.sync_playback_outputs(None);
            }
            AppCommand::RemoveFromQueue(idx) => {
                if let Ok(mut s) = self.state.write() {
                    if idx < s.queue.len() {
                        let removed = s.queue.remove(idx);
                        if let Some(ref mut orig) = s.unshuffled_queue {
                            if let Some(pos) = orig.iter().position(|t| t.video_id == removed.video_id) {
                                orig.remove(pos);
                            }
                        }
                        if let Some(cur) = s.queue_index {
                            if idx < cur {
                                s.queue_index = Some(cur - 1);
                            } else if idx == cur {
                                if s.queue.is_empty() {
                                    s.queue_index = None;
                                } else {
                                    s.queue_index = Some(cur.min(s.queue.len() - 1));
                                }
                            }
                        }
                        s.refresh_can_nav();
                    }
                }
                self.persist_session_state();
                self.sync_playback_outputs(None);
            }
            AppCommand::MoveQueueItem { from, to } => {
                let moved = self
                    .state
                    .write()
                    .map(|mut s| s.move_queue_item(from, to))
                    .unwrap_or(false);
                if moved {
                    self.persist_session_state();
                    self.sync_playback_outputs(None);
                }
            }
            AppCommand::DeduplicateQueue => {
                let removed = if let Ok(mut s) = self.state.write() {
                    let n = s.deduplicate_queue();
                    s.status_toast = Some(if n > 0 {
                        format!("Removed {n} duplicate track(s) from queue")
                    } else {
                        "No duplicate tracks in queue".into()
                    });
                    n
                } else {
                    0
                };
                if removed > 0 {
                    self.persist_session_state();
                    self.prefetch_upcoming_tracks();
                    self.sync_playback_outputs(None);
                } else {
                    self.request_ui_repaint();
                }
            }
            AppCommand::ClearQueue => {
                self.audio.stop();
                self.has_active_audio = false;
                if let Ok(mut s) = self.state.write() {
                    s.queue.clear();
                    s.queue_index = None;
                    s.unshuffled_queue = None;
                    s.forward_history.clear();
                    s.playback.status = PlaybackStatus::Stopped;
                    s.playback.current_track = None;
                    s.playback.position_secs = 0.0;
                    s.playback.duration_secs = 0.0;
                    s.playback.is_cached_playback = false;
                    s.refresh_can_nav();
                }
                self.persist_session_state();
                self.sync_playback_outputs(None);
            }
            AppCommand::RemoveSearchHistory(query) => {
                if let Ok(mut s) = self.state.write() {
                    let lower = query.to_lowercase();
                    s.config
                        .search_history
                        .retain(|q| q.to_lowercase() != lower);
                    save_config(&s.config);
                }
                self.request_ui_repaint();
            }
            AppCommand::ClearSearchHistory => {
                if let Ok(mut s) = self.state.write() {
                    s.config.search_history.clear();
                    save_config(&s.config);
                }
                self.request_ui_repaint();
            }
            AppCommand::StartRadio(track) => {
                let vid = track.video_id.clone();
                if let Ok(mut s) = self.state.write() {
                    s.set_queue_for_play(track, None, None);
                    s.status_toast = Some("Starting radio...".into());
                }
                self.play_queue_index(0);
                self.spawn_radio_fetch(vid);
            }
            AppCommand::TogglePlayPause => {
                let status = self
                    .state
                    .read()
                    .map(|s| s.playback.status)
                    .unwrap_or(PlaybackStatus::Stopped);
                match status {
                    PlaybackStatus::Playing => {
                        self.audio.set_paused(true);
                        if let Ok(mut s) = self.state.write() {
                            s.playback.status = PlaybackStatus::Paused;
                        }
                        self.persist_session_state();
                        self.sync_playback_outputs(None);
                    }
                    PlaybackStatus::Paused => {
                        if self.has_active_audio {
                            self.audio.set_paused(false);
                            if let Ok(mut s) = self.state.write() {
                                s.playback.status = PlaybackStatus::Playing;
                            }
                            self.sync_playback_outputs(None);
                        } else {
                            let resume_info = self.state.read().ok().and_then(|s| {
                                let idx = s.queue_index?;
                                (idx < s.queue.len()).then_some((idx, s.playback.position_secs))
                            });
                            if let Some((idx, pos)) = resume_info {
                                self.play_queue_index_at(idx, pos);
                            }
                        }
                    }
                    PlaybackStatus::Stopped => {
                        let resume_info = self.state.read().ok().and_then(|s| {
                            if s.queue.is_empty() {
                                return None;
                            }
                            let idx = s.queue_index.unwrap_or(0).min(s.queue.len() - 1);
                            Some((idx, s.playback.position_secs))
                        });
                        if let Some((idx, pos)) = resume_info {
                            self.play_queue_index_at(idx, pos);
                        }
                    }
                    PlaybackStatus::Loading => {}
                }
            }
            AppCommand::Next => self.advance_track(false),
            AppCommand::Previous => {
                let pos = if self.has_active_audio {
                    self.audio.position_secs()
                } else {
                    self.state
                        .read()
                        .map(|s| s.playback.position_secs)
                        .unwrap_or(0.0)
                };
                if pos > 4.0 {
                    self.handle_command(AppCommand::Seek(0.0));
                    return;
                }
                let prev_idx = self.state.write().ok().and_then(|mut s| s.step_previous());
                if let Some(i) = prev_idx {
                    self.play_queue_index(i);
                }
            }
            AppCommand::Seek(secs) => {
                let target = secs.max(0.0);
                let (cur_track, is_paused_without_audio, norm_enabled) = self
                    .state
                    .read()
                    .ok()
                    .map(|s| {
                        (
                            s.playback.current_track.clone(),
                            !self.has_active_audio
                                && matches!(
                                    s.playback.status,
                                    PlaybackStatus::Paused | PlaybackStatus::Stopped
                                ),
                            s.config.normalize_loudness,
                        )
                    })
                    .unwrap_or((None, false, true));
                let Some(track) = cur_track else {
                    return;
                };
                if is_paused_without_audio {
                    if let Ok(mut s) = self.state.write() {
                        let dur = s.playback.duration_secs;
                        s.playback.position_secs = if dur > 0.0 {
                            target.min(dur)
                        } else {
                            target
                        };
                    }
                    self.persist_session_state();
                    self.sync_playback_outputs(Some(target));
                    return;
                }
                // 0. Direct local downloaded file
                if let Some(local_file) = track.video_id.strip_prefix("local:") {
                    let was_paused = self.audio.is_paused();
                    self.active_audio_gen = self.audio.play_source(
                        local_file.to_string(),
                        true,
                        target,
                        None,
                        1.0,
                        None,
                    );
                    self.has_active_audio = true;
                    if was_paused {
                        self.audio.set_paused(true);
                    }
                    if let Ok(mut s) = self.state.write() {
                        s.playback.position_secs = target;
                        s.playback.is_cached_playback = true;
                        s.playback.status = if was_paused {
                            PlaybackStatus::Paused
                        } else {
                            PlaybackStatus::Playing
                        };
                    }
                    self.persist_session_state();
                    self.sync_playback_outputs(Some(target));
                    return;
                }
                // 1. Prefer local cached audio file for near-0ms instant seek
                if let Some(local_path) = self.audio_cache.get_cached_path(&track.video_id) {
                    let was_paused = self.audio.is_paused();
                    let loud_db = self.audio_cache.get_loudness_db(&track.video_id);
                    let loud_gain = compute_loudness_gain(loud_db, norm_enabled);
                    self.active_audio_gen = self.audio.play_source(
                        local_path.to_string_lossy().into_owned(),
                        true,
                        target,
                        None,
                        loud_gain,
                        None,
                    );
                    self.has_active_audio = true;
                    if was_paused {
                        self.audio.set_paused(true);
                    }
                    if let Ok(mut s) = self.state.write() {
                        s.playback.position_secs = target;
                        s.playback.is_cached_playback = true;
                        s.playback.status = if was_paused {
                            PlaybackStatus::Paused
                        } else {
                            PlaybackStatus::Playing
                        };
                    }
                    self.persist_session_state();
                    self.sync_playback_outputs(Some(target));
                    return;
                }
                // 2. Fallback to active HTTP stream URL
                if let Some(ref active) = self.active_stream {
                    if active.video_id == track.video_id {
                        let was_paused = self.audio.is_paused();
                        let loud_gain = compute_loudness_gain(active.loudness_db, norm_enabled);
                        self.active_audio_gen = self.audio.play_source(
                            active.url.clone(),
                            false,
                            target,
                            active.user_agent.clone(),
                            loud_gain,
                            None,
                        );
                        self.has_active_audio = true;
                        if was_paused {
                            self.audio.set_paused(true);
                        }
                        if let Ok(mut s) = self.state.write() {
                            s.playback.position_secs = target;
                            s.playback.status = if was_paused {
                                PlaybackStatus::Paused
                            } else {
                                PlaybackStatus::Playing
                            };
                        }
                        self.persist_session_state();
                        self.sync_playback_outputs(Some(target));
                        return;
                    }
                }
                // 3. Stream not resolved yet
                self.start_resolve_and_play(track, target);
            }
            AppCommand::SetVolume(v) => {
                let clamped = v.clamp(0.0, 1.0);
                self.audio.set_volume(clamped);
                if clamped > 0.001 {
                    self.audio.set_muted(false);
                }
                if let Ok(mut s) = self.state.write() {
                    s.playback.volume = clamped;
                    if clamped > 0.001 {
                        s.playback.muted = false;
                        s.config.muted = false;
                    }
                    s.config.volume = clamped;
                    save_config(&s.config);
                }
                self.sync_playback_outputs(None);
            }
            AppCommand::ToggleMute => {
                if let Ok(mut s) = self.state.write() {
                    s.playback.muted = !s.playback.muted;
                    s.config.muted = s.playback.muted;
                    self.audio.set_muted(s.playback.muted);
                    save_config(&s.config);
                }
                self.sync_playback_outputs(None);
            }
            AppCommand::ToggleShuffle => {
                if let Ok(mut s) = self.state.write() {
                    let next = !s.config.shuffle;
                    s.config.shuffle = next;
                    s.playback.shuffle = next;
                    s.apply_shuffle_state(next);
                    save_config(&s.config);
                }
                self.persist_session_state();
                self.prefetch_upcoming_tracks();
                self.sync_playback_outputs(None);
            }
            AppCommand::CycleRepeat => {
                if let Ok(mut s) = self.state.write() {
                    s.config.repeat = s.config.repeat.cycle();
                    s.playback.repeat = s.config.repeat;
                    s.refresh_can_nav();
                    save_config(&s.config);
                }
                self.sync_playback_outputs(None);
            }
            AppCommand::ToggleAutoplay => {
                if let Ok(mut s) = self.state.write() {
                    s.config.autoplay_radio = !s.config.autoplay_radio;
                    s.status_toast = Some(if s.config.autoplay_radio {
                        "Autoplay (Radio) enabled".into()
                    } else {
                        "Autoplay disabled".into()
                    });
                    save_config(&s.config);
                }
                self.request_ui_repaint();
            }
            AppCommand::ToggleDiscoveryMode => {
                if let Ok(mut s) = self.state.write() {
                    s.config.discovery_mode = !s.config.discovery_mode;
                    s.status_toast = Some(if s.config.discovery_mode {
                        format!(
                            "Fresh Discovery Mode ON ({} tracks hidden in vault)",
                            s.vault.total_count()
                        )
                    } else {
                        "Fresh Discovery Mode OFF".into()
                    });
                    save_config(&s.config);
                }
                self.request_ui_repaint();
            }
            AppCommand::ToggleLike(track) => {
                if track.video_id.starts_with("local:") {
                    return;
                }
                if !self.innertube.is_authenticated() {
                    if let Ok(mut s) = self.state.write() {
                        s.error_toast =
                            Some("Connect your Zen account in Settings to like tracks.".into());
                    }
                    self.request_ui_repaint();
                    return;
                }
                let (next_liked, updated_current) = if let Ok(mut s) = self.state.write() {
                    let currently = s.liked_ids.contains(&track.video_id) || track.is_liked;
                    let nl = !currently;
                    let mut cur_changed = false;
                    if nl {
                        s.liked_ids.insert(track.video_id.clone());
                        s.disliked_ids.remove(&track.video_id);
                        let vault = Arc::make_mut(&mut s.vault);
                        vault.disliked.retain(|e| e.track.video_id != track.video_id);
                        vault.listened.retain(|e| e.track.video_id != track.video_id);
                        vault_upsert(&mut vault.liked, &track);
                    } else {
                        s.liked_ids.remove(&track.video_id);
                        let vault = Arc::make_mut(&mut s.vault);
                        vault.liked.retain(|e| e.track.video_id != track.video_id);
                    }
                    if let Some(ref mut ct) = s.playback.current_track {
                        if ct.video_id == track.video_id {
                            ct.is_liked = nl;
                            if nl {
                                ct.is_disliked = false;
                            }
                            cur_changed = true;
                        }
                    }
                    save_vault(&s.vault);
                    (nl, cur_changed)
                } else {
                    return;
                };
                if updated_current {
                    self.sync_playback_outputs(None);
                } else {
                    self.request_ui_repaint();
                }
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                let vid = track.video_id;
                thread::spawn(move || {
                    let res = client.set_like(&vid, next_liked);
                    let _ = tx.send(WorkerResult::LikeResult {
                        video_id: vid,
                        liked: next_liked,
                        res,
                    });
                });
            }
            AppCommand::ToggleDislike(track) => {
                if track.video_id.starts_with("local:") {
                    return;
                }
                if !self.innertube.is_authenticated() {
                    if let Ok(mut s) = self.state.write() {
                        s.error_toast =
                            Some("Connect your Zen account in Settings to rate tracks.".into());
                    }
                    self.request_ui_repaint();
                    return;
                }
                let (next_disliked, should_skip, updated_current) = if let Ok(mut s) = self.state.write() {
                    let currently = s.disliked_ids.contains(&track.video_id);
                    let nd = !currently;
                    let is_cur = s
                        .playback
                        .current_track
                        .as_ref()
                        .map(|c| c.video_id == track.video_id)
                        .unwrap_or(false);
                    if nd {
                        s.disliked_ids.insert(track.video_id.clone());
                        s.liked_ids.remove(&track.video_id);
                        let vault = Arc::make_mut(&mut s.vault);
                        vault.liked.retain(|e| e.track.video_id != track.video_id);
                        vault.listened.retain(|e| e.track.video_id != track.video_id);
                        vault_upsert(&mut vault.disliked, &track);
                    } else {
                        s.disliked_ids.remove(&track.video_id);
                        let vault = Arc::make_mut(&mut s.vault);
                        vault.disliked.retain(|e| e.track.video_id != track.video_id);
                    }
                    if let Some(ref mut ct) = s.playback.current_track {
                        if ct.video_id == track.video_id {
                            ct.is_disliked = nd;
                            if nd {
                                ct.is_liked = false;
                            }
                        }
                    }
                    save_vault(&s.vault);
                    (nd, nd && is_cur, is_cur)
                } else {
                    return;
                };
                if updated_current && !should_skip {
                    self.sync_playback_outputs(None);
                } else {
                    self.request_ui_repaint();
                }
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                let vid = track.video_id;
                thread::spawn(move || {
                    let res = client.set_dislike(&vid, next_disliked);
                    let _ = tx.send(WorkerResult::DislikeResult {
                        video_id: vid,
                        disliked: next_disliked,
                        res,
                    });
                });
                if should_skip {
                    self.advance_track(false);
                }
            }
            AppCommand::VaultRemove(video_id) => {
                if let Ok(mut s) = self.state.write() {
                    let vault = Arc::make_mut(&mut s.vault);
                    vault.liked.retain(|e| e.track.video_id != video_id);
                    vault.disliked.retain(|e| e.track.video_id != video_id);
                    vault.listened.retain(|e| e.track.video_id != video_id);
                    save_vault(&s.vault);
                    s.status_toast = Some("Removed from Discovery Vault".into());
                }
                self.request_ui_repaint();
            }
            AppCommand::VaultClearBucket(bucket) => {
                if let Ok(mut s) = self.state.write() {
                    let vault = Arc::make_mut(&mut s.vault);
                    match bucket {
                        VaultBucket::Liked => vault.liked.clear(),
                        VaultBucket::Disliked => vault.disliked.clear(),
                        VaultBucket::Listened => vault.listened.clear(),
                    }
                    save_vault(&s.vault);
                    s.status_toast = Some("Vault bucket cleared".into());
                }
                self.request_ui_repaint();
            }
            AppCommand::SyncVaultFromAccount => {
                if !self.innertube.is_authenticated() {
                    if let Ok(mut s) = self.state.write() {
                        s.error_toast =
                            Some("Connect your Zen account in Settings to sync vault.".into());
                    }
                    self.request_ui_repaint();
                    return;
                }
                if let Ok(mut s) = self.state.write() {
                    if s.vault_syncing {
                        return;
                    }
                    s.vault_syncing = true;
                    s.status_toast =
                        Some("Syncing YouTube Music likes & history to Discovery Vault...".into());
                }
                self.request_ui_repaint();
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                thread::Builder::new()
                    .name("vesper-vault-sync".into())
                    .spawn(move || {
                        let liked = client.fetch_all_liked_tracks(25);
                        let disliked = client.fetch_history_disliked_tracks(8).unwrap_or_default();
                        let res = liked.map(|l| (l, disliked));
                        let _ = tx.send(WorkerResult::VaultSynced(res));
                    })
                    .ok();
            }
            AppCommand::CreatePlaylist {
                title,
                description,
                privacy,
            } => {
                if title.trim().is_empty() {
                    return;
                }
                if !self.innertube.is_authenticated() {
                    if let Ok(mut s) = self.state.write() {
                        s.error_toast =
                            Some("Connect your Zen account in Settings to create playlists.".into());
                    }
                    self.request_ui_repaint();
                    return;
                }
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                let t_clone = title.trim().to_string();
                thread::spawn(move || {
                    let res = client.create_playlist(&t_clone, &description, &privacy);
                    let _ = tx.send(WorkerResult::PlaylistCreated {
                        title: t_clone,
                        res,
                    });
                });
            }
            AppCommand::AddTrackToPlaylist {
                playlist_id,
                playlist_title,
                track,
            } => {
                if track.video_id.starts_with("local:") {
                    return;
                }
                if !self.innertube.is_authenticated() {
                    if let Ok(mut s) = self.state.write() {
                        s.error_toast = Some("Connect your Zen account in Settings to add tracks.".into());
                    }
                    self.request_ui_repaint();
                    return;
                }
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                let track_title = track.title.clone();
                thread::spawn(move || {
                    let res = client.add_to_playlist(&playlist_id, &track.video_id);
                    let _ = tx.send(WorkerResult::AddedToPlaylist {
                        playlist_title,
                        track_title,
                        res,
                    });
                });
            }
            AppCommand::RemoveTrackFromPlaylist {
                playlist_id,
                video_id,
                set_video_id,
                track_title,
            } => {
                if !self.innertube.is_authenticated() {
                    if let Ok(mut s) = self.state.write() {
                        s.error_toast =
                            Some("Connect your Zen account in Settings to edit playlists.".into());
                    }
                    self.request_ui_repaint();
                    return;
                }
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                thread::spawn(move || {
                    let res = client.remove_from_playlist(&playlist_id, &video_id, &set_video_id);
                    let _ = tx.send(WorkerResult::RemovedFromPlaylist {
                        playlist_id,
                        video_id,
                        set_video_id,
                        track_title,
                        res,
                    });
                });
            }
            AppCommand::SaveQueueAsPlaylist { title, privacy } => {
                let trimmed = title.trim().to_string();
                if trimmed.is_empty() {
                    return;
                }
                if !self.innertube.is_authenticated() {
                    if let Ok(mut s) = self.state.write() {
                        s.error_toast = Some(
                            "Connect your Zen account in Settings to save playlists.".into(),
                        );
                    }
                    self.request_ui_repaint();
                    return;
                }
                let video_ids: Vec<String> = self
                    .state
                    .read()
                    .map(|s| {
                        let mut seen = HashSet::new();
                        s.queue
                            .iter()
                            .filter(|t| !t.video_id.starts_with("local:"))
                            .filter(|t| seen.insert(t.video_id.clone()))
                            .map(|t| t.video_id.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                if video_ids.is_empty() {
                    if let Ok(mut s) = self.state.write() {
                        s.error_toast = Some("Queue has no online tracks to save.".into());
                    }
                    self.request_ui_repaint();
                    return;
                }
                let count = video_ids.len();
                if let Ok(mut s) = self.state.write() {
                    s.status_toast = Some(format!(
                        "Saving {count} track(s) as playlist \"{trimmed}\"..."
                    ));
                }
                self.request_ui_repaint();
                let client = self.innertube.clone();
                let tx = self.worker_tx.clone();
                thread::spawn(move || {
                    let res = client
                        .create_playlist(&trimmed, "Saved from Vesper queue", &privacy)
                        .and_then(|pid| {
                            client.add_tracks_to_playlist(&pid, &video_ids)?;
                            Ok(pid)
                        });
                    let _ = tx.send(WorkerResult::QueueSavedAsPlaylist {
                        title: trimmed,
                        count,
                        res,
                    });
                });
            }
            AppCommand::DownloadTrack { track, format } => {
                if track.video_id.starts_with("local:") {
                    return;
                }
                let vid = track.video_id.clone();
                if let Ok(mut s) = self.state.write() {
                    if !s.downloading_ids.insert(vid.clone()) {
                        return;
                    }
                    s.status_toast = Some(format!(
                        "Downloading ({}) — {}...",
                        format.short_label(),
                        track.title
                    ));
                }
                self.request_ui_repaint();

                let cached_path = self.audio_cache.get_cached_path(&vid);
                let resolver = self.resolver.clone();
                let cookies_file = self.innertube.auth_snapshot().netscape_file;
                let tx = self.worker_tx.clone();

                thread::Builder::new()
                    .name(format!("vesper-dl-{vid}"))
                    .spawn(move || {
                        let res = if let Some(local) = cached_path {
                            download_track_to_disk(
                                &track,
                                &local.to_string_lossy(),
                                true,
                                None,
                                format,
                            )
                        } else {
                            match resolver.resolve(&vid, cookies_file.as_deref()) {
                                Ok(stream) => download_track_to_disk(
                                    &track,
                                    &stream.url,
                                    false,
                                    stream.user_agent.as_deref(),
                                    format,
                                ),
                                Err(e) => Err(e),
                            }
                        };
                        let _ = tx.send(WorkerResult::TrackDownloaded { video_id: vid, res });
                    })
                    .ok();
            }
            AppCommand::DownloadPlaylist {
                title,
                tracks,
                format,
            } => {
                let online_tracks: Vec<Track> = tracks
                    .into_iter()
                    .filter(|t| !t.video_id.starts_with("local:"))
                    .collect();
                if online_tracks.is_empty() {
                    return;
                }
                let total = online_tracks.len();
                if let Ok(mut s) = self.state.write() {
                    if s.bulk_download_progress.is_some() {
                        s.error_toast =
                            Some("A batch download is already in progress.".into());
                        self.request_ui_repaint();
                        return;
                    }
                    s.bulk_download_progress = Some((0, total, title.clone()));
                    s.status_toast = Some(format!(
                        "Downloading {total} tracks ({}) from \"{title}\"...",
                        format.short_label()
                    ));
                }
                self.request_ui_repaint();

                let audio_cache = self.audio_cache.clone();
                let resolver = self.resolver.clone();
                let cookies_file = self.innertube.auth_snapshot().netscape_file;
                let tx = self.worker_tx.clone();
                thread::Builder::new()
                    .name("vesper-bulk-dl".into())
                    .spawn(move || {
                        let mut done = 0usize;
                        let mut skipped = 0usize;
                        let mut failed = 0usize;
                        for track in online_tracks {
                            if expected_download_path(&track, format).exists() {
                                skipped += 1;
                                done += 1;
                                let _ = tx.send(WorkerResult::BulkDownloadProgress {
                                    done,
                                    total,
                                    skipped,
                                    failed,
                                    label: title.clone(),
                                    finished: false,
                                });
                                continue;
                            }
                            let res = if let Some(local) =
                                audio_cache.get_cached_path(&track.video_id)
                            {
                                download_track_to_disk(
                                    &track,
                                    &local.to_string_lossy(),
                                    true,
                                    None,
                                    format,
                                )
                            } else {
                                match resolver.resolve(&track.video_id, cookies_file.as_deref()) {
                                    Ok(stream) => download_track_to_disk(
                                        &track,
                                        &stream.url,
                                        false,
                                        stream.user_agent.as_deref(),
                                        format,
                                    ),
                                    Err(e) => Err(e),
                                }
                            };
                            if res.is_err() {
                                failed += 1;
                            }
                            done += 1;
                            let _ = tx.send(WorkerResult::BulkDownloadProgress {
                                done,
                                total,
                                skipped,
                                failed,
                                label: title.clone(),
                                finished: false,
                            });
                        }
                        let _ = tx.send(WorkerResult::BulkDownloadProgress {
                            done,
                            total,
                            skipped,
                            failed,
                            label: title,
                            finished: true,
                        });
                    })
                    .ok();
            }
            AppCommand::RefreshOfflineLibrary => {
                let (cnt, bytes) = self.audio_cache.stats();
                let cached = self.audio_cache.list_cached_tracks();
                let downloaded = list_downloaded_files();
                if let Ok(mut s) = self.state.write() {
                    s.audio_cache_count = cnt;
                    s.audio_cache_bytes = bytes;
                    s.cached_tracks = Arc::new(cached);
                    s.downloaded_files = Arc::new(downloaded);
                }
                self.request_ui_repaint();
            }
            AppCommand::PlayLocalFile(item) => {
                let track = item.to_local_track();
                if let Ok(mut s) = self.state.write() {
                    s.set_queue_for_play(track, None, None);
                }
                self.play_queue_index(0);
            }
            AppCommand::DeleteDownloadedFile(path) => {
                match delete_downloaded_file(&path) {
                    Ok(()) => {
                        let downloaded = list_downloaded_files();
                        if let Ok(mut s) = self.state.write() {
                            s.downloaded_files = Arc::new(downloaded);
                            s.status_toast = Some("Downloaded file deleted".into());
                        }
                    }
                    Err(e) => {
                        if let Ok(mut s) = self.state.write() {
                            s.error_toast = Some(e);
                        }
                    }
                }
                self.request_ui_repaint();
            }
            AppCommand::RemoveCachedTrack(video_id) => {
                self.audio_cache.remove_track(&video_id);
                let (cnt, bytes) = self.audio_cache.stats();
                let cached = self.audio_cache.list_cached_tracks();
                if let Ok(mut s) = self.state.write() {
                    s.audio_cache_count = cnt;
                    s.audio_cache_bytes = bytes;
                    s.cached_tracks = Arc::new(cached);
                    s.status_toast = Some("Track removed from cache".into());
                }
                self.request_ui_repaint();
            }
            AppCommand::SetEq {
                enabled,
                preset,
                bands_db,
            } => {
                self.audio.set_eq(enabled, bands_db);
                if let Ok(mut s) = self.state.write() {
                    s.config.eq_enabled = enabled;
                    s.config.eq_preset = preset;
                    s.config.eq_bands_db = bands_db;
                    save_config(&s.config);
                }
                self.request_ui_repaint();
            }
            AppCommand::ApplyEasyEffectsPreset(name) => {
                match apply_easyeffects_preset(&name) {
                    Ok(()) => {
                        if let Ok(mut s) = self.state.write() {
                            s.config.selected_easyeffects_preset = Some(name.clone());
                            s.status_toast = Some(format!("EasyEffects preset applied: {name}"));
                            save_config(&s.config);
                        }
                    }
                    Err(e) => {
                        if let Ok(mut s) = self.state.write() {
                            s.error_toast = Some(e);
                        }
                    }
                }
                self.request_ui_repaint();
            }
            AppCommand::StartTrackId => {
                let already = self
                    .state
                    .read()
                    .map(|s| s.track_id_listening)
                    .unwrap_or(false);
                if already {
                    return;
                }
                let avail = is_songrec_available();
                let mut bail_unavail = false;
                if let Ok(mut s) = self.state.write() {
                    s.track_id_available = avail;
                    if !avail {
                        s.error_toast = Some(
                            "Track recognizer not available (install songrec or uv)".into(),
                        );
                        bail_unavail = true;
                    } else {
                        s.track_id_listening = true;
                        s.track_id_result = None;
                        s.error_toast = None;
                        s.status_toast = Some("Listening to system audio (~6s)...".into());
                    }
                }
                self.request_ui_repaint();
                if bail_unavail {
                    return;
                }
                let tx = self.worker_tx.clone();
                thread::Builder::new()
                    .name("vesper-track-id".into())
                    .spawn(move || {
                        let res = recognize_system_audio();
                        let _ = tx.send(WorkerResult::TrackIdFinished(res));
                    })
                    .ok();
            }
            AppCommand::ClearTrackId => {
                if let Ok(mut s) = self.state.write() {
                    s.track_id_result = None;
                }
                self.request_ui_repaint();
            }
            AppCommand::LoadLyrics(video_id) => {
                self.spawn_lyrics_fetch(video_id, false);
            }
            AppCommand::RefreshLyrics(video_id) => {
                self.spawn_lyrics_fetch(video_id, true);
            }
            AppCommand::ReloadAuth {
                preferred_profile,
                manual_cookie,
            } => {
                let auth = load_best_cookies(
                    preferred_profile.as_deref(),
                    manual_cookie.as_deref(),
                );
                let label = auth.source_label.clone();
                let ok = auth.is_authenticated();
                self.innertube.update_auth(auth);
                self.innertube.set_page_id(None);
                if let Ok(mut s) = self.state.write() {
                    s.config.preferred_zen_profile = preferred_profile;
                    s.config.manual_cookie_header = manual_cookie;
                    s.config.selected_page_id = None;
                    s.active_page_id = None;
                    s.auth_label = label.clone();
                    s.is_authenticated = ok;
                    s.browser_profiles = discover_browser_profiles();
                    s.status_toast = Some(if ok {
                        format!("Account connected: {label}")
                    } else {
                        "Continuing in anonymous mode (no valid SAPISID found)".into()
                    });
                    save_config(&s.config);
                }
                if ok {
                    self.spawn_account_detect();
                } else {
                    self.handle_command(AppCommand::LoadHome);
                }
                self.request_ui_repaint();
            }
            AppCommand::SelectAccount(page_id) => {
                self.innertube.set_page_id(page_id.clone());
                clear_home_cache();
                if let Ok(mut s) = self.state.write() {
                    s.active_page_id = page_id.clone();
                    s.config.selected_page_id = page_id;
                    s.home_shelves = Arc::new(Vec::new());
                    s.library_playlists = Arc::new(Vec::new());
                    s.active_playlist = None;
                    s.status_toast =
                        Some("Switched YouTube channel, refreshing library...".into());
                    save_config(&s.config);
                }
                self.handle_command(AppCommand::LoadHome);
                self.handle_command(AppCommand::LoadLibrary);
                self.request_ui_repaint();
            }
            AppCommand::ClearAudioCache => {
                self.audio_cache.clear();
                let (cnt, bytes) = self.audio_cache.stats();
                if let Ok(mut s) = self.state.write() {
                    s.audio_cache_count = cnt;
                    s.audio_cache_bytes = bytes;
                    s.cached_tracks = Arc::new(Vec::new());
                    s.status_toast = Some("Local audio cache cleared.".into());
                }
                self.request_ui_repaint();
            }
            AppCommand::UpdateConfig(new_cfg) => {
                let max_bytes = new_cfg.audio_cache_max_mb * 1024 * 1024;
                if new_cfg.audio_cache_enabled && max_bytes > 0 {
                    self.audio_cache.evict_lru(max_bytes);
                }
                self.audio.set_eq(new_cfg.eq_enabled, new_cfg.eq_bands_db);
                let cur_loud = self
                    .active_stream
                    .as_ref()
                    .and_then(|a| a.loudness_db)
                    .or_else(|| {
                        self.state
                            .read()
                            .ok()
                            .and_then(|s| s.playback.current_track.as_ref().map(|t| t.video_id.clone()))
                            .and_then(|vid| self.audio_cache.get_loudness_db(&vid))
                    });
                self.audio
                    .set_loudness_gain(compute_loudness_gain(cur_loud, new_cfg.normalize_loudness));
                let (cnt, bytes) = self.audio_cache.stats();
                let cached = self.audio_cache.list_cached_tracks();
                if let Ok(mut s) = self.state.write() {
                    s.config = new_cfg.clone();
                    s.playback.shuffle = new_cfg.shuffle;
                    s.playback.repeat = new_cfg.repeat;
                    s.audio_cache_count = cnt;
                    s.audio_cache_bytes = bytes;
                    s.cached_tracks = Arc::new(cached);
                    save_config(&s.config);
                }
                self.sync_playback_outputs(None);
            }
            AppCommand::HideWindow => {
                self.handle_external(ExternalControl::HideWindow);
            }
            AppCommand::ShowToast(msg) => {
                if let Ok(mut s) = self.state.write() {
                    s.status_toast = Some(msg);
                }
                self.request_ui_repaint();
            }
            AppCommand::Quit => {}
        }
    }

    fn spawn_lyrics_fetch(&self, video_id: String, force: bool) {
        let track_meta = if let Ok(mut s) = self.state.write() {
            if !force
                && s.lyrics_video_id.as_deref() == Some(video_id.as_str())
                && (!s.lyrics.is_empty() || s.lyrics_loading)
            {
                return;
            }
            s.lyrics_video_id = Some(video_id.clone());
            s.lyrics = LyricsData::default();
            s.lyrics_loading = true;
            s.playback
                .current_track
                .as_ref()
                .filter(|t| t.video_id == video_id)
                .cloned()
                .or_else(|| s.queue.iter().find(|t| t.video_id == video_id).cloned())
        } else {
            return;
        };
        self.request_ui_repaint();
        let client = self.innertube.clone();
        let tx = self.worker_tx.clone();
        thread::spawn(move || {
            let res = fetch_lyrics_with_fallback(&client, track_meta.as_ref(), &video_id);
            let _ = tx.send(WorkerResult::Lyrics { video_id, res });
        });
    }

    fn spawn_account_detect(&self) {
        if let Ok(mut s) = self.state.write() {
            s.home_loading = true;
            s.library_loading = true;
        }
        self.request_ui_repaint();
        let client = self.innertube.clone();
        let tx = self.worker_tx.clone();
        thread::spawn(move || {
            let (accounts, selected_page_id) = client.detect_best_account();
            let _ = tx.send(WorkerResult::AccountsDetected {
                accounts,
                selected_page_id,
            });
        });
    }

    fn spawn_sponsorblock_fetch(&mut self, video_id: &str) {
        self.active_skip_video_id = Some(video_id.to_string());
        self.active_skip_segments.clear();
        self.skipped_segment_indices.clear();
        let enabled = self
            .state
            .read()
            .map(|s| s.config.sponsorblock_enabled)
            .unwrap_or(false);
        if !enabled || video_id.starts_with("local:") {
            return;
        }
        let sb = self.sponsorblock.clone();
        let vid = video_id.to_string();
        let tx = self.worker_tx.clone();
        thread::spawn(move || {
            let segments = sb.fetch_music_offtopic(&vid);
            let _ = tx.send(WorkerResult::SponsorSegments {
                video_id: vid,
                segments,
            });
        });
    }

    fn play_queue_index(&mut self, idx: usize) {
        self.play_queue_index_at(idx, 0.0);
    }

    fn play_queue_index_at(&mut self, idx: usize, start_secs: f64) {
        let start = start_secs.max(0.0);
        let (track, cache_enabled, norm_enabled) = if let Ok(mut s) = self.state.write() {
            if idx >= s.queue.len() {
                return;
            }
            s.queue_index = Some(idx);
            let mut t = s.queue[idx].clone();
            s.sync_track_rating(&mut t);
            let dur = t.duration_secs.unwrap_or(0) as f64;
            let clamped_start = if dur > 0.0 { start.min(dur) } else { start };
            s.playback.current_track = Some(t.clone());
            s.playback.status = PlaybackStatus::Loading;
            s.playback.position_secs = clamped_start;
            if dur > 0.0 || s.playback.duration_secs <= 0.0 {
                s.playback.duration_secs = dur;
            }
            s.playback.is_cached_playback = false;
            s.error_toast = None;
            self.update_can_nav_locked(&mut s);
            (t, s.config.audio_cache_enabled, s.config.normalize_loudness)
        } else {
            return;
        };

        self.audio.stop();
        self.has_active_audio = false;
        self.active_stream = None;
        self.listened_logged_vid = None;
        self.retry_state = None;
        self.spawn_sponsorblock_fetch(&track.video_id);

        // 0. Direct local downloaded audio file
        if let Some(local_file) = track.video_id.strip_prefix("local:") {
            self.play_req_seq += 1;
            self.active_audio_gen = self.audio.play_source(
                local_file.to_string(),
                true,
                start,
                None,
                1.0,
                None,
            );
            self.has_active_audio = true;
            if let Ok(mut s) = self.state.write() {
                s.playback.status = PlaybackStatus::Playing;
                s.playback.is_cached_playback = true;
            }
            self.sync_playback_outputs(if start > 0.0 { Some(start) } else { None });
            self.persist_session_state();
            return;
        }

        // 1. Instant offline/local playback (~15-20ms in-process decode) if already in LRU cache
        if cache_enabled {
            if let Some(local_path) = self.audio_cache.get_cached_path(&track.video_id) {
                let loud_db = self.audio_cache.get_loudness_db(&track.video_id);
                let loud_gain = compute_loudness_gain(loud_db, norm_enabled);
                self.play_req_seq += 1;
                self.active_audio_gen = self.audio.play_source(
                    local_path.to_string_lossy().into_owned(),
                    true,
                    start,
                    None,
                    loud_gain,
                    None,
                );
                self.has_active_audio = true;
                if let Ok(mut s) = self.state.write() {
                    s.playback.status = PlaybackStatus::Playing;
                    s.playback.is_cached_playback = true;
                }
                self.sync_playback_outputs(if start > 0.0 { Some(start) } else { None });
                self.audio_cache.record_meta(&track, loud_db);
                self.prefetch_upcoming_tracks();
                self.persist_session_state();
                return;
            }
        }

        // 2. Start resolution IMMEDIATELY before persisting session state to disk!
        self.start_resolve_and_play(track, start);
        self.sync_playback_outputs(None);
        self.prefetch_upcoming_tracks();
        self.persist_session_state();
    }

    fn start_resolve_and_play(&mut self, track: Track, start_secs: f64) {
        self.play_req_seq += 1;
        let req_id = self.play_req_seq;
        let resolver = self.resolver.clone();
        let cookies_file = self.innertube.auth_snapshot().netscape_file;
        let tx = self.worker_tx.clone();

        thread::spawn(move || {
            let res = resolver.resolve(&track.video_id, cookies_file.as_deref());
            let _ = tx.send(WorkerResult::StreamResolved {
                req_id,
                track,
                start_secs,
                res,
            });
        });
    }

    fn start_rotate_and_play(&mut self, track: Track, start_secs: f64) {
        self.play_req_seq += 1;
        let req_id = self.play_req_seq;
        let resolver = self.resolver.clone();
        let cookies_file = self.innertube.auth_snapshot().netscape_file;
        let tx = self.worker_tx.clone();

        thread::spawn(move || {
            let res = if resolver.ensure_verified_visitor(true) {
                resolver.resolve(&track.video_id, cookies_file.as_deref())
            } else {
                resolver.resolve_fallback(&track.video_id, cookies_file.as_deref())
            };
            let _ = tx.send(WorkerResult::StreamResolved {
                req_id,
                track,
                start_secs,
                res,
            });
        });
    }

    fn start_fallback_resolve_and_play(&mut self, track: Track, start_secs: f64) {
        self.play_req_seq += 1;
        let req_id = self.play_req_seq;
        let resolver = self.resolver.clone();
        let cookies_file = self.innertube.auth_snapshot().netscape_file;
        let tx = self.worker_tx.clone();

        thread::spawn(move || {
            let res = resolver.resolve_fallback(&track.video_id, cookies_file.as_deref());
            let _ = tx.send(WorkerResult::StreamResolved {
                req_id,
                track,
                start_secs,
                res,
            });
        });
    }

    fn prefetch_upcoming_tracks(&mut self) {
        let (next_track_for_cache, extra_vids, cache_enabled, max_mb) = self
            .state
            .read()
            .ok()
            .map(|s| {
                let next_track = s.forward_history.last().cloned().or_else(|| {
                    if s.queue.len() <= 1 {
                        return None;
                    }
                    let cur = s.queue_index.unwrap_or(0);
                    if cur + 1 < s.queue.len() {
                        s.queue.get(cur + 1).cloned()
                    } else if s.config.repeat == RepeatMode::All {
                        s.queue.first().cloned()
                    } else {
                        None
                    }
                });
                let mut extra = Vec::new();
                if let Some(idx) = s.queue_index {
                    for t in s.queue.iter().skip(idx + 1).take(2) {
                        if !t.video_id.starts_with("local:")
                            && !self.audio_cache.is_cached(&t.video_id)
                        {
                            extra.push(t.video_id.clone());
                        }
                    }
                }
                (
                    next_track,
                    extra,
                    s.config.audio_cache_enabled,
                    s.config.audio_cache_max_mb,
                )
            })
            .unwrap_or((None, Vec::new(), false, 0));

        let cookies_file = self.innertube.auth_snapshot().netscape_file;

        // Pre-resolve AND pre-cache the exact upcoming track (even in shuffle mode!)
        // so clicking Next / song transition plays locally in ~15-20ms!
        if let Some(nt) = next_track_for_cache {
            if !nt.video_id.starts_with("local:") && !self.audio_cache.is_cached(&nt.video_id) {
                let resolver = self.resolver.clone();
                let cf = cookies_file.clone();
                let cache = self.audio_cache.clone();
                let tx = self.worker_tx.clone();
                thread::Builder::new()
                    .name(format!("vesper-precache-{}", nt.video_id))
                    .spawn(move || {
                        if let Ok(stream) = resolver.resolve(&nt.video_id, cf.as_deref()) {
                            if cache_enabled && max_mb > 0 {
                                // Brief courtesy pause so current track's first bytes have full bandwidth
                                thread::sleep(Duration::from_millis(1200));
                                let cache_for_stats = cache.clone();
                                cache.download_in_background(
                                    nt,
                                    stream.url,
                                    stream.user_agent,
                                    stream.loudness_db,
                                    max_mb,
                                    move |vid, _path| {
                                        let (count, bytes) = cache_for_stats.stats();
                                        let cached_tracks = cache_for_stats.list_cached_tracks();
                                        let _ = tx.send(WorkerResult::AudioCached {
                                            video_id: vid,
                                            count,
                                            bytes,
                                            cached_tracks,
                                        });
                                    },
                                );
                            }
                        }
                    })
                    .ok();
            }
        }

        for vid in extra_vids {
            self.resolver.prefetch_async(vid, cookies_file.clone());
        }
    }

    fn spawn_radio_fetch(&self, seed_video_id: String) {
        if seed_video_id.starts_with("local:") {
            return;
        }
        let client = self.innertube.clone();
        let tx = self.worker_tx.clone();
        thread::spawn(move || {
            let res = client.fetch_radio(&seed_video_id, None);
            let _ = tx.send(WorkerResult::RadioAppended(res));
        });
    }

    fn advance_track(&mut self, from_eof: bool) {
        let decision = self
            .state
            .write()
            .map(|mut s| s.step_next(from_eof))
            .unwrap_or(NextStep::Stop);

        match decision {
            NextStep::PlayIndex(next_idx) => self.play_queue_index(next_idx),
            NextStep::FetchRadio(seed_vid) => {
                if let Ok(mut s) = self.state.write() {
                    s.status_toast = Some("Loading similar tracks (Radio)...".into());
                }
                self.spawn_radio_fetch(seed_vid);
                self.request_ui_repaint();
            }
            NextStep::Stop => {
                self.audio.stop();
                self.has_active_audio = false;
                if let Ok(mut s) = self.state.write() {
                    s.playback.status = PlaybackStatus::Stopped;
                    s.playback.position_secs = 0.0;
                }
                self.persist_session_state();
                self.sync_playback_outputs(None);
            }
        }
    }

    fn handle_worker_result(&mut self, res: WorkerResult) {
        match res {
            WorkerResult::AccountsDetected {
                accounts,
                selected_page_id,
            } => {
                let needs_initial_vault_sync = if let Ok(mut s) = self.state.write() {
                    s.accounts = accounts;
                    s.active_page_id = selected_page_id.clone();
                    if s.config.selected_page_id != selected_page_id {
                        s.config.selected_page_id = selected_page_id;
                        save_config(&s.config);
                    }
                    s.vault.liked.is_empty()
                } else {
                    false
                };
                self.handle_command(AppCommand::LoadHome);
                self.handle_command(AppCommand::LoadLibrary);
                if needs_initial_vault_sync {
                    self.handle_command(AppCommand::SyncVaultFromAccount);
                }
                self.request_ui_repaint();
            }
            WorkerResult::AudioCached {
                video_id,
                count,
                bytes,
                cached_tracks,
            } => {
                if let Ok(mut s) = self.state.write() {
                    s.audio_cache_count = count;
                    s.audio_cache_bytes = bytes;
                    s.cached_tracks = Arc::new(cached_tracks);
                    if s.playback
                        .current_track
                        .as_ref()
                        .map(|t| t.video_id == video_id)
                        .unwrap_or(false)
                    {
                        s.playback.is_cached_playback = true;
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::Home(r) => {
                let mut top_prefetch = Vec::new();
                if let Ok(mut s) = self.state.write() {
                    s.home_loading = false;
                    match r {
                        Ok(shelves) => {
                            let tracks: Vec<Track> = shelves
                                .iter()
                                .flat_map(|sh| sh.items.iter())
                                .filter_map(|it| match it {
                                    crate::models::ShelfItem::Track(t) => Some(t.clone()),
                                    _ => None,
                                })
                                .collect();
                            for t in tracks.iter().take(3) {
                                if !self.audio_cache.is_cached(&t.video_id) {
                                    top_prefetch.push(t.video_id.clone());
                                }
                            }
                            if self.audio_cache.backfill_meta(&tracks) {
                                s.cached_tracks = Arc::new(self.audio_cache.list_cached_tracks());
                            }
                            if !shelves.is_empty() {
                                save_home_cache(&shelves);
                            }
                            s.home_shelves = Arc::new(shelves);
                        }
                        Err(e) => s.error_toast = Some(e),
                    }
                }
                let cf = self.innertube.auth_snapshot().netscape_file;
                for vid in top_prefetch {
                    self.resolver.prefetch_async(vid, cf.clone());
                }
                self.request_ui_repaint();
            }
            WorkerResult::Library(r) => {
                if let Ok(mut s) = self.state.write() {
                    s.library_loading = false;
                    match r {
                        Ok(list) => s.library_playlists = Arc::new(list),
                        Err(e) => s.error_toast = Some(e),
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::Playlist(r) => {
                let mut top_prefetch = Vec::new();
                if let Ok(mut s) = self.state.write() {
                    s.playlist_loading = false;
                    match r {
                        Ok(detail) => {
                            let mut liked_batch = Vec::new();
                            let mut disliked_batch = Vec::new();
                            for t in &detail.tracks {
                                if detail.browse_id == "VLLM" || t.is_liked {
                                    liked_batch.push(t.clone());
                                } else if t.is_disliked {
                                    disliked_batch.push(t.clone());
                                }
                            }
                            for t in detail.tracks.iter().take(3) {
                                if !self.audio_cache.is_cached(&t.video_id) {
                                    top_prefetch.push(t.video_id.clone());
                                }
                            }
                            if !liked_batch.is_empty() || !disliked_batch.is_empty() {
                                let SharedAppState {
                                    ref mut vault,
                                    ref mut liked_ids,
                                    ref mut disliked_ids,
                                    ref mut config,
                                    ..
                                } = *s;
                                let (al, ad) = merge_synced_vault(
                                    Arc::make_mut(vault),
                                    liked_ids,
                                    disliked_ids,
                                    liked_batch,
                                    disliked_batch,
                                );
                                if al > 0 || ad > 0 {
                                    config.liked_ids_cache = liked_ids.clone();
                                    config.disliked_ids_cache = disliked_ids.clone();
                                    save_vault(vault);
                                    save_config(config);
                                }
                            }
                            if self.audio_cache.backfill_meta(&detail.tracks) {
                                s.cached_tracks = Arc::new(self.audio_cache.list_cached_tracks());
                            }
                            s.active_playlist = Some(Arc::new(detail));
                        }
                        Err(e) => s.error_toast = Some(e),
                    }
                }
                let cf = self.innertube.auth_snapshot().netscape_file;
                for vid in top_prefetch {
                    self.resolver.prefetch_async(vid, cf.clone());
                }
                self.request_ui_repaint();
            }
            WorkerResult::Artist(r) => {
                if let Ok(mut s) = self.state.write() {
                    s.artist_loading = false;
                    match r {
                        Ok(detail) => s.active_artist = Some(Arc::new(detail)),
                        Err(e) => s.error_toast = Some(e),
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::PlaylistMore { browse_id, res } => {
                if let Ok(mut s) = self.state.write() {
                    s.playlist_loading = false;
                    match res {
                        Ok((mut more, next_cont)) => {
                            if browse_id == "VLLM" {
                                for t in &mut more {
                                    t.is_liked = true;
                                    s.liked_ids.insert(t.video_id.clone());
                                }
                            }
                            if let Some(ref mut pl_arc) = s.active_playlist {
                                if pl_arc.browse_id == browse_id {
                                    let pl = Arc::make_mut(pl_arc);
                                    pl.tracks.extend(more);
                                    pl.continuation = next_cont;
                                }
                            }
                        }
                        Err(e) => s.error_toast = Some(e),
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::Search(r) => {
                if let Ok(mut s) = self.state.write() {
                    s.search_loading = false;
                    match r {
                        Ok(sr) => s.search_results = Some(Arc::new(sr)),
                        Err(e) => s.error_toast = Some(e),
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::StreamResolved {
                req_id,
                track,
                start_secs,
                res,
            } => {
                if req_id != self.play_req_seq {
                    return;
                }
                match res {
                    Ok(stream) => {
                        let (norm_enabled, cache_enabled, max_mb) = self
                            .state
                            .read()
                            .map(|s| {
                                (
                                    s.config.normalize_loudness,
                                    s.config.audio_cache_enabled,
                                    s.config.audio_cache_max_mb,
                                )
                            })
                            .unwrap_or((true, false, 0));
                        let loud_gain = compute_loudness_gain(stream.loudness_db, norm_enabled);
                        self.active_stream = Some(ActiveStreamMeta {
                            video_id: track.video_id.clone(),
                            url: stream.url.clone(),
                            user_agent: stream.user_agent.clone(),
                            loudness_db: stream.loudness_db,
                        });
                        // Tee live playback stream directly to disk cache (1 HTTP connection total!)
                        let tee_cache = if cache_enabled
                            && max_mb > 0
                            && start_secs <= 0.25
                            && !self.audio_cache.is_cached(&track.video_id)
                        {
                            Some(StreamCacheTarget {
                                video_id: track.video_id.clone(),
                                part_path: self
                                    .audio_cache
                                    .part_path_for(&track.video_id, self.play_req_seq),
                                loudness_db: stream.loudness_db,
                            })
                        } else {
                            None
                        };
                        let used_tee = tee_cache.is_some();
                        self.active_audio_gen = self.audio.play_source(
                            stream.url.clone(),
                            false,
                            start_secs,
                            stream.user_agent.clone(),
                            loud_gain,
                            tee_cache,
                        );
                        self.has_active_audio = true;
                        if let Ok(mut s) = self.state.write() {
                            s.playback.status = PlaybackStatus::Playing;
                            s.playback.position_secs = start_secs;
                            s.playback.is_cached_playback = false;
                            if let Some(d) = stream.duration_secs {
                                if d > 0.0 {
                                    s.playback.duration_secs = d;
                                }
                            }
                            s.error_toast = None;
                        }

                        self.sync_playback_outputs(if start_secs > 0.0 {
                            Some(start_secs)
                        } else {
                            None
                        });
                        self.persist_session_state();

                        // Only launch separate background cache download when mid-track seek bypassed tee
                        if !used_tee && cache_enabled && max_mb > 0 {
                            let tx = self.worker_tx.clone();
                            let cache_for_stats = self.audio_cache.clone();
                            self.audio_cache.download_in_background(
                                track,
                                stream.url,
                                stream.user_agent,
                                stream.loudness_db,
                                max_mb,
                                move |vid, _path| {
                                    let (count, bytes) = cache_for_stats.stats();
                                    let cached_tracks = cache_for_stats.list_cached_tracks();
                                    let _ = tx.send(WorkerResult::AudioCached {
                                        video_id: vid,
                                        count,
                                        bytes,
                                        cached_tracks,
                                    });
                                },
                            );
                        }
                    }
                    Err(e) => {
                        self.has_active_audio = false;
                        self.resolver.invalidate(&track.video_id);
                        if let Ok(mut s) = self.state.write() {
                            s.playback.status = PlaybackStatus::Stopped;
                            s.error_toast = Some(e);
                        }
                        self.persist_session_state();
                        self.sync_playback_outputs(None);
                    }
                }
            }
            WorkerResult::SponsorSegments { video_id, segments } => {
                if self.active_skip_video_id.as_deref() == Some(video_id.as_str()) {
                    self.active_skip_segments = segments;
                }
            }
            WorkerResult::RadioAppended(res) => {
                let mut auto_play_idx: Option<usize> = None;
                if let Ok(mut s) = self.state.write() {
                    match res {
                        Ok(radio_tracks) => {
                            let existing: HashSet<String> =
                                s.queue.iter().map(|t| t.video_id.clone()).collect();
                            let before_len = s.queue.len();
                            let mut skipped_seen = 0usize;
                            for t in radio_tracks {
                                if existing.contains(&t.video_id) {
                                    continue;
                                }
                                if s.is_hidden_by_discovery(&t.video_id) {
                                    skipped_seen += 1;
                                    continue;
                                }
                                s.queue.push(t);
                            }
                            let added = s.queue.len().saturating_sub(before_len);
                            if added > 0 {
                                if s.unshuffled_queue.is_some() {
                                    let tail: Vec<Track> = s.queue[before_len..].to_vec();
                                    if let Some(ref mut orig) = s.unshuffled_queue {
                                        orig.extend(tail);
                                    }
                                }
                                if s.config.shuffle && added > 1 {
                                    let mut rng = rand::thread_rng();
                                    s.queue[before_len..].shuffle(&mut rng);
                                }
                                s.status_toast = Some(if skipped_seen > 0 {
                                    format!(
                                        "Radio: +{added} fresh tracks ({skipped_seen} seen filtered)"
                                    )
                                } else {
                                    format!("Radio: +{added} tracks queued")
                                });
                                if s.playback.status == PlaybackStatus::Stopped {
                                    let incoming = s.queue[before_len].video_id.clone();
                                    s.record_current_to_history(Some(&incoming));
                                    auto_play_idx = Some(before_len);
                                }
                            }
                            s.refresh_can_nav();
                        }
                        Err(e) => s.error_toast = Some(format!("Failed to load radio: {e}")),
                    }
                }
                if let Some(i) = auto_play_idx {
                    self.play_queue_index(i);
                } else {
                    self.persist_session_state();
                    self.prefetch_upcoming_tracks();
                    self.sync_playback_outputs(None);
                }
            }
            WorkerResult::Lyrics { video_id, res } => {
                if let Ok(mut s) = self.state.write() {
                    if s.lyrics_video_id.as_deref() == Some(video_id.as_str()) {
                        s.lyrics_loading = false;
                        match res {
                            Ok(data) => s.lyrics = data,
                            Err(e) => s.error_toast = Some(e),
                        }
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::LikeResult {
                video_id,
                liked,
                res,
            } => {
                if let Ok(mut s) = self.state.write() {
                    match res {
                        Ok(()) => {
                            s.status_toast = Some(if liked {
                                "Liked (saved to Vault)".into()
                            } else {
                                "Like removed".into()
                            });
                            s.config.liked_ids_cache = s.liked_ids.clone();
                            s.config.disliked_ids_cache = s.disliked_ids.clone();
                            save_config(&s.config);
                        }
                        Err(e) => {
                            if liked {
                                s.liked_ids.remove(&video_id);
                            } else {
                                s.liked_ids.insert(video_id);
                            }
                            s.error_toast = Some(format!("Like error: {e}"));
                        }
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::DislikeResult {
                video_id,
                disliked,
                res,
            } => {
                if let Ok(mut s) = self.state.write() {
                    match res {
                        Ok(()) => {
                            s.status_toast = Some(if disliked {
                                "Disliked (moved to Vault)".into()
                            } else {
                                "Dislike removed".into()
                            });
                            s.config.liked_ids_cache = s.liked_ids.clone();
                            s.config.disliked_ids_cache = s.disliked_ids.clone();
                            save_config(&s.config);
                        }
                        Err(e) => {
                            if disliked {
                                s.disliked_ids.remove(&video_id);
                            } else {
                                s.disliked_ids.insert(video_id);
                            }
                            s.error_toast = Some(format!("Rating error: {e}"));
                        }
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::PlaylistCreated { title, res } => {
                match res {
                    Ok(_) => {
                        if let Ok(mut s) = self.state.write() {
                            s.status_toast = Some(format!("Playlist created: {title}"));
                        }
                        self.handle_command(AppCommand::LoadLibrary);
                    }
                    Err(e) => {
                        if let Ok(mut s) = self.state.write() {
                            s.error_toast = Some(format!("Failed to create playlist: {e}"));
                        }
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::AddedToPlaylist {
                playlist_title,
                track_title,
                res,
            } => {
                if let Ok(mut s) = self.state.write() {
                    match res {
                        Ok(()) => {
                            s.status_toast = Some(format!(
                                "Added \"{track_title}\" to {playlist_title}"
                            ));
                        }
                        Err(e) => s.error_toast = Some(format!("Failed to add to playlist: {e}")),
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::RemovedFromPlaylist {
                playlist_id,
                video_id,
                set_video_id,
                track_title,
                res,
            } => {
                if let Ok(mut s) = self.state.write() {
                    match res {
                        Ok(()) => {
                            if let Some(ref mut pl_arc) = s.active_playlist {
                                if pl_arc.browse_id == playlist_id {
                                    let pl = Arc::make_mut(pl_arc);
                                    pl.tracks.retain(|t| {
                                        !(t.video_id == video_id
                                            && t.set_video_id.as_deref()
                                                == Some(set_video_id.as_str()))
                                    });
                                }
                            }
                            s.status_toast =
                                Some(format!("Removed \"{track_title}\" from playlist"));
                        }
                        Err(e) => {
                            s.error_toast =
                                Some(format!("Failed to remove from playlist: {e}"));
                        }
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::QueueSavedAsPlaylist { title, count, res } => {
                match res {
                    Ok(_) => {
                        if let Ok(mut s) = self.state.write() {
                            s.status_toast =
                                Some(format!("Saved {count} tracks to playlist \"{title}\""));
                        }
                        self.handle_command(AppCommand::LoadLibrary);
                    }
                    Err(e) => {
                        if let Ok(mut s) = self.state.write() {
                            s.error_toast = Some(format!("Failed to save queue: {e}"));
                        }
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::TrackDownloaded { video_id, res } => {
                let downloaded = list_downloaded_files();
                if let Ok(mut s) = self.state.write() {
                    s.downloading_ids.remove(&video_id);
                    s.downloaded_files = Arc::new(downloaded);
                    match res {
                        Ok(item) => {
                            s.status_toast = Some(format!(
                                "Downloaded ({}) → ~/Downloads/Vesper/{}",
                                item.format,
                                item.path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("track")
                            ));
                        }
                        Err(e) => s.error_toast = Some(e),
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::BulkDownloadProgress {
                done,
                total,
                skipped,
                failed,
                label,
                finished,
            } => {
                let downloaded = list_downloaded_files();
                if let Ok(mut s) = self.state.write() {
                    s.downloaded_files = Arc::new(downloaded);
                    if finished {
                        s.bulk_download_progress = None;
                        let saved = done.saturating_sub(skipped + failed);
                        s.status_toast = Some(format!(
                            "Finished \"{label}\": {saved} downloaded, {skipped} already existed, {failed} failed"
                        ));
                    } else {
                        s.bulk_download_progress = Some((done, total, label.clone()));
                        s.status_toast =
                            Some(format!("Downloading \"{label}\" ({done}/{total})..."));
                    }
                }
                self.request_ui_repaint();
            }
            WorkerResult::TrackIdFinished(res) => {
                let notify_desktop = self.track_id_notify_desktop;
                self.track_id_notify_desktop = false;
                let mut desktop_msg: Option<(String, String, &'static str)> = None;
                let auto_search_query = if let Ok(mut s) = self.state.write() {
                    s.track_id_listening = false;
                    match res {
                        Ok(m) => {
                            let q = m.search_query();
                            let body = format!("{} — {}", m.title, m.artist);
                            s.status_toast = Some(format!("Track ID match: {body}"));
                            if notify_desktop {
                                desktop_msg = Some((
                                    "Vesper Track ID".into(),
                                    body,
                                    "audio-x-generic",
                                ));
                            }
                            s.track_id_result = Some(m);
                            Some(q)
                        }
                        Err(e) => {
                            if notify_desktop {
                                desktop_msg = Some((
                                    "Vesper Track ID — No Match".into(),
                                    e.clone(),
                                    "dialog-information",
                                ));
                            }
                            s.error_toast = Some(e);
                            None
                        }
                    }
                } else {
                    None
                };
                if let Some((title, body, icon)) = desktop_msg {
                    crate::system_audio::show_desktop_notification(&title, &body, icon);
                }
                if let Some(q) = auto_search_query {
                    self.handle_command(AppCommand::Search {
                        query: q,
                        filter: SearchFilter::Songs,
                    });
                }
                self.request_ui_repaint();
            }
            WorkerResult::VaultSynced(res) => {
                if let Ok(mut s) = self.state.write() {
                    s.vault_syncing = false;
                    match res {
                        Ok((liked, disliked)) => {
                            let SharedAppState {
                                ref mut vault,
                                ref mut liked_ids,
                                ref mut disliked_ids,
                                ref mut config,
                                ..
                            } = *s;
                            let (al, ad) = merge_synced_vault(
                                Arc::make_mut(vault),
                                liked_ids,
                                disliked_ids,
                                liked,
                                disliked,
                            );
                            config.liked_ids_cache = liked_ids.clone();
                            config.disliked_ids_cache = disliked_ids.clone();
                            save_vault(vault);
                            save_config(config);
                            s.status_toast = Some(format!(
                                "Vault synced: {} liked (+{al}), {} disliked (+{ad})",
                                s.vault.liked.len(),
                                s.vault.disliked.len(),
                            ));
                        }
                        Err(e) => s.error_toast = Some(format!("Vault sync failed: {e}")),
                    }
                }
                self.request_ui_repaint();
            }
        }
    }

    fn update_can_nav_locked(&self, s: &mut SharedAppState) {
        s.refresh_can_nav();
    }
}

fn extract_youtube_video_id(uri: &str) -> Option<String> {
    if let Some(idx) = uri.find("v=") {
        let rest = &uri[idx + 2..];
        let id: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if id.len() == 11 {
            return Some(id);
        }
    }
    if let Some(idx) = uri.find("youtu.be/") {
        let rest = &uri[idx + 9..];
        let id: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if id.len() == 11 {
            return Some(id);
        }
    }
    None
}

fn extract_youtube_playlist_id(uri: &str) -> Option<String> {
    let idx = uri.find("list=")?;
    let rest = &uri[idx + 5..];
    let id: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if id.len() >= 4 {
        Some(id)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(id: &str, dur: u64) -> Track {
        Track {
            video_id: id.into(),
            title: format!("Track {id}"),
            artist: "Artist".into(),
            album: String::new(),
            duration_text: "3:00".into(),
            duration_secs: Some(dur),
            thumbnail_url: None,
            is_liked: false,
            is_disliked: false,
            set_video_id: None,
            artist_browse_id: None,
            album_browse_id: None,
        }
    }

    #[test]
    fn test_apply_restored_session_paused_and_clamped() {
        let mut cfg = AppConfig::default();
        cfg.liked_ids_cache.insert("b".into());
        let mut state = SharedAppState::new(cfg, "test".into(), true);
        let cache = AudioCache::new();

        let session = PlaybackSessionState {
            queue: vec![sample_track("a", 180), sample_track("b", 200)],
            queue_index: Some(1),
            played_history: vec![sample_track("a", 180)],
            current_track: None,
            position_secs: 250.0,
            duration_secs: 200.0,
        };

        state.apply_restored_session(session, &cache);

        assert_eq!(state.queue.len(), 2);
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.played_history.len(), 1);
        assert_eq!(state.played_history[0].video_id, "a");
        assert_eq!(state.playback.status, PlaybackStatus::Paused);
        assert_eq!(state.playback.position_secs, 200.0);
        assert_eq!(state.playback.duration_secs, 200.0);
        assert!(state.playback.can_prev);
        let ct = state.playback.current_track.as_ref().expect("track restored");
        assert_eq!(ct.video_id, "b");
        assert!(ct.is_liked);

        let exported = state.to_session_state();
        assert_eq!(exported.queue_index, Some(1));
        assert_eq!(exported.position_secs, 200.0);
        assert_eq!(
            exported.current_track.as_ref().map(|t| t.video_id.as_str()),
            Some("b")
        );
    }

    #[test]
    fn test_move_queue_item_tracks_active_index() {
        let mut state = SharedAppState::new(AppConfig::default(), "test".into(), true);
        state.queue = vec![
            sample_track("a", 100),
            sample_track("b", 100),
            sample_track("c", 100),
            sample_track("d", 100),
        ];
        state.queue_index = Some(1);

        assert!(state.move_queue_item(1, 2));
        assert_eq!(state.queue_index, Some(2));
        assert_eq!(state.queue[2].video_id, "b");

        assert!(state.move_queue_item(0, 3));
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.queue[1].video_id, "b");

        assert!(state.move_queue_item(3, 0));
        assert_eq!(state.queue_index, Some(2));
        assert_eq!(state.queue[2].video_id, "b");

        assert!(!state.move_queue_item(2, 2));
        assert!(!state.move_queue_item(0, 99));
    }

    #[test]
    fn test_discovery_vault_hides_seen_tracks_only_when_enabled() {
        let mut state = SharedAppState::new(AppConfig::default(), "test".into(), true);
        let t = sample_track("seen1", 180);
        vault_upsert(&mut Arc::make_mut(&mut state.vault).liked, &t);

        assert!(!state.is_hidden_by_discovery("seen1")); // off by default
        state.config.discovery_mode = true;
        assert!(state.is_hidden_by_discovery("seen1"));
        assert!(!state.is_hidden_by_discovery("fresh2"));
    }

    #[test]
    fn test_state_store_reuses_arc_until_mutated() {
        let store = StateStore::new(SharedAppState::new(
            AppConfig::default(),
            "test".into(),
            true,
        ));
        let s1 = store.snapshot();
        let s2 = store.snapshot();
        assert!(Arc::ptr_eq(&s1, &s2));

        if let Ok(mut w) = store.write() {
            w.status_toast = Some("updated".into());
        }
        let s3 = store.snapshot();
        assert!(!Arc::ptr_eq(&s1, &s3));
        assert_eq!(s3.status_toast.as_deref(), Some("updated"));

        let s4 = store.snapshot();
        assert!(Arc::ptr_eq(&s3, &s4));
    }

    #[test]
    fn test_merge_synced_vault_dedups_and_updates_sets() {
        let mut vault = DiscoveryVault::default();
        let mut liked_ids = HashSet::new();
        let mut disliked_ids = HashSet::new();

        let (al, ad) = merge_synced_vault(
            &mut vault,
            &mut liked_ids,
            &mut disliked_ids,
            vec![sample_track("l1", 180), sample_track("l2", 200)],
            vec![sample_track("d1", 150), sample_track("l1", 180)],
        );
        assert_eq!(al, 2);
        assert_eq!(ad, 1); // l1 already liked, must not be duplicated into disliked
        assert_eq!(vault.liked.len(), 2);
        assert_eq!(vault.disliked.len(), 1);
        assert!(liked_ids.contains("l1") && liked_ids.contains("l2"));
        assert!(disliked_ids.contains("d1") && !disliked_ids.contains("l1"));

        // Re-running with same tracks adds 0 duplicates
        let (al2, ad2) = merge_synced_vault(
            &mut vault,
            &mut liked_ids,
            &mut disliked_ids,
            vec![sample_track("l1", 180)],
            vec![sample_track("d1", 150)],
        );
        assert_eq!((al2, ad2), (0, 0));
    }

    #[test]
    fn test_extract_youtube_uri_ids() {
        assert_eq!(
            extract_youtube_video_id("https://music.youtube.com/watch?v=khnokW3Mw24&feature=share"),
            Some("khnokW3Mw24".into())
        );
        assert_eq!(
            extract_youtube_video_id("https://youtu.be/XoFDZ1R36jQ?si=123"),
            Some("XoFDZ1R36jQ".into())
        );
        assert_eq!(
            extract_youtube_playlist_id("https://music.youtube.com/playlist?list=PL1234567890"),
            Some("PL1234567890".into())
        );
    }

    #[test]
    fn test_previous_and_next_follow_real_played_history_with_shuffle() {
        let mut state = SharedAppState::new(AppConfig::default(), "test".into(), true);
        let tracks: Vec<Track> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|id| sample_track(id, 180))
            .collect();
        let idx = state.set_queue_for_play(tracks[2].clone(), Some(tracks.clone()), Some(2));
        state.playback.current_track = Some(state.queue[idx].clone());
        assert_eq!(state.queue[idx].video_id, "c");

        // Turn shuffle ON: current track "c" stays at index 0, remaining 4 are shuffled
        state.config.shuffle = true;
        state.apply_shuffle_state(true);
        assert_eq!(state.queue_index, Some(0));
        assert_eq!(state.queue[0].video_id, "c");
        assert_eq!(state.queue.len(), 5);

        let second_id = state.queue[1].video_id.clone();
        let third_id = state.queue[2].video_id.clone();

        // Advance twice: c -> second -> third
        assert_eq!(state.step_next(false), NextStep::PlayIndex(1));
        state.playback.current_track = Some(state.queue[1].clone());
        assert_eq!(state.step_next(false), NextStep::PlayIndex(2));
        state.playback.current_track = Some(state.queue[2].clone());

        // Previous must return to `second_id`, then `c` — never an unrelated track!
        let prev1 = state.step_previous().expect("prev 1");
        assert_eq!(state.queue[prev1].video_id, second_id);
        state.playback.current_track = Some(state.queue[prev1].clone());

        let prev2 = state.step_previous().expect("prev 2");
        assert_eq!(state.queue[prev2].video_id, "c");
        state.playback.current_track = Some(state.queue[prev2].clone());

        // Next must walk forward through `forward_history`: second -> third
        let NextStep::PlayIndex(fwd1) = state.step_next(false) else {
            panic!("expected forward track 1");
        };
        assert_eq!(state.queue[fwd1].video_id, second_id);
        state.playback.current_track = Some(state.queue[fwd1].clone());

        let NextStep::PlayIndex(fwd2) = state.step_next(false) else {
            panic!("expected forward track 2");
        };
        assert_eq!(state.queue[fwd2].video_id, third_id);
        state.playback.current_track = Some(state.queue[fwd2].clone());

        // Turn shuffle OFF: restores original [a, b, c, d, e] order with queue_index on `third_id`
        state.config.shuffle = false;
        state.apply_shuffle_state(false);
        let ids: Vec<&str> = state.queue.iter().map(|t| t.video_id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b", "c", "d", "e"]);
        assert_eq!(
            state.queue[state.queue_index.unwrap()].video_id,
            third_id
        );
    }

    #[test]
    fn test_previous_after_queue_replacement_restores_prior_track() {
        let mut state = SharedAppState::new(AppConfig::default(), "test".into(), true);
        let a = sample_track("a", 180);
        let x = sample_track("x", 200);
        let idx_a = state.set_queue_for_play(a.clone(), None, None);
        state.playback.current_track = Some(state.queue[idx_a].clone());

        // Click completely different single track X (replaces queue with [X])
        let idx_x = state.set_queue_for_play(x.clone(), None, None);
        state.playback.current_track = Some(state.queue[idx_x].clone());
        assert_eq!(state.played_history.len(), 1);
        assert_eq!(state.played_history[0].video_id, "a");

        // Pressing Previous must return to A even though queue was replaced with [X]
        let prev = state.step_previous().expect("returns to A");
        assert_eq!(state.queue[prev].video_id, "a");
        state.playback.current_track = Some(state.queue[prev].clone());

        // Pressing Next returns right back to X
        let NextStep::PlayIndex(fwd) = state.step_next(false) else {
            panic!("expected return to X");
        };
        assert_eq!(state.queue[fwd].video_id, "x");
    }

    #[test]
    fn test_play_from_history_preserves_up_next() {
        let mut state = SharedAppState::new(AppConfig::default(), "test".into(), true);
        let list = vec![sample_track("a", 180), sample_track("b", 180), sample_track("c", 180)];
        state.set_queue_for_play(list[0].clone(), Some(list), Some(0));
        state.playback.current_track = Some(state.queue[0].clone());
        state.played_history.push(sample_track("old", 150));

        let idx = state.play_from_history(0).expect("plays old");
        assert_eq!(state.queue[idx].video_id, "old");
        // Upcoming tracks b and c are still in queue after `old`
        assert!(state.queue.iter().any(|t| t.video_id == "b"));
        assert!(state.queue.iter().any(|t| t.video_id == "c"));
    }

    #[test]
    fn test_deduplicate_queue_preserves_current_track_and_updates_index() {
        let mut state = SharedAppState::new(AppConfig::default(), "test".into(), true);
        state.queue = vec![
            sample_track("a", 180),
            sample_track("b", 180),
            sample_track("a", 180),
            sample_track("c", 180),
            sample_track("b", 180),
            sample_track("d", 180),
        ];
        // Current track is index 2 ("a") — must stay active even though "a" also appeared at 0
        state.queue_index = Some(2);
        let removed = state.deduplicate_queue();
        assert_eq!(removed, 2);
        let ids: Vec<&str> = state.queue.iter().map(|t| t.video_id.as_str()).collect();
        assert_eq!(ids, vec!["b", "a", "c", "d"]);
        assert_eq!(state.queue_index, Some(1));
        assert_eq!(state.queue[state.queue_index.unwrap()].video_id, "a");
    }

    #[test]
    fn test_sync_track_rating_preserves_and_clears_like_and_dislike() {
        let mut state = SharedAppState::new(AppConfig::default(), "test".into(), true);
        let mut track = sample_track("vid1", 180);
        track.is_liked = true;
        track.is_disliked = false;

        // Disliked set overrides stale queue flags when switching back to the track
        state.disliked_ids.insert("vid1".into());
        state.sync_track_rating(&mut track);
        assert!(!track.is_liked);
        assert!(track.is_disliked);

        // Removing dislike clears the flag instead of keeping stale true
        state.disliked_ids.remove("vid1");
        state.sync_track_rating(&mut track);
        assert!(!track.is_liked);
        assert!(!track.is_disliked);

        // Liked set restores is_liked
        state.liked_ids.insert("vid1".into());
        state.sync_track_rating(&mut track);
        assert!(track.is_liked);
        assert!(!track.is_disliked);
    }
}
