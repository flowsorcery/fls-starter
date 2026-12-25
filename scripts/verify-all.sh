#!/usr/bin/env bash
# Run host tests, clippy, and release builds for all supported boards.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

FLS_ESP_EXPORT="${FLS_ESP_EXPORT:-$HOME/export-esp.sh}"
FLS_ESP_TOOLCHAIN="${FLS_ESP_TOOLCHAIN:-esp}"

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
if [[ -f "$FLS_ESP_EXPORT" ]]; then
  (
    # shellcheck disable=SC1090
    source "$FLS_ESP_EXPORT"
    cd app/esp32s3
    cargo +"$FLS_ESP_TOOLCHAIN" build --release --offline
  )
else
  echo "error: $FLS_ESP_EXPORT not found; install espup toolchain (or set FLS_ESP_EXPORT) to build esp32s3" >&2
  exit 1
fi

echo "=== Build esp32s31_zero_n32r32 ==="
(cd app/esp32s31_zero_n32r32 && cargo build --release --offline)

echo "=== Build esp32s31_zero_n16r16 ==="
(cd app/esp32s31_zero_n16r16 && cargo build --release --offline)

echo "ALL CHECKS AND BUILDS PASSED"
