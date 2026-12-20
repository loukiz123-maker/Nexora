#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"
if [[ -x "$ROOT/target/release/nexora" ]]; then
  exec "$ROOT/target/release/nexora" "$@"
fi
if command -v cargo >/dev/null 2>&1; then
  exec cargo run --release -- "$@"
fi
echo "Не найдена сборка Nexora и команда Cargo. Сначала соберите приложение командой cargo build --release." >&2
exit 1
