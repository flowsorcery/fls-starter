//! Full-system dual-core production profile for Waveshare ESP32-S31-Zero.

use embassy_net::{Runner as NetRunner, Stack, StackResources};
use embassy_time::Duration;
use esp_bootloader_esp_idf::ota::OtaImageState;
use esp_bootloader_esp_idf::ota_updater::OtaUpdater;
use esp_bootloader_esp_idf::partitions::PARTITION_TABLE_MAX_LEN;
use esp_hal::analog::adc::{Adc, AdcConfig, Attenuation};
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
use esp_hal::peripherals::{CPU_CTRL, FROM_CPU_INTR2, TIMG0};
use esp_hal::time::Rate;
use esp_hal::timer::timg::{TimerGroup, Wdt};
use esp_hal::usb::usb_serial_jtag::{
    Config as UsbConfig, UsbSerialJtag, UsbSerialJtagRx, UsbSerialJtagTx,
};
use esp_radio::wifi::{Interface as WifiInterface, WifiController};
use static_cell::StaticCell;

#[cfg(feature = "forensics")]
use super::forensics::{self, CrashRecord, ResetCause};
#[cfg(feature = "storage")]
use super::storage::{self, FlashPartitionMap, KvFlash, SmcbSlot};
#[cfg(feature = "uid")]
use super::uid::{self, ChipUid};
#[cfg(feature = "storage")]
use super::{init_flash_mutex, SharedEspFlashMutex};
use super::{
    init_sram_and_psram_heap, init_timg0_wdt, init_wifi_net, read_prev_state_code,
    DEFAULT_WDT_WINDOW, DEFAULT_WIFI_PASS, DEFAULT_WIFI_SSID,
};
pub use super::{read_and_clear_reset_cause, record_state_code, system_reset, BatteryAdc, RgbLed};
use crate::esp_flash::EspFlashNor;

/// Watchdog timeout window (8 s).
pub const WDT_WINDOW: Duration = DEFAULT_WDT_WINDOW;

/// Status LED GPIO output type (`GPIO2`, edge `H2-13`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO61`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Logic-analyzer trace pin output type.
pub type TracePin = Output<'static>;

/// ESP32-S31 `TIMG0` Main Watchdog Timer handle.
pub type WatchdogHandle = Wdt<TIMG0<'static>>;

/// Async 400 kHz `I2C0` sensor bus type (`GPIO0` SDA, `GPIO1` SCL).
pub type SensorI2c = I2c<'static, esp_hal::Async>;

/// Async USB-Serial-JTAG RX stream type (`GPIO34` DP, `GPIO33` DM).
pub type ConsoleRx = UsbSerialJtagRx<'static, esp_hal::Async>;

/// Async USB-Serial-JTAG TX stream type (`GPIO34` DP, `GPIO33` DM).
pub type ConsoleTx = UsbSerialJtagTx<'static, esp_hal::Async>;

static NET_RESOURCES: StaticCell<StackResources<4>> = StaticCell::new();
#[cfg(feature = "storage")]
static FLASH_CELL: StaticCell<SharedEspFlashMutex> = StaticCell::new();

/// Multicore-safe ESP-IDF OTA trial-boot commit handle (`MultiCoreStrategy::AutoPark`).
pub struct OtaFlash {
    #[cfg(not(feature = "storage"))]
    flash: EspFlashNor,
    #[cfg(feature = "storage")]
    flash: &'static SharedEspFlashMutex,
}

impl OtaFlash {
    /// Mark a `PendingVerify` trial image as `Valid` (returns `true` if committed).
    pub fn mark_booted(&mut self) -> bool {
        let mut pt_buf = [0u8; PARTITION_TABLE_MAX_LEN];
        #[cfg(not(feature = "storage"))]
        {
            let Ok(mut ota) = OtaUpdater::new(self.flash.as_raw_mut(), &mut pt_buf) else {
                return false;
            };
            if matches!(ota.current_ota_state(), Ok(OtaImageState::PendingVerify)) {
                ota.set_current_ota_state(OtaImageState::Valid).is_ok()
            } else {
                false
            }
        }
        #[cfg(feature = "storage")]
        self.flash.lock(|cell| {
            let mut flash = cell.borrow_mut();
            let Ok(mut ota) = OtaUpdater::new(flash.as_raw_mut(), &mut pt_buf) else {
                return false;
            };
            if matches!(ota.current_ota_state(), Ok(OtaImageState::PendingVerify)) {
                ota.set_current_ota_state(OtaImageState::Valid).is_ok()
            } else {
                false
            }
        })
    }
}

