//! Volume 2 hardware silicon UID profile for Nucleo-U545RE (STM32U545RE 96-bit factory UID).

use embassy_stm32::exti::ExtiInput;
use embassy_stm32::gpio::{Level, Output, Pull, Speed};
use embassy_stm32::mode::Async;
use heapless::String as HString;

use super::Exti13Irqs;
pub use fls_board_contracts::uid::ChipUid;

/// Status LED GPIO output type (`PA5` / `LD2`; yields to `PB0` under `nucleo-wifi`).
pub type LedOutput = Output<'static>;

/// User button `B1` EXTI input type (`PC13` / `EXTI13`).
pub type ButtonInput = ExtiInput<'static, Async>;

/// Read the immutable 96-bit (12-byte) factory Unique Device ID from STM32U545RE UID registers.
pub fn read_chip_uid() -> ChipUid {
    let raw = embassy_stm32::uid::uid();
    ChipUid::from_bytes(&raw).expect("12-byte STM32 UID fits in ChipUid")
}

/// Read the STM32U545RE silicon UID as a lowercase 24-character hexadecimal string.
pub fn chip_uid_hex() -> HString<32> {
    read_chip_uid().to_hex()
}

/// Peripherals initialized for Chapter 7 (`07-provisioning-identity`).
pub struct UidIo {
    /// Status LED (`PA5`, or `PB0` when `nucleo-wifi` is active).
    pub led: LedOutput,
    /// User button `B1` (`PC13` / `EXTI13`).
    pub button: ButtonInput,
    /// Immutable 12-byte factory UID read from STM32U545RE `UID` registers.
    pub chip_uid: ChipUid,
}

/// Alias matching chapter `bsp::Io` naming.
pub use UidIo as Io;

/// Initialize Nucleo-U545RE LED, button, and factory silicon UID.
pub fn init_uid() -> UidIo {
    let p = embassy_stm32::init(super::board_config());
    let chip_uid = read_chip_uid();

    #[cfg(feature = "nucleo-wifi")]
    let led = Output::new(p.PB0, Level::Low, Speed::Low);
    #[cfg(not(feature = "nucleo-wifi"))]
    let led = Output::new(p.PA5, Level::Low, Speed::Low);

    UidIo {
        led,
        button: ExtiInput::new(p.PC13, p.EXTI13, Pull::Up, Exti13Irqs),
        chip_uid,
    }
}

/// Alias for [`init_uid`].
pub fn init() -> Io {
    init_uid()
}
