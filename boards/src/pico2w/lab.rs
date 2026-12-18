//! Combined zero-heap lab profile (USB CDC-ACM + I2C BME280 + WDT + optional ADC/storage/forensics/uid/link/trace) for Pico 2 W.

#[cfg(feature = "forensics")]
use crate::forensics::{CrashRecord, ResetCause};
#[cfg(feature = "link")]
use crate::link::LinkChannel;
#[cfg(feature = "storage")]
use crate::storage::{make_kv_storage, FlashPartitionMap, KvStorage, SmcbSlot};
#[cfg(feature = "uid")]
use crate::uid::ChipUid;
#[cfg(feature = "power")]
use embassy_rp::adc::{Adc, Channel as AdcChannel, Config as AdcConfig};
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::i2c::{self, Config as I2cConfig, I2c};
use embassy_rp::peripherals::{I2C0, USB};
#[cfg(feature = "link")]
use embassy_rp::uart::{BufferedUart, Config as UartConfig};
use embassy_rp::usb::Driver;
use embassy_rp::watchdog::Watchdog;
use embassy_time::Duration;
use embassy_usb::class::cdc_acm::{Receiver as CdcRx, Sender as CdcTx, State as CdcState};
use embassy_usb::UsbDevice;
use static_cell::StaticCell;

#[cfg(feature = "link")]
pub use super::link::{BoardLink, LINK_BAUD};
pub use super::system_reset;
#[cfg(feature = "power")]
use super::AdcIrqs;
#[cfg(feature = "power")]
pub use super::BatteryAdc;
#[cfg(feature = "link")]
use super::Uart0Irqs;
#[cfg(feature = "storage")]
use super::{init_flash_mutex, SharedRpFlashMutex};
use super::{init_single_cdc, init_watchdog, I2cIrqs, UsbStaticBufs, DEFAULT_WDT_WINDOW};

/// Watchdog timeout window (8 s).
pub const WDT_WINDOW: Duration = DEFAULT_WDT_WINDOW;

/// Status LED GPIO output type (`GP15`).
pub type LedOutput = Output<'static>;

/// Tactile button GPIO input type (`GP14`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Logic-analyzer GPIO instrumentation pin type (`GP17`).
#[cfg(feature = "trace")]
pub type TracePin = Output<'static>;

/// Async 400 kHz `I2C0` sensor bus type (`GP5` SCL, `GP4` SDA).
pub type SensorI2c = I2c<'static, I2C0, i2c::Async>;

/// RP2350 hardware watchdog peripheral handle.
pub type WatchdogHandle = Watchdog;

/// RP2350 USB CDC-ACM driver type.
pub type UsbDrv = Driver<'static, USB>;

static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
static CDC_STATE: StaticCell<CdcState<'static>> = StaticCell::new();
#[cfg(feature = "storage")]
static FLASH_CELL: StaticCell<SharedRpFlashMutex> = StaticCell::new();
#[cfg(feature = "link")]
static LINK_TX_BUF: StaticCell<[u8; 256]> = StaticCell::new();
#[cfg(feature = "link")]
static LINK_RX_BUF: StaticCell<[u8; 256]> = StaticCell::new();

