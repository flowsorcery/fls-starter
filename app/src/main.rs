//! Application entry point.
//!
//! Structure: Board::init (BSP) → producers → supervisor.smc → indicator.smc → workers.
//! This file contains NO pin names — those live in boards/ (Rule L5).
//!
//! Build/flash commands (from the workspace root):
//!   cargo run-pico        # Raspberry Pi Pico 2 W
//!   cargo run-u5          # ST Nucleo-U545RE
//!   cargo +esp run-esp    # ESP32-S3 (requires espup Xtensa toolchain >= 1.100.0.0)
//!   cargo run-s31-n32r32  # Waveshare ESP32-S31-Zero N32R32 (32 MB flash / 32 MB PSRAM)
//!   cargo run-s31-n16r16  # Waveshare ESP32-S31-Zero N16R16 (16 MB flash / 16 MB PSRAM)

#![no_std]
#![no_main]

use defmt::info;
#[cfg(target_arch = "arm")]
use defmt_rtt as _;
#[cfg(any(target_arch = "xtensa", target_arch = "riscv32"))]
use esp_backtrace as _;
#[cfg(any(target_arch = "xtensa", target_arch = "riscv32"))]
use esp_println as _;
#[cfg(target_arch = "arm")]
use panic_probe as _;

use core::sync::atomic::{AtomicU8, Ordering};
use embassy_executor::Spawner;
use embassy_futures::select::{select, Either};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_time::{Duration, Instant, Ticker, Timer};
use static_cell::StaticCell;

use fls_actors::{
    indicator, indicator_action_to_command, route_supervisor_action, status_name,
    supervisor_status_code, AppEvent, SupervisorDriver, WorkerCommand,
};
use fls_boards::{Board, ButtonInput, ConsoleEvent, ConsolePort, LedOutput, BOARD_NAME};

// Prevent dead-code elimination from dropping the HAL (and its time driver):
// this is the fix for the `_embassy_time_schedule_wake` linker error (Ch 3/17).
#[cfg(feature = "pico2w")]
use embassy_rp as _;
#[cfg(feature = "nucleo_u545")]
use embassy_stm32 as _;
#[cfg(any(
    feature = "esp32s3",
    feature = "esp32s31_zero_n32r32",
    feature = "esp32s31_zero_n16r16",
))]
use esp_hal as _;

#[cfg(feature = "wifi")]
#[global_allocator]
static HEAP: embedded_alloc::LlffHeap = embedded_alloc::LlffHeap::empty();

#[cfg(any(
    feature = "esp32s3",
    feature = "esp32s31_zero_n32r32",
    feature = "esp32s31_zero_n16r16",
))]
esp_bootloader_esp_idf::esp_app_desc!();

// ─────────────────────────────────────────────────────────────────
// Channel statics — the system's spine (one channel per machine, Rule L3)
// Portable across ARM Cortex-M and Xtensa ESP32-S3: ThreadModeRawMutex is
// Cortex-M thread-mode only; CriticalSectionRawMutex is required on ESP32-S3
// and across interrupt/multicore tiers (Rules M2, M3, M5).
// ─────────────────────────────────────────────────────────────────

static SUPERVISOR_EVENTS: StaticCell<Channel<CriticalSectionRawMutex, AppEvent, 32>> =
    StaticCell::new();
static INDICATOR_EVENTS: StaticCell<Channel<CriticalSectionRawMutex, indicator::HsmEvent, 8>> =
    StaticCell::new();
// flowctl:hsm-channels
static LED_CMD: StaticCell<Channel<CriticalSectionRawMutex, WorkerCommand, 8>> = StaticCell::new();

static STATUS: AtomicU8 = AtomicU8::new(0);

// ─────────────────────────────────────────────────────────────────
// Layer 2: Producer tasks (translate I/O to typed moment events)
// ─────────────────────────────────────────────────────────────────

#[embassy_executor::task]
async fn heartbeat_task(events: Sender<'static, CriticalSectionRawMutex, AppEvent, 32>) {
    let mut ticker = Ticker::every(Duration::from_secs(1));
    loop {
        ticker.next().await;
        let _ = events.try_send(AppEvent::Heartbeat); // lossy: droppable (Rule E2)
    }
}

