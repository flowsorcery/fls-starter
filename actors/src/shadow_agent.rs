//! Device Shadows and Offline-First Convergence — Pure Layer 4 Domain.
//!
//! Host-testable, `#![no_std]` zero-heap domain logic with zero raw pins:
//! - Compiled static `statig` statechart (`smc/shadow.smc` -> `smc/shadow.smct`)
//! - `ShadowReconciler` + CRC32-protected `ShadowStateRecord` and `RefusedMemo`
//!   breaking retained MQTT bad-revision loops across reconnects and reboots
//! - `CommandDedupRing<16>` enforcing at-most-once command execution
//! - `OfflineRing<16>` FIFO store-and-forward ring with counted oldest-item eviction
//! - Stack-only `LwtSpec` + `ShadowTopics` for real MQTT v5 LWT + retained birth
//! - Compact JSON & bench-token parsers/formatters for USB CLI and MQTT payloads

use core::fmt::{self, Write as _};

use crc32fast::Hasher;
use heapless::{String as HString, Vec as HVec};

use crate::shadow::{self, HsmEvent, HsmRuntime};

/// `sequential-storage` KV key for persisted [`ShadowStateRecord`].
pub const KV_KEY_SHADOW_STATE: u8 = 20;
/// `sequential-storage` KV key for persisted [`RefusedMemo`].
pub const KV_KEY_SHADOW_REFUSED: u8 = 21;

/// Minimum allowed temperature setpoint (5.000 °C in millidegrees Celsius).
pub const MIN_SETPOINT_MC: i32 = 5_000;
/// Maximum allowed temperature setpoint (60.000 °C in millidegrees Celsius).
pub const MAX_SETPOINT_MC: i32 = 60_000;
/// Minimum allowed telemetry sample cadence (250 ms).
pub const MIN_CADENCE_MS: u32 = 250;
/// Maximum allowed telemetry sample cadence (60 s).
pub const MAX_CADENCE_MS: u32 = 60_000;

/// Factory default setpoint (22.000 °C).
pub const DEFAULT_SETPOINT_MC: i32 = 22_000;
/// Factory default sample cadence (2000 ms).
pub const DEFAULT_CADENCE_MS: u32 = 2_000;
/// Default simulated/initial temperature (22.400 °C).
pub const DEFAULT_TEMP_MC: i32 = 22_400;
/// Default battery/rail health reading (3300 mV).
pub const DEFAULT_BATTERY_MV: u16 = 3_300;

/// Default capacity of [`OfflineRing`].
pub const OFFLINE_RING_CAP: usize = 16;
/// Default capacity of [`CommandDedupRing`].
pub const CMD_DEDUP_CAP: usize = 16;

struct SliceWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> SliceWriter<'a> {
    fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn len(&self) -> usize {
        self.pos
    }
}

impl fmt::Write for SliceWriter<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let bytes = s.as_bytes();
        let avail = self.buf.len().saturating_sub(self.pos);
        let n = bytes.len().min(avail);
        self.buf[self.pos..self.pos + n].copy_from_slice(&bytes[..n]);
        self.pos += n;
        Ok(())
    }
}

/// Desired/reported operational configuration section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigSection {
    pub setpoint_mc: i32,
    pub cadence_ms: u32,
}

impl ConfigSection {
    pub fn validate(&self) -> Result<(), RefuseReason> {
        if !(MIN_SETPOINT_MC..=MAX_SETPOINT_MC).contains(&self.setpoint_mc) {
            return Err(RefuseReason::SetpointOutOfRange);
        }
        if !(MIN_CADENCE_MS..=MAX_CADENCE_MS).contains(&self.cadence_ms) {
            return Err(RefuseReason::CadenceOutOfRange);
        }
        Ok(())
    }
}

/// Policy revision metadata section inside [`ShadowDocument`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolicySection {
    pub desired_revn: u32,
    pub active_revn: u32,
}

/// Live device health section reported in [`ShadowDocument`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HealthSection {
    pub temp_mc: i32,
    pub battery_mv: u16,
    pub boot_count: u32,
    pub ring_depth: u8,
}

/// Complete reported device shadow document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowDocument {
    pub revn: u32,
    pub config: ConfigSection,
    pub policy: PolicySection,
    pub health: HealthSection,
}

impl ShadowDocument {
    pub const fn initial(boot_count: u32) -> Self {
        Self {
            revn: 0,
            config: ConfigSection {
                setpoint_mc: DEFAULT_SETPOINT_MC,
                cadence_ms: DEFAULT_CADENCE_MS,
            },
            policy: PolicySection {
                desired_revn: 1,
                active_revn: 1,
            },
            health: HealthSection {
                temp_mc: DEFAULT_TEMP_MC,
                battery_mv: DEFAULT_BATTERY_MV,
                boot_count,
                ring_depth: 0,
            },
        }
    }

    /// Formats the reported shadow document as compact JSON into a stack buffer (zero heap).
    pub fn format_reported_json(&self, out: &mut [u8; 384]) -> usize {
        self.format_reported_json_with_refused(None, out)
    }

    /// Formats the reported shadow document, optionally appending `"refused_revn"` when set.
    pub fn format_reported_json_with_refused(
        &self,
        refused: Option<RefusedMemo>,
        out: &mut [u8; 384],
    ) -> usize {
        let mut w = SliceWriter::new(out);
        let _ = write!(
            w,
            "{{\"revn\":{},\"config\":{{\"setpoint_mc\":{},\"cadence_ms\":{}}},\"policy\":{{\"desired_revn\":{},\"active_revn\":{}}},\"health\":{{\"temp_mc\":{},\"battery_mv\":{},\"boot_count\":{},\"ring_depth\":{}}}",
            self.revn,
            self.config.setpoint_mc,
            self.config.cadence_ms,
            self.policy.desired_revn,
            self.policy.active_revn,
            self.health.temp_mc,
            self.health.battery_mv,
            self.health.boot_count,
            self.health.ring_depth,
        );
        if let Some(memo) = refused {
            let _ = write!(
                w,
                ",\"refused\":{{\"revn\":{},\"reason\":{}}}",
                memo.revn, memo.reason_code
            );
        }
        let _ = w.write_str("}");
        w.len()
    }
}

/// Incoming desired shadow update parsed from MQTT JSON or USB bench tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesiredShadow {
    pub revn: u32,
    pub setpoint_mc: i32,
    pub cadence_ms: u32,
    pub policy_revn: Option<u32>,
}

impl DesiredShadow {
    pub fn validate(&self) -> Result<(), RefuseReason> {
        if self.revn == 0 {
            return Err(RefuseReason::InvalidRevision);
        }
        ConfigSection {
            setpoint_mc: self.setpoint_mc,
            cadence_ms: self.cadence_ms,
        }
        .validate()
    }
}

