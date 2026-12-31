mod audio;
mod audio_cache;
mod config;
mod controller;
mod cookies;
mod covers;
#[cfg(feature = "offline-export")]
mod downloads;
#[cfg(not(feature = "offline-export"))]
mod downloads {
    use crate::models::{DownloadFormat, Track};
    use std::path::{Path, PathBuf};
    #[allow(dead_code)]
    #[derive(Debug, Clone)]
    pub struct DownloadedItem { pub path: PathBuf, pub title: String, pub artist: String, pub album: String, pub format: String, pub size_bytes: u64, pub video_id: Option<String>, pub thumbnail_url: Option<String>, pub downloaded_unix: u64 }
    impl DownloadedItem { pub fn to_local_track(&self) -> Track { Track { video_id: format!("local:{}", self.path.display()), title: self.title.clone(), artist: self.artist.clone(), album: self.album.clone(), duration_text: String::new(), duration_secs: None, thumbnail_url: self.thumbnail_url.clone(), is_liked: false, is_disliked: false, set_video_id: None, artist_browse_id: None, album_browse_id: None } } }
    pub fn downloads_dir() -> PathBuf { PathBuf::new() }
    pub fn delete_downloaded_file(_: &Path) -> Result<(), String> { Err("Offline export is disabled in this build".into()) }
    pub fn download_track_to_disk(_: &Track, _: &str, _: bool, _: Option<&str>, _: DownloadFormat) -> Result<DownloadedItem, String> { Err("Offline export is disabled in this build".into()) }
    pub fn expected_download_path(_: &Track, _: DownloadFormat) -> PathBuf { PathBuf::new() }
    pub fn list_downloaded_files() -> Vec<DownloadedItem> { Vec::new() }
}
mod fonts;
mod innertube;
mod lyrics;
mod models;
mod mpris;
mod resolver;
#[cfg(feature = "track-id")]
mod track_id;
#[cfg(not(feature = "track-id"))]
mod track_id {
    #[derive(Debug, Clone)]
    pub struct TrackIdMatch { pub title: String, pub artist: String, pub cover_url: Option<String> }
    impl TrackIdMatch { pub fn search_query(&self) -> String { format!("{} {}", self.artist, self.title) } }
    pub fn is_songrec_available() -> bool { false }
    pub fn recognize_system_audio() -> Result<TrackIdMatch, String> { Err("Track ID feature is not enabled in this build (rebuild with --features track-id)".into()) }
}
mod sponsorblock;
mod system_audio;
mod theme;
mod tray;
mod ui;

use eframe::egui;

