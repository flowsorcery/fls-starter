//! Hardware `TIMG0` MWDT watchdog & priority-tier profile for Waveshare ESP32-S31-Zero.

use embassy_executor::SendSpawner;
use embassy_time::Duration;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::peripherals::TIMG0;
use esp_hal::timer::timg::{TimerGroup, Wdt};

use super::{init_timg0_wdt, read_prev_state_code, start_high_executor, DEFAULT_WDT_WINDOW};
pub use super::{read_and_clear_reset_cause, record_state_code};

/// External status LED GPIO output type (`GPIO2`, edge `H2-13`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO61`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// ESP32-S31 `TIMG0` Main Watchdog Timer handle.
pub type WatchdogHandle = Wdt<TIMG0<'static>>;

/// Watchdog timeout window (8 s).
pub const WDT_WINDOW: Duration = DEFAULT_WDT_WINDOW;

/// Peripherals initialized for watchdog supervision on ESP32-S31-Zero.
pub struct WdtIo {
    /// External status LED (`GPIO2`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO61`).
    pub button: ButtonInput,
    /// Armed `TIMG0` MWDT watchdog handle.
    pub wdt: WatchdogHandle,
    /// Spawner for the `FROM_CPU_INTR2 @ Priority2` high-priority interrupt executor.
    pub spawner_high: SendSpawner,
    /// Human-readable reset cause from `esp_hal::system::reset_reason()`.
    pub reset_cause: &'static str,
    /// Previous state code preserved across warm resets in `.noinit` RAM.
    pub prev_state_code: u32,
}

/// Alias matching chapter `bsp::Io` naming.
pub use WdtIo as Io;

/// Initialize ESP32-S31-Zero `TIMG1` time driver, `TIMG0` MWDT (8 s),
/// `FROM_CPU_INTR2 @ Priority2`, LED, and `BOOT` button.
pub fn init_wdt() -> WdtIo {
    let reset_cause = read_and_clear_reset_cause();
    let prev_state_code = read_prev_state_code();

    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);

    let timg1 = TimerGroup::new(p.TIMG1);
    esp_rtos::start(timg1.timer0);

    let wdt = init_timg0_wdt(p.TIMG0);
    let spawner_high = start_high_executor(p.FROM_CPU_INTR2);

    WdtIo {
        led: Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
        wdt,
        spawner_high,
        reset_cause,
        prev_state_code,
    }
}

/// Alias for [`init_wdt`].
pub fn init() -> Io {
    init_wdt()
}
