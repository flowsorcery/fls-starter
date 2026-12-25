//! Shared `embedded-storage` NOR flash adapter over `esp_hal::flash::Flash`.
//!
//! `esp-storage 0.11.0` is deprecated and `esp-bootloader-esp-idf 0.7.0`'s
//! `OtaUpdater` requires `&mut esp_hal::flash::Flash<'d, esp_hal::Blocking>`.
//! Wrapping `Flash` here keeps a single flash driver instance shared cleanly
//! between `OtaUpdater` and `sequential-storage` / `SmcbPolicySlot` with zero
//! deprecation warnings.

use esp_hal::flash::{Config as FlashConfig, Error as EspFlashError, Flash};
use esp_hal::peripherals::FLASH;
use esp_hal::Blocking;

/// Word-aligned bounce buffer size in 32-bit words (256 bytes in DRAM).
#[cfg(feature = "storage")]
const BOUNCE_WORDS: usize = 64;
#[cfg(feature = "storage")]
const BOUNCE_BYTES: usize = BOUNCE_WORDS * 4;

/// Wrapper around `esp_hal::flash::Flash<'static, Blocking>` implementing
/// `embedded-storage` NOR traits when `storage` is enabled and exposing raw
/// `&mut Flash` for `esp-bootloader-esp-idf` `OtaUpdater`.
pub struct EspFlashNor {
    inner: Flash<'static, Blocking>,
}

impl EspFlashNor {
    /// Open internal SPI flash using `esp-hal`'s default multicore strategy (`AutoPark`).
    pub fn new(flash: FLASH<'static>) -> Self {
        let inner = Flash::new(flash, FlashConfig::default()).expect("init internal SPI flash");
        Self { inner }
    }

    /// Borrow the underlying `esp_hal::flash::Flash` for `OtaUpdater` / partition table APIs.
    pub fn as_raw_mut(&mut self) -> &mut Flash<'static, Blocking> {
        &mut self.inner
    }

    /// Return JEDEC-detected flash capacity in bytes.
    pub fn capacity(&self) -> usize {
        self.inner.capacity()
    }
}

#[cfg(feature = "storage")]
mod nor_impl {
    use super::*;
    use embedded_storage::nor_flash::{
        ErrorType, MultiwriteNorFlash, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash,
    };

    /// Error wrapper mapping `esp_hal::flash::Error` onto `NorFlashErrorKind`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct FlashNorError(pub EspFlashError);

    impl NorFlashError for FlashNorError {
        fn kind(&self) -> NorFlashErrorKind {
            match self.0 {
                EspFlashError::NotAligned => NorFlashErrorKind::NotAligned,
                EspFlashError::OutOfBounds => NorFlashErrorKind::OutOfBounds,
                _ => NorFlashErrorKind::Other,
            }
        }
    }

    impl ErrorType for EspFlashNor {
        type Error = FlashNorError;
    }

    impl ReadNorFlash for EspFlashNor {
        const READ_SIZE: usize = 1;

        fn read(&mut self, offset: u32, mut bytes: &mut [u8]) -> Result<(), Self::Error> {
            let mut bounce = [0u32; BOUNCE_WORDS];
            let mut addr = offset;

            while !bytes.is_empty() {
                let lead = (addr % 4) as usize;
                let take = bytes.len().min(BOUNCE_BYTES - lead);
                let word_count = (lead + take).div_ceil(4);
                let words = &mut bounce[..word_count];
                self.inner.read(addr - lead as u32, words).map_err(FlashNorError)?;

                // SAFETY: Every bit pattern is a valid `u8` and `words` lives in DRAM.
                let raw = unsafe {
                    core::slice::from_raw_parts(words.as_ptr().cast::<u8>(), word_count * 4)
                };
                let (head, tail) = bytes.split_at_mut(take);
                head.copy_from_slice(&raw[lead..lead + take]);
                bytes = tail;
                addr += take as u32;
            }

            Ok(())
        }

        fn capacity(&self) -> usize {
            self.inner.capacity()
        }
    }

    impl NorFlash for EspFlashNor {
        const WRITE_SIZE: usize = 4;
        const ERASE_SIZE: usize = Flash::SECTOR_SIZE as usize;

        fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
            // SAFETY: Callers wrap `EspFlashNor` in `BlockingPartition` scoped strictly to
            // the `kv` or `smcb` data partitions, never overlapping the running app slot.
            unsafe { self.inner.erase(from, to) }.map_err(FlashNorError)
        }

        fn write(&mut self, offset: u32, mut bytes: &[u8]) -> Result<(), Self::Error> {
            if !offset.is_multiple_of(4) || !bytes.len().is_multiple_of(4) {
                return Err(FlashNorError(EspFlashError::NotAligned));
            }
            let mut bounce = [0u32; BOUNCE_WORDS];
            let mut addr = offset;

            while !bytes.is_empty() {
                let take = bytes.len().min(BOUNCE_BYTES);
                let word_count = take / 4;
                let words = &mut bounce[..word_count];
                let (head, tail) = bytes.split_at(take);

                // SAFETY: Every bit pattern is a valid `u8`/`u32` and `words` lives in DRAM.
                let raw = unsafe {
                    core::slice::from_raw_parts_mut(words.as_mut_ptr().cast::<u8>(), take)
                };
                raw.copy_from_slice(head);

                // SAFETY: Callers wrap `EspFlashNor` in `BlockingPartition` scoped strictly to
                // the `kv` or `smcb` data partitions, never overlapping the running app slot.
                unsafe { self.inner.write(addr, words) }.map_err(FlashNorError)?;

                bytes = tail;
                addr += take as u32;
            }

            Ok(())
        }
    }

    impl MultiwriteNorFlash for EspFlashNor {}
}

