//! Station's configuration file: a JSON object, read once at startup.
//!
//! This module owns the file's shape and turns each part into the type the
//! module it configures takes ([`EventConfig`], [`pipeline::Config`],
//! [`logging::Config`], [`WriterOptions`]...). Those modules, and
//! `core::net`, never read a file themselves. What needs the ADJ as well
//! (addresses and ports for UDP, TCP and SNTP) is put together by
//! [`crate::vehicle`].
//!
//! `tcp.boards` is the only field that must be given; every other field
//! falls back to the value [`Config::new`] uses. Unknown fields are refused,
//! so that a typo does not silently leave a default in place. Times are
//! integers in milliseconds (`_ms`) or seconds (`_s`).
//!
//! Fault propagation and the ADJ branch are not here: they are command-line
//! flags. Every field, with its default, is listed in `config/README.md`.

use std::fs;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroU32;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use software_core::net::tcp::Backoff;
use software_core::net::tcp::OsKeepAlive;

use crate::event::EventConfig;
use crate::logging::{self, TimeUnit, WriterOptions};
use crate::pipeline;

#[cfg(test)]
mod tests;

/// Why the configuration file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file could not be read: missing, unreadable...
    #[error("could not read the configuration file {path}")]
    Read {
        /// The file that was asked for.
        path: PathBuf,
        /// What the OS answered.
        #[source]
        source: io::Error,
    },
    /// The file is not valid JSON, misses `tcp.boards`, has an unknown
    /// field or a value of the wrong type. The source says where.
    #[error("the configuration file {path} is not valid")]
    Parse {
        /// The file that was read.
        path: PathBuf,
        /// What is wrong with it, with its line and column.
        #[source]
        source: serde_json::Error,
    },
    /// A parsed setting fails a validation rule.
    #[error("{field} has invalid value {value}. {reason}")]
    InvalidValue {
        field: &'static str,
        value: String,
        reason: &'static str,
    },
}

/// Reads, parses and validates the configuration file at `path`.
///
/// Blocking: call it before tokio starts.
///
/// # Errors
///
/// [`ConfigError::Read`] if the file cannot be read, [`ConfigError::Parse`]
/// for invalid JSON or structure, or [`ConfigError::InvalidValue`] if a
/// parsed setting fails validation.
pub fn load(path: &Path) -> Result<Config, ConfigError> {
    let text = fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let config: Config = serde_json::from_str(&text).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source,
    })?;
    config.validate()?;
    Ok(config)
}

/// The whole configuration file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The TCP clients: which boards, and how to connect to them. Required,
    /// since `tcp.boards` is.
    pub tcp: TcpSection,
    /// The UDP socket.
    #[serde(default)]
    pub udp: UdpSection,
    /// Where HTTP (ADJ catalogs and the WebSocket endpoint) is served.
    #[serde(default)]
    pub http: HttpSection,
    /// The WebSocket sessions with the frontends.
    #[serde(default)]
    pub websocket: WebsocketSection,
    /// What the front is sent.
    #[serde(default)]
    pub pipeline: PipelineSection,
    /// Where and how recordings are written.
    #[serde(default)]
    pub logging: LoggingSection,
    /// Run an SNTP server for the boards, on the backend's address and the
    /// ADJ's `ports.SNTP` (8123 if the ADJ has none).
    #[serde(default)]
    pub sntp: bool,
    /// Queues between modules and the time limits of a fatal stop.
    #[serde(default)]
    pub event: EventSection,
    /// How long shutdown waits for event to stop, and then, separately, for
    /// logging, pipeline and the websocket to finish.
    #[serde(default = "default_shutdown_grace_ms")]
    pub shutdown_grace_ms: u64,
}

impl Config {
    /// A configuration that connects to `boards` by TCP and leaves every
    /// other field at its default.
    pub fn new(boards: Vec<String>) -> Self {
        Self {
            tcp: TcpSection::new(boards),
            udp: UdpSection::default(),
            http: HttpSection::default(),
            websocket: WebsocketSection::default(),
            pipeline: PipelineSection::default(),
            logging: LoggingSection::default(),
            sntp: false,
            event: EventSection::default(),
            shutdown_grace_ms: default_shutdown_grace_ms(),
        }
    }

    /// [`Self::shutdown_grace_ms`] as a duration.
    pub fn shutdown_grace(&self) -> Duration {
        Duration::from_millis(self.shutdown_grace_ms)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.udp.timeout_ms < 80 {
            return Err(ConfigError::InvalidValue {
                field: "udp.timeout_ms",
                value: self.udp.timeout_ms.to_string(),
                reason: "Must be at least 80 ms.",
            });
        }
        Ok(())
    }
}

