//! Retained crash forensics contracts: magic/CRC32 validation, reset cause tags,
//! and a bounded 16-entry transition ring.

use crc32fast::Hasher;
use heapless::Vec as HVec;

/// 4-byte sentinel identifying a populated retained [`CrashRecord`] (`"FLS2"`).
pub const CRASH_MAGIC: u32 = 0x464C_5332;

/// Retained wire schema version.
pub const CRASH_RECORD_VERSION: u16 = 1;

/// Fixed capacity of the recent statechart transition ring.
pub const TRANSITION_RING_CAP: usize = 16;

/// Maximum UTF-8 panic/fault message bytes retained in RAM across a reboot.
pub const PANIC_MSG_CAP: usize = 96;

/// Exact byte length of an encoded [`CrashRecord`] in retained RAM.
pub const CRASH_WIRE_SIZE: usize = 312;

/// Hardware or firmware reset classification captured on boot.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResetCause {
    /// Reset source could not be determined or was already cleared.
    #[default]
    Unknown = 0,
    /// Cold power-on / POR reset.
    PowerOn = 1,
    /// Deliberate Cortex-M / Xtensa software system reset.
    Software = 2,
    /// Hardware watchdog (RP2350 WDT, STM32 IWDG/WWDG, ESP32-S3 MWDT/RTC WDT) timeout.
    Watchdog = 3,
    /// Brown-out reset.
    BrownOut = 4,
    /// External reset pin (`RUN` / `NRST` / `EN`).
    PinReset = 5,
    /// Firmware panic handler recorded fault evidence before reset.
    Panic = 6,
}

impl ResetCause {
    /// Decode a wire byte into [`ResetCause`], rejecting unknown discriminants.
    pub const fn from_u8(raw: u8) -> Option<Self> {
        match raw {
            0 => Some(Self::Unknown),
            1 => Some(Self::PowerOn),
            2 => Some(Self::Software),
            3 => Some(Self::Watchdog),
            4 => Some(Self::BrownOut),
            5 => Some(Self::PinReset),
            6 => Some(Self::Panic),
            _ => None,
        }
    }

    /// Human-readable reset cause label suitable for logs and telemetry.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown reset",
            Self::PowerOn => "power-on reset",
            Self::Software => "software reset",
            Self::Watchdog => "watchdog timeout reset",
            Self::BrownOut => "brown-out reset",
            Self::PinReset => "external pin reset",
            Self::Panic => "panic reset",
        }
    }
}

/// Compact 12-byte transition record captured inside the retained ring.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TransitionEntry {
    /// Uptime timestamp in milliseconds when the transition ran.
    pub stamp_ms: u32,
    /// Source state identifier.
    pub from_state: u16,
    /// Target state identifier.
    pub to_state: u16,
    /// Dispatching event identifier.
    pub event_id: u16,
    /// Reserved alignment padding (zeroed).
    pub _reserved: u16,
}

/// CRC32-protected retained crash record preserved across warm and watchdog resets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashRecord {
    /// Magic sentinel ([`CRASH_MAGIC`]).
    pub magic: u32,
    /// Wire format version ([`CRASH_RECORD_VERSION`]).
    pub version: u16,
    /// Classified reset cause.
    pub reset_cause: ResetCause,
    /// True if [`Self::record_panic`] captured a panic message before reset.
    pub valid_panic: bool,
    /// Monotonic boot counter observed when this record was written.
    pub boot_count: u32,
    /// Last active supervisor / statechart state code.
    pub state_code: u32,
    /// Next write index inside [`Self::ring`] (`0..TRANSITION_RING_CAP`).
    pub ring_head: u8,
    /// Number of valid entries in [`Self::ring`] (`0..=TRANSITION_RING_CAP`).
    pub ring_len: u8,
    /// Circular buffer of the last 16 state transitions.
    pub ring: [TransitionEntry; TRANSITION_RING_CAP],
    /// Valid byte length inside [`Self::panic_msg`].
    pub panic_len: u16,
    /// UTF-8 panic/fault message buffer.
    pub panic_msg: [u8; PANIC_MSG_CAP],
    /// IEEE CRC32 over bytes `[0..308]` of the wire layout.
    pub crc32: u32,
}

impl Default for CrashRecord {
    fn default() -> Self {
        Self::new(ResetCause::Unknown)
    }
}

impl CrashRecord {
    /// Construct an empty, valid [`CrashRecord`] tagged with `reset_cause`.
    pub fn new(reset_cause: ResetCause) -> Self {
        let mut rec = Self {
            magic: CRASH_MAGIC,
            version: CRASH_RECORD_VERSION,
            reset_cause,
            valid_panic: false,
            boot_count: 0,
            state_code: 0,
            ring_head: 0,
            ring_len: 0,
            ring: [TransitionEntry::default(); TRANSITION_RING_CAP],
            panic_len: 0,
            panic_msg: [0u8; PANIC_MSG_CAP],
            crc32: 0,
        };
        rec.crc32 = rec.compute_crc32();
        rec
    }

