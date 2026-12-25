//! Logic-analyzer trace & USB-Serial-JTAG profiling profile for Waveshare ESP32-S31-Zero.

use embassy_executor::SendSpawner;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;
use esp_hal::usb::usb_serial_jtag::{
    Config as UsbConfig, UsbSerialJtag, UsbSerialJtagRx, UsbSerialJtagTx,
};

use super::start_high_executor;

/// External status LED GPIO output type (`GPIO2`, edge `H2-13`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO61`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Logic-analyzer GPIO instrumentation pin type.
pub type TracePin = Output<'static>;

/// Async USB-Serial-JTAG RX stream type (`GPIO34`/`GPIO33`).
pub type ConsoleRx = UsbSerialJtagRx<'static, esp_hal::Async>;

/// Async USB-Serial-JTAG TX stream type (`GPIO34`/`GPIO33`).
pub type ConsoleTx = UsbSerialJtagTx<'static, esp_hal::Async>;

/// Four logic-analyzer instrumentation pins on castellated edge pads (`GPIO3/4/5/6`).
pub struct TracePins {
    /// Channel 0: raw button bounce trace (`GPIO3`, edge `H2-12`).
    pub d0_isr: TracePin,
    /// Channel 1: fast `InterruptExecutor` producer trace (`GPIO4`, edge `H2-11`).
    pub d1_fast: TracePin,
    /// Channel 2: state-machine dispatch WCET trace (`GPIO5`, edge `H2-10`).
    pub d2_machine: TracePin,
    /// Channel 3: telemetry report window trace (`GPIO6`, edge `H2-9`).
    pub d3_telemetry: TracePin,
}

/// Peripherals initialized for profiling on ESP32-S31-Zero.
pub struct TraceIo {
    /// External status LED (`GPIO2`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO61`).
    pub button: ButtonInput,
    /// Four logic-analyzer trace pins.
    pub trace: TracePins,
    /// Spawner for the `FROM_CPU_INTR2 @ Priority2` high-priority interrupt executor.
    pub spawner_high: SendSpawner,
    /// USB-Serial-JTAG async RX handle.
    pub console_rx: ConsoleRx,
    /// USB-Serial-JTAG async TX handle.
    pub console_tx: ConsoleTx,
}

/// Alias matching chapter `bsp::Io` naming.
pub use TraceIo as Io;

/// Initialize ESP32-S31-Zero `FROM_CPU_INTR2 @ Priority2`, trace pins (`GPIO3/4/5/6`),
/// USB-Serial-JTAG, LED, and `BOOT` button.
pub fn init_trace() -> TraceIo {
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0);

    let spawner_high = start_high_executor(p.FROM_CPU_INTR2);
    let (console_rx, console_tx) =
        UsbSerialJtag::new(p.USB_DEVICE, p.GPIO34, p.GPIO33, UsbConfig::default())
            .expect("init esp32s31 USB Serial/JTAG")
            .into_async()
            .split();

    TraceIo {
        led: Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
        trace: TracePins {
            d0_isr: Output::new(p.GPIO3, Level::Low, OutputConfig::default()),
            d1_fast: Output::new(p.GPIO4, Level::Low, OutputConfig::default()),
            d2_machine: Output::new(p.GPIO5, Level::Low, OutputConfig::default()),
            d3_telemetry: Output::new(p.GPIO6, Level::Low, OutputConfig::default()),
        },
        spawner_high,
        console_rx,
        console_tx,
    }
}

/// Alias for [`init_trace`].
pub fn init() -> Io {
    init_trace()
}