/// Button producer — reports physical button presses as `AppEvent::ButtonPressed`.
#[embassy_executor::task]
async fn button_task(
    events: Sender<'static, CriticalSectionRawMutex, AppEvent, 32>,
    mut button: ButtonInput,
) {
    loop {
        button.wait_for_falling_edge().await;
        events.send(AppEvent::ButtonPressed).await; // lossless: commands must not drop (Rule E2)
        Timer::after(Duration::from_millis(50)).await;
    }
}

// TODO: Add your sensor producer here (Ch 9 pattern):
// #[embassy_executor::task]
// async fn sensor_task(events: Sender<'static, ...>, /* i2c: I2c<...> */) {
//     loop { /* read, events.try_send(AppEvent::Sample(v)) or AppEvent::SampleError */ }
// }

// ─────────────────────────────────────────────────────────────────
// Layer 3→4: Machine 1 — Supervisor HSM (`smc/supervisor.smc`)
// Decides system mode; routes emitted actions to `indicator.smc`.
// ─────────────────────────────────────────────────────────────────

async fn dispatch_supervisor_actions(
    actions: &[Option<&'static str>],
    indicator_tx: &Sender<'static, CriticalSectionRawMutex, indicator::HsmEvent, 8>,
) {
    for action in actions.iter().flatten() {
        if let Some(ind_ev) = route_supervisor_action(action) {
            indicator_tx.send(ind_ev).await; // lossless: mode transitions must not drop (Rule E2)
        }
    }
}

#[embassy_executor::task]
async fn supervisor_task(
    events: Receiver<'static, CriticalSectionRawMutex, AppEvent, 32>,
    indicator_tx: Sender<'static, CriticalSectionRawMutex, indicator::HsmEvent, 8>,
) {
    let mut driver = SupervisorDriver::new();

    // Drain initial entry actions right after boot (`on_enter_idle`).
    let init_snap = driver.snapshot();
    STATUS.store(supervisor_status_code(init_snap.leaf_state), Ordering::Relaxed);
    let (init_acts, init_n) = driver.drain_initial_actions();
    dispatch_supervisor_actions(&init_acts[..init_n], &indicator_tx).await;

    loop {
        let Some((snap, actions, n_acts)) = driver.step_app_event(events.receive().await) else {
            // Watchdog pet goes here on forward progress once wired (Rule W1).
            continue;
        };

        let code = supervisor_status_code(snap.leaf_state);
        if STATUS.swap(code, Ordering::Relaxed) != code {
            info!("[supervisor] state -> {}", snap.state_path);
        }
        dispatch_supervisor_actions(&actions[..n_acts], &indicator_tx).await;

        // Watchdog pet goes here (Rule W1: fed on forward progress).
        // watchdog.pet();
    }
}

// ─────────────────────────────────────────────────────────────────
// Layer 3→4: Machine 2 — Indicator HSM (`smc/indicator.smc`)
// Owns LED blink patterns and declarative `after` timers.
// ─────────────────────────────────────────────────────────────────

async fn dispatch_indicator_actions(
    actions: &[Option<&'static str>],
    led_tx: &Sender<'static, CriticalSectionRawMutex, WorkerCommand, 8>,
) {
    for action in actions.iter().flatten() {
        if let Some(cmd) = indicator_action_to_command(action) {
            led_tx.send(cmd).await; // lossless: output state must match indicator state (Rule E2)
        }
    }
}

#[embassy_executor::task]
async fn indicator_task(
    events: Receiver<'static, CriticalSectionRawMutex, indicator::HsmEvent, 8>,
    led_tx: Sender<'static, CriticalSectionRawMutex, WorkerCommand, 8>,
) {
    let mut rt = indicator::HsmRuntime::new(0);
    let (init_acts, init_n) = rt.drain_actions();
    dispatch_indicator_actions(&init_acts[..init_n], &led_tx).await;

    loop {
        let ev = match rt.snapshot().active_delay_us {
            Some(us) => match select(events.receive(), Timer::after(Duration::from_micros(us))).await
            {
                Either::First(ev) => ev,
                Either::Second(()) => indicator::HsmEvent::__After,
            },
            None => events.receive().await,
        };

        let (_, actions, n_acts, _, _) = rt.step_and_collect(ev);
        dispatch_indicator_actions(&actions[..n_acts], &led_tx).await;
    }
}

// flowctl:hsm-tasks

// ─────────────────────────────────────────────────────────────────
// Layer 2: Worker tasks (sole owners of hardware peripherals)
// ─────────────────────────────────────────────────────────────────

/// LED worker — cross-platform: LedOutput is the board's GPIO Output type.
#[embassy_executor::task]
async fn led_worker(
    cmd: Receiver<'static, CriticalSectionRawMutex, WorkerCommand, 8>,
    mut led: LedOutput,
) {
    loop {
        match cmd.receive().await {
            WorkerCommand::SetLed(on) => {
                if on {
                    led.set_high();
                } else {
                    led.set_low();
                }
            }
            WorkerCommand::SetCadenceMs(_) => { /* forward or adjust */ }
        }
    }
}

async fn write_u64(console: &mut ConsolePort, mut val: u64) {
    let mut digits = [0u8; 20];
    let mut count = 0;
    loop {
        digits[count] = b'0' + (val % 10) as u8;
        count += 1;
        val /= 10;
        if val == 0 {
            break;
        }
    }
    let mut out = [0u8; 20];
    for i in 0..count {
        out[i] = digits[count - 1 - i];
    }
    console.write_all(&out[..count]).await;
}

async fn write_boot_status(console: &mut ConsolePort) {
    console.write_all(b"fls-starter v").await;
    console.write_all(env!("CARGO_PKG_VERSION").as_bytes()).await;
    console.write_all(b" (").await;
    console.write_all(BOARD_NAME.as_bytes()).await;
    console.write_all(b") booted | state=").await;
    console.write_all(status_name(STATUS.load(Ordering::Relaxed))).await;
    console.write_all(b" | uptime=").await;
    write_u64(console, Instant::now().as_secs()).await;
    console.write_all(b"s\r\n").await;
}

/// USB CDC-ACM boot status console — reports starter version and live state
/// whenever a host opens the serial port or presses Enter.
#[embassy_executor::task]
async fn console_task(mut console: ConsolePort) {
    loop {
        console.wait_connected().await;
        // Brief settle delay so the host serial driver is ready to receive.
        Timer::after(Duration::from_millis(50)).await;
        write_boot_status(&mut console).await;

        loop {
            match console.wait_activity().await {
                ConsoleEvent::Refresh => write_boot_status(&mut console).await,
                ConsoleEvent::Disconnected => break,
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────
// Main — wiring only; the executor runs everything
// ─────────────────────────────────────────────────────────────────

#[cfg_attr(
    any(
        feature = "esp32s3",
        feature = "esp32s31_zero_n32r32",
        feature = "esp32s31_zero_n16r16",
    ),
    esp_rtos::main
)]
#[cfg_attr(
    not(any(
        feature = "esp32s3",
        feature = "esp32s31_zero_n32r32",
        feature = "esp32s31_zero_n16r16",
    )),
    embassy_executor::main
)]
async fn main(spawner: Spawner) {
    let peripherals = Board::init(spawner).await;
    info!("fls-starter running (2 cooperating .smc HSMs)");

    let supervisor_events = SUPERVISOR_EVENTS.init(Channel::new());
    let indicator_events = INDICATOR_EVENTS.init(Channel::new());
    let led_cmd = LED_CMD.init(Channel::new());

    spawner
        .spawn(
            supervisor_task(supervisor_events.receiver(), indicator_events.sender())
                .expect("spawn supervisor_task"),
        );
    spawner
        .spawn(
            indicator_task(indicator_events.receiver(), led_cmd.sender())
                .expect("spawn indicator_task"),
        );
    // flowctl:hsm-spawns
    spawner.spawn(heartbeat_task(supervisor_events.sender()).expect("spawn heartbeat_task"));
    spawner.spawn(
        button_task(supervisor_events.sender(), peripherals.button).expect("spawn button_task"),
    );
    spawner.spawn(led_worker(led_cmd.receiver(), peripherals.led).expect("spawn led_worker"));
    spawner.spawn(console_task(peripherals.console).expect("spawn console_task"));

    // Priority assignment table (Rule P3):
    // Tier      | Pico 2 W | Nucleo | ESP32-S3 | ESP32-S31 | Owner
    // ----------|----------|--------|----------|-----------|------------------
    // Hardware  | P0       | P2     | L1-L2    | L1-L2     | (add DMA/UART)
    // High exec | P1       | P5     | L2       | L2        | (add sampler)
    // Thread    | P2/P3    | P6/P15 | L3       | L3        | all tasks above
}