/// Payload parse errors for MQTT desired shadow and command topics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    InvalidUtf8,
    Empty,
    Malformed,
    MissingField,
    InvalidNumber,
}

fn find_json_value<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let bytes = json.as_bytes();
    let kbytes = key.as_bytes();
    let mut i = 0usize;
    while i + kbytes.len() + 2 <= bytes.len() {
        if bytes[i] == b'"'
            && bytes[i + 1..].starts_with(kbytes)
            && bytes[i + 1 + kbytes.len()] == b'"'
        {
            let mut j = i + 2 + kbytes.len();
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b':' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= bytes.len() {
                    return None;
                }
                if bytes[j] == b'"' {
                    let start = j + 1;
                    let mut end = start;
                    while end < bytes.len() && bytes[end] != b'"' {
                        end += 1;
                    }
                    if end < bytes.len() {
                        return Some(&json[start..end]);
                    }
                    return None;
                }
                let start = j;
                let mut end = start;
                while end < bytes.len()
                    && !matches!(
                        bytes[end],
                        b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n'
                    )
                {
                    end += 1;
                }
                return Some(&json[start..end]);
            }
        }
        i += 1;
    }
    None
}

/// Parses either compact JSON (`{"revn":2,"setpoint_mc":24000,"cadence_ms":1000}`)
/// or space-separated bench tokens (`2 24000 1000 [policy_revn]`).
pub fn parse_desired_payload(raw: &[u8]) -> Result<DesiredShadow, ParseError> {
    let text = core::str::from_utf8(raw).map_err(|_| ParseError::InvalidUtf8)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ParseError::Empty);
    }

    if trimmed.starts_with('{') {
        if !trimmed.ends_with('}') {
            return Err(ParseError::Malformed);
        }
        let revn = find_json_value(trimmed, "revn")
            .ok_or(ParseError::MissingField)?
            .parse::<u32>()
            .map_err(|_| ParseError::InvalidNumber)?;
        let setpoint_mc = find_json_value(trimmed, "setpoint_mc")
            .ok_or(ParseError::MissingField)?
            .parse::<i32>()
            .map_err(|_| ParseError::InvalidNumber)?;
        let cadence_ms = find_json_value(trimmed, "cadence_ms")
            .ok_or(ParseError::MissingField)?
            .parse::<u32>()
            .map_err(|_| ParseError::InvalidNumber)?;
        let policy_revn = match find_json_value(trimmed, "policy_revn")
            .or_else(|| find_json_value(trimmed, "desired_revn"))
        {
            Some(v) => Some(v.parse::<u32>().map_err(|_| ParseError::InvalidNumber)?),
            None => None,
        };
        return Ok(DesiredShadow {
            revn,
            setpoint_mc,
            cadence_ms,
            policy_revn,
        });
    }

    let mut parts = trimmed.split_ascii_whitespace();
    let revn = parts
        .next()
        .ok_or(ParseError::MissingField)?
        .parse::<u32>()
        .map_err(|_| ParseError::InvalidNumber)?;
    let setpoint_mc = parts
        .next()
        .ok_or(ParseError::MissingField)?
        .parse::<i32>()
        .map_err(|_| ParseError::InvalidNumber)?;
    let cadence_ms = parts
        .next()
        .ok_or(ParseError::MissingField)?
        .parse::<u32>()
        .map_err(|_| ParseError::InvalidNumber)?;
    let policy_revn = match parts.next() {
        Some(tok) => Some(tok.parse::<u32>().map_err(|_| ParseError::InvalidNumber)?),
        None => None,
    };
    if parts.next().is_some() {
        return Err(ParseError::Malformed);
    }

    Ok(DesiredShadow {
        revn,
        setpoint_mc,
        cadence_ms,
        policy_revn,
    })
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut h = Hasher::new();
    h.update(bytes);
    h.finalize()
}

/// CRC32-protected KV record persisting converged shadow configuration across reboots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowStateRecord {
    pub revn: u32,
    pub setpoint_mc: i32,
    pub cadence_ms: u32,
    pub active_revn: u32,
}

impl ShadowStateRecord {
    pub const SCHEMA_VERSION: u16 = 1;
    pub const WIRE_LEN: usize = 24;

    pub fn encode(&self) -> [u8; Self::WIRE_LEN] {
        let mut out = [0u8; Self::WIRE_LEN];
        out[0..2].copy_from_slice(&Self::SCHEMA_VERSION.to_le_bytes());
        out[2..4].copy_from_slice(&0u16.to_le_bytes());
        out[4..8].copy_from_slice(&self.revn.to_le_bytes());
        out[8..12].copy_from_slice(&self.setpoint_mc.to_le_bytes());
        out[12..16].copy_from_slice(&self.cadence_ms.to_le_bytes());
        out[16..20].copy_from_slice(&self.active_revn.to_le_bytes());
        let sum = crc32(&out[..20]);
        out[20..24].copy_from_slice(&sum.to_le_bytes());
        out
    }

    pub fn decode(raw: &[u8]) -> Option<Self> {
        if raw.len() != Self::WIRE_LEN {
            return None;
        }
        let version = u16::from_le_bytes([raw[0], raw[1]]);
        let reserved = u16::from_le_bytes([raw[2], raw[3]]);
        if version != Self::SCHEMA_VERSION || reserved != 0 {
            return None;
        }
        let expected = u32::from_le_bytes([raw[20], raw[21], raw[22], raw[23]]);
        if crc32(&raw[..20]) != expected {
            return None;
        }
        let revn = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
        let setpoint_mc = i32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]);
        let cadence_ms = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]);
        let active_revn = u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]);
        ConfigSection {
            setpoint_mc,
            cadence_ms,
        }
        .validate()
        .ok()?;
        Some(Self {
            revn,
            setpoint_mc,
            cadence_ms,
            active_revn,
        })
    }
}

/// CRC32-protected KV record remembering a rejected desired revision to break MQTT loops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefusedMemo {
    pub revn: u32,
    pub reason_code: u16,
}

impl RefusedMemo {
    pub const SCHEMA_VERSION: u16 = 1;
    pub const WIRE_LEN: usize = 16;

    pub fn encode(&self) -> [u8; Self::WIRE_LEN] {
        let mut out = [0u8; Self::WIRE_LEN];
        out[0..2].copy_from_slice(&Self::SCHEMA_VERSION.to_le_bytes());
        out[2..4].copy_from_slice(&self.reason_code.to_le_bytes());
        out[4..8].copy_from_slice(&self.revn.to_le_bytes());
        out[8..12].copy_from_slice(&0u32.to_le_bytes());
        let sum = crc32(&out[..12]);
        out[12..16].copy_from_slice(&sum.to_le_bytes());
        out
    }

