//! Combined zero-heap lab profile (USB CDC-ACM + I2C BME280 + IWDG + optional ADC/storage/forensics/uid/link/trace) for Nucleo-U545RE.

#[cfg(feature = "forensics")]
use crate::forensics::{CrashRecord, ResetCause};
#[cfg(feature = "link")]
use crate::link::LinkChannel;
#[cfg(feature = "storage")]
use crate::storage::{make_kv_storage, FlashPartitionMap, KvStorage, SmcbSlot};
#[cfg(feature = "uid")]
use crate::uid::ChipUid;
use embassy_stm32::exti::ExtiInput;
use embassy_stm32::gpio::{Level, Output, Pull, Speed};
use embassy_stm32::i2c::{self, Config as I2cConfig, I2c};
use embassy_stm32::mode::Async;
use embassy_stm32::peripherals::{IWDG, USB};
use embassy_stm32::time::Hertz;
#[cfg(feature = "link")]
use embassy_stm32::usart::{BufferedUart, Config as UartConfig};
use embassy_stm32::usb::Driver;
use embassy_stm32::wdg::IndependentWatchdog;
use embassy_time::Duration;
use embassy_usb::class::cdc_acm::{Receiver as CdcRx, Sender as CdcTx, State as CdcState};
use embassy_usb::UsbDevice;
use static_cell::StaticCell;

#[cfg(feature = "link")]
pub use super::link::{BoardLink, LINK_BAUD};
#[cfg(feature = "power")]
pub use super::BatteryAdc;
#[cfg(feature = "link")]
use super::LinkUsartIrqs;
#[cfg(feature = "storage")]
use super::{init_flash_mutex, SharedStm32FlashMutex};
use super::{
    init_single_cdc, usb_config_hsi48, Exti13Irqs, I2c1Irqs, UsbSingleBufs, DEFAULT_WDT_WINDOW,
};
pub use super::{read_and_clear_reset_cause, system_reset};

/// Watchdog timeout window (8 s).
pub const WDT_WINDOW: Duration = DEFAULT_WDT_WINDOW;

/// Status LED GPIO output type (`PA5` / `LD2`).
pub type LedOutput = Output<'static>;

/// User button `B1` EXTI input type (`PC13` / `EXTI13`).
pub type ButtonInput = ExtiInput<'static, Async>;

/// Logic-analyzer GPIO instrumentation pin type (`PB4`).
#[cfg(feature = "trace")]
pub type TracePin = Output<'static>;

/// Async 400 kHz DMA-backed `I2C1` sensor bus type (`PB8` SCL, `PB9` SDA).
pub type SensorI2c = I2c<'static, Async, i2c::Master>;

/// STM32U5 Independent Watchdog peripheral handle.
pub type WatchdogHandle = IndependentWatchdog<'static, IWDG>;

/// STM32U5 native USB DRD FS driver type.
pub type UsbDrv = Driver<'static, USB>;

static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
static CDC_STATE: StaticCell<CdcState<'static>> = StaticCell::new();
#[cfg(feature = "storage")]
static FLASH_CELL: StaticCell<SharedStm32FlashMutex> = StaticCell::new();
#[cfg(feature = "link")]
static LINK_TX_BUF: StaticCell<[u8; 256]> = StaticCell::new();
#[cfg(feature = "link")]
static LINK_RX_BUF: StaticCell<[u8; 256]> = StaticCell::new();

