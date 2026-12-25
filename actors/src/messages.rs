//! Message vocabulary and pure Layer 4 inter-machine routing helpers.
//!
//! Events are MOMENTS (what happened), not commands (what to do).
//! Each state machine decides what an event means in its current state,
//! and pure helpers translate emitted actions into typed events/commands
//! for downstream machines and hardware workers.
//!
//! Channel statics live in `app/` (not here) so `actors/` stays
//! HAL-free and host-testable (Rule S7).

use crate::{indicator, supervisor};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEvent {
    /// A debounced button press occurred (producer: button task)
    ButtonPressed,
    /// Periodic timer tick (producer: ticker task)
    TimerElapsed,
    /// Heartbeat from the idle-keepalive producer
    Heartbeat,
    /// A sensor reading arrived (producer: sensor task)
    Sample(i16),
    /// The sensor bus reported an error
    SampleError,
    /// Network link status changed (true = up)
    NetworkStatus(bool),
    /// Battery crossed the low threshold after debounce
    BatteryLow,
    /// Charger was attached
    ChargerAttached,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerCommand {
    SetLed(bool),
    SetCadenceMs(u64),
}

/// Route a `supervisor.smc` action name into a typed event for `indicator.smc`.
pub fn route_supervisor_action(action: &str) -> Option<indicator::HsmEvent> {
    match action {
        "on_enter_idle" => Some(indicator::HsmEvent::SystemIdle),
        "on_enter_running" => Some(indicator::HsmEvent::SystemRunning),
        "on_enter_low_power" => Some(indicator::HsmEvent::SystemLowPower),
        "on_enter_fault" => Some(indicator::HsmEvent::SystemFault),
        _ => None,
    }
}

/// Translate an `indicator.smc` action name into a hardware worker command.
pub fn indicator_action_to_command(action: &str) -> Option<WorkerCommand> {
    match action {
        "led_on" => Some(WorkerCommand::SetLed(true)),
        "led_off" => Some(WorkerCommand::SetLed(false)),
        _ => None,
    }
}

/// Encode `supervisor.smc`'s leaf state name for atomic observability (Rule O3).
pub fn supervisor_status_code(leaf_state: &str) -> u8 {
    match leaf_state {
        "Idle" => 0,
        "Running" => 1,
        "LowPower" => 2,
        "Fault" => 3,
        _ => 255,
    }
}

/// Decode a `STATUS` register code for the USB serial status banner.
pub fn status_name(code: u8) -> &'static [u8] {
    match code {
        0 => b"Idle",
        1 => b"Running",
        2 => b"LowPower",
        3 => b"Fault",
        _ => b"Unknown",
    }
}

/// Pure Layer 4 driver wrapping `supervisor::HsmRuntime` with `AppEvent`
/// translation and per-lifecycle `faults` counter isolation.
pub struct SupervisorDriver {
    runtime: supervisor::HsmRuntime,
    faults: i32,
}

impl Default for SupervisorDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl SupervisorDriver {
    pub fn new() -> Self {
        Self {
            runtime: supervisor::HsmRuntime::new(0),
            faults: 0,
        }
    }

    pub fn snapshot(&self) -> supervisor::HsmSnapshot {
        self.runtime.snapshot()
    }

    pub fn drain_initial_actions(&mut self) -> ([Option<&'static str>; 8], usize) {
        let (acts, n) = self.runtime.drain_actions();
        self.reset_faults_if_needed(&acts[..n]);
        (acts, n)
    }

    /// Translate one `AppEvent` moment into `supervisor.smc` and return the
    /// resulting snapshot plus all emitted actions. Returns `None` for events
    /// that do not map to a supervisor transition (e.g. `Heartbeat`).
    pub fn step_app_event(
        &mut self,
        event: AppEvent,
    ) -> Option<(supervisor::HsmSnapshot, [Option<&'static str>; 8], usize)> {
        let hsm_ev = match event {
            AppEvent::ButtonPressed => supervisor::HsmEvent::ButtonPressed,
            AppEvent::BatteryLow => supervisor::HsmEvent::BatteryLow,
            AppEvent::ChargerAttached => supervisor::HsmEvent::ChargerAttached,
            AppEvent::Sample(v) => {
                let _ = self.runtime.set_slot("value", i32::from(v));
                supervisor::HsmEvent::Sample
            }
            AppEvent::SampleError => {
                self.faults = self.faults.saturating_add(1);
                let _ = self.runtime.set_slot("faults", self.faults);
                supervisor::HsmEvent::SampleError
            }
            AppEvent::Heartbeat | AppEvent::TimerElapsed | AppEvent::NetworkStatus(_) => {
                return None;
            }
        };

        let (snap, acts, n, _, _) = self.runtime.step_and_collect(hsm_ev);
        self.reset_faults_if_needed(&acts[..n]);
        Some((snap, acts, n))
    }

    fn reset_faults_if_needed(&mut self, actions: &[Option<&'static str>]) {
        if actions
            .iter()
            .flatten()
            .any(|action| matches!(*action, "on_enter_idle" | "on_enter_running"))
        {
            self.faults = 0;
            let _ = self.runtime.set_slot("faults", 0);
        }
    }
}

/// Return `(flash_mb, psram_mb)` for known ESP32-S31-Zero SKU board identifiers.
pub const fn board_sku_mb(board_name: &str) -> Option<(usize, usize)> {
    match board_name.as_bytes() {
        b"esp32s31_zero_n32r32" => Some((32, 32)),
        b"esp32s31_zero_n16r16" => Some((16, 16)),
        _ => None,
    }
}

#[cfg(test)]
mod sku_tests {
    use super::board_sku_mb;

    #[test]
    fn esp32s31_zero_sku_metadata_matches_variants() {
        assert_eq!(board_sku_mb("esp32s31_zero_n32r32"), Some((32, 32)));
        assert_eq!(board_sku_mb("esp32s31_zero_n16r16"), Some((16, 16)));
        assert_eq!(board_sku_mb("unknown_board"), None);
    }
}

// flowctl:hsm-messages
