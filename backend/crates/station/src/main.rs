//! The station backend, as far as it goes today: downloads the ADJ, opens the
//! UDP port the ADJ names and runs `event` (see `src/event/README.md`)
//! between UDP and two stand-ins: `logging` does not exist yet, and
//! [`station::pipeline`] needs the `websocket` broker, which is not started
//! yet either:
//!
//! - the **logging stand-in** counts the packets it would record and writes a
//!   summary every second (and every packet, with `RUST_LOG=station=debug`);
//! - the **pipeline stand-in** counts the telemetry it gets and writes to the
//!   log what the front would show: board connections, notices and orders.
//!
//! There is no TCP and no websocket yet: their queues are closed at start.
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
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use software_core::adj::{self, Adj, LoadError};
use software_core::git::{self, GitError};
use software_core::model::{BoardId, Packet, PodData};
use software_core::net::udp::{UdpConfig, UdpError, spawn_udp};
use software_core::net::{Event, Notification};
use software_core::protocol::Index;
use tokio::sync::mpsc;
use tokio::task::JoinError;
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

/// How long the stand-ins get to finish what they have queued when stopping.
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
    #[error("could not start tokio")]
    Runtime(#[source] std::io::Error),
    #[error("could not listen for Ctrl+C")]
    CtrlC(#[source] std::io::Error),
    #[error("could not open the UDP port")]
    Bind(#[source] UdpError),
    #[error("the event task failed")]
    Event(#[source] JoinError),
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
    let adj = download_adj()?;
    let addr = udp_addr(&adj)?;
    let index = Arc::new(Index::new(&adj.pod_data, Some(&adj.info.message_levels)));
    let pod_data = Arc::new(adj.pod_data);

    let runtime = tokio::runtime::Runtime::new().map_err(StartError::Runtime)?;
    runtime.block_on(serve(addr, index, pod_data))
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

    let adj = adj::load_from_dir(&path).map_err(|source| StartError::Load {
        path: path.clone(),
        source,
    })?;
    info!(
        branch = ADJ_BRANCH,
        %commit,
        path = %path.display(),
        boards = adj.pod_data.boards.len(),
        "ADJ loaded"
    );
    Ok(adj)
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

/// Creates every queue, spawns every task, and shuts everything down in order
/// when `event` stops or on Ctrl+C.
async fn serve(
    addr: SocketAddr,
    index: Arc<Index>,
    pod_data: Arc<PodData>,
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

    // Not built yet: TCP, websocket, and modules that report notices.
    // Dropping their ends closes those queues, and event stops watching them.
    drop((tcp, orders, notices));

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

    let logging_task = tokio::spawn(stand_in_logging(logging, pod_data.clone()));
    let pipeline_task = tokio::spawn(stand_in_pipeline(pipeline, pipeline_data, pod_data.clone()));
    let mut event_task = event::spawn(config, ends, pod_data, index, None);

    let (stop, by_ctrl_c) = tokio::select! {
        stop = &mut event_task => (stop, false),
        signal = tokio::signal::ctrl_c() => {
            signal.map_err(StartError::CtrlC)?;
            info!("Ctrl+C, stopping");
            // Stopping UDP closes its queues: event passes on what is left
            // and stops with `Stop::NetGone`.
            udp_task.abort();
            (event_task.await, true)
        }
    };
    udp_task.abort();

    // event is done, so logging's and pipeline's queues are closed: they
    // finish what they have and end on their own.
    let finished = tokio::time::timeout(SHUTDOWN_GRACE, async {
        let _ = logging_task.await;
        let _ = pipeline_task.await;
    })
    .await;
    if finished.is_err() {
        warn!(grace = ?SHUTDOWN_GRACE, "logging and pipeline did not finish in time");
    }

    match stop.map_err(StartError::Event)? {
        Stop::Fatal(notice) => {
            info!(reason = %notice.text, "stopped after a fatal error");
            Ok(ExitCode::FAILURE)
        }
        Stop::NetGone if by_ctrl_c => {
            info!("stopped");
            Ok(ExitCode::SUCCESS)
        }
        Stop::NetGone => {
            error!("UDP stopped on its own");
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
