#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
BUILD_BIN="$ROOT/target/release/nexora"
APP_BIN="$HOME/.local/bin/nexora"
APP_DIR="$HOME/.local/share/applications"
HUB_ICON_NAME="nexora-hub"
SCALABLE_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
PIXMAP_DIR="$HOME/.local/share/icons/hicolor/512x512/apps"
DESKTOP_FILE="$APP_DIR/nexora.desktop"

if [[ ! -x "$BUILD_BIN" ]]; then
  if ! command -v cargo >/dev/null 2>&1; then
    echo "Не найдена сборка Nexora. Установите Rust и Cargo, затем выполните cargo build --release." >&2
    exit 1
  fi
  (cd "$ROOT" && cargo build --release)
fi

BIN_PARENT="$(dirname "$APP_BIN")"
install -d "$BIN_PARENT"
TMP_BIN="$(mktemp "$BIN_PARENT/.nexora-bin.XXXXXX")"
TMP_DESKTOP=""
cleanup() {
  [[ -z "${TMP_BIN:-}" || ! -e "$TMP_BIN" ]] || rm -f -- "$TMP_BIN"
  [[ -z "${TMP_DESKTOP:-}" || ! -e "$TMP_DESKTOP" ]] || rm -f -- "$TMP_DESKTOP"
}
trap cleanup EXIT

# Stage into the destination directory and atomically rename so an already running Hub
# keeps executing its previous inode and a new start sees the complete new binary.
install -m755 "$BUILD_BIN" "$TMP_BIN"
mv -f -- "$TMP_BIN" "$APP_BIN"
TMP_BIN=""

# Install Hub's own original icon under its own icon name (not icon names of app packages).
install -d "$SCALABLE_DIR" "$PIXMAP_DIR" "$APP_DIR"
install -m644 "$ROOT/assets/brand/nexora-hub.svg" "$SCALABLE_DIR/$HUB_ICON_NAME.svg"
install -m644 "$ROOT/assets/brand/nexora-hub.png" "$PIXMAP_DIR/$HUB_ICON_NAME.png"

TMP_DESKTOP="$(mktemp "$APP_DIR/.nexora.XXXXXX.desktop")"
cat > "$TMP_DESKTOP" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Nexora Hub
GenericName=Центр приложений
Comment=Установка, обновление и запуск проверенных приложений
Exec="$APP_BIN"
Icon=$HUB_ICON_NAME
Terminal=false
Categories=Utility;System;
Keywords=apps;packages;hub;nexora;
StartupNotify=true
StartupWMClass=nexora
DESKTOP
chmod 644 "$TMP_DESKTOP"
if command -v desktop-file-validate >/dev/null 2>&1; then
  desktop-file-validate "$TMP_DESKTOP"
fi
mv -f -- "$TMP_DESKTOP" "$DESKTOP_FILE"
TMP_DESKTOP=""
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f "$HOME/.local/share/icons/hicolor" || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APP_DIR" || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
elif command -v kbuildsycoca5 >/dev/null 2>&1; then
  kbuildsycoca5 --noincremental >/dev/null 2>&1 || true
fi
echo "Nexora Hub установлен атомарно: ярлык меню запускает $APP_BIN и использует значок $HUB_ICON_NAME."
