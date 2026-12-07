//! Backend and recording-session `logger_settings.json` metadata.
//!
//! Backend settings in `others/` contain `logger_version`, `adj_commit_hash`,
//! `time_unit` and `date`, where `date` matches the backend startup directory
//! name.
//! Time units match the frontend: `ns`, `us`, `ms`, `s`; its default is `us`.
//! CSV instants are integers in the chosen unit.
//! Session settings preserve that metadata, replace `date` with the session
//! directory name and add `selected_variables`. The representation of that
//! selection remains to be defined.
//!
//! Settings are written through `software_core::logger::write_json`.
//! The metadata schema can grow independently of the frontend integration.

use std::{path::PathBuf, time::Duration};

use serde::{Deserialize, Serialize};

/// Where and in which unit recordings are written: built from the
/// `"logging"` object of station's configuration file (`crate::config`).
///
/// Relative and empty paths are resolved against the backend's working
/// directory, matching the old backend. `logger/` is added to this path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Unit of all elapsed instants recorded during a session.
    pub time_unit: TimeUnit,
    /// Directory that will contain `logger/<backend_start>/`.
    pub logging_path: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            time_unit: TimeUnit::default(),
            logging_path: PathBuf::from("."),
        }
    }
}

/// Time units supported by the frontend. Sub-unit fractions are truncated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeUnit {
    /// Nanoseconds.
    #[serde(rename = "ns")]
    Nanoseconds,
    /// Microseconds, the frontend's default.
    #[default]
    #[serde(rename = "us")]
    Microseconds,
    /// Milliseconds.
    #[serde(rename = "ms")]
    Milliseconds,
    /// Seconds.
    #[serde(rename = "s")]
    Seconds,
}

impl TimeUnit {
    /// Converts elapsed time to an integer without narrowing or floating point.
    pub fn convert(self, elapsed: Duration) -> u128 {
        match self {
            Self::Nanoseconds => elapsed.as_nanos(),
            Self::Microseconds => elapsed.as_micros(),
            Self::Milliseconds => elapsed.as_millis(),
            Self::Seconds => u128::from(elapsed.as_secs()),
        }
    }
}

/// Version of the recording format, written as `logger_version` so a reader
/// can tell this logger's files from older ones.
pub const LOGGER_VERSION: &str = "2";

/// Metadata common to backend runs and logging sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Version of the recording format: [`LOGGER_VERSION`].
    pub logger_version: String,
    /// Commit of the ADJ used by the backend.
    pub adj_commit_hash: String,
    /// Unit for the CSV `instant` fields.
    pub time_unit: TimeUnit,
    /// Start date, matching the owning directory's name.
    pub date: String,
}
