//! Volume 2 retained `.rtc_slow.persistent` crash forensics and reset-cause reader for ESP32-S3.

use core::mem::MaybeUninit;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;

use super::read_hw_reset_cause;
pub use fls_board_contracts::forensics::{
    clear_volatile_slot, read_volatile_slot, write_volatile_slot, CrashRecord, ResetCause,
    TransitionEntry, CRASH_MAGIC, CRASH_WIRE_SIZE,
};

/// Status LED GPIO output type (`GPIO4`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO0`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

#[link_section = ".rtc_slow.persistent"]
static mut RETAINED_CRASH_RAM: MaybeUninit<[u8; CRASH_WIRE_SIZE]> = MaybeUninit::uninit();

/// Decode the ESP32-S3 hardware reset cause from `rtc_cntl` registers.
pub fn read_reset_cause() -> ResetCause {
    read_hw_reset_cause()
}

/// Decode and return the ESP32-S3 hardware reset cause.
pub fn read_and_clear_reset_cause() -> ResetCause {
    read_hw_reset_cause()
}

/// Read and CRC-verify any retained [`CrashRecord`] left in RTC slow persistent RAM.
pub fn read_retained() -> Option<CrashRecord> {
    // SAFETY: `RETAINED_CRASH_RAM` lives in `.rtc_slow.persistent` and is read via volatile bytes.
    unsafe { crate::forensics::read_slot(core::ptr::addr_of!(RETAINED_CRASH_RAM)) }
}

/// Encode and write a CRC32-verified [`CrashRecord`] into RTC slow persistent RAM.
pub fn write_retained(rec: &CrashRecord) {
    // SAFETY: `RETAINED_CRASH_RAM` lives in `.rtc_slow.persistent` and is written inside a critical section.
    unsafe { crate::forensics::write_slot(core::ptr::addr_of_mut!(RETAINED_CRASH_RAM), rec) };
}

/// Zero the retained forensics slot so subsequent boots see `None`.
pub fn clear_retained() {
    // SAFETY: `RETAINED_CRASH_RAM` lives in `.rtc_slow.persistent` and is zeroed inside a critical section.
    unsafe { crate::forensics::clear_slot(core::ptr::addr_of_mut!(RETAINED_CRASH_RAM)) };
}

/// Append one statechart transition into the retained 16-entry ring buffer and update CRC32.
pub fn record_transition(stamp_ms: u32, from_state: u16, to_state: u16, event_id: u16) {
    // SAFETY: `RETAINED_CRASH_RAM` lives in `.rtc_slow.persistent` and is updated inside a critical section.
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

/// Latch a panic fault message into RTC slow persistent RAM before triggering reset.
pub fn record_panic(msg: &str) {
    // SAFETY: `RETAINED_CRASH_RAM` lives in `.rtc_slow.persistent` and is updated inside a critical section.
    unsafe {
        crate::forensics::record_panic_in_slot(core::ptr::addr_of_mut!(RETAINED_CRASH_RAM), msg)
    };
}

/// Peripherals initialized for Chapter 6 (`06-crash-forensics`).
pub struct ForensicsIo {
    /// Status LED (`GPIO4`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO0`).
    pub button: ButtonInput,
    /// Classified ESP32-S3 hardware reset cause.
    pub reset_cause: ResetCause,
    /// CRC-verified crash record recovered from RTC slow persistent RAM, if present.
    pub prior_crash: Option<CrashRecord>,
}

/// Alias matching chapter `bsp::Io` naming.
pub use ForensicsIo as Io;

/// Initialize ESP32-S3 `esp-rtos`, LED, button, reset cause, and retained crash forensics.
pub fn init_forensics() -> ForensicsIo {
    let reset_cause = read_and_clear_reset_cause();
    let prior_crash = read_retained();

    let p = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0, p.FROM_CPU_INTR0);

    ForensicsIo {
        led: Output::new(p.GPIO4, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO0, InputConfig::default().with_pull(Pull::Up)),
        reset_cause,
        prior_crash,
    }
}

/// Alias for [`init_forensics`].
pub fn init() -> Io {
    init_forensics()
}
