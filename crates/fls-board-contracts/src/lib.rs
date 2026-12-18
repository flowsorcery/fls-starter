//! Host-testable `#![no_std]` production contracts shared by `cookbook2-boards` and host tests.
//!
//! Includes:
//! - [`storage`]: [`FlashPartitionMap`](storage::FlashPartitionMap), [`PartitionSpan`](storage::PartitionSpan),
//!   [`assert_layout()`](storage::FlashPartitionMap::assert_layout), and verified per-board flash layouts.
//! - [`forensics`]: [`CrashRecord`](forensics::CrashRecord), [`CRASH_MAGIC`](forensics::CRASH_MAGIC),
//!   CRC32-verified retained RAM serialization, reset cause tags, and 16-entry transition ring.
//! - [`uid`]: [`ChipUid`](uid::ChipUid) fixed 16-byte silicon UID container + lowercase hex formatting.
//! - [`link`]: COBS + CRC32 UART framing helpers (`encode_frame` / `decode_frame`).

#![no_std]
#![warn(missing_docs)]

pub mod forensics;
pub mod link;
pub mod storage;
pub mod uid;
