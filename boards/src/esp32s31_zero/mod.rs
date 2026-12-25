//! Waveshare ESP32-S31-Zero (dual-core RISC-V 320 MHz, Wi-Fi 6 / BLE 5.4 / 802.15.4)
//! — `esp-hal 1.3` + `esp-rtos 0.5` + `esp-radio 1.0.0-rc.0`.
//!
//! Option 3A scope: implements the `*-prod` hybrid MQTT shadow stack only
//! (`esp32s31_zero_n32r32-prod` and `esp32s31_zero_n16r16-prod`).
//!
//! # Verified Pin Map (15 castellated edge GPIOs + onboard peripherals only)
//! - External status LED (+ 330R): `GPIO2` (edge `H2-13`)
//! - Onboard WS2812B-1010 RGB LED (RMT `RMT_CH0` @ 10 MHz via `Q1`): `GPIO60`
//! - Onboard `BOOT` button (`S1`, active-low, pull-up): `GPIO61`
//! - USB-Serial-JTAG (`USB_DEVICE`): `GPIO34` (DP), `GPIO33` (DM)
//! - Sensor `I2C0` (400 kHz, BME280 @ `0x76`, external pull-ups): `GPIO0` (SDA, `H2-15`), `GPIO1` (SCL, `H2-14`)
//! - Battery `ADC1` (`ADC1_CH2_N` / `ADC1_CH4_SE`, differential SAR, 2:1 divider): `GPIO46` (`H2-8`)
//! - Traffic light (base API): `GPIO48` (red, `H2-6`), `GPIO49` (amber, `H2-5`), `GPIO50` (green, `H2-4`)
//! - Trace / hop-latency probe pins (all edge pads):
//!   - `multicore`: `GPIO3` (`pin_hop`, core 0), `GPIO4` (`pin_send`, core 1)
//!   - `trace`: `GPIO3` (`d0_isr`), `GPIO4` (`d1_fast`), `GPIO5` (`d2_machine`), `GPIO6` (`d3_telemetry`)
//!   - `full`: `GPIO3` (`d2_supervisor`, core 0), `GPIO4` (`d3_fast`, core 1)
//! - Timers & interrupts:
//!   - Default profiles: `TIMG0.timer0` for `esp_rtos::start(...)`
//!   - Watchdog profiles (`wdt`, `ota`, `full`): `TIMG1.timer0` for `esp_rtos::start(...)`,
//!     dedicating `TIMG0` MWDT (`Wdt<TIMG0>`) as `WatchdogHandle` (8 s)
//!   - High-priority `InterruptExecutor<2>`: `FROM_CPU_INTR2 @ Priority::Priority2`
//!     (`FROM_CPU_INTR0` and `FROM_CPU_INTR1` are reserved for IPC in `esp-hal 1.3`)

#[cfg(feature = "forensics")]
pub mod forensics;
#[cfg(feature = "esp32s31_zero-full")]
pub mod full;
#[cfg(feature = "multicore")]
pub mod multicore;
#[cfg(feature = "esp32s31_zero-ota")]
pub mod ota;
#[cfg(feature = "power")]
pub mod power;
#[cfg(feature = "storage")]
pub mod storage;
#[cfg(any(
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
pub mod trace;
#[cfg(feature = "uid")]
pub mod uid;
#[cfg(feature = "esp32s31_zero-usb")]
pub mod usb;
#[cfg(feature = "wdt")]
pub mod wdt;
#[cfg(feature = "esp32s31_zero-wifi")]
pub mod wifi;

