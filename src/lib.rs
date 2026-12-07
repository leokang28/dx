//! M0: immutable facts, point-in-time inputs, and durable replay.
#[cfg(test)]
extern crate self as dx;
pub mod api;
pub mod application;
pub mod cli;
pub mod domain;
pub mod infrastructure;
pub const BUILD_FINGERPRINT: &str = env!("DX_BUILD_FINGERPRINT");