    pub fn decode(raw: &[u8]) -> Option<Self> {
        if raw.len() != Self::WIRE_LEN {
            return None;
        }
        let version = u16::from_le_bytes([raw[0], raw[1]]);
        let reason_code = u16::from_le_bytes([raw[2], raw[3]]);
        let revn = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
        let reserved = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]);
        if version != Self::SCHEMA_VERSION || reserved != 0 || revn == 0 {
            return None;
        }
        let expected = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]);
        if crc32(&raw[..12]) != expected {
            return None;
        }
        Some(Self { revn, reason_code })
    }
}

/// Why a desired shadow delta was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub enum RefuseReason {
    SetpointOutOfRange = 1,
    CadenceOutOfRange = 2,
    InvalidRevision = 3,
}

impl RefuseReason {
    pub const fn code(self) -> u16 {
        self as u16
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SetpointOutOfRange => "setpoint_range",
            Self::CadenceOutOfRange => "cadence_range",
            Self::InvalidRevision => "invalid_revn",
        }
    }
}

/// Result of reconciling a desired shadow document against reported state and [`RefusedMemo`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconcileOutcome {
    AlreadyConverged,
    AlreadyRefused(u32),
    Applied(u32),
    Refused { revn: u32, reason: RefuseReason },
}

/// Pure Layer 4 shadow reconciler with monotonic revision checks and persistent refusal memory.
pub struct ShadowReconciler {
    reported: ShadowDocument,
    refused_memo: Option<RefusedMemo>,
    converged_count: u32,
    refused_count: u32,
}

impl ShadowReconciler {
    pub const fn new(initial: ShadowDocument) -> Self {
        Self {
            reported: initial,
            refused_memo: None,
            converged_count: 0,
            refused_count: 0,
        }
    }

    pub fn from_persisted(
        state: Option<ShadowStateRecord>,
        refused: Option<RefusedMemo>,
        boot_count: u32,
    ) -> Self {
        let mut doc = ShadowDocument::initial(boot_count);
        if let Some(s) = state {
            doc.revn = s.revn;
            doc.config.setpoint_mc = s.setpoint_mc;
            doc.config.cadence_ms = s.cadence_ms;
            doc.policy.desired_revn = s.active_revn;
            doc.policy.active_revn = s.active_revn;
        }
        Self {
            reported: doc,
            refused_memo: refused,
            converged_count: 0,
            refused_count: 0,
        }
    }

    /// Returns `true` when `desired` represents an unrefused, non-stale delta that needs
    /// validation/apply (drives the `has_delta` guard in `smc/shadow.smc`).
    pub fn has_actionable_delta(&self, desired: &DesiredShadow) -> bool {
        if self.refused_memo.is_some_and(|m| m.revn == desired.revn) {
            return false;
        }
        if desired.revn < self.reported.revn {
            return false;
        }
        if desired.revn == self.reported.revn && self.fields_match(desired) {
            return false;
        }
        true
    }

    fn fields_match(&self, desired: &DesiredShadow) -> bool {
        self.reported.config.setpoint_mc == desired.setpoint_mc
            && self.reported.config.cadence_ms == desired.cadence_ms
            && desired
                .policy_revn
                .is_none_or(|p| p == self.reported.policy.active_revn)
    }

    pub fn reconcile(&mut self, desired: &DesiredShadow) -> ReconcileOutcome {
        if self.refused_memo.is_some_and(|m| m.revn == desired.revn) {
            return ReconcileOutcome::AlreadyRefused(desired.revn);
        }
        if desired.revn < self.reported.revn {
            return ReconcileOutcome::AlreadyConverged;
        }
        if desired.revn == self.reported.revn && self.fields_match(desired) {
            return ReconcileOutcome::AlreadyConverged;
        }

        if let Err(reason) = desired.validate() {
            if desired.revn > 0 {
                self.refused_memo = Some(RefusedMemo {
                    revn: desired.revn,
                    reason_code: reason.code(),
                });
            }
            self.refused_count = self.refused_count.saturating_add(1);
            return ReconcileOutcome::Refused {
                revn: desired.revn,
                reason,
            };
        }

        self.reported.revn = desired.revn;
        self.reported.config.setpoint_mc = desired.setpoint_mc;
        self.reported.config.cadence_ms = desired.cadence_ms;
        if let Some(policy_revn) = desired.policy_revn {
            self.reported.policy.desired_revn = policy_revn;
            self.reported.policy.active_revn = policy_revn;
        }
        if self.refused_memo.is_some_and(|m| m.revn <= desired.revn) {
            self.refused_memo = None;
        }
        self.converged_count = self.converged_count.saturating_add(1);
        ReconcileOutcome::Applied(desired.revn)
    }

    pub fn reported(&self) -> &ShadowDocument {
        &self.reported
    }

    pub fn reported_mut(&mut self) -> &mut ShadowDocument {
        &mut self.reported
    }

    pub fn refused_memo(&self) -> Option<RefusedMemo> {
        self.refused_memo
    }

    pub fn set_refused_memo(&mut self, memo: Option<RefusedMemo>) {
        self.refused_memo = memo;
    }

    pub fn clear_refused_memo(&mut self) {
        self.refused_memo = None;
    }

    pub fn converged_count(&self) -> u32 {
        self.converged_count
    }

    pub fn refused_count(&self) -> u32 {
        self.refused_count
    }

    pub fn to_state_record(&self) -> ShadowStateRecord {
        ShadowStateRecord {
            revn: self.reported.revn,
            setpoint_mc: self.reported.config.setpoint_mc,
            cadence_ms: self.reported.config.cadence_ms,
            active_revn: self.reported.policy.active_revn,
        }
    }
}

/// Idempotent device command operations accepted on `/cmd` and USB `cmd <id> <op>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceCmd {
    Ping,
    ResetRing,
    Bump,
}

impl DeviceCmd {
    pub fn parse_name(s: &str) -> Option<Self> {
        match s {
            "ping" => Some(Self::Ping),
            "reset-ring" | "reset_ring" => Some(Self::ResetRing),
            "bump" => Some(Self::Bump),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ping => "ping",
            Self::ResetRing => "reset-ring",
            Self::Bump => "bump",
        }
    }
}

/// Outcome of executing an idempotent command through [`CommandDedupRing`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmdOutcome {
    Applied,
    AlreadyApplied,
}

impl CmdOutcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::AlreadyApplied => "already_applied",
        }
    }
}

/// Fixed-capacity ring remembering recently executed `cmd_id` values for at-most-once delivery.
pub struct CommandDedupRing<const N: usize = CMD_DEDUP_CAP> {
    slots: [Option<u64>; N],
    next_slot: usize,
    applied_count: u32,
    dedup_hits: u32,
}

impl<const N: usize> Default for CommandDedupRing<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> CommandDedupRing<N> {
    pub const fn new() -> Self {
        Self {
            slots: [None; N],
            next_slot: 0,
            applied_count: 0,
            dedup_hits: 0,
        }
    }

