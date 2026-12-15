//! Auto-generated pin & board profile bindings from `board.flsboard.json`.
//!
//! Replaced atomically by `fls-pcb` (`flowctl pcb generate` / `flowctl pcb sync`).
//! All physical pin numbers remain strictly inside `boards/` (four-layer Rule L5).

/// Stable board slug from `board.flsboard.json`.
pub const BOARD_SLUG: &str = "esp32s3-devkit-template";
/// Board hardware revision identifier (`r1`, `r2`, ...).
pub const BOARD_REV: &str = "r1";
/// Target Embassy MCU family identifier (`esp32s3`, `esp32c6`, `rp2350`, ...).
pub const MCU_FAMILY: &str = "esp32s3";
/// Canonical SHA-256 of the board's sorted logical netlist.
pub const NETLIST_SHA256: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// Primary status LED output GPIO (`LED1`).
pub const LED1_PIN: u8 = 4;
/// Primary user button input GPIO (`SW1`, active-low with pull-up).
pub const BTN1_PIN: u8 = 5;
/// Primary I2C0 SDA GPIO (`J1` / on-board I2C sensors).
pub const I2C0_SDA_PIN: u8 = 8;
/// Primary I2C0 SCL GPIO (`J1` / on-board I2C sensors).
pub const I2C0_SCL_PIN: u8 = 9;

/// Event vocabulary exposed by this board profile to Layer 4 actors.
pub const EXPOSED_EVENTS: &[&str] = &["button1_pressed"];
/// Action vocabulary emitted by Layer 4 actors for this board profile.
pub const EXPOSED_ACTIONS: &[&str] = &["led1_on", "led1_off"];
