//! Hardware silicon UID profile for Waveshare ESP32-S31-Zero (6-byte eFuse base MAC).

use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;
use heapless::String as HString;

pub use fls_board_contracts::uid::ChipUid;

/// External status LED GPIO output type (`GPIO2`, edge `H2-13`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO61`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Read the immutable 6-byte factory IEEE EUI-48 base MAC burned into ESP32-S31 eFuse.
pub fn read_chip_uid() -> ChipUid {
    let mac = esp_hal::efuse::base_mac_address();
    ChipUid::from_bytes(mac.as_bytes()).expect("6-byte ESP32-S31 MAC fits in ChipUid")
}

/// Read the ESP32-S31 silicon UID as a lowercase 12-character hexadecimal string.
pub fn chip_uid_hex() -> HString<32> {
    read_chip_uid().to_hex()
}

/// Peripherals initialized for hardware identity provisioning on ESP32-S31-Zero.
pub struct UidIo {
    /// External status LED (`GPIO2`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO61`).
    pub button: ButtonInput,
    /// Immutable 6-byte factory UID read from eFuse.
    pub chip_uid: ChipUid,
}

/// Alias matching chapter `bsp::Io` naming.
pub use UidIo as Io;

/// Initialize ESP32-S31-Zero `esp-rtos`, LED, `BOOT` button, and factory silicon UID.
pub fn init_uid() -> UidIo {
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0);

    UidIo {
        led: Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
        chip_uid: read_chip_uid(),
    }
}

/// Alias for [`init_uid`].
pub fn init() -> Io {
    init_uid()
}
