//! Extended Volume 2 Board Support Package: one codebase, three targets.
//!
//! Exactly one board feature (`pico2w`, `esp32s3`, `esp32s31_zero_n32r32`,
//! `esp32s31_zero_n16r16`, or `nucleo_u545`) must be enabled; `compile_error!`
//! guards below turn missing or conflicting board selections into an immediate
//! compile failure.
//!
//! # Capability Profiles
//! - Base API at the crate root (Book 1 Chapters 4–8): [`Board::init`], [`Board::target_name`],
//!   [`BoardPeripherals`], [`LedOutput`], [`ButtonInput`], [`SensorI2c`], [`SensorI2cBus`],
//!   [`TrafficLight`], [`BUTTON_DEBOUNCE`].
//! - Book 1 capability modules (`fls_boards::<profile>` and `fls_boards::bsp::<profile>`):
//!   `sensors`, `usb`, `power`, `wifi`, `wdt`, `multicore`, `ota`, `trace`, `full`.
//! - Volume 2 production capability modules:
//!   - [`uid`] (`uid`) — immutable factory silicon UID reads (`ChipUid`)
//!   - [`storage`] (`storage`) — `FlashPartitionMap`, `sequential-storage` KV flash, `.smcb` policy slot
//!   - [`forensics`] (`forensics`) — CRC32-verified retained crash RAM & reset cause decoder
//!   - `realtime` (`realtime`) — onboard PWM + DMA ADC loopback
//!   - `link` (`link`) — framed COBS + CRC32 async UART board-to-board / host-peer link
//!   - `lab` (`usb` + `sensors` + `wdt` + optional `power`, `storage`, `forensics`, `uid`, `link`, `trace`) — zero-heap combined bench profile
//!   - `rt_lab` (`usb` + `realtime` + `wdt` + optional `trace`, `multicore`) — zero-heap real-time loopback bench profile
//!   - `pico2w-prod`, `esp32s3-prod`, `esp32s31_zero_n32r32-prod`, `esp32s31_zero_n16r16-prod`,
//!     `nucleo-prod` (+ `nucleo-wifi`) composite production suites.

#![no_std]
#![warn(missing_docs)]

use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::Duration;

#[cfg(feature = "pico2w")]
pub mod pico2w;

#[cfg(feature = "esp32s3")]
pub mod esp32s3;

#[cfg(feature = "esp32s31_zero")]
pub mod esp32s31_zero;

#[cfg(all(
    any(feature = "esp32s3", feature = "esp32s31_zero"),
    any(
        feature = "storage",
        feature = "esp32s3-ota",
        feature = "esp32s31_zero-ota"
    )
))]
pub(crate) mod esp_flash;

#[cfg(feature = "nucleo_u545")]
pub mod nucleo_u545;

pub mod forensics;
#[cfg(feature = "link")]
pub mod link;
pub mod storage;
pub mod uid;

// ─── Compile-time guards: exactly one board & valid capability combinations ──

#[cfg(not(any(
    feature = "pico2w",
    feature = "esp32s3",
    feature = "esp32s31_zero",
    feature = "nucleo_u545"
)))]
compile_error!(
    "select exactly one board feature: pico2w | esp32s3 | esp32s31_zero_n32r32 | esp32s31_zero_n16r16 | nucleo_u545"
);

#[cfg(any(
    all(feature = "pico2w", feature = "esp32s3"),
    all(feature = "pico2w", feature = "esp32s31_zero"),
    all(feature = "pico2w", feature = "nucleo_u545"),
    all(feature = "esp32s3", feature = "esp32s31_zero"),
    all(feature = "esp32s3", feature = "nucleo_u545"),
    all(feature = "esp32s31_zero", feature = "nucleo_u545"),
))]
compile_error!("multiple board features enabled — select only one");

#[cfg(all(
    feature = "esp32s31_zero",
    not(any(feature = "esp32s31_zero_n32r32", feature = "esp32s31_zero_n16r16"))
))]
compile_error!(
    "select an ESP32-S31-Zero SKU feature: esp32s31_zero_n32r32 | esp32s31_zero_n16r16"
);