#[cfg(feature = "storage")]
use core::cell::RefCell;
#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
use core::cell::UnsafeCell;
#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
use core::mem::MaybeUninit;
#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
use core::sync::atomic::{AtomicBool, Ordering};
use defmt::info;
#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
use embassy_executor::SendSpawner;
use embassy_executor::Spawner;
#[cfg(feature = "esp32s31_zero-wifi")]
use embassy_net::{Config as NetConfig, Runner as NetRunner, Stack, StackResources};
#[cfg(feature = "storage")]
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
#[cfg(feature = "storage")]
use embassy_sync::blocking_mutex::Mutex as BlockingMutex;
#[cfg(feature = "wdt")]
use embassy_time::Duration;
#[cfg(feature = "esp32s31_zero-wifi")]
use esp_alloc as _;
use esp_bootloader_esp_idf as _;
#[cfg(any(feature = "power", feature = "esp32s31_zero-full"))]
use esp_hal::analog::adc::{Adc, AdcPin, FULL_SCALE, ZERO_DIFF_CODE};
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
use esp_hal::interrupt::Priority;
#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace"),
    feature = "esp32s31_zero-wifi"
))]
use esp_hal::peripherals;
#[cfg(any(feature = "power", feature = "esp32s31_zero-full"))]
use esp_hal::peripherals::{ADC1, GPIO46};
#[cfg(feature = "esp32s31_zero-wifi")]
use esp_hal::psram::{Psram, PsramConfig, PsramSize};
#[cfg(any(feature = "esp32s31_zero-full", feature = "esp32s31_zero-usb"))]
use esp_hal::rmt::{PulseCode, Rmt, RmtConfig, TxChannel, TxConfig};
#[cfg(feature = "esp32s31_zero-wifi")]
use esp_hal::rng::Rng;
#[cfg(any(feature = "wdt", feature = "forensics"))]
use esp_hal::rtc_cntl::SocResetReason;
use esp_hal::time::Rate;
#[cfg(feature = "wdt")]
use esp_hal::timer::timg::{MwdtStage, TimerGroup, Wdt};
#[cfg(any(feature = "power", feature = "esp32s31_zero-full"))]
use esp_hal::Blocking;
#[cfg(feature = "esp32s31_zero-wifi")]
use esp_radio::wifi::sta::StationConfig;
#[cfg(feature = "esp32s31_zero-wifi")]
use esp_radio::wifi::{
    AuthenticationMethodConfig, Config as WifiConfig, ControllerConfig, Interface as WifiInterface,
    Protocol, Protocols, WifiController,
};
#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
use esp_rtos::embassy::InterruptExecutor;
#[cfg(any(
    feature = "esp32s31_zero-wifi",
    feature = "storage",
    feature = "esp32s31_zero-usb",
    feature = "esp32s31_zero-full"
))]
use static_cell::StaticCell;

use super::{BoardPeripherals, TrafficLight};

/// Flash capacity in MiB for the selected ESP32-S31-Zero SKU.
#[cfg(feature = "esp32s31_zero_n32r32")]
pub const FLASH_MB: usize = 32;
/// Flash capacity in MiB for the selected ESP32-S31-Zero SKU.
#[cfg(feature = "esp32s31_zero_n16r16")]
pub const FLASH_MB: usize = 16;

/// Octal PSRAM capacity in MiB for the selected ESP32-S31-Zero SKU.
#[cfg(feature = "esp32s31_zero_n32r32")]
pub const PSRAM_MB: usize = 32;
/// Octal PSRAM capacity in MiB for the selected ESP32-S31-Zero SKU.
#[cfg(feature = "esp32s31_zero_n16r16")]
pub const PSRAM_MB: usize = 16;

/// External status LED GPIO pin number (edge pad `H2-13`: `GPIO2`).
pub const LED_PIN: u8 = 2;

/// Onboard WS2812B-1010 RGB LED GPIO pin number (`GPIO60`, via level shifter `Q1`).
pub const RGB_LED_PIN: u8 = 60;

/// Onboard `BOOT` button GPIO pin number (`GPIO61`, active-low with pull-up `R28`).
pub const BUTTON_PIN: u8 = 61;

/// Sensor `I2C0` SDA GPIO pin number (edge pad `H2-15`: `GPIO0`, external pull-up required).
pub const I2C_SDA_PIN: u8 = 0;

/// Sensor `I2C0` SCL GPIO pin number (edge pad `H2-14`: `GPIO1`, external pull-up required).
pub const I2C_SCL_PIN: u8 = 1;

/// Battery `ADC1` GPIO pin number (edge pad `H2-8`: `GPIO46`, `ADC1_CH2_N` / `ADC1_CH4_SE`).
pub const BATTERY_ADC_PIN: u8 = 46;

/// Onboard USB Serial/JTAG D+ pin (`GPIO34`).
pub const USB_DP_PIN: u8 = 34;

/// Onboard USB Serial/JTAG D- pin (`GPIO33`).
pub const USB_DM_PIN: u8 = 33;

/// Perform an ESP32-S31 software system reset.
#[cfg(any(
    feature = "esp32s31_zero-usb",
    feature = "esp32s31_zero-ota",
    feature = "esp32s31_zero-full"
))]
pub fn system_reset() -> ! {
    esp_hal::system::software_reset()
}