    pub fn contains(&self, cmd_id: u64) -> bool {
        self.slots.contains(&Some(cmd_id))
    }

    pub fn execute(&mut self, cmd_id: u64, _op: DeviceCmd) -> CmdOutcome {
        if self.contains(cmd_id) {
            self.dedup_hits = self.dedup_hits.saturating_add(1);
            return CmdOutcome::AlreadyApplied;
        }
        if N > 0 {
            self.slots[self.next_slot] = Some(cmd_id);
            self.next_slot = (self.next_slot + 1) % N;
        }
        self.applied_count = self.applied_count.saturating_add(1);
        CmdOutcome::Applied
    }

    pub fn applied_count(&self) -> u32 {
        self.applied_count
    }

    pub fn dedup_hits(&self) -> u32 {
        self.dedup_hits
    }
}

/// Parses an incoming `/cmd` payload in compact JSON (`{"cmd_id":42,"op":"ping"}`)
/// or space-separated bench form (`42 ping`).
pub fn parse_cmd_payload(raw: &[u8]) -> Result<(u64, DeviceCmd), ParseError> {
    let text = core::str::from_utf8(raw).map_err(|_| ParseError::InvalidUtf8)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ParseError::Empty);
    }

    if trimmed.starts_with('{') {
        if !trimmed.ends_with('}') {
            return Err(ParseError::Malformed);
        }
        let cmd_id = find_json_value(trimmed, "cmd_id")
            .or_else(|| find_json_value(trimmed, "id"))
            .ok_or(ParseError::MissingField)?
            .parse::<u64>()
            .map_err(|_| ParseError::InvalidNumber)?;
        let op_str = find_json_value(trimmed, "op").ok_or(ParseError::MissingField)?;
        let op = DeviceCmd::parse_name(op_str).ok_or(ParseError::Malformed)?;
        return Ok((cmd_id, op));
    }

    let mut parts = trimmed.split_ascii_whitespace();
    let cmd_id = parts
        .next()
        .ok_or(ParseError::MissingField)?
        .parse::<u64>()
        .map_err(|_| ParseError::InvalidNumber)?;
    let op_str = parts.next().ok_or(ParseError::MissingField)?;
    if parts.next().is_some() {
        return Err(ParseError::Malformed);
    }
    let op = DeviceCmd::parse_name(op_str).ok_or(ParseError::Malformed)?;
    Ok((cmd_id, op))
}

/// Formats a `/cmd/ack` JSON document into a fixed stack buffer (zero heap).
pub fn format_cmd_ack_json(
    uid: &str,
    cmd_id: u64,
    op: DeviceCmd,
    outcome: CmdOutcome,
    out: &mut [u8; 160],
) -> usize {
    let mut w = SliceWriter::new(out);
    let _ = write!(
        w,
        "{{\"uid\":\"{}\",\"cmd_id\":{},\"op\":\"{}\",\"outcome\":\"{}\"}}",
        uid,
        cmd_id,
        op.as_str(),
        outcome.as_str()
    );
    w.len()
}

/// One telemetry sample buffered during offline periods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferedSample {
    pub seq: u32,
    pub temp_mc: i32,
    pub uptime_s: u32,
}

/// Bounded FIFO store-and-forward ring that drops oldest entries with a counter when full.
pub struct OfflineRing<const N: usize = OFFLINE_RING_CAP> {
    slots: [BufferedSample; N],
    head: usize,
    len: usize,
    evicted: u32,
}

impl<const N: usize> Default for OfflineRing<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> OfflineRing<N> {
    pub const fn new() -> Self {
        Self {
            slots: [BufferedSample {
                seq: 0,
                temp_mc: 0,
                uptime_s: 0,
            }; N],
            head: 0,
            len: 0,
            evicted: 0,
        }
    }

    /// Pushes a sample at the tail. Returns `true` if the oldest entry was evicted.
    pub fn push(&mut self, sample: BufferedSample) -> bool {
        if N == 0 {
            self.evicted = self.evicted.saturating_add(1);
            return true;
        }
        let evicted = if self.len == N {
            self.head = (self.head + 1) % N;
            self.len -= 1;
            self.evicted = self.evicted.saturating_add(1);
            true
        } else {
            false
        };
        let tail = (self.head + self.len) % N;
        self.slots[tail] = sample;
        self.len += 1;
        evicted
    }

    /// Pops the oldest buffered sample (FIFO drain order).
    pub fn pop_front(&mut self) -> Option<BufferedSample> {
        if self.len == 0 || N == 0 {
            return None;
        }
        let item = self.slots[self.head];
        self.head = (self.head + 1) % N;
        self.len -= 1;
        Some(item)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn is_full(&self) -> bool {
        self.len == N
    }

    pub fn evicted(&self) -> u32 {
        self.evicted
    }

    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }
}

/// Formats a telemetry sample (live or drained from [`OfflineRing`]) into a stack JSON buffer.
pub fn format_telemetry_json(
    uid: &str,
    sample: &BufferedSample,
    drained: bool,
    out: &mut [u8; 192],
) -> usize {
    let mut w = SliceWriter::new(out);
    let _ = write!(
        w,
        "{{\"uid\":\"{}\",\"seq\":{},\"temp_mc\":{},\"uptime_s\":{},\"drained\":{}}}",
        uid, sample.seq, sample.temp_mc, sample.uptime_s, drained
    );
    w.len()
}

/// Deterministic stack-only MQTT v5 Last Will & Testament + retained birth specification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LwtSpec {
    topic: HString<96>,
    offline: HString<96>,
    online: HString<96>,
}

impl LwtSpec {
    pub fn new(site: &str, class: &str, uid: &str) -> Self {
        let mut topic = HString::new();
        let _ = write!(topic, "fls/{site}/{class}/{uid}/status");
        let mut offline = HString::new();
        let _ = write!(offline, "{{\"online\":false,\"uid\":\"{uid}\"}}");
        let mut online = HString::new();
        let _ = write!(online, "{{\"online\":true,\"uid\":\"{uid}\"}}");
        Self {
            topic,
            offline,
            online,
        }
    }

    pub fn topic(&self) -> &str {
        self.topic.as_str()
    }

    pub fn offline_payload(&self) -> &[u8] {
        self.offline.as_bytes()
    }

    pub fn online_payload(&self) -> &[u8] {
        self.online.as_bytes()
    }
}

/// Complete per-device MQTT topic table for Chapter 12 (zero heap).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShadowTopics {
    pub client_id: HString<64>,
    pub lwt: LwtSpec,
    pub shadow_desired: HString<96>,
    pub shadow_reported: HString<96>,
    pub cmd: HString<96>,
    pub cmd_ack: HString<96>,
    pub telemetry: HString<96>,
}

