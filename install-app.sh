#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
BUILD_BIN="$ROOT/target/release/nexora"
APP_BIN="$HOME/.local/bin/nexora"
APP_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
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

install -d "$ICON_DIR" "$APP_DIR"
install -m644 "$ROOT/assets/nexora.svg" "$ICON_DIR/nexora.svg"
TMP_DESKTOP="$(mktemp "$APP_DIR/.nexora.XXXXXX.desktop")"
cat > "$TMP_DESKTOP" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Nexora
Comment=Центр приложений Nexora для Linux
Exec="$APP_BIN"
Icon=nexora
Terminal=false
Categories=Utility;System;
StartupNotify=true
StartupWMClass=nexora
DESKTOP
chmod 644 "$TMP_DESKTOP"
if command -v desktop-file-validate >/dev/null 2>&1; then
  desktop-file-validate "$TMP_DESKTOP"
fi
mv -f -- "$TMP_DESKTOP" "$DESKTOP_FILE"
TMP_DESKTOP=""
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APP_DIR" || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
elif command -v kbuildsycoca5 >/dev/null 2>&1; then
  kbuildsycoca5 --noincremental >/dev/null 2>&1 || true
fi
echo "Nexora Hub установлен атомарно: ярлык меню запускает $APP_BIN."
