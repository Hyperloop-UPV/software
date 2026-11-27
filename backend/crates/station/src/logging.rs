//! Backend recording policy, built on `software_core::logger`.
//!
//! Configuration, run directories, session metadata and clocks are implemented.
//! Recording, the writer and frontend integration are not implemented yet.
//! File writing stays in `software_core::logger`; this module decides what
//! to record, where it belongs and when to flush it.
//! The full specification and pending decisions are in `logging/README.md`.
//!
//! Planned lifecycle:
//! - At backend startup, create a `YYYY-MM-DDTHH-MM-SS` directory and its
//!   `others/` directory for the ADJ validator output, settings and JSONL trace.
//! - `play` prepares a new recording session and enables event admission.
//! - `stop` stops admission, drains accepted events and closes session files.
//! - `emergency_stop` performs the same drain on frontend disconnection or
//!   backend shutdown. Backend shutdown also finishes the writer and flushes
//!   the backend trace; frontend disconnection must allow a later session.
//!
//! Session state, event admission and stop ordering must be coordinated so
//! that an accepted event cannot leak into a later session. The frontend
//! receives success only after the requested transition has completed.

mod data;
mod error;
mod event;
mod messages;
mod order;
mod protections;
mod session;
mod settings;
mod writer;

pub use error::Error;
pub use session::{BackendRun, Session};
pub use settings::{Config, Settings, TimeUnit};

#[cfg(test)]
mod tests;
