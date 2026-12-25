//! Dual-core RISC-V profile (Core 0 + Core 1) for Waveshare ESP32-S31-Zero.

use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::peripherals::{CPU_CTRL, FROM_CPU_INTR2};
use esp_hal::timer::timg::TimerGroup;

/// External status LED GPIO output type (`GPIO2`, edge `H2-13`, Core 0).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO61`, Core 0).
pub type ButtonInput = Input<'static>;

/// GPIO probe output type for logic-analyzer hop-latency measurements.
pub type ProbePin = Output<'static>;

/// Peripherals owned exclusively by Core 0.
pub struct Core0Io {
    /// External status LED (`GPIO2`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO61`).
    pub button: ButtonInput,
    /// Core 0 supervisor hop-latency probe pin (`GPIO3`, edge `H2-12`).
    pub pin_hop: ProbePin,
    /// `CPU_CTRL` peripheral token passed to `esp_rtos::start_second_core`.
    pub cpu_ctrl: CPU_CTRL<'static>,
}

/// Peripherals owned exclusively by Core 1.
pub struct Core1Io {
    /// Core 1 fast-sampler send probe pin (`GPIO4`, edge `H2-11`).
    pub pin_send: ProbePin,
    /// `FROM_CPU_INTR2` token for Core 1 `InterruptExecutor<2>`.
    pub intr2: FROM_CPU_INTR2<'static>,
}

/// Initialize ESP32-S31-Zero `esp-rtos` and return per-core `(Core0Io, Core1Io)` handles.
pub fn init_multicore() -> (Core0Io, Core1Io) {
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0);

    (
        Core0Io {
            led: Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
            button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
            pin_hop: Output::new(p.GPIO3, Level::Low, OutputConfig::default()),
            cpu_ctrl: p.CPU_CTRL,
        },
        Core1Io {
            pin_send: Output::new(p.GPIO4, Level::Low, OutputConfig::default()),
            intr2: p.FROM_CPU_INTR2,
        },
    )
}

/// Alias for [`init_multicore`].
pub fn init() -> (Core0Io, Core1Io) {
    init_multicore()
}
