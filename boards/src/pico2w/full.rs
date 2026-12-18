//! Chapter 19 full-system dual-core capstone profile for Pico 2 W.

use core::cell::RefCell;
use cyw43::{Control, NetDriver, Runner as CywRunner, State as CywState};
use embassy_boot_rp::AlignedBuffer;
pub use embassy_boot_rp::State as BootState;
use embassy_net::{Runner as NetRunner, Stack, StackResources};
use embassy_rp::adc::{Adc, Channel as AdcChannel, Config as AdcConfig};
use embassy_rp::flash::WRITE_SIZE;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::i2c::{self, Config as I2cConfig, I2c};
use embassy_rp::peripherals::{CORE1, I2C0, USB};
use embassy_rp::usb::Driver as UsbDriver;
use embassy_rp::watchdog::Watchdog;
use embassy_rp::Peri;
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::blocking_mutex::Mutex as BlockingMutex;
use embassy_time::Duration;
use embassy_usb::class::cdc_acm::{Receiver as CdcRx, Sender as CdcTx, State as CdcState};
use embassy_usb::UsbDevice;
use static_cell::StaticCell;

#[cfg(feature = "forensics")]
use super::forensics::{self, CrashRecord, ResetCause};
#[cfg(not(feature = "storage"))]
use super::init_ota_updater;
#[cfg(feature = "storage")]
use super::storage::{self, FlashPartitionMap, KvFlash, SmcbSlot};
#[cfg(feature = "uid")]
use super::uid::{self, ChipUid};
use super::{
    init_cyw43_net, init_single_cdc, init_watchdog, AdcIrqs, I2cIrqs, SharedCywSpi,
    SharedOtaUpdater, SharedRpFlash, UsbStaticBufs, DEFAULT_WDT_WINDOW, RP_FLASH_SIZE,
};
#[cfg(feature = "storage")]
use super::{init_flash_mutex, init_ota_updater_from_mutex};
pub use super::{system_reset, BatteryAdc};

/// RP2350 QSPI flash size (2 MiB).
pub const FLASH_SIZE: usize = RP_FLASH_SIZE;

/// Watchdog timeout window (8 s).
pub const WDT_WINDOW: Duration = DEFAULT_WDT_WINDOW;

/// Status LED GPIO output type (`GP15`).
pub type LedOutput = Output<'static>;

/// Tactile button GPIO input type (`GP14`).
pub type ButtonInput = Input<'static>;

/// Logic-analyzer trace pin output type.
pub type TracePin = Output<'static>;

/// RP2350 hardware watchdog peripheral handle.
pub type WatchdogHandle = Watchdog;

/// Async 400 kHz `I2C0` sensor bus type.
pub type SensorI2c = I2c<'static, I2C0, i2c::Async>;

/// PIO0 SPI bus type driving CYW43439 WiFi.
pub type CywSpi = SharedCywSpi;

/// RP2350 USB CDC-ACM driver type.
pub type UsbDrv = UsbDriver<'static, USB>;

/// RP2350 blocking QSPI flash type.
pub type RpFlash = SharedRpFlash;

/// `embassy-boot-rp` A/B firmware updater type.
pub type OtaUpdater = SharedOtaUpdater;

static CYW_STATE: StaticCell<CywState> = StaticCell::new();
static NET_RESOURCES: StaticCell<StackResources<4>> = StaticCell::new();
static FLASH_CELL: StaticCell<BlockingMutex<NoopRawMutex, RefCell<RpFlash>>> = StaticCell::new();
static MAGIC_CELL: StaticCell<AlignedBuffer<WRITE_SIZE>> = StaticCell::new();
static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
static CDC_STATE: StaticCell<CdcState<'static>> = StaticCell::new();

