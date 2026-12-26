# `fls-starter` — Embedded Systems in Rust Starter Template

[![fls-starter CI](https://github.com/flowsorcery/fls-starter/actions/workflows/ci.yml/badge.svg)](https://github.com/flowsorcery/fls-starter/actions/workflows/ci.yml)

Starter repository for the [*Embedded Rust with Embassy*](https://flowsorcery.com/book) four-layer architecture:
> **Embassy waits, statig decides.**

All FlowSorcery starter tracks live in this single repository. Pick the **branch** (latest maintained template) or **version tag** (immutable book/HAL snapshot) that matches your project below.

## Choose Your Starting Point (Branches & Version Tags)

| Project Type | Latest Branch | Pinned Version Tags | When to Use It |
| :--- | :--- | :--- | :--- |
| **Core Starter (Book 1 / General)** | [`main`](https://github.com/flowsorcery/fls-starter/tree/main) | `v1.0.0` (`book-1-esp-hal-1.2`), `v1.1.0` | Clean 2-HSM (`supervisor` + `indicator`) single-workspace template across 5 boards. Use **`v1.0.0`** (or `book-1-esp-hal-1.2`) for exact Book 1 `esp-hal 1.2` parity across the 3 book boards; use `main` or `v1.1.0` for `esp-hal 1.3.0+` and Waveshare ESP32-S31-Zero. |
| **MQTT v5 Shadow (Book 2 / Fleet)** | [`mqtt-shadow`](https://github.com/flowsorcery/fls-starter/tree/mqtt-shadow) | `mqtt-shadow/v1.0.0`, `mqtt-shadow/v1.1.0` | Volume 2 hybrid `.smct` offline-first MQTT v5 shadow stack with flash KV, LWT, hardware watchdog, and `fls2>` USB CLI across 5 per-board `app/<board>/` workspaces. |
| **Custom KiCad PCB (`fls-pcb`)** | [`custom-pcb`](https://github.com/flowsorcery/fls-starter/tree/custom-pcb) | `custom-pcb/v1.0.0`, `custom-pcb/v1.1.0` | Copper-locked `board.flsboard.json` + auto-generated `boards/src/generated_pins.rs` template with `virtual` host target, `custom_family` hook, and ESP32-S31-Zero carrier profiles. |

### Setting Up Your Own Project from a Branch or Tag

```bash
# 1. Clone a living track branch (latest) OR a pinned version tag:
git clone -b main --single-branch https://github.com/flowsorcery/fls-starter my-project
# Examples for other tracks or pinned versions:
# git clone -b v1.0.0 --single-branch https://github.com/flowsorcery/fls-starter my-book1-project
# git clone -b mqtt-shadow --single-branch https://github.com/flowsorcery/fls-starter my-mqtt-project
# git clone -b custom-pcb --single-branch https://github.com/flowsorcery/fls-starter my-pcb-project

cd my-project

# 2. Detach from fls-starter (and leave tag detached-HEAD state) before committing your own firmware:
rm -rf .git && git init && git add . && git commit -m "init: start from fls-starter"
# Or, if you want to keep fls-starter as a read-only upstream remote (works from any branch or tag):
# git checkout -B my-firmware && git remote rename origin upstream
```

Already cloned the full repository? Switch tracks or tags at any time:
```bash
git fetch origin --tags
git checkout mqtt-shadow        # switch to latest MQTT v5 shadow track
git checkout v1.0.0             # inspect exact Book 1 esp-hal 1.2 snapshot
```

### Version & Tag Guide

Tags follow `vMAJOR.MINOR.PATCH` on `main` and `<track>/vMAJOR.MINOR.PATCH` on specialty branches so version numbers never collide as new tracks are added:

- **`v1.0.0`** (alias: **`book-1-esp-hal-1.2`**) — Exact Book 1 parity (`esp-hal 1.2`, 3 book boards: `pico2w`, `nucleo_u545`, `esp32s3`; legacy crate version `0.1.1`).
- **`v1.1.0`** — Core starter upgraded to `esp-hal 1.3.0`, adding Waveshare ESP32-S31-Zero (`N32R32`/`N16R16`) and unified multi-track README (`Cargo.toml` version `1.1.0`).
- **`mqtt-shadow/v1.0.0`** — Volume 2 hybrid `.smct` MQTT v5 shadow baseline on `esp-hal 1.2` across the 3 book boards.
- **`mqtt-shadow/v1.1.0`** — MQTT v5 shadow upgraded to `esp-hal 1.3.0` with ESP32-S31-Zero `N32R32`/`N16R16` prod targets and `fls-starter` `1.1.0` branding.
- **`custom-pcb/v1.0.0`** — KiCad 10 `board.flsboard.json` + `generated_pins.rs` + `virtual`/`custom_family` template on `esp-hal 1.2`.
- **`custom-pcb/v1.1.0`** — Custom PCB starter upgraded to `esp-hal 1.3.0` with ESP32-S31-Zero edge & B2B carrier templates and `fls-starter` `1.1.0` branding.

---

## Core Starter (`main` branch)

Ships with **two cooperating `.smc` hierarchical state machines** (`smc/supervisor.smc` + `smc/indicator.smc`) running live across all five supported boards (`pico2w`, `nucleo_u545` + `X-NUCLEO-67W61M1`, `esp32s3`, `esp32s31_zero_n32r32`, and `esp32s31_zero_n16r16`), with pure multi-HSM host tests in `actors/`.

- **Free Interactive Tutorials:** [flowsorcery.com/tutorials](https://flowsorcery.com/tutorials) · [User Guides](https://flowsorcery.com/guides)
- **Browser Tools:** [Studio](https://flowsorcery.com/studio) · [Web Compiler](https://flowsorcery.com/compiler) · [Workbench](https://flowsorcery.com/workbench)
- **Companion Repositories:** [fls-cookbook-1](https://github.com/flowsorcery/fls-cookbook-1) (Vol 1) · [fls-cookbook-2](https://github.com/flowsorcery/fls-cookbook-2) (Vol 2) · [flowctl](https://github.com/flowsorcery/flowctl) (CLI)

## Quick Start

```bash
# 1. Run pure Layer 4 host tests (single-HSM + multi-HSM + W61 driver, no hardware needed)
cargo test -p fls-actors -p edgelink-w61

# 2. Pick your board and build/flash:
cargo run-pico          # Raspberry Pi Pico 2 W (RP2350: SWD probe or USB BOOTSEL)
cargo run-u5            # ST Nucleo-U545RE-Q (STM32U545)
cargo +esp run-esp      # ESP32-S3 (requires espup toolchain + espflash)
cargo run-s31-n32r32    # Waveshare ESP32-S31-Zero N32R32 (32 MB flash / 32 MB PSRAM)
cargo run-s31-n16r16    # Waveshare ESP32-S31-Zero N16R16 (16 MB flash / 16 MB PSRAM)
```

> **Pico 2 W without an SWD debug probe:** `cargo run-pico` automatically uses `probe-rs` when an SWD probe is attached, and otherwise converts the ELF to `.uf2` via `picotool` and flashes over USB `BOOTSEL`. If neither a probe nor a board in `BOOTSEL` mode is detected, it prompts you to hold `BOOTSEL` while plugging in (or resetting) the board and finishes flashing automatically.
>
> **First-boot USB serial status:** Opening the board's USB CDC-ACM serial port (e.g. `/dev/ttyACM0`, or pressing Enter while connected) prints a short boot status line with the `fls-starter` version, board name, supervisor state, and uptime.

## Supported Boards

| Board | MCU | Feature | Build / Flash Command | Notes |
| :--- | :--- | :--- | :--- | :--- |
| Raspberry Pi Pico 2 W | RP2350 (dual Cortex-M33) | `pico2w` | `cargo run-pico` | CYW43 WiFi + external GPIO LED |
| ST Nucleo-U545RE-Q | STM32U545RE (Cortex-M33) | `nucleo_u545` (+ `wifi`) | `cargo run-u5` | Default board; optional `X-NUCLEO-67W61M1` WiFi via `crates/w61` |
| ESP32-S3 DevKitC-1 | Xtensa LX7 (dual core) | `esp32s3` | `cargo +esp run-esp` | Requires `espup` toolchain + `espflash` |
| Waveshare ESP32-S31-Zero N32R32 | ESP32-S31 (dual RISC-V) | `esp32s31_zero_n32r32` | `cargo run-s31-n32r32` | 32 MB flash / 32 MB PSRAM; onboard WS2812 RGB LED |
| Waveshare ESP32-S31-Zero N16R16 | ESP32-S31 (dual RISC-V) | `esp32s31_zero_n16r16` | `cargo run-s31-n16r16` | 16 MB flash / 16 MB PSRAM; onboard WS2812 RGB LED |

*(Book 1 readers following the printed three-board setup on `esp-hal 1.2` should check out tag `v1.0.0` or `book-1-esp-hal-1.2`.)*

## Four-Layer Architecture & Multi-HSM `.smc` Workflow

```text
boards/ ──▶ producers ──▶ SUPERVISOR_EVENTS ──▶ supervisor.smc ──▶ INDICATOR_EVENTS ──▶ indicator.smc ──▶ LED_CMD ──▶ led_worker
  L1            L2                L3                  L4                  L3                  L4             L3           L2
```

| Directory | Layer | Purpose |
| :--- | :--- | :--- |
| `boards/` | Layer 1 | Compile-time BSP selection, pin maps, `Board::init()` |
| `crates/w61/` | Layer 1 | Host-testable SPI-sync AT driver for `X-NUCLEO-67W61M1` WiFi |
| `app/` | Layers 2 & 3 | Producer tasks, typed channels, consumer loops (`step_and_collect`), hardware workers |
| `actors/` | Layer 4 | Pure `.smc`-generated HSMs (`supervisor`, `indicator`), message enums, pure routing helpers, host tests |
| `smc/` | Spec & Codegen | `supervisor.smc` + `indicator.smc` sources and pre-compiled `.smct` modules |
| `docs/` | Reference | `RULES.md` (53 architectural rules with failure modes) and `PATTERNS.md` |
| `tools/hal-watch/` | Maintenance | Upstream HAL version tracker |

### Editing an Existing `.smc` Statechart
`smc/*.smc` is the single source of truth for Layer 4 behavior; `actors/build.rs` stages every `smc/*.smct` into `$OUT_DIR/<name>.rs` so builds work completely offline. When you edit `smc/supervisor.smc` or `smc/indicator.smc`:
1. Inspect or edit your chart in [FlowSorcery Studio](https://flowsorcery.com/studio), compile it in the free [FlowSorcery Compiler](https://flowsorcery.com/compiler), or simulate it in [FlowSorcery Workbench](https://flowsorcery.com/workbench).
2. Or compile from the command line with `flowctl compile smc/<name>.smc --out smc/<name>.smct` and run `cargo test -p fls-actors`.

### Adding Another `.smc` HSM to Your System
1. **Model the subsystem** in `smc/<name>.smc` (states are durations; events are moments; use `after` for declarative timers) and compile it to `smc/<name>.smct`. `actors/build.rs` automatically discovers and stages every `smc/*.smct`.
2. **Expose the module** in `actors/src/lib.rs` with `pub mod <name> { include!(concat!(env!("OUT_DIR"), "/<name>.rs")); }`.
3. **Add pure routing** in `actors/src/messages.rs` mapping upstream actions/events into `<name>::HsmEvent` and `<name>` actions into typed worker commands (zero HAL imports).
4. **Prove the interaction on your PC** by adding a multi-HSM test in `actors/tests/system_test.rs` using `step_and_collect()` and `tick_and_collect()`.
5. **Wire the channel and consumer task** in `app/src/main.rs` (one typed `Channel` with an explicit raw-mutex ladder comment per Rule M5, one consumer task driving `step_and_collect()` and optional `active_delay_us`).

See [docs/ADDING_AN_HSM.md](docs/ADDING_AN_HSM.md) for the complete worked example (matching Book 1 Recipe 8.4) adding a third cooperating `alerter.smc` HSM across all five files.

## Contributing

Contributions, board ports, and statechart improvements are warmly welcome! Please keep Layer 4 machines pure and synchronous, keep pin names inside `boards/`, and verify `cargo test -p fls-actors -p edgelink-w61` passes before opening a pull request.

## License

Dual-licensed under **MIT OR Apache-2.0**. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
