use crate::models::SinkPresetRule;
use crate::mpris::ExternalControl;
use crossbeam_channel::Sender;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

static KWIN_SCRIPT_COUNTER: AtomicU64 = AtomicU64::new(0);

fn kwin_script_dir_from(
    xdg_runtime_dir: Option<&str>,
    fallback_cache_dir: &Path,
) -> Result<PathBuf, String> {
    if let Some(runtime) = xdg_runtime_dir.map(str::trim).filter(|s| !s.is_empty()) {
        let dir = PathBuf::from(runtime).join("vesper-kwin");
        if fs::create_dir_all(&dir).is_ok() {
            #[cfg(unix)]
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
            return Ok(dir);
        }
    }
    let dir = fallback_cache_dir.join("kwin");
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create kwin script dir: {e}"))?;
    #[cfg(unix)]
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("Failed to set kwin script dir permissions: {e}"))?;
    Ok(dir)
}

fn kwin_script_dir() -> Result<PathBuf, String> {
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok();
    kwin_script_dir_from(runtime.as_deref(), &crate::config::cache_dir())
}

fn write_temp_kwin_script(dir: &Path, body: &str) -> Result<PathBuf, String> {
    let seq = KWIN_SCRIPT_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        "vesper_kwin_{}_{}_{}.js",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        seq
    );
    let tmp_path = dir.join(tmp_name);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let mut file = opts
        .open(&tmp_path)
        .map_err(|e| format!("Failed to create KWin script file: {e}"))?;
    file.write_all(body.as_bytes())
        .map_err(|e| format!("Failed to write KWin script file: {e}"))?;
    Ok(tmp_path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SinkKind {
    Headphones,
    Speaker,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SinkInfo {
    pub name: String,
    pub description: String,
    pub kind: SinkKind,
}

/// Classifies a PipeWire/PulseAudio sink into Headphones/Bluetooth vs built-in Speaker.
pub fn classify_sink_kind(name: &str, description: &str) -> SinkKind {
    let n = name.to_lowercase();
    let d = description.to_lowercase();
    let combined = format!("{n} {d}");

    // EasyEffects virtual sink wraps the physical output — ignore as ambiguous
    if n.contains("easyeffects") || d.contains("easyeffects") {
        return SinkKind::Unknown;
    }

    if n.starts_with("bluez_output")
        || combined.contains("bluetooth")
        || combined.contains("cmf buds")
        || combined.contains("qcy")
        || combined.contains("headphone")
        || combined.contains("headset")
        || combined.contains("earbud")
        || combined.contains("airpod")
        || combined.contains("buds")
        || combined.contains("wh-1000")
        || combined.contains("wf-1000")
        || combined.contains("usb audio")
    {
        return SinkKind::Headphones;
    }

    if combined.contains("speaker")
        || combined.contains("built-in")
        || combined.contains("analog")
        || combined.contains("hdmi")
        || combined.contains("displayport")
        || combined.contains("family 17h")
        || combined.contains("ryzen")
        || combined.contains("alc")
    {
        return SinkKind::Speaker;
    }

    SinkKind::Unknown
}

/// Maps active headphone/sink description to the matching EasyEffects output preset
/// using user-configured `SinkPresetRule`s (case-insensitive substring match).
pub fn preset_for_sink_description_with_rules<'a>(
    description: &str,
    rules: &'a [SinkPresetRule],
) -> Option<&'a str> {
    let d = description.to_lowercase();
    rules.iter().find_map(|rule| {
        let needle = rule.sink_match.trim().to_lowercase();
        let preset = rule.preset_name.trim();
        if !needle.is_empty() && !preset.is_empty() && d.contains(&needle) {
            Some(preset)
        } else {
            None
        }
    })
}

