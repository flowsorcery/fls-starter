# Shared helpers for Pico 2 W (RP2350) UF2 generation and flashing.

# Return 0 if an RP2350-capable SWD debug probe appears attached.
# Filters out onboard probes belonging to the other starter boards
# (ST-LINK 0483:* on Nucleo and USB-Serial-JTAG 303a:* on ESP32-S3).
pico2w_has_debug_probe() {
    [ "${PICO2W_FORCE_UF2:-0}" = "1" ] && return 1
    command -v probe-rs >/dev/null 2>&1 || return 1

    local probe_out
    probe_out="$(probe-rs list 2>/dev/null || true)"
    printf '%s\n' "$probe_out" \
        | grep -E '^[[:space:]]*\[[0-9]+\]:' \
        | grep -viE '(0483:|STLink|303a:|Espressif)' \
        | grep -q .
}

# Convert an RP2350 ELF binary ($1) to a UF2 image ($2) atomically via picotool.
pico2w_convert_uf2() {
    local elf="$1"
    local uf2="$2"
    local tmp="${uf2}.tmp.$$"
    picotool uf2 convert "$elf" -t elf "$tmp" -t uf2
    mv -f "$tmp" "$uf2"
}

# Check whether an RP2350 in BOOTSEL mode is accessible via picotool.
# Returns:
#   0 = RP2350 in BOOTSEL mode is ready
#   1 = no BOOTSEL device detected
#   2 = BOOTSEL device detected, but inaccessible (e.g. udev permissions)
# On return 2, the diagnostic text is stored in PICO2W_BOOTSEL_ERR.
pico2w_bootsel_status() {
    PICO2W_BOOTSEL_ERR=""
    local out
    if out="$(picotool info 2>&1)"; then
        return 0
    fi
    if printf '%s\n' "$out" | grep -qiE 'unable to connect|permission|sudo|udev'; then
        PICO2W_BOOTSEL_ERR="$out"
        return 2
    fi
    return 1
}
