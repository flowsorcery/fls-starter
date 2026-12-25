//! Volume 2 onboard PWM + ADC loopback profile for ESP32-S3 (`GPIO2` `LEDC` -> `GPIO3` `ADC1`).

use esp_hal::analog::adc::{Adc, AdcCalCurve, AdcConfig, AdcPin, Attenuation};
use esp_hal::gpio::{DriveMode, Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::ledc::channel::{self, Channel as LedcChannel, ChannelIFace};
use esp_hal::ledc::timer::{self, Timer as LedcTimer, TimerIFace};
use esp_hal::ledc::{LSGlobalClkSource, Ledc, LowSpeed};
use esp_hal::peripherals::{ADC1, GPIO3};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use static_cell::StaticCell;

/// Default loopback PWM carrier frequency (`20 kHz`).
pub const PWM_FREQ_HZ: u32 = 20_000;

/// Fixed sample count per capture window.
pub const DMA_BUF_LEN: usize = 32;

/// Status LED GPIO output type (`GPIO4`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO0`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// ESP32-S3 LEDC PWM output channel (`GPIO2`).
pub type LoopbackPwm = LedcChannel<'static, LowSpeed>;

/// ESP32-S3 async `ADC1` converter driver.
pub type LoopbackAdc = Adc<'static, ADC1<'static>, esp_hal::Async>;

static LEDC_TIMER: StaticCell<LedcTimer<'static, LowSpeed>> = StaticCell::new();
static DMA_BUF: StaticCell<[u16; DMA_BUF_LEN]> = StaticCell::new();

/// Infallible ADC sample error type for ESP32-S3 async oneshot captures.
pub type AdcError = core::convert::Infallible;

/// Peripherals initialized for Chapter 8 (`08-realtime-dma-control`).
pub struct RealtimeIo {
    /// Status LED (`GPIO4`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO0`).
    pub button: ButtonInput,
    /// LEDC PWM channel (`GPIO2` @ 20 kHz, 8-bit duty).
    pub pwm: LoopbackPwm,
    /// Async `ADC1` converter handle.
    pub adc: LoopbackAdc,
    /// Curve-calibrated `ADC1` pin (`GPIO3`, 11 dB attenuation).
    pub adc_ch: AdcPin<GPIO3<'static>, ADC1<'static>, AdcCalCurve<ADC1<'static>>>,
    /// Static destination buffer for deterministic zero-heap captures.
    pub dma_buf: &'static mut [u16; DMA_BUF_LEN],
}

/// Alias matching chapter `bsp::Io` naming.
pub use RealtimeIo as Io;

impl RealtimeIo {
    /// Update the loopback PWM duty cycle (`0..=100` percent) on `GPIO2`.
    pub fn set_duty_percent(&mut self, percent: u8) {
        let _ = self.pwm.set_duty(percent.min(100));
    }

    /// **Portable cross-board API:** capture a batch of async eFuse-calibrated `ADC1` readings
    /// in millivolts (`0..=3300` mV across RP2350, STM32U545, and ESP32-S3) from `GPIO3`.
    pub async fn sample_dma_mv(&mut self, out_mv: &mut [u16]) -> Result<(), AdcError> {
        for slot in out_mv.iter_mut() {
            *slot = self.adc.read_oneshot(&mut self.adc_ch).await;
        }
        Ok(())
    }

    /// **Portable cross-board API:** capture `ADC1` samples into `self.dma_buf` and return the
    /// averaged reading in millivolts (`0..=3300` mV across RP2350, STM32U545, and ESP32-S3).
    pub async fn sample_dma_burst_avg_mv(&mut self) -> Result<u16, AdcError> {
        for slot in self.dma_buf.iter_mut() {
            *slot = self.adc.read_oneshot(&mut self.adc_ch).await;
        }
        let sum: u32 = self.dma_buf.iter().map(|&s| u32::from(s)).sum();
        Ok((sum / (DMA_BUF_LEN as u32)) as u16)
    }

    /// Capture a batch of 12-bit (`0..=4095`) `ADC1` counts on `GPIO3`.
    ///
    /// Because `AdcCalCurve` returns curve-calibrated millivolts directly from `esp_hal`, this
    /// helper scales calibrated millivolts onto the standard 12-bit 3.3 V range (`0..=4095`).
    /// Prefer [`Self::sample_dma_mv`] or [`Self::sample_dma_burst_avg_mv`] for portable
    /// cross-board code (`0..=3300` mV across RP2350, STM32U545, and ESP32-S3).
    pub async fn sample_dma_raw(&mut self, buf: &mut [u16]) -> Result<(), AdcError> {
        self.sample_dma_mv(buf).await?;
        for slot in buf.iter_mut() {
            *slot = ((u32::from(*slot).min(3300) * 4095) / 3300) as u16;
        }
        Ok(())
    }
}

/// Initialize ESP32-S3 `esp-rtos`, `LEDC` (`GPIO2` @ 20 kHz), and calibrated async `ADC1` (`GPIO3`).
pub fn init_realtime() -> RealtimeIo {
    let p = esp_hal::init(esp_hal::Config::default());
    let timg0 = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg0.timer0, p.FROM_CPU_INTR0);

    let mut ledc = Ledc::new(p.LEDC);
    ledc.set_global_slow_clock(LSGlobalClkSource::APBClk);

    let mut timer = ledc.timer::<LowSpeed>(timer::Number::Timer0);
    timer
        .configure(timer::config::Config {
            duty: timer::config::Duty::Duty8Bit,
            clock_source: timer::LSClockSource::APBClk,
            frequency: Rate::from_hz(PWM_FREQ_HZ),
        })
        .expect("configure esp32s3 ledc timer");
    let timer_ref = LEDC_TIMER.init(timer);

    let mut pwm = ledc.channel(channel::Number::Channel0, p.GPIO2);
    pwm.configure(channel::config::Config {
        timer: timer_ref,
        duty_pct: 0,
        drive_mode: DriveMode::PushPull,
    })
    .expect("configure esp32s3 ledc channel");

    let mut adc_cfg = AdcConfig::new();
    let adc_ch = adc_cfg
        .enable_pin_with_cal::<_, AdcCalCurve<ADC1<'static>>>(p.GPIO3, Attenuation::_11dB)
        .expect("enable esp32s3 adc1 calibration");
    let adc = Adc::new(p.ADC1, adc_cfg)
        .expect("init esp32s3 adc1")
        .into_async();

    RealtimeIo {
        led: Output::new(p.GPIO4, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO0, InputConfig::default().with_pull(Pull::Up)),
        pwm,
        adc,
        adc_ch,
        dma_buf: DMA_BUF.init([0u16; DMA_BUF_LEN]),
    }
}

/// Alias for [`init_realtime`].
pub fn init() -> Io {
    init_realtime()
}
