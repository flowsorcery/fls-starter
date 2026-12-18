//! Zero-heap real-time loopback bench profile (USB CDC-ACM + 20 kHz `TIM3` PWM -> `GPDMA1_CH4`
//! 12-bit `ADC1` + `IWDG` + `TIM7 @ P5` + optional `trace`) for Nucleo-U545RE.

use embassy_stm32::adc::{Adc, AdcChannel, AnyAdcChannel, SampleTime};
use embassy_stm32::exti::ExtiInput;
use embassy_stm32::gpio::{Level, Output, OutputType, Pull, Speed};
use embassy_stm32::interrupt::{self, InterruptExt};
use embassy_stm32::mode::Async;
use embassy_stm32::peripherals::{ADC1, GPDMA1_CH4, IWDG, TIM3, USB};
use embassy_stm32::time::Hertz;
use embassy_stm32::timer::low_level::CountingMode;
use embassy_stm32::timer::simple_pwm::{PwmPin, SimplePwm};
use embassy_stm32::usb::Driver;
use embassy_stm32::wdg::IndependentWatchdog;
use embassy_stm32::Peri;
use embassy_time::Duration;
use embassy_usb::class::cdc_acm::{Receiver as CdcRx, Sender as CdcTx, State as CdcState};
use embassy_usb::UsbDevice;
use static_cell::StaticCell;

use super::{
    init_adc1_12bit, init_single_cdc, usb_config_hsi48, Exti13Irqs, RealtimeDmaIrqs, UsbSingleBufs,
    DEFAULT_WDT_WINDOW,
};
pub use super::{read_and_clear_reset_cause, system_reset};

/// Watchdog timeout window (8 s).
pub const WDT_WINDOW: Duration = DEFAULT_WDT_WINDOW;

/// Default loopback PWM carrier frequency (`20 kHz`).
pub const PWM_FREQ_HZ: u32 = 20_000;

/// Fixed DMA burst sample count per capture window.
pub const DMA_BUF_LEN: usize = 32;

/// Status LED GPIO output type (`PA5` / `LD2`).
pub type LedOutput = Output<'static>;

/// User button `B1` EXTI input type (`PC13` / `EXTI13`).
pub type ButtonInput = ExtiInput<'static, Async>;

/// Logic-analyzer GPIO instrumentation pin type.
pub type TracePin = Output<'static>;

/// STM32U545 `TIM3` simple PWM driver (`PC6` channel 1).
pub type LoopbackPwm = SimplePwm<'static, TIM3>;

/// STM32U545 12-bit `ADC1` converter driver.
pub type LoopbackAdc = Adc<'static, ADC1>;

/// STM32U5 Independent Watchdog peripheral handle.
pub type WatchdogHandle = IndependentWatchdog<'static, IWDG>;

/// STM32U5 native USB DRD FS driver type.
pub type UsbDrv = Driver<'static, USB>;

/// Infallible ADC sample error type for STM32 `ADC1` DMA captures.
pub type AdcError = core::convert::Infallible;

static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
static CDC_STATE: StaticCell<CdcState<'static>> = StaticCell::new();
static DMA_BUF: StaticCell<[u16; DMA_BUF_LEN]> = StaticCell::new();

fn set_pwm_duty(pwm: &mut LoopbackPwm, percent: u8) {
    let clamped = u32::from(percent.min(100));
    let mut ch1 = pwm.ch1();
    let max_duty = ch1.max_duty_cycle();
    ch1.set_duty_cycle((max_duty * clamped) / 100);
}

async fn sample_raw_with(
    adc: &mut LoopbackAdc,
    adc_ch: &mut AnyAdcChannel<'static, ADC1>,
    dma: &mut Peri<'static, GPDMA1_CH4>,
    buf: &mut [u16],
) -> Result<(), AdcError> {
    adc.read(
        dma.reborrow(),
        RealtimeDmaIrqs,
        core::iter::once((adc_ch, SampleTime::CYCLES160_5)),
        buf,
    )
    .await;
    Ok(())
}

