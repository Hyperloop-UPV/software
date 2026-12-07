//! The station backend's modules.
//!
//! Every module lives here, so that each one compiles and is tested on its
//! own. `main.rs` only reads the flags, the configuration and the ADJ, and
//! hands them to [`vehicle`], which starts and connects the rest.
//!
//! - [`config`]: the JSON configuration file (see `src/config/README.md`).
//! - [`event`]: the communication between the modules (see
//!   `src/event/README.md`).
//! - [`http`]: the HTTP API (ADJ catalogs and the WebSocket upgrade).
//! - [`logging`]: recording configuration, sessions, and event consumption.
//! - [`payload`]: the messages that travel over the WebSocket.
//! - [`pipeline`]: turns what `event` routes into what the front shows (see
//!   `src/pipeline/README.md`).
//! - [`vehicle`]: builds, starts and stops every module (see
//!   `src/vehicle/README.md`).
//! - [`websocket`]: the broker and the connections with the frontends.

pub mod config;
pub mod event;
pub mod http;
pub mod logging;
pub mod payload;
pub mod pipeline;
pub mod vehicle;
pub mod websocket;
