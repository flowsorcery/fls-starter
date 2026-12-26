# AGENTS.md — fls-starter

Embedded Rust project template following *The Embedded Rust Cookbook* patterns:
**Embassy waits, statig decides.**

## Architecture

This project uses the four-layer architecture from the book:

```
Layer 4 · State machines (statig HSMs)     — policy, decisions, no I/O
Layer 3 · Event channel + consumer task    — one per machine, typed events
Layer 2 · Producer tasks                   — buttons, timers, sensors, sockets
Layer 1 · Embassy HAL + BSP (boards/)      — pins, clocks, DMA, sleep
```

**Key rules** (full set in `docs/RULES.md`, checkable via `/fls-check`):

- States are durations, events are moments. No long `.await`s in handlers.
- Producers report; machines decide. Events are moments (`ButtonPressed`), not commands.
- The raw-mutex ladder: `Noop` → `ThreadMode` → `CriticalSection` (interrupt) →
  `CriticalSection` + multicore impl (cross-core). Pick the rung for your topology.
- No code outside `boards/` names a pin. `Board::init()` is the only hardware entry.
- Handlers decide; actions do. Side effects live in `on_enter_*` / `on_exit_*` actions.
- The machine is pure (no async, no pins, no clock) — testable on a host PC.
- Hardware watchdog fed on forward progress at the supervisor level.

## Project Structure

```
boards/    BSP: one cfg-gated module per board, compile_error guards
actors/    Platform-agnostic .smc-generated statig HSMs (supervisor + indicator) + message enums + pure routing helpers (host-testable)
app/       Firmware binary: main.rs (channels + consumers + workers) + .cargo/config.toml (per-board runner)
smc/       Statechart .smc sources (supervisor.smc, indicator.smc) + pre-compiled .smct (staged offline by actors/build.rs)
tools/     hal-watch/ (upstream HAL release tracker)
docs/      RULES.md (53 checkable rules with failure modes) + PATTERNS.md (quick reference)
```

## Workflow

### Adding a feature (`.smc`-first)
1. Model behavior in `smc/<name>.smc` (or extend an existing chart) and compile to `smc/<name>.smct`
2. Expose `pub mod <name>` in `actors/src/lib.rs` and pure routing/message types in `actors/src/messages.rs`
3. Verify single-HSM and multi-HSM behavior on the host in `actors/tests/` (`step_and_collect` / `tick_and_collect`)
4. Wire producers, typed channel (with explicit Rule M5 ladder comment), consumer task, and workers in `app/src/main.rs`
5. Run `/fls-check` for conformance

### Adding a new board
1. Create `boards/src/<board_name>.rs` (pattern from `nucleo_u545.rs`)
2. Add feature in `boards/Cargo.toml`
3. Add cfg-gate + compile_error in `boards/src/lib.rs`
4. Set runner in `app/.cargo/config.toml`

### Creating a state machine
Use `/fls-new-machine <name>` — scaffolds the .smc chart, generates the Rust module,
and creates a host test file.

### Reviewing code
Use `/fls-review` — checks against all 53 rules in `docs/RULES.md`.

## Commands

- `/fls-check` — architectural conformance check (all rules)
- `/fls-review` — book-aware code review (not general Rust review)
- `/fls-new-machine <name>` — scaffold a new state machine + tests
- `/fls-diagram <name>` — render a statechart diagram from .smc
- `/fls-hal-check [family|all]` — check crates.io for new HAL releases and trial-build updates

**Skill locations:** the `fls-*` skills live in `.agents/skills/` of the FlowSorcery
workspace. Invoke them by name: `/fls-check`, `/fls-review`, `/fls-new-machine`,
`/fls-diagram`, `/fls-hal-check`.

## Skills

- **fls-architect**: guides new feature design (layer placement, event vocabulary, mutex selection)
- **fls-review**: code review with book-pattern knowledge
- **fls-machine**: state machine creation and .smc authoring
- **fls-provision**: board setup, priority tables, multicore configuration
- **fls-stm32**: STM32 (`embassy-stm32`) & Nucleo-U545RE-Q expert (runs `hal_watch.py check stm32` on invocation)
- **fls-rp2350**: RP2350 (`embassy-rp` + `cyw43`) & Pico 2 W expert (runs `hal_watch.py check rp2350` on invocation)
- **fls-esp32s3**: ESP32-S3 (`esp-hal` + `esp-rtos` + `esp-radio`) & DevKitC-1 expert (runs `hal_watch.py check esp32s3` on invocation)

## Dependencies

Pinned versions (update in all Cargo.toml files together; see Appendix A of the book):
- embassy-executor, embassy-time, embassy-sync, embassy-stm32 (or your HAL)
- statig 0.4+
- defmt + defmt-rtt + panic-probe
- static_cell

## Naming Conventions

- Actions: `on_enter_<state>`, `on_exit_<state>` (matches smc-statig output)
- Events: PascalCase moments (`ButtonPressed`, `TimerElapsed`, `SampleLost`)
- Boards: `pico2w`, `esp32s3`, `esp32s31_zero_n32r32`, `esp32s31_zero_n16r16`, `nucleo_u545` (lowercase, underscore)
- Channels: `EVENTS`, `CMD`, `<NAME>_CHANNEL` (SCREAMING_SNAKE)

## Branch & Tag Release Rule

- `fls-starter` hosts multiple starter tracks on dedicated branches (`main`, `mqtt-shadow`, `custom-pcb`, plus any future `<track-slug>` branch) with immutable annotated version tags (`vMAJOR.MINOR.PATCH` on `main`, `<track-slug>/vMAJOR.MINOR.PATCH` on specialty tracks).
- Whenever a new track branch or versioned tag is created, update `main/README.md`'s **Choose Your Starting Point** table and **Version & Tag Guide** in the same release.
