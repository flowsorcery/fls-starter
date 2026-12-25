//! Volume 2 non-volatile flash partition contracts and `.smcb` policy staging helper.

pub use fls_board_contracts::storage::{
    FlashPartitionMap, LayoutError, PartitionSpan, ESP32S31_ZERO_N16R16_FLASH_MAP,
    ESP32S31_ZERO_N32R32_FLASH_MAP, ESP32S3_FLASH_MAP, NUCLEO_U545_FLASH_MAP, PICO2W_FLASH_MAP,
};

#[cfg(feature = "pico2w")]
pub use PICO2W_FLASH_MAP as BOARD_FLASH_MAP;

#[cfg(feature = "esp32s3")]
pub use ESP32S3_FLASH_MAP as BOARD_FLASH_MAP;

#[cfg(feature = "esp32s31_zero_n16r16")]
pub use ESP32S31_ZERO_N16R16_FLASH_MAP as BOARD_FLASH_MAP;

#[cfg(feature = "esp32s31_zero_n32r32")]
pub use ESP32S31_ZERO_N32R32_FLASH_MAP as BOARD_FLASH_MAP;

#[cfg(feature = "nucleo_u545")]
pub use NUCLEO_U545_FLASH_MAP as BOARD_FLASH_MAP;

#[cfg(feature = "storage")]
pub use crate::active_storage::*;
#[cfg(feature = "storage")]
pub use sequential_storage::{
    self,
    cache::{Cache, Uncached},
    map::{MapConfig, MapStorage},
};

/// Error returned by [`SmcbPolicySlot`] operations.
#[cfg(feature = "storage")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageError {
    /// Underlying flash partition reported an I/O or alignment error.
    Flash,
    /// Staged `.smcb` payload exceeds the board's `.smcb` partition capacity.
    PayloadTooLarge,
    /// Caller's read buffer is smaller than the staged `.smcb` payload.
    BufferTooSmall,
    /// Stored `.smcb` header length is out of bounds or CRC32 check failed.
    CrcMismatch,
}

#[cfg(feature = "storage")]
const SMCB_SLOT_MAGIC: [u8; 4] = *b"SMCP";

#[cfg(feature = "storage")]
const SMCB_HEADER_LEN: usize = 16;

#[cfg(feature = "storage")]
const SMCB_CHUNK_ALIGN: usize = 16;

#[cfg(feature = "storage")]
fn crc32(data: &[u8]) -> u32 {
    let mut crc = crc32fast::Hasher::new();
    crc.update(data);
    crc.finalize()
}

/// Binary statechart (`.smcb`) policy staging slot backed by an isolated async flash partition.
///
/// Stores a 16-byte header (`b"SMCP"`, `revn u32 LE`, `len u32 LE`, `crc32 u32 LE`)
/// followed by the `.smcb` payload padded to 16-byte flash write alignment so it works
/// uniformly across RP2350 (1 B), ESP32-S3 (4 B), and STM32U545 (16 B).
#[cfg(feature = "storage")]
pub struct SmcbPolicySlot<F> {
    flash: F,
}

/// Partition-scoped async adapter over a mutex-shared blocking NOR flash driver.
#[cfg(feature = "storage")]
pub type PartitionAsyncFlash<F> = embassy_embedded_hal::adapter::BlockingAsync<
    embassy_embedded_hal::flash::partition::BlockingPartition<
        'static,
        embassy_sync::blocking_mutex::raw::NoopRawMutex,
        F,
    >,
>;

/// Wear-leveled `sequential-storage` key-value map over the active board's `kv` flash partition.
#[cfg(feature = "storage")]
pub type KvStorage = MapStorage<u8, KvFlash, Cache<Uncached, Uncached, Uncached, u8>>;

/// Construct a [`KvStorage`] instance bound to `map.kv.local_range()` with an uncached page index.
#[cfg(feature = "storage")]
pub fn make_kv_storage(kv_flash: KvFlash, map: &FlashPartitionMap) -> KvStorage {
    MapStorage::new(
        kv_flash,
        MapConfig::new(map.kv.local_range()),
        Cache::new_uncached(),
    )
}

#[cfg(feature = "storage")]
pub(crate) fn make_kv_and_smcb_partitions<F>(
    flash_mutex: &'static embassy_sync::blocking_mutex::Mutex<
        embassy_sync::blocking_mutex::raw::NoopRawMutex,
        core::cell::RefCell<F>,
    >,
    map: &FlashPartitionMap,
) -> (
    PartitionAsyncFlash<F>,
    SmcbPolicySlot<PartitionAsyncFlash<F>>,
)
where
    F: 'static + embedded_storage::nor_flash::NorFlash,
{
    map.assert_layout().expect("valid board flash layout");
    let kv = embassy_embedded_hal::adapter::BlockingAsync::new(
        embassy_embedded_hal::flash::partition::BlockingPartition::new(
            flash_mutex,
            map.kv.offset,
            map.kv.size,
        ),
    );
    let smcb_part = embassy_embedded_hal::adapter::BlockingAsync::new(
        embassy_embedded_hal::flash::partition::BlockingPartition::new(
            flash_mutex,
            map.smcb.offset,
            map.smcb.size,
        ),
    );
    (kv, SmcbPolicySlot { flash: smcb_part })
}

