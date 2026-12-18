//! Volume 2 framed async UART board-to-board / host-peer link profile for Nucleo-U545RE (`USART1`: `PA9` TX, `PA10` RX).

use embassy_stm32::exti::ExtiInput;
use embassy_stm32::gpio::{Level, Output, Pull, Speed};
use embassy_stm32::mode::Async;
use embassy_stm32::usart::{BufferedUart, BufferedUartRx, BufferedUartTx, Config as UartConfig};
use static_cell::StaticCell;

use super::{board_config, Exti13Irqs, LinkUsartIrqs};
use crate::link::LinkChannel;

/// Default serial link baud rate (`115200` bps 8N1).
pub const LINK_BAUD: u32 = 115_200;

/// Status LED GPIO output type (`PA5` / `LD2`; yields to `PB0` under `nucleo-wifi`).
pub type LedOutput = Output<'static>;

/// User button `B1` EXTI input type (`PC13` / `EXTI13`).
pub type ButtonInput = ExtiInput<'static, Async>;

/// Framed COBS + CRC32 UART channel for Nucleo-U545RE (`USART1` ring-buffered).
pub type BoardLink = LinkChannel<BufferedUartTx<'static>, BufferedUartRx<'static>>;

static TX_BUF: StaticCell<[u8; 256]> = StaticCell::new();
static RX_BUF: StaticCell<[u8; 256]> = StaticCell::new();

/// Peripherals initialized for Chapter 9 (`09-field-protocols`).
pub struct LinkIo {
    /// Status LED (`PA5`, or `PB0` when `nucleo-wifi` is active).
    pub led: LedOutput,
    /// User button `B1` (`PC13` / `EXTI13`).
    pub button: ButtonInput,
    /// Framed COBS + CRC32 async `USART1` link (`PA9` TX, `PA10` RX).
    pub link: BoardLink,
}

/// Alias matching chapter `bsp::Io` naming.
pub use LinkIo as Io;

/// Initialize Nucleo-U545RE `USART1` (`PA9` TX, `PA10` RX @ 115200 bps) with ring-buffered COBS framing.
pub fn init_link() -> LinkIo {
    let p = embassy_stm32::init(board_config());

    let mut cfg = UartConfig::default();
    cfg.baudrate = LINK_BAUD;
    let tx_buf = TX_BUF.init([0u8; 256]);
    let rx_buf = RX_BUF.init([0u8; 256]);
    let uart = BufferedUart::new(p.USART1, p.PA10, p.PA9, tx_buf, rx_buf, LinkUsartIrqs, cfg)
        .expect("configure nucleo USART1 link");
    let (tx, rx) = uart.split();

    #[cfg(feature = "nucleo-wifi")]
    let led = Output::new(p.PB0, Level::Low, Speed::Low);
    #[cfg(not(feature = "nucleo-wifi"))]
    let led = Output::new(p.PA5, Level::Low, Speed::Low);

    LinkIo {
        led,
        button: ExtiInput::new(p.PC13, p.EXTI13, Pull::Up, Exti13Irqs),
        link: LinkChannel::new(tx, rx),
    }
}

/// Alias for [`init_link`].
pub fn init() -> Io {
    init_link()
}
