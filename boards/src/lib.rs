//! Extended Board Support Package driven by `board.flsboard.json` and `generated_pins.rs`.
//!
//! Exactly one board/family feature must be enabled (`virtual`, `esp32s3`, or
//! `custom_family`). No code outside `boards/` names a pin; `Board::init` is
//! the single Layer 1 hardware entry point.

#![no_std]

pub mod generated_pins;

#[cfg(feature = "esp32s3")]
pub mod esp32s3;

// ─── Compile-time guards: exactly one board target ────────────────

#[cfg(not(any(feature = "virtual", feature = "esp32s3", feature = "custom_family")))]
compile_error!("select exactly one board feature: virtual | esp32s3 | custom_family");

#[cfg(all(feature = "virtual", feature = "esp32s3"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "virtual", feature = "custom_family"))]
compile_error!("multiple board features enabled — select only one");
#[cfg(all(feature = "esp32s3", feature = "custom_family"))]
compile_error!("multiple board features enabled — select only one");

/// Board identifier from `generated_pins::BOARD_SLUG`.
pub const BOARD_NAME: &str = generated_pins::BOARD_SLUG;
/// Board revision from `generated_pins::BOARD_REV`.
pub const BOARD_REV: &str = generated_pins::BOARD_REV;
/// MCU family from `generated_pins::MCU_FAMILY`.
pub const MCU_FAMILY: &str = generated_pins::MCU_FAMILY;
/// Canonical netlist hash from `generated_pins::NETLIST_SHA256`.
pub const NETLIST_SHA256: &str = generated_pins::NETLIST_SHA256;

/// Activity reported by [`ConsolePort::wait_activity`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleEvent {
    /// Host pressed Enter; caller may print a fresh status line.
    Refresh,
    /// Host closed the serial port or USB disconnected.
    Disconnected,
}

// ─── Virtual host-testing target ──────────────────────────────────

#[cfg(feature = "virtual")]
pub mod virtual_board {
    use super::{generated_pins, BoardPeripherals, ConsoleEvent};

    /// Virtual LED output used in host builds and tests.
    #[derive(Debug, Default)]
    pub struct VirtualLedOutput {
        pub is_high: bool,
        pub pin: u8,
    }

    impl VirtualLedOutput {
        pub fn set_high(&mut self) {
            self.is_high = true;
        }

        pub fn set_low(&mut self) {
            self.is_high = false;
        }
    }

    /// Virtual button input used in host builds and tests.
    #[derive(Debug, Default)]
    pub struct VirtualButtonInput {
        pub pin: u8,
    }

    impl VirtualButtonInput {
        pub async fn wait_for_falling_edge(&mut self) {}
    }

    /// Virtual console port used in host builds and tests.
    #[derive(Debug, Default)]
    pub struct VirtualConsolePort;

    impl VirtualConsolePort {
        pub async fn wait_connected(&mut self) {}

        pub async fn write_all(&mut self, _data: &[u8]) {}

        pub async fn wait_activity(&mut self) -> ConsoleEvent {
            ConsoleEvent::Disconnected
        }
    }

    /// Initialize virtual peripherals from `generated_pins` for host testing.
    pub async fn init() -> BoardPeripherals {
        BoardPeripherals {
            led: VirtualLedOutput {
                is_high: false,
                pin: generated_pins::LED1_PIN,
            },
            button: VirtualButtonInput {
                pin: generated_pins::BTN1_PIN,
            },
            console: VirtualConsolePort,
        }
    }
}

// ─── Pluggable custom McuFamilyPack target hook ───────────────────

#[cfg(feature = "custom_family")]
pub mod custom_family {
    use embassy_executor::Spawner;

    use super::{generated_pins, BoardPeripherals, ConsoleEvent};

    /// Generic GPIO output handle replaced by a generated `McuFamilyPack` module.
    #[derive(Debug, Default)]
    pub struct CustomLedOutput {
        pub is_high: bool,
        pub pin: u8,
    }

    impl CustomLedOutput {
        pub fn set_high(&mut self) {
            self.is_high = true;
        }

        pub fn set_low(&mut self) {
            self.is_high = false;
        }
    }