#[cfg(all(feature = "esp32s31_zero_n32r32", feature = "esp32s31_zero_n16r16"))]
compile_error!("multiple ESP32-S31-Zero SKU features enabled — select only one");

#[cfg(all(
    feature = "esp32s31_zero",
    any(feature = "sensors", feature = "realtime", feature = "link")
))]
compile_error!(
    "esp32s31_zero implements the *-prod shadow stack only (Option 3A); sensors, realtime, and link are not supported"
);

#[cfg(all(feature = "wifi", not(feature = "pico2w")))]
compile_error!("the `wifi` feature is a legacy alias for `pico2w`; use `nucleo-wifi`, `esp32s3-wifi`, or `esp32s31_zero-wifi` instead");

#[cfg(all(
    feature = "usb",
    not(any(
        feature = "pico2w-usb",
        feature = "nucleo-usb",
        feature = "esp32s3-usb",
        feature = "esp32s31_zero-usb",
    ))
))]
compile_error!(
    "select a board-qualified USB profile: pico2w-usb | nucleo-usb | esp32s3-usb | esp32s31_zero-usb"
);

#[cfg(all(
    feature = "trace",
    not(any(
        feature = "pico2w-trace",
        feature = "nucleo-trace",
        feature = "esp32s3-trace",
        feature = "esp32s31_zero-trace",
        feature = "pico2w-usb",
        feature = "nucleo-usb",
        feature = "esp32s3-usb",
        feature = "esp32s31_zero-usb",
    ))
))]
compile_error!(
    "select a board-qualified trace profile: pico2w-trace | nucleo-trace | esp32s3-trace | esp32s31_zero-trace (or pair `trace` with `*-usb`)"
);

// ─── Active-board capability profile re-exports (top-level & `bsp::`) ───────

/// Chapter 9 sensor profile (`I2C` + shared `SPI`) for the selected board.
#[cfg(all(feature = "esp32s3", feature = "sensors"))]
pub use esp32s3::sensors;
/// Chapter 9 sensor profile (`I2C` + shared `SPI`) for the selected board.
#[cfg(all(feature = "nucleo_u545", feature = "sensors"))]
pub use nucleo_u545::sensors;
/// Chapter 9 sensor profile (`I2C` + shared `SPI`) for the selected board.
#[cfg(all(feature = "pico2w", feature = "sensors"))]
pub use pico2w::sensors;

/// Chapter 10 & 18 USB serial console profile for the selected board.
#[cfg(feature = "esp32s3-usb")]
pub use esp32s3::usb;
/// Chapter 10 & 18 USB serial console profile for the selected board.
#[cfg(feature = "esp32s31_zero-usb")]
pub use esp32s31_zero::usb;
/// Chapter 10 & 18 USB serial console profile for the selected board.
#[cfg(feature = "nucleo-usb")]
pub use nucleo_u545::usb;
/// Chapter 10 & 18 USB serial console profile for the selected board.
#[cfg(feature = "pico2w-usb")]
pub use pico2w::usb;

/// Chapter 11 ADC battery & low-power profile for the selected board.
#[cfg(all(feature = "esp32s3", feature = "power"))]
pub use esp32s3::power;
/// Chapter 11 ADC battery & low-power profile for the selected board.
#[cfg(all(feature = "esp32s31_zero", feature = "power"))]
pub use esp32s31_zero::power;
/// Chapter 11 ADC battery & low-power profile for the selected board.
#[cfg(all(feature = "nucleo_u545", feature = "power"))]
pub use nucleo_u545::power;
/// Chapter 11 ADC battery & low-power profile for the selected board.
#[cfg(all(feature = "pico2w", feature = "power"))]
pub use pico2w::power;

