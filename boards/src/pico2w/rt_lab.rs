//! Zero-heap real-time loopback bench profile (USB CDC-ACM + 20 kHz PWM -> DMA ADC + WDT +
//! optional `trace` / `multicore`) for Pico 2 W.

use embassy_rp::adc::{
    Adc, Async as AdcAsync, Channel as AdcChannel, Config as AdcConfig, Error as RpAdcError,
};
use embassy_rp::dma::Channel as DmaChannel;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::interrupt::{self, InterruptExt};
#[cfg(feature = "multicore")]
use embassy_rp::peripherals::CORE1;
use embassy_rp::peripherals::USB;
use embassy_rp::pwm::{Config as PwmConfig, Pwm, SetDutyCycle};
use embassy_rp::usb::Driver;
use embassy_rp::watchdog::Watchdog;
#[cfg(feature = "multicore")]
use embassy_rp::Peri;
use embassy_time::Duration;
use embassy_usb::class::cdc_acm::{Receiver as CdcRx, Sender as CdcTx, State as CdcState};
use embassy_usb::UsbDevice;
use static_cell::StaticCell;

pub use super::system_reset;
use super::{init_single_cdc, init_watchdog, AdcIrqs, DmaIrqs, UsbStaticBufs, DEFAULT_WDT_WINDOW};

/// Watchdog timeout window (8 s).
pub const WDT_WINDOW: Duration = DEFAULT_WDT_WINDOW;

/// Default loopback PWM carrier frequency (`20 kHz`).
pub const PWM_FREQ_HZ: u32 = 20_000;

/// Fixed DMA burst sample count per capture window.
pub const DMA_BUF_LEN: usize = 32;

/// Status LED GPIO output type (`GP15`).
pub type LedOutput = Output<'static>;

/// Tactile button GPIO input type (`GP14`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Logic-analyzer GPIO instrumentation pin type.
pub type TracePin = Output<'static>;

/// RP2350 PWM slice driver (`PWM_SLICE3` channel A on `GP22`).
pub type LoopbackPwm = Pwm<'static>;

/// RP2350 async ADC driver.
pub type LoopbackAdc = Adc<'static, AdcAsync>;

/// RP2350 hardware watchdog peripheral handle.
pub type WatchdogHandle = Watchdog;

/// RP2350 USB CDC-ACM driver type.
pub type UsbDrv = Driver<'static, USB>;

/// ADC DMA capture error type for RP2350.
pub type AdcError = RpAdcError;

static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
static CDC_STATE: StaticCell<CdcState<'static>> = StaticCell::new();
static DMA_BUF: StaticCell<[u16; DMA_BUF_LEN]> = StaticCell::new();

fn set_pwm_duty(pwm: &mut LoopbackPwm, percent: u8) {
    let clamped = percent.min(100);
    let _ = pwm.set_duty_cycle_percent(clamped);
}

async fn sample_raw_with(
    adc: &mut LoopbackAdc,
    adc_ch: &mut AdcChannel<'static>,
    dma: &mut DmaChannel<'static>,
    buf: &mut [u16],
) -> Result<(), AdcError> {
    adc.read_many(adc_ch, buf, 960, dma).await
}

async fn sample_burst_avg_mv_with(
    adc: &mut LoopbackAdc,
    adc_ch: &mut AdcChannel<'static>,
    dma: &mut DmaChannel<'static>,
    dma_buf: &mut [u16; DMA_BUF_LEN],
) -> Result<u16, AdcError> {
    adc.read_many(adc_ch, dma_buf, 960, dma).await?;
    let sum: u32 = dma_buf.iter().map(|&s| u32::from(s)).sum();
    let avg = sum / (DMA_BUF_LEN as u32);
    Ok(((avg * 3300) / 4095) as u16)
}

async fn sample_mv_with(
    adc: &mut LoopbackAdc,
    adc_ch: &mut AdcChannel<'static>,
    dma: &mut DmaChannel<'static>,
    out_mv: &mut [u16],
) -> Result<(), AdcError> {
    sample_raw_with(adc, adc_ch, dma, out_mv).await?;
    for sample in out_mv.iter_mut() {
        *sample = ((u32::from(*sample) * 3300) / 4095) as u16;
    }
    Ok(())
}

