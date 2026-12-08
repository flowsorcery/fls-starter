//! Raspberry Pi Pico 2 W (RP2350, dual Cortex-M33 + CYW43 WiFi) — `embassy-rp`.
//!
//! Onboard LED is on the WiFi chip (WL_GPIO0) — use an external LED + 330R resistor
//! on GP15 (PIN_25 is CYW43 CS on Pico 2 W).
//! WiFi via CYW43 over PIO (bring up in a dedicated task when needed).
//! Dual core: spawn_core1 available (see the book's Ch 15).

use defmt::info;
use embassy_executor::Spawner;
use embassy_rp::peripherals::USB;
use embassy_rp::usb::{self, Driver};
use embassy_usb::class::cdc_acm::{CdcAcmClass, State as CdcState};
use embassy_usb::{Builder, Config as UsbConfig, UsbDevice};
use static_cell::StaticCell;

use super::{BoardPeripherals, ConsolePort};

embassy_rp::bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => usb::InterruptHandler<USB>;
});

static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
static CDC_STATE: StaticCell<CdcState<'static>> = StaticCell::new();

#[embassy_executor::task]
async fn usb_run_task(mut dev: UsbDevice<'static, Driver<'static, USB>>) {
    dev.run().await;
}

// External LED pin (Appendix A.3: GP15; onboard LED is on the CYW43 WiFi chip).
pub const LED_PIN: u8 = 15;
// External tactile button pin (GP14, other leg to GND; internal pull-up).
pub const BUTTON_PIN: u8 = 14;

pub async fn init(spawner: Spawner) -> BoardPeripherals {
    let p = embassy_rp::init(Default::default());
    info!("[bsp] Pico 2 W (RP2350) initialized");

    let driver = Driver::new(p.USB, Irqs);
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

    let led_pin = match LED_PIN {
        15 => embassy_rp::Peri::from(p.PIN_15),
        _ => panic!("unsupported LED pin"),
    };

    let button = match BUTTON_PIN {
        14 => embassy_rp::gpio::Input::new(p.PIN_14, embassy_rp::gpio::Pull::Up),
        _ => panic!("unsupported button pin"),
    };

    BoardPeripherals {
        led: embassy_rp::gpio::Output::new(led_pin, embassy_rp::gpio::Level::Low),
        button,
        console: ConsolePort::new_cdc(cdc_tx, cdc_rx, cdc_ctrl),
    }
}
