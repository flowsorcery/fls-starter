//! Framed COBS + CRC32 serial link wire codec for board-to-board and host-peer links.

use crc32fast::Hasher;

/// Maximum unframed payload length per link packet.
pub const LINK_MAX_PAYLOAD: usize = 256;

/// Maximum raw packet length (`payload + 4-byte CRC32 trailer`).
pub const LINK_MAX_RAW: usize = LINK_MAX_PAYLOAD + 4;

/// Maximum wire frame length (`COBS(payload + CRC32) + 0x00 delimiter`).
pub const LINK_MAX_WIRE: usize = cobs::max_encoding_length(LINK_MAX_RAW) + 1;

/// Framing or integrity error returned by [`encode_frame`] / [`decode_frame`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    /// Payload exceeds [`LINK_MAX_PAYLOAD`].
    PayloadTooLarge,
    /// Destination buffer is too small for the encoded or decoded output.
    BufferTooSmall,
    /// Frame is shorter than the mandatory 4-byte CRC32 trailer or empty.
    MalformedFrame,
    /// COBS decoding failed.
    BadCobsEncoding,
    /// CRC32 trailer did not match decoded payload bytes.
    CrcMismatch,
}

/// Encode `payload` with a 4-byte little-endian CRC32 trailer, COBS-encode, and append `0x00`.
pub fn encode_frame(payload: &[u8], out: &mut [u8]) -> Result<usize, LinkError> {
    if payload.len() > LINK_MAX_PAYLOAD {
        return Err(LinkError::PayloadTooLarge);
    }

    let mut raw = [0u8; LINK_MAX_RAW];
    let n = payload.len();
    raw[..n].copy_from_slice(payload);

    let mut h = Hasher::new();
    h.update(payload);
    raw[n..n + 4].copy_from_slice(&h.finalize().to_le_bytes());

    let raw_len = n + 4;
    let max_cobs = cobs::max_encoding_length(raw_len);
    if out.len() < max_cobs + 1 {
        return Err(LinkError::BufferTooSmall);
    }

    let enc_len = cobs::try_encode(&raw[..raw_len], out).map_err(|_| LinkError::BufferTooSmall)?;
    if enc_len >= out.len() {
        return Err(LinkError::BufferTooSmall);
    }
    out[enc_len] = 0x00;
    Ok(enc_len + 1)
}

/// Decode one COBS packet (without its trailing `0x00` delimiter) and verify its CRC32 trailer.
pub fn decode_frame(encoded_without_delim: &[u8], out: &mut [u8]) -> Result<usize, LinkError> {
    if encoded_without_delim.is_empty() {
        return Err(LinkError::MalformedFrame);
    }

    let mut raw = [0u8; LINK_MAX_RAW];
    let raw_len = cobs::decode(encoded_without_delim, &mut raw).map_err(|err| match err {
        cobs::DecodeError::TargetBufTooSmall => LinkError::BufferTooSmall,
        _ => LinkError::BadCobsEncoding,
    })?;

    if raw_len < 4 {
        return Err(LinkError::MalformedFrame);
    }

    let payload_len = raw_len - 4;
    if payload_len > out.len() {
        return Err(LinkError::BufferTooSmall);
    }

    let expected_crc = u32::from_le_bytes([
        raw[payload_len],
        raw[payload_len + 1],
        raw[payload_len + 2],
        raw[payload_len + 3],
    ]);
    let mut h = Hasher::new();
    h.update(&raw[..payload_len]);
    if h.finalize() != expected_crc {
        return Err(LinkError::CrcMismatch);
    }

    out[..payload_len].copy_from_slice(&raw[..payload_len]);
    Ok(payload_len)
}
