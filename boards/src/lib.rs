//! Board Support Package: one codebase, five board configurations.
//!
//! Exactly one board feature must be enabled; compile_error guards make
//! forgetting — or double-selecting — a build failure. All hardware differences
//! live behind `Board::init`, so actors and app code stay target-agnostic.
//!
//! Supported boards (add yours by following the pattern in any `*_*.rs` module):
//! - `pico2w`               — Raspberry Pi Pico 2 W (RP2350, dual Cortex-M33 + CYW43 WiFi)
//! - `esp32s3`              — ESP32-S3 DevKit (dual Xtensa LX7, on-chip WiFi/BLE)
//! - `esp32s31_zero_n32r32` — Waveshare ESP32-S31-Zero N32R32 (dual RISC-V, 32 MB flash / 32 MB PSRAM)
//! - `esp32s31_zero_n16r16` — Waveshare ESP32-S31-Zero N16R16 (dual RISC-V, 16 MB flash / 16 MB PSRAM)
//! - `nucleo_u545`          — ST Nucleo-U545RE (STM32U545RE, single Cortex-M33, ultra-low-power)

#![no_std]

use embassy_executor::Spawner;

#[cfg(feature = "esp32s3")]
pub mod esp32s3;
#[cfg(any(feature = "esp32s31_zero_n32r32", feature = "esp32s31_zero_n16r16"))]
pub mod esp32s31_zero;
#[cfg(feature = "nucleo_u545")]
pub mod nucleo_u545;
#[cfg(feature = "pico2w")]
pub mod pico2w;

#[cfg(any(feature = "esp32s31_zero_n32r32", feature = "esp32s31_zero_n16r16"))]
pub use esp32s31_zero::{FLASH_MB, PSRAM_MB};

// ─── Compile-time guards: exactly one board ─────────────────────

#[cfg(not(any(
    feature = "pico2w",
    feature = "nucleo_u545",
    feature = "esp32s3",
    feature = "esp32s31_zero_n32r32",
    feature = "esp32s31_zero_n16r16",
)))]
compile_error!(
    "select exactly one board feature: pico2w | nucleo_u545 | esp32s3 | esp32s31_zero_n32r32 | esp32s31_zero_n16r16"
);

#[cfg(all(feature = "pico2w", feature = "nucleo_u545"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "pico2w", feature = "esp32s3"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "pico2w", feature = "esp32s31_zero_n32r32"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "pico2w", feature = "esp32s31_zero_n16r16"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "nucleo_u545", feature = "esp32s3"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "nucleo_u545", feature = "esp32s31_zero_n32r32"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "nucleo_u545", feature = "esp32s31_zero_n16r16"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "esp32s3", feature = "esp32s31_zero_n32r32"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "esp32s3", feature = "esp32s31_zero_n16r16"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "esp32s31_zero_n32r32", feature = "esp32s31_zero_n16r16"))]
compile_error!("multiple board features enabled — select only one");

// ─── Cross-platform type aliases ────────────────────────────────
// These let app/main.rs write one `led_worker` that works on all boards.

#[cfg(feature = "nucleo_u545")]
pub type LedOutput = embassy_stm32::gpio::Output<'static>;

#[cfg(feature = "pico2w")]
pub type LedOutput = embassy_rp::gpio::Output<'static>;

#[cfg(feature = "esp32s3")]
pub type LedOutput = esp_hal::gpio::Output<'static>;

#[cfg(any(feature = "esp32s31_zero_n32r32", feature = "esp32s31_zero_n16r16"))]
pub type LedOutput = esp32s31_zero::Ws2812LedOutput;

// Wake-capable button input (active-low, falling edge = press):
// - pico2w:               external tactile button on GP14 (pull-up)
// - nucleo_u545:          onboard user button B1 on PC13
// - esp32s3:              onboard BOOT button on GPIO0
// - esp32s31_zero_*:      onboard BOOT button on GPIO61
#[cfg(feature = "nucleo_u545")]
pub type ButtonInput = embassy_stm32::exti::ExtiInput<'static, embassy_stm32::mode::Async>;

