# Vesper

[![CI](https://github.com/Arda-Aras103/vesper/actions/workflows/ci.yml/badge.svg)](https://github.com/Arda-Aras103/vesper/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/Arda-Aras103/vesper)](https://github.com/Arda-Aras103/vesper/releases)

Native Rust (`egui` / `eframe`) YouTube Music desktop client built for **Fedora Linux + KDE Plasma 6 (Wayland)** with Tokyo Night theming, in-process audio decoding, synced lyrics, MPRIS2, global KDE shortcuts, PipeWire sink awareness, and a Plasma 6 top-panel widget.

## Why Vesper

Most YouTube Music desktop clients embed Chromium/Electron (~450–650 MiB RAM and 100+ MB installers). Vesper renders natively with `egui` and decodes Opus streams in-process directly to PipeWire:

| Metric | Vesper (`v0.1.1`, lean release) | Typical Electron / Browser Tab |
| --- | --- | --- |
| Live Memory (`PSS` / Private Heap) | **~91 MiB** (`~58 MiB` `Pss_Anon`) | ~450–650 MiB |
| Stripped Linux x86_64 Binary | **12.5 MiB** | ~100–390 MiB |
| CLI D-Bus Status Roundtrip (`hyperfine`) | **4.4 ± 0.4 ms** | — |
| Cold CLI Startup (`--help`, `hyperfine`) | **2.3 ± 0.3 ms** | — |
| Embedded WebView / Electron | **No** | Yes |

<sub>Measured on Fedora Linux (KDE Plasma 6, Wayland) via `/proc/<pid>/smaps_rollup` with Home feed, queue, and album art loaded, and `hyperfine --warmup 3 --runs 20`.</sub>

## Architecture

```mermaid
flowchart LR
    UI["Native egui / eframe UI<br/>(Tokyo Night + Wayland)"] --> API["InnerTube API Client<br/>(cookies.sqlite SAPISIDHASH)"]
    UI --> RES["StreamResolver<br/>(VISIONOS /player + yt-dlp EJS fallback)"]
    RES --> DEC["In-Process Audio Engine<br/>(ResumableHttpReader -> symphonia + libopus)"]
    DEC --> PW["PipeWire / PulseAudio Sink<br/>(10-band EQ + EasyEffects rules)"]
    UI <--> DBUS["MPRIS2 + dev.ardaaras.Vesper D-Bus<br/>(KDE Plasma 6 Widget & Global Shortcuts)"]
    UI --> VAULT["Discovery Vault<br/>(~/.config/vesper/vault.json + systemd timer)"]
```

## Screenshots

![Vesper Home and Now Playing Drawer](assets/vesper-home.jpg)

**KDE Plasma 6 Top-Panel Widget (`org.kde.plasma.vesper`):**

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
  - Create playlists, add/remove tracks (`ACTION_REMOVE_VIDEO`), **Save Queue as Playlist**, and opt-in **Offline Export** (`--features offline-export`: single track or playlist/album in OPUS, MP3, or M4A to `~/Downloads/Vesper/`).
- **Discovery Vault & Daily Sync:** Tracks liked, disliked, and ≥70%-listened songs in `~/.config/vesper/vault.json` with *Fresh Discovery Mode* (hides already-seen tracks from Home & Radio), manual account sync, and a daily `systemd --user` timer (`vesper-vault-sync.timer`).
- **Opt-In Track ID (`--features track-id`):** One-click PipeWire system-audio identification via `songrec` or `uv`, usable from the UI or globally via `Meta+Alt+S` with KDE notifications.
- **Deep KDE Plasma 6 / Fedora Integration:**
  - **Full MPRIS2 (`org.mpris.MediaPlayer2.vesper`):** Play/Pause, Next/Previous, Seek, Volume, writable `Shuffle` & `LoopStatus`, high-res local `file://` (544×544) cover art for KDE lock screen & widgets, and `OpenUri`.
  - **Global Shortcuts & D-Bus CLI (`dev.ardaaras.Vesper`):** `Meta+Shift+M` (show/hide), `Meta+Alt+L` (like + OSD), `Meta+Alt+D` (dislike + vault & skip + OSD), `Meta+Alt+S` (Identify system audio), plus `vesper://` URI handler and kernel `flock` single-instance guard.
  - **Plasma 6 Top-Panel Widget (`org.kde.plasma.vesper`):** Compact Tokyo Night mini Now-Playing pill (`♪ Track — Artist` + `⏮ ⏯ ⏭ 👍 👎`).
  - **PipeWire Sink Awareness:** Auto-pauses when Bluetooth/headphones disconnect to laptop speakers and supports customizable **headphone → EasyEffects preset** rules in Settings.

## Quick Start

### Fedora Linux (COPR)

Available for Fedora 44, Fedora 45, and Rawhide (`x86_64`, includes the Plasma 6 top-panel widget):

```bash
sudo dnf copr enable ardaaras/vesper
sudo dnf install vesper
```

Clean uninstall:

```bash
sudo dnf remove vesper
sudo dnf copr remove ardaaras/vesper
```

### Prebuilt Linux x86_64 Binary

Download the latest archive from [GitHub Releases](https://github.com/Arda-Aras103/vesper/releases/latest), verify the checksum, and run:

```bash
tar -xzf vesper-v0.1.1-linux-x86_64.tar.gz
./vesper
```

Runtime dependencies (required for native in-process Opus/PipeWire playback):
- **Fedora:** `sudo dnf install opus pulseaudio-libs`
- **Ubuntu / Debian:** `sudo apt install libopus0 libpulse0`
- **Arch Linux:** `sudo pacman -S opus libpulse`

Optional runtime dependencies:
- `ffmpeg` and `yt-dlp` (optional fallback for HTTP 403 recovery, non-Opus streams, and `--features offline-export`)
- `songrec` or `uv` (optional, for `--features track-id` system-audio identification)
- `easyeffects` (optional, for automatic headphone EQ preset sync)

## Build from Source & Full KDE Integration

Install build dependencies:

```bash
# Fedora
sudo dnf install rust cargo opus pulseaudio-libs-devel alsa-lib-devel \
  wayland-devel libxkbcommon-devel mesa-libGL-devel

# Ubuntu / Debian
sudo apt install cargo libopus-dev libpulse-dev libasound2-dev \
  libwayland-dev libxkbcommon-dev libgl-dev

# Arch Linux
sudo pacman -S rust opus libpulse alsa-lib wayland libxkbcommon mesa
```

Optional Cargo features (default `cargo build --release` builds the lean core player):
- `--features track-id`: enables PipeWire system-audio identification
- `--features offline-export`: enables offline track/playlist export (`symphonia/mp3`, `symphonia/flac`)
- `--features full`: enables both `track-id` and `offline-export`

Then run `./install.sh` (set `VESPER_FEATURES=""` for a lean install; defaults to `full`):

```bash
chmod +x install.sh uninstall.sh
./install.sh
```

`install.sh` builds the optimized release binary, installs `~/.local/bin/vesper`, registers the desktop entry, `vesper://` handler, 4 KDE Plasma global shortcuts, the Plasma 6 panel widget, and the daily `vesper-vault-sync.timer`. If an older Vesper instance is running, it cleanly restarts it into the new binary (pass `--no-restart` to skip).

Clean uninstall (add `--purge` to also delete `~/.config/vesper` and `~/.cache/vesper`):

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
vesper status [--json]      # Inspect active playback state
vesper toggle | play-pause | next | prev | like | dislike | identify | quit
vesper open <yt-music-url>  # Open track or playlist in running instance
vesper --sync-vault         # Sync liked/disliked tracks into Discovery Vault
vesper --smoke-test         # Headless auth, Home, stream resolve & Opus decode check
```

Run tests & lints:

```bash
cargo clippy --all-targets -- -D warnings
cargo test
```

## Disclaimer

Vesper is an independent, unofficial desktop client and is not affiliated with, authorized by, endorsed by, or officially connected with Google LLC or YouTube. All product names, logos, and trademarks are the property of their respective owners.

## License

[MIT](LICENSE)
