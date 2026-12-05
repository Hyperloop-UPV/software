//! The station backend's modules.
//!
//! Every module lives here, so that each one compiles and is tested on its
//! own while it is being built, whether or not `main` wires it in yet.
//! `main.rs` only starts them and connects them.
//!
//! - [`event`]: the communication between the modules (see
//!   `src/event/README.md`).
//! - [`http`]: the HTTP API (ADJ catalogs and the WebSocket upgrade).

pub mod event;
pub mod http;
pub mod payload;
mod vehicle;
pub mod websocket;

pub mod pipeline;

