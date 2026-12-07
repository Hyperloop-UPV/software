//! The composition root: builds every module from the configuration and the
//! ADJ, starts them, and shuts them down in order.
//!
//! [`Vehicle::new`] checks the configuration against the ADJ and prepares
//! the recordings directory; [`Vehicle::start`] runs the whole backend until
//! a fatal error or Ctrl+C. It has no logic of its own: what each module does
//! is in its own documentation, and the order of startup and shutdown is in
//! `vehicle/README.md`.

use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use software_core::adj::Adj;
use software_core::model::Port;
use software_core::net::tcp::{self, BoardLink, TcpConfig};
use software_core::net::udp::{UdpConfig, UdpError, spawn_udp};
use software_core::ntp::{self, NTP_DEFAULT_PORT};
use software_core::protocol::Index;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::{JoinError, JoinHandle};
use tracing::{error, info, warn};

use crate::config::{Config, TcpSection};
use crate::event::{self, EventConfig, Notice, NoticeKind, Stop};
use crate::logging::{self, BackendRun, Logging, WriterOptions};
use crate::websocket::broker::Broker;
use crate::websocket::{self, Commands, OrderForwarder};
use crate::{http, pipeline};

#[cfg(test)]
mod tests;

/// Slots for upgraded WebSockets waiting for `websocket` to take them.
const WS_HANDOFF: usize = 16;

/// Slots for logger commands from the frontends waiting for `logging`.
const LOGGER_COMMANDS: usize = 16;