/// Peripherals owned by Core 0 in Chapter 19 (`19-full-system`).
pub struct Core0Io {
    /// Status LED (`GP15`).
    pub led: LedOutput,
    /// Active-low tactile button (`GP14`).
    pub button: ButtonInput,
    /// Supervisor dispatch WCET trace pin (`GP17`).
    pub d2_supervisor: TracePin,
    /// Async 400 kHz `I2C0` bus (`GP5` SCL, `GP4` SDA).
    pub i2c: SensorI2c,
    /// `ADC0` battery divider monitor (`GP26`, external 2:1 divider).
    pub battery: BatteryAdc,
    /// Armed RP2350 hardware watchdog handle.
    pub wdt: WatchdogHandle,
    /// `embassy-boot-rp` A/B firmware updater (`STATE` + `DFU` partitions).
    pub updater: OtaUpdater,
    /// CYW43439 WiFi control handle.
    pub control: Control<'static>,
    /// CYW43439 background driver runner.
    pub cyw_runner: CywRunner<'static, cyw43::SpiBus<Output<'static>, CywSpi>>,
    /// `embassy-net` DHCPv4 background runner.
    pub net_runner: NetRunner<'static, NetDriver<'static>>,
    /// `embassy-net` TCP/IP stack handle.
    pub stack: Stack<'static>,
    /// USB device runner handle.
    pub usb_dev: UsbDevice<'static, UsbDrv>,
    /// CDC-ACM bulk IN sender.
    pub cdc_tx: CdcTx<'static, UsbDrv>,
    /// CDC-ACM bulk OUT receiver.
    pub cdc_rx: CdcRx<'static, UsbDrv>,
    /// Core 1 peripheral token for `spawn_core1`.
    pub core1: Peri<'static, CORE1>,
    /// Human-readable reset cause captured before arming the watchdog.
    pub reset_cause: &'static str,
    /// Immutable 64-bit factory silicon UID (`uid` / `pico2w-prod`).
    #[cfg(feature = "uid")]
    pub chip_uid: ChipUid,
    /// Validated 2 MiB RP2350 flash partition map (`storage` / `pico2w-prod`).
    #[cfg(feature = "storage")]
    pub flash_map: FlashPartitionMap,
    /// Isolated async NOR partition for `sequential-storage` (`storage` / `pico2w-prod`).
    #[cfg(feature = "storage")]
    pub kv: KvFlash,
    /// Isolated `.smcb` policy staging slot (`storage` / `pico2w-prod`).
    #[cfg(feature = "storage")]
    pub smcb: SmcbSlot,
    /// Classified hardware reset cause (`forensics` / `pico2w-prod`).
    #[cfg(feature = "forensics")]
    pub hw_reset_cause: ResetCause,
    /// Retained `.uninit` crash record from prior boot, if valid (`forensics` / `pico2w-prod`).
    #[cfg(feature = "forensics")]
    pub prior_crash: Option<CrashRecord>,
}

/// Peripherals owned by Core 1 in Chapter 19 (`19-full-system`).
pub struct Core1Io {
    /// Core 1 fast-sampler trace pin (`GP16`).
    pub d3_fast: TracePin,
}

/// Initialize the complete Pico 2 W hardware suite and return `(Core0Io, Core1Io)`.
pub async fn init_full() -> (Core0Io, Core1Io) {
    #[cfg(feature = "forensics")]
    let (hw_reset_cause, prior_crash) = (
        forensics::read_and_clear_reset_cause(),
        forensics::read_retained(),
    );
    #[cfg(feature = "uid")]
    let chip_uid = uid::read_chip_uid();

    let p = embassy_rp::init(Default::default());

    let (wdt, reset_cause, _) = init_watchdog(p.WATCHDOG, WDT_WINDOW);

    let (control, cyw_runner, net_runner, stack) = init_cyw43_net(
        p.PIN_23,
        p.PIN_25,
        p.PIO0,
        p.PIN_24,
        p.PIN_29,
        p.DMA_CH0,
        &CYW_STATE,
        &NET_RESOURCES,
    )
    .await;

    let mut i2c_cfg = I2cConfig::default();
    i2c_cfg.frequency = 400_000;
    let i2c = I2c::new_async(p.I2C0, p.PIN_5, p.PIN_4, I2cIrqs, i2c_cfg);

    // Note: GP29 is used by CYW43 PioSpi, so Ch 19 reads the 2:1 battery divider on GP26 (ADC0).
    let adc = Adc::new(p.ADC, AdcIrqs, AdcConfig::default());
    let batt_pin = AdcChannel::new_pin(p.PIN_26, Pull::None);

    #[cfg(feature = "storage")]
    let (updater, kv, smcb) = {
        let flash_mutex = init_flash_mutex(p.FLASH, &FLASH_CELL);
        let updater = init_ota_updater_from_mutex(flash_mutex, &MAGIC_CELL);
        let (kv, smcb) = storage::partitions_from_mutex(flash_mutex);
        (updater, kv, smcb)
    };
    #[cfg(not(feature = "storage"))]
    let updater = init_ota_updater(p.FLASH, &FLASH_CELL, &MAGIC_CELL);

    let (usb_dev, cdc_tx, cdc_rx) = init_single_cdc(
        p.USB,
        "Ch19 Full System",
        UsbStaticBufs {
            config_desc: &CONFIG_DESC,
            bos_desc: &BOS_DESC,
            control_buf: &CONTROL_BUF,
            cdc_state: &CDC_STATE,
        },
    );

    (
        Core0Io {
            led: Output::new(p.PIN_15, Level::Low),
            button: Input::new(p.PIN_14, Pull::Up),
            d2_supervisor: Output::new(p.PIN_17, Level::Low),
            i2c,
            battery: BatteryAdc::new(adc, batt_pin, 2),
            wdt,
            updater,
            control,
            cyw_runner,
            net_runner,
            stack,
            usb_dev,
            cdc_tx,
            cdc_rx,
            core1: p.CORE1,
            reset_cause,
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
            d3_fast: Output::new(p.PIN_16, Level::Low),
        },
    )
}

/// Alias for [`init_full`].
pub async fn init() -> (Core0Io, Core1Io) {
    init_full().await
}