/// `"tcp"`: which boards get a TCP client, and how they connect.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TcpSection {
    /// Names of the boards to connect to, as the ADJ declares them. Every
    /// name must be in the ADJ; repeated names count once. Empty means no
    /// TCP at all (UDP only).
    pub boards: Vec<String>,
    /// Bound on each connection attempt.
    #[serde(default = "default_connect_timeout_ms")]
    pub connect_timeout_ms: u64,
    /// First wait between attempts after a connection is lost.
    #[serde(default = "default_backoff_min_ms")]
    pub backoff_min_ms: u64,
    /// Longest wait between attempts: each failed attempt doubles the wait
    /// up to this.
    #[serde(default = "default_backoff_max_ms")]
    pub backoff_max_ms: u64,
    /// Period of the application heartbeat sent to every board. Zero disables it.
    #[serde(default = "default_heartbeat_ms")]
    pub heartbeat_ms: u64,
    /// Bound on writing an order (or the fault) to a board.
    #[serde(default = "default_write_timeout_ms")]
    pub write_timeout_ms: u64,

    /// OS TCP keep-alive settings for each connection, independent of the heartbeat.
    #[serde(default)]
    pub os_keep_alive: OsKeepAliveSection,
}

/// Settings in `tcp.os_keep_alive`. Omitted fields use their defaults.
#[derive(Debug, Deserialize, Clone, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct OsKeepAliveSection {
    pub enable: bool,
    pub time_s: NonZeroU64,
    pub interval_s: NonZeroU64,
    pub retries: NonZeroU32,
}

impl Default for OsKeepAliveSection {
    fn default() -> Self {
        Self {
            enable: true,
            time_s: NonZeroU64::MIN.saturating_add(2),
            interval_s: NonZeroU64::MIN.saturating_add(4),
            retries: NonZeroU32::MIN.saturating_add(1),
        }
    }
}

impl TcpSection {
    /// `boards`, with every other setting at its default.
    pub fn new(boards: Vec<String>) -> Self {
        Self {
            boards,
            connect_timeout_ms: default_connect_timeout_ms(),
            backoff_min_ms: default_backoff_min_ms(),
            backoff_max_ms: default_backoff_max_ms(),
            heartbeat_ms: default_heartbeat_ms(),
            write_timeout_ms: default_write_timeout_ms(),
            os_keep_alive: OsKeepAliveSection::default(),
        }
    }

    /// [`Self::connect_timeout_ms`] as a duration.
    pub fn connect_timeout(&self) -> Duration {
        Duration::from_millis(self.connect_timeout_ms)
    }

    /// The wait between attempts, from [`Self::backoff_min_ms`] to
    /// [`Self::backoff_max_ms`].
    pub fn backoff(&self) -> Backoff {
        Backoff::new(self.backoff_min_ms, self.backoff_max_ms)
    }

    /// [`Self::heartbeat_ms`] as a duration.
    pub fn heartbeat(&self) -> Duration {
        Duration::from_millis(self.heartbeat_ms)
    }

    /// [`Self::write_timeout_ms`] as a duration.
    pub fn write_timeout(&self) -> Duration {
        Duration::from_millis(self.write_timeout_ms)
    }

    /// OS TCP keep-alive settings with the times converted to durations.
    pub fn os_keep_alive(&self) -> OsKeepAlive {
        OsKeepAlive {
            enable: self.os_keep_alive.enable,
            time: Duration::from_secs(self.os_keep_alive.time_s.get()),
            interval: Duration::from_secs(self.os_keep_alive.interval_s.get()),
            retries: self.os_keep_alive.retries,
        }
    }
}

/// `"udp"`: the socket every board sends its telemetry to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UdpSection {
    /// `SO_RCVBUF` to request, in bytes: what absorbs a stall of the
    /// receive loop. See `core::net::udp::UdpConfig::recv_buffer`.
    pub recv_buffer: usize,
    /// Longest silence allowed from a board once it has sent its first
    /// datagram. At least 80 ms. See `core::net::udp::UdpConfig::timeout`.
    pub timeout_ms: u64,
}

impl UdpSection {
    /// [`Self::timeout_ms`] as a duration.
    pub fn timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms)
    }
}

impl Default for UdpSection {
    fn default() -> Self {
        Self {
            recv_buffer: 2 * 1024 * 1024,
            timeout_ms: 100,
        }
    }
}

/// `"http"`: where the frontends find the backend.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HttpSection {
    /// Address and port HTTP listens on: the ADJ catalogs and the WebSocket
    /// endpoint. The frontends expect `127.0.0.1:4000`.
    pub address: SocketAddr,
}

impl Default for HttpSection {
    fn default() -> Self {
        Self {
            address: SocketAddr::from((Ipv4Addr::LOCALHOST, 4000)),
        }
    }
}

/// `"websocket"`: the sessions with the frontends.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebsocketSection {
    /// Longest time without a message from any frontend before the backend
    /// treats them all as gone, which is fatal.
    pub heartbeat_timeout_ms: u64,
}

impl WebsocketSection {
    /// [`Self::heartbeat_timeout_ms`] as a duration.
    pub fn heartbeat_timeout(&self) -> Duration {
        Duration::from_millis(self.heartbeat_timeout_ms)
    }
}

impl Default for WebsocketSection {
    fn default() -> Self {
        Self {
            heartbeat_timeout_ms: 5000,
        }
    }
}

