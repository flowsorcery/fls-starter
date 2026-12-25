//! Combined zero-heap lab profile (USB-Serial-JTAG + I2C BME280 + MWDT + optional ADC/storage/forensics/uid/link/trace) for ESP32-S3.

#[cfg(feature = "storage")]
use crate::esp_flash::EspFlashNor;
#[cfg(feature = "forensics")]
use crate::forensics::{CrashRecord, ResetCause};
#[cfg(feature = "link")]
use crate::link::LinkChannel;
#[cfg(feature = "storage")]
use crate::storage::{make_kv_storage, FlashPartitionMap, KvStorage, SmcbSlot};
#[cfg(feature = "uid")]
use crate::uid::ChipUid;
use embassy_time::Duration;
#[cfg(feature = "power")]
use esp_hal::analog::adc::{Adc, AdcCalCurve, AdcConfig, Attenuation};
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
#[cfg(feature = "power")]
use esp_hal::peripherals::ADC1;
use esp_hal::peripherals::TIMG0;
use esp_hal::time::Rate;
use esp_hal::timer::timg::{TimerGroup, Wdt};
#[cfg(feature = "link")]
use esp_hal::uart::{Config as UartConfig, Uart};
use esp_hal::usb::usb_serial_jtag::{
    Config as UsbConfig, UsbSerialJtag, UsbSerialJtagRx, UsbSerialJtagTx,
};
#[cfg(feature = "storage")]
use static_cell::StaticCell;

#[cfg(feature = "link")]
pub use super::link::{BoardLink, LINK_BAUD};
#[cfg(feature = "power")]
pub use super::BatteryAdc;
#[cfg(feature = "storage")]
use super::{init_flash_mutex, SharedEspFlashMutex};
use super::{init_timg0_wdt, read_prev_state_code, DEFAULT_WDT_WINDOW};
pub use super::{read_and_clear_reset_cause, record_state_code, system_reset};

/// Watchdog timeout window (8 s).
pub const WDT_WINDOW: Duration = DEFAULT_WDT_WINDOW;

/// Status LED GPIO output type (`GPIO4`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO0`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Logic-analyzer GPIO instrumentation pin type (`GPIO6`).
#[cfg(feature = "trace")]
pub type TracePin = Output<'static>;

/// Async 400 kHz `I2C0` sensor bus type (`GPIO9` SCL, `GPIO8` SDA).
pub type SensorI2c = I2c<'static, esp_hal::Async>;

/// ESP32-S3 `TIMG0` Main Watchdog Timer handle.
pub type WatchdogHandle = Wdt<TIMG0<'static>>;

/// Async USB-Serial-JTAG RX stream type.
pub type ConsoleRx = UsbSerialJtagRx<'static, esp_hal::Async>;

/// Async USB-Serial-JTAG TX stream type.
pub type ConsoleTx = UsbSerialJtagTx<'static, esp_hal::Async>;

#[cfg(feature = "storage")]
static FLASH_CELL: StaticCell<SharedEspFlashMutex> = StaticCell::new();

/// Peripherals initialized for Volume 2 zero-heap bench chapters (`02`–`15`).
pub struct LabIo {
    /// Status LED (`GPIO4`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO0`).
    pub button: ButtonInput,
    /// Async 400 kHz `I2C0` bus (`GPIO9` SCL, `GPIO8` SDA).
    pub i2c: SensorI2c,
    /// Armed `TIMG0` MWDT watchdog handle.
    pub wdt: WatchdogHandle,
    /// USB-Serial-JTAG async RX handle.
    pub console_rx: ConsoleRx,
    /// USB-Serial-JTAG async TX handle.
    pub console_tx: ConsoleTx,
    /// Human-readable reset cause from `esp_hal::system::reset_reason()`.
    pub reset_cause: &'static str,
    /// Previous state code preserved across warm resets in `.noinit` RAM.
    pub prev_state_code: u32,
    /// Curve-calibrated `ADC1` battery divider monitor on `GPIO1` when `power` is enabled.
    #[cfg(feature = "power")]
    pub battery: BatteryAdc,
    /// Validated 4 MiB ESP32-S3 flash partition map (`storage`).
    #[cfg(feature = "storage")]
    pub flash_map: FlashPartitionMap,
    /// Wear-leveled `sequential-storage` KV map bound to `flash_map.kv` (`storage`).
    #[cfg(feature = "storage")]
    pub kv_store: KvStorage,
    /// Binary `.smcb` policy staging slot bound to `flash_map.smcb` (`storage`).
    #[cfg(feature = "storage")]
    pub smcb_slot: SmcbSlot,
    /// Retained `.rtc_slow.persistent` crash record recovered from prior boot (`forensics`).
    #[cfg(feature = "forensics")]
    pub prior_crash: Option<CrashRecord>,
    /// Classified ESP32-S3 hardware reset cause (`forensics`).
    #[cfg(feature = "forensics")]
    pub reset_cause_enum: ResetCause,
    /// Immutable 6-byte factory UID read from eFuse BLK0 (`uid`).
    #[cfg(feature = "uid")]
    pub chip_uid: ChipUid,
    /// Framed COBS + CRC32 async `UART1` link (`GPIO21` TX, `GPIO38` RX) (`link`).
    #[cfg(feature = "link")]
    pub link: BoardLink,
    /// Logic-analyzer dispatch WCET trace pin (`GPIO6`) when `trace` is enabled.
    #[cfg(feature = "trace")]
    pub d2_trace: TracePin,
}

