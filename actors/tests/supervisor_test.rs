//! Host tests for the `.smc`-generated Supervisor HSM and status helpers.
//! No hardware needed — run: `cargo test -p fls-actors`.

use fls_actors::supervisor::{HsmEvent, HsmRuntime};
use fls_actors::{status_name, supervisor_status_code, AppEvent, SupervisorDriver};

fn collect_actions(actions: [Option<&'static str>; 8], len: usize) -> Vec<&'static str> {
    actions[..len].iter().flatten().copied().collect()
}

#[test]
fn initial_state_is_idle_and_emits_entry_action() {
    let mut rt = HsmRuntime::new(0);
    assert_eq!(rt.snapshot().leaf_state, "Idle");
    let (acts, n) = rt.drain_actions();
    assert_eq!(collect_actions(acts, n), vec!["on_enter_idle"]);
    assert_eq!(rt.drain_actions().1, 0);
}

#[test]
fn start_and_stop_via_operational_superstate() {
    let mut rt = HsmRuntime::new(0);
    let _ = rt.drain_actions();

    let (snap, acts, n, _, _) = rt.step_and_collect(HsmEvent::ButtonPressed);
    assert_eq!(snap.state_path, "operational.Running");
    assert_eq!(collect_actions(acts, n), vec!["on_enter_running"]);

    let (snap, acts, n, _, _) = rt.step_and_collect(HsmEvent::ButtonPressed);
    assert_eq!(snap.leaf_state, "Idle");
    assert_eq!(collect_actions(acts, n), vec!["on_enter_idle"]);
}

#[test]
fn battery_low_and_charger_wake() {
    let mut rt = HsmRuntime::new(0);
    let _ = rt.drain_actions();

    let _ = rt.step_and_collect(HsmEvent::ButtonPressed);
    let (snap, acts, n, _, _) = rt.step_and_collect(HsmEvent::BatteryLow);
    assert_eq!(snap.leaf_state, "LowPower");
    assert_eq!(collect_actions(acts, n), vec!["on_enter_low_power"]);

    let (snap, acts, n, _, _) = rt.step_and_collect(HsmEvent::ChargerAttached);
    assert_eq!(snap.state_path, "operational.Running");
    assert_eq!(collect_actions(acts, n), vec!["on_enter_running"]);
}

#[test]
fn high_sample_enters_fault_and_normal_stays_running() {
    let mut rt = HsmRuntime::new(0);
    let _ = rt.drain_actions();
    let _ = rt.step_and_collect(HsmEvent::ButtonPressed);

    rt.set_slot("value", 2200).expect("value slot");
    let (snap, acts, n, _, _) = rt.step_and_collect(HsmEvent::Sample);
    assert_eq!(snap.leaf_state, "Running");
    assert!(collect_actions(acts, n).is_empty());

    rt.set_slot("value", 4500).expect("value slot");
    let (snap, acts, n, _, _) = rt.step_and_collect(HsmEvent::Sample);
    assert_eq!(snap.leaf_state, "Fault");
    assert_eq!(collect_actions(acts, n), vec!["on_enter_fault"]);

    let (snap, acts, n, _, _) = rt.step_and_collect(HsmEvent::ButtonPressed);
    assert_eq!(snap.leaf_state, "Idle");
    assert_eq!(collect_actions(acts, n), vec!["on_enter_idle"]);
}

#[test]
fn sample_error_retry_budget_trips_fault_on_fifth_error() {
    let mut rt = HsmRuntime::new(0);
    let _ = rt.drain_actions();
    let _ = rt.step_and_collect(HsmEvent::ButtonPressed);

    for faults in 1..=4 {
        rt.set_slot("faults", faults).expect("faults slot");
        let (snap, _, _, _, _) = rt.step_and_collect(HsmEvent::SampleError);
        assert_eq!(snap.leaf_state, "Running");
    }

    rt.set_slot("faults", 5).expect("faults slot");
    let (snap, acts, n, _, _) = rt.step_and_collect(HsmEvent::SampleError);
    assert_eq!(snap.leaf_state, "Fault");
    assert_eq!(collect_actions(acts, n), vec!["on_enter_fault"]);
}

#[test]
fn supervisor_status_code_and_name_roundtrip() {
    for (leaf, expected_code, expected_label) in [
        ("Idle", 0u8, b"Idle".as_slice()),
        ("Running", 1u8, b"Running".as_slice()),
        ("LowPower", 2u8, b"LowPower".as_slice()),
        ("Fault", 3u8, b"Fault".as_slice()),
    ] {
        let code = supervisor_status_code(leaf);
        assert_eq!(code, expected_code, "code mismatch for {leaf}");
        assert_eq!(status_name(code), expected_label, "label mismatch for {leaf}");
    }
    assert_eq!(supervisor_status_code("SomethingElse"), 255);
    assert_eq!(status_name(255), b"Unknown");
}

#[test]
fn fault_counter_resets_across_running_lifecycles() {
    let mut drv = SupervisorDriver::new();
    let (init_acts, init_n) = drv.drain_initial_actions();
    assert_eq!(collect_actions(init_acts, init_n), vec!["on_enter_idle"]);

    // Enter Running and accumulate 4 SampleErrors (below the 5-error threshold).
    let (snap, _, _) = drv.step_app_event(AppEvent::ButtonPressed).expect("handled");
    assert_eq!(snap.leaf_state, "Running");
    for _ in 0..4 {
        let (snap, _, _) = drv.step_app_event(AppEvent::SampleError).expect("handled");
        assert_eq!(snap.leaf_state, "Running");
    }

    // Stop to Idle and restart Running: fault counter must reset to 0.
    let (snap, _, _) = drv.step_app_event(AppEvent::ButtonPressed).expect("handled");
    assert_eq!(snap.leaf_state, "Idle");
    let (snap, _, _) = drv.step_app_event(AppEvent::ButtonPressed).expect("handled");
    assert_eq!(snap.leaf_state, "Running");

    // 1st SampleError of the fresh run must NOT trip Fault; 5th must trip Fault.
    for _ in 0..4 {
        let (snap, _, _) = drv.step_app_event(AppEvent::SampleError).expect("handled");
        assert_eq!(snap.leaf_state, "Running");
    }
    let (snap, acts, n) = drv.step_app_event(AppEvent::SampleError).expect("handled");
    assert_eq!(snap.leaf_state, "Fault");
    assert_eq!(collect_actions(acts, n), vec!["on_enter_fault"]);
}