/// Peripherals owned by Core 0 in the `*-prod` capstone stack.
pub struct Core0Io {
    /// External status LED (`GPIO2`, edge `H2-13`).
    pub led: LedOutput,
    /// Onboard WS2812B-1010 RGB status LED (`GPIO60`, `RMT_CH0`).
    pub rgb_led: RgbLed,
    /// Onboard `BOOT` button (`GPIO61`, active-low).
    pub button: ButtonInput,
    /// Supervisor dispatch WCET trace pin (`GPIO3`, edge `H2-12`).
    pub d2_supervisor: TracePin,
    /// Async 400 kHz `I2C0` bus (`GPIO0` SDA, `GPIO1` SCL).
    pub i2c: SensorI2c,
    /// Differential-SAR `ADC1` battery divider monitor (`GPIO46`, edge `H2-8`).
    pub battery: BatteryAdc,
    /// Armed `TIMG0` MWDT watchdog handle.
    pub wdt: WatchdogHandle,
    /// Multicore-safe ESP-IDF OTA flash commit handle.
    pub ota: OtaFlash,
    /// `esp-radio` Wi-Fi 6 (802.11ax) station controller handle.
    pub controller: WifiController<'static>,
    /// `embassy-net` DHCPv4 background runner.
    pub net_runner: NetRunner<'static, WifiInterface>,
    /// `embassy-net` TCP/IP stack handle.
    pub stack: Stack<'static>,
    /// USB-Serial-JTAG async RX handle (`GPIO34`/`GPIO33`).
    pub console_rx: ConsoleRx,
    /// USB-Serial-JTAG async TX handle (`GPIO34`/`GPIO33`).
    pub console_tx: ConsoleTx,
    /// `CPU_CTRL` token for `esp_rtos::start_second_core`.
    pub cpu_ctrl: CPU_CTRL<'static>,
    /// Detected Octal PSRAM capacity in bytes.
    pub psram_bytes: usize,
    /// Human-readable reset cause captured at startup.
    pub reset_cause: &'static str,
    /// Previous supervisor state code preserved across warm resets in `.noinit` RAM.
    pub prev_state_code: u32,
    /// Immutable 6-byte factory silicon UID (`uid` / `*-prod`).
    #[cfg(feature = "uid")]
    pub chip_uid: ChipUid,
    /// Validated ESP32-S31-Zero SKU flash partition map (`storage` / `*-prod`).
    #[cfg(feature = "storage")]
    pub flash_map: FlashPartitionMap,
    /// Isolated async NOR partition for `sequential-storage` (`storage` / `*-prod`).
    #[cfg(feature = "storage")]
    pub kv: KvFlash,
    /// Isolated `.smcb` policy staging slot (`storage` / `*-prod`).
    #[cfg(feature = "storage")]
    pub smcb: SmcbSlot,
    /// Classified hardware reset cause (`forensics` / `*-prod`).
    #[cfg(feature = "forensics")]
    pub hw_reset_cause: ResetCause,
    /// Retained `.rtc_fast.persistent` crash record from prior boot (`forensics` / `*-prod`).
    #[cfg(feature = "forensics")]
    pub prior_crash: Option<CrashRecord>,
}

/// Peripherals owned by Core 1 in the `*-prod` capstone stack.
pub struct Core1Io {
    /// Core 1 fast-sampler trace pin (`GPIO4`, edge `H2-11`).
    pub d3_fast: TracePin,
    /// `FROM_CPU_INTR2` token for Core 1 `InterruptExecutor<2>`.
    pub intr2: FROM_CPU_INTR2<'static>,
}

