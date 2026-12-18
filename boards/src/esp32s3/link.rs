//! Volume 2 framed async UART board-to-board / host-peer link profile for ESP32-S3 (`UART1`: `GPIO21` TX, `GPIO38` RX).

use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;
use esp_hal::uart::{Config as UartConfig, Uart, UartRx, UartTx};

use crate::link::LinkChannel;

/// Default serial link baud rate (`115200` bps 8N1).
pub const LINK_BAUD: u32 = 115_200;

/// Status LED GPIO output type (`GPIO4`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO0`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Framed COBS + CRC32 UART channel for ESP32-S3 (`UART1`).
pub type BoardLink = LinkChannel<UartTx<'static, esp_hal::Async>, UartRx<'static, esp_hal::Async>>;

/// Peripherals initialized for Chapter 9 (`09-field-protocols`).
pub struct LinkIo {
    /// Status LED (`GPIO4`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO0`).
    pub button: ButtonInput,
    /// Framed COBS + CRC32 async `UART1` link (`GPIO21` TX, `GPIO38` RX).
    pub link: BoardLink,
}

/// Alias matching chapter `bsp::Io` naming.
pub use LinkIo as Io;

/// Initialize ESP32-S3 `esp-rtos` and async `UART1` (`GPIO21` TX, `GPIO38` RX @ 115200 bps).
pub fn init_link() -> LinkIo {
    let p = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0, p.FROM_CPU_INTR0);

    let uart = Uart::new(p.UART1, UartConfig::default().with_baudrate(LINK_BAUD))
        .expect("configure esp32s3 UART1 link")
        .with_rx(p.GPIO38)
        .with_tx(p.GPIO21)
        .into_async();
    let (rx, tx) = uart.split();

    LinkIo {
        led: Output::new(p.GPIO4, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO0, InputConfig::default().with_pull(Pull::Up)),
        link: LinkChannel::new(tx, rx),
    }
}

/// Alias for [`init_link`].
pub fn init() -> Io {
    init_link()
}
