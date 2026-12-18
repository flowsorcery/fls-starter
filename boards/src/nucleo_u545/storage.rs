//! Volume 2 non-volatile flash storage (`sequential-storage` + `.smcb` policy slot) for Nucleo-U545RE.

use core::ops::Range;
use embassy_stm32::exti::ExtiInput;
use embassy_stm32::gpio::{Level, Output, Pull, Speed};
use embassy_stm32::mode::Async;
use static_cell::StaticCell;

use super::{init_flash_mutex, Exti13Irqs, SharedStm32Flash, SharedStm32FlashMutex};
use crate::storage::make_kv_and_smcb_partitions;
pub use crate::storage::{PartitionAsyncFlash, SmcbPolicySlot};
pub use fls_board_contracts::storage::{FlashPartitionMap, NUCLEO_U545_FLASH_MAP};

/// Status LED GPIO output type (`PA5` / `LD2`; yields to `PB0` under `nucleo-wifi`).
pub type LedOutput = Output<'static>;

/// User button `B1` EXTI input type (`PC13` / `EXTI13`).
pub type ButtonInput = ExtiInput<'static, Async>;

/// STM32U545 blocking internal dual-bank flash type.
pub type BoardFlash = SharedStm32Flash;

/// Async flash partition dedicated to `sequential-storage` wear-leveled KV records.
pub type KvFlash = PartitionAsyncFlash<BoardFlash>;

/// Async flash partition dedicated to `.smcb` binary policy staging.
pub type SmcbFlash = PartitionAsyncFlash<BoardFlash>;

/// Concrete `.smcb` policy staging helper for STM32U545RE.
pub type SmcbSlot = SmcbPolicySlot<SmcbFlash>;

/// Verified 512 KiB STM32U545RE partition map constant (`8192` B erase sectors).
pub const FLASH_MAP: FlashPartitionMap = NUCLEO_U545_FLASH_MAP;

static FLASH_CELL: StaticCell<SharedStm32FlashMutex> = StaticCell::new();

/// Partition-relative flash byte range passed to `sequential_storage::map::MapConfig::new`.
pub const fn kv_range() -> Range<u32> {
    FLASH_MAP.kv.local_range()
}

pub(crate) fn partitions_from_mutex(
    flash_mutex: &'static SharedStm32FlashMutex,
) -> (KvFlash, SmcbSlot) {
    make_kv_and_smcb_partitions(flash_mutex, &FLASH_MAP)
}

/// Peripherals initialized for Chapter 5 (`05-nv-storage`).
pub struct StorageIo {
    /// Status LED (`PA5`, or `PB0` when `nucleo-wifi` is active).
    pub led: LedOutput,
    /// User button `B1` (`PC13` / `EXTI13`).
    pub button: ButtonInput,
    /// Validated 512 KiB STM32U545RE flash partition map.
    pub flash_map: FlashPartitionMap,
    /// Isolated async NOR partition for `sequential-storage`.
    pub kv: KvFlash,
    /// Isolated `.smcb` policy staging slot.
    pub smcb: SmcbSlot,
}

/// Alias matching chapter `bsp::Io` naming.
pub use StorageIo as Io;

/// Validate [`FLASH_MAP`], initialize STM32U545RE flash, and return isolated KV + `.smcb` partitions.
pub fn init_storage() -> StorageIo {
    FLASH_MAP
        .assert_layout()
        .expect("valid nucleo_u545 flash layout");
    let p = embassy_stm32::init(super::board_config());
    let flash_mutex = init_flash_mutex(p.FLASH, &FLASH_CELL);
    let (kv, smcb) = partitions_from_mutex(flash_mutex);

    #[cfg(feature = "nucleo-wifi")]
    let led = Output::new(p.PB0, Level::Low, Speed::Low);
    #[cfg(not(feature = "nucleo-wifi"))]
    let led = Output::new(p.PA5, Level::Low, Speed::Low);

    StorageIo {
        led,
        button: ExtiInput::new(p.PC13, p.EXTI13, Pull::Up, Exti13Irqs),
        flash_map: FLASH_MAP,
        kv,
        smcb,
    }
}

/// Alias for [`init_storage`].
pub fn init() -> Io {
    init_storage()
}
