#!/usr/bin/env bash
# A и B играют отдельные серии против одной модели. Настройки: docs/sparring.md.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ "${1:-}" != "-h" && "${1:-}" != "--help" ]]; then
  if [[ -z "${BIN_A:-}" || -z "${BIN_B:-}" ]]; then
    command -v cargo >/dev/null || PATH="/opt/homebrew/opt/rustup/bin:$PATH"
    cargo build --release --quiet --bin snake-battle
  fi
fi

exec python3 -I -B scripts/sparring/compare.py "$@"
