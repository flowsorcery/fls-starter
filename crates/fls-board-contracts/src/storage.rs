//! Flash partition map contracts and per-board sector-aligned layouts.

use core::ops::Range;

/// Named contiguous region inside a board's internal or QSPI flash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartitionSpan {
    /// Human-readable partition label (e.g. `"kv"`, `"smcb"`).
    pub name: &'static str,
    /// Byte offset from flash base `0`.
    pub offset: u32,
    /// Size in bytes.
    pub size: u32,
}

impl PartitionSpan {
    /// Exclusive end offset (`offset + size`), returning `None` on `u32` overflow.
    pub const fn end(&self) -> Option<u32> {
        self.offset.checked_add(self.size)
    }

    /// Byte range relative to flash base `0`.
    pub const fn range(&self) -> Range<u32> {
        self.offset..(self.offset + self.size)
    }

    /// Local byte range inside a partition-scoped driver (`0..size`).
    pub const fn local_range(&self) -> Range<u32> {
        0..self.size
    }

    /// True if both `offset` and `size` are non-zero multiples of `erase_size`.
    pub const fn is_aligned(&self, erase_size: u32) -> bool {
        erase_size > 0
            && self.size > 0
            && self.offset.is_multiple_of(erase_size)
            && self.size.is_multiple_of(erase_size)
    }

    /// Whole erase sectors covered by this partition.
    pub const fn sector_count(&self, erase_size: u32) -> u32 {
        match self.size.checked_div(erase_size) {
            Some(count) => count,
            None => 0,
        }
    }
}

