//! Non-volatile flash storage (`sequential-storage` + `.smcb` policy slot)
//! for Waveshare ESP32-S31-Zero (`N16R16` 16 MiB and `N32R32` 32 MiB SKUs).

use core::ops::Range;
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;
use static_cell::StaticCell;

use super::{init_flash_mutex, SharedEspFlash, SharedEspFlashMutex};
use crate::esp_flash::EspFlashNor;
use crate::storage::make_kv_and_smcb_partitions;
pub use crate::storage::{PartitionAsyncFlash, SmcbPolicySlot};
pub use fls_board_contracts::storage::{
    FlashPartitionMap, ESP32S31_ZERO_N16R16_FLASH_MAP, ESP32S31_ZERO_N32R32_FLASH_MAP,
};

/// External status LED GPIO output type (`GPIO2`, edge `H2-13`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO61`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// ESP32-S31-Zero blocking internal SPI flash adapter.
pub type BoardFlash = SharedEspFlash;

/// Async flash partition dedicated to `sequential-storage` wear-leveled KV records.
pub type KvFlash = PartitionAsyncFlash<BoardFlash>;

/// Async flash partition dedicated to `.smcb` binary policy staging.
pub type SmcbFlash = PartitionAsyncFlash<BoardFlash>;

/// Concrete `.smcb` policy staging helper for ESP32-S31-Zero.
pub type SmcbSlot = SmcbPolicySlot<SmcbFlash>;

/// Verified 16 MiB partition map constant for `ESP32-S31-Zero-N16R16`.
#[cfg(feature = "esp32s31_zero_n16r16")]
pub const FLASH_MAP: FlashPartitionMap = ESP32S31_ZERO_N16R16_FLASH_MAP;

/// Verified 32 MiB partition map constant for `ESP32-S31-Zero-N32R32`.
#[cfg(feature = "esp32s31_zero_n32r32")]
pub const FLASH_MAP: FlashPartitionMap = ESP32S31_ZERO_N32R32_FLASH_MAP;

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

/// Peripherals initialized for non-volatile flash storage on ESP32-S31-Zero.
pub struct StorageIo {
    /// External status LED (`GPIO2`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO61`).
    pub button: ButtonInput,
    /// Validated SKU-specific flash partition map (16 MiB or 32 MiB).
    pub flash_map: FlashPartitionMap,
    /// Isolated async NOR partition for `sequential-storage`.
    pub kv: KvFlash,
    /// Isolated `.smcb` policy staging slot.
    pub smcb: SmcbSlot,
}

/// Alias matching chapter `bsp::Io` naming.
pub use StorageIo as Io;

/// Validate [`FLASH_MAP`], initialize ESP32-S31-Zero flash, and return isolated KV + `.smcb` partitions.
pub fn init_storage() -> StorageIo {
    FLASH_MAP
        .assert_layout()
        .expect("valid esp32s31_zero flash layout");
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0);

    let flash_mutex = init_flash_mutex(EspFlashNor::new(p.FLASH), &FLASH_CELL);
    let (kv, smcb) = partitions_from_mutex(flash_mutex);

    StorageIo {
        led: Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
        flash_map: FLASH_MAP,
        kv,
        smcb,
    }
}

/// Alias for [`init_storage`].
pub fn init() -> Io {
    init_storage()
}
