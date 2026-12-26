# FlowSorcery Patterns Quick Reference

One-page cheat sheet for the patterns used in this template.

## The Four Layers
```
L4  State machine (statig)          policy — what should happen
L3  Event channel + consumer task   the spine — typed events, one consumer
L2  Producer tasks                  buttons, timers, sensors → events
L1  Embassy HAL + BSP (boards/)     pins, clocks, DMA, sleep
```

## The Raw-Mutex Ladder
```
1 task sequential        → NoopRawMutex
cooperative, thread-mode  → ThreadModeRawMutex
any interrupt context     → CriticalSectionRawMutex     ← most common
cross-CPU-core            → CriticalSectionRawMutex + multicore impl
```

## RTC (Run-to-Completion)
```
✅ State handler: decide → Transition(State::next())
❌ State handler: Timer::after(500ms).await → Transition(...)

✅ Producer task: with_timeout(2s, read()).await → send(Ok/Timeout)
❌ Producer task: read().await... (no timeout = can hang forever)
```

## Send Policy
```
send().await   ← commands (must not lose): Abort, Connect, Commit
try_send()     ← samples (must not stale): readings, heartbeats, telemetry
```

## Action Naming
```rust
#[state(entry_action = "on_enter_running", exit_action = "on_exit_running")]
fn running(&mut self, event: &AppEvent) -> Outcome<State> { ... }

#[action]
fn on_enter_running(&mut self) { /* hardware on, status update */ }
```

## Superstate Pattern
```rust
#[superstate]
fn operational(&mut self, event: &AppEvent) -> Outcome<State> {
    match event {
        AppEvent::BatteryLow => Transition(State::low_power()),  // caught from ANY child
        AppEvent::ButtonPressed => Transition(State::idle()),     // cancel from anywhere
        _ => Super,
    }
}
```

## Guard Pattern
```rust
AppEvent::Timeout => {
    self.attempts += 1;
    if self.attempts < 3 { Transition(State::retry()) }
    else                 { Transition(State::failed()) }
}
```

## State-Local Storage
```rust
#[state]
fn countdown(remaining: &mut u8, event: &AppEvent) -> Outcome<State> {
    match event {
        AppEvent::Tick if *remaining > 0 => { *remaining -= 1; Handled }
        AppEvent::Tick                    => Transition(State::done()),
        _ => Super,
    }
}
// Entry action initializes: *remaining = 10
// Re-entry re-initializes (fresh count by construction)
// No Option<u8> needed — the data exists iff the state does
```

## Commit/Discard
```rust
#[state(superstate = "menu")]
fn editing(draft: &mut u16, event: &AppEvent) -> Outcome<State> {
    match event {
        AppEvent::Confirm => { /* write shared storage */ Transition(State::choosing()) }
        AppEvent::Cancel  => Transition(State::choosing()),  // draft evaporates — no cleanup!
        _ => Super,
    }
}
```

## BSP Pattern
```rust
// boards/src/lib.rs
#[cfg(feature = "my_board")]
pub mod my_board;

pub struct Board;
impl Board {
    pub async fn init(spawner: Spawner) -> BoardPeripherals {
        #[cfg(feature = "my_board")]
        return my_board::init(spawner).await;
    }
}
```

## Producer Template
```rust
#[embassy_executor::task]
async fn button_task(mut button: ExtiInput<'static>) {
    loop {
        button.wait_for_any_edge().await;
        Timer::after(Duration::from_millis(20)).await;  // debounce
        if button.is_low() {
            let _ = EVENTS.try_send(AppEvent::ButtonPressed);
        }
    }
}
```

## Consumer Template
```rust
#[embassy_executor::task]
async fn machine_task() {
    let mut sm = MyHsm::default().state_machine();
    loop {
        let event = EVENTS.receive().await;
        sm.handle(&event);
        // watchdog.pet() goes here
    }
}
```

## SMC DSL v4.0 Additions (`smc v4;`)
Opt into v4.0 per chart by adding `smc v4;` at the top of the `.smc` file (v3.2 charts
stay untouched and byte-identical in `.smcb`):
```text
var attempts: u8 = 0;         // ≤ 16 vars (bool, u8, u16, u32, i32); saturating ops
event sample(mv: i32);        // ≤ 4 fields; external/producer-dispatched only
action set_pwm(duty: u8);     // ≤ 4 fields; exhaustive pub enum Action
Try => Backoff : timeout [attempts < 3] / attempts += 1;
Try => Failed  : timeout [else] / set_pwm(0);
Active => Active : every 250ms / blink_toggle;   // ≤ 8 concurrent active timers
```
- Undeclared boolean guards default safely to `false` under `smc v4;`.
- Composite-level `after <dur>` survives internal substate transitions until exit.
- Review **Determinism & Footprint** in Studio / `/compiler` for RTC depth, RAM bytes,
  and safety advisories (`DEAD_STATE`, `UNHANDLED_FAULT`, `DWELL_NO_TIMEOUT`, etc.).

## Preemptive Execution Tiers (`Normal` / `High` / `Core 1`)
Workbench exports up to three simultaneous Embassy domains (remote coordinators emit
only when occupied):
```text
Core 0 · Normal   thread-mode Executor; owns BOARD_CELL & io_producer_task
Core 0 · High     InterruptExecutor; pure policy, proxies HW ops to Normal
Core 1 · Parallel second-core Executor (dual-core boards); proxies HW ops to Normal
```
- **Per-board `Core 0 · High` IRQs:** `nucleo_u545` `TIM7` (`Priority::P6`, legacy
  `core: 1` aliases here); `pico2w` `SWI_IRQ_1` (`Priority::P2`); `esp32s3` and
  `esp32s31_zero_*` `esp_rtos::embassy::InterruptExecutor<2>` on `FROM_CPU_INTR2`
  (`Priority::Priority2`); custom KiCad PCB packs via `McuFamilyPack.interrupt_executor`.
- **Cross-domain channels:** Auto-promote to `CriticalSectionRawMutex`; routes from
  `High → Normal` must be non-blocking (`DropNewest` / `DropOldest` — explicit `Block`
  returns HTTP `422`, legacy `nucleo_u545` `core: 1` `Block` downgrades with warning).