/// Chapter 12 & 13 WiFi / network transport profile for ESP32-S3.
#[cfg(feature = "esp32s3-wifi")]
pub use esp32s3::wifi;
/// Chapter 12 & 13 WiFi 6 / network transport profile for ESP32-S31-Zero.
#[cfg(feature = "esp32s31_zero-wifi")]
pub use esp32s31_zero::wifi;
/// Chapter 12 & 13 WiFi / USB-bridge network transport profile for Nucleo-U545RE.
#[cfg(all(
    feature = "nucleo_u545",
    any(feature = "nucleo-wifi", feature = "nucleo-usb")
))]
pub use nucleo_u545::wifi;
/// Chapter 12 & 13 WiFi / network transport profile for the selected board.
#[cfg(all(feature = "pico2w", feature = "wifi"))]
pub use pico2w::wifi;

/// Chapter 14 hardware watchdog & priority-tier profile for the selected board.
#[cfg(all(feature = "esp32s3", feature = "wdt"))]
pub use esp32s3::wdt;
/// Chapter 14 hardware watchdog & priority-tier profile for the selected board.
#[cfg(all(feature = "esp32s31_zero", feature = "wdt"))]
pub use esp32s31_zero::wdt;
/// Chapter 14 hardware watchdog & priority-tier profile for the selected board.
#[cfg(all(feature = "nucleo_u545", feature = "wdt"))]
pub use nucleo_u545::wdt;
/// Chapter 14 hardware watchdog & priority-tier profile for the selected board.
#[cfg(all(feature = "pico2w", feature = "wdt"))]
pub use pico2w::wdt;

/// Chapter 15 dual-core / dual-domain partitioned hardware profile for the selected board.
#[cfg(all(feature = "esp32s3", feature = "multicore"))]
pub use esp32s3::multicore;
/// Chapter 15 dual-core / dual-domain partitioned hardware profile for the selected board.
#[cfg(all(feature = "esp32s31_zero", feature = "multicore"))]
pub use esp32s31_zero::multicore;
/// Chapter 15 dual-core / dual-domain partitioned hardware profile for the selected board.
#[cfg(all(feature = "nucleo_u545", feature = "multicore"))]
pub use nucleo_u545::multicore;
/// Chapter 15 dual-core / dual-domain partitioned hardware profile for the selected board.
#[cfg(all(feature = "pico2w", feature = "multicore"))]
pub use pico2w::multicore;

/// Chapter 16 OTA trial-boot profile for the selected board.
#[cfg(feature = "esp32s3-ota")]
pub use esp32s3::ota;
/// Chapter 16 OTA trial-boot profile for the selected board.
#[cfg(feature = "esp32s31_zero-ota")]
pub use esp32s31_zero::ota;
/// Chapter 16 OTA trial-boot profile for the selected board.
#[cfg(feature = "nucleo-ota")]
pub use nucleo_u545::ota;
/// Chapter 16 OTA trial-boot profile for the selected board.
#[cfg(feature = "pico2w-ota")]
pub use pico2w::ota;

/// Chapter 17 logic-analyzer trace & profiling profile for the selected board.
#[cfg(any(
    feature = "esp32s3-trace",
    all(feature = "esp32s3-usb", feature = "trace")
))]
pub use esp32s3::trace;
/// Chapter 17 logic-analyzer trace & profiling profile for the selected board.
#[cfg(any(
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
pub use esp32s31_zero::trace;
/// Chapter 17 logic-analyzer trace & profiling profile for the selected board.
#[cfg(any(
    feature = "nucleo-trace",
    all(feature = "nucleo-usb", feature = "trace")
))]
pub use nucleo_u545::trace;
/// Chapter 17 logic-analyzer trace & profiling profile for the selected board.
#[cfg(any(
    feature = "pico2w-trace",
    all(feature = "pico2w-usb", feature = "trace")
))]
pub use pico2w::trace;

/// Chapter 19 full-system capstone profile for the selected board.
#[cfg(feature = "esp32s3-full")]
pub use esp32s3::full;
/// Chapter 19 full-system capstone profile for the selected board.
#[cfg(feature = "esp32s31_zero-full")]
pub use esp32s31_zero::full;
/// Chapter 19 full-system capstone profile for the selected board.
#[cfg(feature = "nucleo-full")]
pub use nucleo_u545::full;
/// Chapter 19 full-system capstone profile for the selected board.
#[cfg(feature = "pico2w-full")]
pub use pico2w::full;

