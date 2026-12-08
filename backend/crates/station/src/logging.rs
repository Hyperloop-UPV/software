//! Backend recording policy, built on `software_core::logger`.
//!
//! Configuration, session metadata, CSV recording, event consumption and the
//! dedicated writer are implemented. Frontend and startup integration remain
//! the application's responsibility.
//! File writing stays in `software_core::logger`; this module decides what
//! to record, where it belongs and when to flush it.
//! The full specification and pending decisions are in `logging/README.md`.
//!
//! Lifecycle:
//! - At backend startup, create a `YYYY-MM-DDTHH-MM-SS` directory and its
//!   `others/` directory for the ADJ validator output, settings and JSONL trace.
//! - `play` prepares a new recording session after discarding inactive backlog.
//! - `stop` drains the ready input prefix up to its reception-time cutoff,
//!   flushes buffers and closes session files.
//! - `emergency_stop` performs the same drain on frontend disconnection or
//!   backend shutdown. Backend shutdown also finishes the writer and flushes
//!   the backend trace; frontend disconnection must allow a later session.
//!
//! The writer owns session state and consumes event's existing bounded channel
//! directly. Independent lifecycle controls remain usable when data is full.
//! Async controls return after their transition completes; observers receive
//! status snapshots through a watch channel. Input stays open between sessions.

mod catalog;
mod commands;
mod control;
mod data;
mod error;
mod messages;
mod order;
mod output;
mod protections;
mod service;
mod session;
mod settings;
mod status;
mod writer;

#[cfg(test)]
mod test_support;

pub use crate::event::ToLogging;
pub use commands::serve_commands;
pub use error::Error;
pub use service::Logging;
pub use session::{BackendRun, MeasurementKey, Session, SessionId, SessionSelection};
pub use settings::{Config, LOGGER_VERSION, Settings, TimeUnit};
pub use status::{Phase, SessionInfo, Status, StatusReceiver, StopReason, StopReport};
pub use writer::WriterOptions;

#[cfg(test)]
mod tests {

    use super::{Config, TimeUnit};
    use serde_json::json;
    use std::time::Duration;

    type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

    #[test]
    fn config_matches_frontend_units_and_rejects_unknown_units() -> TestResult {
        let units = [
            ("ns", TimeUnit::Nanoseconds),
            ("us", TimeUnit::Microseconds),
            ("ms", TimeUnit::Milliseconds),
            ("s", TimeUnit::Seconds),
        ];
        for (name, unit) in units {
            let config: Config =
                serde_json::from_value(json!({ "time_unit": name, "logging_path": "recordings" }))?;
            assert_eq!(config.time_unit, unit);
            assert_eq!(serde_json::to_value(unit)?, json!(name));
        }
        assert!(serde_json::from_value::<Config>(json!({ "time_unit": "minutes" })).is_err());
        assert_eq!(
            serde_json::from_value::<Config>(json!({}))?,
            Config::default()
        );
        Ok(())
    }

    #[test]
    fn integer_conversion_truncates_fractions_without_overflow() {
        let elapsed = Duration::new(2, 35_123_456);
        assert_eq!(TimeUnit::Seconds.convert(elapsed), 2);
        assert_eq!(TimeUnit::Milliseconds.convert(elapsed), 2035);
        assert_eq!(TimeUnit::Microseconds.convert(elapsed), 2_035_123);
        assert_eq!(TimeUnit::Nanoseconds.convert(elapsed), 2_035_123_456);
        assert_eq!(
            TimeUnit::Nanoseconds.convert(Duration::MAX),
            Duration::MAX.as_nanos()
        );
    }
}
