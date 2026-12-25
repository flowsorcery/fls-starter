//! Waveshare ESP32-S31-Zero (`N32R32` / `N16R16`, dual RISC-V `riscv32imafc`) — `esp-hal 1.3.0` + `esp-rtos 0.5.0`.
//!
//! Target: `riscv32imafc-unknown-none-elf` (standard `rustup` `stable` >= 1.100.0).
//!
//! Verified onboard pin assignments (from Waveshare schematic):
//! - `GPIO60`: onboard WS2812B-1010 RGB LED (via Q1 level shifter; Boot Mode select 3 strapping pin)
//! - `GPIO61`: onboard BOOT button S1 (active-low, 10 kOhm pull-up; Boot Mode select 4 strapping pin)
//! - `GPIO34` / `GPIO33`: USB Serial/JTAG DP / DM (shared with `J2-34` / `J2-32`)
//!
//! Octal PSRAM (in-package 32 MB on `N32R32`, 16 MB on `N16R16`) is initialized explicitly
//! via `esp_hal::psram::Psram` and registered with `esp_alloc::psram_allocator!`.

use defmt::info;
use embassy_executor::Spawner;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Pull};
use esp_hal::psram::{Psram, PsramConfig, PsramSize};
use esp_hal::rmt::{PulseCode, Rmt, RmtConfig, TxChannel, TxConfig};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_hal::usb::usb_serial_jtag::{Config as UsbConfig, UsbSerialJtag};
use esp_hal::Blocking;
use static_cell::StaticCell;

use super::{BoardPeripherals, ConsolePort};

/// Onboard WS2812B-1010 RGB LED data pin (via Q1 level shifter).
pub const LED_PIN: u8 = 60;
/// Onboard active-low BOOT button pin (S1).
pub const BUTTON_PIN: u8 = 61;

/// Onboard SPI flash size in MiB for the selected SKU feature.
#[cfg(feature = "esp32s31_zero_n32r32")]
pub const FLASH_MB: usize = 32;
/// In-package Octal PSRAM size in MiB for the selected SKU feature.
#[cfg(feature = "esp32s31_zero_n32r32")]
pub const PSRAM_MB: usize = 32;

/// Onboard SPI flash size in MiB for the selected SKU feature.
#[cfg(feature = "esp32s31_zero_n16r16")]
pub const FLASH_MB: usize = 16;
/// In-package Octal PSRAM size in MiB for the selected SKU feature.
#[cfg(feature = "esp32s31_zero_n16r16")]
pub const PSRAM_MB: usize = 16;

const fn bytes_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg(feature = "esp32s31_zero_n32r32")]
const _: () = {
    assert!(FLASH_MB == 32);
    assert!(PSRAM_MB == 32);
    assert!(bytes_eq(crate::BOARD_NAME.as_bytes(), b"esp32s31_zero_n32r32"));
};

#[cfg(feature = "esp32s31_zero_n16r16")]
const _: () = {
    assert!(FLASH_MB == 16);
    assert!(PSRAM_MB == 16);
    assert!(bytes_eq(crate::BOARD_NAME.as_bytes(), b"esp32s31_zero_n16r16"));
};

static RMT: StaticCell<Rmt<'static, Blocking>> = StaticCell::new();

const DEFAULT_RGB: (u8, u8, u8) = (0, 64, 128);
const DEFAULT_BRIGHTNESS: u8 = 24;

/// Encode a single WS2812B pixel (GRB byte order) with software brightness scaling
/// at an RMT channel tick rate of 10 MHz (1 tick = 100 ns).
///
/// Timings:
///   T0H = 400 ns (4 ticks), T0L = 800 ns (8 ticks)
///   T1H = 800 ns (8 ticks), T1L = 400 ns (4 ticks)
///   Reset >= 50 us (600 ticks = 60 us)
fn ws2812_encode_scaled(r: u8, g: u8, b: u8, brightness: u8) -> [PulseCode; 25] {
    let scale = |v: u8| -> u8 { ((v as u16 * brightness as u16) / 255) as u8 };
    let grb = [scale(g), scale(r), scale(b)];
    let mut pulses = [PulseCode::end_marker(); 25];
    let mut idx = 0;
    for byte in grb {
        for bit in (0..8).rev() {
            pulses[idx] = if (byte >> bit) & 1 != 0 {
                PulseCode::new(Level::High, 8, Level::Low, 4)
            } else {
                PulseCode::new(Level::High, 4, Level::Low, 8)
            };
            idx += 1;
        }
    }
    pulses[24] = PulseCode::new(Level::Low, 600, Level::Low, 0);
    pulses
}