    /// Push one state transition into the 16-entry ring, overwriting the oldest entry when full.
    pub fn push_transition(&mut self, entry: TransitionEntry) {
        let idx = usize::from(self.ring_head) % TRANSITION_RING_CAP;
        self.ring[idx] = entry;
        self.ring_head = ((idx + 1) % TRANSITION_RING_CAP) as u8;
        if usize::from(self.ring_len) < TRANSITION_RING_CAP {
            self.ring_len += 1;
        }
        self.crc32 = self.compute_crc32();
    }

    /// Return the retained transition entries in chronological (oldest-to-newest) order.
    pub fn ordered_transitions(&self) -> HVec<TransitionEntry, TRANSITION_RING_CAP> {
        let mut out = HVec::new();
        let len = usize::from(self.ring_len).min(TRANSITION_RING_CAP);
        let head = usize::from(self.ring_head) % TRANSITION_RING_CAP;
        let start = (head + TRANSITION_RING_CAP - len) % TRANSITION_RING_CAP;
        for i in 0..len {
            let _ = out.push(self.ring[(start + i) % TRANSITION_RING_CAP]);
        }
        out
    }

    /// Record a panic message (truncated cleanly on a UTF-8 boundary) and mark [`ResetCause::Panic`].
    pub fn record_panic(&mut self, msg: &str) {
        let bytes = msg.as_bytes();
        let mut end = bytes.len().min(PANIC_MSG_CAP);
        while end > 0 && !msg.is_char_boundary(end) {
            end -= 1;
        }
        self.panic_msg.fill(0);
        self.panic_msg[..end].copy_from_slice(&bytes[..end]);
        self.panic_len = end as u16;
        self.valid_panic = true;
        self.reset_cause = ResetCause::Panic;
        self.crc32 = self.compute_crc32();
    }

    /// Return the retained panic message as UTF-8 (`""` if none or corrupted).
    pub fn panic_str(&self) -> &str {
        let len = usize::from(self.panic_len).min(PANIC_MSG_CAP);
        core::str::from_utf8(&self.panic_msg[..len]).unwrap_or("")
    }

    /// Compute the canonical CRC32 over all header, ring, and panic payload fields.
    pub fn compute_crc32(&self) -> u32 {
        let mut raw = [0u8; CRASH_WIRE_SIZE];
        self.write_body_into(&mut raw);
        let mut h = Hasher::new();
        h.update(&raw[..CRASH_WIRE_SIZE - 4]);
        h.finalize()
    }

    fn write_body_into(&self, out: &mut [u8; CRASH_WIRE_SIZE]) {
        out[0..4].copy_from_slice(&self.magic.to_le_bytes());
        out[4..6].copy_from_slice(&self.version.to_le_bytes());
        out[6] = self.reset_cause as u8;
        out[7] = u8::from(self.valid_panic);
        out[8..12].copy_from_slice(&self.boot_count.to_le_bytes());
        out[12..16].copy_from_slice(&self.state_code.to_le_bytes());
        out[16] = self.ring_head;
        out[17] = self.ring_len;
        out[18..20].copy_from_slice(&self.panic_len.to_le_bytes());

        let mut pos = 20;
        for entry in &self.ring {
            out[pos..pos + 4].copy_from_slice(&entry.stamp_ms.to_le_bytes());
            out[pos + 4..pos + 6].copy_from_slice(&entry.from_state.to_le_bytes());
            out[pos + 6..pos + 8].copy_from_slice(&entry.to_state.to_le_bytes());
            out[pos + 8..pos + 10].copy_from_slice(&entry.event_id.to_le_bytes());
            out[pos + 10..pos + 12].copy_from_slice(&entry._reserved.to_le_bytes());
            pos += 12;
        }
        out[pos..pos + PANIC_MSG_CAP].copy_from_slice(&self.panic_msg);
    }

    /// Encode this record with a fresh CRC32 trailer into a fixed retained RAM byte buffer.
    pub fn encode(&self, out: &mut [u8; CRASH_WIRE_SIZE]) {
        self.write_body_into(out);
        let mut h = Hasher::new();
        h.update(&out[..CRASH_WIRE_SIZE - 4]);
        let crc = h.finalize();
        out[CRASH_WIRE_SIZE - 4..CRASH_WIRE_SIZE].copy_from_slice(&crc.to_le_bytes());
    }

