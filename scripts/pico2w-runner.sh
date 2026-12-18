#!/usr/bin/env bash
# Cargo runner for Raspberry Pi Pico 2 W (RP2350):
#   1. Uses probe-rs if an SWD debug probe is attached.
#   2. Otherwise builds <bin>.uf2 via picotool and flashes if BOOTSEL is ready.
#   3. If neither is detected, prompts the user to enter BOOTSEL mode and waits
#      until the board appears, then flashes the UF2.
set -euo pipefail

if [ "$#" -lt 1 ]; then
    echo "usage: $0 <elf-binary>" >&2
    exit 2
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=pico2w-common.sh
source "$SCRIPT_DIR/pico2w-common.sh"

ELF="$1"
UF2="${ELF}.uf2"

if pico2w_has_debug_probe; then
    exec probe-rs run --chip RP2350 "$ELF"
fi

if ! command -v picotool >/dev/null 2>&1; then
    echo "error: no RP2350 SWD debug probe attached and 'picotool' is not installed." >&2
    echo "Attach an SWD debug probe for probe-rs, or install picotool to build and flash .uf2 over USB BOOTSEL." >&2
    exit 1
fi

echo "No SWD debug probe attached; building UF2..."
pico2w_convert_uf2 "$ELF" "$UF2"
echo "UF2 ready: $UF2"

status=0
pico2w_bootsel_status || status=$?

if [ "$status" -eq 0 ]; then
    echo "RP2350 in BOOTSEL mode detected; flashing $UF2..."
    exec picotool load -u -v -x "$UF2" -t uf2
elif [ "$status" -eq 2 ]; then
    echo "error: RP2350 in BOOTSEL mode detected, but picotool could not open it:" >&2
    printf '%s\n' "$PICO2W_BOOTSEL_ERR" >&2
    echo "Check your udev rules for USB VID 2e8a, or flash manually with:" >&2
    echo "  sudo picotool load -u -v -x $UF2 -t uf2" >&2
    exit 1
fi

# Neither an SWD debug probe nor a BOOTSEL device is present.
if [ "${PICO2W_NO_WAIT:-0}" = "1" ] || { [ ! -t 0 ] && [ ! -t 1 ] && [ ! -t 2 ]; }; then
    echo "No RP2350 in BOOTSEL mode detected." >&2
    echo "Hold BOOTSEL while plugging in the Pico 2 W and re-run, or copy $UF2 to the RP2350 drive." >&2
    exit 1
fi

trap 'echo ""; echo "Cancelled. Flash manually anytime with: picotool load -u -v -x $UF2 -t uf2" >&2; exit 130' INT

echo ""
echo "No SWD debug probe or RP2350 in BOOTSEL mode detected."
echo "To flash over USB:"
echo "  1. Hold the BOOTSEL button on the Pico 2 W."
echo "  2. Plug in (or power-cycle/reset) the USB cable, then release BOOTSEL."
echo "Waiting for RP2350 in BOOTSEL mode (press Ctrl-C to cancel)..."

while true; do
    status=0
    pico2w_bootsel_status || status=$?
    if [ "$status" -eq 0 ]; then
        echo "RP2350 in BOOTSEL mode detected; flashing $UF2..."
        exec picotool load -u -v -x "$UF2" -t uf2
    elif [ "$status" -eq 2 ]; then
        echo "error: RP2350 in BOOTSEL mode detected, but picotool could not open it:" >&2
        printf '%s\n' "$PICO2W_BOOTSEL_ERR" >&2
        echo "Check your udev rules for USB VID 2e8a, or flash manually with:" >&2
        echo "  sudo picotool load -u -v -x $UF2 -t uf2" >&2
        exit 1
    fi
    sleep 0.5
done
