use crate::covers::{cached_cover_file_uri, upgrade_thumbnail_url};
use crate::models::{PlaybackSnapshot, PlaybackStatus, RepeatMode};
use crossbeam_channel::Sender;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use tokio::sync::mpsc;
use zbus::connection::Builder;
use zbus::interface;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

pub const BUS_NAME: &str = "org.mpris.MediaPlayer2.vesper";
pub const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
pub const CONTROL_PATH: &str = "/dev/ardaaras/Vesper";
pub const CONTROL_IFACE: &str = "dev.ardaaras.Vesper";

#[derive(Debug, Clone)]
pub enum ExternalControl {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    SeekOffset(f64),
    SetPosition(f64),
    SetVolume(f32),
    SetShuffle(bool),
    SetLoopStatus(RepeatMode),
    ShowWindow,
    HideWindow,
    ToggleWindow,
    LikeCurrent,
    DislikeCurrent,
    StartTrackId,
    OpenUri(String),
    SinkDisconnectedToSpeaker,
    ActiveSinkChanged(String),
    Quit,
}

#[derive(Debug, Clone)]
pub enum MprisEvent {
    StateChanged,
    Seeked(f64),
    UpdateTray {
        now_playing: String,
        is_playing: bool,
    },
}

struct MediaPlayer2Root {
    control_tx: Sender<ExternalControl>,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl MediaPlayer2Root {
    fn raise(&self) {
        let _ = self.control_tx.send(ExternalControl::ShowWindow);
    }

    fn quit(&self) {
        let _ = self.control_tx.send(ExternalControl::Quit);
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &'static str {
        "Vesper"
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &'static str {
        "vesper"
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["https".into(), "http".into()]
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        vec!["audio/webm".into(), "audio/mp4".into(), "audio/mpeg".into()]
    }
}

struct MediaPlayer2Player {
    state: Arc<RwLock<PlaybackSnapshot>>,
    control_tx: Sender<ExternalControl>,
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl MediaPlayer2Player {
    fn next(&self) {
        let _ = self.control_tx.send(ExternalControl::Next);
    }

    fn previous(&self) {
        let _ = self.control_tx.send(ExternalControl::Previous);
    }

    fn pause(&self) {
        let _ = self.control_tx.send(ExternalControl::Pause);
    }

    fn play_pause(&self) {
        let _ = self.control_tx.send(ExternalControl::PlayPause);
    }

    fn stop(&self) {
        let _ = self.control_tx.send(ExternalControl::Stop);
    }

    fn play(&self) {
        let _ = self.control_tx.send(ExternalControl::Play);
    }

    fn seek(&self, offset: i64) {
        let secs = offset as f64 / 1_000_000.0;
        let _ = self.control_tx.send(ExternalControl::SeekOffset(secs));
    }

    fn set_position(&self, _track_id: OwnedObjectPath, position: i64) {
        let secs = (position.max(0) as f64) / 1_000_000.0;
        let _ = self.control_tx.send(ExternalControl::SetPosition(secs));
    }

    fn open_uri(&self, uri: String) {
        if !uri.trim().is_empty() {
            let _ = self.control_tx.send(ExternalControl::OpenUri(uri));
        }
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> String {
        let snap = self.state.read().map(|g| g.clone()).unwrap_or_default();
        match snap.status {
            PlaybackStatus::Playing | PlaybackStatus::Loading => "Playing".into(),
            PlaybackStatus::Paused => "Paused".into(),
            PlaybackStatus::Stopped => "Stopped".into(),
        }
    }

    #[zbus(property)]
    fn loop_status(&self) -> String {
        let rep = self
            .state
            .read()
            .map(|g| g.repeat)
            .unwrap_or(RepeatMode::Off);
        match rep {
            RepeatMode::Off => "None".into(),
            RepeatMode::One => "Track".into(),
            RepeatMode::All => "Playlist".into(),
        }
    }

    #[zbus(property)]
    fn set_loop_status(&self, status: String) {
        let mode = match status.as_str() {
            "Track" => RepeatMode::One,
            "Playlist" => RepeatMode::All,
            _ => RepeatMode::Off,
        };
        let _ = self.control_tx.send(ExternalControl::SetLoopStatus(mode));
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.state.read().map(|g| g.shuffle).unwrap_or(false)
    }

    #[zbus(property)]
    fn set_shuffle(&self, value: bool) {
        let _ = self.control_tx.send(ExternalControl::SetShuffle(value));
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn set_rate(&self, _rate: f64) {}

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let snap = self.state.read().map(|g| g.clone()).unwrap_or_default();
        build_metadata(&snap)
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        let snap = self.state.read().map(|g| g.clone()).unwrap_or_default();
        if snap.muted {
            0.0
        } else {
            snap.volume as f64
        }
    }

    #[zbus(property)]
    fn set_volume(&self, volume: f64) {
        let v = volume.clamp(0.0, 1.0) as f32;
        let _ = self.control_tx.send(ExternalControl::SetVolume(v));
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        let snap = self.state.read().map(|g| g.clone()).unwrap_or_default();
        (snap.position_secs.max(0.0) * 1_000_000.0) as i64
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.state.read().map(|g| g.can_next).unwrap_or(false)
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.state.read().map(|g| g.can_prev).unwrap_or(false)
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.state
            .read()
            .map(|g| g.current_track.is_some())
            .unwrap_or(false)
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

/// Custom D-Bus control interface (`dev.ardaaras.Vesper` at `/dev/ardaaras/Vesper`)
/// powering global KDE shortcuts, CLI control (`vesper like/dislike/identify/toggle/status`),
/// and the Plasma 6 top-panel mini widget.
struct VesperControl {
    state: Arc<RwLock<PlaybackSnapshot>>,
    control_tx: Sender<ExternalControl>,
}

#[interface(name = "dev.ardaaras.Vesper")]
impl VesperControl {
    fn toggle_window(&self) {
        let _ = self.control_tx.send(ExternalControl::ToggleWindow);
    }

    fn show_window(&self) {
        let _ = self.control_tx.send(ExternalControl::ShowWindow);
    }

    fn play_pause(&self) {
        let _ = self.control_tx.send(ExternalControl::PlayPause);
    }

    fn next(&self) {
        let _ = self.control_tx.send(ExternalControl::Next);
    }

    fn previous(&self) {
        let _ = self.control_tx.send(ExternalControl::Previous);
    }

    fn like_current(&self) -> String {
        let _ = self.control_tx.send(ExternalControl::LikeCurrent);
        self.state
            .read()
            .ok()
            .and_then(|s| s.current_track.as_ref().map(|t| t.title.clone()))
            .unwrap_or_default()
    }

    fn dislike_current(&self) -> String {
        let _ = self.control_tx.send(ExternalControl::DislikeCurrent);
        self.state
            .read()
            .ok()
            .and_then(|s| s.current_track.as_ref().map(|t| t.title.clone()))
            .unwrap_or_default()
    }

    fn identify_track(&self) {
        let _ = self.control_tx.send(ExternalControl::StartTrackId);
    }

    fn open_uri(&self, uri: String) {
        if !uri.trim().is_empty() {
            let _ = self.control_tx.send(ExternalControl::OpenUri(uri));
        }
    }

    fn get_state_json(&self) -> String {
        let snap = self.state.read().map(|g| g.clone()).unwrap_or_default();
        let status = match snap.status {
            PlaybackStatus::Playing => "Playing",
            PlaybackStatus::Loading => "Loading",
            PlaybackStatus::Paused => "Paused",
            PlaybackStatus::Stopped => "Stopped",
        };
        let art_url = snap
            .current_track
            .as_ref()
            .and_then(|t| t.thumbnail_url.as_deref())
            .map(|u| cached_cover_file_uri(u).unwrap_or_else(|| upgrade_thumbnail_url(u)))
            .unwrap_or_default();

        serde_json::json!({
            "running": true,
            "status": status,
            "video_id": snap.current_track.as_ref().map(|t| t.video_id.as_str()).unwrap_or(""),
            "title": snap.current_track.as_ref().map(|t| t.title.as_str()).unwrap_or(""),
            "artist": snap.current_track.as_ref().map(|t| t.artist.as_str()).unwrap_or(""),
            "album": snap.current_track.as_ref().map(|t| t.album.as_str()).unwrap_or(""),
            "is_liked": snap.current_track.as_ref().map(|t| t.is_liked).unwrap_or(false),
            "is_disliked": snap.current_track.as_ref().map(|t| t.is_disliked).unwrap_or(false),
            "art_url": art_url,
            "position_secs": snap.position_secs,
            "duration_secs": snap.duration_secs,
            "can_next": snap.can_next,
            "can_prev": snap.can_prev,
        })
        .to_string()
    }
}

fn build_metadata(snap: &PlaybackSnapshot) -> HashMap<String, OwnedValue> {
    let mut map: HashMap<String, OwnedValue> = HashMap::new();
    let Some(ref track) = snap.current_track else {
        return map;
    };

    let clean_id: String = track
        .video_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if let Ok(path) = ObjectPath::try_from(format!("/dev/ardaaras/vesper/track/{clean_id}")) {
        if let Ok(ov) = OwnedValue::try_from(Value::ObjectPath(path)) {
            map.insert("mpris:trackid".into(), ov);
        }
    }

    let dur = if snap.duration_secs > 0.0 {
        snap.duration_secs
    } else {
        track.duration_secs.unwrap_or(0) as f64
    };
    if dur > 0.0 {
        map.insert(
            "mpris:length".into(),
            OwnedValue::from((dur * 1_000_000.0) as i64),
        );
    }

    if let Some(ref art) = track.thumbnail_url {
        let resolved_art =
            cached_cover_file_uri(art).unwrap_or_else(|| upgrade_thumbnail_url(art));
        if let Ok(ov) = OwnedValue::try_from(Value::from(resolved_art.as_str())) {
            map.insert("mpris:artUrl".into(), ov);
        }
    }

    if let Ok(ov) = OwnedValue::try_from(Value::from(track.title.as_str())) {
        map.insert("xesam:title".into(), ov);
    }
    let artists: Vec<String> = if track.artist.is_empty() {
        vec!["YouTube Music".into()]
    } else {
        vec![track.artist.clone()]
    };
    if let Ok(ov) = OwnedValue::try_from(Value::from(artists)) {
        map.insert("xesam:artist".into(), ov);
    }
    if !track.album.is_empty() {
        if let Ok(ov) = OwnedValue::try_from(Value::from(track.album.as_str())) {
            map.insert("xesam:album".into(), ov);
        }
    }
    if track.is_liked {
        map.insert("xesam:userRating".into(), OwnedValue::from(1.0_f64));
    } else if track.is_disliked {
        map.insert("xesam:userRating".into(), OwnedValue::from(0.0_f64));
    }
    map
}

/// Single-instance check: if an existing Vesper instance owns `org.mpris.MediaPlayer2.vesper`,
/// ask it to raise/unhide its window via D-Bus and return `true` so the new process can exit cleanly.
pub fn try_raise_existing_instance() -> bool {
    let Ok(conn) = zbus::blocking::Connection::session() else {
        return false;
    };
    let ok = conn
        .call_method(
            Some(BUS_NAME),
            MPRIS_PATH,
            Some("org.mpris.MediaPlayer2"),
            "Raise",
            &(),
        )
        .is_ok();
    if ok {
        let _ = crate::system_audio::control_kwin_window(
            crate::system_audio::KWinWindowAction::ShowAndRaise,
        );
    }
    ok
}

/// Invokes a remote command on a running Vesper instance via D-Bus.
/// Returns `Ok(Some(output))` when handled, `Ok(None)` if no output, or `Err` if Vesper isn't running.
pub fn call_remote_command(cmd: &str, arg: Option<&str>) -> Result<Option<String>, String> {
    let conn = zbus::blocking::Connection::session()
        .map_err(|e| format!("D-Bus session error: {e}"))?;

    match cmd {
        "toggle" => {
            conn.call_method(Some(BUS_NAME), CONTROL_PATH, Some(CONTROL_IFACE), "ToggleWindow", &())
                .map_err(|_| "Vesper is not running".to_string())?;
            Ok(None)
        }
        "show" | "raise" => {
            conn.call_method(Some(BUS_NAME), CONTROL_PATH, Some(CONTROL_IFACE), "ShowWindow", &())
                .map_err(|_| "Vesper is not running".to_string())?;
            Ok(None)
        }
        "quit" => {
            conn.call_method(
                Some(BUS_NAME),
                MPRIS_PATH,
                Some("org.mpris.MediaPlayer2"),
                "Quit",
                &(),
            )
            .map_err(|_| "Vesper is not running".to_string())?;
            Ok(None)
        }
        "play-pause" | "playpause" => {
            conn.call_method(Some(BUS_NAME), CONTROL_PATH, Some(CONTROL_IFACE), "PlayPause", &())
                .map_err(|_| "Vesper is not running".to_string())?;
            Ok(None)
        }
        "next" => {
            conn.call_method(Some(BUS_NAME), CONTROL_PATH, Some(CONTROL_IFACE), "Next", &())
                .map_err(|_| "Vesper is not running".to_string())?;
            Ok(None)
        }
        "prev" | "previous" => {
            conn.call_method(Some(BUS_NAME), CONTROL_PATH, Some(CONTROL_IFACE), "Previous", &())
                .map_err(|_| "Vesper is not running".to_string())?;
            Ok(None)
        }
        "like" => {
            let reply = conn
                .call_method(Some(BUS_NAME), CONTROL_PATH, Some(CONTROL_IFACE), "LikeCurrent", &())
                .map_err(|_| "Vesper is not running".to_string())?;
            let title: String = reply.body().deserialize().unwrap_or_default();
            Ok(Some(if title.is_empty() {
                "No track active".into()
            } else {
                format!("Toggled like: {title}")
            }))
        }
        "dislike" => {
            let reply = conn
                .call_method(Some(BUS_NAME), CONTROL_PATH, Some(CONTROL_IFACE), "DislikeCurrent", &())
                .map_err(|_| "Vesper is not running".to_string())?;
            let title: String = reply.body().deserialize().unwrap_or_default();
            Ok(Some(if title.is_empty() {
                "No track active".into()
            } else {
                format!("Disliked & skipped: {title}")
            }))
        }
        "identify" | "track-id" | "shazam" => {
            #[cfg(not(feature = "track-id"))]
            return Ok(Some("Track ID feature is not enabled in this build (rebuild with --features track-id)".into()));
            #[cfg(feature = "track-id")]
            {
            conn.call_method(Some(BUS_NAME), CONTROL_PATH, Some(CONTROL_IFACE), "IdentifyTrack", &())
                .map_err(|_| "Vesper is not running".to_string())?;
            Ok(Some("Track ID listening started...".into()))
            }
        }
        "open" => {
            let uri = arg.ok_or_else(|| "Usage: vesper open <youtube-music-url>".to_string())?;
            conn.call_method(Some(BUS_NAME), CONTROL_PATH, Some(CONTROL_IFACE), "OpenUri", &(uri,))
                .map_err(|_| "Vesper is not running".to_string())?;
            Ok(Some(format!("Opening in Vesper: {uri}")))
        }
        "status" => {
            let reply = conn
                .call_method(Some(BUS_NAME), CONTROL_PATH, Some(CONTROL_IFACE), "GetStateJson", &())
                .map_err(|_| "Vesper is not running".to_string())?;
            let json_str: String = reply.body().deserialize().unwrap_or_default();
            Ok(Some(json_str))
        }
        _ => Err(format!("Unknown CLI command: {cmd}")),
    }
}

/// Returns `true` if the desktop session or OS is currently shutting down / logging out.
/// Checked synchronously when the compositor sends a window-close event so `close_to_tray`
/// never blocks KDE Plasma shutdown/logout even if the close event arrives before D-Bus signals.
pub fn is_session_shutting_down() -> bool {
    if let Ok(conn) = zbus::blocking::Connection::session() {
        // 1. KDE Plasma 6 activates `org.kde.Shutdown` (`plasma-shutdown`) on logout/reboot/shutdown.
        if let Ok(reply) = conn.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &("org.kde.Shutdown",),
        ) {
            if reply.body().deserialize::<bool>().unwrap_or(false) {
                return true;
            }
        }
        // 2. Fallback: KSMServer exposes `isShuttingDown()`.
        if let Ok(reply) = conn.call_method(
            Some("org.kde.ksmserver"),
            "/KSMServer",
            Some("org.kde.KSMServerInterface"),
            "isShuttingDown",
            &(),
        ) {
            if reply.body().deserialize::<bool>().unwrap_or(false) {
                return true;
            }
        }
    }
    // 3. System-wide fallback: systemd-logind `PreparingForShutdown` property.
    if let Ok(sys_conn) = zbus::blocking::Connection::system() {
        if let Ok(reply) = sys_conn.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.Manager", "PreparingForShutdown"),
        ) {
            if let Ok(val) = reply.body().deserialize::<OwnedValue>() {
                if bool::try_from(&val).unwrap_or(false) {
                    return true;
                }
            }
        }
    }
    false
}

/// Spawns lightweight async watchers on the existing MPRIS Tokio runtime so Vesper exits cleanly
/// (saving session state & stopping audio) on POSIX termination signals, KDE Plasma shutdown,
/// or systemd-logind `PrepareForShutdown`.
fn spawn_shutdown_watchers(
    session_conn: Option<zbus::Connection>,
    control_tx: Sender<ExternalControl>,
) {
    // 1. POSIX signals: SIGTERM, SIGINT, SIGHUP
    let sig_tx = control_tx.clone();
    tokio::spawn(async move {
        use tokio::signal::unix::{signal, SignalKind};

        let mut sigterm = signal(SignalKind::terminate()).ok();
        let mut sigint = signal(SignalKind::interrupt()).ok();
        let mut sighup = signal(SignalKind::hangup()).ok();

        let wait_term = async {
            if let Some(ref mut s) = sigterm {
                s.recv().await
            } else {
                std::future::pending().await
            }
        };
        let wait_int = async {
            if let Some(ref mut s) = sigint {
                s.recv().await
            } else {
                std::future::pending().await
            }
        };
        let wait_hup = async {
            if let Some(ref mut s) = sighup {
                s.recv().await
            } else {
                std::future::pending().await
            }
        };

        tokio::select! {
            _ = wait_term => {}
            _ = wait_int => {}
            _ = wait_hup => {}
        }
        let _ = sig_tx.send(ExternalControl::Quit);
    });

    // 2. KDE Plasma 6 session bus: `org.kde.Shutdown` acquiring ownership means logout/shutdown started.
    if let Some(conn) = session_conn {
        let kde_tx = control_tx.clone();
        tokio::spawn(async move {
            use futures_lite::StreamExt;

            let Ok(dbus) = zbus::fdo::DBusProxy::new(&conn).await else {
                return;
            };
            if dbus
                .name_has_owner("org.kde.Shutdown".try_into().unwrap())
                .await
                .unwrap_or(false)
            {
                let _ = kde_tx.send(ExternalControl::Quit);
                return;
            }
            let Ok(mut stream) = dbus.receive_name_owner_changed().await else {
                return;
            };
            while let Some(sig) = stream.next().await {
                if let Ok(args) = sig.args() {
                    if args.name().as_str() == "org.kde.Shutdown"
                        && args.new_owner().as_ref().is_some_and(|o| !o.is_empty())
                    {
                        let _ = kde_tx.send(ExternalControl::Quit);
                        break;
                    }
                }
            }
        });
    }

    // 3. systemd-logind system bus: `PrepareForShutdown(true)` -> Quit, `PrepareForSleep(true)` -> Pause
    tokio::spawn(async move {
        use futures_lite::StreamExt;

        let Ok(sys_conn) = zbus::Connection::system().await else {
            return;
        };
        let Ok(proxy) = zbus::Proxy::new(
            &sys_conn,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )
        .await
        else {
            return;
        };
        let mut shutdown_stream = proxy.receive_signal("PrepareForShutdown").await.ok();
        let mut sleep_stream = proxy.receive_signal("PrepareForSleep").await.ok();
        if shutdown_stream.is_none() && sleep_stream.is_none() {
            return;
        }
        loop {
            let next_shutdown = async {
                match shutdown_stream.as_mut() {
                    Some(s) => s.next().await,
                    None => std::future::pending().await,
                }
            };
            let next_sleep = async {
                match sleep_stream.as_mut() {
                    Some(s) => s.next().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                msg = next_shutdown => {
                    match msg {
                        Some(m) if m.body().deserialize::<bool>().unwrap_or(false) => {
                            let _ = control_tx.send(ExternalControl::Quit);
                            break;
                        }
                        None => shutdown_stream = None,
                        _ => {}
                    }
                }
                msg = next_sleep => {
                    match msg {
                        Some(m) if m.body().deserialize::<bool>().unwrap_or(false) => {
                            let _ = control_tx.send(ExternalControl::Pause);
                        }
                        None => sleep_stream = None,
                        _ => {}
                    }
                }
            }
            if shutdown_stream.is_none() && sleep_stream.is_none() {
                break;
            }
        }
    });
}

pub fn spawn_mpris_server(
    shared_snap: Arc<RwLock<PlaybackSnapshot>>,
    control_tx: Sender<ExternalControl>,
) -> mpsc::UnboundedSender<MprisEvent> {
    let (tx, mut rx) = mpsc::unbounded_channel::<MprisEvent>();

    std::thread::Builder::new()
        .name("vesper-mpris".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };

            rt.block_on(async move {
                // Host the system tray on this same single-threaded Tokio runtime
                // (avoids ksni::blocking spawning a 16-thread Tokio multi-thread pool)
                let tray_handle =
                    crate::tray::VesperTray::spawn_async(control_tx.clone()).await;

                // Retry briefly in case a previous instance is still releasing D-Bus during restart
                let mut conn_opt = None;
                for attempt in 0..6 {
                    let root = MediaPlayer2Root {
                        control_tx: control_tx.clone(),
                    };
                    let player = MediaPlayer2Player {
                        state: Arc::clone(&shared_snap),
                        control_tx: control_tx.clone(),
                    };
                    let control = VesperControl {
                        state: Arc::clone(&shared_snap),
                        control_tx: control_tx.clone(),
                    };
                    let built = match Builder::session()
                        .and_then(|b| b.name(BUS_NAME))
                        .and_then(|b| b.serve_at(MPRIS_PATH, root))
                        .and_then(|b| b.serve_at(MPRIS_PATH, player))
                        .and_then(|b| b.serve_at(CONTROL_PATH, control))
                    {
                        Ok(b) => b.build().await.ok(),
                        Err(_) => None,
                    };
                    if let Some(c) = built {
                        conn_opt = Some(c);
                        break;
                    }
                    if attempt < 5 {
                        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    }
                }
                let Some(conn) = conn_opt else {
                    // Even if MPRIS registration failed, still watch OS signals / shutdown.
                    spawn_shutdown_watchers(None, control_tx.clone());
                    let _ = rx.recv().await;
                    return;
                };

                spawn_shutdown_watchers(Some(conn.clone()), control_tx.clone());

                let Ok(iface_ref) = conn
                    .object_server()
                    .interface::<_, MediaPlayer2Player>(MPRIS_PATH)
                    .await
                else {
                    return;
                };

                while let Some(ev) = rx.recv().await {
                    let emitter = iface_ref.signal_emitter();
                    let iface = iface_ref.get().await;
                    match ev {
                        MprisEvent::StateChanged => {
                            let _ = iface.playback_status_changed(emitter).await;
                            let _ = iface.loop_status_changed(emitter).await;
                            let _ = iface.shuffle_changed(emitter).await;
                            let _ = iface.metadata_changed(emitter).await;
                            let _ = iface.volume_changed(emitter).await;
                            let _ = iface.can_go_next_changed(emitter).await;
                            let _ = iface.can_go_previous_changed(emitter).await;
                            let _ = iface.can_seek_changed(emitter).await;
                        }
                        MprisEvent::Seeked(pos_secs) => {
                            let us = (pos_secs.max(0.0) * 1_000_000.0) as i64;
                            let _ = MediaPlayer2Player::seeked(emitter, us).await;
                        }
                        MprisEvent::UpdateTray {
                            now_playing,
                            is_playing,
                        } => {
                            if let Some(ref tray) = tray_handle {
                                tray.update(move |t| {
                                    t.now_playing = now_playing;
                                    t.is_playing = is_playing;
                                })
                                .await;
                            }
                        }
                    }
                }
            });
        })
        .ok();

    tx
}
