#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TARGET_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/projects-rice-target"
BIN_DIR="$HOME/.local/bin"
APPS_DIR="$HOME/.local/share/applications"
ICONS_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
PLASMOID_DIR="$HOME/.local/share/plasma/plasmoids/org.kde.plasma.vesper"
SYSTEMD_USER_DIR="$HOME/.config/systemd/user"

RESTART_IF_RUNNING=1
for arg in "$@"; do
  case "$arg" in
    --no-restart) RESTART_IF_RUNNING=0 ;;
    --restart) RESTART_IF_RUNNING=1 ;;
  esac
done

WAS_RUNNING=0
if pgrep -x vesper >/dev/null 2>&1; then
  WAS_RUNNING=1
fi

mkdir -p "$TARGET_DIR" "$BIN_DIR" "$APPS_DIR" "$ICONS_DIR" "$SYSTEMD_USER_DIR"

echo "==> Building vesper (release)..."
VESPER_FEATURES="${VESPER_FEATURES:-full}"
if [[ -n "$VESPER_FEATURES" ]]; then
  CARGO_TARGET_DIR="$TARGET_DIR" cargo build --release --manifest-path "$SCRIPT_DIR/Cargo.toml" --features "$VESPER_FEATURES"
else
  CARGO_TARGET_DIR="$TARGET_DIR" cargo build --release --manifest-path "$SCRIPT_DIR/Cargo.toml"
fi

install -m 755 "$TARGET_DIR/release/vesper" "$BIN_DIR/vesper"

cat > "$ICONS_DIR/vesper.svg" <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
  <circle cx="32" cy="32" r="29" fill="#1a1b26" stroke="#7aa2f7" stroke-width="4"/>
  <polygon points="25,19 25,45 47,32" fill="#c0caf5"/>
</svg>
EOF

cat > "$APPS_DIR/vesper.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Vesper
GenericName=YouTube Music Player
Comment=Lightweight native Rust YouTube Music client for KDE Plasma
Exec=$BIN_DIR/vesper %u
Icon=vesper
Terminal=false
Categories=AudioVideo;Audio;Player;Music;
Keywords=youtube;music;ytmusic;audio;stream;
MimeType=x-scheme-handler/vesper;
StartupWMClass=vesper
EOF

command -v xdg-mime >/dev/null 2>&1 && xdg-mime default vesper.desktop x-scheme-handler/vesper >/dev/null 2>&1 || true

install_kde_shortcut() {
  local desktop_name="$1"
  local friendly="$2"
  local exec_cmd="$3"
  local icon="$4"
  local key_str="$5"
  local qt_key="$6"
  local comp_name="${desktop_name//./_}"
  comp_name="${comp_name//-/_}"

  cat > "$APPS_DIR/$desktop_name" <<EOF
[Desktop Entry]
Type=Application
Name=$friendly
Exec=$exec_cmd
Icon=$icon
NoDisplay=true
StartupNotify=false
X-KDE-GlobalAccel-CommandShortcut=true
EOF

  if command -v busctl >/dev/null 2>&1 && command -v kwriteconfig6 >/dev/null 2>&1; then
    busctl --user call org.kde.kglobalaccel "/component/${comp_name}" org.kde.kglobalaccel.Component cleanUp >/dev/null 2>&1 || true
    busctl --user call org.kde.kglobalaccel /kglobalaccel org.kde.KGlobalAccel doRegister as 4 "$desktop_name" "_launch" "$friendly" "$friendly" >/dev/null 2>&1 || true
    busctl --user call org.kde.kglobalaccel /kglobalaccel org.kde.KGlobalAccel setShortcut asaiu 4 "$desktop_name" "_launch" "$friendly" "$friendly" 1 "$qt_key" 6 >/dev/null 2>&1 || true
    kwriteconfig6 --file kglobalshortcutsrc --group "services" --group "$desktop_name" --key "_launch" "$key_str"
  fi
}

