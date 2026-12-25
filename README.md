# `fls-starter-2` — Embedded Rust Starter with Hybrid MQTT Shadow (Private)

> **Book 1 Parity (`esp-hal 1.2`):** Book 1 readers should run `git checkout book-1-esp-hal-1.2` for exact Book 1 `esp-hal 1.2` parity across the three book boards. The `main` branch tracks `esp-hal 1.3.0+` and newer boards (such as the Waveshare ESP32-S31-Zero).

Private Volume 2-track fork of `fls-starter` (keeping `fls-starter` aligned with Book 1). Combines `fls-starter`'s static **`.smct` (`statig`)** workflow with the full Book 2 Chapter 12 **offline-first MQTT v5 shadow** stack across all three supported boards (`pico2w`, `nucleo_u545` + optional `wifi`, and `esp32s3`).

> **Embassy waits, statig decides.**

## What Is Included (Hybrid Shadow Model)

Like `smc-svc-starter`, the MQTT shadow splits **policy** from **data and I/O** — and both sides are editable:

- **Editable `.smc` HSM ([`smc/shadow.smc`](smc/shadow.smc) → `smc/shadow.smct`):** Compiled statically with `smc-statig` (zero heap, no `fls-hsm-nostd` / `.smcb` runtime). Models `Offline::{LocalOnly, Buffering}` and `Online::{Synced, Converging, Draining}` with guards `has_buffered`, `has_delta`, `delta_valid` and actions `led_off`, `led_on`, `led_toggle`, `publish_birth`, `publish_reported`, `record_refused`.
- **Pure `#![no_std]` Rust shadow domain ([`actors/src/shadow_agent.rs`](actors/src/shadow_agent.rs)):**
  - `ShadowAgentHost` wrapping the generated `crate::shadow::HsmRuntime`
  - `ShadowDocument` (`ConfigSection`, `PolicySection`, `HealthSection`), `ShadowReconciler`, monotonic `revn`, and `RefusedMemo` (breaks retained bad-revision loops across reconnects and reboots)
  - CRC32-protected wire codecs (`ShadowStateRecord`, `RefusedMemo`)
  - `CommandDedupRing<16>` (at-most-once `/cmd` execution)
  - `OfflineRing<16>` (FIFO telemetry store-and-forward with counted eviction)
  - Stack-allocated `LwtSpec` + `ShadowTopics` (`fls/<site>/<class>/<uid>/{status,shadow/desired,shadow/reported,cmd,cmd/ack,telemetry}`)
  - Compact JSON/token parsers & formatters and `fls2> ` USB CLI parser
- **Baseline starter HSMs preserved:** `smc/supervisor.smc` and `smc/indicator.smc` (plus `actors/src/messages.rs` and their host tests) remain in `actors/` ready to wire alongside `shadow`.
- **Full Layer 1 & Layer 2 board stack (`boards/`, `app/{pico2w,nucleo_u545,esp32s3}/`):**
  - `rust-mqtt 0.6` v5 with real `WillOptions` LWT and retained birth (WiFi on Pico 2 W / ESP32-S3, USB CDC-ACM Port 2 or optional `X-NUCLEO-67W61M1` WiFi on Nucleo-U545RE-Q)
  - Asynchronous `storage_worker` using `sequential-storage` flash KV (`KV_KEY_SHADOW_STATE = 20`, `KV_KEY_SHADOW_REFUSED = 21`)
  - Hardware watchdog (`wdt_task`), silicon UID topics (`ChipUid`), sensor/button tasks, and `fls2> ` USB console (`help`, `status`, `desired`, `cmd`, `offline`, `online`, `sample`, `clear-refused`, `reboot`)
  - Bounded 16 KiB `TlsfHeap` on ARM (`pico2w`, `nucleo_u545`) / 32 KiB on `nucleo_u545 --features wifi` / `esp-alloc` on `esp32s3`

## Quick Start

```bash
# 1. Run all Layer 4 & driver host tests (no hardware required)
cargo test
cargo clippy --all-targets -- -D warnings

# 2. Build (or `run`) a board target:
(cd app/pico2w && cargo build --release)
(cd app/nucleo_u545 && cargo build --release)
(cd app/nucleo_u545 && cargo build --release --features wifi)
(cd app/esp32s3 && source ~/export-esp.sh && cargo +esp build --release)
```

*(Or run `./scripts/verify-all.sh` to execute host tests, `clippy`, and all four board builds.)*

## Directory Layout

| Directory | Layer | Purpose |
| :--- | :--- | :--- |
| `smc/` | Spec & Codegen | `shadow.smc`, `supervisor.smc`, `indicator.smc` and pre-compiled `.smct` modules |
| `actors/` | Layer 4 | Pure `#![no_std]` HSMs, `shadow_agent.rs`, `messages.rs`, and host tests (including `tlsf_shadow`) |
| `boards/` | Layer 1 | Volume 2 BSP (`fls-boards`): `pico2w-prod`, `nucleo-prod` (+ `nucleo-wifi`), `esp32s3-prod` |
| `crates/` | Layer 1 | `fls-board-contracts` and `edgelink-w61` (`X-NUCLEO-67W61M1` SPI WiFi driver) |
| `app/pico2w/` | Layers 2 & 3 | RP2350 firmware (`thumbv8m.main-none-eabihf`, CYW43 + `embassy-net` + `rust-mqtt` + flash) |
| `app/nucleo_u545/` | Layers 2 & 3 | STM32U545 firmware (`thumbv8m.main-none-eabihf`, USB CDC-ACM Port 2 or `--features wifi`) |
| `app/esp32s3/` | Layers 2 & 3 | ESP32-S3 firmware (`xtensa-esp32s3-none-elf`, `esp` toolchain, `esp-radio` + `rust-mqtt` + flash) |
| `scripts/` | Tooling | `compile-smc.sh`, `verify-all.sh`, and `pico2w-*.sh` linker/runner helpers |

Each board crate under `app/` is its own standalone Cargo workspace with its own `.cargo/config.toml` and `Cargo.lock` so ARM (`stable`) and Xtensa (`esp` + `build-std = ["core", "alloc"]`) builds never collide on feature unification or allocator globals.

## Editing `smc/shadow.smc`

1. Edit `smc/shadow.smc` (e.g., to add a state, guard, or `after` timer).
2. Recompile `smc/*.smct` with `--log defmt`:
   ```bash
   SMC_STATIG=/path/to/smc-statig ./scripts/compile-smc.sh
   ```
   *(Or validate without writing via `./scripts/compile-smc.sh --check`.)*
3. If you added or renamed actions or guards, update `ShadowAction::from_name` and `ShadowAgentHost::dispatch` in `actors/src/shadow_agent.rs`.
4. To add config fields or change validation bounds, edit `ConfigSection` and `ShadowStateRecord` (with its wire codec/CRC32) in `actors/src/shadow_agent.rs`.
5. Run `cargo test` and rebuild your target board.

## OTA Notes (`.smct`)

Because `fls-starter-2` compiles `smc/*.smc` to static **`.smct`** Rust modules (rather than `.smcb` binary tables):
- Any change to `smc/shadow.smc`, `ConfigSection`, or Rust handlers ships as a **full A/B firmware OTA**.
- Keep persisted flash record layouts backward-compatible or versioned across firmware upgrades, and confirm the A/B boot slot only after `storage_worker` loads persisted shadow state and `RefusedMemo` cleanly.

## License

Dual-licensed under **MIT OR Apache-2.0**. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