/// Peripherals initialized for Volume 2 zero-heap bench chapters (`02`–`15`).
pub struct LabIo {
    /// Status LED (`PA5`).
    pub led: LedOutput,
    /// User button `B1` (`PC13` / `EXTI13`).
    pub button: ButtonInput,
    /// Async 400 kHz `I2C1` bus (`PB8` SCL, `PB9` SDA).
    pub i2c: SensorI2c,
    /// Unleashed STM32U5 `IWDG` watchdog handle.
    pub wdt: WatchdogHandle,
    /// USB device runner handle (`dev.run().await`).
    pub usb_dev: UsbDevice<'static, UsbDrv>,
    /// CDC-ACM bulk IN sender.
    pub cdc_tx: CdcTx<'static, UsbDrv>,
    /// CDC-ACM bulk OUT receiver.
    pub cdc_rx: CdcRx<'static, UsbDrv>,
    /// Reset cause decoded from `RCC.csr` before clearing flags.
    pub reset_cause: &'static str,
    /// Placeholder state code (`0`, STM32U545 relies on `RCC.csr` reset flags here).
    pub prev_state_code: u32,
    /// `ADC1` battery divider monitor on `PA0` when `power` is enabled.
    #[cfg(feature = "power")]
    pub battery: BatteryAdc,
    /// Validated 512 KiB STM32U545RE flash partition map (`storage`).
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
    /// Classified STM32U545 hardware reset cause (`forensics`).
    #[cfg(feature = "forensics")]
    pub reset_cause_enum: ResetCause,
    /// Immutable 96-bit factory silicon UID read from STM32U545RE registers (`uid`).
    #[cfg(feature = "uid")]
    pub chip_uid: ChipUid,
    /// Framed COBS + CRC32 async `USART1` link (`PA9` TX, `PA10` RX) (`link`).
    #[cfg(feature = "link")]
    pub link: BoardLink,
    /// Logic-analyzer dispatch WCET trace pin (`PB4`) when `trace` is enabled.
    #[cfg(feature = "trace")]
    pub d2_trace: TracePin,
}

/// Alias matching existing chapter `bsp::Io` naming.
pub use LabIo as Io;

/// Initialize Nucleo-U545RE HSI48 USB CDC-ACM, `I2C1` (400 kHz), `IWDG`, LED, button, and optional
/// `power`, `storage`, `forensics`, `uid`, `link`, and `trace` handles.
pub fn init_lab() -> LabIo {
    let p = embassy_stm32::init(usb_config_hsi48());
    #[cfg(feature = "forensics")]
    let (reset_cause_enum, reset_cause, prior_crash) = {
        let cause = super::forensics::read_and_clear_reset_cause();
        (cause, cause.as_str(), super::forensics::read_retained())
    };
    #[cfg(not(feature = "forensics"))]
    let reset_cause = read_and_clear_reset_cause();

    let mut wdt = IndependentWatchdog::new(p.IWDG, 8_000_000);
    wdt.unleash();

    let mut i2c_cfg = I2cConfig::default();
    i2c_cfg.frequency = Hertz::khz(400);
    let i2c = I2c::new(
        p.I2C1,
        p.PB8,
        p.PB9,
        p.GPDMA1_CH0,
        p.GPDMA1_CH1,
        I2c1Irqs,
        i2c_cfg,
    );

    #[cfg(feature = "power")]
    let battery = {
        let adc = super::init_adc1_12bit(p.ADC1);
        BatteryAdc::new(adc, p.PA0)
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
        let uart = BufferedUart::new(p.USART1, p.PA10, p.PA9, tx_buf, rx_buf, LinkUsartIrqs, cfg)
            .expect("configure nucleo USART1 link");
        let (tx, rx) = uart.split();
        LinkChannel::new(tx, rx)
    };

    let (usb_dev, cdc_tx, cdc_rx) = init_single_cdc(
        p.USB,
        p.PA12,
        p.PA11,
        "Embedded Rust Cookbook Lab",
        UsbSingleBufs {
            config_desc: &CONFIG_DESC,
            bos_desc: &BOS_DESC,
            control_buf: &CONTROL_BUF,
            cdc_state: &CDC_STATE,
        },
    );

    LabIo {
        led: Output::new(p.PA5, Level::Low, Speed::Low),
        button: ExtiInput::new(p.PC13, p.EXTI13, Pull::Up, Exti13Irqs),
        i2c,
        wdt,
        usb_dev,
        cdc_tx,
        cdc_rx,
        reset_cause,
        prev_state_code: 0,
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
        d2_trace: Output::new(p.PB4, Level::Low, Speed::High),
    }
}

/// Alias for [`init_lab`].
pub fn init() -> Io {
    init_lab()
}
