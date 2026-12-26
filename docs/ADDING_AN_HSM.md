# Adding a New `.smc` HSM to `fls-starter`

This guide mirrors **Recipe 8.4** in *Embedded Rust with Embassy* (Volume 1). It walks
through adding a third cooperating hierarchical state machine—`smc/alerter.smc`—beside
the two machines that ship in `fls-starter` (`smc/supervisor.smc` and
`smc/indicator.smc`), without touching `boards/` or `actors/build.rs`.

## What You Will Add

`alerter.smc` models fault escalation as pure Layer 4 policy:

- On `fault_detected` (routed from `supervisor.smc`'s `on_enter_fault`), it enters
  `Active.Warning`, emits `alert_chirp`, and starts a declarative `after 5s` timer.
- If five seconds pass without recovery, it transitions to `Active.Escalated` and emits
  `alert_escalate`.
- On `fault_cleared` (routed from `on_enter_idle`, `on_enter_running`, or
  `on_enter_low_power`), superstate `Active` exits cleanly from *either* child, emits
  `alert_clear`, and cancels the pending timer.

```text
boards/ -> producers -> SUPERVISOR_EVENTS -> supervisor.smc
                                                │      │
       led_worker <- LED_CMD <- indicator.smc ◀─┘      └─▶ ALERTER_EVENTS -> alerter.smc
```

---

## Step 1: Author `smc/alerter.smc` and Compile `smc/alerter.smct`

Create `smc/alerter.smc`:

```smc
// Alerter HSM — escalates unacknowledged faults after 5 seconds.
// Superstate `Active` owns teardown (`fault_cleared`) and `exit/ alert_clear`.

initial;
Quiet;

Active: exit/ alert_clear {
  Warning   : entry/ alert_chirp;
  Escalated : entry/ alert_escalate;

  Warning => Escalated : after 5s;
}

initial => Quiet;

Quiet  => Active.Warning : fault_detected;
Active => Quiet          : fault_cleared;
```

Compile `smc/alerter.smc` into `smc/alerter.smct` using the free
[FlowSorcery Web Compiler](https://flowsorcery.com/compiler) (or inspect the statechart in
[FlowSorcery Studio](https://flowsorcery.com/studio)), or from the command line:

```bash
flowctl compile smc/alerter.smc --out smc/alerter.smct
```

Leave `actors/build.rs` unchanged—it scans `../smc/` for every `*.smct` file and stages
each one into `$OUT_DIR/<name>.rs` automatically (and emits a `cargo:warning` whenever a
`.smc` file is newer than its `.smct`).

---

## Step 2: Expose the Module in `actors/src/lib.rs`

Add `pub mod alerter` beside `supervisor` and `indicator`, and re-export the routing
helpers from Step 3:

```rust
#[allow(
    dead_code,
    unused_variables,
    unused_mut,
    non_camel_case_types,
    non_snake_case,
    clippy::too_many_arguments,
    clippy::type_complexity
)]
pub mod alerter {
    include!(concat!(env!("OUT_DIR"), "/alerter.rs"));
}

pub use messages::{
    alerter_action_to_command, indicator_action_to_command, route_supervisor_action,
    route_supervisor_to_alerter, status_name, supervisor_status_code, AlertCommand, AppEvent,
    SupervisorDriver, WorkerCommand,
};
```

---

## Step 3: Add Pure Layer 4 Routing in `actors/src/messages.rs`

Keep event translation and command mapping pure (zero channels, zero HAL imports) so host
tests exercise the exact same code as firmware:

```rust
use crate::{alerter, indicator, supervisor};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertCommand {
    Chirp,
    Escalate,
    Clear,
}

/// Route a `supervisor.smc` action name into a typed event for `alerter.smc`.
pub fn route_supervisor_to_alerter(action: &str) -> Option<alerter::HsmEvent> {
    match action {
        "on_enter_fault" => Some(alerter::HsmEvent::FaultDetected),
        "on_enter_idle" | "on_enter_running" | "on_enter_low_power" => {
            Some(alerter::HsmEvent::FaultCleared)
        }
        _ => None,
    }
}

/// Translate an `alerter.smc` action name into a typed alert command.
pub fn alerter_action_to_command(action: &str) -> Option<AlertCommand> {
    match action {
        "alert_chirp" => Some(AlertCommand::Chirp),
        "alert_escalate" => Some(AlertCommand::Escalate),
        "alert_clear" => Some(AlertCommand::Clear),
        _ => None,
    }
}
```

> **Scaling tip:** Once your project grows to three or four cooperating HSMs—like the
> multi-HSM maker builds in the [FlowSorcery Community Catalog](https://flowsorcery.com/catalog)—extract
> your multi-machine routing helpers into `actors/src/coordinator.rs` so `messages.rs`
> stays focused on event and command enums.

---

## Step 4: Prove Three-HSM Cooperation on Your PC (`actors/tests/system_test.rs`)

Update `use fls_actors::{ ... }` at the top of `actors/tests/system_test.rs` to import
`alerter`, `alerter_action_to_command`, `route_supervisor_to_alerter`, and
`AlertCommand`. Extend `SystemHarness` with:

- Fields `alerter: alerter::HsmRuntime` and `alert_commands: Vec<AlertCommand>`.
- Initial startup drain in `boot()`: `let (al_init, al_n) = harness.alerter.drain_actions();`
  followed by `harness.record_alerter_actions(&al_init[..al_n]);`.
- `self.alert_commands.clear();` inside `send_supervisor()` (beside
  `self.led_commands.clear();`) and inside `tick_alerter_us()`, so stale commands from an
  earlier step never leak into the next assertion.
- Forwarding via `route_supervisor_to_alerter(action)` inside `route_supervisor_actions()`
  and a `tick_alerter_us(delta_us)` helper calling `self.alerter.tick_and_collect(delta_us)`.

Then verify both five-second escalation and early cancellation:

```rust
#[test]
fn fault_chirps_then_escalates_after_5s_and_clears_on_recovery() {
    let mut sys = SystemHarness::boot();

    sys.send_supervisor(supervisor::HsmEvent::ButtonPressed);
    sys.supervisor.set_slot("value", 4500).expect("value slot");
    sys.send_supervisor(supervisor::HsmEvent::Sample);

    assert_eq!(sys.alerter.snapshot().leaf_state, "Warning");
    assert_eq!(sys.alerter.snapshot().active_delay_us, Some(5_000_000));
    assert_eq!(sys.alert_commands, vec![AlertCommand::Chirp]);

    assert!(sys.tick_alerter_us(5_000_000));
    assert_eq!(sys.alerter.snapshot().leaf_state, "Escalated");
    assert_eq!(sys.alerter.snapshot().active_delay_us, None);
    assert_eq!(sys.alert_commands, vec![AlertCommand::Escalate]);

    sys.send_supervisor(supervisor::HsmEvent::ButtonPressed);
    assert_eq!(sys.alerter.snapshot().leaf_state, "Quiet");
    assert_eq!(sys.alerter.snapshot().active_delay_us, None);
    assert_eq!(sys.alert_commands, vec![AlertCommand::Clear]);
}

#[test]
fn early_recovery_cancels_escalation_timer() {
    let mut sys = SystemHarness::boot();

    sys.send_supervisor(supervisor::HsmEvent::ButtonPressed);
    sys.supervisor.set_slot("value", 4500).expect("value slot");
    sys.send_supervisor(supervisor::HsmEvent::Sample);

    sys.send_supervisor(supervisor::HsmEvent::ButtonPressed);
    assert_eq!(sys.alerter.snapshot().leaf_state, "Quiet");
    assert_eq!(sys.alerter.snapshot().active_delay_us, None);
    assert_eq!(sys.alert_commands, vec![AlertCommand::Clear]);
    assert!(!sys.tick_alerter_us(5_000_000));
}
```

Run the host suite before touching firmware:

```bash
cargo test -p fls-actors
```

---

## Step 5: Wire the Channel and Consumer Task in `app/src/main.rs`

1. Update the imports at the top of `app/src/main.rs`:

```rust
use defmt::{info, warn};
use fls_actors::{
    alerter, alerter_action_to_command, indicator, indicator_action_to_command,
    route_supervisor_action, route_supervisor_to_alerter, status_name,
    supervisor_status_code, AlertCommand, AppEvent, SupervisorDriver, WorkerCommand,
};
```

2. Declare a bounded channel using `CriticalSectionRawMutex` (portable across all three
   supported boards per Rules M2, M3, and M5):

```rust
static ALERTER_EVENTS: StaticCell<Channel<CriticalSectionRawMutex, alerter::HsmEvent, 8>> =
    StaticCell::new();
```

3. Add `alerter_tx: &Sender<'static, CriticalSectionRawMutex, alerter::HsmEvent, 8>` to
   `dispatch_supervisor_actions()` and `alerter_tx: Sender<'static, CriticalSectionRawMutex, alerter::HsmEvent, 8>` to
   `supervisor_task()`, passing `&alerter_tx` at both call sites inside `supervisor_task()`
   (once after `driver.drain_initial_actions()` and once inside the `loop`), and forward
   routed events inside `dispatch_supervisor_actions()`:

```rust
if let Some(al_ev) = route_supervisor_to_alerter(action) {
    alerter_tx.send(al_ev).await;
}
```

4. Add `dispatch_alerter_actions()` and `alerter_task()`:

```rust
fn dispatch_alerter_actions(actions: &[Option<&'static str>]) {
    for action in actions.iter().flatten() {
        match alerter_action_to_command(action) {
            Some(AlertCommand::Chirp) => warn!("[alerter] fault detected"),
            Some(AlertCommand::Escalate) => warn!("[alerter] fault escalated!"),
            Some(AlertCommand::Clear) => info!("[alerter] fault cleared"),
            None => {}
        }
    }
}

#[embassy_executor::task]
async fn alerter_task(
    events: Receiver<'static, CriticalSectionRawMutex, alerter::HsmEvent, 8>,
) {
    let mut rt = alerter::HsmRuntime::new(0);
    let (init_acts, init_n) = rt.drain_actions();
    dispatch_alerter_actions(&init_acts[..init_n]);

    loop {
        let ev = match rt.snapshot().active_delay_us {
            Some(us) => match select(
                events.receive(),
                Timer::after(Duration::from_micros(us)),
            )
            .await
            {
                Either::First(ev) => ev,
                Either::Second(()) => alerter::HsmEvent::__After,
            },
            None => events.receive().await,
        };

        let (_, actions, n_acts, _, _) = rt.step_and_collect(ev);
        dispatch_alerter_actions(&actions[..n_acts]);
    }
}
```

5. In `main()`, initialize `ALERTER_EVENTS`, pass `alerter_events.sender()` into
   `supervisor_task`, and spawn `alerter_task(alerter_events.receiver())`. Then verify on
   your board:

```bash
cargo run-pico        # Raspberry Pi Pico 2 W
cargo run-u5          # ST Nucleo-U545RE
cargo +esp run-esp    # ESP32-S3
```

When you later wire physical hardware (for example, a buzzer or relay), add its pin setup
strictly inside `boards/src/{pico2w,nucleo_u545,esp32s3}.rs`, declare a dedicated worker
channel in `app/src/main.rs`, and send `AlertCommand` to that worker from
`dispatch_alerter_actions()`—`smc/alerter.smc` and your Layer 4 tests stay unchanged.

---

## Opt-In SMC DSL v4.0 & Determinism Diagnostics

Existing charts (like `supervisor.smc`, `indicator.smc`, and `alerter.smc` above) stay
in **SMC DSL v3.2** without changes. When a new chart benefits from built-in retry
counters, typed event payloads, typed actions, `[else]` guards, safe `false` guard
defaults, or superstate-scoped `after` / periodic `every` timers, place `smc v4;` at
the top of the `.smc` file:

- **Static caps:** max 16 `var`s (`bool`, `u8`, `u16`, `u32`, `i32`), max 4 fields per
  `event` or `action`, max 8 concurrent active timers, compound guard nesting depth ≤ 4.
- **Exhaustive `Action` enum:** Every action in a `smc v4;` chart (declared `action`s,
  0-arg `bind`s, and bare actions) becomes a variant of `pub enum Action`, drained via
  `rt.drain_typed_actions()` alongside `rt.drain_actions()`.
- **External typed events only:** Payload-bearing `event`s are dispatched by producers
  and cannot be used inside `^raise`, `defer`, or Workbench cross-actor `RouteRule`s.
- **Multi-timer tick:** Drive `rt.tick_us(elapsed_us)` / `rt.tick_ms(elapsed_ms)` when
  using superstate-scoped `after` or periodic `every` timers. Periodic timers fire at
  most once per tick call (no unbounded catch-up loop).
- **Pre-flash diagnostics:** Open the **Determinism & Footprint** panel in
  [Studio](https://flowsorcery.com/studio) or [Web Compiler](https://flowsorcery.com/compiler)
  to verify leaf count, nesting depth, worst-case RTC step depth, estimated RAM/`.smcb`
  bytes, and safety findings (`DEAD_STATE`, `UNBOUNDED_EVENTLESS_CYCLE`, `DEAD_END_STATE`,
  `UNHANDLED_FAULT`, `DWELL_NO_TIMEOUT`, `UNSAFE_V3_GUARD_DEFAULT`) before flashing.

Full specification: <https://flowsorcery.com/smc-dsl>.
