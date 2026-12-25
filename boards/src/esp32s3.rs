//! ESP32-S3-DevKitC-1 (dual Xtensa LX7, on-chip WiFi/BLE) — `esp-hal` + `esp-rtos`.
//!
//! REQUIRES: Espressif Rust toolchain (`espup install`, channel `esp`, Xtensa >= 1.100.0.0 for `esp-hal 1.3.0`).
//! The Xtensa target (`xtensa-esp32s3-none-elf`) is not in standard rustup.
//!
//! Onboard RGB LED pin varies by devkit vendor — use an external LED on GPIO4 (Appendix A.3).
//! WiFi/BLE via `esp-radio` (spawn on PRO/core 0 — see the book's Ch 12/15).
//! Dual core: `esp_rtos::start_second_core` available (see Ch 15).

use defmt::info;
use embassy_executor::Spawner;
use esp_hal::usb::usb_serial_jtag::{Config as UsbConfig, UsbSerialJtag};

use super::{BoardPeripherals, ConsolePort};

// External LED pin (Appendix A.3: GPIO4).
pub const LED_PIN: u8 = 4;

pub async fn init(_spawner: Spawner) -> BoardPeripherals {
    let p = esp_hal::init(esp_hal::Config::default());
    let timg0 = esp_hal::timer::timg::TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0);

    info!("[bsp] ESP32-S3 initialized");

    let (rx, tx) = UsbSerialJtag::new(p.USB_DEVICE, p.GPIO20, p.GPIO19, UsbConfig::default())
        .expect("USB Serial/JTAG init")
        .into_async()
        .split();

    BoardPeripherals {
        led: esp_hal::gpio::Output::new(
            p.GPIO4,
            esp_hal::gpio::Level::Low,
            esp_hal::gpio::OutputConfig::default(),
        ),
        // Onboard BOOT button on GPIO0 (active low).
        button: esp_hal::gpio::Input::new(
            p.GPIO0,
            esp_hal::gpio::InputConfig::default().with_pull(esp_hal::gpio::Pull::Up),
        ),
        console: ConsolePort::new_serial_jtag(tx, rx),
    }
}
