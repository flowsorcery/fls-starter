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

    #[derive(Debug, PartialEq)]
    enum JsonVal {
        Null,
        Bool(bool),
        Num(String),
        Str(String),
        Arr(Vec<JsonVal>),
        Obj(Vec<(String, JsonVal)>),
    }

    impl JsonVal {
        fn get(&self, key: &str) -> Option<&JsonVal> {
            match self {
                Self::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
                _ => None,
            }
        }

        fn as_str(&self) -> Option<&str> {
            match self {
                Self::Str(s) => Some(s.as_str()),
                _ => None,
            }
        }

        fn as_arr(&self) -> Option<&[JsonVal]> {
            match self {
                Self::Arr(items) => Some(items.as_slice()),
                _ => None,
            }
        }
    }

    struct JsonParser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> JsonParser<'a> {
        fn parse(src: &'a str) -> Result<JsonVal, String> {
            let mut p = Self {
                bytes: src.as_bytes(),
                pos: 0,
            };
            let val = p.parse_value()?;
            p.skip_ws();
            if p.pos != p.bytes.len() {
                return Err(format!("trailing bytes at offset {}", p.pos));
            }
            Ok(val)
        }

        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
        }

        fn peek(&mut self) -> Option<u8> {
            self.skip_ws();
            self.bytes.get(self.pos).copied()
        }

        fn expect(&mut self, expected: u8) -> Result<(), String> {
            self.skip_ws();
            match self.bytes.get(self.pos).copied() {
                Some(b) if b == expected => {
                    self.pos += 1;
                    Ok(())
                }
                other => Err(format!("expected {:?}, got {:?}", expected as char, other)),
            }
        }

        fn parse_value(&mut self) -> Result<JsonVal, String> {
            match self.peek() {
                Some(b'{') => self.parse_obj(),
                Some(b'[') => self.parse_arr(),
                Some(b'"') => self.parse_str().map(JsonVal::Str),
                Some(b't') => self.consume_lit(b"true").map(|()| JsonVal::Bool(true)),
                Some(b'f') => self.consume_lit(b"false").map(|()| JsonVal::Bool(false)),
                Some(b'n') => self.consume_lit(b"null").map(|()| JsonVal::Null),
                Some(b) if b == b'-' || b.is_ascii_digit() => self.parse_num(),
                other => Err(format!("unexpected token at {}: {:?}", self.pos, other)),
            }
        }

        fn consume_lit(&mut self, lit: &[u8]) -> Result<(), String> {
            self.skip_ws();
            if self.bytes[self.pos..].starts_with(lit) {
                self.pos += lit.len();
                Ok(())
            } else {
                Err(format!("invalid literal at {}", self.pos))
            }
        }

        fn parse_str(&mut self) -> Result<String, String> {
            self.expect(b'"')?;
            let mut out = String::new();
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                self.pos += 1;
                if b == b'"' {
                    return Ok(out);
                }
                if b == b'\\' {
                    let esc = *self.bytes.get(self.pos).ok_or("unterminated escape")?;
                    self.pos += 1;
                    out.push(match esc {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        other => other as char,
                    });
                } else {
                    out.push(b as char);
                }
            }
            Err("unterminated string".to_string())
        }

        fn parse_num(&mut self) -> Result<JsonVal, String> {
            self.skip_ws();
            let start = self.pos;
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E') {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let raw = std::str::from_utf8(&self.bytes[start..self.pos])
                .map_err(|e| e.to_string())?
                .to_string();
            Ok(JsonVal::Num(raw))
        }

        fn parse_arr(&mut self) -> Result<JsonVal, String> {
            self.expect(b'[')?;
            let mut items = Vec::new();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(JsonVal::Arr(items));
            }
            loop {
                items.push(self.parse_value()?);
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b']') => {
                        self.pos += 1;
                        return Ok(JsonVal::Arr(items));
                    }
                    other => return Err(format!("expected ',' or ']', got {:?}", other)),
                }
            }
        }

        fn parse_obj(&mut self) -> Result<JsonVal, String> {
            self.expect(b'{')?;
            let mut entries = Vec::new();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(JsonVal::Obj(entries));
            }
            loop {
                let key = self.parse_str()?;
                self.expect(b':')?;
                let val = self.parse_value()?;
                entries.push((key, val));
                match self.peek() {
                    Some(b',') => self.pos += 1,
                    Some(b'}') => {
                        self.pos += 1;
                        return Ok(JsonVal::Obj(entries));
                    }
                    other => return Err(format!("expected ',' or '}}', got {:?}", other)),
                }
            }
        }
    }

    fn net_endpoints<'a>(root: &'a JsonVal, net_name: &str) -> Vec<&'a str> {
        let nets = root.get("nets").and_then(JsonVal::as_arr).expect("nets array");
        let net = nets
            .iter()
            .find(|n| n.get("name").and_then(JsonVal::as_str) == Some(net_name))
            .unwrap_or_else(|| panic!("missing net {net_name}"));
        net.get("endpoints")
            .and_then(JsonVal::as_arr)
            .expect("endpoints array")
            .iter()
            .map(|e| e.as_str().expect("string endpoint"))
            .collect()
    }

    fn part_binding<'a>(root: &'a JsonVal, designator: &str, part_pin: &str) -> &'a str {
        let parts = root.get("parts").and_then(JsonVal::as_arr).expect("parts array");
        let part = parts
            .iter()
            .find(|p| p.get("designator").and_then(JsonVal::as_str) == Some(designator))
            .unwrap_or_else(|| panic!("missing part {designator}"));
        let bindings = part
            .get("bindings")
            .and_then(JsonVal::as_arr)
            .expect("bindings array");
        bindings
            .iter()
            .find(|b| b.get("part_pin").and_then(JsonVal::as_str) == Some(part_pin))
            .and_then(|b| b.get("mcu_signal"))
            .and_then(JsonVal::as_str)
            .unwrap_or_else(|| panic!("missing binding {designator}-{part_pin}"))
    }

    #[test]
    fn test_default_board_flsboard_json_led_resistor_netlist_valid() {
        let raw = include_str!("../../board.flsboard.json");
        let root = JsonParser::parse(raw).expect("valid board.flsboard.json");

        assert_eq!(
            root.get("board_slug").and_then(JsonVal::as_str),
            Some(generated_pins::BOARD_SLUG)
        );
        assert_eq!(
            root.get("revision").and_then(JsonVal::as_str),
            Some(generated_pins::BOARD_REV)
        );
        assert_eq!(
            root.get("mcu_family").and_then(JsonVal::as_str),
            Some(generated_pins::MCU_FAMILY)
        );

        // LED1 must be wired in series through R1 (never directly to IO4).
        assert_eq!(part_binding(&root, "R1", "1"), "IO4");
        assert_eq!(part_binding(&root, "R1", "2"), "NET_LED1_ANODE");
        assert_eq!(part_binding(&root, "LED1", "A"), "NET_LED1_ANODE");
        assert_eq!(part_binding(&root, "LED1", "K"), "GND");

        let drv = net_endpoints(&root, "NET_LED1_DRV");
        assert!(drv.contains(&"U1-IO4"), "NET_LED1_DRV missing U1-IO4: {drv:?}");
        assert!(drv.contains(&"R1-1"), "NET_LED1_DRV missing R1-1: {drv:?}");
        assert!(!drv.contains(&"LED1-A"), "LED1-A must not bypass R1: {drv:?}");

        let anode = net_endpoints(&root, "NET_LED1_ANODE");
        assert!(anode.contains(&"R1-2"), "NET_LED1_ANODE missing R1-2: {anode:?}");
        assert!(anode.contains(&"LED1-A"), "NET_LED1_ANODE missing LED1-A: {anode:?}");

        let gnd = net_endpoints(&root, "GND");
        assert!(gnd.contains(&"LED1-K"), "GND missing LED1-K: {gnd:?}");
    }
}
