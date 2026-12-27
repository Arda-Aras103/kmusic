# KMusic

[![CI](https://github.com/Arda-Aras103/kmusic/actions/workflows/ci.yml/badge.svg)](https://github.com/Arda-Aras103/kmusic/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/Arda-Aras103/kmusic)](https://github.com/Arda-Aras103/kmusic/releases)

Native Rust (`egui` / `eframe`) YouTube Music desktop client built for **Fedora Linux + KDE Plasma 6 (Wayland)** with Tokyo Night theming, in-process audio decoding, synced lyrics, MPRIS2, global KDE shortcuts, PipeWire sink awareness, and a Plasma 6 top-panel widget.

## Screenshots

![KMusic Home and Now Playing Drawer](assets/kmusic-home.jpg)

**KDE Plasma 6 Top-Panel Widget (`org.kde.plasma.kmusic`):**

![KDE Plasma 6 Top-Panel Widget](assets/plasma-widget.png)

## Highlights

- **Tokyo Night Native UI (`egui` + System Font Chain):** Low memory footprint, Wayland-native, zero Electron/WebView overhead. Automatically loads system `fontconfig` sans/mono/symbol/CJK fonts (Turkish, Japanese, Korean, Chinese) alongside crisp vector icons.
- **YouTube Music-Style Player Bar & Now Playing:** Full-width top-edge seek bar, left transport controls + timer, centered cover/title/thumbs, right volume/repeat/shuffle/autoplay/lyrics/`▲▼` toggle, and a clean split *Now Playing* view with underlined `UP NEXT` / `LYRICS` / `PLAYED` tabs, drag-and-drop queue reordering, queue filter, `Dedup`, real Fisher-Yates shuffle, and true playback history.
- **Synced Lyrics (LRCLIB + YouTube Music Fallback):** Fetches timestamped LRC lyrics from [LRCLIB](https://lrclib.net) with live line highlighting, toggleable auto-scroll (`● Sync`), and **click-any-line to seek**, falling back cleanly to YouTube Music lyrics.
- **Fast In-Process Audio Engine (`symphonia` + `libopus` + PipeWire):**
  - Pure-Rust InnerTube `VISIONOS` `/player` resolver with HTTP/2 connection pooling, verified `visitorData`, automatic 2-stage HTTP 403 recovery (`yt-dlp` fallback), hover-debounced prefetch, and shuffle-aware next-track pre-caching.
  - Zero-spawn in-process `symphonia` + `dlopen("libopus.so.0")` decode directly to PipeWire (`PaBufferAttr` 20ms `prebuf`), anti-click fade-in/out ramps (~35ms/20ms) & smooth volume slewing, single-connection `TeeCacheReader` stream+cache, and **`ResumableHttpReader`** automatic HTTP `Range` (`206`) reconnect on mid-stream network drops.
  - Live 10-band biquad Equalizer, `loudnessDb` normalization, SponsorBlock (`music_offtopic`) auto-skip, and seamless `ffmpeg` fallback.
- **Full YouTube Music Account & Playlist Sync:**
  - Safely reads Zen Browser / Firefox `cookies.sqlite` via a read-only temp snapshot (with Brand Account `X-Goog-PageId` auto-detection) using `SAPISIDHASH`.
  - Liked Songs, Library Playlists, History, cleaned Home feed (with stale-while-revalidate instant startup), Artist pages, Search with filters & history, Radio/Autoplay, Thumbs Up/Down.
  - Create playlists, add/remove tracks (`ACTION_REMOVE_VIDEO`), **Save Queue as Playlist**, and **Offline Downloads** (single track or **Download All** playlist/album in OPUS, MP3, or M4A to `~/Music/KMusic/`).
- **Discovery Vault & Daily Sync:** Tracks liked, disliked, and ≥70%-listened songs in `~/.config/kmusic/vault.json` with *Fresh Discovery Mode* (hides already-seen tracks from Home & Radio), manual account sync, and a daily `systemd --user` timer (`kmusic-vault-sync.timer`).
- **Shazam Recognition:** One-click PipeWire system-audio recognition via `songrec` or `uv` + `shazamio`, usable from the UI or globally via `Meta+Alt+S` with KDE notifications.
- **Deep KDE Plasma 6 / Fedora Integration:**
  - **Full MPRIS2 (`org.mpris.MediaPlayer2.kmusic`):** Play/Pause, Next/Previous, Seek, Volume, writable `Shuffle` & `LoopStatus`, high-res local `file://` (544×544) cover art for KDE lock screen & widgets, and `OpenUri`.
  - **Global Shortcuts & D-Bus CLI (`dev.ardaaras.KMusic`):** `Meta+Shift+M` (show/hide), `Meta+Alt+L` (like + OSD), `Meta+Alt+D` (dislike + vault & skip + OSD), `Meta+Alt+S` (Shazam), plus `kmusic://` URI handler and kernel `flock` single-instance guard.
  - **Plasma 6 Top-Panel Widget (`org.kde.plasma.kmusic`):** Compact Tokyo Night mini Now-Playing pill (`♪ Track — Artist` + `⏮ ⏯ ⏭ 👍 👎`).
  - **PipeWire Sink Awareness:** Auto-pauses when Bluetooth/headphones disconnect to laptop speakers and supports customizable **headphone → EasyEffects preset** rules in Settings.

## Quick Start (Prebuilt Linux x86_64 Binary)

Download the latest archive from [GitHub Releases](https://github.com/Arda-Aras103/kmusic/releases/latest), verify the checksum, and run:

```bash
tar -xzf kmusic-v0.1.0-linux-x86_64.tar.gz
./kmusic
```

Runtime dependencies (required for audio/playback):
- **Fedora:** `sudo dnf install opus pulseaudio-libs ffmpeg yt-dlp`
- **Ubuntu / Debian:** `sudo apt install libopus0 libpulse0 ffmpeg yt-dlp`
- **Arch Linux:** `sudo pacman -S opus libpulse ffmpeg yt-dlp`

Optional:
- `songrec` or `uv` (for Shazam system-audio recognition)
- `easyeffects` (for automatic headphone EQ preset sync)

## Build from Source & Full KDE Integration

Install build dependencies:

```bash
# Fedora
sudo dnf install rust cargo opus pulseaudio-libs-devel alsa-lib-devel \
  wayland-devel libxkbcommon-devel mesa-libGL-devel ffmpeg yt-dlp

# Ubuntu / Debian
sudo apt install cargo libopus-dev libpulse-dev libasound2-dev \
  libwayland-dev libxkbcommon-dev libgl-dev ffmpeg yt-dlp

# Arch Linux
sudo pacman -S rust opus libpulse alsa-lib wayland libxkbcommon mesa ffmpeg yt-dlp
```

Then run `./install.sh`:

```bash
chmod +x install.sh uninstall.sh
./install.sh
```

`install.sh` builds the optimized release binary, installs `~/.local/bin/kmusic`, registers the desktop entry, `kmusic://` handler, 4 KDE Plasma global shortcuts, the Plasma 6 panel widget, and the daily `kmusic-vault-sync.timer`. If an older KMusic instance is running, it cleanly restarts it into the new binary (pass `--no-restart` to skip).

Clean uninstall (add `--purge` to also delete `~/.config/kmusic` and `~/.cache/kmusic`):

```bash
./uninstall.sh
./uninstall.sh --purge
```

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+K` | Quick Command Palette |
| `Ctrl+F` / `/` | Focus Search |
| `Space` | Play / Pause |
| `N` / `P` | Next / Previous Track |
| `←` / `→` | Seek ±5s |
| `M` | Toggle Mute |
| `Q` / `L` | Toggle Up Next / Lyrics panel |
| `Alt+←` / `Alt+→` (or Mouse Back/Forward) | Navigate page history |
| `Ctrl+Q` | Quit |

## CLI & Verification

```bash
kmusic status [--json]      # Inspect active playback state
kmusic toggle | play-pause | next | prev | like | dislike | shazam | quit
kmusic open <yt-music-url>  # Open track or playlist in running instance
kmusic --sync-vault         # Sync liked/disliked tracks into Discovery Vault
kmusic --smoke-test         # Headless auth, Home, stream resolve & Opus decode check
```

Run tests & lints:

```bash
cargo clippy --all-targets -- -D warnings
cargo test
```

## License

[MIT](LICENSE)
