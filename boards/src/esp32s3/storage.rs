//! Volume 2 non-volatile flash storage (`sequential-storage` + `.smcb` policy slot) for ESP32-S3.

use core::ops::Range;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;
use esp_storage::FlashStorage;
use static_cell::StaticCell;

use super::{init_flash_mutex, SharedEspFlash, SharedEspFlashMutex};
use crate::storage::make_kv_and_smcb_partitions;
pub use crate::storage::{PartitionAsyncFlash, SmcbPolicySlot};
pub use fls_board_contracts::storage::{FlashPartitionMap, ESP32S3_FLASH_MAP};

/// Status LED GPIO output type (`GPIO4`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO0`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// ESP32-S3 blocking internal SPI flash type.
pub type BoardFlash = SharedEspFlash;

/// Async flash partition dedicated to `sequential-storage` wear-leveled KV records.
pub type KvFlash = PartitionAsyncFlash<BoardFlash>;

/// Async flash partition dedicated to `.smcb` binary policy staging.
pub type SmcbFlash = PartitionAsyncFlash<BoardFlash>;

/// Concrete `.smcb` policy staging helper for ESP32-S3.
pub type SmcbSlot = SmcbPolicySlot<SmcbFlash>;

/// Verified 4 MiB ESP32-S3 partition map constant (`4096` B erase sectors).
pub const FLASH_MAP: FlashPartitionMap = ESP32S3_FLASH_MAP;

static FLASH_CELL: StaticCell<SharedEspFlashMutex> = StaticCell::new();

/// Partition-relative flash byte range passed to `sequential_storage::map::MapConfig::new`.
pub const fn kv_range() -> Range<u32> {
    FLASH_MAP.kv.local_range()
}

pub(crate) fn partitions_from_mutex(
    flash_mutex: &'static SharedEspFlashMutex,
) -> (KvFlash, SmcbSlot) {
    make_kv_and_smcb_partitions(flash_mutex, &FLASH_MAP)
}

/// Peripherals initialized for Chapter 5 (`05-nv-storage`).
pub struct StorageIo {
    /// Status LED (`GPIO4`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO0`).
    pub button: ButtonInput,
    /// Validated 4 MiB ESP32-S3 flash partition map.
    pub flash_map: FlashPartitionMap,
    /// Isolated async NOR partition for `sequential-storage`.
    pub kv: KvFlash,
    /// Isolated `.smcb` policy staging slot.
    pub smcb: SmcbSlot,
}

/// Alias matching chapter `bsp::Io` naming.
pub use StorageIo as Io;

/// Validate [`FLASH_MAP`], initialize ESP32-S3 flash, and return isolated KV + `.smcb` partitions.
pub fn init_storage() -> StorageIo {
    FLASH_MAP
        .assert_layout()
        .expect("valid esp32s3 flash layout");
    let p = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0, p.FROM_CPU_INTR0);

    let flash_mutex = init_flash_mutex(FlashStorage::new(p.FLASH), &FLASH_CELL);
    let (kv, smcb) = partitions_from_mutex(flash_mutex);

    StorageIo {
        led: Output::new(p.GPIO4, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO0, InputConfig::default().with_pull(Pull::Up)),
        flash_map: FLASH_MAP,
        kv,
        smcb,
    }
}

/// Alias for [`init_storage`].
pub fn init() -> Io {
    init_storage()
}