impl ShadowTopics {
    pub fn for_uid(site: &str, class: &str, uid: &str) -> Self {
        let mut client_id = HString::new();
        let _ = write!(client_id, "fls-{class}-{uid}");

        let mut shadow_desired = HString::new();
        let _ = write!(shadow_desired, "fls/{site}/{class}/{uid}/shadow/desired");

        let mut shadow_reported = HString::new();
        let _ = write!(shadow_reported, "fls/{site}/{class}/{uid}/shadow/reported");

        let mut cmd = HString::new();
        let _ = write!(cmd, "fls/{site}/{class}/{uid}/cmd");

        let mut cmd_ack = HString::new();
        let _ = write!(cmd_ack, "fls/{site}/{class}/{uid}/cmd/ack");

        let mut telemetry = HString::new();
        let _ = write!(telemetry, "fls/{site}/{class}/{uid}/telemetry");

        Self {
            client_id,
            lwt: LwtSpec::new(site, class, uid),
            shadow_desired,
            shadow_reported,
            cmd,
            cmd_ack,
            telemetry,
        }
    }
}

/// Semantic actions emitted by `smc/shadow.smc` transitions and state entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowAction {
    LedOff,
    LedOn,
    LedToggle,
    PublishBirth,
    PublishReported,
    RecordRefused,
}

impl ShadowAction {
    /// Translate an action name emitted by `smc/shadow.smct` into a typed [`ShadowAction`].
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "led_off" => Some(Self::LedOff),
            "led_on" => Some(Self::LedOn),
            "led_toggle" => Some(Self::LedToggle),
            "publish_birth" => Some(Self::PublishBirth),
            "publish_reported" => Some(Self::PublishReported),
            "record_refused" => Some(Self::RecordRefused),
            _ => None,
        }
    }
}

/// Compact leaf code for lock-free atomic telemetry/status reporting.
pub const fn encode_leaf_code(leaf: &str) -> u8 {
    match leaf.as_bytes() {
        b"LocalOnly" => 1,
        b"Buffering" => 2,
        b"Synced" => 3,
        b"Converging" => 4,
        b"Draining" => 5,
        _ => 0,
    }
}

/// Decodes a leaf code produced by [`encode_leaf_code`].
pub const fn decode_leaf_code(code: u8) -> &'static str {
    match code {
        1 => "LocalOnly",
        2 => "Buffering",
        3 => "Synced",
        4 => "Converging",
        5 => "Draining",
        _ => "Unknown",
    }
}

/// Complete Layer 4 shadow convergence host combining the compiled `.smct`
/// statechart (`crate::shadow::HsmRuntime`), [`ShadowReconciler`],
/// [`CommandDedupRing`], and [`OfflineRing`].
pub struct ShadowAgentHost {
    runtime: HsmRuntime,
    reconciler: ShadowReconciler,
    dedup: CommandDedupRing<CMD_DEDUP_CAP>,
    ring: OfflineRing<OFFLINE_RING_CAP>,
    actions: HVec<ShadowAction, 16>,
    sample_seq: u32,
    bump_count: u32,
}

impl ShadowAgentHost {
    /// Mounts the compiled `smc/shadow.smct` statechart and initializes shadow state.
    pub fn new(
        state: Option<ShadowStateRecord>,
        refused: Option<RefusedMemo>,
        boot_count: u32,
    ) -> Self {
        let mut runtime = HsmRuntime::new(0);
        let mut actions = HVec::new();
        let (init_acts, init_n) = runtime.drain_actions();
        for name in init_acts[..init_n].iter().flatten() {
            if let Some(a) = ShadowAction::from_name(name) {
                let _ = actions.push(a);
            }
        }

        Self {
            runtime,
            reconciler: ShadowReconciler::from_persisted(state, refused, boot_count),
            dedup: CommandDedupRing::new(),
            ring: OfflineRing::new(),
            actions,
            sample_seq: 0,
            bump_count: 0,
        }
    }

    fn dispatch(&mut self, event: HsmEvent, has_delta: bool, delta_valid: bool) {
        let has_buffered = !self.ring.is_empty();
        let _ = self.runtime.set_guard("has_buffered", has_buffered);
        let _ = self.runtime.set_guard("has_delta", has_delta);
        let _ = self.runtime.set_guard("delta_valid", delta_valid);
        let (_snap, acts, n, _raised, _rn) = self.runtime.step_and_collect(event);
        for name in acts[..n].iter().flatten() {
            if let Some(a) = ShadowAction::from_name(name) {
                let _ = self.actions.push(a);
            }
        }
    }

    /// Snapshot of the underlying `smc/shadow.smct` runtime.
    pub fn snapshot(&self) -> shadow::HsmSnapshot {
        self.runtime.snapshot()
    }

    /// Current leaf state name (`LocalOnly`, `Buffering`, `Synced`, `Converging`, `Draining`).
    pub fn current_leaf(&self) -> &str {
        self.runtime.snapshot().leaf_state
    }

    pub fn current_leaf_code(&self) -> u8 {
        encode_leaf_code(self.current_leaf())
    }

    pub fn is_online(&self) -> bool {
        matches!(self.current_leaf(), "Synced" | "Converging" | "Draining")
    }

    /// Records a telemetry sample. While offline (or draining), buffers into [`OfflineRing`]
    /// and returns `None`; while online and synced, returns `Some(sample)` for immediate publish.
    pub fn on_sample(
        &mut self,
        temp_mc: i32,
        battery_mv: u16,
        uptime_s: u32,
    ) -> Option<BufferedSample> {
        self.sample_seq = self.sample_seq.saturating_add(1);
        let sample = BufferedSample {
            seq: self.sample_seq,
            temp_mc,
            uptime_s,
        };
        {
            let health = &mut self.reconciler.reported_mut().health;
            health.temp_mc = temp_mc;
            health.battery_mv = battery_mv;
        }

        if !self.is_online() || !self.ring.is_empty() {
            self.ring.push(sample);
            self.reconciler.reported_mut().health.ring_depth = self.ring.len() as u8;
            if !self.is_online() {
                self.dispatch(HsmEvent::SampleRecorded, false, false);
            }
            None
        } else {
            self.reconciler.reported_mut().health.ring_depth = 0;
            Some(sample)
        }
    }

    /// Notifies the shadow agent that MQTT transport is connected.
    pub fn on_link_connected(&mut self) {
        self.dispatch(HsmEvent::LinkConnected, false, false);
    }

    /// Notifies the shadow agent that MQTT transport has dropped.
    pub fn on_link_lost(&mut self) {
        self.dispatch(HsmEvent::LinkLost, false, false);
    }

