//! Volume 2 framed async UART board-to-board / host-peer link profile for Pico 2 W (`UART0`: `GP0` TX, `GP1` RX).

use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::uart::{BufferedUart, BufferedUartRx, BufferedUartTx, Config as UartConfig};
use static_cell::StaticCell;

use super::Uart0Irqs;
use crate::link::LinkChannel;

/// Default serial link baud rate (`115200` bps 8N1).
pub const LINK_BAUD: u32 = 115_200;

/// Status LED GPIO output type (`GP15`).
pub type LedOutput = Output<'static>;

/// Tactile button GPIO input type (`GP14`, active-low with pull-up).
pub type ButtonInput = Input<'static>;

/// Framed COBS + CRC32 UART channel for Pico 2 W (`UART0` ring-buffered).
pub type BoardLink = LinkChannel<BufferedUartTx, BufferedUartRx>;

static TX_BUF: StaticCell<[u8; 256]> = StaticCell::new();
static RX_BUF: StaticCell<[u8; 256]> = StaticCell::new();

/// Peripherals initialized for Chapter 9 (`09-field-protocols`).
pub struct LinkIo {
    /// Status LED (`GP15`).
    pub led: LedOutput,
    /// Active-low tactile button (`GP14`).
    pub button: ButtonInput,
    /// Framed COBS + CRC32 async `UART0` link (`GP0` TX, `GP1` RX).
    pub link: BoardLink,
}

/// Alias matching chapter `bsp::Io` naming.
pub use LinkIo as Io;

/// Initialize RP2350 `UART0` (`GP0`/`GP1` @ 115200 bps) with ring-buffered COBS framing.
pub fn init_link() -> LinkIo {
    let p = embassy_rp::init(Default::default());

    let mut cfg = UartConfig::default();
    cfg.baudrate = LINK_BAUD;
    let tx_buf = TX_BUF.init([0u8; 256]);
    let rx_buf = RX_BUF.init([0u8; 256]);
    let uart = BufferedUart::new(p.UART0, p.PIN_0, p.PIN_1, Uart0Irqs, tx_buf, rx_buf, cfg);
    let (tx, rx) = uart.split();

    LinkIo {
        led: Output::new(p.PIN_15, Level::Low),
        button: Input::new(p.PIN_14, Pull::Up),
        link: LinkChannel::new(tx, rx),
    }
}

/// Alias for [`init_link`].
pub fn init() -> Io {
    init_link()
}