/// `"pipeline"`: what the front is sent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PipelineSection {
    /// How often telemetry is sent to the front, accumulated.
    pub data_flush_interval_ms: u64,
}

impl PipelineSection {
    /// The configuration `pipeline` takes.
    pub fn pipeline_config(&self) -> pipeline::Config {
        pipeline::Config {
            data_flush_interval: Duration::from_millis(self.data_flush_interval_ms),
        }
    }
}

impl Default for PipelineSection {
    fn default() -> Self {
        Self {
            data_flush_interval_ms: millis(pipeline::Config::default().data_flush_interval),
        }
    }
}

/// `"logging"`: where and how recordings are written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingSection {
    /// Unit of the instants in the CSV files: `"ns"`, `"us"`, `"ms"` or `"s"`.
    pub time_unit: TimeUnit,
    /// Directory that gets `logger/<backend start>/`. A relative path is
    /// relative to the backend's working directory.
    pub logging_path: PathBuf,
    /// Longest time between flushes while a session records.
    pub flush_interval_ms: u64,
    /// Bytes buffered for one file before it is flushed.
    pub flush_bytes: u64,
}

impl LoggingSection {
    /// Where and in which unit `logging` writes.
    pub fn logging_config(&self) -> logging::Config {
        logging::Config {
            time_unit: self.time_unit,
            logging_path: self.logging_path.clone(),
        }
    }

    /// When `logging` flushes.
    pub fn writer_options(&self) -> WriterOptions {
        WriterOptions {
            flush_interval: Duration::from_millis(self.flush_interval_ms),
            flush_bytes: self.flush_bytes,
        }
    }
}

impl Default for LoggingSection {
    fn default() -> Self {
        let logging::Config {
            time_unit,
            logging_path,
        } = logging::Config::default();
        let writer = WriterOptions::default();
        Self {
            time_unit,
            logging_path,
            flush_interval_ms: millis(writer.flush_interval),
            flush_bytes: writer.flush_bytes,
        }
    }
}

/// `"event"`: the queues between modules and the limits of a fatal stop.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EventSection {
    /// How long a fatal stop waits for the fault to be sent.
    pub fault_timeout_ms: u64,
    /// How long shutdown may take to forward buffered network notifications.
    pub drain_timeout_ms: u64,
    /// Slots in each queue.
    pub queues: QueuesSection,
}

impl EventSection {
    /// The configuration `event` takes. Fault propagation comes from the
    /// command line, not from the file.
    pub fn event_config(&self, propagate_fault: bool) -> EventConfig {
        let QueuesSection {
            errors,
            notices,
            tcp,
            udp,
            logging,
            pipeline,
            pipeline_data,
            orders,
        } = self.queues;
        EventConfig {
            errors_queue: errors,
            notices_queue: notices,
            tcp_queue: tcp,
            udp_queue: udp,
            logging_queue: logging,
            pipeline_queue: pipeline,
            pipeline_data_queue: pipeline_data,
            orders_queue: orders,
            propagate_fault,
            fault_timeout: Duration::from_millis(self.fault_timeout_ms),
            drain_timeout: Duration::from_millis(self.drain_timeout_ms),
        }
    }
}

impl Default for EventSection {
    fn default() -> Self {
        let event = EventConfig::default();
        Self {
            fault_timeout_ms: millis(event.fault_timeout),
            drain_timeout_ms: millis(event.drain_timeout),
            queues: QueuesSection::default(),
        }
    }
}

/// `"event.queues"`: slots in each queue between modules. The numbers are
/// those of `event/README.md`; a zero counts as 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct QueuesSection {
    /// ①: errors from each transport.
    pub errors: usize,
    /// ②: notices from station's modules.
    pub notices: usize,
    /// ③: TCP notifications.
    pub tcp: usize,
    /// ④: UDP notifications, the only queue between the socket and event.
    pub udp: usize,
    /// ⑤: to `logging`.
    pub logging: usize,
    /// ⑥: to `pipeline`, everything but telemetry.
    pub pipeline: usize,
    /// ⑨: telemetry to `pipeline`. When full, the front's copy is dropped.
    pub pipeline_data: usize,
    /// ⑦: orders from the front.
    pub orders: usize,
}

impl Default for QueuesSection {
    fn default() -> Self {
        let event = EventConfig::default();
        Self {
            errors: event.errors_queue,
            notices: event.notices_queue,
            tcp: event.tcp_queue,
            udp: event.udp_queue,
            logging: event.logging_queue,
            pipeline: event.pipeline_queue,
            pipeline_data: event.pipeline_data_queue,
            orders: event.orders_queue,
        }
    }
}

fn default_shutdown_grace_ms() -> u64 {
    5000
}

fn default_connect_timeout_ms() -> u64 {
    1000
}

fn default_backoff_min_ms() -> u64 {
    100
}

fn default_backoff_max_ms() -> u64 {
    5000
}

fn default_heartbeat_ms() -> u64 {
    50
}

fn default_write_timeout_ms() -> u64 {
    2000
}

/// `duration` in whole milliseconds, saturating.
fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
