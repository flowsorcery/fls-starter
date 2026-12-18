//! Volume 2 retained crash forensics contracts and board retained-RAM / reset-cause adapters.

#[cfg(feature = "forensics")]
use core::mem::MaybeUninit;

pub use fls_board_contracts::forensics::{
    clear_volatile_slot, read_volatile_slot, write_volatile_slot, CrashRecord, ResetCause,
    TransitionEntry, CRASH_MAGIC, CRASH_RECORD_VERSION, CRASH_WIRE_SIZE, PANIC_MSG_CAP,
    TRANSITION_RING_CAP,
};

#[cfg(feature = "forensics")]
pub use crate::active_forensics::*;

/// Read and CRC-verify a retained [`CrashRecord`] slot under a critical section.
///
/// # Safety
/// `slot` must be non-null, properly aligned for `[u8; CRASH_WIRE_SIZE]`, and point
/// to retained NOLOAD/persistent memory whose only concurrent accesses use these helpers.
#[cfg(feature = "forensics")]
pub(crate) unsafe fn read_slot(
    slot: *const MaybeUninit<[u8; CRASH_WIRE_SIZE]>,
) -> Option<CrashRecord> {
    critical_section::with(|_| {
        // SAFETY: Caller guarantees `slot` points to valid retained `[u8; CRASH_WIRE_SIZE]` storage,
        // and the enclosing critical section prevents concurrent ISR or cross-core tearing.
        unsafe { read_volatile_slot(slot.cast()) }
    })
}

/// Encode and write a CRC32-verified [`CrashRecord`] into a retained slot under a critical section.
///
/// # Safety
/// `slot` must be non-null, properly aligned for `[u8; CRASH_WIRE_SIZE]`, writable, and
/// point to dedicated retained memory initialized only through these critical-section helpers.
#[cfg(feature = "forensics")]
pub(crate) unsafe fn write_slot(slot: *mut MaybeUninit<[u8; CRASH_WIRE_SIZE]>, rec: &CrashRecord) {
    critical_section::with(|_| {
        // SAFETY: Caller guarantees `slot` is valid for `[u8; CRASH_WIRE_SIZE]` volatile writes
        // and serialized across ISRs/cores by the critical section.
        unsafe {
            write_volatile_slot(slot.cast(), rec);
        }
    });
}

/// Zero a retained crash forensics slot under a critical section.
///
/// # Safety
/// `slot` must be non-null, properly aligned for `[u8; CRASH_WIRE_SIZE]`, writable, and
/// point to dedicated retained memory.
#[cfg(feature = "forensics")]
pub(crate) unsafe fn clear_slot(slot: *mut MaybeUninit<[u8; CRASH_WIRE_SIZE]>) {
    critical_section::with(|_| {
        // SAFETY: Caller guarantees `slot` is valid for `[u8; CRASH_WIRE_SIZE]` volatile zeroing
        // and serialized by the critical section.
        unsafe {
            clear_volatile_slot(slot.cast());
        }
    });
}

/// Append a transition to a retained slot (creating a record if uninitialized) under a critical section.
///
/// # Safety
/// `slot` must be non-null, properly aligned for `[u8; CRASH_WIRE_SIZE]`, writable, and
/// point to dedicated retained memory.
#[cfg(feature = "forensics")]
pub(crate) unsafe fn record_transition_in_slot(
    slot: *mut MaybeUninit<[u8; CRASH_WIRE_SIZE]>,
    default_cause: ResetCause,
    stamp_ms: u32,
    from_state: u16,
    to_state: u16,
    event_id: u16,
) {
    critical_section::with(|_| {
        // SAFETY: Caller guarantees `slot` points to valid retained `[u8; CRASH_WIRE_SIZE]` storage,
        // and the critical section serializes the read-modify-write update.
        unsafe {
            let mut rec =
                read_volatile_slot(slot.cast()).unwrap_or_else(|| CrashRecord::new(default_cause));
            rec.push_transition(TransitionEntry {
                stamp_ms,
                from_state,
                to_state,
                event_id,
                _reserved: 0,
            });
            write_volatile_slot(slot.cast(), &rec);
        }
    });
}

/// Record a panic fault string in a retained slot under a critical section.
///
/// # Safety
/// `slot` must be non-null, properly aligned for `[u8; CRASH_WIRE_SIZE]`, writable, and
/// point to dedicated retained memory.
#[cfg(feature = "forensics")]
pub(crate) unsafe fn record_panic_in_slot(
    slot: *mut MaybeUninit<[u8; CRASH_WIRE_SIZE]>,
    msg: &str,
) {
    critical_section::with(|_| {
        // SAFETY: Caller guarantees `slot` points to valid retained `[u8; CRASH_WIRE_SIZE]` storage,
        // and the critical section serializes the read-modify-write update.
        unsafe {
            let mut rec = read_volatile_slot(slot.cast())
                .unwrap_or_else(|| CrashRecord::new(ResetCause::Panic));
            rec.record_panic(msg);
            write_volatile_slot(slot.cast(), &rec);
        }
    });
}
