//! Zero-heap real-time loopback bench profile (USB-Serial-JTAG + 20 kHz `LEDC` PWM -> `ADC1` +
//! `TIMG0` MWDT + optional `trace` / `multicore`) for ESP32-S3.

#[cfg(not(feature = "multicore"))]
use embassy_executor::SendSpawner;
use embassy_time::Duration;
use esp_hal::analog::adc::{Adc, AdcCalCurve, AdcConfig, AdcPin, Attenuation};
use esp_hal::gpio::{DriveMode, Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::ledc::channel::{self, Channel as LedcChannel, ChannelIFace};
use esp_hal::ledc::timer::{self, Timer as LedcTimer, TimerIFace};
use esp_hal::ledc::{LSGlobalClkSource, Ledc, LowSpeed};
use esp_hal::peripherals::{ADC1, GPIO3, TIMG0};
#[cfg(feature = "multicore")]
use esp_hal::peripherals::{CPU_CTRL, FROM_CPU_INTR1, FROM_CPU_INTR2};
use esp_hal::time::Rate;
use esp_hal::timer::timg::{TimerGroup, Wdt};
use esp_hal::usb::usb_serial_jtag::{UsbSerialJtag, UsbSerialJtagRx, UsbSerialJtagTx};
use static_cell::StaticCell;

#[cfg(not(feature = "multicore"))]
use super::start_high_executor;
use super::{init_timg0_wdt, read_prev_state_code, DEFAULT_WDT_WINDOW};
pub use super::{read_and_clear_reset_cause, record_state_code, system_reset};

/// Watchdog timeout window (8 s).
pub const WDT_WINDOW: Duration = DEFAULT_WDT_WINDOW;

/// Default loopback PWM carrier frequency (`20 kHz`).
pub const PWM_FREQ_HZ: u32 = 20_000;

/// Fixed sample count per capture window.
pub const DMA_BUF_LEN: usize = 32;

/// Status LED GPIO output type (`GPIO4`).
pub type LedOutput = Output<'static>;

/// Onboard `BOOT` button GPIO input type (`GPIO0`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Logic-analyzer GPIO instrumentation pin type.
pub type TracePin = Output<'static>;

/// ESP32-S3 LEDC PWM output channel (`GPIO2`).
pub type LoopbackPwm = LedcChannel<'static, LowSpeed>;

/// ESP32-S3 async `ADC1` converter driver.
pub type LoopbackAdc = Adc<'static, ADC1<'static>, esp_hal::Async>;

/// ESP32-S3 curve-calibrated `ADC1` loopback input pin (`GPIO3`).
pub type LoopbackAdcPin = AdcPin<GPIO3<'static>, ADC1<'static>, AdcCalCurve<ADC1<'static>>>;

/// ESP32-S3 `TIMG0` Main Watchdog Timer handle.
pub type WatchdogHandle = Wdt<TIMG0<'static>>;

/// Async USB-Serial-JTAG RX stream type.
pub type ConsoleRx = UsbSerialJtagRx<'static, esp_hal::Async>;

/// Async USB-Serial-JTAG TX stream type.
pub type ConsoleTx = UsbSerialJtagTx<'static, esp_hal::Async>;

/// Infallible ADC sample error type for ESP32-S3 async oneshot captures.
pub type AdcError = core::convert::Infallible;

static LEDC_TIMER: StaticCell<LedcTimer<'static, LowSpeed>> = StaticCell::new();
static DMA_BUF: StaticCell<[u16; DMA_BUF_LEN]> = StaticCell::new();

fn set_pwm_duty(pwm: &mut LoopbackPwm, percent: u8) {
    let _ = pwm.set_duty(percent.min(100));
}

async fn sample_mv_with(
    adc: &mut LoopbackAdc,
    adc_ch: &mut LoopbackAdcPin,
    out_mv: &mut [u16],
) -> Result<(), AdcError> {
    for slot in out_mv.iter_mut() {
        *slot = adc.read_oneshot(adc_ch).await;
    }
    Ok(())
}

async fn sample_burst_avg_mv_with(
    adc: &mut LoopbackAdc,
    adc_ch: &mut LoopbackAdcPin,
    dma_buf: &mut [u16; DMA_BUF_LEN],
) -> Result<u16, AdcError> {
    for slot in dma_buf.iter_mut() {
        *slot = adc.read_oneshot(adc_ch).await;
    }
    let sum: u32 = dma_buf.iter().map(|&s| u32::from(s)).sum();
    Ok((sum / (DMA_BUF_LEN as u32)) as u16)
}

async fn sample_raw_with(
    adc: &mut LoopbackAdc,
    adc_ch: &mut LoopbackAdcPin,
    buf: &mut [u16],
) -> Result<(), AdcError> {
    sample_mv_with(adc, adc_ch, buf).await?;
    for slot in buf.iter_mut() {
        *slot = ((u32::from(*slot).min(3300) * 4095) / 3300) as u16;
    }
    Ok(())
}

/// Owned PWM + ADC loopback subset movable into APP-core / high-priority fast-tier tasks.
pub struct LoopbackPlant {
    /// LEDC PWM channel (`GPIO2` @ 20 kHz, 8-bit duty).
    pub pwm: LoopbackPwm,
    /// Async `ADC1` converter handle.
    pub adc: LoopbackAdc,
    /// Curve-calibrated `ADC1` pin (`GPIO3`, 11 dB attenuation).
    pub adc_ch: LoopbackAdcPin,
    /// Static destination buffer for deterministic zero-heap captures.
    pub dma_buf: &'static mut [u16; DMA_BUF_LEN],
}

impl LoopbackPlant {
    /// Update the loopback PWM duty cycle (`0..=100` percent) on `GPIO2`.
    pub fn set_duty_percent(&mut self, percent: u8) {
        set_pwm_duty(&mut self.pwm, percent);
    }

    /// Capture async calibrated `ADC1` readings in millivolts (`0..=3300` mV) from `GPIO3`.
    pub async fn sample_dma_mv(&mut self, out_mv: &mut [u16]) -> Result<(), AdcError> {
        sample_mv_with(&mut self.adc, &mut self.adc_ch, out_mv).await
    }

    /// Capture `ADC1` samples into `self.dma_buf` and return the averaged reading in millivolts.
    pub async fn sample_dma_burst_avg_mv(&mut self) -> Result<u16, AdcError> {
        sample_burst_avg_mv_with(&mut self.adc, &mut self.adc_ch, self.dma_buf).await
    }

    /// Capture 12-bit (`0..=4095`) scaled `ADC1` counts on `GPIO3`.
    pub async fn sample_dma_raw(&mut self, buf: &mut [u16]) -> Result<(), AdcError> {
        sample_raw_with(&mut self.adc, &mut self.adc_ch, buf).await
    }
}

/// Peripherals initialized for Volume 2 zero-heap real-time loopback bench chapters (`08`).
pub struct RtLabIo {
    /// Status LED (`GPIO4`).
    pub led: LedOutput,
    /// Onboard `BOOT` button (`GPIO0`).
    pub button: ButtonInput,
    /// LEDC PWM channel (`GPIO2` @ 20 kHz, 8-bit duty).
    pub pwm: LoopbackPwm,
    /// Async `ADC1` converter handle.
    pub adc: LoopbackAdc,
    /// Curve-calibrated `ADC1` pin (`GPIO3`, 11 dB attenuation).
    pub adc_ch: LoopbackAdcPin,
    /// Static destination buffer for deterministic zero-heap captures.
    pub dma_buf: &'static mut [u16; DMA_BUF_LEN],
    /// Armed `TIMG0` MWDT watchdog handle.
    pub wdt: WatchdogHandle,
    /// USB-Serial-JTAG async RX handle.
    pub console_rx: ConsoleRx,
    /// USB-Serial-JTAG async TX handle.
    pub console_tx: ConsoleTx,
    /// Human-readable reset cause from `esp_hal::system::reset_reason()`.
    pub reset_cause: &'static str,
    /// Previous state code preserved across warm resets in `.noinit` RAM.
    pub prev_state_code: u32,
    /// Policy-tier WCET / dispatch trace pin (`GPIO7`) when `trace` is enabled.
    #[cfg(feature = "trace")]
    pub d2_policy: TracePin,
    /// Fast-tier control loop trace pin (`GPIO15`) when `trace` is enabled.
    #[cfg(feature = "trace")]
    pub d3_fast: TracePin,
    /// `CPU_CTRL` token for `esp_rtos::start_second_core` (`multicore`).
    #[cfg(feature = "multicore")]
    pub cpu_ctrl: CPU_CTRL<'static>,
    /// `FROM_CPU_INTR1` token for `esp_rtos::start_second_core` (`multicore`).
    #[cfg(feature = "multicore")]
    pub intr1: FROM_CPU_INTR1<'static>,
    /// `FROM_CPU_INTR2` token for APP-core `InterruptExecutor<2>` (`multicore`).
    #[cfg(feature = "multicore")]
    pub intr2: FROM_CPU_INTR2<'static>,
    /// Spawner for `FROM_CPU_INTR1 @ Priority2` when `multicore` is not enabled.
    #[cfg(not(feature = "multicore"))]
    pub spawner_high: SendSpawner,
}

/// Alias matching existing chapter `bsp::Io` naming.
pub use RtLabIo as Io;

impl RtLabIo {
    /// Update the loopback PWM duty cycle (`0..=100` percent) on `GPIO2`.
    pub fn set_duty_percent(&mut self, percent: u8) {
        set_pwm_duty(&mut self.pwm, percent);
    }

    /// Capture async calibrated `ADC1` readings in millivolts (`0..=3300` mV) from `GPIO3`.
    pub async fn sample_dma_mv(&mut self, out_mv: &mut [u16]) -> Result<(), AdcError> {
        sample_mv_with(&mut self.adc, &mut self.adc_ch, out_mv).await
    }

    /// Capture `ADC1` samples into `self.dma_buf` and return the averaged reading in millivolts.
    pub async fn sample_dma_burst_avg_mv(&mut self) -> Result<u16, AdcError> {
        sample_burst_avg_mv_with(&mut self.adc, &mut self.adc_ch, self.dma_buf).await
    }

    /// Capture 12-bit (`0..=4095`) scaled `ADC1` counts on `GPIO3`.
    pub async fn sample_dma_raw(&mut self, buf: &mut [u16]) -> Result<(), AdcError> {
        sample_raw_with(&mut self.adc, &mut self.adc_ch, buf).await
    }
}

/// Initialize ESP32-S3 `TIMG1` time driver, `TIMG0` MWDT (8 s), `LEDC` (`GPIO2`),
/// calibrated async `ADC1` (`GPIO3`), USB-Serial-JTAG, LED, button, and optional
/// `trace` / `multicore` handles.
pub fn init_rt_lab() -> RtLabIo {
    let reset_cause = read_and_clear_reset_cause();
    let prev_state_code = read_prev_state_code();

    let p = esp_hal::init(esp_hal::Config::default());

    let timg1 = TimerGroup::new(p.TIMG1);
    esp_rtos::start(timg1.timer0, p.FROM_CPU_INTR0);

    let wdt = init_timg0_wdt(p.TIMG0);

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
    let adc_ch =
        adc_cfg.enable_pin_with_cal::<_, AdcCalCurve<ADC1<'static>>>(p.GPIO3, Attenuation::_11dB);
    let adc = Adc::new(p.ADC1, adc_cfg).into_async();

    let (console_rx, console_tx) = UsbSerialJtag::new(p.USB_DEVICE).into_async().split();

    #[cfg(not(feature = "multicore"))]
    let spawner_high = start_high_executor(p.FROM_CPU_INTR1);

    RtLabIo {
        led: Output::new(p.GPIO4, Level::Low, OutputConfig::default()),
        button: Input::new(p.GPIO0, InputConfig::default().with_pull(Pull::Up)),
        pwm,
        adc,
        adc_ch,
        dma_buf: DMA_BUF.init([0u16; DMA_BUF_LEN]),
        wdt,
        console_rx,
        console_tx,
        reset_cause,
        prev_state_code,
        #[cfg(feature = "trace")]
        d2_policy: Output::new(p.GPIO7, Level::Low, OutputConfig::default()),
        #[cfg(feature = "trace")]
        d3_fast: Output::new(p.GPIO15, Level::Low, OutputConfig::default()),
        #[cfg(feature = "multicore")]
        cpu_ctrl: p.CPU_CTRL,
        #[cfg(feature = "multicore")]
        intr1: p.FROM_CPU_INTR1,
        #[cfg(feature = "multicore")]
        intr2: p.FROM_CPU_INTR2,
        #[cfg(not(feature = "multicore"))]
        spawner_high,
    }
}

/// Alias for [`init_rt_lab`].
pub fn init() -> Io {
    init_rt_lab()
}
