//! USB-Serial-JTAG console profile for Waveshare ESP32-S31-Zero (`GPIO34` DP, `GPIO33` DM).

use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;
use esp_hal::usb::usb_serial_jtag::{
    Config as UsbConfig, UsbSerialJtag, UsbSerialJtagRx, UsbSerialJtagTx,
};

pub use super::{system_reset, RgbLed};

/// External status LED GPIO output type (`GPIO2`, edge `H2-13`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO61`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Async USB-Serial-JTAG RX stream type (`GPIO34`/`GPIO33`).
pub type ConsoleRx = UsbSerialJtagRx<'static, esp_hal::Async>;

/// Async USB-Serial-JTAG TX stream type (`GPIO34`/`GPIO33`).
pub type ConsoleTx = UsbSerialJtagTx<'static, esp_hal::Async>;

/// Peripherals initialized for USB console tasks on ESP32-S31-Zero.
pub struct UsbIo {
    /// External status LED (`GPIO2`).
    pub led: LedOutput,
    /// Onboard WS2812B-1010 RGB status LED (`GPIO60`, `RMT_CH0`).
    pub rgb_led: RgbLed,
    /// Onboard `BOOT` button (`GPIO61`).
    pub button: ButtonInput,
    /// USB-Serial-JTAG async RX handle.
    pub console_rx: ConsoleRx,
    /// USB-Serial-JTAG async TX handle.
    pub console_tx: ConsoleTx,
}

/// Alias matching chapter `bsp::Io` naming.
pub use UsbIo as Io;

/// Initialize ESP32-S31-Zero `esp-rtos`, LED, RGB LED, `BOOT` button, and USB-Serial-JTAG console.
pub fn init_usb() -> UsbIo {
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0);

    let (console_rx, console_tx) =
        UsbSerialJtag::new(p.USB_DEVICE, p.GPIO34, p.GPIO33, UsbConfig::default())
            .expect("init esp32s31 USB Serial/JTAG")
            .into_async()
            .split();

    UsbIo {
        led: Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
        rgb_led: RgbLed::new(p.RMT, p.RMT_CH0, p.GPIO60),
        button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
        console_rx,
        console_tx,
    }
}

/// Alias for [`init_usb`].
pub fn init() -> Io {
    init_usb()
}
