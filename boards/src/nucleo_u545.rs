//! Nucleo-U545RE (STM32U545RE, Cortex-M33) — `embassy-stm32`.
//!
//! User LED on PA5; user button on PC13 (blue B1).
//! Native USB DRD FS (`peripherals::USB`) on PA11/PA12. Ultra-low-power STOP modes available.

use defmt::info;
use embassy_executor::Spawner;
use embassy_stm32::peripherals::USB;
use embassy_stm32::rcc::mux::Iclksel;
use embassy_stm32::usb::{self, Driver};
use embassy_usb::class::cdc_acm::{CdcAcmClass, State as CdcState};
use embassy_usb::{Builder, Config as UsbConfig, UsbDevice};
use static_cell::StaticCell;

use super::{BoardPeripherals, ConsolePort};

embassy_stm32::bind_interrupts!(struct Irqs {
    EXTI13 => embassy_stm32::exti::InterruptHandler<embassy_stm32::interrupt::typelevel::EXTI13>;
    USB => usb::InterruptHandler<USB>;
});

static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
static CDC_STATE: StaticCell<CdcState<'static>> = StaticCell::new();

#[embassy_executor::task]
async fn usb_run_task(mut dev: UsbDevice<'static, Driver<'static, USB>>) {
    dev.run().await;
}

pub async fn init(spawner: Spawner) -> BoardPeripherals {
    let mut cfg = embassy_stm32::Config::default();
    cfg.rcc.mux.iclksel = Iclksel::HSI48;
    let p = embassy_stm32::init(cfg);
    info!("[bsp] NUCLEO-U545RE initialized");

    let driver = Driver::new(p.USB, Irqs, p.PA12, p.PA11);
    let mut usb_cfg = UsbConfig::new(0xc0de, 0xcafe);
    usb_cfg.manufacturer = Some("FlowSorcery");
    usb_cfg.product = Some("fls-starter");
    usb_cfg.serial_number = Some(env!("CARGO_PKG_VERSION"));

    let mut builder = Builder::new(
        driver,
        usb_cfg,
        CONFIG_DESC.init([0; 256]),
        BOS_DESC.init([0; 256]),
        &mut [],
        CONTROL_BUF.init([0; 64]),
    );
    let cdc = CdcAcmClass::new(&mut builder, CDC_STATE.init(CdcState::new()), 64);
    let (cdc_tx, cdc_rx, cdc_ctrl) = cdc.split_with_control();
    let usb_dev = builder.build();
    spawner.spawn(usb_run_task(usb_dev).expect("spawn usb_run_task"));

    use embassy_stm32::gpio::{Level, Output, Speed};

    // With X-NUCLEO-67W61M1 (`--features wifi`), PA5 is SPI1 SCK (the shield
    // covers LD2 anyway), so status LED moves to PB0. Without `wifi`, use LD2.
    #[cfg(feature = "wifi")]
    let led = {
        let _ = core::marker::PhantomData::<w61::spisync::Header>;
        info!("[bsp] X-NUCLEO-67W61M1 wifi enabled (PA5 yielded to SPI1 SCK)");
        Output::new(p.PB0, Level::Low, Speed::Low)
    };
    #[cfg(not(feature = "wifi"))]
    let led = Output::new(p.PA5, Level::Low, Speed::Low);

    // User button B1 on PC13 (blue), active low.
    let button =
        embassy_stm32::exti::ExtiInput::new(p.PC13, p.EXTI13, embassy_stm32::gpio::Pull::Up, Irqs);

    BoardPeripherals {
        led,
        button,
        console: ConsolePort::new_cdc(cdc_tx, cdc_rx, cdc_ctrl),
    }
}