/// Alias matching existing chapter `bsp::Io` naming.
pub use LabIo as Io;

/// Initialize ESP32-S3 `TIMG1` time driver, `TIMG0` MWDT, `I2C0`, USB-Serial-JTAG, LED, button,
/// and optional `power`, `storage`, `forensics`, `uid`, `link`, and `trace` handles.
pub fn init_lab() -> LabIo {
    let reset_cause = read_and_clear_reset_cause();
    let prev_state_code = read_prev_state_code();
    #[cfg(feature = "forensics")]
    let (reset_cause_enum, prior_crash) = (
        super::forensics::read_and_clear_reset_cause(),
        super::forensics::read_retained(),
    );

    let p = esp_hal::init(esp_hal::Config::default());

    let timg1 = TimerGroup::new(p.TIMG1);
    esp_rtos::start(timg1.timer0);

    let wdt = init_timg0_wdt(p.TIMG0);

    let i2c = I2c::new(
        p.I2C0,
        I2cConfig::default().with_frequency(Rate::from_khz(400)),
    )
    .expect("i2c config")
    .with_scl(p.GPIO9)
    .with_sda(p.GPIO8)
    .into_async();

    #[cfg(feature = "power")]
    let battery = {
        let mut adc_cfg = AdcConfig::new();
        let pin = adc_cfg
            .enable_pin_with_cal::<_, AdcCalCurve<ADC1<'static>>>(p.GPIO1, Attenuation::_11dB)
            .expect("enable esp32s3 adc1 calibration");
        let adc = Adc::new(p.ADC1, adc_cfg).expect("init esp32s3 adc1");
        BatteryAdc::new(adc, pin)
    };

    #[cfg(feature = "storage")]
    let (flash_map, kv_store, smcb_slot) = {
        let flash_map = super::storage::FLASH_MAP;
        let flash_mutex = init_flash_mutex(EspFlashNor::new(p.FLASH), &FLASH_CELL);
        let (kv_flash, smcb_slot) = super::storage::partitions_from_mutex(flash_mutex);
        (flash_map, make_kv_storage(kv_flash, &flash_map), smcb_slot)
    };

    #[cfg(feature = "uid")]
    let chip_uid = super::uid::read_chip_uid();

    #[cfg(feature = "link")]
    let link = {
        let uart = Uart::new(p.UART1, UartConfig::default().with_baudrate(LINK_BAUD))
            .expect("configure esp32s3 UART1 link")
            .with_rx(p.GPIO38)
            .with_tx(p.GPIO21)
            .into_async();
        let (rx, tx) = uart.split();
        LinkChannel::new(tx, rx)
    };

    let (console_rx, console_tx) =
        UsbSerialJtag::new(p.USB_DEVICE, p.GPIO20, p.GPIO19, UsbConfig::default())
            .expect("init esp32s3 USB Serial/JTAG")
            .into_async()
            .split();

    LabIo {
        led: Output::new(p.GPIO4, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO0, InputConfig::default().with_pull(Pull::Up)),
        i2c,
        wdt,
        console_rx,
        console_tx,
        reset_cause,
        prev_state_code,
        #[cfg(feature = "power")]
        battery,
        #[cfg(feature = "storage")]
        flash_map,
        #[cfg(feature = "storage")]
        kv_store,
        #[cfg(feature = "storage")]
        smcb_slot,
        #[cfg(feature = "forensics")]
        prior_crash,
        #[cfg(feature = "forensics")]
        reset_cause_enum,
        #[cfg(feature = "uid")]
        chip_uid,
        #[cfg(feature = "link")]
        link,
        #[cfg(feature = "trace")]
        d2_trace: Output::new(p.GPIO6, Level::Low, OutputConfig::default()),
    }
}

/// Alias for [`init_lab`].
pub fn init() -> Io {
    init_lab()
}