fn print_cli_help() {
    println!(
        "Vesper — Native Rust YouTube Music client for KDE Plasma\n\
         \n\
         Usage:\n\
           vesper                     Launch Vesper (or raise running window)\n\
           vesper toggle              Show/hide running window (or launch if closed)\n\
           vesper play-pause          Toggle play/pause on running instance\n\
           vesper next | prev         Skip to next / previous track\n\
           vesper like                Like/unlike current track (+ KDE OSD)\n\
           vesper dislike             Dislike current track, vault & skip (+ KDE OSD)\n\
           vesper identify            Identify system audio (+ notification)\n\
           vesper status [--json]     Print current playback state\n\
           vesper open <url>          Open YouTube Music track/playlist URL in Vesper\n\
           vesper quit                Gracefully quit running Vesper instance\n\
           vesper --sync-vault        Sync liked/disliked tracks into Discovery Vault\n\
           vesper --smoke-test        Run headless auth, Home, resolve & decode check"
    );
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "-h" || a == "--help") {
        print_cli_help();
        return Ok(());
    }
    // CLI smoke-test mode for automated verification without spawning a GUI window
    if args.iter().any(|a| a == "--smoke-test") {
        run_smoke_test();
        return Ok(());
    }
    // CLI vault sync mode: pre-populates vault.json from YouTube Music liked songs & history dislikes
    if args.iter().any(|a| a == "--sync-vault") {
        run_sync_vault();
        return Ok(());
    }

    // Remote D-Bus CLI commands for KDE global shortcuts & Plasma 6 widget
    if let Some(cmd) = args.first().map(|s| s.as_str()) {
        match cmd {
            "toggle" => {
                // If already running, toggle visibility and exit; otherwise launch GUI below!
                if mpris::call_remote_command("toggle", None).is_ok() {
                    return Ok(());
                }
            }
            "status" => {
                let want_json = args.iter().any(|a| a == "--json");
                match mpris::call_remote_command("status", None) {
                    Ok(Some(raw)) => {
                        if want_json {
                            println!("{raw}");
                        } else if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                            let st = v.get("status").and_then(|x| x.as_str()).unwrap_or("Stopped");
                            let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("");
                            let artist = v.get("artist").and_then(|x| x.as_str()).unwrap_or("");
                            if title.is_empty() {
                                println!("{st}");
                            } else {
                                println!("{st}: {title} — {artist}");
                            }
                        } else {
                            println!("{raw}");
                        }
                    }
                    _ => {
                        if want_json {
                            println!(r#"{{"running":false,"status":"Stopped","title":"","artist":"","album":"","video_id":"","is_liked":false,"is_disliked":false,"art_url":"","position_secs":0,"duration_secs":0,"can_next":false,"can_prev":false}}"#);
                        } else {
                            println!("Not running");
                        }
                    }
                }
                return Ok(());
            }
            "like" | "dislike" | "identify" | "track-id" | "shazam" | "play-pause" | "playpause" | "next" | "prev"
            | "previous" | "show" | "raise" | "open" | "quit" => {
                let arg = args.get(1).map(|s| s.as_str());
                match mpris::call_remote_command(cmd, arg) {
                    Ok(Some(msg)) => println!("{msg}"),
                    Ok(None) => {}
                    Err(e) => {
                        eprintln!("{e}");
                        if matches!(cmd, "like" | "dislike" | "identify" | "track-id" | "shazam") {
                            system_audio::show_kde_osd(
                                "audio-volume-muted",
                                "Vesper is not running",
                            );
                            std::thread::sleep(std::time::Duration::from_millis(120));
                        }
                        std::process::exit(1);
                    }
                }
                return Ok(());
            }
            url if url.starts_with("http://")
                || url.starts_with("https://")
                || url.starts_with("vesper://") =>
            {
                let target = normalize_incoming_uri(url);
                if mpris::call_remote_command("open", Some(&target)).is_ok() {
                    return Ok(());
                }
                // Not running yet: acquire single-instance lock before launching GUI
                let Some(_instance_lock) = acquire_instance_lock() else {
                    for _ in 0..8 {
                        std::thread::sleep(std::time::Duration::from_millis(120));
                        if mpris::call_remote_command("open", Some(&target)).is_ok() {
                            return Ok(());
                        }
                    }
                    return Ok(());
                };
                return launch_gui(Some(target));
            }
            _ => {}
        }
    }

    // Single-instance D-Bus check first
    if mpris::try_raise_existing_instance() {
        return Ok(());
    }

    // Kernel-enforced flock guard prevents duplicate GUI/tray instances during rapid toggles or D-Bus races
    let Some(_instance_lock) = acquire_instance_lock() else {
        let is_toggle = args.first().map(|s| s.as_str()) == Some("toggle");
        for _ in 0..8 {
            std::thread::sleep(std::time::Duration::from_millis(120));
            if is_toggle {
                if mpris::call_remote_command("toggle", None).is_ok() {
                    return Ok(());
                }
            } else if mpris::try_raise_existing_instance() {
                return Ok(());
            }
        }
        return Ok(());
    };

    launch_gui(None)
}

fn instance_lock_path() -> std::path::PathBuf {
    if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") {
        let p = std::path::PathBuf::from(rt);
        if p.is_dir() {
            return p.join("vesper.lock");
        }
    }
    config::cache_dir().join("vesper.lock")
}

