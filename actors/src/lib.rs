//! Platform-agnostic state machines, message types, and device shadow domain.
//!
//! This crate has ZERO HAL dependencies — it compiles on a host PC for testing.
//! Statechart sources live in `smc/*.smc`; `actors/build.rs` stages each
//! compiled `smc/*.smct` into `$OUT_DIR/<name>.rs`.
//!
//! Run host tests: `cargo test -p fls-actors` (no target needed).

#![cfg_attr(not(test), no_std)]

pub mod messages;
pub mod shadow_agent;

#[allow(
    dead_code,
    unused_variables,
    unused_mut,
    non_camel_case_types,
    non_snake_case,
    clippy::too_many_arguments,
    clippy::type_complexity
)]
pub mod supervisor {
    include!(concat!(env!("OUT_DIR"), "/supervisor.rs"));
}

#[allow(
    dead_code,
    unused_variables,
    unused_mut,
    non_camel_case_types,
    non_snake_case,
    clippy::too_many_arguments,
    clippy::type_complexity
)]
pub mod indicator {
    include!(concat!(env!("OUT_DIR"), "/indicator.rs"));
}

#[allow(
    dead_code,
    unused_variables,
    unused_mut,
    non_camel_case_types,
    non_snake_case,
    clippy::too_many_arguments,
    clippy::type_complexity
)]
pub mod shadow {
    include!(concat!(env!("OUT_DIR"), "/shadow.rs"));
}

// flowctl:hsm-modules

pub use messages::{
    indicator_action_to_command, route_supervisor_action, status_name, supervisor_status_code,
    AppEvent, SupervisorDriver, WorkerCommand,
};
pub use shadow_agent::*;
// flowctl:hsm-exports
