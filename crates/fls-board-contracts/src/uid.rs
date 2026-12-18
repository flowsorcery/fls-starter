//! Immutable factory silicon unique identifier contract (`ChipUid`).

use core::fmt::Write as _;
use heapless::{String as HString, Vec as HVec};

/// Maximum silicon UID byte width supported across RP2350 (8 B), ESP32-S3 (6 B), and STM32U545 (12 B).
pub const CHIP_UID_MAX_BYTES: usize = 16;

/// Error returned when constructing [`ChipUid`] from a slice larger than [`CHIP_UID_MAX_BYTES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UidTooLong;

/// Fixed-capacity immutable silicon UID container (`<= 16` bytes, zero heap allocation).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChipUid(pub HVec<u8, CHIP_UID_MAX_BYTES>);

impl ChipUid {
    /// Construct a [`ChipUid`] from raw factory silicon UID bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, UidTooLong> {
        let mut inner = HVec::new();
        inner.extend_from_slice(bytes).map_err(|_| UidTooLong)?;
        Ok(Self(inner))
    }

    /// Borrow raw silicon UID bytes.
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }

    /// Byte width of this target's silicon UID.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True if no UID bytes are populated.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Lowercase hexadecimal representation (up to 32 ASCII characters).
    pub fn to_hex(&self) -> HString<32> {
        let mut out = HString::new();
        for &b in &self.0 {
            let _ = write!(out, "{b:02x}");
        }
        out
    }
}