    /// Reconciles an incoming desired shadow document through the statechart and [`ShadowReconciler`].
    pub fn on_desired(&mut self, desired: &DesiredShadow) -> ReconcileOutcome {
        let actionable = self.reconciler.has_actionable_delta(desired);
        let valid = desired.validate().is_ok();
        let online = self.is_online();

        if online {
            self.dispatch(HsmEvent::DesiredReceived, actionable, valid);
        }

        let outcome = self.reconciler.reconcile(desired);

        if online && actionable {
            match outcome {
                ReconcileOutcome::Applied(_) => {
                    self.dispatch(HsmEvent::ApplySucceeded, true, true);
                }
                ReconcileOutcome::Refused { .. } => {
                    self.dispatch(HsmEvent::ApplyRefused, true, false);
                }
                ReconcileOutcome::AlreadyConverged | ReconcileOutcome::AlreadyRefused(_) => {}
            }
        }
        outcome
    }

    /// Signals that `/shadow/reported` was published cleanly on the broker.
    pub fn on_report_published(&mut self) {
        self.dispatch(HsmEvent::ReportPublished, false, false);
    }

    /// Executes an idempotent command through [`CommandDedupRing`], running side effects at most once.
    pub fn on_command(&mut self, cmd_id: u64, op: DeviceCmd) -> CmdOutcome {
        let outcome = self.dedup.execute(cmd_id, op);
        if outcome == CmdOutcome::Applied {
            match op {
                DeviceCmd::Ping => {}
                DeviceCmd::ResetRing => {
                    self.ring.clear();
                    self.reconciler.reported_mut().health.ring_depth = 0;
                    if self.current_leaf() == "Draining" {
                        self.dispatch(HsmEvent::DrainCompleted, false, false);
                    }
                }
                DeviceCmd::Bump => {
                    self.bump_count = self.bump_count.saturating_add(1);
                    if self.is_online() {
                        let _ = self.actions.push(ShadowAction::PublishReported);
                    }
                }
            }
        }
        outcome
    }

    /// Pops one buffered sample in FIFO order while online, transitioning `Draining => Synced`
    /// when the ring empties.
    pub fn drain_one(&mut self) -> Option<BufferedSample> {
        if !self.is_online() {
            return None;
        }
        let sample = self.ring.pop_front()?;
        self.reconciler.reported_mut().health.ring_depth = self.ring.len() as u8;
        if self.ring.is_empty() && self.current_leaf() == "Draining" {
            self.dispatch(HsmEvent::DrainCompleted, false, false);
        }
        Some(sample)
    }

    pub fn clear_refused(&mut self) {
        self.reconciler.clear_refused_memo();
    }

    /// Drains pending semantic actions emitted since the last call.
    pub fn take_actions(&mut self) -> HVec<ShadowAction, 16> {
        let mut out = HVec::new();
        for &a in &self.actions {
            let _ = out.push(a);
        }
        self.actions.clear();
        out
    }

    pub fn reconciler(&self) -> &ShadowReconciler {
        &self.reconciler
    }

    pub fn reported(&self) -> &ShadowDocument {
        self.reconciler.reported()
    }

    pub fn refused_memo(&self) -> Option<RefusedMemo> {
        self.reconciler.refused_memo()
    }

    pub fn ring(&self) -> &OfflineRing<OFFLINE_RING_CAP> {
        &self.ring
    }

    pub fn dedup(&self) -> &CommandDedupRing<CMD_DEDUP_CAP> {
        &self.dedup
    }

    pub fn bump_count(&self) -> u32 {
        self.bump_count
    }

    pub fn to_state_record(&self) -> ShadowStateRecord {
        self.reconciler.to_state_record()
    }
}

/// USB bench CLI commands for `fls2> `.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliCmd {
    Help,
    Status,
    Desired {
        revn: u32,
        setpoint_mc: i32,
        cadence_ms: u32,
    },
    Cmd {
        id: u64,
        op: DeviceCmd,
    },
    Offline,
    Online,
    Sample,
    ClearRefused,
    Reboot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliParseError {
    Empty,
    InvalidArg,
    Unknown,
}

/// Parses one trimmed line from the `fls2> ` USB console.
pub fn parse_cli_cmd(raw: &str) -> Result<CliCmd, CliParseError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CliParseError::Empty);
    }
    let mut parts = trimmed.split_ascii_whitespace();
    let head = parts.next().ok_or(CliParseError::Empty)?;
    match head {
        "help" | "?" => Ok(CliCmd::Help),
        "status" => Ok(CliCmd::Status),
        "offline" => Ok(CliCmd::Offline),
        "online" => Ok(CliCmd::Online),
        "sample" => Ok(CliCmd::Sample),
        "clear-refused" | "clear_refused" => Ok(CliCmd::ClearRefused),
        "reboot" => Ok(CliCmd::Reboot),
        "desired" => {
            let revn = parts
                .next()
                .ok_or(CliParseError::InvalidArg)?
                .parse::<u32>()
                .map_err(|_| CliParseError::InvalidArg)?;
            let setpoint_mc = parts
                .next()
                .ok_or(CliParseError::InvalidArg)?
                .parse::<i32>()
                .map_err(|_| CliParseError::InvalidArg)?;
            let cadence_ms = parts
                .next()
                .ok_or(CliParseError::InvalidArg)?
                .parse::<u32>()
                .map_err(|_| CliParseError::InvalidArg)?;
            if parts.next().is_some() {
                return Err(CliParseError::InvalidArg);
            }
            Ok(CliCmd::Desired {
                revn,
                setpoint_mc,
                cadence_ms,
            })
        }
        "cmd" => {
            let id = parts
                .next()
                .ok_or(CliParseError::InvalidArg)?
                .parse::<u64>()
                .map_err(|_| CliParseError::InvalidArg)?;
            let op_s = parts.next().ok_or(CliParseError::InvalidArg)?;
            if parts.next().is_some() {
                return Err(CliParseError::InvalidArg);
            }
            let op = DeviceCmd::parse_name(op_s).ok_or(CliParseError::InvalidArg)?;
            Ok(CliCmd::Cmd { id, op })
        }
        _ => Err(CliParseError::Unknown),
    }
}

/// Snapshot printed by the `status` command on `fls2> `.
#[derive(Clone, Copy)]
pub struct StatusSnapshot<'a> {
    pub leaf: &'a str,
    pub revn: u32,
    pub setpoint_mc: i32,
    pub cadence_ms: u32,
    pub refused_revn: Option<u32>,
    pub ring_depth: u8,
    pub ring_evicted: u32,
    pub cmd_applied: u32,
    pub cmd_dedup: u32,
    pub mqtt_connected: bool,
    pub sim_offline: bool,
    pub temp_mc: i32,
    pub uid: &'a str,
}

