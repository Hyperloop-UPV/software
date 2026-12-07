//! The station backend loads the ADJ, starts UDP and TCP board clients, and
//! runs `event` (see `src/event/README.md`) between the transports and two
//! stand-ins, since the `websocket` broker is not started yet and
//! [`station::logging`] and [`station::pipeline`] need it:
//!
//! - the **logging stand-in** counts the packets it would record and writes a
//!   summary every second (and every packet, with `RUST_LOG=station=debug`);
//! - the **pipeline stand-in** counts the telemetry it gets and writes to the
//!   log what the front would show: board connections, notices and orders.
//!
//! Set `STATION_TCP_BOARDS` to a comma-separated list of ADJ board names to
//! select TCP clients. Unset means all boards; empty means UDP only.
//! Set `STATION_ADJ_DIR` to load a local ADJ directly, without updating the cache.
//! The websocket is not wired in.
//!
//! From `backend/`:
//!
//! ```sh
//! cargo run -p station --release                                # a summary every second
//! RUST_LOG=info,station=debug cargo run -p station --release    # and every packet
//! ```
//!
//! It stops on Ctrl+C (exit code 0) or on a fatal error (exit code 1), such
//! as a datagram that cannot be decoded. A fault sent by a board is shown and
//! does not stop it.
//!
//! The ADJ goes into `core::git`'s default folder
//! (`~/.cache/hyperloop-control-station/adj` on Linux), the same one the Go
//! backend uses: whatever was there is replaced by the [`ADJ_BRANCH`] branch.
//! Offline, whatever is in that folder is used, whichever branch it is.

use std::collections::HashMap;
use std::env;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use software_core::adj::{self, Adj, LoadError};
use software_core::git::{self, GitError};
use software_core::model::{BoardId, Packet, PodData, Port};
use software_core::net::tcp::{self, Backoff, BoardLink, TcpConfig};
use software_core::net::udp::{UdpConfig, UdpError, spawn_udp};
use software_core::net::{Event, Notification};
use software_core::protocol::Index;
use tokio::sync::{mpsc, oneshot};
use tokio::task::{JoinError, JoinSet};
use tokio::time::MissedTickBehavior;
use tracing::{debug, error, info, warn};
use tracing_subscriber::EnvFilter;

use station::event::{self, NoticeKind, Stop, ToLogging, ToPipeline};

/// Branch of the ADJ repository that is downloaded.
const ADJ_BRANCH: &str = "adjv3-software";

/// `SO_RCVBUF` requested from the OS: see `UdpConfig::recv_buffer`.
const RECV_BUFFER: usize = 2 * 1024 * 1024;

/// How often the logging stand-in writes its summary.
const SUMMARY_EVERY: Duration = Duration::from_secs(1);