/// Layout invariant failure reported by [`FlashPartitionMap::assert_layout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutError {
    /// Hardware erase sector size cannot be zero.
    ZeroEraseSize,
    /// Total chip flash size cannot be zero.
    ZeroFlashSize,
    /// A partition span has zero length.
    EmptyPartition(&'static str),
    /// Partition offset + size overflows `u32`.
    Overflow(&'static str),
    /// Partition exceeds total chip flash capacity.
    OutOfBounds(&'static str),
    /// Partition start or size is not aligned to hardware erase sectors.
    UnalignedPartition(&'static str),
    /// Two partitions overlap in flash address space.
    Overlap {
        /// First overlapping partition name.
        a: &'static str,
        /// Second overlapping partition name.
        b: &'static str,
    },
    /// `sequential-storage` requires at least 2 erase pages for atomic page rotation.
    InsufficientKvSectors {
        /// Minimum required erase sectors (`2`).
        required: u32,
        /// Actual configured erase sectors.
        actual: u32,
    },
    /// `.smcb` policy staging slot requires at least 1 erase sector.
    InsufficientSmcbSectors {
        /// Minimum required erase sectors (`1`).
        required: u32,
        /// Actual configured erase sectors.
        actual: u32,
    },
}

/// Complete flash partition map for one supported Volume 2 board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlashPartitionMap {
    /// Board identifier (`"pico2w"`, `"esp32s3"`, or `"nucleo_u545"`).
    pub board: &'static str,
    /// Total addressable flash capacity in bytes.
    pub flash_size: u32,
    /// Hardware erase sector size in bytes (`4096` on RP2350/ESP32-S3, `8192` on STM32U545).
    pub erase_size: u32,
    /// Hardware minimum flash write alignment in bytes (`1`, `4`, or `16`).
    pub write_size: u32,
    /// Bootloader + fixed metadata reserved region at base of flash.
    pub bootloader: PartitionSpan,
    /// Bootloader trial-boot state / `otadata` partition.
    pub state: PartitionSpan,
    /// Primary active application image slot.
    pub active: PartitionSpan,
    /// Secondary DFU / OTA staging image slot.
    pub dfu: PartitionSpan,
    /// Wear-leveled `sequential-storage` key-value region (`>= 2` erase sectors).
    pub kv: PartitionSpan,
    /// Binary statechart (`.smcb`) policy staging slot (`>= 1` erase sector).
    pub smcb: PartitionSpan,
}

impl FlashPartitionMap {
    /// Return all six partitions in layout order.
    pub const fn partitions(&self) -> [PartitionSpan; 6] {
        [
            self.bootloader,
            self.state,
            self.active,
            self.dfu,
            self.kv,
            self.smcb,
        ]
    }

    /// Validate zero overlap, erase-sector alignment, chip bounds, and minimum KV/`.smcb` sectors.
    pub const fn assert_layout(&self) -> Result<(), LayoutError> {
        if self.erase_size == 0 {
            return Err(LayoutError::ZeroEraseSize);
        }
        if self.flash_size == 0 {
            return Err(LayoutError::ZeroFlashSize);
        }

        let parts = self.partitions();
        let mut i = 0;
        while i < parts.len() {
            let p = parts[i];
            if p.size == 0 {
                return Err(LayoutError::EmptyPartition(p.name));
            }
            let Some(end) = p.end() else {
                return Err(LayoutError::Overflow(p.name));
            };
            if end > self.flash_size {
                return Err(LayoutError::OutOfBounds(p.name));
            }
            if !p.is_aligned(self.erase_size) {
                return Err(LayoutError::UnalignedPartition(p.name));
            }
            i += 1;
        }

        let mut a_idx = 0;
        while a_idx < parts.len() {
            let a = parts[a_idx];
            let a_end = a.offset + a.size;
            let mut b_idx = a_idx + 1;
            while b_idx < parts.len() {
                let b = parts[b_idx];
                let b_end = b.offset + b.size;
                if a.offset < b_end && b.offset < a_end {
                    return Err(LayoutError::Overlap {
                        a: a.name,
                        b: b.name,
                    });
                }
                b_idx += 1;
            }
            a_idx += 1;
        }

        let kv_sectors = self.kv.size / self.erase_size;
        if kv_sectors < 2 {
            return Err(LayoutError::InsufficientKvSectors {
                required: 2,
                actual: kv_sectors,
            });
        }

        let smcb_sectors = self.smcb.size / self.erase_size;
        if smcb_sectors < 1 {
            return Err(LayoutError::InsufficientSmcbSectors {
                required: 1,
                actual: smcb_sectors,
            });
        }

        Ok(())
    }
}

/// RP2350 (Pico 2 W) 2 MiB QSPI flash layout (`4096` B erase sectors).
pub const PICO2W_FLASH_MAP: FlashPartitionMap = FlashPartitionMap {
    board: "pico2w",
    flash_size: 2 * 1024 * 1024,
    erase_size: 4096,
    write_size: 1,
    bootloader: PartitionSpan {
        name: "bootloader",
        offset: 0x0000_0000,
        size: 0x0000_8000,
    },
    state: PartitionSpan {
        name: "state",
        offset: 0x0000_8000,
        size: 0x0000_1000,
    },
    active: PartitionSpan {
        name: "active",
        offset: 0x0000_9000,
        size: 0x000F_0000,
    },
    dfu: PartitionSpan {
        name: "dfu",
        offset: 0x000F_9000,
        size: 0x000F_1000,
    },
    kv: PartitionSpan {
        name: "kv",
        offset: 0x001E_A000,
        size: 0x0001_0000,
    },
    smcb: PartitionSpan {
        name: "smcb",
        offset: 0x001F_A000,
        size: 0x0000_6000,
    },
};

/// ESP32-S3-DevKitC-1 4 MiB flash layout (`4096` B erase sectors, aligned with ESP-IDF OTA table).
pub const ESP32S3_FLASH_MAP: FlashPartitionMap = FlashPartitionMap {
    board: "esp32s3",
    flash_size: 4 * 1024 * 1024,
    erase_size: 4096,
    write_size: 4,
    bootloader: PartitionSpan {
        name: "bootloader",
        offset: 0x0000_0000,
        size: 0x0000_D000,
    },
    state: PartitionSpan {
        name: "state",
        offset: 0x0000_D000,
        size: 0x0000_2000,
    },
    active: PartitionSpan {
        name: "active",
        offset: 0x0011_0000,
        size: 0x0010_0000,
    },
    dfu: PartitionSpan {
        name: "dfu",
        offset: 0x0021_0000,
        size: 0x0010_0000,
    },
    kv: PartitionSpan {
        name: "kv",
        offset: 0x003E_0000,
        size: 0x0001_0000,
    },
    smcb: PartitionSpan {
        name: "smcb",
        offset: 0x003F_0000,
        size: 0x0001_0000,
    },
};

/// ST Nucleo-U545RE-Q 512 KiB dual-bank flash layout (`8192` B erase sectors, 16 B write words).
pub const NUCLEO_U545_FLASH_MAP: FlashPartitionMap = FlashPartitionMap {
    board: "nucleo_u545",
    flash_size: 512 * 1024,
    erase_size: 8192,
    write_size: 16,
    bootloader: PartitionSpan {
        name: "bootloader",
        offset: 0x0000_0000,
        size: 0x0000_6000,
    },
    state: PartitionSpan {
        name: "state",
        offset: 0x0000_6000,
        size: 0x0000_2000,
    },
    active: PartitionSpan {
        name: "active",
        offset: 0x0000_8000,
        size: 0x0003_8000,
    },
    dfu: PartitionSpan {
        name: "dfu",
        offset: 0x0004_0000,
        size: 0x0003_A000,
    },
    kv: PartitionSpan {
        name: "kv",
        offset: 0x0007_A000,
        size: 0x0000_4000,
    },
    smcb: PartitionSpan {
        name: "smcb",
        offset: 0x0007_E000,
        size: 0x0000_2000,
    },
};

/// Waveshare ESP32-S31-Zero N16R16 16 MiB flash layout (`4096` B erase sectors,
/// 64 KiB MMU-page aligned OTA A/B, KV, and `.smcb` slots).
pub const ESP32S31_ZERO_N16R16_FLASH_MAP: FlashPartitionMap = FlashPartitionMap {
    board: "esp32s31_zero_n16r16",
    flash_size: 16 * 1024 * 1024,
    erase_size: 4096,
    write_size: 4,
    bootloader: PartitionSpan {
        name: "bootloader",
        offset: 0x0000_0000,
        size: 0x0000_D000,
    },
    state: PartitionSpan {
        name: "state",
        offset: 0x0000_D000,
        size: 0x0000_2000,
    },
    active: PartitionSpan {
        name: "active",
        offset: 0x0001_0000,
        size: 0x0070_0000,
    },
    dfu: PartitionSpan {
        name: "dfu",
        offset: 0x0071_0000,
        size: 0x0070_0000,
    },
    kv: PartitionSpan {
        name: "kv",
        offset: 0x00F0_0000,
        size: 0x0008_0000,
    },
    smcb: PartitionSpan {
        name: "smcb",
        offset: 0x00F8_0000,
        size: 0x0008_0000,
    },
};

/// Waveshare ESP32-S31-Zero N32R32 32 MiB flash layout (`4096` B erase sectors,
/// 64 KiB MMU-page aligned OTA A/B, KV, and `.smcb` slots).
pub const ESP32S31_ZERO_N32R32_FLASH_MAP: FlashPartitionMap = FlashPartitionMap {
    board: "esp32s31_zero_n32r32",
    flash_size: 32 * 1024 * 1024,
    erase_size: 4096,
    write_size: 4,
    bootloader: PartitionSpan {
        name: "bootloader",
        offset: 0x0000_0000,
        size: 0x0000_D000,
    },
    state: PartitionSpan {
        name: "state",
        offset: 0x0000_D000,
        size: 0x0000_2000,
    },
    active: PartitionSpan {
        name: "active",
        offset: 0x0001_0000,
        size: 0x00F0_0000,
    },
    dfu: PartitionSpan {
        name: "dfu",
        offset: 0x00F1_0000,
        size: 0x00F0_0000,
    },
    kv: PartitionSpan {
        name: "kv",
        offset: 0x01F0_0000,
        size: 0x0008_0000,
    },
    smcb: PartitionSpan {
        name: "smcb",
        offset: 0x01F8_0000,
        size: 0x0008_0000,
    },
};

const _: () = {
    assert!(PICO2W_FLASH_MAP.assert_layout().is_ok());
    assert!(ESP32S3_FLASH_MAP.assert_layout().is_ok());
    assert!(ESP32S31_ZERO_N16R16_FLASH_MAP.assert_layout().is_ok());
    assert!(ESP32S31_ZERO_N32R32_FLASH_MAP.assert_layout().is_ok());
    assert!(NUCLEO_U545_FLASH_MAP.assert_layout().is_ok());
};
