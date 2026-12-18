//! Volume 2 hardware silicon UID profile for ESP32-S3 (6-byte eFuse BLK0 base MAC).

use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;
use heapless::String as HString;

pub use fls_board_contracts::uid::ChipUid;

/// Status LED GPIO output type (`GPIO4`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO0`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Read the immutable 6-byte factory IEEE EUI-48 base MAC burned into ESP32-S3 eFuse BLK0.
pub fn read_chip_uid() -> ChipUid {
    let mac = esp_hal::efuse::base_mac_address();
    ChipUid::from_bytes(mac.as_bytes()).expect("6-byte ESP32-S3 MAC fits in ChipUid")
}

/// Read the ESP32-S3 silicon UID as a lowercase 12-character hexadecimal string.
pub fn chip_uid_hex() -> HString<32> {
    read_chip_uid().to_hex()
}

/// Peripherals initialized for Chapter 7 (`07-provisioning-identity`).
pub struct UidIo {
    /// Status LED (`GPIO4`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO0`).
    pub button: ButtonInput,
    /// Immutable 6-byte factory UID read from eFuse BLK0.
    pub chip_uid: ChipUid,
}

/// Alias matching chapter `bsp::Io` naming.
pub use UidIo as Io;

/// Initialize ESP32-S3 `esp-rtos`, LED, `BOOT` button, and factory silicon UID.
pub fn init_uid() -> UidIo {
    let p = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0, p.FROM_CPU_INTR0);

    UidIo {
        led: Output::new(p.GPIO4, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO0, InputConfig::default().with_pull(Pull::Up)),
        chip_uid: read_chip_uid(),
    }
}

/// Alias for [`init_uid`].
pub fn init() -> Io {
    init_uid()
}
