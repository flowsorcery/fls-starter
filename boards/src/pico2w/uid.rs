//! Volume 2 hardware silicon UID profile for Pico 2 W (RP2350 OTP chip ID).

use embassy_rp::gpio::{Input, Level, Output, Pull};
use heapless::String as HString;

pub use fls_board_contracts::uid::ChipUid;

/// Status LED GPIO output type (`GP15`).
pub type LedOutput = Output<'static>;

/// Tactile button GPIO input type (`GP14`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Read the immutable 64-bit factory-programmed silicon UID from RP2350 OTP rows `0x0..=0x3`.
pub fn read_chip_uid() -> ChipUid {
    let raw = embassy_rp::otp::get_chipid().unwrap_or(0).to_be_bytes();
    ChipUid::from_bytes(&raw).expect("8-byte RP2350 chipid fits in ChipUid")
}

/// Read the RP2350 silicon UID as a lowercase 16-character hexadecimal string.
pub fn chip_uid_hex() -> HString<32> {
    read_chip_uid().to_hex()
}

/// Peripherals initialized for Chapter 7 (`07-provisioning-identity`).
pub struct UidIo {
    /// Status LED (`GP15`).
    pub led: LedOutput,
    /// Active-low tactile button (`GP14`).
    pub button: ButtonInput,
    /// Immutable factory silicon UID read from RP2350 OTP.
    pub chip_uid: ChipUid,
}

/// Alias matching chapter `bsp::Io` naming.
pub use UidIo as Io;

/// Initialize RP2350 LED, button, and factory silicon UID.
pub fn init_uid() -> UidIo {
    let p = embassy_rp::init(Default::default());
    let chip_uid = read_chip_uid();

    UidIo {
        led: Output::new(p.PIN_15, Level::Low),
        button: Input::new(p.PIN_14, Pull::Up),
        chip_uid,
    }
}

/// Alias for [`init_uid`].
pub fn init() -> Io {
    init_uid()
}