/// Volume 2 zero-heap combined bench profile (USB + I2C sensors + WDT + optional ADC/storage/forensics/uid/link/trace).
#[cfg(all(feature = "esp32s3-usb", feature = "sensors", feature = "wdt"))]
pub use esp32s3::lab;
/// Volume 2 zero-heap combined bench profile (USB + I2C sensors + WDT + optional ADC/storage/forensics/uid/link/trace).
#[cfg(all(feature = "nucleo-usb", feature = "sensors", feature = "wdt"))]
pub use nucleo_u545::lab;
/// Volume 2 zero-heap combined bench profile (USB + I2C sensors + WDT + optional ADC/storage/forensics/uid/link/trace).
#[cfg(all(feature = "pico2w-usb", feature = "sensors", feature = "wdt"))]
pub use pico2w::lab;

/// Volume 2 zero-heap deterministic real-time loopback bench profile
/// (USB + 20 kHz PWM/DMA-ADC loopback + WDT + optional `trace`/`multicore`).
#[cfg(all(feature = "esp32s3-usb", feature = "realtime", feature = "wdt"))]
pub use esp32s3::rt_lab;
/// Volume 2 zero-heap deterministic real-time loopback bench profile
/// (USB + 20 kHz PWM/DMA-ADC loopback + WDT + optional `trace`/`multicore`).
#[cfg(all(feature = "nucleo-usb", feature = "realtime", feature = "wdt"))]
pub use nucleo_u545::rt_lab;
/// Volume 2 zero-heap deterministic real-time loopback bench profile
/// (USB + 20 kHz PWM/DMA-ADC loopback + WDT + optional `trace`/`multicore`).
#[cfg(all(feature = "pico2w-usb", feature = "realtime", feature = "wdt"))]
pub use pico2w::rt_lab;

#[cfg(all(feature = "esp32s3", feature = "storage"))]
use esp32s3::storage as active_storage;
#[cfg(all(feature = "esp32s31_zero", feature = "storage"))]
use esp32s31_zero::storage as active_storage;
#[cfg(all(feature = "nucleo_u545", feature = "storage"))]
use nucleo_u545::storage as active_storage;
#[cfg(all(feature = "pico2w", feature = "storage"))]
use pico2w::storage as active_storage;

#[cfg(all(feature = "esp32s3", feature = "forensics"))]
use esp32s3::forensics as active_forensics;
#[cfg(all(feature = "esp32s31_zero", feature = "forensics"))]
use esp32s31_zero::forensics as active_forensics;
#[cfg(all(feature = "nucleo_u545", feature = "forensics"))]
use nucleo_u545::forensics as active_forensics;
#[cfg(all(feature = "pico2w", feature = "forensics"))]
use pico2w::forensics as active_forensics;

#[cfg(all(feature = "esp32s3", feature = "uid"))]
use esp32s3::uid as active_uid;
#[cfg(all(feature = "esp32s31_zero", feature = "uid"))]
use esp32s31_zero::uid as active_uid;
#[cfg(all(feature = "nucleo_u545", feature = "uid"))]
use nucleo_u545::uid as active_uid;
#[cfg(all(feature = "pico2w", feature = "uid"))]
use pico2w::uid as active_uid;

/// Volume 2 onboard PWM + DMA ADC loopback profile for the selected board.
#[cfg(all(feature = "esp32s3", feature = "realtime"))]
pub use esp32s3::realtime;
/// Volume 2 onboard PWM + DMA ADC loopback profile for the selected board.
#[cfg(all(feature = "nucleo_u545", feature = "realtime"))]
pub use nucleo_u545::realtime;
/// Volume 2 onboard PWM + DMA ADC loopback profile for the selected board.
#[cfg(all(feature = "pico2w", feature = "realtime"))]
pub use pico2w::realtime;

#[cfg(all(feature = "esp32s3", feature = "link"))]
use esp32s3::link as active_link;
#[cfg(all(feature = "nucleo_u545", feature = "link"))]
use nucleo_u545::link as active_link;
#[cfg(all(feature = "pico2w", feature = "link"))]
use pico2w::link as active_link;

