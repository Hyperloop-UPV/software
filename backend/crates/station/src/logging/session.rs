//! Recording session paths, identity, clock and lifecycle state.
//!
//! Every successful `play` starts a separate session directory named
//! `YYYY-MM-DDTHH-MM-SS` below the backend startup directory. Each session has
//! `logger_settings.json` and `data/`, `protections/`, `order/`, `messages/`.
//!
//! The session's SystemTime origin is subtracted from event's reception or
//! order-confirmation time to obtain elapsed instants in the configured unit.
//! These follow the machine's calendar clock, including any clock adjustments.
//! The first event need not occur at zero. A new session with an existing
//! directory name overwrites it without retaining files from its old selection.
//!
//! Planned states: inactive, starting, recording and stopping. A normal stop
//! preserves the backend-wide `others/` files for subsequent sessions.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use jiff::Timestamp;
use serde::Serialize;
use serde_json::Value;
use software_core::logger::write_json;
use software_core::model::{AdjId, BoardId};

use super::{
    Config, Error, Settings,
    catalog::{Catalog, validate_name},
    settings::LOGGER_VERSION,
};

/// Selected measurements use native ADJ IDs; file labels are resolved separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MeasurementKey {
    pub board: BoardId,
    pub measurement_id: AdjId,
}

/// Resolved session selection, independent of the pending control-channel schema.
#[derive(Debug, Clone)]
pub struct SessionSelection {
    pub measurements: Vec<MeasurementKey>,
    pub connected_boards: Vec<BoardId>,
    pub selected_variables: Value,
}

