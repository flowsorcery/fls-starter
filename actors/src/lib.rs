//! Pure Layer 4 hierarchical state machines and typed message vocabulary.
//!
//! This crate has ZERO HAL dependencies and zero pin names — it compiles and
//! runs host tests directly via `cargo test -p fls-actors`.

#![cfg_attr(not(test), no_std)]

use statig::prelude::*;

/// Logical moment events produced by Layer 2 tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEvent {
    /// Primary user button press (`button1_pressed`).
    Button1Pressed,
    /// Periodic keepalive tick.
    Heartbeat,
}

impl AppEvent {
    /// Canonical event name matching `board.flsboard.json` / `generated_pins.rs`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Button1Pressed => "button1_pressed",
            Self::Heartbeat => "heartbeat",
        }
    }
}

/// Typed hardware worker commands emitted from Layer 4 actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerCommand {
    SetLed1(bool),
}

/// Translate an emitted statechart action name into a hardware worker command.
pub fn action_to_command(action: &str) -> Option<WorkerCommand> {
    match action {
        "led1_on" => Some(WorkerCommand::SetLed1(true)),
        "led1_off" => Some(WorkerCommand::SetLed1(false)),
        _ => None,
    }
}

/// Pure context passed to [`BoardSm`] during synchronous transitions.
#[derive(Default)]
pub struct ActorContext {
    last_action: Option<&'static str>,
}

impl ActorContext {
    fn record_action(&mut self, action: &'static str) {
        self.last_action = Some(action);
    }

    pub fn take_last_action(&mut self) -> Option<&'static str> {
        self.last_action.take()
    }
}

#[derive(Default)]
struct BoardSm;

#[state_machine(
    initial = "State::idle_off()",
    state(derive(Clone, Copy, Debug, PartialEq, Eq))
)]
impl BoardSm {
    #[state(entry_action = "on_enter_idle_off")]
    fn idle_off(context: &mut ActorContext, event: &AppEvent) -> Outcome<State> {
        let _ = context;
        match event {
            AppEvent::Button1Pressed => Transition(State::active_on()),
            AppEvent::Heartbeat => Handled,
        }
    }

    #[action]
    fn on_enter_idle_off(context: &mut ActorContext) {
        context.record_action("led1_off");
    }

    #[state(entry_action = "on_enter_active_on")]
    fn active_on(context: &mut ActorContext, event: &AppEvent) -> Outcome<State> {
        let _ = context;
        match event {
            AppEvent::Button1Pressed => Transition(State::idle_off()),
            AppEvent::Heartbeat => Handled,
        }
    }

    #[action]
    fn on_enter_active_on(context: &mut ActorContext) {
        context.record_action("led1_on");
    }
}

/// Host-testable Layer 4 driver wrapping the `statig` [`BoardSm`] state machine.
pub struct BoardActor {
    machine: statig::blocking::InitializedStateMachine<BoardSm>,
    context: ActorContext,
}

impl Default for BoardActor {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardActor {
    /// Construct and enter the initial state (`IdleOff`, emitting `led1_off`).
    pub fn new() -> Self {
        let mut context = ActorContext::default();
        let machine = BoardSm::default().uninitialized_state_machine().init_with_context(&mut context);
        Self { machine, context }
    }

    /// Current leaf state name.
    pub fn state_name(&self) -> &'static str {
        match self.machine.state() {
            State::IdleOff {} => "IdleOff",
            State::ActiveOn {} => "ActiveOn",
        }
    }

    /// Drain the initial entry action emitted on startup.
    pub fn take_initial_action(&mut self) -> Option<&'static str> {
        self.context.take_last_action()
    }

    /// Step the state machine with one moment event and return any emitted action.
    pub fn handle(&mut self, event: AppEvent) -> Option<&'static str> {
        self.context.last_action = None;
        self.machine.handle_with_context(&event, &mut self.context);
        self.context.take_last_action()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fls_boards::generated_pins;

    #[test]
    fn test_board_profile_pins_exposed_to_actors() {
        assert_eq!(generated_pins::BOARD_SLUG, "esp32s3-devkit-template");
        assert_eq!(generated_pins::BOARD_REV, "r1");
        assert_eq!(generated_pins::MCU_FAMILY, "esp32s3");
        assert!(!generated_pins::NETLIST_SHA256.is_empty());
        assert_eq!(generated_pins::EXPOSED_EVENTS, &[AppEvent::Button1Pressed.as_str()]);
        assert_eq!(generated_pins::EXPOSED_ACTIONS, &["led1_on", "led1_off"]);

        let mut actor = BoardActor::new();
        assert_eq!(actor.state_name(), "IdleOff");
        assert_eq!(actor.take_initial_action(), Some("led1_off"));

        let on_action = actor.handle(AppEvent::Button1Pressed);
        assert_eq!(on_action, Some("led1_on"));
        assert_eq!(actor.state_name(), "ActiveOn");
        assert_eq!(action_to_command(on_action.unwrap()), Some(WorkerCommand::SetLed1(true)));

        let off_action = actor.handle(AppEvent::Button1Pressed);
        assert_eq!(off_action, Some("led1_off"));
        assert_eq!(actor.state_name(), "IdleOff");
        assert_eq!(action_to_command(off_action.unwrap()), Some(WorkerCommand::SetLed1(false)));
    }

    #[test]
    fn test_heartbeat_preserves_current_state_without_action() {
        let mut actor = BoardActor::new();
        let _ = actor.take_initial_action();

        assert_eq!(actor.handle(AppEvent::Heartbeat), None);
        assert_eq!(actor.state_name(), "IdleOff");

        assert_eq!(actor.handle(AppEvent::Button1Pressed), Some("led1_on"));
        assert_eq!(actor.handle(AppEvent::Heartbeat), None);
        assert_eq!(actor.state_name(), "ActiveOn");
    }
}