/// Convenience namespace grouping every enabled capability profile under `fls_boards::bsp::*`.
pub mod bsp {
    pub use super::{
        forensics, storage, uid, Board, BoardPeripherals, ButtonInput, LedOutput, SensorI2c,
        SensorI2cBus, TrafficLight, BUTTON_DEBOUNCE,
    };

    #[cfg(feature = "sensors")]
    pub use super::sensors;

    #[cfg(any(
        feature = "pico2w-usb",
        feature = "nucleo-usb",
        feature = "esp32s3-usb",
        feature = "esp32s31_zero-usb",
    ))]
    pub use super::usb;

    #[cfg(feature = "power")]
    pub use super::power;

    #[cfg(any(
        all(feature = "pico2w", feature = "wifi"),
        feature = "nucleo-wifi",
        feature = "nucleo-usb",
        feature = "esp32s3-wifi",
        feature = "esp32s31_zero-wifi",
    ))]
    pub use super::wifi;

    #[cfg(feature = "wdt")]
    pub use super::wdt;

    #[cfg(feature = "multicore")]
    pub use super::multicore;

    #[cfg(any(
        feature = "pico2w-ota",
        feature = "nucleo-ota",
        feature = "esp32s3-ota",
        feature = "esp32s31_zero-ota",
    ))]
    pub use super::ota;

    #[cfg(any(
        feature = "pico2w-trace",
        feature = "nucleo-trace",
        feature = "esp32s3-trace",
        feature = "esp32s31_zero-trace",
        all(
            feature = "trace",
            any(
                feature = "pico2w-usb",
                feature = "nucleo-usb",
                feature = "esp32s3-usb",
                feature = "esp32s31_zero-usb",
            )
        )
    ))]
    pub use super::trace;

    #[cfg(any(
        feature = "pico2w-full",
        feature = "nucleo-full",
        feature = "esp32s3-full",
        feature = "esp32s31_zero-full",
    ))]
    pub use super::full;

    #[cfg(all(
        feature = "sensors",
        feature = "wdt",
        any(
            feature = "pico2w-usb",
            feature = "nucleo-usb",
            feature = "esp32s3-usb"
        )
    ))]
    pub use super::lab;

    #[cfg(all(
        feature = "realtime",
        feature = "wdt",
        any(
            feature = "pico2w-usb",
            feature = "nucleo-usb",
            feature = "esp32s3-usb"
        )
    ))]
    pub use super::rt_lab;

    #[cfg(feature = "realtime")]
    pub use super::realtime;

    #[cfg(feature = "link")]
    pub use super::link;
}

// ─── Cross-platform type aliases (base API) ──────────────────────────────────

/// Status LED GPIO output type for the selected board.
#[cfg(feature = "pico2w")]
pub type LedOutput = embassy_rp::gpio::Output<'static>;

/// Status LED GPIO output type for the selected board.
#[cfg(any(feature = "esp32s3", feature = "esp32s31_zero"))]
pub type LedOutput = esp_hal::gpio::Output<'static>;

/// Status LED GPIO output type for the selected board.
#[cfg(feature = "nucleo_u545")]
pub type LedOutput = embassy_stm32::gpio::Output<'static>;

/// Wake-capable active-low button input type for the selected board.
#[cfg(feature = "pico2w")]
pub type ButtonInput = embassy_rp::gpio::Input<'static>;

/// Wake-capable active-low button input type for the selected board.
#[cfg(any(feature = "esp32s3", feature = "esp32s31_zero"))]
pub type ButtonInput = esp_hal::gpio::Input<'static>;

/// Wake-capable active-low button input type for the selected board.
#[cfg(feature = "nucleo_u545")]
pub type ButtonInput = embassy_stm32::exti::ExtiInput<'static, embassy_stm32::mode::Async>;

/// Async 400 kHz I2C bus type for onboard/external sensors on the selected board.
#[cfg(feature = "pico2w")]
pub type SensorI2c =
    embassy_rp::i2c::I2c<'static, embassy_rp::peripherals::I2C0, embassy_rp::i2c::Async>;

