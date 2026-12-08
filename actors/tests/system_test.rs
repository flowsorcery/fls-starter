//! Multi-HSM host integration tests: `supervisor.smc` + `indicator.smc`.
//!
//! Proves that two `.smc` statecharts cooperate cleanly through pure
//! Layer 4 routing helpers and deterministic virtual time (`tick_and_collect`)
//! with zero hardware dependencies.

use fls_actors::{
    indicator, indicator_action_to_command, route_supervisor_action, supervisor, WorkerCommand,
};

struct SystemHarness {
    supervisor: supervisor::HsmRuntime,
    indicator: indicator::HsmRuntime,
    led_commands: Vec<WorkerCommand>,
}

impl SystemHarness {
    fn boot() -> Self {
        let mut harness = Self {
            supervisor: supervisor::HsmRuntime::new(0),
            indicator: indicator::HsmRuntime::new(0),
            led_commands: Vec::new(),
        };
        // Drain indicator's own initial entry action (`led_off`).
        let (ind_init, ind_n) = harness.indicator.drain_actions();
        harness.record_indicator_actions(&ind_init[..ind_n]);

        // Drain supervisor's initial entry action (`on_enter_idle`) and route it.
        let (sup_init, sup_n) = harness.supervisor.drain_actions();
        harness.route_supervisor_actions(&sup_init[..sup_n]);
        harness
    }

    fn route_supervisor_actions(&mut self, actions: &[Option<&'static str>]) {
        for action in actions.iter().flatten() {
            if let Some(ind_ev) = route_supervisor_action(action) {
                let (_, ind_acts, ind_n, _, _) = self.indicator.step_and_collect(ind_ev);
                self.record_indicator_actions(&ind_acts[..ind_n]);
            }
        }
    }

    fn record_indicator_actions(&mut self, actions: &[Option<&'static str>]) {
        for action in actions.iter().flatten() {
            if let Some(cmd) = indicator_action_to_command(action) {
                self.led_commands.push(cmd);
            }
        }
    }

    fn send_supervisor(&mut self, ev: supervisor::HsmEvent) {
        self.led_commands.clear();
        let (_, acts, n, _, _) = self.supervisor.step_and_collect(ev);
        self.route_supervisor_actions(&acts[..n]);
    }

    fn tick_indicator_us(&mut self, delta_us: u64) -> bool {
        self.led_commands.clear();
        if let Some((_, acts, n, _, _)) = self.indicator.tick_and_collect(delta_us) {
            self.record_indicator_actions(&acts[..n]);
            true
        } else {
            false
        }
    }
}

#[test]
fn boot_drains_initial_idle_action_to_indicator() {
    let sys = SystemHarness::boot();
    assert_eq!(sys.supervisor.snapshot().leaf_state, "Idle");
    assert_eq!(sys.indicator.snapshot().leaf_state, "IdleOff");
    assert_eq!(sys.indicator.snapshot().active_delay_us, None);
    assert_eq!(sys.led_commands.last(), Some(&WorkerCommand::SetLed(false)));
}

#[test]
fn button_running_turns_led_solid_and_low_power_blinks_at_500ms() {
    let mut sys = SystemHarness::boot();

    sys.send_supervisor(supervisor::HsmEvent::ButtonPressed);
    assert_eq!(sys.supervisor.snapshot().state_path, "operational.Running");
    assert_eq!(sys.indicator.snapshot().leaf_state, "Solid");
    assert_eq!(sys.indicator.snapshot().active_delay_us, None);
    assert_eq!(sys.led_commands, vec![WorkerCommand::SetLed(true)]);

    sys.send_supervisor(supervisor::HsmEvent::BatteryLow);
    assert_eq!(sys.supervisor.snapshot().leaf_state, "LowPower");
    assert_eq!(sys.indicator.snapshot().leaf_state, "SlowOn");
    assert_eq!(sys.indicator.snapshot().active_delay_us, Some(500_000));
    assert_eq!(sys.led_commands, vec![WorkerCommand::SetLed(true)]);

    assert!(sys.tick_indicator_us(500_000));
    assert_eq!(sys.indicator.snapshot().leaf_state, "SlowOff");
    assert_eq!(sys.led_commands, vec![WorkerCommand::SetLed(false)]);

    assert!(sys.tick_indicator_us(500_000));
    assert_eq!(sys.indicator.snapshot().leaf_state, "SlowOn");
    assert_eq!(sys.led_commands, vec![WorkerCommand::SetLed(true)]);
}

#[test]
fn fault_recovery_cancels_fast_blink_timer() {
    let mut sys = SystemHarness::boot();

    sys.send_supervisor(supervisor::HsmEvent::ButtonPressed);
    sys.supervisor.set_slot("value", 4500).expect("value slot");
    sys.send_supervisor(supervisor::HsmEvent::Sample);

    assert_eq!(sys.supervisor.snapshot().leaf_state, "Fault");
    assert_eq!(sys.indicator.snapshot().leaf_state, "FastOn");
    assert_eq!(sys.indicator.snapshot().active_delay_us, Some(150_000));
    assert_eq!(sys.led_commands, vec![WorkerCommand::SetLed(true)]);

    assert!(sys.tick_indicator_us(150_000));
    assert_eq!(sys.indicator.snapshot().leaf_state, "FastOff");
    assert_eq!(sys.led_commands, vec![WorkerCommand::SetLed(false)]);

    // Operator clears fault -> Supervisor Idle -> Indicator IdleOff cancels timer.
    sys.send_supervisor(supervisor::HsmEvent::ButtonPressed);
    assert_eq!(sys.supervisor.snapshot().leaf_state, "Idle");
    assert_eq!(sys.indicator.snapshot().leaf_state, "IdleOff");
    assert_eq!(sys.indicator.snapshot().active_delay_us, None);
    assert_eq!(sys.led_commands, vec![WorkerCommand::SetLed(false)]);

    // Advancing virtual time produces no stray blink after timer cancellation.
    assert!(!sys.tick_indicator_us(500_000));
    assert_eq!(sys.indicator.snapshot().leaf_state, "IdleOff");
    assert!(sys.led_commands.is_empty());
}
