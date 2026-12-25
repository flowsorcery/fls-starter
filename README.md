# `fls-starter` — Embedded Systems in Rust Starter Template

[![fls-starter CI](https://github.com/flowsorcery/fls-starter/actions/workflows/ci.yml/badge.svg)](https://github.com/flowsorcery/fls-starter/actions/workflows/ci.yml)

> **Book 1 Parity (`esp-hal 1.2`):** Book 1 readers should run `git checkout book-1-esp-hal-1.2` for exact Book 1 `esp-hal 1.2` parity across the three book boards. The `main` branch tracks `esp-hal 1.3.0+` and newer boards (such as the Waveshare ESP32-S31-Zero).

Starter project following the [*Embedded Rust with Embassy*](https://flowsorcery.com/book) four-layer architecture:
> **Embassy waits, statig decides.**

Ships with **two cooperating `.smc` hierarchical state machines** (`smc/supervisor.smc` + `smc/indicator.smc`) running live across all three supported boards (`pico2w`, `nucleo_u545` + `X-NUCLEO-67W61M1`, and `esp32s3`), with pure multi-HSM host tests in `actors/`.

- **Free Interactive Tutorials:** [flowsorcery.com/tutorials](https://flowsorcery.com/tutorials) · [User Guides](https://flowsorcery.com/guides)
- **Browser Tools:** [Studio](https://flowsorcery.com/studio) · [Web Compiler](https://flowsorcery.com/compiler) · [Workbench](https://flowsorcery.com/workbench)
- **Companion Repositories:** [fls-cookbook-1](https://github.com/flowsorcery/fls-cookbook-1) (Vol 1) · [fls-cookbook-2](https://github.com/flowsorcery/fls-cookbook-2) (Vol 2) · [flowctl](https://github.com/flowsorcery/flowctl) (CLI)

## Quick Start

```bash
# 1. Clone and enter
git clone https://github.com/flowsorcery/fls-starter my-project
cd my-project

# 2. Run pure Layer 4 host tests (single-HSM + multi-HSM + W61 driver, no hardware needed)
cargo test -p fls-actors -p edgelink-w61

# 3. Pick your board and build/flash:
cargo run-pico        # Raspberry Pi Pico 2 W (RP2350: SWD probe or USB BOOTSEL)
cargo run-u5          # ST Nucleo-U545RE-Q (STM32U545)
cargo +esp run-esp    # ESP32-S3 (requires espup toolchain + espflash)
```

> **Pico 2 W without an SWD debug probe:** `cargo run-pico` automatically uses `probe-rs` when an SWD probe is attached, and otherwise converts the ELF to `.uf2` via `picotool` and flashes over USB `BOOTSEL`. If neither a probe nor a board in `BOOTSEL` mode is detected, it prompts you to hold `BOOTSEL` while plugging in (or resetting) the board and finishes flashing automatically.
>
> **First-boot USB serial status:** On all three boards, opening the board's USB CDC-ACM serial port (e.g. `/dev/ttyACM0`, or pressing Enter while connected) prints a short boot status line with the `fls-starter` version, board name, supervisor state, and uptime.

## Supported Boards

| Board | MCU | Feature | Build Command | Notes |
| :--- | :--- | :--- | :--- | :--- |
| Raspberry Pi Pico 2 W | RP2350 (dual Cortex-M33) | `pico2w` | `cargo run-pico` | CYW43 WiFi + external GPIO LED |
| ST Nucleo-U545RE-Q | STM32U545RE (Cortex-M33) | `nucleo_u545` (+ `wifi`) | `cargo run-u5` | Default board; optional `X-NUCLEO-67W61M1` WiFi via `crates/w61` |
| ESP32-S3 DevKitC-1 | Xtensa LX7 (dual core) | `esp32s3` | `cargo +esp run-esp` | Requires `espup` toolchain + `espflash` |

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