#[cfg(any(feature = "esp32s31_zero-full", feature = "esp32s31_zero-usb"))]
static RMT_CELL: StaticCell<Rmt<'static, esp_hal::Async>> = StaticCell::new();

/// Onboard WS2812B-1010 driver on `GPIO60` backed by async `RMT_CH0` @ 10 MHz.
#[cfg(any(feature = "esp32s31_zero-full", feature = "esp32s31_zero-usb"))]
pub struct RgbLed {
    tx: TxChannel<'static, esp_hal::Async>,
}

#[cfg(any(feature = "esp32s31_zero-full", feature = "esp32s31_zero-usb"))]
impl RgbLed {
    pub(crate) fn new(
        rmt: peripherals::RMT<'static>,
        ch0: peripherals::RMT_CH0<'static>,
        pin: peripherals::GPIO60<'static>,
    ) -> Self {
        let rmt = RMT_CELL.init(
            Rmt::new(rmt, RmtConfig::default())
                .expect("init esp32s31 RMT")
                .into_async(),
        );
        let tx_cfg = TxConfig::default().with_tick_rate(Rate::from_mhz(10));
        let tx = rmt
            .async_tx_channel(ch0, tx_cfg)
            .expect("init esp32s31 RMT TX ch0")
            .with_pin(pin);
        Self { tx }
    }

    /// Transmit one GRB WS2812B pixel scaled by `brightness` (`0..=255`).
    pub async fn set_rgb(&mut self, r: u8, g: u8, b: u8, brightness: u8) {
        let scale = |v: u8| -> u8 { ((u16::from(v) * u16::from(brightness)) / 255) as u8 };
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
        let _ = self.tx.transmit_async(&pulses).await;
    }
}

/// Differential-SAR `ADC1` battery voltage reader on `GPIO46` (11 dB attenuation, 2:1 divider).
///
/// ESP32-S31 `esp-hal 1.3.0` does not yet expose curve calibration; readings are
/// converted from the single-ended range above `ZERO_DIFF_CODE` (2198) to
/// `FULL_SCALE` (4393) assuming ~3100 mV full scale before the 2:1 divider.
#[cfg(any(feature = "power", feature = "esp32s31_zero-full"))]
pub struct BatteryAdc {
    adc: Adc<'static, ADC1<'static>, Blocking>,
    pin: AdcPin<GPIO46<'static>, ADC1<'static>, ()>,
}

#[cfg(any(feature = "power", feature = "esp32s31_zero-full"))]
impl BatteryAdc {
    pub(crate) fn new(
        adc: Adc<'static, ADC1<'static>, Blocking>,
        pin: AdcPin<GPIO46<'static>, ADC1<'static>, ()>,
    ) -> Self {
        Self { adc, pin }
    }

    /// Sample `GPIO46` four times and return an estimated battery voltage in millivolts.
    pub fn read_mv(&mut self) -> u16 {
        let mut sum: u32 = 0;
        for _ in 0..4 {
            let raw = self.adc.read_blocking(&mut self.pin).unwrap_or(ZERO_DIFF_CODE);
            sum += u32::from(raw.saturating_sub(ZERO_DIFF_CODE));
        }
        let avg_code = sum / 4;
        let span = u32::from(FULL_SCALE.saturating_sub(ZERO_DIFF_CODE)).max(1);
        let pin_mv = (avg_code * 3100) / span;
        (pin_mv * 2) as u16
    }
}

#[cfg(feature = "wdt")]
pub(crate) const DEFAULT_WDT_WINDOW: Duration = Duration::from_secs(8);

/// Survives software & watchdog resets (cleared only by power-on).
#[cfg(feature = "wdt")]
#[link_section = ".noinit"]
static mut LAST_STATE_CODE: u32 = 0;

/// Record the supervisor/machine state code into `.noinit` RAM across warm resets.
#[cfg(feature = "wdt")]
pub fn record_state_code(code: u32) {
    // SAFETY: Single-writer volatile update to `.noinit` diagnostic word from Core 0 supervisor.
    unsafe {
        core::ptr::write_volatile(core::ptr::addr_of_mut!(LAST_STATE_CODE), code);
    }
}