    /// Generic button input handle replaced by a generated `McuFamilyPack` module.
    #[derive(Debug, Default)]
    pub struct CustomButtonInput {
        pub pin: u8,
    }

    impl CustomButtonInput {
        pub async fn wait_for_falling_edge(&mut self) {}
    }

    /// Generic console port replaced by a generated `McuFamilyPack` module.
    #[derive(Debug, Default)]
    pub struct CustomConsolePort;

    impl CustomConsolePort {
        pub async fn wait_connected(&mut self) {}

        pub async fn write_all(&mut self, _data: &[u8]) {}

        pub async fn wait_activity(&mut self) -> ConsoleEvent {
            ConsoleEvent::Disconnected
        }
    }

    /// Hook entry point populated when `export_cargo` scaffolds a new `McuFamilyPack`.
    pub async fn init(_spawner: Spawner) -> BoardPeripherals {
        BoardPeripherals {
            led: CustomLedOutput {
                is_high: false,
                pin: generated_pins::LED1_PIN,
            },
            button: CustomButtonInput {
                pin: generated_pins::BTN1_PIN,
            },
            console: CustomConsolePort,
        }
    }
}

// ─── Cross-platform type aliases ──────────────────────────────────

#[cfg(feature = "virtual")]
pub type LedOutput = virtual_board::VirtualLedOutput;
#[cfg(feature = "esp32s3")]
pub type LedOutput = esp_hal::gpio::Output<'static>;
#[cfg(feature = "custom_family")]
pub type LedOutput = custom_family::CustomLedOutput;

#[cfg(feature = "virtual")]
pub type ButtonInput = virtual_board::VirtualButtonInput;
#[cfg(feature = "esp32s3")]
pub type ButtonInput = esp_hal::gpio::Input<'static>;
#[cfg(feature = "custom_family")]
pub type ButtonInput = custom_family::CustomButtonInput;

#[cfg(feature = "virtual")]
pub type ConsolePort = virtual_board::VirtualConsolePort;
#[cfg(feature = "custom_family")]
pub type ConsolePort = custom_family::CustomConsolePort;

#[cfg(feature = "esp32s3")]
pub struct ConsolePort {
    tx: esp_hal::usb::usb_serial_jtag::UsbSerialJtagTx<'static, esp_hal::Async>,
    rx: esp_hal::usb::usb_serial_jtag::UsbSerialJtagRx<'static, esp_hal::Async>,
}

#[cfg(feature = "esp32s3")]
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
    pub async fn write_all(&mut self, data: &[u8]) {
        use embedded_io_async::Write;
        let _ = self.tx.write_all(data).await;
        let _ = self.tx.flush().await;
    }

    /// Wait for an Enter keystroke from the host.
    pub async fn wait_activity(&mut self) -> ConsoleEvent {
        use embedded_io_async::Read;
        let mut buf = [0u8; 64];
        loop {
            match self.rx.read(&mut buf).await {
                Ok(n) if buf[..n].iter().any(|&b| b == b'\r' || b == b'\n') => {
                    return ConsoleEvent::Refresh;
                }
                Ok(_) => {}
                Err(_) => embassy_futures::yield_now().await,
            }
        }
    }
}

// ─── Board abstraction ────────────────────────────────────────────

pub struct Board;

impl Board {
    /// Configure clocks, start the time driver, and return board peripherals
    /// mapped from `generated_pins.rs`.
    #[cfg(feature = "virtual")]
    pub async fn init() -> BoardPeripherals {
        virtual_board::init().await
    }

    /// Configure clocks, start the time driver, and return board peripherals
    /// mapped from `generated_pins.rs`.
    #[cfg(not(feature = "virtual"))]
    pub async fn init(spawner: embassy_executor::Spawner) -> BoardPeripherals {
        #[cfg(feature = "esp32s3")]
        return esp32s3::init(spawner).await;
        #[cfg(feature = "custom_family")]
        return custom_family::init(spawner).await;
    }
}

/// Board-specific peripherals handed to the application.
pub struct BoardPeripherals {
    pub led: LedOutput,
    pub button: ButtonInput,
    pub console: ConsolePort,
}