/// Async 400 kHz I2C bus type for onboard/external sensors on the selected board.
#[cfg(any(feature = "esp32s3", feature = "esp32s31_zero"))]
pub type SensorI2c = esp_hal::i2c::master::I2c<'static, esp_hal::Async>;

/// Async 400 kHz I2C bus type for onboard/external sensors on the selected board.
#[cfg(feature = "nucleo_u545")]
pub type SensorI2c =
    embassy_stm32::i2c::I2c<'static, embassy_stm32::mode::Async, embassy_stm32::i2c::Master>;

/// Shared async sensor I2C bus protected by a [`NoopRawMutex`] within one executor.
pub type SensorI2cBus = Mutex<NoopRawMutex, SensorI2c>;

/// The three lamps of Chapter 5's traffic light, one output per lamp.
pub struct TrafficLight {
    /// Red lamp (`PB10` on Nucleo, `GP6` on Pico 2 W, `GPIO16` on ESP32-S3).
    pub red: LedOutput,
    /// Amber lamp (`PB5` on Nucleo, `GP7` on Pico 2 W, `GPIO17` on ESP32-S3).
    pub amber: LedOutput,
    /// Green lamp (`PA8` on Nucleo, `GP8` on Pico 2 W, `GPIO18` on ESP32-S3).
    pub green: LedOutput,
}

/// Recommended quiet-period debounce window for active-low tactile buttons.
pub const BUTTON_DEBOUNCE: Duration = Duration::from_millis(20);

// ─── Board abstraction (base API) ─────────────────────────────────────────────

/// Hardware handles initialized and handed to the application by [`Board::init`].
pub struct BoardPeripherals {
    /// Status LED output (`PA5` on Nucleo, `GP15` on Pico 2 W, `GPIO4` on ESP32-S3).
    pub led: LedOutput,
    /// Active-low, pull-up button input (`PC13` on Nucleo, `GP14` on Pico 2 W, `GPIO0` on ESP32-S3).
    pub button: ButtonInput,
    /// Async 400 kHz I2C bus (`I2C1` on Nucleo, `I2C0` on Pico 2 W and ESP32-S3).
    pub i2c: SensorI2c,
    /// The red, amber and green lamps of the Chapter 5 traffic light.
    pub traffic_light: TrafficLight,
    /// CYW43439 radio control handle when `pico2w` + `wifi` are enabled.
    #[cfg(all(feature = "pico2w", feature = "wifi"))]
    pub wifi_control: cyw43::Control<'static>,
    /// Embassy DHCPv4 TCP/IP network stack when `pico2w` + `wifi` are enabled.
    #[cfg(all(feature = "pico2w", feature = "wifi"))]
    pub net_stack: embassy_net::Stack<'static>,
}

/// Unified board entry point isolating pins, clocks, interrupts, and time drivers.
pub struct Board;

impl Board {
    /// Configure clocks, start the time driver, spawn board worker tasks, and
    /// return initialized peripherals. Call once from `main` before spawning
    /// platform-agnostic producers and state-machine actors.
    pub async fn init(spawner: Spawner) -> BoardPeripherals {
        #[cfg(feature = "pico2w")]
        return pico2w::init(spawner).await;
        #[cfg(feature = "esp32s3")]
        return esp32s3::init(spawner).await;
        #[cfg(feature = "esp32s31_zero")]
        return esp32s31_zero::init(spawner).await;
        #[cfg(feature = "nucleo_u545")]
        return nucleo_u545::init(spawner).await;
    }

    /// Return the compile-time target board feature name.
    pub const fn target_name() -> &'static str {
        #[cfg(feature = "pico2w")]
        return "pico2w";
        #[cfg(feature = "esp32s3")]
        return "esp32s3";
        #[cfg(feature = "esp32s31_zero_n32r32")]
        return "esp32s31_zero_n32r32";
        #[cfg(feature = "esp32s31_zero_n16r16")]
        return "esp32s31_zero_n16r16";
        #[cfg(feature = "nucleo_u545")]
        return "nucleo_u545";
    }
}
