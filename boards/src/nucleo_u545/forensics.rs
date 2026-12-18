//! Volume 2 retained `.uninit` crash forensics and `RCC.csr` reset-cause reader for Nucleo-U545RE.

use core::mem::MaybeUninit;
use embassy_stm32::exti::ExtiInput;
use embassy_stm32::gpio::{Level, Output, Pull, Speed};
use embassy_stm32::mode::Async;
use embassy_stm32::pac;

use super::{read_hw_reset_cause_and_clear, Exti13Irqs};
pub use fls_board_contracts::forensics::{
    clear_volatile_slot, read_volatile_slot, write_volatile_slot, CrashRecord, ResetCause,
    TransitionEntry, CRASH_MAGIC, CRASH_WIRE_SIZE,
};

/// Status LED GPIO output type (`PA5` / `LD2`; yields to `PB0` under `nucleo-wifi`).
pub type LedOutput = Output<'static>;

/// User button `B1` EXTI input type (`PC13` / `EXTI13`).
pub type ButtonInput = ExtiInput<'static, Async>;

#[link_section = ".uninit.FLS_CRASH_RECORD"]
static mut RETAINED_CRASH_RAM: MaybeUninit<[u8; CRASH_WIRE_SIZE]> = MaybeUninit::uninit();

/// Decode STM32U545 `RCC.csr` reset flags without clearing them.
pub fn read_reset_cause() -> ResetCause {
    let csr = pac::RCC.csr().read();
    if csr.iwdgrstf() || csr.wwdgrstf() {
        ResetCause::Watchdog
    } else if csr.sftrstf() {
        ResetCause::Software
    } else if csr.borrstf() {
        ResetCause::BrownOut
    } else if csr.pinrstf() {
        ResetCause::PinReset
    } else {
        ResetCause::Unknown
    }
}

/// Decode STM32U545 `RCC.csr` reset flags and clear them via `RMVF`.
pub fn read_and_clear_reset_cause() -> ResetCause {
    read_hw_reset_cause_and_clear()
}

/// Read and CRC-verify any retained [`CrashRecord`] left in `.uninit` SRAM before reset.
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
    /// Status LED (`PA5`, or `PB0` when `nucleo-wifi` is active).
    pub led: LedOutput,
    /// User button `B1` (`PC13` / `EXTI13`).
    pub button: ButtonInput,
    /// Classified STM32U545 hardware reset cause.
    pub reset_cause: ResetCause,
    /// CRC-verified crash record recovered from `.uninit` SRAM, if present.
    pub prior_crash: Option<CrashRecord>,
}

/// Alias matching chapter `bsp::Io` naming.
pub use ForensicsIo as Io;

/// Initialize STM32U545RE forensics, capturing reset cause and prior retained crash record.
pub fn init_forensics() -> ForensicsIo {
    let p = embassy_stm32::init(super::board_config());
    let reset_cause = read_and_clear_reset_cause();
    let prior_crash = read_retained();

    #[cfg(feature = "nucleo-wifi")]
    let led = Output::new(p.PB0, Level::Low, Speed::Low);
    #[cfg(not(feature = "nucleo-wifi"))]
    let led = Output::new(p.PA5, Level::Low, Speed::Low);

    ForensicsIo {
        led,
        button: ExtiInput::new(p.PC13, p.EXTI13, Pull::Up, Exti13Irqs),
        reset_cause,
        prior_crash,
    }
}

/// Alias for [`init_forensics`].
pub fn init() -> Io {
    init_forensics()
}
