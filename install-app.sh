#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
APP="$ROOT/target/release/nexora"
if [[ ! -x "$APP" ]]; then
  if ! command -v cargo >/dev/null 2>&1; then
    echo "Не найдена сборка Nexora. Установите Rust и Cargo, затем выполните cargo build --release." >&2
    exit 1
  fi
  (cd "$ROOT" && cargo build --release)
fi
mkdir -p "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor/scalable/apps"
cp "$ROOT/assets/nexora.svg" "$HOME/.local/share/icons/hicolor/scalable/apps/nexora.svg"
cat > "$HOME/.local/share/applications/nexora.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Nexora
Comment=Центр приложений для Arch Linux и CachyOS
Exec=$APP
Icon=$HOME/.local/share/icons/hicolor/scalable/apps/nexora.svg
Terminal=false
Categories=Development;Utility;
StartupNotify=true
DESKTOP
chmod 644 "$HOME/.local/share/applications/nexora.desktop"
echo "Ярлык Nexora установлен в меню приложений."