/// Acquires an exclusive non-blocking advisory lock (`flock`).
/// Returns `Some(File)` if this process is the sole Vesper instance (keep handle alive until exit),
/// or `None` if another Vesper GUI process already holds the lock.
fn acquire_instance_lock() -> Option<std::fs::File> {
    use std::os::unix::io::AsRawFd;

    let path = instance_lock_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .ok()?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        Some(file)
    } else {
        None
    }
}

fn launch_gui(initial_uri: Option<String>) -> eframe::Result<()> {
    let (rgba, w, h) = tray::build_window_icon_rgba();
    let icon = egui::IconData {
        rgba,
        width: w,
        height: h,
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Vesper — YouTube Music")
            .with_app_id("vesper")
            .with_inner_size([1160.0, 740.0])
            .with_min_inner_size([860.0, 560.0])
            .with_icon(icon),
        // Avoid Wayland + NVIDIA EGL swap-interval(1) deadlock when minimized or on another
        // virtual desktop, where KWin withholds wl_surface.frame callbacks and eglSwapBuffers
        // blocks the main event loop (triggering KWin "not responding" dialogs).
        // egui/eframe is reactive, so vsync=false does not busy-spin.
        vsync: false,
        ..Default::default()
    };

    eframe::run_native(
        "Vesper",
        options,
        Box::new(move |cc| Ok(Box::new(ui::VesperApp::new(cc, initial_uri)))),
    )
}

/// Decodes `vesper://open?url=https%3A%2F%2F...` or `vesper://watch?v=...` into a standard URL.
fn normalize_incoming_uri(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("vesper://") {
        if let Some(q_idx) = rest.find("url=") {
            let encoded = &rest[q_idx + 4..];
            let encoded = encoded.split('&').next().unwrap_or(encoded);
            return percent_decode_simple(encoded);
        }
        return format!("https://music.youtube.com/{}", rest.trim_start_matches('/'));
    }
    trimmed.to_string()
}

fn percent_decode_simple(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn run_sync_vault() {
    let mut cfg = config::load_config();
    let auth = cookies::load_best_cookies(
        cfg.preferred_zen_profile.as_deref(),
        cfg.manual_cookie_header.as_deref(),
    );
    if !auth.is_authenticated() {
        eprintln!("Vault sync error: no valid Zen YouTube Music session found.");
        std::process::exit(1);
    }
    let client = innertube::InnerTubeClient::new(
        auth,
        cfg.selected_page_id.clone(),
        cfg.language.clone(),
        cfg.country.clone(),
    );
    let (_, best_pid) = client.detect_best_account();
    if cfg.selected_page_id != best_pid {
        cfg.selected_page_id = best_pid;
    }
    let liked = match client.fetch_all_liked_tracks(25) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("Failed to fetch liked tracks: {e}");
            std::process::exit(1);
        }
    };
    let disliked = client.fetch_history_disliked_tracks(12).unwrap_or_default();

    let mut vault = config::load_vault();
    let mut liked_ids = cfg.liked_ids_cache.clone();
    let mut disliked_ids = cfg.disliked_ids_cache.clone();
    let (al, ad) = controller::merge_synced_vault(
        &mut vault,
        &mut liked_ids,
        &mut disliked_ids,
        liked,
        disliked,
    );
    cfg.liked_ids_cache = liked_ids;
    cfg.disliked_ids_cache = disliked_ids;
    config::save_vault(&vault);
    config::save_config(&cfg);
    println!(
        "Vault synced: {} liked (+{}), {} disliked (+{})",
        vault.liked.len(),
        al,
        vault.disliked.len(),
        ad
    );
}

