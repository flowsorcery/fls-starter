//! Volume 2 onboard PWM + DMA ADC loopback profile for Pico 2 W (`GP22` PWM -> `GP27` `ADC1`).

use embassy_rp::adc::{Adc, Async as AdcAsync, Channel as AdcChannel, Config as AdcConfig};
use embassy_rp::dma::Channel as DmaChannel;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::pwm::{Config as PwmConfig, Pwm, SetDutyCycle};
use static_cell::StaticCell;

use super::{AdcIrqs, DmaIrqs};

/// Default loopback PWM carrier frequency (`20 kHz`).
pub const PWM_FREQ_HZ: u32 = 20_000;

/// Fixed DMA burst sample count per capture window.
pub const DMA_BUF_LEN: usize = 32;

/// Status LED GPIO output type (`GP15`).
pub type LedOutput = Output<'static>;

/// Tactile button GPIO input type (`GP14`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// RP2350 PWM slice driver (`PWM_SLICE3` channel A on `GP22`).
pub type LoopbackPwm = Pwm<'static>;

/// RP2350 async ADC driver.
pub type LoopbackAdc = Adc<'static, AdcAsync>;

static DMA_BUF: StaticCell<[u16; DMA_BUF_LEN]> = StaticCell::new();

/// Peripherals initialized for Chapter 8 (`08-realtime-dma-control`).
pub struct RealtimeIo {
    /// Status LED (`GP15`).
    pub led: LedOutput,
    /// Active-low tactile button (`GP14`).
    pub button: ButtonInput,
    /// PWM output (`GP22`, `PWM_SLICE3` ch A).
    pub pwm: LoopbackPwm,
    /// Async ADC peripheral.
    pub adc: LoopbackAdc,
    /// ADC input channel (`GP27`, `ADC1`).
    pub adc_ch: AdcChannel<'static>,
    /// Dedicated DMA channel (`DMA_CH2`) for burst ADC captures.
    pub dma: DmaChannel<'static>,
    /// Static DMA destination buffer for deterministic zero-heap captures.
    pub dma_buf: &'static mut [u16; DMA_BUF_LEN],
}

/// Alias matching chapter `bsp::Io` naming.
pub use RealtimeIo as Io;

impl RealtimeIo {
    /// Update the loopback PWM duty cycle (`0..=100` percent).
    pub fn set_duty_percent(&mut self, percent: u8) {
        let clamped = percent.min(100);
        let _ = self.pwm.set_duty_cycle_percent(clamped);
    }

    /// Capture a DMA-paced batch of raw 12-bit (`0..=4095`) ADC counts (`ADC_DIV = 960` -> ~50 kS/s).
    ///
    /// Prefer [`Self::sample_dma_mv`] or [`Self::sample_dma_burst_avg_mv`] for portable
    /// cross-board code (`0..=3300` mV across RP2350, STM32U545, and ESP32-S3).
    pub async fn sample_dma_raw(&mut self, buf: &mut [u16]) -> Result<(), embassy_rp::adc::Error> {
        self.adc
            .read_many(&mut self.adc_ch, buf, 960, &mut self.dma)
            .await
    }

    /// **Portable cross-board API:** capture DMA ADC samples into `self.dma_buf` and return the
    /// averaged reading in millivolts (`0..=3300` mV across RP2350, STM32U545, and ESP32-S3).
    pub async fn sample_dma_burst_avg_mv(&mut self) -> Result<u16, embassy_rp::adc::Error> {
        self.adc
            .read_many(&mut self.adc_ch, self.dma_buf, 960, &mut self.dma)
            .await?;
        let sum: u32 = self.dma_buf.iter().map(|&s| u32::from(s)).sum();
        let avg = sum / (DMA_BUF_LEN as u32);
        Ok(((avg * 3300) / 4095) as u16)
    }

    /// **Portable cross-board API:** capture DMA ADC samples and convert 12-bit counts into
    /// millivolts (`0..=3300` mV across RP2350, STM32U545, and ESP32-S3).
    pub async fn sample_dma_mv(
        &mut self,
        out_mv: &mut [u16],
    ) -> Result<(), embassy_rp::adc::Error> {
        self.sample_dma_raw(out_mv).await?;
        for sample in out_mv.iter_mut() {
            *sample = ((u32::from(*sample) * 3300) / 4095) as u16;
        }
        Ok(())
    }
}

/// Initialize RP2350 `PWM_SLICE3` (`GP22`), `ADC1` (`GP27`), and `DMA_CH2`.
pub fn init_realtime() -> RealtimeIo {
    let p = embassy_rp::init(Default::default());

    // 150 MHz sysclk / (1 * (7499 + 1)) = 20 kHz PWM carrier.
    let mut pwm_cfg = PwmConfig::default();
    pwm_cfg.top = 7499;
    let pwm = Pwm::new_output_a(p.PWM_SLICE3, p.PIN_22, pwm_cfg);

    let adc = Adc::new(p.ADC, AdcIrqs, AdcConfig::default());
    let adc_ch = AdcChannel::new_pin(p.PIN_27, Pull::None);
    let dma = DmaChannel::new(p.DMA_CH2, DmaIrqs);

    RealtimeIo {
        led: Output::new(p.PIN_15, Level::Low),
        button: Input::new(p.PIN_14, Pull::Up),
        pwm,
        adc,
        adc_ch,
        dma,
        dma_buf: DMA_BUF.init([0u16; DMA_BUF_LEN]),
    }
}

/// Alias for [`init_realtime`].
pub fn init() -> Io {
    init_realtime()
}
