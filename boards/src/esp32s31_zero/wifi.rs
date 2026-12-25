//! On-chip Wi-Fi 6 (`esp-radio 1.0.0-rc.0`, 802.11ax) + `embassy-net` profile for ESP32-S31-Zero.

use embassy_net::{Runner as NetRunner, Stack, StackResources};
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
pub use esp_hal::rng::Rng;
use esp_hal::timer::timg::TimerGroup;
use esp_radio::wifi::{Interface as WifiInterface, WifiController};
use static_cell::StaticCell;

use super::{init_sram_and_psram_heap, init_wifi_net, DEFAULT_WIFI_PASS, DEFAULT_WIFI_SSID};

/// External status LED GPIO output type (`GPIO2`, edge `H2-13`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO61`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

static NET_RESOURCES: StaticCell<StackResources<6>> = StaticCell::new();

/// Peripherals initialized for Wi-Fi 6 MQTT connectivity on ESP32-S31-Zero.
pub struct WifiIo {
    /// External status LED (`GPIO2`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO61`).
    pub button: ButtonInput,
    /// `esp-radio` Wi-Fi 6 station controller handle.
    pub controller: WifiController<'static>,
    /// `embassy-net` DHCPv4 background runner.
    pub net_runner: NetRunner<'static, WifiInterface>,
    /// `embassy-net` TCP/UDP/DNS stack handle.
    pub stack: Stack<'static>,
    /// Detected Octal PSRAM capacity in bytes.
    pub psram_bytes: usize,
}

/// Alias matching chapter `bsp::Io` naming.
pub use WifiIo as Io;

/// Initialize ESP32-S31-Zero SRAM+PSRAM heaps, Wi-Fi 6 station using `FLS_WIFI_*`,
/// and `embassy-net` DHCPv4 stack.
pub fn init_wifi() -> WifiIo {
    init_wifi_with_creds(DEFAULT_WIFI_SSID, DEFAULT_WIFI_PASS)
}

/// Initialize ESP32-S31-Zero Wi-Fi 6 with explicit SSID and WPA2-Personal passphrase.
pub fn init_wifi_with_creds(ssid: &str, pass: &str) -> WifiIo {
    esp_alloc::heap_allocator!(size: 96 * 1024);

    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);
    let psram_bytes = init_sram_and_psram_heap(p.PSRAM);

    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0);

    let (controller, net_runner, stack) = init_wifi_net(p.WIFI, ssid, pass, &NET_RESOURCES);

    WifiIo {
        led: Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
        controller,
        net_runner,
        stack,
        psram_bytes,
    }
}

/// Alias for [`init_wifi`].
pub fn init() -> Io {
    init_wifi()
}