fn run_smoke_test() {
    let cfg = config::load_config();
    let profiles = cookies::discover_browser_profiles();
    println!("Discovered browser profiles: {}", profiles.len());
    for p in &profiles {
        println!("  - {}", p.label);
    }

    let auth = cookies::load_best_cookies(
        cfg.preferred_zen_profile.as_deref(),
        cfg.manual_cookie_header.as_deref(),
    );
    println!(
        "Auth status: authenticated={} source=\"{}\"",
        auth.is_authenticated(),
        auth.source_label
    );

    let client = innertube::InnerTubeClient::new(
        auth.clone(),
        cfg.selected_page_id.clone(),
        cfg.language,
        cfg.country,
    );

    if client.is_authenticated() {
        let (accounts, best_pid) = client.detect_best_account();
        println!(
            "Accounts discovered: {} (selected_brand={})",
            accounts.len(),
            best_pid.is_some()
        );
    }

    match client.fetch_home(&cfg.blocked_shelf_titles, cfg.clean_home_shelves) {
        Ok(shelves) => {
            println!("Home shelves (cleaned): {}", shelves.len());
            for s in shelves.iter().take(5) {
                println!("  * {} ({} items)", s.title, s.items.len());
            }
        }
        Err(e) => eprintln!("Home error: {e}"),
    }

    if client.is_authenticated() {
        match client.fetch_library_playlists() {
            Ok(pls) => println!("Library playlists: {}", pls.len()),
            Err(e) => eprintln!("Library error: {e}"),
        }
        match client.fetch_liked_songs() {
            Ok(liked) => println!("Liked songs loaded: {} (has_more={})", liked.tracks.len(), liked.continuation.is_some()),
            Err(e) => eprintln!("Liked songs error: {e}"),
        }
    }

    match client.search("Daft Punk Instant Crush", models::SearchFilter::Songs) {
        Ok(sr) => {
            println!("Search tracks: {}", sr.tracks.len());
            if let Some(first) = sr.tracks.first() {
                println!(
                    "  Top hit: {} — {} [{}] ({})",
                    first.title, first.artist, first.video_id, first.duration_text
                );
                let resolver = resolver::StreamResolver::new();
                let prewarm_ok = resolver.ensure_verified_visitor(false);
                println!("  Resolver prewarm verified_visitor={prewarm_ok}");
                let t_res = std::time::Instant::now();
                match resolver.resolve(&first.video_id, auth.netscape_file.as_deref()) {
                    Ok(stream) => {
                        println!(
                            "  Stream resolved OK in {}ms (dur={:?}s, loudness={:?}dB, url_host={})",
                            t_res.elapsed().as_millis(),
                            stream.duration_secs,
                            stream.loudness_db,
                            stream
                                .url
                                .split('/')
                                .nth(2)
                                .unwrap_or("unknown")
                        );
                        match audio::verify_native_decode_url(&stream.url) {
                            Ok((frames, ms)) => {
                                println!(
                                    "  Native symphonia+libopus decode OK ({frames} stereo frames in {ms}ms)"
                                );
                            }
                            Err(e) => {
                                eprintln!("  Native decode FAILED: {e}");
                                std::process::exit(1);
                            }
                        }
                    }
                    Err(e) => {
                        eprintln!("  Stream resolve error: {e}");
                        std::process::exit(1);
                    }
                }
            }
        }
        Err(e) => eprintln!("Search error: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_incoming_vesper_uri() {
        assert_eq!(
            normalize_incoming_uri(
                "vesper://open?url=https%3A%2F%2Fmusic.youtube.com%2Fwatch%3Fv%3DkhnokW3Mw24"
            ),
            "https://music.youtube.com/watch?v=khnokW3Mw24"
        );
        assert_eq!(
            normalize_incoming_uri("vesper://watch?v=XoFDZ1R36jQ"),
            "https://music.youtube.com/watch?v=XoFDZ1R36jQ"
        );
        assert_eq!(
            normalize_incoming_uri("https://youtu.be/XoFDZ1R36jQ"),
            "https://youtu.be/XoFDZ1R36jQ"
        );
    }
}
