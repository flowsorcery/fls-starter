//! Volume 2 non-volatile flash storage (`sequential-storage` + `.smcb` policy slot) for Pico 2 W.

use core::ops::Range;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use static_cell::StaticCell;

use super::{init_flash_mutex, SharedRpFlash, SharedRpFlashMutex};
use crate::storage::make_kv_and_smcb_partitions;
pub use crate::storage::{PartitionAsyncFlash, SmcbPolicySlot};
pub use fls_board_contracts::storage::{FlashPartitionMap, PICO2W_FLASH_MAP};

/// Status LED GPIO output type (`GP15`).
pub type LedOutput = Output<'static>;

/// Tactile button GPIO input type (`GP14`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// RP2350 blocking QSPI flash type.
pub type BoardFlash = SharedRpFlash;

/// Async flash partition dedicated to `sequential-storage` wear-leveled KV records.
pub type KvFlash = PartitionAsyncFlash<BoardFlash>;

/// Async flash partition dedicated to `.smcb` binary policy staging.
pub type SmcbFlash = PartitionAsyncFlash<BoardFlash>;

/// Concrete `.smcb` policy staging helper for RP2350.
pub type SmcbSlot = SmcbPolicySlot<SmcbFlash>;

/// Verified 2 MiB RP2350 partition map constant.
pub const FLASH_MAP: FlashPartitionMap = PICO2W_FLASH_MAP;

static FLASH_CELL: StaticCell<SharedRpFlashMutex> = StaticCell::new();

/// Partition-relative flash byte range passed to `sequential_storage::map::MapConfig::new`.
pub const fn kv_range() -> Range<u32> {
    FLASH_MAP.kv.local_range()
}

pub(crate) fn partitions_from_mutex(
    flash_mutex: &'static SharedRpFlashMutex,
) -> (KvFlash, SmcbSlot) {
    make_kv_and_smcb_partitions(flash_mutex, &FLASH_MAP)
}

/// Peripherals initialized for Chapter 5 (`05-nv-storage`).
pub struct StorageIo {
    /// Status LED (`GP15`).
    pub led: LedOutput,
    /// Active-low tactile button (`GP14`).
    pub button: ButtonInput,
    /// Validated 2 MiB RP2350 flash partition map.
    pub flash_map: FlashPartitionMap,
    /// Isolated async NOR partition for `sequential-storage`.
    pub kv: KvFlash,
    /// Isolated `.smcb` policy staging slot.
    pub smcb: SmcbSlot,
}

/// Alias matching chapter `bsp::Io` naming.
pub use StorageIo as Io;

/// Validate [`FLASH_MAP`], initialize RP2350 QSPI flash, and return isolated KV + `.smcb` partitions.
pub fn init_storage() -> StorageIo {
    FLASH_MAP
        .assert_layout()
        .expect("valid pico2w flash layout");
    let p = embassy_rp::init(Default::default());
    let flash_mutex = init_flash_mutex(p.FLASH, &FLASH_CELL);
    let (kv, smcb) = partitions_from_mutex(flash_mutex);

    StorageIo {
        led: Output::new(p.PIN_15, Level::Low),
        button: Input::new(p.PIN_14, Pull::Up),
        flash_map: FLASH_MAP,
        kv,
        smcb,
    }
}

/// Alias for [`init_storage`].
pub fn init() -> Io {
    init_storage()
}