/// Formats a human-readable reconcile notice line for the `fls2> ` console.
pub fn format_reconcile_line(
    outcome: ReconcileOutcome,
    doc: &ShadowDocument,
    out: &mut [u8; 128],
) -> usize {
    let mut w = SliceWriter::new(out);
    match outcome {
        ReconcileOutcome::Applied(revn) => {
            let _ = write!(
                w,
                "\r\n[fls2] shadow applied revn={} sp={}mC cad={}ms\r\nfls2> ",
                revn, doc.config.setpoint_mc, doc.config.cadence_ms
            );
        }
        ReconcileOutcome::AlreadyConverged => {
            let _ = write!(
                w,
                "\r\n[fls2] shadow already_converged revn={}\r\nfls2> ",
                doc.revn
            );
        }
        ReconcileOutcome::AlreadyRefused(revn) => {
            let _ = write!(
                w,
                "\r\n[fls2] shadow already_refused revn={} (loop blocked)\r\nfls2> ",
                revn
            );
        }
        ReconcileOutcome::Refused { revn, reason } => {
            let _ = write!(
                w,
                "\r\n[fls2] shadow refused revn={} reason={}\r\nfls2> ",
                revn,
                reason.as_str()
            );
        }
    }
    w.len()
}

/// Formats a human-readable command execution notice line for the `fls2> ` console.
pub fn format_cmd_line(
    cmd_id: u64,
    op: DeviceCmd,
    outcome: CmdOutcome,
    out: &mut [u8; 112],
) -> usize {
    let mut w = SliceWriter::new(out);
    let _ = write!(
        w,
        "\r\n[fls2] cmd id={} op={} outcome={}\r\nfls2> ",
        cmd_id,
        op.as_str(),
        outcome.as_str()
    );
    w.len()
}

/// Formats a human-readable FIFO drain notice line for the `fls2> ` console.
pub fn format_drain_line(sample: &BufferedSample, remaining: u8, out: &mut [u8; 112]) -> usize {
    let mut w = SliceWriter::new(out);
    let _ = write!(
        w,
        "\r\n[fls2] drained seq={} temp={}mC rem={}\r\nfls2> ",
        sample.seq, sample.temp_mc, remaining
    );
    w.len()
}