async fn sample_burst_avg_mv_with(
    adc: &mut LoopbackAdc,
    adc_ch: &mut AnyAdcChannel<'static, ADC1>,
    dma: &mut Peri<'static, GPDMA1_CH4>,
    dma_buf: &mut [u16; DMA_BUF_LEN],
) -> Result<u16, AdcError> {
    adc.read(
        dma.reborrow(),
        RealtimeDmaIrqs,
        core::iter::once((adc_ch, SampleTime::CYCLES160_5)),
        dma_buf,
    )
    .await;
    let sum: u32 = dma_buf.iter().map(|&s| u32::from(s)).sum();
    let avg = sum / (DMA_BUF_LEN as u32);
    Ok(((avg * 3300) / 4095) as u16)
}

async fn sample_mv_with(
    adc: &mut LoopbackAdc,
    adc_ch: &mut AnyAdcChannel<'static, ADC1>,
    dma: &mut Peri<'static, GPDMA1_CH4>,
    out_mv: &mut [u16],
) -> Result<(), AdcError> {
    sample_raw_with(adc, adc_ch, dma, out_mv).await?;
    for sample in out_mv.iter_mut() {
        *sample = ((u32::from(*sample) * 3300) / 4095) as u16;
    }
    Ok(())
}

/// Owned PWM + DMA-ADC loopback subset movable into `TIM7 @ P5` fast-tier tasks.
pub struct LoopbackPlant {
    /// `TIM3` PWM output (`PC6` `CH1` @ 20 kHz).
    pub pwm: LoopbackPwm,
    /// `ADC1` converter handle (locked to 12-bit resolution).
    pub adc: LoopbackAdc,
    /// `ADC1_IN6` degraded channel (`PA1`).
    pub adc_ch: AnyAdcChannel<'static, ADC1>,
    /// Dedicated `GPDMA1_CH4` handle for DMA-paced ADC captures.
    pub dma: Peri<'static, GPDMA1_CH4>,
    /// Static DMA destination buffer for deterministic zero-heap captures.
    pub dma_buf: &'static mut [u16; DMA_BUF_LEN],
}

impl LoopbackPlant {
    /// Update the loopback PWM duty cycle (`0..=100` percent) on `TIM3_CH1` (`PC6`).
    pub fn set_duty_percent(&mut self, percent: u8) {
        set_pwm_duty(&mut self.pwm, percent);
    }

    /// Capture a `GPDMA1_CH4`-backed batch of raw 12-bit (`0..=4095`) `ADC1` counts on `PA1`.
    pub async fn sample_dma_raw(&mut self, buf: &mut [u16]) -> Result<(), AdcError> {
        sample_raw_with(&mut self.adc, &mut self.adc_ch, &mut self.dma, buf).await
    }

    /// Capture DMA ADC samples into `self.dma_buf` and return the averaged reading in millivolts.
    pub async fn sample_dma_burst_avg_mv(&mut self) -> Result<u16, AdcError> {
        sample_burst_avg_mv_with(&mut self.adc, &mut self.adc_ch, &mut self.dma, self.dma_buf).await
    }

    /// Capture DMA ADC samples and convert 12-bit counts into millivolts (`0..=3300` mV).
    pub async fn sample_dma_mv(&mut self, out_mv: &mut [u16]) -> Result<(), AdcError> {
        sample_mv_with(&mut self.adc, &mut self.adc_ch, &mut self.dma, out_mv).await
    }
}

/// Peripherals initialized for Volume 2 zero-heap real-time loopback bench chapters (`08`).
pub struct RtLabIo {
    /// Status LED (`PA5`).
    pub led: LedOutput,
    /// User button `B1` (`PC13` / `EXTI13`).
    pub button: ButtonInput,
    /// `TIM3` PWM output (`PC6` `CH1` @ 20 kHz).
    pub pwm: LoopbackPwm,
    /// `ADC1` converter handle (locked to 12-bit resolution).
    pub adc: LoopbackAdc,
    /// `ADC1_IN6` degraded channel (`PA1`).
    pub adc_ch: AnyAdcChannel<'static, ADC1>,
    /// Dedicated `GPDMA1_CH4` handle for DMA-paced ADC captures.
    pub dma: Peri<'static, GPDMA1_CH4>,
    /// Static DMA destination buffer for deterministic zero-heap captures.
    pub dma_buf: &'static mut [u16; DMA_BUF_LEN],
    /// Unleashed STM32U5 `IWDG` watchdog handle.
    pub wdt: WatchdogHandle,
    /// USB device runner handle (`dev.run().await`).
    pub usb_dev: UsbDevice<'static, UsbDrv>,
    /// CDC-ACM bulk IN sender.
    pub cdc_tx: CdcTx<'static, UsbDrv>,
    /// CDC-ACM bulk OUT receiver.
    pub cdc_rx: CdcRx<'static, UsbDrv>,
    /// Reset cause decoded from `RCC.csr` before clearing flags.
    pub reset_cause: &'static str,
    /// Placeholder state code (`0`, STM32U545 relies on `RCC.csr` reset flags here).
    pub prev_state_code: u32,
    /// Policy-tier WCET / dispatch trace pin (`PB14`) when `trace` is enabled.
    #[cfg(feature = "trace")]
    pub d2_policy: TracePin,
    /// Fast-tier control loop trace pin (`PB15`) when `trace` is enabled.
    #[cfg(feature = "trace")]
    pub d3_fast: TracePin,
}

