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

use axum::extract::ws::WebSocket;
use software_core::adj::Adj;
use software_core::model::{OrderPacket, PodData, Port};
use software_core::net::Reporter;
use software_core::net::tcp::{self, BoardClients, BoardLink, HashOrder, TcpConfig, TcpTasks};
use software_core::net::udp::{UdpConfig, UdpError, spawn_udp};
use software_core::ntp::{self, NTP_DEFAULT_PORT};
use software_core::protocol::Index;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::{JoinError, JoinHandle};
use tracing::{error, info, warn};

use crate::config::{Config, TcpSection};
use crate::event::{self, EventConfig, Notice, NoticeKind, Stop, ToLogging};
use crate::logging::{self, BackendRun, Logging, WriterOptions};
use crate::websocket::broker::{Broker, BrokerClient, Subscriber};
use crate::websocket::{self, Commands, LoggerCommand, OrderForwarder};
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
        // Addresses and ports, from the ADJ.
        let backend = backend_ip(&adj)?;
        let udp = UdpConfig {
            addr: SocketAddr::new(backend, port(&adj, "UDP", "ports.UDP")?),
            recv_buffer: config.udp.recv_buffer,
            boards: adj.pod_data.boards_by_ip(),
            timeout: config.udp.timeout(),
        };
        let tcp = tcp_config(&adj, &config.tcp)?;
        let sntp = config.sntp.then(|| sntp_addr(&adj, backend)).transpose()?;

        // Logging options; the recordings directory only once all is valid.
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

    /// Configures the initial ADJ hash frame for each TCP board connection.
    #[must_use]
    pub fn with_adj_hash(mut self, adj_hash: Option<(HashOrder, [u8; 8])>) -> Self {
        if let Some(tcp) = &mut self.tcp {
            tcp.adj_hash = adj_hash;
        }
        self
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

        // Queues between modules.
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

        // What can fail goes first: if it does, nothing else is running.
        let logging = start_logging(run, &pod_data, &index, logging, &notices, writer)?;
        let listener = bind_http(http_addr).await?;
        let udp_task = start_udp(udp_config, &index, udp)?;

        // Boards.
        let (clients, tcp_tasks) = start_tcp(tcp_config, &index, tcp);

        // Front: broker, pipeline, logger commands, websocket and HTTP.
        let (broker, client) = Broker::new();
        let subscriber = client.subscriber();
        let broker_task = tokio::spawn(broker.run());
        let pipeline_task = pipeline::spawn(
            pipeline_config,
            pipeline,
            pipeline_data,
            client.clone(),
            pod_data.clone(),
            index.clone(),
        );
        let (logger, commands_task) = start_logger_commands(&logging, client, &pod_data);
        let (sockets, websocket_task) =
            start_websocket(subscriber, &index, orders, logger, heartbeat, notices);
        let http_task = start_http(listener, adj, sockets);

        // SNTP, if enabled.
        let sntp_task = sntp.map(start_sntp);

        // Event: routes everything until a fatal error or a stop request.
        let (stop_event, stop_requested) = oneshot::channel();
        let mut event_task = event::spawn_with_shutdown(
            event_config,
            ends,
            pod_data,
            index,
            clients,
            stop_requested,
        );

        // Wait for event to stop, or for Ctrl+C.
        let (stop, signal_error) = wait_for_stop(
            &mut event_task,
            shutdown,
            stop_event,
            &udp_task,
            shutdown_grace,
        )
        .await;

        // Shut down, in order: transports, then front, then HTTP and SNTP.
        stop_transports(udp_task, tcp_tasks).await;
        drain_front(
            &logging,
            [
                ("logger commands", commands_task),
                ("pipeline", pipeline_task),
                ("broker", broker_task),
                ("websocket", websocket_task),
            ],
            shutdown_grace,
        )
        .await;
        abort(http_task).await;
        if let Some(task) = sntp_task {
            abort(task).await;
        }

        match signal_error {
            Some(error) => Err(RunError::CtrlC(error)),
            None => stop,
        }
    }
}