    /// Decode and verify magic, schema version, bounds, UTF-8 validity, and CRC32.
    pub fn decode(bytes: &[u8; CRASH_WIRE_SIZE]) -> Option<Self> {
        let magic = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        if magic != CRASH_MAGIC {
            return None;
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != CRASH_RECORD_VERSION {
            return None;
        }

        let expected_crc = u32::from_le_bytes([
            bytes[CRASH_WIRE_SIZE - 4],
            bytes[CRASH_WIRE_SIZE - 3],
            bytes[CRASH_WIRE_SIZE - 2],
            bytes[CRASH_WIRE_SIZE - 1],
        ]);
        let mut h = Hasher::new();
        h.update(&bytes[..CRASH_WIRE_SIZE - 4]);
        if h.finalize() != expected_crc {
            return None;
        }

        let reset_cause = ResetCause::from_u8(bytes[6])?;
        let valid_panic = match bytes[7] {
            0 => false,
            1 => true,
            _ => return None,
        };
        let boot_count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let state_code = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        let ring_head = bytes[16];
        let ring_len = bytes[17];
        if usize::from(ring_head) >= TRANSITION_RING_CAP
            || usize::from(ring_len) > TRANSITION_RING_CAP
        {
            return None;
        }
        let panic_len = u16::from_le_bytes([bytes[18], bytes[19]]);
        if usize::from(panic_len) > PANIC_MSG_CAP {
            return None;
        }

        let mut ring = [TransitionEntry::default(); TRANSITION_RING_CAP];
        let mut pos = 20;
        for entry in &mut ring {
            *entry = TransitionEntry {
                stamp_ms: u32::from_le_bytes([
                    bytes[pos],
                    bytes[pos + 1],
                    bytes[pos + 2],
                    bytes[pos + 3],
                ]),
                from_state: u16::from_le_bytes([bytes[pos + 4], bytes[pos + 5]]),
                to_state: u16::from_le_bytes([bytes[pos + 6], bytes[pos + 7]]),
                event_id: u16::from_le_bytes([bytes[pos + 8], bytes[pos + 9]]),
                _reserved: u16::from_le_bytes([bytes[pos + 10], bytes[pos + 11]]),
            };
            pos += 12;
        }

        let mut panic_msg = [0u8; PANIC_MSG_CAP];
        panic_msg.copy_from_slice(&bytes[pos..pos + PANIC_MSG_CAP]);
        if core::str::from_utf8(&panic_msg[..usize::from(panic_len)]).is_err() {
            return None;
        }

        Some(Self {
            magic,
            version,
            reset_cause,
            valid_panic,
            boot_count,
            state_code,
            ring_head,
            ring_len,
            ring,
            panic_len,
            panic_msg,
            crc32: expected_crc,
        })
    }

    /// Zero a retained RAM buffer so subsequent boots treat the slot as empty.
    pub fn clear_in(buf: &mut [u8; CRASH_WIRE_SIZE]) {
        buf.fill(0);
    }
}

/// Read and validate a retained RAM slot using volatile byte reads (safe on uninitialized `.uninit` RAM).
///
/// # Safety
/// `slot` must point to a valid, properly aligned `[u8; CRASH_WIRE_SIZE]` static in retained RAM,
/// and no concurrent writer may mutate it during the read.
pub unsafe fn read_volatile_slot(slot: *const [u8; CRASH_WIRE_SIZE]) -> Option<CrashRecord> {
    let mut buf = [0u8; CRASH_WIRE_SIZE];
    let src = slot.cast::<u8>();
    for (i, byte) in buf.iter_mut().enumerate() {
        *byte = core::ptr::read_volatile(src.add(i));
    }
    CrashRecord::decode(&buf)
}

/// Encode and flush a [`CrashRecord`] into retained RAM using volatile byte writes.
///
/// # Safety
/// `slot` must point to a valid, writable `[u8; CRASH_WIRE_SIZE]` static in retained RAM,
/// and caller must guarantee exclusive access (e.g. startup/panic context or critical section).
pub unsafe fn write_volatile_slot(slot: *mut [u8; CRASH_WIRE_SIZE], rec: &CrashRecord) {
    let mut buf = [0u8; CRASH_WIRE_SIZE];
    rec.encode(&mut buf);
    let dst = slot.cast::<u8>();
    for (i, &byte) in buf.iter().enumerate() {
        core::ptr::write_volatile(dst.add(i), byte);
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}

/// Zero a retained RAM slot using volatile writes so the next boot reads `None`.
///
/// # Safety
/// `slot` must point to a valid, writable `[u8; CRASH_WIRE_SIZE]` static in retained RAM,
/// and caller must guarantee exclusive access.
pub unsafe fn clear_volatile_slot(slot: *mut [u8; CRASH_WIRE_SIZE]) {
    let dst = slot.cast::<u8>();
    for i in 0..CRASH_WIRE_SIZE {
        core::ptr::write_volatile(dst.add(i), 0);
    }
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}
