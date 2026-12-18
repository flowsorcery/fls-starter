//! Volume 2 retained `.uninit` crash forensics and watchdog reset-cause reader for Pico 2 W.

use core::mem::MaybeUninit;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::pac;

pub use fls_board_contracts::forensics::{
    clear_volatile_slot, read_volatile_slot, write_volatile_slot, CrashRecord, ResetCause,
    TransitionEntry, CRASH_MAGIC, CRASH_WIRE_SIZE,
};

/// Status LED GPIO output type (`GP15`).
pub type LedOutput = Output<'static>;

/// Tactile button GPIO input type (`GP14`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

#[link_section = ".uninit.FLS_CRASH_RECORD"]
static mut RETAINED_CRASH_RAM: MaybeUninit<[u8; CRASH_WIRE_SIZE]> = MaybeUninit::uninit();

/// Decode the RP2350 hardware reset cause from `WATCHDOG.reason` without consuming `WATCHDOG`.
pub fn read_reset_cause() -> ResetCause {
    let reason = pac::WATCHDOG.reason().read();
    if reason.timer() {
        ResetCause::Watchdog
    } else if reason.force() {
        ResetCause::Software
    } else {
        ResetCause::PowerOn
    }
}

/// Decode and return the RP2350 reset cause (compatible with Chapter 6/14 callers).
pub fn read_and_clear_reset_cause() -> ResetCause {
    read_reset_cause()
}

/// Read and CRC-verify any retained [`CrashRecord`] left in `.uninit` SRAM before the reset.
pub fn read_retained() -> Option<CrashRecord> {
    // SAFETY: `RETAINED_CRASH_RAM` is a fixed NOLOAD `.uninit` static read via volatile bytes.
    unsafe { crate::forensics::read_slot(core::ptr::addr_of!(RETAINED_CRASH_RAM)) }
}

/// Encode and write a CRC32-verified [`CrashRecord`] into `.uninit` retained SRAM.
pub fn write_retained(rec: &CrashRecord) {
    // SAFETY: `RETAINED_CRASH_RAM` is a fixed NOLOAD `.uninit` static written inside a critical section.
    unsafe { crate::forensics::write_slot(core::ptr::addr_of_mut!(RETAINED_CRASH_RAM), rec) };
}

/// Zero the retained `.uninit` forensics slot so subsequent boots see `None`.
pub fn clear_retained() {
    // SAFETY: `RETAINED_CRASH_RAM` is a fixed NOLOAD `.uninit` static zeroed inside a critical section.
    unsafe { crate::forensics::clear_slot(core::ptr::addr_of_mut!(RETAINED_CRASH_RAM)) };
}

/// Append one statechart transition into the retained 16-entry ring buffer and update CRC32.
pub fn record_transition(stamp_ms: u32, from_state: u16, to_state: u16, event_id: u16) {
    // SAFETY: `RETAINED_CRASH_RAM` is a fixed NOLOAD `.uninit` static updated inside a critical section.
    unsafe {
        crate::forensics::record_transition_in_slot(
            core::ptr::addr_of_mut!(RETAINED_CRASH_RAM),
            read_reset_cause(),
            stamp_ms,
            from_state,
            to_state,
            event_id,
        );
    }
}

/// Latch a panic fault message into `.uninit` retained SRAM before triggering reset.
pub fn record_panic(msg: &str) {
    // SAFETY: `RETAINED_CRASH_RAM` is a fixed NOLOAD `.uninit` static updated inside a critical section.
    unsafe {
        crate::forensics::record_panic_in_slot(core::ptr::addr_of_mut!(RETAINED_CRASH_RAM), msg)
    };
}

/// Peripherals initialized for Chapter 6 (`06-crash-forensics`).
pub struct ForensicsIo {
    /// Status LED (`GP15`).
    pub led: LedOutput,
    /// Active-low tactile button (`GP14`).
    pub button: ButtonInput,
    /// Classified RP2350 hardware reset cause.
    pub reset_cause: ResetCause,
    /// CRC-verified crash record recovered from `.uninit` RAM, if present.
    pub prior_crash: Option<CrashRecord>,
}

/// Alias matching chapter `bsp::Io` naming.
pub use ForensicsIo as Io;

/// Initialize RP2350 forensics, reading prior retained crash record before clearing nothing automatically.
pub fn init_forensics() -> ForensicsIo {
    let p = embassy_rp::init(Default::default());
    let reset_cause = read_and_clear_reset_cause();
    let prior_crash = read_retained();

    ForensicsIo {
        led: Output::new(p.PIN_15, Level::Low),
        button: Input::new(p.PIN_14, Pull::Up),
        reset_cause,
        prior_crash,
    }
}

/// Alias for [`init_forensics`].
pub fn init() -> Io {
    init_forensics()
}