/// Starts `logging`'s writer thread, reading ⑤. Write errors become notices
/// on ②.
fn start_logging(
    run: BackendRun,
    pod_data: &Arc<PodData>,
    index: &Arc<Index>,
    input: mpsc::Receiver<ToLogging>,
    notices: &mpsc::Sender<Notice>,
    writer: WriterOptions,
) -> Result<Arc<Logging>, RunError> {
    Logging::new(
        run,
        pod_data.clone(),
        index.clone(),
        input,
        notices.clone(),
        writer,
    )
    .map(Arc::new)
    .map_err(RunError::Logging)
}

/// Takes HTTP's address now, so that a busy port stops the backend before
/// anything runs.
async fn bind_http(addr: SocketAddr) -> Result<TcpListener, RunError> {
    TcpListener::bind(addr)
        .await
        .map_err(|source| RunError::HttpBind { addr, source })
}

/// Opens the UDP socket and receives on it, reporting on ① and ④.
fn start_udp(
    config: UdpConfig,
    index: &Arc<Index>,
    reporter: Reporter,
) -> Result<JoinHandle<()>, RunError> {
    let addr = config.addr;
    let task = spawn_udp(config, index.clone(), reporter).map_err(RunError::UdpBind)?;
    info!(%addr, "listening on UDP (Ctrl+C to stop)");
    Ok(task)
}

/// Starts one client per configured board, reporting on ① and ③. Without
/// boards, `reporter` is dropped so that event stops watching TCP's queues.
fn start_tcp(
    config: Option<TcpConfig>,
    index: &Arc<Index>,
    reporter: Reporter,
) -> (Option<Arc<BoardClients>>, Option<TcpTasks>) {
    let Some(config) = config else {
        info!("no TCP boards configured: UDP only");
        drop(reporter);
        return (None, None);
    };
    info!(boards = config.boards.len(), "starting TCP board clients");
    let (clients, tasks) = tcp::spawn_managed(config, index.clone(), reporter);
    (Some(Arc::new(clients)), Some(tasks))
}

/// Answers the frontends' logger commands through the broker. Returns the
/// queue `websocket` puts them on.
fn start_logger_commands(
    logging: &Arc<Logging>,
    broker: BrokerClient,
    pod_data: &Arc<PodData>,
) -> (mpsc::Sender<LoggerCommand>, JoinHandle<()>) {
    let (commands, received) = mpsc::channel(LOGGER_COMMANDS);
    let task = tokio::spawn(logging::serve_commands(
        logging.clone(),
        received,
        broker,
        pod_data.clone(),
    ));
    (commands, task)
}

/// Runs the frontend sessions: orders go to ⑦, logger commands to
/// `logger`. If every frontend is gone for longer than `heartbeat`, it sends
/// a `Fatal` notice on ②, and event sends the fault and stops.
///
/// Returns the queue HTTP hands upgraded WebSockets to.
fn start_websocket(
    subscriber: Subscriber,
    index: &Arc<Index>,
    orders: mpsc::Sender<OrderPacket>,
    logger: mpsc::Sender<LoggerCommand>,
    heartbeat: Duration,
    notices: mpsc::Sender<Notice>,
) -> (mpsc::Sender<WebSocket>, JoinHandle<()>) {
    let (sockets, accepted) = mpsc::channel(WS_HANDOFF);
    let commands = Commands {
        orders: Some(OrderForwarder::new(index.clone(), orders)),
        logger: Some(logger),
    };
    let task = tokio::spawn(async move {
        if let Err(gone) = websocket::run(accepted, subscriber, commands, heartbeat).await {
            let _ = notices
                .send(Notice::now(NoticeKind::Fatal, None, gone.to_string()))
                .await;
        }
    });
    (sockets, task)
}

/// Serves the ADJ catalogs and hands upgraded WebSockets to `websocket`.
fn start_http(listener: TcpListener, adj: Adj, sockets: mpsc::Sender<WebSocket>) -> JoinHandle<()> {
    if let Ok(addr) = listener.local_addr() {
        info!(%addr, "serving the ADJ catalogs and the WebSocket endpoint");
    }
    tokio::spawn(async move {
        if let Err(error) = http::serve(listener, &adj, Some(sockets)).await {
            error!(%error, "HTTP stopped");
        }
    })
}

