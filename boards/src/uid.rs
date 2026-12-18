//! Volume 2 immutable silicon UID contract and hardware UID readers.

pub use fls_board_contracts::uid::{ChipUid, UidTooLong, CHIP_UID_MAX_BYTES};

#[cfg(feature = "uid")]
pub use crate::active_uid::*;