/// Initialize the complete ESP32-S31-Zero `*-prod` hardware suite using `FLS_WIFI_*` credentials.
pub fn init_full() -> (Core0Io, Core1Io) {
    init_full_with_creds(DEFAULT_WIFI_SSID, DEFAULT_WIFI_PASS)
}

/// Initialize the complete ESP32-S31-Zero `*-prod` hardware suite with explicit Wi-Fi credentials.
pub fn init_full_with_creds(ssid: &str, pass: &str) -> (Core0Io, Core1Io) {
    // Internal SRAM heap for Wi-Fi 6 driver allocations before Octal PSRAM is added.
    esp_alloc::heap_allocator!(size: 96 * 1024);

    let reset_cause = read_and_clear_reset_cause();
    let prev_state_code = read_prev_state_code();
    #[cfg(feature = "forensics")]
    let (hw_reset_cause, prior_crash) = (
        forensics::read_and_clear_reset_cause(),
        forensics::read_retained(),
    );
    #[cfg(feature = "uid")]
    let chip_uid = uid::read_chip_uid();

    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);
    let psram_bytes = init_sram_and_psram_heap(p.PSRAM);

    let timg1 = TimerGroup::new(p.TIMG1);
    esp_rtos::start(timg1.timer0);

    let wdt = init_timg0_wdt(p.TIMG0);
    let (controller, net_runner, stack) = init_wifi_net(p.WIFI, ssid, pass, &NET_RESOURCES);

    let i2c = I2c::new(
        p.I2C0,
        I2cConfig::default().with_frequency(Rate::from_khz(400)),
    )
    .expect("configure esp32s31 i2c0")
    .with_sda(p.GPIO0)
    .with_scl(p.GPIO1)
    .into_async();

    let mut adc_cfg = AdcConfig::new();
    let adc_pin = adc_cfg.enable_pin(p.GPIO46, Attenuation::_11dB);
    let adc = Adc::new(p.ADC1, adc_cfg).expect("init esp32s31 adc1");
    let (console_rx, console_tx) =
        UsbSerialJtag::new(p.USB_DEVICE, p.GPIO34, p.GPIO33, UsbConfig::default())
            .expect("init esp32s31 USB Serial/JTAG")
            .into_async()
            .split();

    let rgb_led = RgbLed::new(p.RMT, p.RMT_CH0, p.GPIO60);

    #[cfg(feature = "storage")]
    let (ota, kv, smcb) = {
        let flash_mutex = init_flash_mutex(EspFlashNor::new(p.FLASH), &FLASH_CELL);
        let (kv, smcb) = storage::partitions_from_mutex(flash_mutex);
        (OtaFlash { flash: flash_mutex }, kv, smcb)
    };
    #[cfg(not(feature = "storage"))]
    let ota = OtaFlash {
        flash: EspFlashNor::new(p.FLASH),
    };

    (
        Core0Io {
            led: Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
            rgb_led,
            button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
            d2_supervisor: Output::new(p.GPIO3, Level::Low, OutputConfig::default()),
            i2c,
            battery: BatteryAdc::new(adc, adc_pin),
            wdt,
            ota,
            controller,
            net_runner,
            stack,
            console_rx,
            console_tx,
            cpu_ctrl: p.CPU_CTRL,
            psram_bytes,
            reset_cause,
            prev_state_code,
            #[cfg(feature = "uid")]
            chip_uid,
            #[cfg(feature = "storage")]
            flash_map: storage::FLASH_MAP,
            #[cfg(feature = "storage")]
            kv,
            #[cfg(feature = "storage")]
            smcb,
            #[cfg(feature = "forensics")]
            hw_reset_cause,
            #[cfg(feature = "forensics")]
            prior_crash,
        },
        Core1Io {
            d3_fast: Output::new(p.GPIO4, Level::Low, OutputConfig::default()),
            intr2: p.FROM_CPU_INTR2,
        },
    )
}

/// Alias for [`init_full`].
pub fn init() -> (Core0Io, Core1Io) {
    init_full()
}