/// Read the previous state code from `.noinit` RAM (returns `0` after power-on reset).
#[cfg(feature = "wdt")]
pub(crate) fn read_prev_state_code() -> u32 {
    if matches!(
        esp_hal::system::reset_reason(),
        Some(SocResetReason::ChipPowerOn)
    ) {
        0
    } else {
        // SAFETY: Single-reader volatile read at startup of `.noinit` diagnostic word.
        unsafe { core::ptr::read_volatile(core::ptr::addr_of!(LAST_STATE_CODE)) }
    }
}

/// Decode the ESP32-S31 hardware reset reason into [`crate::forensics::ResetCause`].
#[cfg(feature = "forensics")]
pub fn read_hw_reset_cause() -> crate::forensics::ResetCause {
    use crate::forensics::ResetCause;
    match esp_hal::system::reset_reason() {
        Some(SocResetReason::ChipPowerOn) => ResetCause::PowerOn,
        Some(SocResetReason::CoreSw) | Some(SocResetReason::CpuSw) => ResetCause::Software,
        Some(SocResetReason::CoreMwdt0)
        | Some(SocResetReason::CoreMwdt1)
        | Some(SocResetReason::CoreRwdt)
        | Some(SocResetReason::CpuMwdt)
        | Some(SocResetReason::CpuRwdt)
        | Some(SocResetReason::SysRwdt)
        | Some(SocResetReason::SysSuperWdt) => ResetCause::Watchdog,
        Some(SocResetReason::SysBrownOut) => ResetCause::BrownOut,
        _ => ResetCause::Unknown,
    }
}

#[cfg(feature = "storage")]
pub(crate) type SharedEspFlash = crate::esp_flash::EspFlashNor;
#[cfg(feature = "storage")]
pub(crate) type SharedEspFlashMutex = BlockingMutex<NoopRawMutex, RefCell<SharedEspFlash>>;

#[cfg(feature = "storage")]
pub(crate) fn init_flash_mutex(
    flash: SharedEspFlash,
    cell: &'static StaticCell<SharedEspFlashMutex>,
) -> &'static SharedEspFlashMutex {
    cell.init(BlockingMutex::new(RefCell::new(flash)))
}

/// Decode the ESP32-S31 hardware reset reason into a human-readable string.
#[cfg(feature = "wdt")]
pub fn read_and_clear_reset_cause() -> &'static str {
    match esp_hal::system::reset_reason() {
        Some(SocResetReason::ChipPowerOn) => "power-on reset",
        Some(SocResetReason::CoreSw) | Some(SocResetReason::CpuSw) => "software reset",
        Some(SocResetReason::CoreMwdt0) => "TIMG0 MWDT watchdog reset",
        Some(SocResetReason::CoreMwdt1) => "TIMG1 MWDT watchdog reset",
        Some(SocResetReason::CpuMwdt) => "MWDT CPU watchdog reset",
        Some(SocResetReason::CoreRwdt)
        | Some(SocResetReason::CpuRwdt)
        | Some(SocResetReason::SysRwdt) => "RTC watchdog reset",
        Some(SocResetReason::SysSuperWdt) => "super watchdog reset",
        Some(SocResetReason::SysBrownOut) => "brown-out reset",
        Some(_) => "other reset",
        None => "unknown reset",
    }
}

#[cfg(feature = "wdt")]
pub(crate) fn init_timg0_wdt(
    timg0: peripherals::TIMG0<'static>,
) -> Wdt<peripherals::TIMG0<'static>> {
    let tg0 = TimerGroup::new(timg0);
    let mut wdt = tg0.wdt;
    wdt.set_timeout(MwdtStage::Stage0, esp_hal::time::Duration::from_secs(8));
    wdt.enable();
    wdt.feed();
    wdt
}

#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
struct HighExecSlot {
    init: AtomicBool,
    cell: UnsafeCell<MaybeUninit<InterruptExecutor<2>>>,
}

// SAFETY: Claimed at most once at startup via `init` before any `FROM_CPU_INTR2` ISR fires.
#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
unsafe impl Sync for HighExecSlot {}

#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
static EXECUTOR_HIGH: HighExecSlot = HighExecSlot {
    init: AtomicBool::new(false),
    cell: UnsafeCell::new(MaybeUninit::uninit()),
};