/// Owned PWM + DMA-ADC loopback subset movable to Core 1 / fast-tier executors.
pub struct LoopbackPlant {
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

impl LoopbackPlant {
    /// Update the loopback PWM duty cycle (`0..=100` percent).
    pub fn set_duty_percent(&mut self, percent: u8) {
        set_pwm_duty(&mut self.pwm, percent);
    }

    /// Capture a DMA-paced batch of raw 12-bit (`0..=4095`) ADC counts (`~50 kS/s`).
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
    /// Armed RP2350 hardware watchdog handle.
    pub wdt: WatchdogHandle,
    /// USB device runner handle (`dev.run().await`).
    pub usb_dev: UsbDevice<'static, UsbDrv>,
    /// CDC-ACM bulk IN sender.
    pub cdc_tx: CdcTx<'static, UsbDrv>,
    /// CDC-ACM bulk OUT receiver.
    pub cdc_rx: CdcRx<'static, UsbDrv>,
    /// Human-readable reset reason captured from the watchdog before arming.
    pub reset_cause: &'static str,
    /// Previous state code preserved in `WATCHDOG.scratch[0]`.
    pub prev_state_code: u32,
    /// Policy-tier WCET / dispatch trace pin (`GP12`) when `trace` is enabled.
    #[cfg(feature = "trace")]
    pub d2_policy: TracePin,
    /// Fast-tier control loop trace pin (`GP13`) when `trace` is enabled.
    #[cfg(feature = "trace")]
    pub d3_fast: TracePin,
    /// Core 1 peripheral token for `embassy_rp::multicore::spawn_core1` when `multicore` is enabled.
    #[cfg(feature = "multicore")]
    pub core1: Peri<'static, CORE1>,
}

/// Alias matching existing chapter `bsp::Io` naming.
pub use RtLabIo as Io;

impl RtLabIo {
    /// Update the loopback PWM duty cycle (`0..=100` percent).
    pub fn set_duty_percent(&mut self, percent: u8) {
        set_pwm_duty(&mut self.pwm, percent);
    }

    /// Capture a DMA-paced batch of raw 12-bit (`0..=4095`) ADC counts (`~50 kS/s`).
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

/// Initialize RP2350 USB CDC-ACM, 8 s WDT, `PWM_SLICE3` (`GP22`), `ADC1` (`GP27`), `DMA_CH2`,
/// `SWI_IRQ_0 @ P1`, LED, button, and optional `trace` / `multicore` handles.
pub fn init_rt_lab() -> RtLabIo {
    let p = embassy_rp::init(Default::default());
    let (wdt, reset_cause, prev_state_code) = init_watchdog(p.WATCHDOG, WDT_WINDOW);
    interrupt::SWI_IRQ_0.set_priority(interrupt::Priority::P1);

    // 150 MHz sysclk / (1 * (7499 + 1)) = 20 kHz PWM carrier.
    let mut pwm_cfg = PwmConfig::default();
    pwm_cfg.top = 7499;
    let pwm = Pwm::new_output_a(p.PWM_SLICE3, p.PIN_22, pwm_cfg);

    let adc = Adc::new(p.ADC, AdcIrqs, AdcConfig::default());
    let adc_ch = AdcChannel::new_pin(p.PIN_27, Pull::None);
    let dma = DmaChannel::new(p.DMA_CH2, DmaIrqs);

    let (usb_dev, cdc_tx, cdc_rx) = init_single_cdc(
        p.USB,
        "Embedded Rust Cookbook RT Lab",
        UsbStaticBufs {
            config_desc: &CONFIG_DESC,
            bos_desc: &BOS_DESC,
            control_buf: &CONTROL_BUF,
            cdc_state: &CDC_STATE,
        },
    );

    RtLabIo {
        led: Output::new(p.PIN_15, Level::Low),
        button: Input::new(p.PIN_14, Pull::Up),
        pwm,
        adc,
        adc_ch,
        dma,
        dma_buf: DMA_BUF.init([0u16; DMA_BUF_LEN]),
        wdt,
        usb_dev,
        cdc_tx,
        cdc_rx,
        reset_cause,
        prev_state_code,
        #[cfg(feature = "trace")]
        d2_policy: Output::new(p.PIN_12, Level::Low),
        #[cfg(feature = "trace")]
        d3_fast: Output::new(p.PIN_13, Level::Low),
        #[cfg(feature = "multicore")]
        core1: p.CORE1,
    }
}

/// Alias for [`init_rt_lab`].
pub fn init() -> Io {
    init_rt_lab()
}