#[cfg(feature = "pico2w")]
pub type ButtonInput = embassy_rp::gpio::Input<'static>;

#[cfg(any(
    feature = "esp32s3",
    feature = "esp32s31_zero_n32r32",
    feature = "esp32s31_zero_n16r16",
))]
pub type ButtonInput = esp_hal::gpio::Input<'static>;

/// Compile-time board identifier for boot status banners.
#[cfg(feature = "pico2w")]
pub const BOARD_NAME: &str = "pico2w";
#[cfg(feature = "nucleo_u545")]
pub const BOARD_NAME: &str = "nucleo_u545";
#[cfg(feature = "esp32s3")]
pub const BOARD_NAME: &str = "esp32s3";
#[cfg(feature = "esp32s31_zero_n32r32")]
pub const BOARD_NAME: &str = "esp32s31_zero_n32r32";
#[cfg(feature = "esp32s31_zero_n16r16")]
pub const BOARD_NAME: &str = "esp32s31_zero_n16r16";

// ─── Cross-platform USB CDC-ACM / serial boot console ───────────

/// Activity reported by [`ConsolePort::wait_activity`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleEvent {
    /// Host pressed Enter; caller may print a fresh status line.
    Refresh,
    /// Host closed the serial port or USB disconnected.
    Disconnected,
}

#[cfg(feature = "pico2w")]
type UsbDriver = embassy_rp::usb::Driver<'static, embassy_rp::peripherals::USB>;
#[cfg(feature = "nucleo_u545")]
type UsbDriver = embassy_stm32::usb::Driver<'static, embassy_stm32::peripherals::USB>;

/// Board-agnostic handle to the USB CDC-ACM serial port (or ESP32-S3 USB-Serial-JTAG).
#[cfg(any(feature = "pico2w", feature = "nucleo_u545"))]
pub struct ConsolePort {
    tx: embassy_usb::class::cdc_acm::Sender<'static, UsbDriver>,
    rx: embassy_usb::class::cdc_acm::Receiver<'static, UsbDriver>,
    control: embassy_usb::class::cdc_acm::ControlChanged<'static>,
}

#[cfg(any(feature = "pico2w", feature = "nucleo_u545"))]
impl ConsolePort {
    pub(crate) fn new_cdc(
        tx: embassy_usb::class::cdc_acm::Sender<'static, UsbDriver>,
        rx: embassy_usb::class::cdc_acm::Receiver<'static, UsbDriver>,
        control: embassy_usb::class::cdc_acm::ControlChanged<'static>,
    ) -> Self {
        Self { tx, rx, control }
    }

    /// Wait until USB is enumerated and a host serial terminal opens the port.
    pub async fn wait_connected(&mut self) {
        self.rx.wait_connection().await;
        if self.control.dtr() {
            return;
        }
        let mut buf = [0u8; 64];
        loop {
            match embassy_futures::select::select(
                self.control.control_changed(),
                self.rx.read_packet(&mut buf),
            )
            .await
            {
                embassy_futures::select::Either::First(()) => {
                    if self.control.dtr() {
                        return;
                    }
                }
                embassy_futures::select::Either::Second(Ok(_)) => {
                    // Host sent bytes without asserting DTR.
                    return;
                }
                embassy_futures::select::Either::Second(Err(_)) => {
                    self.rx.wait_connection().await;
                    if self.control.dtr() {
                        return;
                    }
                }
            }
        }
    }

    /// Write a complete message over CDC-ACM, chunked to 64-byte USB packets.
    pub async fn write_all(&mut self, mut data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let needs_zlp = data.len() % 64 == 0;
        while !data.is_empty() {
            let chunk = data.len().min(64);
            if self.tx.write_packet(&data[..chunk]).await.is_err() {
                return;
            }
            data = &data[chunk..];
        }
        if needs_zlp {
            let _ = self.tx.write_packet(&[]).await;
        }
    }

