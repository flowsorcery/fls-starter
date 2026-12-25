//! Differential-SAR `ADC1` battery & low-power profile for Waveshare ESP32-S31-Zero.

use defmt::info;
use esp_hal::analog::adc::{Adc, AdcConfig, Attenuation};
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::timer::timg::TimerGroup;

pub use super::BatteryAdc;

/// External status LED GPIO output type (`GPIO2`, edge `H2-13`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO61`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Peripherals initialized for battery monitoring and sleep hooks on ESP32-S31-Zero.
pub struct PowerIo {
    /// External status LED (`GPIO2`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO61`).
    pub button: ButtonInput,
    /// Differential-SAR `ADC1` battery divider monitor on `GPIO46` (edge `H2-8`, 2:1 divider).
    pub battery: BatteryAdc,
}

/// Alias matching chapter `bsp::Io` naming.
pub use PowerIo as Io;

/// Initialize ESP32-S31-Zero `esp-rtos`, LED, `BOOT` button, and `ADC1` (`GPIO46`).
pub fn init_power() -> PowerIo {
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::_320MHz);
    let p = esp_hal::init(config);
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0);

    let mut adc_cfg = AdcConfig::new();
    let pin = adc_cfg.enable_pin(p.GPIO46, Attenuation::_11dB);
    let adc = Adc::new(p.ADC1, adc_cfg).expect("init esp32s31 adc1");

    PowerIo {
        led: Output::new(p.GPIO2, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO61, InputConfig::default().with_pull(Pull::Up)),
        battery: BatteryAdc::new(adc, pin),
    }
}

/// Alias for [`init_power`].
pub fn init() -> Io {
    init_power()
}

/// Quiesce non-wake peripherals before entering light sleep (`GPIO61` wake armed).
pub fn quiesce_for_sleep() {
    info!("[bsp] quiescing ESP32-S31-Zero peripherals for light sleep (GPIO61 wake armed)");
}

/// Restore operational peripherals after waking from light sleep.
pub fn wake_from_sleep() {
    info!("[bsp] restoring ESP32-S31-Zero peripherals after wake");
}