#[cfg(any(
    feature = "wdt",
    feature = "esp32s31_zero-trace",
    all(feature = "esp32s31_zero-usb", feature = "trace")
))]
pub(crate) fn start_high_executor(intr2: peripherals::FROM_CPU_INTR2<'static>) -> SendSpawner {
    assert!(
        EXECUTOR_HIGH
            .init
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok(),
        "high-priority executor initialized twice"
    );
    // SAFETY: `EXECUTOR_HIGH` was atomically claimed once above before enabling the interrupt.
    let exec_high = unsafe {
        let ptr = EXECUTOR_HIGH.cell.get();
        (*ptr).write(InterruptExecutor::new(intr2));
        (*ptr).assume_init_mut()
    };
    exec_high.start(Priority::Priority2)
}

#[cfg(feature = "esp32s31_zero-wifi")]
pub(crate) const DEFAULT_WIFI_SSID: &str = match option_env!("FLS_WIFI_SSID") {
    Some(v) => v,
    None => "fls-bench",
};

#[cfg(feature = "esp32s31_zero-wifi")]
pub(crate) const DEFAULT_WIFI_PASS: &str = match option_env!("FLS_WIFI_PASS") {
    Some(v) => v,
    None => "fls-bench-pass",
};

/// Initialize internal SRAM heap (96 KiB for Wi-Fi 6) plus Octal PSRAM allocator.
#[cfg(feature = "esp32s31_zero-wifi")]
pub(crate) fn init_sram_and_psram_heap(psram_peri: peripherals::PSRAM<'static>) -> usize {
    let psram = Psram::new(
        psram_peri,
        PsramConfig {
            size: PsramSize::AutoDetect,
            ..Default::default()
        },
    );
    let psram_bytes = psram.size();
    esp_alloc::psram_allocator!(&psram);
    psram_bytes
}

#[cfg(feature = "esp32s31_zero-wifi")]
pub(crate) fn init_wifi_net<const N: usize>(
    wifi_peri: peripherals::WIFI<'static>,
    ssid: &str,
    pass: &str,
    net_res_cell: &'static StaticCell<StackResources<N>>,
) -> (
    WifiController<'static>,
    NetRunner<'static, WifiInterface>,
    Stack<'static>,
) {
    let sta_cfg = StationConfig::default()
        .with_ssid(ssid.try_into().expect("valid WIFI_SSID"))
        .with_authentication(AuthenticationMethodConfig::Wpa2Personal(
            pass.try_into().expect("valid WIFI_PASS"),
        ));
    let ctrl_cfg = ControllerConfig::default().with_initial_config(WifiConfig::Station(sta_cfg));
    let mut controller = WifiController::new(wifi_peri, ctrl_cfg).expect("init Wi-Fi 6 controller");
    let protocols =
        Protocols::default().with_2_4(Protocol::B | Protocol::G | Protocol::N | Protocol::AX);
    let _ = controller.set_protocols(protocols);
    let net_iface = WifiInterface::station();

    let rng = Rng::new();
    let seed = ((rng.random() as u64) << 32) | (rng.random() as u64);
    let (stack, net_runner) = embassy_net::new(
        net_iface,
        NetConfig::dhcpv4(Default::default()),
        net_res_cell.init(StackResources::new()),
        seed,
    );

    (controller, net_runner, stack)
}

/// Initialize Waveshare ESP32-S31-Zero clocks (320 MHz), `esp-rtos` timer driver,
/// edge-pad LED/traffic light, onboard `BOOT` button (`GPIO61`), and `I2C0` (400 kHz).
pub async fn init(_spawner: Spawner) -> BoardPeripherals {
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);
    let timg0 = esp_hal::timer::timg::TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0);

    let i2c = I2c::new(
        p.I2C0,
        I2cConfig::default().with_frequency(Rate::from_khz(400)),
    )
    .expect("configure esp32s31 i2c0")
    .with_sda(p.GPIO0)
    .with_scl(p.GPIO1)
    .into_async();

    let led = Output::new(p.GPIO2, Level::Low, OutputConfig::default());
    let button = Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up));
    let traffic_light = TrafficLight {
        red: Output::new(p.GPIO48, Level::Low, OutputConfig::default()),
        amber: Output::new(p.GPIO49, Level::Low, OutputConfig::default()),
        green: Output::new(p.GPIO50, Level::Low, OutputConfig::default()),
    };

    info!(
        "[bsp] ESP32-S31-Zero initialized (flash={}MB psram={}MB)",
        FLASH_MB, PSRAM_MB
    );

    BoardPeripherals {
        led,
        button,
        i2c,
        traffic_light,
    }
}