impl SessionSelection {
    pub(super) fn validate(&self, catalog: &Catalog) -> Result<(), Error> {
        for variable in &self.measurements {
            validate_name(&catalog.board(variable.board)?.name)?;
            validate_name(
                &catalog
                    .measurement(variable.board, variable.measurement_id)?
                    .alias,
            )?;
        }
        for &board in &self.connected_boards {
            validate_name(&catalog.board(board)?.name)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionId(pub(super) u64);

impl SessionId {
    pub fn get(self) -> u64 {
        self.0
    }
}

/// Writer-private stamp derived from notification reception or OrderSent's
/// TCP confirmation time, as supplied by event.
#[derive(Debug, Clone, Copy)]
pub(super) struct RecordTime {
    pub instant: u128,
    pub wall_time: Timestamp,
}

const SETTINGS_FILE: &str = "logger_settings.json";

/// Directory and metadata for one backend execution.
///
/// This is filesystem preparation, not the recording service: it does not
/// start a writer, open CSVs or implement `play`/`stop`. The recording service
/// must close the previous session before preparing a replacement.
#[derive(Debug)]
pub struct BackendRun {
    directory: PathBuf,
    settings: Settings,
}

impl BackendRun {
    /// Creates a run directory with the current date and backend metadata.
    ///
    /// Blocking: call during startup or on the writer thread.
    pub fn new(config: Config, adj_commit_hash: impl Into<String>) -> Result<Self, Error> {
        Self::new_at(config, adj_commit_hash, Timestamp::now())
    }

    /// Uses a startup time captured by the caller, before ADJ acquisition.
    ///
    /// Dates use `Europe/Madrid`, including its daylight-saving rules. A run
    /// directory that already exists is an error rather than a shared run.
    pub fn new_at(
        config: Config,
        adj_commit_hash: impl Into<String>,
        started_at: Timestamp,
    ) -> Result<Self, Error> {
        let date = directory_date(started_at)?;
        let root = if config.logging_path.is_absolute() {
            config.logging_path
        } else {
            let cwd = std::env::current_dir().map_err(|source| Error::Io {
                operation: "resolve the working directory",
                path: config.logging_path.clone(),
                source,
            })?;
            cwd.join(config.logging_path)
        }
        .join("logger");

        create_directories(&root)?;
        let directory = root.join(&date);
        fs::create_dir(&directory).map_err(|source| Error::Io {
            operation: "create the backend run directory",
            path: directory.clone(),
            source,
        })?;

        let settings = Settings {
            logger_version: LOGGER_VERSION.to_owned(),
            adj_commit_hash: adj_commit_hash.into(),
            time_unit: config.time_unit,
            date,
        };
        write_json(directory.join("others").join(SETTINGS_FILE), &settings)?;
        tracing::debug!(directory = %directory.display(), "backend run directory created");
        Ok(Self {
            directory,
            settings,
        })
    }

    /// Absolute path of `logger/<backend_start>/`.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Metadata written in `others/logger_settings.json`.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Prepares session directories and settings using the current time.
    ///
    /// `selected_variables` is serialized unchanged, leaving its schema to
    /// the application layer. No WebSocket event or payload type is required.
    /// This performs blocking filesystem work and overwrites a previous
    /// session with the same timestamp. The caller must finish that session
    /// and close all of its files first.
    pub fn prepare_session(
        &mut self,
        selected_variables: impl Serialize,
    ) -> Result<Session, Error> {
        self.prepare_session_at(selected_variables, Timestamp::now())
    }

    /// Use the same startup timestamp for the directory, metadata and time origin.
    fn prepare_session_at(
        &mut self,
        selected_variables: impl Serialize,
        started_at: Timestamp,
    ) -> Result<Session, Error> {
        // Validate serialization before removing any existing session.
        let selected_variables = serde_json::to_value(selected_variables)?;
        let mut settings = self.settings.clone();
        settings.date = directory_date(started_at)?;
        let directory = self.directory.join(&settings.date);

        match fs::symlink_metadata(&directory) {
            Ok(metadata) if metadata.is_dir() => {
                tracing::warn!(directory = %directory.display(),
                    "a session started in the same second already exists; replacing it");
                fs::remove_dir_all(&directory).map_err(|source| Error::Io {
                    operation: "replace the previous session directory",
                    path: directory.clone(),
                    source,
                })?;
            }
            Ok(_) => return Err(Error::InvalidSessionPath(directory)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => {
                return Err(Error::Io {
                    operation: "inspect the session directory",
                    path: directory,
                    source,
                });
            }
        }

        for name in ["data", "protections", "order", "messages"] {
            create_directories(&directory.join(name))?;
        }
        let metadata = SessionSettings {
            settings,
            selected_variables,
        };
        write_json(directory.join(SETTINGS_FILE), &metadata)?;
        tracing::debug!(directory = %directory.display(), "session directory prepared");

        Ok(Session {
            directory,
            metadata,
            wall_origin: started_at.into(),
        })
    }
}

/// Prepared session metadata and calendar time origin; no CSVs are open yet.
#[derive(Debug)]
pub struct Session {
    directory: PathBuf,
    metadata: SessionSettings,
    wall_origin: SystemTime,
}

#[derive(Debug, Serialize)]
struct SessionSettings {
    #[serde(flatten)]
    settings: Settings,
    selected_variables: Value,
}

impl Session {
    pub(super) fn wall_origin(&self) -> SystemTime {
        self.wall_origin
    }
    /// Absolute path of the session directory.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Common metadata, with the session's start date.
    pub fn settings(&self) -> &Settings {
        &self.metadata.settings
    }

    /// Selection serialized unchanged into this session's metadata.
    pub fn selected_variables(&self) -> &Value {
        &self.metadata.selected_variables
    }
}

fn directory_date(timestamp: Timestamp) -> Result<String, Error> {
    Ok(timestamp
        .in_tz("Europe/Madrid")?
        .strftime("%Y-%m-%dT%H-%M-%S")
        .to_string())
}

fn create_directories(path: &Path) -> Result<(), Error> {
    fs::create_dir_all(path).map_err(|source| Error::Io {
        operation: "create logging directories",
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests;
