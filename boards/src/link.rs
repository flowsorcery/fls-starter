//! Volume 2 framed async UART board-to-board and host-peer link profile.

use embedded_io_async::{Read, Write};
pub use fls_board_contracts::link::{
    decode_frame, encode_frame, LinkError, LINK_MAX_PAYLOAD, LINK_MAX_RAW, LINK_MAX_WIRE,
};

pub use crate::active_link::*;

/// Framed COBS + CRC32 async serial link over split UART TX/RX streams.
pub struct LinkChannel<TX, RX> {
    tx: TX,
    rx: RX,
    rx_buf: [u8; LINK_MAX_WIRE],
    rx_len: usize,
}

impl<TX, RX> LinkChannel<TX, RX>
where
    TX: Write,
    RX: Read,
{
    /// Wrap board UART TX and RX halves into a framed COBS + CRC32 channel.
    pub fn new(tx: TX, rx: RX) -> Self {
        Self {
            tx,
            rx,
            rx_buf: [0u8; LINK_MAX_WIRE],
            rx_len: 0,
        }
    }

    /// Encode `payload` as COBS + CRC32 + `0x00` delimiter and write all bytes to UART TX.
    pub async fn send_frame(&mut self, payload: &[u8]) -> Result<usize, LinkError> {
        let mut wire = [0u8; LINK_MAX_WIRE];
        let n = encode_frame(payload, &mut wire)?;
        self.tx
            .write_all(&wire[..n])
            .await
            .map_err(|_| LinkError::MalformedFrame)?;
        let _ = self.tx.flush().await;
        Ok(n)
    }

    /// Read bytes from UART RX until a `0x00` COBS delimiter, verify CRC32, and write payload to `out`.
    pub async fn recv_frame(&mut self, out: &mut [u8]) -> Result<usize, LinkError> {
        let mut byte = [0u8; 1];
        loop {
            let n = self
                .rx
                .read(&mut byte)
                .await
                .map_err(|_| LinkError::MalformedFrame)?;
            if n == 0 {
                continue;
            }
            if byte[0] == 0x00 {
                if self.rx_len == 0 {
                    continue;
                }
                let res = decode_frame(&self.rx_buf[..self.rx_len], out);
                self.rx_len = 0;
                return res;
            }
            if self.rx_len >= self.rx_buf.len() {
                self.rx_len = 0;
                return Err(LinkError::BufferTooSmall);
            }
            self.rx_buf[self.rx_len] = byte[0];
            self.rx_len += 1;
        }
    }

    /// Release the underlying TX and RX UART halves.
    pub fn split(self) -> (TX, RX) {
        (self.tx, self.rx)
    }
}