#[cfg(feature = "storage")]
impl<F> SmcbPolicySlot<F>
where
    F: embedded_storage_async::nor_flash::NorFlash
        + embedded_storage_async::nor_flash::ReadNorFlash,
{
    /// Wrap a partition-scoped async flash driver for `.smcb` policy staging.
    pub fn new(flash: F) -> Self {
        Self { flash }
    }

    /// Return the total byte capacity of the `.smcb` staging partition.
    pub fn capacity(&self) -> usize {
        self.flash.capacity()
    }

    /// Erase the `.smcb` staging partition.
    pub async fn erase(&mut self) -> Result<(), StorageError> {
        let cap = self.flash.capacity() as u32;
        self.flash
            .erase(0, cap)
            .await
            .map_err(|_| StorageError::Flash)
    }

    /// Erase and write a `.smcb` binary table and its revision into the staging slot.
    pub async fn write_policy(&mut self, revn: u32, payload: &[u8]) -> Result<(), StorageError> {
        let cap = self.flash.capacity();
        let aligned_payload = payload.len().div_ceil(SMCB_CHUNK_ALIGN) * SMCB_CHUNK_ALIGN;
        let total = SMCB_HEADER_LEN + aligned_payload;
        if total > cap {
            return Err(StorageError::PayloadTooLarge);
        }

        let erase_end = (total.div_ceil(F::ERASE_SIZE) * F::ERASE_SIZE) as u32;
        self.flash
            .erase(0, erase_end)
            .await
            .map_err(|_| StorageError::Flash)?;

        let digest = crc32(payload);

        let mut hdr = [0u8; SMCB_HEADER_LEN];
        hdr[0..4].copy_from_slice(&SMCB_SLOT_MAGIC);
        hdr[4..8].copy_from_slice(&revn.to_le_bytes());
        hdr[8..12].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        hdr[12..16].copy_from_slice(&digest.to_le_bytes());

        self.flash
            .write(0, &hdr)
            .await
            .map_err(|_| StorageError::Flash)?;

        let mut offset = SMCB_HEADER_LEN as u32;
        for chunk in payload.chunks(64) {
            let mut stage = [0xFFu8; 64];
            stage[..chunk.len()].copy_from_slice(chunk);
            let write_len = chunk.len().div_ceil(SMCB_CHUNK_ALIGN) * SMCB_CHUNK_ALIGN;
            self.flash
                .write(offset, &stage[..write_len])
                .await
                .map_err(|_| StorageError::Flash)?;
            offset += write_len as u32;
        }

        Ok(())
    }

    /// Read and CRC-verify the staged `.smcb` table into `out`, returning `(revn, len)` if present.
    pub async fn read_policy(
        &mut self,
        out: &mut [u8],
    ) -> Result<Option<(u32, usize)>, StorageError> {
        let mut hdr = [0u8; SMCB_HEADER_LEN];
        self.flash
            .read(0, &mut hdr)
            .await
            .map_err(|_| StorageError::Flash)?;

        if hdr[0..4] != SMCB_SLOT_MAGIC {
            return Ok(None);
        }

        let revn = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
        let len = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
        let expected_crc = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);

        let Some(end) = SMCB_HEADER_LEN.checked_add(len) else {
            return Err(StorageError::CrcMismatch);
        };
        if end > self.flash.capacity() {
            return Err(StorageError::CrcMismatch);
        }
        if len > out.len() {
            return Err(StorageError::BufferTooSmall);
        }

        let mut remaining = len;
        let mut out_pos = 0usize;
        let mut flash_off = SMCB_HEADER_LEN as u32;
        let mut stage = [0u8; 64];

        while remaining > 0 {
            let take = remaining.min(stage.len());
            let read_len = take.div_ceil(F::READ_SIZE) * F::READ_SIZE;
            self.flash
                .read(flash_off, &mut stage[..read_len])
                .await
                .map_err(|_| StorageError::Flash)?;
            out[out_pos..out_pos + take].copy_from_slice(&stage[..take]);
            out_pos += take;
            flash_off += read_len as u32;
            remaining -= take;
        }

        if crc32(&out[..len]) != expected_crc {
            return Err(StorageError::CrcMismatch);
        }

        Ok(Some((revn, len)))
    }
}