/// Synchronous WS2812B LED wrapper behind `fls_boards::LedOutput`.
///
/// Keeps `app/src/main.rs` completely board-agnostic by exposing the same
/// `set_high`, `set_low`, and `toggle` surface as `gpio::Output`, plus
/// `set_rgb` for addressable color control.
pub struct Ws2812LedOutput {
    tx: TxChannel<'static, Blocking>,
    is_on: bool,
    rgb: (u8, u8, u8),
    brightness: u8,
}

impl Ws2812LedOutput {
    fn new(tx: TxChannel<'static, Blocking>) -> Self {
        let mut led = Self {
            tx,
            is_on: false,
            rgb: DEFAULT_RGB,
            brightness: DEFAULT_BRIGHTNESS,
        };
        led.transmit_rgb(0, 0, 0, 0);
        led
    }

    fn transmit_rgb(&mut self, r: u8, g: u8, b: u8, brightness: u8) {
        let pulses = ws2812_encode_scaled(r, g, b, brightness);
        let _ = self.tx.transmit(&pulses);
    }

    /// Turn the LED on using the currently configured RGB color and brightness.
    pub fn set_high(&mut self) {
        self.is_on = true;
        let (r, g, b) = self.rgb;
        self.transmit_rgb(r, g, b, self.brightness);
    }

    /// Turn the LED off while preserving the configured RGB color and brightness.
    pub fn set_low(&mut self) {
        self.is_on = false;
        self.transmit_rgb(0, 0, 0, 0);
    }

    /// Toggle the LED between off and the currently configured RGB color.
    pub fn toggle(&mut self) {
        if self.is_on {
            self.set_low();
        } else {
            self.set_high();
        }
    }

    /// Set the RGB color and brightness (0..=255) and transmit immediately.
    pub fn set_rgb(&mut self, r: u8, g: u8, b: u8, brightness: u8) {
        self.rgb = (r, g, b);
        self.brightness = brightness;
        self.is_on = (r != 0 || g != 0 || b != 0) && brightness != 0;
        self.transmit_rgb(r, g, b, brightness);
    }
}

pub async fn init(_spawner: Spawner) -> BoardPeripherals {
    // Internal SRAM heap reserved for radio/internal allocations before PSRAM is added.
    esp_alloc::heap_allocator!(size: 96 * 1024);

    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);

    let psram = Psram::new(
        p.PSRAM,
        PsramConfig {
            size: PsramSize::Size(PSRAM_MB * 1024 * 1024),
            ..Default::default()
        },
    );
    let psram_bytes = psram.size();
    esp_alloc::psram_allocator!(&psram);

    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0);

    info!(
        "[bsp] {} initialized (flash={}MB psram={}B heap_free={}B)",
        crate::BOARD_NAME,
        FLASH_MB,
        psram_bytes,
        esp_alloc::HEAP.free()
    );

    let (rx, tx) = UsbSerialJtag::new(p.USB_DEVICE, p.GPIO34, p.GPIO33, UsbConfig::default())
        .expect("USB Serial/JTAG init")
        .into_async()
        .split();

    let rmt = RMT.init(Rmt::new(p.RMT, RmtConfig::default()).expect("RMT init"));
    let tx_cfg = TxConfig::default().with_tick_rate(Rate::from_mhz(10));
    let ws_tx = rmt
        .tx_channel(p.RMT_CH0, tx_cfg)
        .expect("RMT TX ch0")
        .with_pin(p.GPIO60);

    BoardPeripherals {
        led: Ws2812LedOutput::new(ws_tx),
        // Onboard BOOT button on GPIO61 (active low).
        button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
        console: ConsolePort::new_serial_jtag(tx, rx),
    }
}