/// Time allowed for event to stop on Ctrl+C and, separately, for consumers to drain.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// Everything that stops the program before `event` has a say.
#[derive(Debug, thiserror::Error)]
enum StartError {
    #[error("could not get the ADJ (branch {ADJ_BRANCH})")]
    Download(#[source] GitError),
    #[error("the downloaded ADJ has no working directory")]
    NoWorkdir,
    #[error("could not load the ADJ from {path}")]
    Load {
        path: PathBuf,
        #[source]
        source: LoadError,
    },
    #[error("the ADJ's general_info.json has no `{0}`")]
    MissingInAdj(&'static str),
    #[error("STATION_TCP_BOARDS must be a comma-separated list of board names")]
    TcpBoardSelection,
    #[error("TCP board {0:?} is not declared in the ADJ")]
    UnknownTcpBoard(String),
    #[error("the ADJ's TCP_SERVER port must be nonzero")]
    InvalidTcpServerPort,
    #[error("TCP_CLIENT base port {0} plus the board offset exceeds 65535")]
    TcpClientPortOverflow(u16),
    #[error("could not start tokio")]
    Runtime(#[source] std::io::Error),
    #[error("could not listen for Ctrl+C")]
    CtrlC(#[source] std::io::Error),
    #[error("could not open the UDP port")]
    Bind(#[source] UdpError),
    #[error("the event task failed")]
    Event(#[source] JoinError),
    #[error("event did not stop in time")]
    EventShutdownTimeout,
}

fn main() -> ExitCode {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    match run() {
        Ok(code) => code,
        Err(error) => {
            error!(error = %event::full_message(&error), "stopping");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode, StartError> {
    let adj = match env::var_os("STATION_ADJ_DIR") {
        Some(path) => {
            let path = PathBuf::from(path);
            let adj = load_adj(path.clone())?;
            info!(path = %path.display(), boards = adj.pod_data.boards.len(), "local ADJ loaded");
            adj
        }
        None => download_adj()?,
    };
    let addr = udp_addr(&adj)?;
    let selection = match env::var("STATION_TCP_BOARDS") {
        Ok(selection) => Some(selection),
        Err(env::VarError::NotPresent) => None,
        Err(env::VarError::NotUnicode(_)) => return Err(StartError::TcpBoardSelection),
    };
    let tcp = tcp_config(&adj, selection.as_deref())?;
    let index = Arc::new(Index::new(&adj.pod_data, Some(&adj.info.message_levels)));
    let pod_data = Arc::new(adj.pod_data);

    let runtime = tokio::runtime::Runtime::new().map_err(StartError::Runtime)?;
    runtime.block_on(serve(addr, tcp, index, pod_data, tokio::signal::ctrl_c()))
}

/// Downloads the [`ADJ_BRANCH`] branch and loads it.
///
/// `update_adj` blocks while downloading (network and disk), so it is called
/// before tokio starts.
fn download_adj() -> Result<Adj, StartError> {
    let commit = git::update_adj(None, ADJ_BRANCH).map_err(StartError::Download)?;

    // `update_adj` does not return the folder; it is read from the repository.
    let repo = git::open_repo(None).map_err(StartError::Download)?;
    let path = repo.workdir().ok_or(StartError::NoWorkdir)?.to_path_buf();

    let adj = load_adj(path.clone())?;
    info!(
        branch = ADJ_BRANCH,
        %commit,
        path = %path.display(),
        boards = adj.pod_data.boards.len(),
        "ADJ loaded"
    );
    Ok(adj)
}

fn load_adj(path: PathBuf) -> Result<Adj, StartError> {
    adj::load_from_dir(&path).map_err(|source| StartError::Load { path, source })
}

/// Where to listen: the backend's IP and the UDP port, as the ADJ gives them.
fn udp_addr(adj: &Adj) -> Result<SocketAddr, StartError> {
    let ip = adj
        .info
        .addresses
        .get("backend")
        .ok_or(StartError::MissingInAdj("addresses.backend"))?;
    let port = adj
        .info
        .ports
        .get("UDP")
        .ok_or(StartError::MissingInAdj("ports.UDP"))?;
    Ok(SocketAddr::new(*ip, port.0))
}

fn tcp_config(adj: &Adj, selection: Option<&str>) -> Result<Option<TcpConfig>, StartError> {
    let mut boards: Vec<_> = adj.pod_data.boards.values().collect();
    if let Some(selection) = selection {
        let selection = selection.trim();
        if selection.is_empty() {
            return Ok(None);
        }
        let names: Vec<_> = selection.split(',').map(str::trim).collect();
        for &name in &names {
            if name.is_empty() {
                return Err(StartError::TcpBoardSelection);
            }
            if !boards.iter().any(|board| board.name == name) {
                return Err(StartError::UnknownTcpBoard(name.to_owned()));
            }
        }
        boards.retain(|board| names.contains(&board.name.as_str()));
    }
    if boards.is_empty() {
        return Ok(None);
    }
    // The ADJ's board map has no iteration order. Make port assignment repeatable.
    boards.sort_unstable_by_key(|board| board.id.0);
    let &Port(remote) = adj
        .info
        .ports
        .get("TCP_SERVER")
        .ok_or(StartError::MissingInAdj("ports.TCP_SERVER"))?;
    if remote == 0 {
        return Err(StartError::InvalidTcpServerPort);
    }
    let &Port(base) = adj
        .info
        .ports
        .get("TCP_CLIENT")
        .ok_or(StartError::MissingInAdj("ports.TCP_CLIENT"))?;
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
        connect_timeout: Duration::from_secs(1),
        backoff: Backoff::new(100, 5_000),
        keep_alive: Duration::from_millis(50),
        write_timeout: Duration::from_secs(2),
    }))
}

/// Creates every queue, spawns every task, and shuts everything down in order
/// when `event` stops or on Ctrl+C.
async fn serve(
    addr: SocketAddr,
    tcp_config: Option<TcpConfig>,
    index: Arc<Index>,
    pod_data: Arc<PodData>,
    signal: impl Future<Output = std::io::Result<()>>,
) -> Result<ExitCode, StartError> {
    let config = event::EventConfig::default();
    let event::Channels {
        udp,
        tcp,
        event: ends,
        orders,
        notices,
        logging,
        pipeline,
        pipeline_data,
    } = event::channels(&config);

    // Not built yet: websocket, and modules that report notices.
    // Dropping their ends closes those queues, and event stops watching them.
    drop((orders, notices));

    let udp_task = spawn_udp(
        UdpConfig {
            addr,
            recv_buffer: RECV_BUFFER,
            boards: pod_data.boards_by_ip(),
        },
        index.clone(),
        udp,
    )
    .map_err(StartError::Bind)?;
    info!(%addr, "listening on UDP (Ctrl+C to stop)");

    let (clients, tcp_tasks) = match tcp_config {
        Some(config) => {
            info!(boards = config.boards.len(), "starting TCP board clients");
            let (clients, tasks) = tcp::spawn_managed(config, index.clone(), tcp);
            (Some(Arc::new(clients)), Some(tasks))
        }
        None => {
            drop(tcp);
            (None, None)
        }
    };
    let mut consumers = JoinSet::new();
    consumers.spawn(stand_in_logging(logging, pod_data.clone()));
    consumers.spawn(stand_in_pipeline(pipeline, pipeline_data, pod_data.clone()));

    let (shutdown, shutdown_rx) = oneshot::channel();
    let mut event_task =
        event::spawn_with_shutdown(config, ends, pod_data, index, clients, shutdown_rx);

    let (stop, signal_error) = tokio::select! {
        biased;
        stop = &mut event_task => (stop.map_err(StartError::Event), None),
        signal = signal => {
            info!("shutdown requested");
            let _ = shutdown.send(());
            udp_task.abort();
            let stop = match tokio::time::timeout(SHUTDOWN_GRACE, &mut event_task).await {
                Ok(result) => result.map_err(StartError::Event),
                Err(_) => {
                    event_task.abort();
                    let _ = event_task.await;
                    Err(StartError::EventShutdownTimeout)
                }
            };
            (stop, signal.err())
        },
    };

    // Event may need TCP for a fatal fault. Join the transports after event exits.
    udp_task.abort();
    let _ = udp_task.await;
    if let Some(tasks) = tcp_tasks {
        tasks.shutdown().await;
    }

    // Once event closes their queues the consumers can finish together.
    if tokio::time::timeout(SHUTDOWN_GRACE, async {
        while let Some(result) = consumers.join_next().await {
            if let Err(error) = result {
                warn!(%error, "event consumer task failed");
            }
        }
    })
    .await
    .is_err()
    {
        warn!(grace = ?SHUTDOWN_GRACE, "logging and pipeline did not finish in time");
        consumers.shutdown().await;
    }

    if let Some(error) = signal_error {
        return Err(StartError::CtrlC(error));
    }
    match stop? {
        Stop::Fatal(notice) => {
            info!(reason = %notice.text, "stopped after a fatal error");
            Ok(ExitCode::FAILURE)
        }
        Stop::Requested => {
            info!("stopped");
            Ok(ExitCode::SUCCESS)
        }
        Stop::NetGone => {
            error!("network transports stopped on their own");
            Ok(ExitCode::FAILURE)
        }
    }
}

/// Stands in for `logging`: counts what it would record, per board, and
/// writes a summary every second.
async fn stand_in_logging(mut queue: mpsc::Receiver<ToLogging>, pod_data: Arc<PodData>) {
    let mut summary = tokio::time::interval(SUMMARY_EVERY);
    summary.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut counts: HashMap<BoardId, u64> = HashMap::new();

    loop {
        tokio::select! {
            // The summary first, or under load it would never get its turn.
            biased;
            _ = summary.tick() => log_summary(&mut counts, &pod_data),
            message = queue.recv() => match message {
                None => break,
                Some(ToLogging::Received(notification)) => {
                    count_and_trace(&notification, &mut counts, &pod_data);
                }
                Some(ToLogging::OrderSent { at, board, order }) => {
                    let to = order_target(board, &pod_data);
                    info!(to, id = ?order.id, at = %clock(at), "order sent");
                }
            },
        }
    }
    log_summary(&mut counts, &pod_data);
}

/// Stands in for `pipeline`: writes to the log what the front would show.
///
/// Reads ⑥ (everything but telemetry) before ⑨ (telemetry), like `pipeline`,
/// until `event` has closed both.
async fn stand_in_pipeline(
    mut queue: mpsc::Receiver<ToPipeline>,
    mut data: mpsc::Receiver<Arc<Notification>>,
    pod_data: Arc<PodData>,
) {
    let (mut received, mut data_received): (u64, u64) = (0, 0);
    let (mut queue_open, mut data_open) = (true, true);
    while queue_open || data_open {
        let message = tokio::select! {
            biased;
            message = queue.recv(), if queue_open => message,
            notification = data.recv(), if data_open => {
                // The front would get counts, cycle times and averages; here
                // packets are only counted. When this falls behind, event
                // drops the front's copy: the count may be lower than logging's.
                match notification {
                    Some(_) => data_received += 1,
                    None => data_open = false,
                }
                continue;
            }
        };
        let Some(message) = message else {
            queue_open = false;
            continue;
        };
        match message {
            ToPipeline::Received(notification) => {
                received += 1;
                let board = name(&pod_data, notification.board);
                match notification.event {
                    Event::Connected => info!(board, "front: board connected"),
                    Event::Disconnected => warn!(board, "front: board disconnected"),
                    Event::Received(_) => {}
                }
            }
            ToPipeline::Notice(notice) => {
                let board = notice.board.map(|board| name(&pod_data, board));
                match notice.kind {
                    NoticeKind::Fatal => {
                        error!(board = ?board, text = %notice.text, "front: fatal error");
                    }
                    NoticeKind::Warning => {
                        warn!(board = ?board, text = %notice.text, "front: warning")
                    }
                    NoticeKind::Info => {
                        info!(board = ?board, text = %notice.text, "front: info")
                    }
                    // event only traces these: they never reach pipeline.
                    NoticeKind::Silent => {}
                }
            }
            // The front shows both as a message from the backend.
            ToPipeline::OrderSent { at, board, order } => {
                let to = order_target(board, &pod_data);
                info!(to, id = ?order.id, at = %clock(at), "front: order sent");
            }
            ToPipeline::OrderFailed { at, order, reason } => {
                warn!(id = ?order.id, %reason, at = %clock(at), "front: order not sent");
            }
        }
    }
    info!(
        notifications = received,
        data = data_received,
        "pipeline stand-in finished"
    );
}

/// Who an order went to: its board, or every board for the fault.
fn order_target(board: Option<BoardId>, pod_data: &PodData) -> String {
    match board {
        Some(board) => name(pod_data, board),
        None => "every board".to_string(),
    }
}

/// The board's name as the ADJ declares it, or its id if it does not.
fn name(pod_data: &PodData, board: BoardId) -> String {
    pod_data
        .board_name(board)
        .map_or_else(|| format!("{board:?}"), str::to_owned)
}

/// `at` as seconds since the Unix epoch, with milliseconds, for the log.
fn clock(at: SystemTime) -> String {
    match at.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(since) => format!("{}.{:03}", since.as_secs(), since.subsec_millis()),
        Err(_) => "before 1970".to_string(),
    }
}

/// Counts the notification for the summary and, with `RUST_LOG=debug`,
/// writes it.
fn count_and_trace(
    notification: &Notification,
    counts: &mut HashMap<BoardId, u64>,
    pod_data: &PodData,
) {
    *counts.entry(notification.board).or_insert(0) += 1;

    // `debug!`'s fields are only computed when debug is enabled.
    match &notification.event {
        Event::Received(Packet::Data(packet)) => debug!(
            board = %name(pod_data, notification.board),
            id = ?packet.id,
            values = ?packet.values,
            "packet"
        ),
        other => debug!(
            board = %name(pod_data, notification.board),
            event = ?other,
            "notification"
        ),
    }
}

/// Writes how many packets arrived from each board since the last summary.
/// Writes nothing if none did.
fn log_summary(counts: &mut HashMap<BoardId, u64>, pod_data: &PodData) {
    let total: u64 = counts.values().sum();
    if total == 0 {
        return;
    }
    let mut per_board: Vec<String> = counts
        .iter()
        .map(|(&board, count)| format!("{}={count}", name(pod_data, board)))
        .collect();
    per_board.sort();
    info!(total, boards = %per_board.join(" "), "packets in the last second");
    counts.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::ErrorKind, net::Ipv4Addr};
    use tokio::{
        io::AsyncReadExt,
        net::{TcpListener, TcpSocket},
        time::timeout,
    };

    fn fixture_adj() -> Result<Adj, StartError> {
        load_adj(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../core/src/adj/test/adj"))
    }

    #[test]
    fn tcp_uses_adj_addresses_and_assigns_local_ports_in_board_id_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let adj = fixture_adj()?;
        let selected = tcp_config(&adj, Some("HVBMS, VCU, HVBMS"))?.ok_or("missing TCP config")?;
        let boards: Vec<_> = selected
            .boards
            .iter()
            .map(|link| (link.board.0, link.addr, link.local_port.0))
            .collect();
        assert_eq!(
            boards,
            [
                (3, SocketAddr::from(([192, 168, 1, 3], 50500)), 50401),
                (7, SocketAddr::from(([192, 168, 1, 7], 50500)), 50402),
            ]
        );
        let all = tcp_config(&adj, None)?.ok_or("missing default TCP config")?;
        assert_eq!(all.boards.len(), adj.pod_data.boards.len());
        assert!(tcp_config(&adj, Some(""))?.is_none());
        Ok(())
    }

    #[test]
    fn tcp_rejects_unknown_boards_and_invalid_port_configuration()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut adj = fixture_adj()?;
        assert!(matches!(
            tcp_config(&adj, Some("NOT_A_BOARD")),
            Err(StartError::UnknownTcpBoard(name)) if name == "NOT_A_BOARD"
        ));
        adj.info
            .ports
            .insert("TCP_CLIENT".to_owned(), Port(u16::MAX));
        assert!(matches!(
            tcp_config(&adj, None),
            Err(StartError::TcpClientPortOverflow(u16::MAX))
        ));
        adj.info.ports.remove("TCP_SERVER");
        assert!(matches!(
            tcp_config(&adj, None),
            Err(StartError::MissingInAdj("ports.TCP_SERVER"))
        ));
        Ok(())
    }

    #[tokio::test]
    async fn shutdown_joins_tcp_with_a_connected_and_an_offline_board()
    -> Result<(), Box<dyn std::error::Error>> {
        let wait = Duration::from_secs(3);
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let listener = TcpListener::bind(local).await?;
        // Keep the address reserved without listening so reconnects cannot succeed.
        let offline = TcpSocket::new_v4()?;
        offline.bind(local)?;
        let config = TcpConfig {
            boards: vec![
                BoardLink {
                    board: BoardId(1),
                    addr: listener.local_addr()?,
                    local_port: Port(0),
                },
                BoardLink {
                    board: BoardId(2),
                    addr: offline.local_addr()?,
                    local_port: Port(0),
                },
            ],
            connect_timeout: wait,
            backoff: Backoff::new(60_000, 60_000),
            keep_alive: Duration::ZERO,
            write_timeout: wait,
        };
        let (shutdown, request) = oneshot::channel();
        let station = tokio::spawn(serve(
            local,
            Some(config),
            Arc::default(),
            Arc::default(),
            async { request.await.map_err(std::io::Error::other) },
        ));

        let (mut peer, _) = timeout(wait, listener.accept()).await??;
        shutdown.send(()).map_err(|()| "station stopped early")?;
        assert_eq!(timeout(wait, station).await???, ExitCode::SUCCESS);
        let result = timeout(wait, peer.read(&mut [0])).await?;
        assert!(
            matches!(result, Ok(0))
                || matches!(result, Err(error) if error.kind() == ErrorKind::ConnectionReset),
            "TCP socket must be closed by the time station returns"
        );
        Ok(())
    }
}