/// Queries current PipeWire default audio sink name and human-readable description.
pub fn query_default_sink() -> Option<SinkInfo> {
    let name_out = Command::new("pactl")
        .args(["get-default-sink"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !name_out.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&name_out.stdout).trim().to_string();
    if name.is_empty() {
        return None;
    }

    // Read description from `wpctl inspect @DEFAULT_AUDIO_SINK@` (fast & accurate) or fallback to `pactl list sinks`.
    let mut description = query_wpctl_default_desc().unwrap_or_default();
    if description.is_empty() {
        if let Ok(list_out) = Command::new("pactl")
            .args(["list", "sinks"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
        {
            let text = String::from_utf8_lossy(&list_out.stdout);
            let mut in_target = false;
            for line in text.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("Name:") {
                    in_target = rest.trim() == name;
                } else if in_target {
                    if let Some(desc) = trimmed.strip_prefix("Description:") {
                        description = desc.trim().to_string();
                        break;
                    }
                }
            }
        }
    }

    let kind = classify_sink_kind(&name, &description);
    Some(SinkInfo {
        name,
        description,
        kind,
    })
}

fn query_wpctl_default_desc() -> Option<String> {
    let out = Command::new("wpctl")
        .args(["inspect", "@DEFAULT_AUDIO_SINK@"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let trimmed = line.trim().trim_start_matches('*').trim();
        if let Some(rest) = trimmed.strip_prefix("node.description =") {
            let val = rest.trim().trim_matches('"').to_string();
            if !val.is_empty() {
                return Some(val);
            }
        }
    }
    None
}

/// Returns true if `~/.local/state/game-mode/session.json` currently reports an active game session.
pub fn is_game_mode_active() -> bool {
    let home = std::env::var("HOME").unwrap_or_default();
    if home.is_empty() {
        return false;
    }
    let path = PathBuf::from(home).join(".local/state/game-mode/session.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|v| v.get("active").and_then(|a| a.as_bool()))
        .unwrap_or(false)
}

fn ee_panel_state_path() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("EASYEFFECTS_PANEL_STATE_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join("state.json"));
        }
    }
    if let Ok(xdg_state) = std::env::var("XDG_STATE_HOME") {
        if !xdg_state.is_empty() {
            return Some(PathBuf::from(xdg_state).join("easyeffects-panel/state.json"));
        }
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".local/state/easyeffects-panel/state.json"))
}

fn read_ee_panel_active_preset() -> Option<String> {
    let path = ee_panel_state_path()?;
    let raw = fs::read_to_string(path).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    val.get("active_output_preset")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn write_ee_panel_active_preset(preset: &str) {
    let Some(path) = ee_panel_state_path() else {
        return;
    };
    let mut obj = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&raw).ok())
        .unwrap_or_default();
    obj.insert(
        "active_output_preset".into(),
        serde_json::Value::String(preset.to_string()),
    );
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(&obj) {
        let _ = fs::write(&path, format!("{text}\n"));
    }
}

/// Automatically loads the matching EasyEffects preset using configured sink rules
/// when Vesper plays on headphones, unless `game-mode` is active.
/// Returns `Some(preset_name)` if a preset switch was performed.
pub fn sync_easyeffects_for_current_sink_with_rules(rules: &[SinkPresetRule]) -> Option<String> {
    if is_game_mode_active() {
        return None;
    }
    let sink = query_default_sink()?;
    let target = preset_for_sink_description_with_rules(&sink.description, rules)?;
    if read_ee_panel_active_preset().as_deref() == Some(target) {
        return None;
    }
    let status = Command::new("easyeffects")
        .args(["-l", target])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    if status.success() {
        write_ee_panel_active_preset(target);
        Some(target.to_string())
    } else {
        None
    }
}

