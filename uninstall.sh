#!/usr/bin/env bash
set -euo pipefail

BIN_PATH="$HOME/.local/bin/vesper"
APPS_DIR="$HOME/.local/share/applications"
DESKTOP_PATH="$APPS_DIR/vesper.desktop"
ICON_PATH="$HOME/.local/share/icons/hicolor/scalable/apps/vesper.svg"
PLASMOID_DIR="$HOME/.local/share/plasma/plasmoids/org.kde.plasma.vesper"
SYSTEMD_USER_DIR="$HOME/.config/systemd/user"

# 1. Disable & remove daily systemd user Vault Sync timer
if command -v systemctl >/dev/null 2>&1; then
  systemctl --user disable --now vesper-vault-sync.timer >/dev/null 2>&1 || true
fi
rm -f "$SYSTEMD_USER_DIR/vesper-vault-sync.timer" "$SYSTEMD_USER_DIR/vesper-vault-sync.service"
command -v systemctl >/dev/null 2>&1 && systemctl --user daemon-reload >/dev/null 2>&1 || true

# 2. Unregister & remove KDE global shortcuts
for sc in vesper-toggle.desktop vesper-like.desktop vesper-dislike.desktop vesper-identify.desktop vesper-shazam.desktop; do
  command -v busctl >/dev/null 2>&1 && \
    busctl --user call org.kde.kglobalaccel /kglobalaccel org.kde.KGlobalAccel unregister ss "$sc" "_launch" >/dev/null 2>&1 || true
  command -v kwriteconfig6 >/dev/null 2>&1 && \
    kwriteconfig6 --file kglobalshortcutsrc --group "services" --group "$sc" --key "_launch" --delete >/dev/null 2>&1 || true
  rm -f "$APPS_DIR/$sc"
done

# 3. Remove Plasma 6 widget from panel (if placed) & delete files
if command -v dbus-send >/dev/null 2>&1; then
  dbus-send --session --type=method_call --dest=org.kde.plasmashell /PlasmaShell org.kde.PlasmaShell.evaluateScript \
    'string:panels().forEach(function(p){ p.widgets().forEach(function(w){ if (w.type === "org.kde.plasma.vesper") { w.remove(); } }); });' >/dev/null 2>&1 || true
fi
if command -v kpackagetool6 >/dev/null 2>&1; then
  kpackagetool6 --type Plasma/Applet --remove org.kde.plasma.vesper >/dev/null 2>&1 || true
fi
rm -rf "$PLASMOID_DIR"
rm -f "$BIN_PATH" "$DESKTOP_PATH" "$ICON_PATH"

if [[ "${1:-}" == "--purge" ]]; then
  rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/vesper" \
         "${XDG_CACHE_HOME:-$HOME/.cache}/vesper"
  echo "==> Removed config and cache (~/.config/vesper, ~/.cache/vesper)."
fi

command -v kbuildsycoca6 >/dev/null 2>&1 && kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
echo "==> Uninstalled vesper, shortcuts, Plasma 6 widget, and vault timer cleanly."
