//! Volume 2 onboard PWM + DMA ADC loopback profile for Nucleo-U545RE (`PC6` `TIM3_CH1` -> `PA1` `ADC1_IN6`).

use embassy_stm32::adc::{Adc, AdcChannel, AdcConfig, AnyAdcChannel, Resolution, SampleTime};
use embassy_stm32::exti::ExtiInput;
use embassy_stm32::gpio::{Level, Output, OutputType, Pull, Speed};
use embassy_stm32::mode::Async;
use embassy_stm32::peripherals::{ADC1, GPDMA1_CH4, TIM3};
use embassy_stm32::time::Hertz;
use embassy_stm32::timer::low_level::CountingMode;
use embassy_stm32::timer::simple_pwm::{PwmPin, SimplePwm};
use embassy_stm32::Peri;
use static_cell::StaticCell;

use super::{board_config, Exti13Irqs, RealtimeDmaIrqs};

/// Default loopback PWM carrier frequency (`20 kHz`).
pub const PWM_FREQ_HZ: u32 = 20_000;

/// Fixed DMA burst sample count per capture window.
pub const DMA_BUF_LEN: usize = 32;

/// Status LED GPIO output type (`PA5` / `LD2`; yields to `PB0` under `nucleo-wifi`).
pub type LedOutput = Output<'static>;

/// User button `B1` EXTI input type (`PC13` / `EXTI13`).
pub type ButtonInput = ExtiInput<'static, Async>;

/// STM32U545 `TIM3` simple PWM driver (`PC6` channel 1).
pub type LoopbackPwm = SimplePwm<'static, TIM3>;

static DMA_BUF: StaticCell<[u16; DMA_BUF_LEN]> = StaticCell::new();

/// Infallible ADC sample error type for STM32 `ADC1` DMA captures.
pub type AdcError = core::convert::Infallible;

/// Peripherals initialized for Chapter 8 (`08-realtime-dma-control`).
pub struct RealtimeIo {
    /// Status LED (`PA5`, or `PB0` when `nucleo-wifi` is active).
    pub led: LedOutput,
    /// User button `B1` (`PC13` / `EXTI13`).
    pub button: ButtonInput,
    /// `TIM3` PWM output (`PC6` `CH1` @ 20 kHz).
    pub pwm: LoopbackPwm,
    /// `ADC1` converter handle.
    pub adc: Adc<'static, ADC1>,
    /// `ADC1_IN6` degraded channel (`PA1`).
    pub adc_ch: AnyAdcChannel<'static, ADC1>,
    /// Dedicated `GPDMA1_CH4` handle for DMA-paced ADC captures.
    pub dma: Peri<'static, GPDMA1_CH4>,
    /// Static DMA destination buffer for deterministic zero-heap captures.
    pub dma_buf: &'static mut [u16; DMA_BUF_LEN],
}

/// Alias matching chapter `bsp::Io` naming.
pub use RealtimeIo as Io;

impl RealtimeIo {
    /// Update the loopback PWM duty cycle (`0..=100` percent) on `TIM3_CH1` (`PC6`).
    pub fn set_duty_percent(&mut self, percent: u8) {
        let clamped = u32::from(percent.min(100));
        let mut ch1 = self.pwm.ch1();
        let max_duty = ch1.max_duty_cycle();
        ch1.set_duty_cycle((max_duty * clamped) / 100);
    }

    /// Capture a `GPDMA1_CH4`-backed batch of raw 12-bit (`0..=4095`) `ADC1` counts on `PA1`.
    ///
    /// Prefer [`Self::sample_dma_mv`] or [`Self::sample_dma_burst_avg_mv`] for portable
    /// cross-board code (`0..=3300` mV across RP2350, STM32U545, and ESP32-S3).
    pub async fn sample_dma_raw(&mut self, buf: &mut [u16]) -> Result<(), AdcError> {
        self.adc
            .read(
                self.dma.reborrow(),
                RealtimeDmaIrqs,
                core::iter::once((&mut self.adc_ch, SampleTime::CYCLES160_5)),
                buf,
            )
            .await;
        Ok(())
    }

    /// **Portable cross-board API:** capture DMA ADC samples into `self.dma_buf` and return the
    /// averaged reading in millivolts (`0..=3300` mV across RP2350, STM32U545, and ESP32-S3).
    pub async fn sample_dma_burst_avg_mv(&mut self) -> Result<u16, AdcError> {
        self.adc
            .read(
                self.dma.reborrow(),
                RealtimeDmaIrqs,
                core::iter::once((&mut self.adc_ch, SampleTime::CYCLES160_5)),
                self.dma_buf,
            )
            .await;
        let sum: u32 = self.dma_buf.iter().map(|&s| u32::from(s)).sum();
        let avg = sum / (DMA_BUF_LEN as u32);
        Ok(((avg * 3300) / 4095) as u16)
    }

    /// **Portable cross-board API:** capture DMA ADC samples and convert 12-bit counts into
    /// millivolts (`0..=3300` mV across RP2350, STM32U545, and ESP32-S3).
    pub async fn sample_dma_mv(&mut self, out_mv: &mut [u16]) -> Result<(), AdcError> {
        self.sample_dma_raw(out_mv).await?;
        for sample in out_mv.iter_mut() {
            *sample = ((u32::from(*sample) * 3300) / 4095) as u16;
        }
        Ok(())
    }
}

/// Initialize Nucleo-U545RE `TIM3_CH1` (`PC6`), `ADC1` (`PA1`), and `GPDMA1_CH4`.
pub fn init_realtime() -> RealtimeIo {
    let p = embassy_stm32::init(board_config());

    let ch1_pin = PwmPin::new(p.PC6, OutputType::PushPull);
    let mut pwm = SimplePwm::new(
        p.TIM3,
        Some(ch1_pin),
        None,
        None,
        None,
        Hertz::hz(PWM_FREQ_HZ),
        CountingMode::EdgeAlignedUp,
    );
    pwm.ch1().enable();

    // STM32U545RE defaults `ADC1` to 14-bit (`0..=16383`); explicitly lock 12-bit (`0..=4095`)
    // so raw counts and `(raw * 3300) / 4095` match Pico 2 W across portable chapters.
    let adc = Adc::new_with_config(
        p.ADC1,
        AdcConfig {
            resolution: Some(Resolution::BITS12),
            ..Default::default()
        },
    );
    let adc_ch = p.PA1.degrade_adc();

    #[cfg(feature = "nucleo-wifi")]
    let led = Output::new(p.PB0, Level::Low, Speed::Low);
    #[cfg(not(feature = "nucleo-wifi"))]
    let led = Output::new(p.PA5, Level::Low, Speed::Low);

    RealtimeIo {
        led,
        button: ExtiInput::new(p.PC13, p.EXTI13, Pull::Up, Exti13Irqs),
        pwm,
        adc,
        adc_ch,
        dma: p.GPDMA1_CH4,
        dma_buf: DMA_BUF.init([0u16; DMA_BUF_LEN]),
    }
}

/// Alias for [`init_realtime`].
pub fn init() -> Io {
    init_realtime()
}