echo "==> Installing KDE Plasma global shortcuts..."
rm -f "$APPS_DIR/vesper-shazam.desktop"
# Qt::META=0x10000000, SHIFT=0x02000000, ALT=0x08000000
install_kde_shortcut "vesper-toggle.desktop"  "Vesper: Show/Hide Window"     "$BIN_DIR/vesper toggle"  "vesper"                 "Meta+Shift+M" 301989965
install_kde_shortcut "vesper-like.desktop"    "Vesper: Like Current Track"   "$BIN_DIR/vesper like"    "emblem-favorite"        "Meta+Alt+L"   402653260
install_kde_shortcut "vesper-dislike.desktop" "Vesper: Dislike & Skip Track" "$BIN_DIR/vesper dislike" "dialog-cancel"          "Meta+Alt+D"   402653252
install_kde_shortcut "vesper-identify.desktop"  "Vesper: Identify Track"  "$BIN_DIR/vesper identify"  "audio-input-microphone" "Meta+Alt+S"   402653267

echo "==> Installing Plasma 6 Now-Playing widget (org.kde.plasma.vesper)..."
if [[ -d "$SCRIPT_DIR/kde/org.kde.plasma.vesper" ]]; then
  if command -v kpackagetool6 >/dev/null 2>&1; then
    if kpackagetool6 --type Plasma/Applet --show org.kde.plasma.vesper >/dev/null 2>&1; then
      kpackagetool6 --type Plasma/Applet --upgrade "$SCRIPT_DIR/kde/org.kde.plasma.vesper"
    else
      kpackagetool6 --type Plasma/Applet --install "$SCRIPT_DIR/kde/org.kde.plasma.vesper"
    fi
  else
    rm -rf "$PLASMOID_DIR"
    mkdir -p "$(dirname "$PLASMOID_DIR")"
    cp -a "$SCRIPT_DIR/kde/org.kde.plasma.vesper" "$PLASMOID_DIR"
  fi
fi

echo "==> Installing daily systemd --user Vault Sync timer..."
if [[ -d "$SCRIPT_DIR/systemd" ]]; then
  install -m 644 "$SCRIPT_DIR/systemd/vesper-vault-sync.service" "$SYSTEMD_USER_DIR/vesper-vault-sync.service"
  install -m 644 "$SCRIPT_DIR/systemd/vesper-vault-sync.timer" "$SYSTEMD_USER_DIR/vesper-vault-sync.timer"
  if command -v systemctl >/dev/null 2>&1; then
    systemctl --user daemon-reload >/dev/null 2>&1 || true
    systemctl --user enable --now vesper-vault-sync.timer >/dev/null 2>&1 || true
  fi
fi

command -v kbuildsycoca6 >/dev/null 2>&1 && kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1 || true

echo "==> Installed: $BIN_DIR/vesper"
echo "==> Shortcuts: Meta+Shift+M (toggle), Meta+Alt+L (like), Meta+Alt+D (dislike), Meta+Alt+S (identify)"
echo "==> Plasma 6 widget: $PLASMOID_DIR"
echo "==> Vault sync timer: vesper-vault-sync.timer (daily)"

if [[ "$WAS_RUNNING" -eq 1 ]]; then
  if [[ "$RESTART_IF_RUNNING" -eq 1 ]]; then
    echo "==> Restarting running Vesper instance to pick up the new binary..."
    "$BIN_DIR/vesper" quit >/dev/null 2>&1 || true
    for _ in $(seq 1 20); do
      pgrep -x vesper >/dev/null 2>&1 || break
      sleep 0.2
    done
    if pgrep -x vesper >/dev/null 2>&1; then
      pkill -TERM -x vesper >/dev/null 2>&1 || true
      sleep 0.5
    fi
    if [[ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]]; then
      if command -v setsid >/dev/null 2>&1; then
        setsid -f "$BIN_DIR/vesper" >/dev/null 2>&1 < /dev/null
      else
        nohup "$BIN_DIR/vesper" >/dev/null 2>&1 < /dev/null &
      fi
      echo "==> Relaunched updated Vesper."
    else
      echo "==> Old Vesper stopped (no GUI display detected; start manually when ready)."
    fi
  else
    echo "==> Note: an older Vesper instance is still running. Run 'vesper quit && vesper &' to switch."
  fi
fi
