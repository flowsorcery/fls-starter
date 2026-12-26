# FlowSorcery Conformance Rules

The architectural and design patterns from *The Embedded Rust Cookbook*, expressed as
**checkable rules**. Each rule has an ID for referencing in reviews and CI, a concrete
check, and the physical or concurrency failure mode it prevents. Rules marked
**[RTC]** are Run-to-Completion constraints (the book's most important principle).
Rules marked **[LADDER]** concern the raw-mutex selection ladder. Rules marked **[LAYER]**
concern the four-layer architecture.

## Layer Rules [LAYER]

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| L1 | HAL/drivers contain no policy — they detect and report, never decide | No `Transition()` or state logic in driver tasks | Driver-embedded policy duplicates decisions across tasks and makes modes impossible to test without hardware. |
| L2 | Producer tasks translate I/O to typed events — no decisions about meaning | No `if state == …` in producers; producers send, machines decide | State checks inside producers race with transitions and silently split system policy across two layers. |
| L3 | One channel per machine, one consumer task per machine | Each `Channel` has exactly one `receive()` site | Competing receivers on one event channel split a machine's history non-deterministically and break ordering invariants. |
| L4 | State machines are pure: no `async`, no pins, no clocks, no direct HAL calls | Machine modules have zero HAL imports; testable on host PC | Mixing HAL calls or clocks into machines locks logic to silicon and blocks fast deterministic host simulation. |
| L5 | No code outside `boards/` names a pin or peripheral | `grep -r "p\.P[A-Z]" src/ --include="*.rs" \| grep -v boards/` returns empty | Scattered pin names break board portability and hide hardware conflicts when porting or rewiring targets. |
| L6 | Policy flows up (events to machine); action flows down (commands from machine) | Producers never call HAL methods from inside machine handlers | Direct side effects during event sensing bypass state guards and can drive actuators during Fault or LowPower modes. |

## Run-to-Completion Rules [RTC]

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| R1 | States are durations, events are moments — anything with observable length is a state or a producer's job | No `Timer::after().await` inside a state handler | Waiting inside a handler freezes queued events like `EmergencyStop` and blinds enclosing superstates. |
| R2 | Long `.await`s in handlers stall queued events, hide states, silence superstates | Handlers contain only fast non-blocking ops (`channel.send`, mutex lock) | An awaited operation creates an invisible implicit state that ignores cancellation, timeouts, and fault transitions. |
| R3 | Timeouts race operations in producers; expiry arrives as ordinary events | `with_timeout()` calls live in producer/driver tasks, not in `#[state]` methods | Unbounded I/O waits wedge a producer forever when a bus hangs or a peer stops answering. |
| R4 | Retry budgets are one superstate with a guard | Counter in shared storage; guard is `if self.attempts < N` | Unbounded retries drain battery, flood brokers, and mask permanent hardware failures behind infinite retry loops. |
| R5 | Backoff between retries is a state (a delay is a duration) | No `Timer::after().await` between retries inside the handler | Sleeping inline between retries makes the machine deaf to cancel, abort, and power-down events for the whole backoff window. |
| R6 | Heartbeats beat at half the window they serve and tolerate being dropped | `try_send` from ticker; period ≈ deadline / 2 | Blocking on heartbeat sends stalls the ticker under load, while periods near the deadline cause false-positive timeout trips. |
| R7 | The machine's `handle()` returns near-instantly | WCET measured < 5ms (or your documented budget) | Slow handlers starve peer tasks on cooperative executors and cause event queues to overflow under bursts. |

## Raw-Mutex Ladder [LADDER]

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| M1 | Sequential access within one task: `NoopRawMutex` | Channel/Mutex type matches topology | Using a heavier lock than single-task access disables interrupts unnecessarily and hurts IRQ latency. |
| M2 | Cooperative tasks on thread-mode executor: `ThreadModeRawMutex` | Default for same-tier channels | Thread-mode locks avoid masking interrupts between cooperative tasks while still enforcing exclusive access on one tier. |
| M3 | Any interrupt executor or ISR participates: `CriticalSectionRawMutex` | **Mandatory** — ThreadMode across tiers corrupts silently | Preempting a thread-mode lock holder from an ISR or high-priority executor causes silent data corruption or panic. |
| M4 | Cross-core: `CriticalSectionRawMutex` + multicore-safe critical-section impl | embassy-rp requires `critical-section-impl` feature | Disabling interrupts on one core alone leaves the second core mutating shared channel state concurrently. |
| M5 | The raw-mutex choice is an explicit, greppable line — never a copied type alias | Each Channel/Mutex declaration has a ladder-justification comment | Blindly copied type aliases hide mismatched synchronization assumptions when a task moves to a higher tier or second core. |
| M6 | High tiers send `try_send` (never `send().await` from interrupt context) | No `.send(` in `#[cortex_m_rt::interrupt]` or InterruptExecutor tasks | Blocking an interrupt-tier producer on a full downstream channel deadlocks or starves real-time peripherals and FIFOs. |

## Event Rules

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| E1 | Events are moments (`ButtonPressed`), not commands (`toggleLed`) | Event names describe what happened, not what to do | Command-named events bake policy into producers and break when the same input must mean different things in different states. |
| E2 | `send().await` for commands (must not lose); `try_send` for samples (must not stale) | Check each send site's policy justification | Dropping a mode command leaves actuators out of sync, while blocking on periodic samples stalls sensors and queues stale data. |
| E3 | Capacity sized for the consumer's worst honest burst | High-water mark measured < capacity | Undersized queues drop real bursts, whereas oversized queues hide congestion by converting backpressure into stale latency. |
| E4 | The event enum is an API — changes ripple to every producer | Document event additions in the enum's doc comment | Undocumented event variants create unhandled arms, ambiguous semantics, and silent producer/consumer drift. |

## State Machine Rules

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| S1 | Entry/exit actions named `on_enter_<state>` / `on_exit_<state>` | Matches smc-statig generated convention | Inconsistent action naming breaks parity between visual `.smc` charts, generated `.smct` modules, and host dispatchers. |
| S2 | Handlers decide; actions do — side effects live in actions | No `pin.set_high()` in `#[state]` fn bodies | Putting side effects on individual transitions misses outputs when another path enters or exits the same state. |
| S3 | Persistent identity → shared storage; per-lifecycle data → state-local | No `Option<T>` fields for state-local data; use handler params | Storing temporary per-state buffers in shared structs leaks stale fields across re-entry and forces fragile manual resets. |
| S4 | Guards are `if` expressions in match arms — decision by storage | `Event::X if self.count < N => Transition(…)` | Evaluating hardware or time directly inside guards makes transitions non-deterministic and unreproducible in host tests. |
| S5 | Superstates own family-wide behavior (Cancel, Pause, teardown) | One superstate catches the event for all children | Repeating cancel or fault transitions on every leaf state guarantees a newly added child state will forget to handle them. |
| S6 | Commit-on-confirm / discard-on-cancel for editable data | Cancel exits the state (buffer evaporates); Confirm writes shared storage | Mutating live settings mid-edit leaves half-applied configuration active if the operator cancels or power drops. |
| S7 | Machine is `no_std`, no heap, host-testable | `cargo test -p actors` passes without a target | Pulling `std`, heap, or HAL crates into machines prevents compiling the exact same logic for both MCU and PC test suites. |

## Board Rules (BSP)

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| B1 | One `#[cfg(feature)]` module per board; `compile_error!` guards exact-one selection | Build fails with zero or two board features | Missing mutual-exclusion guards allow silent pin misconfiguration or cryptic downstream linker failures when features collide. |
| B2 | `Board::init(spawner)` configures clocks, starts time driver, spawns board workers | Called once from `main`; returns board peripherals | Scattering clock, radio, or USB bring-up across tasks causes init-order races and broken timers before drivers start. |
| B3 | Peripheral ownership is per-core — single-core drivers are not two-core-safe | Each core gets its own devices via BSP | Sharing a single-core peripheral handle across cores triggers bus contention, corrupted DMA state, or hard faults. |
| B4 | Deep linker scripts, memory.x, and flash partitions live in `boards/` | No `.x` files outside `boards/` | Scattered linker scripts drift across targets and can silently misalign boot/OTA flash partitions on erase boundaries. |

## Priority Rules

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| P1 | Hardware IRQs above executors (wake() only pends — executor outranking UART starves FIFOs) | DMA/UART at P0–P2; executors at P4+ | Letting an executor preempt a hardware IRQ overflows UART/SPI FIFOs and drops bytes under CPU load. |
| P2 | Space the tiers (P5/P6, not P5/P5+ε) | At least 1 level between executor tiers | Adjacent or aliased priority bits collapse two intended tiers into one on MCUs with fewer NVIC priority bits. |
| P3 | Document the assignment table in `main.rs` | Comment block with per-chip table | Without one visible priority table, cross-architecture polarity (ARM lower=higher vs. Xtensa higher=higher) causes silent inversions. |
| P4 | Two interrupt executors beat thread + one interrupt executor | When 2 levels needed, use 2 InterruptExecutors | Mixing thread mode with an interrupt executor leaves lower-tier tasks unable to bound latency cleanly against idle/background work. |

## Watchdog Rules

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| W1 | Fed on forward progress (per-dispatch or per-transition), not a timer | `pet()` inside consumer loop or `after_transition` callback | Feeding a hardware watchdog from a periodic ticker keeps petting forever even after the main state machine deadlocks. |
| W2 | At the supervisor level — never individual drivers | One pet site, in the top-level machine | Multiple pet sites let one healthy peripheral mask a wedged supervisor and defeat system-wide recovery. |
| W3 | Window sized for longest legitimate burst × 2 | Sum timeouts + handlers, double it | Tight watchdog windows cause spurious field resets during legitimate TLS handshakes, flash erases, or reconnect bursts. |
| W4 | Sabotage-tested: comment out pet(), verify reset | Reset cause register readable from console | An untested watchdog often has a misconfigured prescaler or disabled clock and fails silently the first time firmware actually hangs. |

## Observability Rules

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| O1 | `state(derive(defmt::Format))` on all machines | From the `#[state_machine]` attribute | Without formatted state names, field traces degrade into opaque numbers that slow root-cause diagnosis. |
| O2 | Introspection callbacks compiled in at `info` level | before/after_dispatch + before/after_transition | Logging only errors hides the exact event sequence and guard path that drove the machine into a fault state. |
| O3 | Atomic status register published by entry actions | `AtomicU8` for state index; `AtomicU16` for data | Querying state across tasks through locks risks priority inversion or stalls diagnostic consoles during bursts. |
| O4 | Event tap on `after_dispatch` → console channel | One line per event, always available | Without an always-on event trace, intermittent field bugs cannot be replayed deterministically on the host PC. |

## Memory Rules

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| MEM1 | No heap — static allocation only | No `alloc` crate, no `Box`, no `Vec` | Unbounded dynamic allocation fragments tiny MCU RAM over weeks of uptime and fails unpredictably in the field. |
| MEM2 | Buffers passed by reference, never by value | `&mut [u8]` not `[u8; 1024]` params | Passing large arrays by value copies them onto the stack and silently overflows narrow embedded task stacks. |
| MEM3 | Measure before shipping: `cargo size` + `cargo-call-stack` | Statics and stack verified against budget | Unmeasured stack growth collides with `.bss`/heap on deeply nested calls and corrupts memory without a clear error. |

## OTA Rules (when applicable)

| ID | Rule | Check | Why / Failure Mode |
|----|------|-------|--------------------|
| OTA1 | `mark_booted()` earned by `State::ready` — never in `main()` | Only the machine's `on_enter_ready` commits | Marking an image good in `main()` permanently commits broken firmware before sensors, networking, and policy prove healthy. |
| OTA2 | `failed` refuses to mark AND refuses to pet — the refusal IS the rollback | No mark_booted, no pet in failed's entry | Petting the watchdog in a failed trial image traps a remote device offline forever instead of triggering bootloader rollback. |
| OTA3 | Updates coupled to charger (flash writes at brownout kill images) | Policy in the machine: update state gated on charger | Erasing or programming flash on a weak battery causes brownout corruption and bricks unrecoverable sectors. |
| OTA4 | Evil-image rollback rehearsed on the bench, on repeat | Scripted test; documented in ship checklist | An unrehearsed rollback path often fails on the first bad production deploy when physical recovery is impossible. |

## SMC DSL v4.0 & Static Diagnostics Notes

All 53 conformance rules above apply unchanged to both SMC DSL v3.2 and opt-in
**SMC DSL v4.0** (`smc v4;`) charts. When authoring v4 charts, the compiler (`fls-smc-front`)
additionally enforces these compile-time guarantees at zero runtime cost:

- **Explicit mode separation:** v4 constructs (`var`, typed `event`, typed `action`,
  `[else]`, `every`, variable updates) require `smc v4;` at the top of the file; charts
  without it stay strictly in v3.2 mode.
- **Safe guard defaults (under `smc v4;`):** Undeclared boolean guards initialize to
  `false` across Rust, `.smcb`, and `fls-sim-vm`, preventing silent startup branches.
- **Bounded static footprint:** Max 16 `var`s, max 4 fields per typed `event`/`action`,
  max 8 concurrent active timers, compound guard depth ≤ 4, no floats, no loops, no heap.
- **No `var`/slot shadowing & external-only payloads:** `var` names may not collide with
  `bind` or sensor slots; payload-bearing `event`s are disallowed in `^raise`, `defer`,
  and cross-actor Workbench `RouteRule`s in v4.0.
- **Deterministic timers:** Periodic `every` timers fire at most once per `tick_us` call;
  simultaneous expirations dispatch earliest-deadline-first, then innermost leaf (`depth`),
  then declaration order.
- **Review `AnalysisReport` findings before flashing:** Inspect `DEAD_STATE`,
  `UNBOUNDED_EVENTLESS_CYCLE`, `DEAD_END_STATE`, `UNHANDLED_FAULT`,
  `DWELL_NO_TIMEOUT`, and `UNSAFE_V3_GUARD_DEFAULT` in Studio or `/compiler` (see
  <https://flowsorcery.com/smc-dsl>).

## Preemptive Execution Tier Rules (Workbench & Multicore)

When running actors across FlowSorcery's three Embassy execution domains
(`Core 0 · Normal`, `Core 0 · High (Preemptive IRQ)` on `InterruptExecutor`, and
`Core 1 · Parallel`), the ladder, RTC, and priority rules above (especially **M3**,
**M4**, **M6**, **B3**, and **P1–P3**) apply as follows:

- **No blocking on `High → Normal` routes (M6):** Tasks inside `Core 0 · High`
  (`InterruptExecutor`) must never perform long blocking `.await`s or use
  `OverflowPolicy::Block` when sending to `Core 0 · Normal`. Use `DropNewest`
  (`try_send`) or `DropOldest`. Workbench rejects explicit `High → Normal` `Block`
  routes with HTTP `422`; legacy saved `nucleo_u545` `core: 1` `Block` routes
  auto-downgrade to `DropNewest` with an export warning.
- **Automatic `CriticalSectionRawMutex` promotion (M3, M4):** Every channel crossing
  between distinct execution domains (`Normal ↔ High`, `Normal ↔ Core 1`, or
  `High ↔ Core 1`) promotes automatically to `CriticalSectionRawMutex` (backed by a
  multicore-safe critical section on dual-core targets).
- **Single-tier peripheral ownership (B3):** `Core 0 · Normal` exclusively owns
  `BoardPeripherals` (`BOARD_CELL`) and `io_producer_task`. `Core 0 · High` and
  `Core 1` actors run pure policy and proxy hardware output ops back to
  `Core 0 · Normal` over bounded `CriticalSectionRawMutex` channels
  (`HIGH_TO_NORMAL_HW_CELL`, `CORE1_TO_CORE0_CELL`).
- **One preemptive domain per core:** On dual-core boards (`pico2w`, `esp32s3`,
  `esp32s31_zero_*`), `priority: high` is valid on Core 0 only (`core: 1` +
  `priority: high` is rejected with HTTP `422`). On single-core `nucleo_u545`, legacy
  `core: 1` aliases to `Core 0 · High` on the single `TIM7` `Priority::P6` IRQ.
