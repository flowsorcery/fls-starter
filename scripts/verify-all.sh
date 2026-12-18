#!/usr/bin/env bash
# Run host tests, clippy, and release builds for all three boards.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

echo "=== Host tests ==="
cargo test --offline

echo "=== Host clippy ==="
cargo clippy --all-targets --offline -- -D warnings

echo "=== Build pico2w ==="
(cd app/pico2w && cargo build --release --offline)

echo "=== Build nucleo_u545 (default USB) ==="
(cd app/nucleo_u545 && cargo build --release --offline)

echo "=== Build nucleo_u545 (wifi) ==="
(cd app/nucleo_u545 && cargo build --release --offline --features wifi)

echo "=== Build esp32s3 ==="
if [[ -f "$HOME/export-esp.sh" ]]; then
  (
    # shellcheck disable=SC1091
    source "$HOME/export-esp.sh"
    cd app/esp32s3
    cargo +esp build --release --offline
  )
else
  echo "error: ~/export-esp.sh not found; install espup toolchain to build esp32s3" >&2
  exit 1
fi

echo "ALL CHECKS AND BUILDS PASSED"
