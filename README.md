# `fls-starter-extended` — Extended Custom-Board & Multi-Embassy Starter

> **Book 1 Parity (`esp-hal 1.2`):** Book 1 readers should run `git checkout book-1-esp-hal-1.2` for exact Book 1 `esp-hal 1.2` parity across the three book boards. The `main` branch tracks `esp-hal 1.3.0+` and newer boards (such as the Waveshare ESP32-S31-Zero).

Extended four-layer Embassy + `statig` firmware template driven by a
copper-locked [`board.flsboard.json`](board.flsboard.json) profile and
auto-generated [`boards/src/generated_pins.rs`](boards/src/generated_pins.rs).

> **Embassy waits, statig decides.**

This repository complements `fls-starter` (which stays aligned with Book 1) by
adding:

1. **Generated Layer 1 Pin Contract (`boards/src/generated_pins.rs`):**
   `BOARD_SLUG`, `BOARD_REV`, `MCU_FAMILY`, `NETLIST_SHA256`, and physical pin
   constants emitted by `fls-pcb` (`flowctl pcb generate` / `flowctl pcb sync`).
2. **Host-Testable Virtual Target (`virtual` feature):** Allows `fls-boards`
   and `fls-actors` to verify board metadata and action/event vocabulary on a
   host PC with zero HAL dependencies.
3. **Pluggable `McuFamilyPack` Hook (`custom_family` feature):** Entry point
   for generated Embassy family modules (`esp32c6`, `nrf52840`, `stm32f411`,
   etc.) alongside the default `esp32s3` target.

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
| `boards/` (`fls-boards`) | Layer 1 | `Board::init()`, `generated_pins.rs`, target HAL modules (`virtual`, `esp32s3`, `custom_family`) |
| `actors/` (`fls-actors`) | Layer 4 | Pure `statig` HSMs (`BoardActor`), typed `AppEvent` / `WorkerCommand`, host tests |
| `app/` (`fls-app`) | Layers 2 & 3 | Embassy producer tasks, `Channel` spine, actor consumer loop, hardware workers |

## License

Dual-licensed under **MIT OR Apache-2.0**.