/// Peripherals initialized for Volume 2 zero-heap bench chapters (`02`–`15`).
pub struct LabIo {
    /// Status LED (`GP15`).
    pub led: LedOutput,
    /// Active-low tactile button (`GP14`).
    pub button: ButtonInput,
    /// Async 400 kHz `I2C0` bus (`GP5` SCL, `GP4` SDA).
    pub i2c: SensorI2c,
    /// Armed RP2350 hardware watchdog handle.
    pub wdt: WatchdogHandle,
    /// USB device runner handle (`dev.run().await`).
    pub usb_dev: UsbDevice<'static, UsbDrv>,
    /// CDC-ACM bulk IN sender.
    pub cdc_tx: CdcTx<'static, UsbDrv>,
    /// CDC-ACM bulk OUT receiver.
    pub cdc_rx: CdcRx<'static, UsbDrv>,
    /// Human-readable reset reason captured from the watchdog before arming.
    pub reset_cause: &'static str,
    /// Previous state code preserved in `WATCHDOG.scratch[0]`.
    pub prev_state_code: u32,
    /// `ADC3` VSYS/3 monitor on `GP29` when `power` is enabled.
    #[cfg(feature = "power")]
    pub battery: BatteryAdc,
    /// Validated 2 MiB RP2350 flash partition map (`storage`).
    #[cfg(feature = "storage")]
    pub flash_map: FlashPartitionMap,
    /// Wear-leveled `sequential-storage` KV map bound to `flash_map.kv` (`storage`).
    #[cfg(feature = "storage")]
    pub kv_store: KvStorage,
    /// Binary `.smcb` policy staging slot bound to `flash_map.smcb` (`storage`).
    #[cfg(feature = "storage")]
    pub smcb_slot: SmcbSlot,
    /// Retained `.uninit` crash record recovered from prior boot, if valid (`forensics`).
    #[cfg(feature = "forensics")]
    pub prior_crash: Option<CrashRecord>,
    /// Classified RP2350 hardware reset cause (`forensics`).
    #[cfg(feature = "forensics")]
    pub reset_cause_enum: ResetCause,
    /// Immutable 64-bit factory silicon UID read from RP2350 OTP (`uid`).
    #[cfg(feature = "uid")]
    pub chip_uid: ChipUid,
    /// Framed COBS + CRC32 async `UART0` link (`GP0` TX, `GP1` RX) (`link`).
    #[cfg(feature = "link")]
    pub link: BoardLink,
    /// Logic-analyzer dispatch WCET trace pin (`GP17`) when `trace` is enabled.
    #[cfg(feature = "trace")]
    pub d2_trace: TracePin,
}

/// Alias matching existing chapter `bsp::Io` naming.
pub use LabIo as Io;

/// Initialize Pico 2 W USB CDC-ACM, `I2C0` (400 kHz), 8 s WDT, LED, button, and optional
/// `power`, `storage`, `forensics`, `uid`, `link`, and `trace` handles.
pub fn init_lab() -> LabIo {
    #[cfg(feature = "forensics")]
    let (reset_cause_enum, prior_crash) = (
        super::forensics::read_and_clear_reset_cause(),
        super::forensics::read_retained(),
    );

    let p = embassy_rp::init(Default::default());
    let (wdt, reset_cause, prev_state_code) = init_watchdog(p.WATCHDOG, WDT_WINDOW);

    let mut i2c_cfg = I2cConfig::default();
    i2c_cfg.frequency = 400_000;
    let i2c = I2c::new_async(p.I2C0, p.PIN_5, p.PIN_4, I2cIrqs, i2c_cfg);

    #[cfg(feature = "power")]
    let battery = {
        let adc = Adc::new(p.ADC, AdcIrqs, AdcConfig::default());
        let vsys = AdcChannel::new_pin(p.PIN_29, Pull::None);
        BatteryAdc::new(adc, vsys, 3)
    };

    #[cfg(feature = "storage")]
    let (flash_map, kv_store, smcb_slot) = {
        let flash_map = super::storage::FLASH_MAP;
        let flash_mutex = init_flash_mutex(p.FLASH, &FLASH_CELL);
        let (kv_flash, smcb_slot) = super::storage::partitions_from_mutex(flash_mutex);
        (flash_map, make_kv_storage(kv_flash, &flash_map), smcb_slot)
    };

    #[cfg(feature = "uid")]
    let chip_uid = super::uid::read_chip_uid();

    #[cfg(feature = "link")]
    let link = {
        let mut cfg = UartConfig::default();
        cfg.baudrate = LINK_BAUD;
        let tx_buf = LINK_TX_BUF.init([0u8; 256]);
        let rx_buf = LINK_RX_BUF.init([0u8; 256]);
        let uart = BufferedUart::new(p.UART0, p.PIN_0, p.PIN_1, Uart0Irqs, tx_buf, rx_buf, cfg);
        let (tx, rx) = uart.split();
        LinkChannel::new(tx, rx)
    };

    let (usb_dev, cdc_tx, cdc_rx) = init_single_cdc(
        p.USB,
        "Embedded Rust Cookbook Lab",
        UsbStaticBufs {
            config_desc: &CONFIG_DESC,
            bos_desc: &BOS_DESC,
            control_buf: &CONTROL_BUF,
            cdc_state: &CDC_STATE,
        },
    );

    LabIo {
        led: Output::new(p.PIN_15, Level::Low),
        button: Input::new(p.PIN_14, Pull::Up),
        i2c,
        wdt,
        usb_dev,
        cdc_tx,
        cdc_rx,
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
        d2_trace: Output::new(p.PIN_17, Level::Low),
    }
}

/// Alias for [`init_lab`].
pub fn init() -> Io {
    init_lab()
}