/// Why the configuration and the ADJ cannot run together.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// `general_info.json` lacks an address or a port the backend needs.
    #[error("the ADJ's general_info.json has no `{0}`")]
    MissingInAdj(&'static str),
    /// `tcp.boards` names a board the ADJ does not declare.
    #[error("TCP board {0:?} is not declared in the ADJ")]
    UnknownTcpBoard(String),
    /// The ADJ's `ports.TCP_SERVER` is zero.
    #[error("the ADJ's TCP_SERVER port must be nonzero")]
    InvalidTcpServerPort,
    /// `ports.TCP_CLIENT` plus one port per board goes past 65535.
    #[error("TCP_CLIENT base port {0} plus the board offset exceeds 65535")]
    TcpClientPortOverflow(u16),
    /// The SNTP server only listens on IPv4, and the backend's address is not.
    #[error("the SNTP server needs an IPv4 backend address, and the ADJ gives {0}")]
    SntpNotIpv4(IpAddr),
    /// `logging` options that cannot work (a zero flush interval or
    /// threshold), or a recordings directory that cannot be created.
    #[error("could not prepare logging")]
    Logging(#[source] logging::Error),
}

/// Why [`Vehicle::start`] could not run, or could not stop, cleanly.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// The HTTP address is taken or not ours.
    #[error("could not listen for HTTP on {addr}")]
    HttpBind {
        /// `http.address` from the configuration.
        addr: SocketAddr,
        /// What the OS answered.
        #[source]
        source: io::Error,
    },
    /// The UDP address from the ADJ is taken or not ours.
    #[error("could not open the UDP port")]
    UdpBind(#[source] UdpError),
    /// `logging`'s writer thread could not be started.
    #[error("could not start logging")]
    Logging(#[source] logging::Error),
    /// Ctrl+C could not be listened for. Everything was stopped anyway.
    #[error("could not listen for Ctrl+C")]
    CtrlC(#[source] io::Error),
    /// The event task panicked or was cancelled.
    #[error("the event task failed")]
    Event(#[source] JoinError),
    /// Event did not stop within `shutdown_grace_ms` of Ctrl+C.
    #[error("event did not stop in time")]
    EventShutdownTimeout,
}

/// The whole backend, checked and ready to start.
#[derive(Debug)]
pub struct Vehicle {
    /// The ADJ: decoding, names, and the catalogs HTTP serves.
    adj: Adj,
    /// The directory and metadata of this run's recordings.
    run: BackendRun,
    /// The UDP socket.
    udp: UdpConfig,
    /// The TCP board clients, if `tcp.boards` names any.
    tcp: Option<TcpConfig>,
    /// Where HTTP listens.
    http: SocketAddr,
    /// Where the SNTP server listens, if enabled: the ADJ's `ports.SNTP`,
    /// or [`NTP_DEFAULT_PORT`] if the ADJ has none.
    sntp: Option<SocketAddrV4>,
    /// Queues, fault propagation and time limits of `event`.
    event: EventConfig,
    /// How often `pipeline` sends telemetry.
    pipeline: pipeline::Config,
    /// When `logging` flushes.
    writer: WriterOptions,
    /// How long `websocket` waits for a frontend.
    heartbeat: Duration,
    /// How long shutdown waits for each stage.
    shutdown_grace: Duration,
}

impl Vehicle {
    /// Checks `config` against `adj` and creates this run's recordings
    /// directory (`<logging_path>/logger/<start>/`).
    ///
    /// `adj_commit` is recorded with every session; `propagate_fault` sends
    /// the fault a board sends to every other board as well.
    ///
    /// Blocking (it creates directories): call it before tokio starts.
    ///
    /// # Errors
    ///
    /// [`StartError`] if the ADJ lacks an address or port the configuration
    /// needs, if `tcp.boards` names a board it does not declare, if the
    /// logging options cannot work, or if the recordings directory cannot be
    /// created. Nothing is created unless the rest is valid.
    pub fn new(
        config: Config,
        adj: Adj,
        adj_commit: impl Into<String>,
        propagate_fault: bool,
    ) -> Result<Self, StartError> {
        let backend = backend_ip(&adj)?;
        let udp = UdpConfig {
            addr: SocketAddr::new(backend, port(&adj, "UDP", "ports.UDP")?),
            recv_buffer: config.udp.recv_buffer,
            boards: adj.pod_data.boards_by_ip(),
        };
        let tcp = tcp_config(&adj, &config.tcp)?;
        let sntp = if config.sntp {
            let IpAddr::V4(ip) = backend else {
                return Err(StartError::SntpNotIpv4(backend));
            };
            let Port(port) = adj
                .info
                .ports
                .get("SNTP")
                .copied()
                .unwrap_or(NTP_DEFAULT_PORT);
            Some(SocketAddrV4::new(ip, port))
        } else {
            None
        };
        let writer = config.logging.writer_options();
        writer.validate().map_err(StartError::Logging)?;
        let run = BackendRun::new(config.logging.logging_config(), adj_commit)
            .map_err(StartError::Logging)?;
        info!(directory = %run.directory().display(), "recordings go here");

        Ok(Self {
            adj,
            run,
            udp,
            tcp,
            http: config.http.address,
            sntp,
            event: config.event.event_config(propagate_fault),
            pipeline: config.pipeline.pipeline_config(),
            writer,
            heartbeat: config.websocket.heartbeat_timeout(),
            shutdown_grace: config.shutdown_grace(),
        })
    }

    /// Starts every module and runs the backend until event stops (a fatal
    /// error) or Ctrl+C, then shuts everything down in order.
    ///
    /// Returns why event stopped: [`Stop::Requested`] after Ctrl+C.
    ///
    /// # Errors
    ///
    /// [`RunError`] if logging or a socket cannot be started (nothing is left
    /// running then), or if event fails or does not stop in time.
    pub async fn start(self) -> Result<Stop, RunError> {
        self.start_until(tokio::signal::ctrl_c()).await
    }

    /// [`Self::start`], stopping when `shutdown` completes instead of on
    /// Ctrl+C.
    async fn start_until(
        self,
        shutdown: impl Future<Output = io::Result<()>>,
    ) -> Result<Stop, RunError> {
        let Self {
            adj,
            run,
            udp: udp_config,
            tcp: tcp_config,
            http: http_addr,
            sntp,
            event: event_config,
            pipeline: pipeline_config,
            writer,
            heartbeat,
            shutdown_grace,
        } = self;
        let index = Arc::new(Index::new(&adj.pod_data, Some(&adj.info.message_levels)));
        let pod_data = Arc::new(adj.pod_data.clone());

        let event::Channels {
            udp,
            tcp,
            event: ends,
            orders,
            notices,
            logging,
            pipeline,
            pipeline_data,
        } = event::channels(&event_config);

        // What can fail comes first: if it does, nothing else has started.
        let logging = Arc::new(
            Logging::new(
                run,
                pod_data.clone(),
                index.clone(),
                logging,
                notices.clone(),
                writer,
            )
            .map_err(RunError::Logging)?,
        );
        let listener = TcpListener::bind(http_addr)
            .await
            .map_err(|source| RunError::HttpBind {
                addr: http_addr,
                source,
            })?;
        let udp_addr = udp_config.addr;
        let udp_task = spawn_udp(udp_config, index.clone(), udp).map_err(RunError::UdpBind)?;
        info!(%udp_addr, "listening on UDP (Ctrl+C to stop)");

        let (clients, tcp_tasks) = match tcp_config {
            Some(config) => {
                info!(boards = config.boards.len(), "starting TCP board clients");
                let (clients, tasks) = tcp::spawn_managed(config, index.clone(), tcp);
                (Some(Arc::new(clients)), Some(tasks))
            }
            None => {
                info!("no TCP boards configured: UDP only");
                drop(tcp);
                (None, None)
            }
        };

        // The broker runs while a client exists: pipeline's and the logger
        // commands'. Both end once event closes their queues.
        let (broker, client) = Broker::new();
        let broker_task = tokio::spawn(broker.run());
        let subscriber = client.subscriber();
        let pipeline_task = pipeline::spawn(
            pipeline_config,
            pipeline,
            pipeline_data,
            client.clone(),
            pod_data.clone(),
            index.clone(),
        );
        let (logger, logger_commands) = mpsc::channel(LOGGER_COMMANDS);
        let commands_task = tokio::spawn(logging::serve_commands(
            logging.clone(),
            logger_commands,
            client,
            pod_data.clone(),
        ));

        let (sockets, accepted) = mpsc::channel(WS_HANDOFF);
        let commands = Commands {
            orders: Some(OrderForwarder::new(index.clone(), orders)),
            logger: Some(logger),
        };
        let websocket_task = tokio::spawn(async move {
            if let Err(gone) = websocket::run(accepted, subscriber, commands, heartbeat).await {
                // Nobody is watching the pod any more: event sends the
                // fault, shows the notice and stops.
                let _ = notices
                    .send(Notice::now(NoticeKind::Fatal, None, gone.to_string()))
                    .await;
            }
        });
        let http_task = tokio::spawn(async move {
            if let Err(error) = http::serve(listener, &adj, Some(sockets)).await {
                error!(%error, "HTTP stopped");
            }
        });
        info!(%http_addr, "serving the ADJ catalogs and the WebSocket endpoint");

        let sntp_task = sntp.map(|addr| {
            info!(%addr, "starting the SNTP server");
            tokio::spawn(async move {
                if let Err(error) = ntp::start_ntp_server_with_socket(Some(addr)).await {
                    error!(%addr, %error, "SNTP server stopped");
                }
            })
        });

        let (shutdown_event, shutdown_rx) = oneshot::channel();
        let mut event_task =
            event::spawn_with_shutdown(event_config, ends, pod_data, index, clients, shutdown_rx);

        let (stop, signal_error) = tokio::select! {
            biased;
            stop = &mut event_task => (stop.map_err(RunError::Event), None),
            signal = shutdown => {
                info!("shutdown requested");
                let _ = shutdown_event.send(());
                udp_task.abort();
                let stop = match tokio::time::timeout(shutdown_grace, &mut event_task).await {
                    Ok(result) => result.map_err(RunError::Event),
                    Err(_) => {
                        event_task.abort();
                        let _ = event_task.await;
                        Err(RunError::EventShutdownTimeout)
                    }
                };
                (stop, signal.err())
            },
        };

        // Event may need TCP for a fatal fault: join the transports after it.
        udp_task.abort();
        let _ = udp_task.await;
        if let Some(tasks) = tcp_tasks {
            tasks.shutdown().await;
        }

        // Event has closed their queues: logging closes its files, pipeline
        // flushes, the broker stops once both drop their clients, and the
        // websocket sessions close with it.
        let drained = tokio::time::timeout(shutdown_grace, async {
            if let Err(error) = logging.shutdown().await {
                warn!(error = %event::full_message(&error), "logging did not shut down cleanly");
            }
            for (name, task) in [
                ("logger commands", commands_task),
                ("pipeline", pipeline_task),
                ("broker", broker_task),
                ("websocket", websocket_task),
            ] {
                join(name, task).await;
            }
        })
        .await;
        if drained.is_err() {
            warn!(grace = ?shutdown_grace, "logging, pipeline and the websocket did not finish in time");
        }
        http_task.abort();
        let _ = http_task.await;
        if let Some(task) = sntp_task {
            task.abort();
            let _ = task.await;
        }

        if let Some(error) = signal_error {
            return Err(RunError::CtrlC(error));
        }
        stop
    }
}

/// Waits for a task, tracing it if it panicked.
async fn join(name: &str, task: JoinHandle<()>) {
    if let Err(error) = task.await {
        warn!(task = name, %error, "task failed");
    }
}

/// The backend's own address, `addresses.backend` in the ADJ.
fn backend_ip(adj: &Adj) -> Result<IpAddr, StartError> {
    adj.info
        .addresses
        .get("backend")
        .copied()
        .ok_or(StartError::MissingInAdj("addresses.backend"))
}

/// The ADJ's port called `name`; `field` names it in the error.
fn port(adj: &Adj, name: &str, field: &'static str) -> Result<u16, StartError> {
    adj.info
        .ports
        .get(name)
        .map(|&Port(port)| port)
        .ok_or(StartError::MissingInAdj(field))
}

/// One client per board in `tcp.boards`, at the board's ADJ address and
/// `ports.TCP_SERVER`, bound locally to `ports.TCP_CLIENT` plus its position
/// by board id. `None` if no board is named.
fn tcp_config(adj: &Adj, tcp: &TcpSection) -> Result<Option<TcpConfig>, StartError> {
    if tcp.boards.is_empty() {
        return Ok(None);
    }
    let mut boards: Vec<_> = adj.pod_data.boards.values().collect();
    for name in &tcp.boards {
        if !boards.iter().any(|board| board.name == *name) {
            return Err(StartError::UnknownTcpBoard(name.clone()));
        }
    }
    boards.retain(|board| tcp.boards.contains(&board.name));
    // The ADJ's board map has no iteration order. Make port assignment repeatable.
    boards.sort_unstable_by_key(|board| board.id.0);
    let remote = port(adj, "TCP_SERVER", "ports.TCP_SERVER")?;
    if remote == 0 {
        return Err(StartError::InvalidTcpServerPort);
    }
    let base = port(adj, "TCP_CLIENT", "ports.TCP_CLIENT")?;
    let mut links = Vec::with_capacity(boards.len());
    for (offset, board) in boards.into_iter().enumerate() {
        let local = if base == 0 {
            0 // Let the OS choose a source port for each connection.
        } else {
            u16::try_from(offset)
                .ok()
                .and_then(|offset| base.checked_add(offset))
                .ok_or(StartError::TcpClientPortOverflow(base))?
        };
        links.push(BoardLink {
            board: board.id,
            addr: SocketAddr::new(board.ip, remote),
            local_port: Port(local),
        });
    }
    Ok(Some(TcpConfig {
        boards: links,
        connect_timeout: tcp.connect_timeout(),
        backoff: tcp.backoff(),
        keep_alive: tcp.keep_alive(),
        write_timeout: tcp.write_timeout(),
    }))
}