/// Alias matching existing chapter `bsp::Io` naming.
pub use RtLabIo as Io;

impl RtLabIo {
    /// Update the loopback PWM duty cycle (`0..=100` percent) on `TIM3_CH1` (`PC6`).
    pub fn set_duty_percent(&mut self, percent: u8) {
        set_pwm_duty(&mut self.pwm, percent);
    }

    /// Capture a `GPDMA1_CH4`-backed batch of raw 12-bit (`0..=4095`) `ADC1` counts on `PA1`.
    pub async fn sample_dma_raw(&mut self, buf: &mut [u16]) -> Result<(), AdcError> {
        sample_raw_with(&mut self.adc, &mut self.adc_ch, &mut self.dma, buf).await
    }

    /// Capture DMA ADC samples into `self.dma_buf` and return the averaged reading in millivolts.
    pub async fn sample_dma_burst_avg_mv(&mut self) -> Result<u16, AdcError> {
        sample_burst_avg_mv_with(&mut self.adc, &mut self.adc_ch, &mut self.dma, self.dma_buf).await
    }

    /// Capture DMA ADC samples and convert 12-bit counts into millivolts (`0..=3300` mV).
    pub async fn sample_dma_mv(&mut self, out_mv: &mut [u16]) -> Result<(), AdcError> {
        sample_mv_with(&mut self.adc, &mut self.adc_ch, &mut self.dma, out_mv).await
    }
}

/// Initialize Nucleo-U545RE HSI48 USB CDC-ACM, `IWDG` (8 s), `TIM7 @ P5`, `TIM3_CH1` (`PC6`),
/// 12-bit `ADC1` (`PA1`), `GPDMA1_CH4`, LED, button, and optional `trace` pins.
pub fn init_rt_lab() -> RtLabIo {
    let p = embassy_stm32::init(usb_config_hsi48());
    let reset_cause = read_and_clear_reset_cause();

    let mut wdt = IndependentWatchdog::new(p.IWDG, 8_000_000);
    wdt.unleash();
    interrupt::TIM7.set_priority(interrupt::Priority::P5);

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

    // STM32U545RE defaults `ADC1` to 14-bit (`0..=16383`); lock to 12-bit (`0..=4095`).
    let adc = init_adc1_12bit(p.ADC1);
    let adc_ch = p.PA1.degrade_adc();

    let (usb_dev, cdc_tx, cdc_rx) = init_single_cdc(
        p.USB,
        p.PA12,
        p.PA11,
        "Embedded Rust Cookbook RT Lab",
        UsbSingleBufs {
            config_desc: &CONFIG_DESC,
            bos_desc: &BOS_DESC,
            control_buf: &CONTROL_BUF,
            cdc_state: &CDC_STATE,
        },
    );

    RtLabIo {
        led: Output::new(p.PA5, Level::Low, Speed::Low),
        button: ExtiInput::new(p.PC13, p.EXTI13, Pull::Up, Exti13Irqs),
        pwm,
        adc,
        adc_ch,
        dma: p.GPDMA1_CH4,
        dma_buf: DMA_BUF.init([0u16; DMA_BUF_LEN]),
        wdt,
        usb_dev,
        cdc_tx,
        cdc_rx,
        reset_cause,
        prev_state_code: 0,
        #[cfg(feature = "trace")]
        d2_policy: Output::new(p.PB14, Level::Low, Speed::VeryHigh),
        #[cfg(feature = "trace")]
        d3_fast: Output::new(p.PB15, Level::Low, Speed::VeryHigh),
    }
}

/// Alias for [`init_rt_lab`].
pub fn init() -> Io {
    init_rt_lab()
}
