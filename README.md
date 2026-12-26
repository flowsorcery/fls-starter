# `fls-starter` (`custom-pcb` track) — Custom-Board & KiCad 10 Starter

> **Track:** You are on the **`custom-pcb`** branch of [`fls-starter`](https://github.com/flowsorcery/fls-starter) (latest KiCad 10 custom-PCB template on `esp-hal 1.3.0+`).
> **Pinned Version Tags:** `custom-pcb/v1.0.0` (`esp-hal 1.2`) · `custom-pcb/v1.1.0` (`esp-hal 1.3.0` + ESP32-S31-Zero edge/B2B carrier profiles).
> **Other Project Tracks:** See the [`main` branch README](https://github.com/flowsorcery/fls-starter/blob/main/README.md) for the full project selector (`main` core starter / Book 1 `v1.0.0`, `mqtt-shadow`, and `custom-pcb`).

Custom-board four-layer Embassy + `statig` firmware template inside `fls-starter`, driven by a copper-locked [`board.flsboard.json`](board.flsboard.json) profile (plus carrier templates under `boards/*.flsboard.json`) and auto-generated [`boards/src/generated_pins.rs`](boards/src/generated_pins.rs).

> **Embassy waits, statig decides.**

## Cloning This Track

```bash
# Latest maintained custom-pcb track:
git clone -b custom-pcb --single-branch https://github.com/flowsorcery/fls-starter my-pcb-project
cd my-pcb-project

# Or pin to a specific version tag:
git clone -b custom-pcb/v1.1.0 --single-branch https://github.com/flowsorcery/fls-starter my-pcb-project
```

## What This Track Adds

1. **Generated Layer 1 Pin Contract (`boards/src/generated_pins.rs`):**
   `BOARD_SLUG`, `BOARD_REV`, `MCU_FAMILY`, `NETLIST_SHA256`, and physical pin constants emitted by `fls-pcb` (`flowctl pcb generate --starter-dir .` / `flowctl pcb sync --starter-dir .`).
2. **Host-Testable Virtual Target (`virtual` feature):** Allows `fls-boards` and `fls-actors` to verify board metadata and action/event vocabulary on a host PC with zero HAL dependencies.
3. **Pluggable `McuFamilyPack` Hook (`custom_family` feature):** Entry point for generated Embassy family modules (`esp32c6`, `nrf52840`, `stm32f411`, etc.) alongside the default `esp32s3` target and Waveshare ESP32-S31-Zero edge/B2B carrier profiles (`boards/esp32s31-zero-*-carrier-n32r32.flsboard.json`).

## Quick Start

```bash
# Run pure Layer 4 host tests (zero HAL dependencies)
cargo test -p fls-actors

# Check the virtual Layer 1 BSP on host
cargo check -p fls-boards --features virtual
```

## Four-Layer Structure

| Crate | Layer | Purpose |
| :--- | :--- | :--- |
| `boards/` (`fls-boards`) | Layer 1 | `Board::init()`, `generated_pins.rs`, target HAL modules (`virtual`, `esp32s3`, `custom_family`), carrier `.flsboard.json` profiles |
| `actors/` (`fls-actors`) | Layer 4 | Pure `statig` HSMs (`BoardActor`), typed `AppEvent` / `WorkerCommand`, host tests |
| `app/` (`fls-app`) | Layers 2 & 3 | Embassy producer tasks, `Channel` spine, actor consumer loop, hardware workers |

## License

Dual-licensed under **MIT OR Apache-2.0**.