/// Spawns a zero-CPU event-driven PipeWire/PulseAudio watcher (`pactl subscribe`) that detects
/// headphone/Bluetooth disconnects and active sink switches.
pub fn spawn_sink_watcher(control_tx: Sender<ExternalControl>) {
    thread::Builder::new()
        .name("vesper-sink-watch".into())
        .spawn(move || {
            let mut last_sink = query_default_sink();
            let mut last_headphone_seen = last_sink
                .as_ref()
                .map(|s| s.kind == SinkKind::Headphones)
                .unwrap_or(false);

            loop {
                let parent_pid = unsafe { libc::getpid() };
                let mut cmd = Command::new("pactl");
                cmd.args(["subscribe"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());
                unsafe {
                    use std::os::unix::process::CommandExt;
                    cmd.pre_exec(move || {
                        if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                        if libc::getppid() != parent_pid {
                            libc::_exit(0);
                        }
                        Ok(())
                    });
                }
                let Ok(mut child) = cmd.spawn()
                else {
                    // pactl unavailable; retry later without spinning
                    thread::sleep(Duration::from_secs(30));
                    continue;
                };

                let Some(stdout) = child.stdout.take() else {
                    let _ = child.kill();
                    let _ = child.wait();
                    thread::sleep(Duration::from_secs(10));
                    continue;
                };

                let reader = BufReader::new(stdout);
                let mut last_check = Instant::now() - Duration::from_secs(1);

                for line in reader.lines().map_while(Result::ok) {
                    let relevant = line.contains("on server")
                        || (line.contains("on sink ")
                            && (line.contains("'new'") || line.contains("'remove'")));
                    if !relevant {
                        continue;
                    }
                    if last_check.elapsed() < Duration::from_millis(250) {
                        continue;
                    }
                    last_check = Instant::now();
                    // Brief settle delay so PipeWire finishes updating @DEFAULT_AUDIO_SINK@
                    thread::sleep(Duration::from_millis(120));

                    let Some(cur) = query_default_sink() else {
                        continue;
                    };
                    if cur.kind == SinkKind::Unknown {
                        continue;
                    }
                    let changed = last_sink
                        .as_ref()
                        .map(|prev| prev.name != cur.name)
                        .unwrap_or(true);
                    if !changed {
                        continue;
                    }

                    if last_headphone_seen && cur.kind == SinkKind::Speaker {
                        let _ = control_tx.send(ExternalControl::SinkDisconnectedToSpeaker);
                    } else if cur.kind == SinkKind::Headphones {
                        let _ = control_tx.send(ExternalControl::ActiveSinkChanged(
                            cur.description.clone(),
                        ));
                    }

                    last_headphone_seen = cur.kind == SinkKind::Headphones;
                    last_sink = Some(cur);
                }

                let _ = child.wait();
                thread::sleep(Duration::from_secs(3));
            }
        })
        .ok();
}

/// Shows a sleek native KDE Plasma OSD pill (falls back to `notify-send` if Plasma OSD is unavailable).
pub fn show_kde_osd(icon: &str, text: &str) {
    let icon = icon.to_string();
    let text = text.to_string();
    thread::spawn(move || {
        let ok = Command::new("busctl")
            .args([
                "--user",
                "call",
                "org.kde.plasmashell",
                "/org/kde/osdService",
                "org.kde.osdService",
                "showText",
                "ss",
                &icon,
                &text,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            let _ = Command::new("notify-send")
                .args(["-a", "Vesper", "-t", "2200", "-i", &icon, "Vesper", &text])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    });
}

/// Shows a standard KDE desktop notification (great for Track ID results or longer feedback).
pub fn show_desktop_notification(title: &str, body: &str, icon: &str) {
    let title = title.to_string();
    let body = body.to_string();
    let icon = icon.to_string();
    thread::spawn(move || {
        let _ = Command::new("notify-send")
            .args(["-a", "Vesper", "-t", "4500", "-i", &icon, &title, &body])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

/// Wayland-safe KDE Plasma 6 window control via KWin scripting (`qdbus-qt6 org.kde.KWin /Scripting`).
/// Avoids winit/Wayland's broken `ViewportCommand::Visible(false)` surface unmap and bypasses
/// `focusStealingPreventionLevel` cleanly across all virtual desktops.
#[derive(Debug, Clone, Copy)]
pub enum KWinWindowAction {
    HideToTray,
    ShowAndRaise,
    Toggle,
}

pub fn control_kwin_window(action: KWinWindowAction) -> bool {
    let body = match action {
        KWinWindowAction::HideToTray => {
            r#"
var wins = workspace.windowList();
for (var i = 0; i < wins.length; i++) {
    var w = wins[i];
    if (String(w.resourceClass).toLowerCase() === "vesper") {
        w.minimized = true;
        w.skipTaskbar = true;
        w.skipSwitcher = true;
    }
}
"#
        }
        KWinWindowAction::ShowAndRaise => {
            r#"
var wins = workspace.windowList();
for (var i = 0; i < wins.length; i++) {
    var w = wins[i];
    if (String(w.resourceClass).toLowerCase() === "vesper") {
        w.keepBelow = false;
        w.skipTaskbar = false;
        w.skipSwitcher = false;
        w.minimized = false;
        if (workspace.currentDesktop) {
            w.desktops = [workspace.currentDesktop];
        }
        workspace.raiseWindow(w);
        workspace.activeWindow = w;
    }
}
"#
        }
        KWinWindowAction::Toggle => {
            r#"
var wins = workspace.windowList();
for (var i = 0; i < wins.length; i++) {
    var w = wins[i];
    if (String(w.resourceClass).toLowerCase() === "vesper") {
        var onCur = true;
        if (workspace.currentDesktop && w.desktops && w.desktops.length > 0) {
            onCur = false;
            for (var d = 0; d < w.desktops.length; d++) {
                if (w.desktops[d] === workspace.currentDesktop) { onCur = true; break; }
            }
        }
        if (!w.minimized && !w.skipTaskbar && !w.keepBelow && onCur && workspace.activeWindow === w) {
            w.minimized = true;
            w.skipTaskbar = true;
            w.skipSwitcher = true;
        } else {
            w.keepBelow = false;
            w.skipTaskbar = false;
            w.skipSwitcher = false;
            w.minimized = false;
            if (workspace.currentDesktop) {
                w.desktops = [workspace.currentDesktop];
            }
            workspace.raiseWindow(w);
            workspace.activeWindow = w;
        }
    }
}
"#
        }
    };

    let Ok(script_dir) = kwin_script_dir() else {
        return false;
    };
    let Ok(tmp_path) = write_temp_kwin_script(&script_dir, body) else {
        return false;
    };
    let script_id = format!("vesper_ctl_{}", std::process::id());

    let load_out = Command::new("qdbus-qt6")
        .args([
            "org.kde.KWin",
            "/Scripting",
            "org.kde.kwin.Scripting.loadScript",
            &tmp_path.to_string_lossy(),
            &script_id,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();

    let mut ok = false;
    if let Ok(out) = load_out {
        if out.status.success() {
            let num = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !num.is_empty() && num != "-1" {
                let obj_path = format!("/Scripting/Script{num}");
                ok = Command::new("qdbus-qt6")
                    .args(["org.kde.KWin", &obj_path, "org.kde.kwin.Script.run"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                let _ = Command::new("qdbus-qt6")
                    .args([
                        "org.kde.KWin",
                        "/Scripting",
                        "org.kde.kwin.Scripting.unloadScript",
                        &script_id,
                    ])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }

    let _ = fs::remove_file(&tmp_path);
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_sink_kind() {
        assert_eq!(
            classify_sink_kind("bluez_output.AA_BB_CC.1", "CMF Buds 2"),
            SinkKind::Headphones
        );
        assert_eq!(
            classify_sink_kind("bluez_output.11_22.1", "QCY H2 Pro"),
            SinkKind::Headphones
        );
        assert_eq!(
            classify_sink_kind(
                "alsa_output.pci-0000_05_00.6.analog-stereo",
                "Family 17h/19h/1ah HD Audio Controller Analog Stereo"
            ),
            SinkKind::Speaker
        );
        assert_eq!(
            classify_sink_kind("easyeffects_sink", "Easy Effects Sink"),
            SinkKind::Unknown
        );
    }

    #[test]
    fn test_preset_for_sink_description() {
        let defaults = crate::models::default_sink_preset_rules();
        assert_eq!(
            preset_for_sink_description_with_rules("CMF Buds 2", &defaults),
            Some("CMF-Buds-2-Clarity")
        );
        assert_eq!(
            preset_for_sink_description_with_rules("QCY H2 Pro", &defaults),
            Some("QCY-H2-Pro-Balanced")
        );
        assert_eq!(
            preset_for_sink_description_with_rules("Built-in Audio Analog Stereo", &defaults),
            None
        );
    }

    #[test]
    fn test_custom_sink_preset_rules_matching() {
        let rules = vec![
            SinkPresetRule {
                sink_match: "WH-1000XM5".into(),
                preset_name: "Sony-Balanced".into(),
            },
            SinkPresetRule {
                sink_match: "sennheiser".into(),
                preset_name: "HD600-Harman".into(),
            },
        ];
        assert_eq!(
            preset_for_sink_description_with_rules("Sony WH-1000XM5 Bluetooth", &rules),
            Some("Sony-Balanced")
        );
        assert_eq!(
            preset_for_sink_description_with_rules("Sennheiser HD 600 USB DAC", &rules),
            Some("HD600-Harman")
        );
        assert_eq!(
            preset_for_sink_description_with_rules("Built-in Speakers", &rules),
            None
        );
    }

    #[test]
    fn test_kwin_script_dir_and_secure_file_creation() {
        let base =
            std::env::temp_dir().join(format!("vesper_kwin_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let runtime_dir = base.join("runtime");
        let cache_dir = base.join("cache");
        fs::create_dir_all(&runtime_dir).unwrap();
        fs::create_dir_all(&cache_dir).unwrap();

        let dir_from_xdg =
            kwin_script_dir_from(runtime_dir.to_str(), &cache_dir).expect("xdg runtime dir");
        assert_eq!(dir_from_xdg, runtime_dir.join("vesper-kwin"));

        let dir_fallback = kwin_script_dir_from(None, &cache_dir).expect("fallback cache dir");
        assert_eq!(dir_fallback, cache_dir.join("kwin"));
        #[cfg(unix)]
        {
            let mode = fs::metadata(&dir_fallback).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        let p1 = write_temp_kwin_script(&dir_fallback, "console.log(1);").unwrap();
        let p2 = write_temp_kwin_script(&dir_fallback, "console.log(2);").unwrap();
        assert_ne!(p1, p2);
        assert_eq!(fs::read_to_string(&p1).unwrap(), "console.log(1);");
        #[cfg(unix)]
        {
            let mode = fs::metadata(&p1).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = fs::remove_dir_all(&base);
    }
}