/// Formats a compact human-readable `status` line into a stack buffer (zero heap).
pub fn format_status_line(snap: &StatusSnapshot<'_>, out: &mut [u8; 320]) -> usize {
    let mut w = SliceWriter::new(out);
    let _ = write!(
        w,
        "leaf={} revn={} sp={}mC cad={}ms refused={} ring={}/{} evict={} cmd_ok={} dedup={} mqtt={} sim_off={} temp={}mC uid={}\r\n",
        snap.leaf,
        snap.revn,
        snap.setpoint_mc,
        snap.cadence_ms,
        snap.refused_revn.unwrap_or(0),
        snap.ring_depth,
        OFFLINE_RING_CAP,
        snap.ring_evicted,
        snap.cmd_applied,
        snap.cmd_dedup,
        if snap.mqtt_connected { "up" } else { "down" },
        if snap.sim_offline { "yes" } else { "no" },
        snap.temp_mc,
        snap.uid,
    );
    w.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconciler_converges_valid_desired_config_policy_and_health_into_reported() {
        let mut rec = ShadowReconciler::new(ShadowDocument::initial(3));
        let desired = parse_desired_payload(
            br#"{"revn":2,"setpoint_mc":24000,"cadence_ms":1000,"policy_revn":4}"#,
        )
        .expect("parse json desired");
        assert_eq!(rec.reconcile(&desired), ReconcileOutcome::Applied(2));
        assert_eq!(rec.reported().revn, 2);
        assert_eq!(rec.reported().config.setpoint_mc, 24_000);
        assert_eq!(rec.reported().config.cadence_ms, 1_000);
        assert_eq!(rec.reported().policy.active_revn, 4);
        assert_eq!(rec.reported().health.boot_count, 3);

        // Redelivering same desired document is AlreadyConverged.
        assert_eq!(rec.reconcile(&desired), ReconcileOutcome::AlreadyConverged);

        // Stale older revn never regresses.
        let stale = parse_desired_payload(b"1 18000 5000").expect("parse token desired");
        assert_eq!(rec.reconcile(&stale), ReconcileOutcome::AlreadyConverged);
        assert_eq!(rec.reported().revn, 2);

        // Stack-only JSON reported formatter includes all sections.
        let mut out = [0u8; 384];
        let n = rec.reported().format_reported_json(&mut out);
        let json = core::str::from_utf8(&out[..n]).expect("utf8 json");
        assert!(json.contains("\"revn\":2"));
        assert!(json.contains("\"setpoint_mc\":24000"));
        assert!(json.contains("\"cadence_ms\":1000"));
        assert!(json.contains("\"active_revn\":4"));
        assert!(json.contains("\"boot_count\":3"));
    }

    #[test]
    fn refused_memo_breaks_retained_bad_revision_loop_across_reconnect_and_reboot() {
        let mut rec = ShadowReconciler::new(ShadowDocument::initial(1));
        let bad = parse_desired_payload(b"5 99999 1000").expect("parse bad desired");

        assert_eq!(
            rec.reconcile(&bad),
            ReconcileOutcome::Refused {
                revn: 5,
                reason: RefuseReason::SetpointOutOfRange,
            }
        );
        let memo = rec.refused_memo().expect("refused memo set");
        assert_eq!(memo.revn, 5);

        // Reconnect redelivery of retained revn=5 must NOT re-apply or re-fail.
        assert_eq!(rec.reconcile(&bad), ReconcileOutcome::AlreadyRefused(5));

        // Simulate reboot: persist state + RefusedMemo through wire codec and reload.
        let state_wire = rec.to_state_record().encode();
        let memo_wire = memo.encode();
        let mut after_reboot = ShadowReconciler::from_persisted(
            ShadowStateRecord::decode(&state_wire),
            RefusedMemo::decode(&memo_wire),
            2,
        );
        assert_eq!(
            after_reboot.reconcile(&bad),
            ReconcileOutcome::AlreadyRefused(5)
        );

        // Higher valid revision revn=6 converges and clears RefusedMemo.
        let good = parse_desired_payload(b"6 25000 1500").expect("parse good desired");
        assert_eq!(after_reboot.reconcile(&good), ReconcileOutcome::Applied(6));
        assert_eq!(after_reboot.refused_memo(), None);
    }

    #[test]
    fn command_dedup_ring_executes_duplicate_cmd_id_at_most_once() {
        let mut dedup = CommandDedupRing::<16>::new();
        assert_eq!(dedup.execute(42, DeviceCmd::Ping), CmdOutcome::Applied);
        assert_eq!(
            dedup.execute(42, DeviceCmd::Ping),
            CmdOutcome::AlreadyApplied
        );
        assert_eq!(dedup.applied_count(), 1);
        assert_eq!(dedup.dedup_hits(), 1);

        // Fill ring with 16 new IDs (100..116) -> 42 is evicted after 16 newer distinct IDs.
        for id in 100..116u64 {
            assert_eq!(dedup.execute(id, DeviceCmd::Bump), CmdOutcome::Applied);
        }
        assert_eq!(
            dedup.execute(115, DeviceCmd::Bump),
            CmdOutcome::AlreadyApplied
        );
        assert_eq!(dedup.execute(42, DeviceCmd::Ping), CmdOutcome::Applied);
    }

    #[test]
    fn offline_ring_buffers_fifo_evicts_oldest_when_full_and_drains_on_reconnect() {
        let mut ring = OfflineRing::<16>::new();
        for seq in 1..=20u32 {
            ring.push(BufferedSample {
                seq,
                temp_mc: 20_000 + (seq as i32) * 100,
                uptime_s: seq * 2,
            });
        }
        assert_eq!(ring.len(), 16);
        assert_eq!(ring.evicted(), 4);

        // Must drain FIFO starting at seq 5..=20.
        for expected_seq in 5..=20u32 {
            let item = ring.pop_front().expect("drained item");
            assert_eq!(item.seq, expected_seq);
        }
        assert!(ring.is_empty());
        assert_eq!(ring.pop_front(), None);
    }

    #[test]
    fn shadow_persist_records_roundtrip_and_reject_corrupt_crc() {
        let state = ShadowStateRecord {
            revn: 7,
            setpoint_mc: 23_500,
            cadence_ms: 1_250,
            active_revn: 2,
        };
        let mut s_wire = state.encode();
        assert_eq!(ShadowStateRecord::decode(&s_wire), Some(state));
        s_wire[10] ^= 0x01;
        assert_eq!(ShadowStateRecord::decode(&s_wire), None);
        assert_eq!(ShadowStateRecord::decode(&s_wire[..10]), None);

        let memo = RefusedMemo {
            revn: 9,
            reason_code: RefuseReason::CadenceOutOfRange.code(),
        };
        let mut m_wire = memo.encode();
        assert_eq!(RefusedMemo::decode(&m_wire), Some(memo));
        m_wire[6] ^= 0x80;
        assert_eq!(RefusedMemo::decode(&m_wire), None);
        assert_eq!(RefusedMemo::decode(&[0u8; RefusedMemo::WIRE_LEN]), None);
    }

    #[test]
    fn lwt_spec_builds_retained_offline_will_and_online_birth_payloads() {
        let lwt = LwtSpec::new("bench", "pico2w", "a1b2c3d4");
        assert_eq!(lwt.topic(), "fls/bench/pico2w/a1b2c3d4/status");
        assert_eq!(
            lwt.offline_payload(),
            br#"{"online":false,"uid":"a1b2c3d4"}"#
        );
        assert_eq!(lwt.online_payload(), br#"{"online":true,"uid":"a1b2c3d4"}"#);
    }

    #[test]
    fn shadow_smct_runs_convergence_and_drain_lifecycle() {
        assert_eq!(shadow::HSM_NAME, "shadow");
        assert_eq!(shadow::NUM_GUARDS, 3);

        let mut host = ShadowAgentHost::new(None, None, 1);
        assert_eq!(host.current_leaf(), "LocalOnly");
        let _ = host.take_actions();

        // Buffer two offline samples -> transitions LocalOnly -> Buffering.
        assert!(host.on_sample(22_100, 3_300, 2).is_none());
        assert_eq!(host.current_leaf(), "Buffering");
        assert!(host.on_sample(22_200, 3_300, 4).is_none());
        assert_eq!(host.ring().len(), 2);

        // Link connected with buffered items -> Online.Draining + PublishBirth.
        host.on_link_connected();
        assert_eq!(host.current_leaf(), "Draining");
        let actions = host.take_actions();
        assert!(actions.contains(&ShadowAction::PublishBirth));

        // Drain FIFO -> drain_completed transitions Draining -> Synced + PublishReported.
        assert_eq!(host.drain_one().map(|s| s.seq), Some(1));
        assert_eq!(host.current_leaf(), "Draining");
        assert_eq!(host.drain_one().map(|s| s.seq), Some(2));
        assert_eq!(host.current_leaf(), "Synced");
        let actions = host.take_actions();
        assert!(actions.contains(&ShadowAction::PublishReported));

        // Valid desired shadow converges -> Synced + PublishReported.
        let good = parse_desired_payload(b"2 25000 1000").unwrap();
        assert_eq!(host.on_desired(&good), ReconcileOutcome::Applied(2));
        assert_eq!(host.current_leaf(), "Synced");
        let actions = host.take_actions();
        assert!(actions.contains(&ShadowAction::PublishReported));

        // Bad desired shadow revn=3 -> Refused + RecordRefused.
        let bad = parse_desired_payload(b"3 95000 1000").unwrap();
        assert_eq!(
            host.on_desired(&bad),
            ReconcileOutcome::Refused {
                revn: 3,
                reason: RefuseReason::SetpointOutOfRange,
            }
        );
        let actions = host.take_actions();
        assert!(actions.contains(&ShadowAction::RecordRefused));

        // Simulate disconnect + reconnect + redeliver retained bad revn=3 -> NO RecordRefused loop!
        host.on_link_lost();
        assert_eq!(host.current_leaf(), "LocalOnly");
        let _ = host.take_actions();
        host.on_link_connected();
        assert_eq!(host.current_leaf(), "Synced");
        let _ = host.take_actions();
        assert_eq!(host.on_desired(&bad), ReconcileOutcome::AlreadyRefused(3));
        let actions = host.take_actions();
        assert!(!actions.contains(&ShadowAction::RecordRefused));

        // Duplicate command executes at most once (side effect bump_count increments once).
        assert_eq!(host.on_command(77, DeviceCmd::Bump), CmdOutcome::Applied);
        assert_eq!(host.bump_count(), 1);
        assert_eq!(
            host.on_command(77, DeviceCmd::Bump),
            CmdOutcome::AlreadyApplied
        );
        assert_eq!(host.bump_count(), 1);
    }

    #[test]
    fn cli_and_cmd_parsers_accept_bench_and_json_forms() {
        assert_eq!(
            parse_cli_cmd("desired 3 24500 1000"),
            Ok(CliCmd::Desired {
                revn: 3,
                setpoint_mc: 24_500,
                cadence_ms: 1_000,
            })
        );
        assert_eq!(
            parse_cli_cmd("cmd 99 reset-ring"),
            Ok(CliCmd::Cmd {
                id: 99,
                op: DeviceCmd::ResetRing,
            })
        );
        assert_eq!(parse_cli_cmd("offline"), Ok(CliCmd::Offline));
        assert_eq!(parse_cli_cmd("online"), Ok(CliCmd::Online));
        assert_eq!(parse_cli_cmd("clear-refused"), Ok(CliCmd::ClearRefused));
        assert_eq!(
            parse_cmd_payload(br#"{"cmd_id":123,"op":"bump"}"#),
            Ok((123, DeviceCmd::Bump))
        );
        assert_eq!(parse_cmd_payload(b"456 ping"), Ok((456, DeviceCmd::Ping)));
    }
}