    /// Wait for either an Enter keystroke from the host or port disconnect.
    pub async fn wait_activity(&mut self) -> ConsoleEvent {
        let mut buf = [0u8; 64];
        loop {
            match embassy_futures::select::select(
                self.rx.read_packet(&mut buf),
                self.control.control_changed(),
            )
            .await
            {
                embassy_futures::select::Either::First(Ok(n)) => {
                    if buf[..n].iter().any(|&b| b == b'\r' || b == b'\n') {
                        return ConsoleEvent::Refresh;
                    }
                }
                embassy_futures::select::Either::First(Err(_)) => {
                    return ConsoleEvent::Disconnected;
                }
                embassy_futures::select::Either::Second(()) => {
                    if !self.control.dtr() {
                        return ConsoleEvent::Disconnected;
                    }
                }
            }
        }
    }
}

#[cfg(any(
    feature = "esp32s3",
    feature = "esp32s31_zero_n32r32",
    feature = "esp32s31_zero_n16r16",
))]
pub struct ConsolePort {
    tx: esp_hal::usb::usb_serial_jtag::UsbSerialJtagTx<'static, esp_hal::Async>,
    rx: esp_hal::usb::usb_serial_jtag::UsbSerialJtagRx<'static, esp_hal::Async>,
}

#[cfg(any(
    feature = "esp32s3",
    feature = "esp32s31_zero_n32r32",
    feature = "esp32s31_zero_n16r16",
))]
impl ConsolePort {
    pub(crate) fn new_serial_jtag(
        tx: esp_hal::usb::usb_serial_jtag::UsbSerialJtagTx<'static, esp_hal::Async>,
        rx: esp_hal::usb::usb_serial_jtag::UsbSerialJtagRx<'static, esp_hal::Async>,
    ) -> Self {
        Self { tx, rx }
    }

    /// Hardware USB-Serial-JTAG is always enumerated once initialized.
    pub async fn wait_connected(&mut self) {}

    /// Write a complete message to the USB-Serial-JTAG port and flush.
    /// Times out if no host is reading so headless boots never stall `console_task`.
    pub async fn write_all(&mut self, data: &[u8]) {
        use embassy_time::{with_timeout, Duration};
        use embedded_io_async::Write;
        const TX_TIMEOUT: Duration = Duration::from_millis(50);
        if matches!(
            with_timeout(TX_TIMEOUT, Write::write_all(&mut self.tx, data)).await,
            Ok(Ok(()))
        ) {
            let _ = with_timeout(TX_TIMEOUT, Write::flush(&mut self.tx)).await;
        }
    }

    /// Wait for an Enter keystroke from the host.
    pub async fn wait_activity(&mut self) -> ConsoleEvent {
        use embedded_io_async::Read;
        let mut buf = [0u8; 64];
        loop {
            match Read::read(&mut self.rx, &mut buf).await {
                Ok(n) if buf[..n].iter().any(|&b| b == b'\r' || b == b'\n') => {
                    return ConsoleEvent::Refresh;
                }
                Ok(_) => {}
                Err(_) => embassy_futures::yield_now().await,
            }
        }
    }
}

// ─── Board abstraction ──────────────────────────────────────────

pub struct Board;

impl Board {
    /// Configure clocks, start the time driver, return board peripherals.
    /// Call once from `main` before spawning any actors.
    pub async fn init(spawner: Spawner) -> BoardPeripherals {
        #[cfg(feature = "pico2w")]
        return pico2w::init(spawner).await;
        #[cfg(feature = "esp32s3")]
        return esp32s3::init(spawner).await;
        #[cfg(any(feature = "esp32s31_zero_n32r32", feature = "esp32s31_zero_n16r16"))]
        return esp32s31_zero::init(spawner).await;
        #[cfg(feature = "nucleo_u545")]
        return nucleo_u545::init(spawner).await;
    }
}

/// Board-specific peripherals handed to the application.
pub struct BoardPeripherals {
    pub led: LedOutput,
    pub button: ButtonInput,
    pub console: ConsolePort,
    // Add more as your project grows: sensor_bus, etc.
}
