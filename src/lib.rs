//! Candela Desktop.
//!
//! Three layers, dependencies point down:
//!
//! - [`domain`] — pure types and state transitions. No file, network, process
//!   or UI types.
//! - [`services`] — every side effect, and the parsing of untrusted input into
//!   domain values.
//! - [`ui`] — GPUI views. Reads state, sends intents, performs no IO.

pub mod domain;
pub mod protos;
pub mod services;
pub mod ui;