/// Runs the SNTP server. If it stops (because it cannot listen, for
/// example), the error is traced and the backend keeps running.
fn start_sntp(addr: SocketAddrV4) -> JoinHandle<()> {
    info!(%addr, "starting the SNTP server");
    tokio::spawn(async move {
        if let Err(error) = ntp::start_ntp_server_with_socket(Some(addr)).await {
            error!(%addr, %error, "SNTP server stopped");
        }
    })
}

/// Waits for event to stop on its own (a fatal error), or for `shutdown`.
/// On `shutdown`, asks event to stop and aborts UDP.
///
/// Returns why event stopped, and `shutdown`'s error if it failed.
async fn wait_for_stop(
    event_task: &mut JoinHandle<Stop>,
    shutdown: impl Future<Output = io::Result<()>>,
    stop_event: oneshot::Sender<()>,
    udp_task: &JoinHandle<()>,
    grace: Duration,
) -> (Result<Stop, RunError>, Option<io::Error>) {
    tokio::select! {
        biased;
        stop = &mut *event_task => (stop.map_err(RunError::Event), None),
        signal = shutdown => {
            info!("shutdown requested");
            let _ = stop_event.send(());
            udp_task.abort();
            (wait_for_event(event_task, grace).await, signal.err())
        },
    }
}

/// Gives event `grace` to stop after a request, then cancels it.
async fn wait_for_event(
    event_task: &mut JoinHandle<Stop>,
    grace: Duration,
) -> Result<Stop, RunError> {
    match tokio::time::timeout(grace, &mut *event_task).await {
        Ok(result) => result.map_err(RunError::Event),
        Err(_) => {
            event_task.abort();
            let _ = event_task.await;
            Err(RunError::EventShutdownTimeout)
        }
    }
}

/// Stops UDP and TCP. Called after event, which may still need TCP for the
/// fault.
async fn stop_transports(udp_task: JoinHandle<()>, tcp_tasks: Option<TcpTasks>) {
    abort(udp_task).await;
    if let Some(tasks) = tcp_tasks {
        tasks.shutdown().await;
    }
}

/// With event gone, its queues are closed: `logging` closes its files,
/// `pipeline` sends what it has accumulated, the broker stops once both drop
/// their clients, and the websocket sessions close with it. All within
/// `grace`.
async fn drain_front(
    logging: &Logging,
    tasks: impl IntoIterator<Item = (&'static str, JoinHandle<()>)>,
    grace: Duration,
) {
    let drained = tokio::time::timeout(grace, async {
        if let Err(error) = logging.shutdown().await {
            warn!(error = %event::full_message(&error), "logging did not shut down cleanly");
        }
        for (name, task) in tasks {
            if let Err(error) = task.await {
                warn!(task = name, %error, "task failed");
            }
        }
    })
    .await;
    if drained.is_err() {
        warn!(
            ?grace,
            "logging, pipeline and the websocket did not finish in time"
        );
    }
}

/// Cancels a task and waits for it to end.
async fn abort<T>(task: JoinHandle<T>) {
    task.abort();
    let _ = task.await;
}

/// Where the SNTP server listens: the backend's address, which must be IPv4,
/// and the ADJ's `ports.SNTP`, or [`NTP_DEFAULT_PORT`] if it has none.
fn sntp_addr(adj: &Adj, backend: IpAddr) -> Result<SocketAddrV4, StartError> {
    let IpAddr::V4(ip) = backend else {
        return Err(StartError::SntpNotIpv4(backend));
    };
    let Port(port) = adj
        .info
        .ports
        .get("SNTP")
        .copied()
        .unwrap_or(NTP_DEFAULT_PORT);
    Ok(SocketAddrV4::new(ip, port))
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
        adj_hash: None,
        connect_timeout: tcp.connect_timeout(),
        backoff: tcp.backoff(),
        keep_alive: tcp.keep_alive(),
        write_timeout: tcp.write_timeout(),
    }))
}
