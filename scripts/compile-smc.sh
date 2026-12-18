#!/usr/bin/env bash
# Compile smc/*.smc charts into smc/*.smct using smc-statig (or flowctl).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SMC_STATIG="${SMC_STATIG:-smc-statig}"
CHECK_ONLY=0

if [[ "${1:-}" == "--check" ]]; then
  CHECK_ONLY=1
fi

if command -v "$SMC_STATIG" >/dev/null 2>&1; then
  for f in "$ROOT"/smc/*.smc; do
    stem="$(basename "$f" .smc)"
    mod_name="${stem//-/_}"
    if [[ "$CHECK_ONLY" -eq 1 ]]; then
      "$SMC_STATIG" "$f" --check
    else
      "$SMC_STATIG" "$f" -o "$ROOT/smc/${stem}.smct" -n "$mod_name" --log defmt
    fi
  done
elif command -v flowctl >/dev/null 2>&1; then
  if [[ "$CHECK_ONLY" -eq 1 ]]; then
    echo "error: --check requires smc-statig (set SMC_STATIG=/path/to/smc-statig)" >&2
    exit 1
  fi
  for f in "$ROOT"/smc/*.smc; do
    stem="$(basename "$f" .smc)"
    flowctl compile "$f" --out "$ROOT/smc/${stem}.smct"
  done
else
  echo "error: neither '$SMC_STATIG' nor 'flowctl' found on PATH." >&2
  echo "       Set SMC_STATIG=/path/to/smc-statig or compile via https://flowsorcery.com/compiler." >&2
  exit 1
fi
