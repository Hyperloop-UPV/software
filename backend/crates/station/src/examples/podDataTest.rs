//! Temporary test harness: runs `UDP + synthetic board traffic -> event -> pipeline -> Broker`.
//! Remember to revert with `git checkout -- crates/station/src/main.rs` before committing.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use software_core::adj::{self, Adj, LoadError};
use software_core::git::{self, GitError};
use software_core::model::{
    AdjId, BoardId, DataPacket, MeasurementKind, OrderPacket, Packet, PacketType, PodData,
    ProtectionPacket, ShortTimestamp, Value,
};
use software_core::net::udp::{UdpConfig, UdpError, spawn_udp};
use software_core::net::{Event, Notification};
use software_core::protocol::Index;
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinError;
use tokio::time::MissedTickBehavior;
use tracing::{debug, error, info, warn};
use tracing_subscriber::EnvFilter;

use station::event::{self, Problem, ProblemKind, Stop, ToLogging, ToPipeline};
use station::pipeline::{self, Config as PipelineConfig, FrontendEvent};
use station::websocket::broker::{Broker, Subscriber};

const ADJ_BRANCH: &str = "adjv3-software";
const RECV_BUFFER: usize = 2 * 1024 * 1024;
const SUMMARY_EVERY: Duration = Duration::from_secs(1);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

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

fn download_adj() -> Result<Adj, StartError> {
    let commit = git::update_adj(None, ADJ_BRANCH).map_err(StartError::Download)?;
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
        problems,
        logging,
        pipeline: event_pipeline_rx,
    } = event::channels(&config);

    drop(tcp);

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

    // Real websocket Broker + console monitor acting as the frontend subscriber.
    let (broker, broker_client) = Broker::new();
    let subscriber = broker_client.subscriber();
    let broker_task = tokio::spawn(broker.run());
    let monitor_task = tokio::spawn(monitor_broker(subscriber));

    // Merge real `event -> pipeline` output with our synthetic board events.
    let (pipe_tx, pipe_rx) = mpsc::channel::<ToPipeline>(128);
    let bridge_tx = pipe_tx.clone();
    let bridge_task = tokio::spawn(async move {
        let mut rx = event_pipeline_rx;
        while let Some(item) = rx.recv().await {
            if bridge_tx.send(item).await.is_err() {
                break;
            }
        }
    });

    let (frontend_tx, frontend_rx) = mpsc::channel::<FrontendEvent>(16);

    let logging_task = tokio::spawn(stand_in_logging(logging, pod_data.clone()));
    let pipeline_task = pipeline::spawn(
        PipelineConfig::default(),
        pipe_rx,
        frontend_rx,
        problems.clone(),
        broker_client,
        pod_data.clone(),
        index.clone(),
    );
    let mut event_task = event::spawn(config, ends, pod_data.clone(), index, None);

    // Inject synthetic events using the real ADJ definitions.
    let sim_task = tokio::spawn(simulate_traffic(
        pod_data,
        pipe_tx,
        orders,
        problems,
        frontend_tx,
    ));

    let (stop, by_ctrl_c) = tokio::select! {
        stop = &mut event_task => (stop, false),
        signal = tokio::signal::ctrl_c() => {
            signal.map_err(StartError::CtrlC)?;
            info!("Ctrl+C, stopping");
            udp_task.abort();
            sim_task.abort();
            (event_task.await, true)
        }
    };
    udp_task.abort();
    sim_task.abort();

    let finished = tokio::time::timeout(SHUTDOWN_GRACE, async {
        let _ = bridge_task.await;
        let _ = logging_task.await;
        let _ = pipeline_task.await;
        let _ = broker_task.await;
        let _ = monitor_task.await;
    })
        .await;
    if finished.is_err() {
        warn!(grace = ?SHUTDOWN_GRACE, "tasks did not finish in time");
    }

    match stop.map_err(StartError::Event)? {
        Stop::Fatal(problem) => {
            info!(reason = %problem.text, "stopped after a fatal error");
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

/// Feeds a short sequence of realistic ADJ events through `event` and `pipeline`.
async fn simulate_traffic(
    pod_data: Arc<PodData>,
    pipe_tx: mpsc::Sender<ToPipeline>,
    orders: mpsc::Sender<OrderPacket>,
    problems: mpsc::Sender<Problem>,
    frontend_tx: mpsc::Sender<FrontendEvent>,
) {
    // Pick the first board that declares at least one Data packet in the loaded ADJ.
    let Some((board_id, data_id, first_meas_id)) = pod_data.boards.values().find_map(|board| {
        board
            .packets
            .values()
            .find_map(|def| match &def.packet_type {
                PacketType::Data(defs) if !defs.is_empty() => {
                    Some((board.id, def.id, defs[0].id))
                }
                _ => None,
            })
    }) else {
        warn!("no Data packets found in ADJ to simulate");
        return;
    };

    let order_id = pod_data
        .boards
        .values()
        .find_map(|board| {
            board
                .packets
                .values()
                .find_map(|def| match &def.packet_type {
                    PacketType::Order(_) => Some(def.id),
                    _ => None,
                })
        })
        .unwrap_or(AdjId(1001));

    info!(
        board = %name(&pod_data, board_id),
        data_packet = data_id.0,
        order_packet = order_id.0,
        "starting synthetic scenario"
    );

    // 1. Frontend connects.
    let _ = frontend_tx.send(FrontendEvent::Connected(1)).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    // 2. Board connects -> `connection/update`.
    let _ = pipe_tx
        .send(ToPipeline::Received(Arc::new(Notification {
            board: board_id,
            at: SystemTime::now(),
            event: Event::Connected,
        })))
        .await;

    // 3. Burst of 16 Data packets (1 every 25 ms -> ~4 aggregated 100 ms `podData/update` flushes).
    for step in 1_u32..=16 {
        let values = match pod_data
            .boards
            .get(&board_id)
            .and_then(|b| b.packets.get(&data_id))
            .map(|def| &def.packet_type)
        {
            Some(PacketType::Data(defs)) => defs
                .iter()
                .map(|m| match &m.kind {
                    MeasurementKind::Numeric { .. } => Value::Number(f64::from(step) * 10.0),
                    MeasurementKind::Boolean => Value::Bool(step % 2 == 0),
                    MeasurementKind::Enum { options } => {
                        let idx = (step as usize) % options.len().max(1);
                        Value::Enum(options.get(idx).cloned().unwrap_or_default())
                    }
                })
                .collect(),
            _ => Vec::new(),
        };

        let _ = pipe_tx
            .send(ToPipeline::Received(Arc::new(Notification {
                board: board_id,
                at: SystemTime::now(),
                event: Event::Received(Packet::Data(DataPacket::new(data_id, values))),
            })))
            .await;

        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // 4. Protection packet -> `protection/update`.
    let _ = pipe_tx
        .send(ToPipeline::Received(Arc::new(Notification {
            board: board_id,
            at: SystemTime::now(),
            event: Event::Received(Packet::Protection(ProtectionPacket {
                id: AdjId((1 << 13) | (first_meas_id.0 & 0x1FFF)),
                timestamp: ShortTimestamp {
                    hour: 12,
                    minute: 30,
                    second: 45,
                    subsecond: 0,
                },
                value: Value::Number(99.5),
            })),
        })))
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    // 5. Real `event` round-trip: Problem & OrderPacket go through `event -> pipeline -> Broker`.
    let _ = problems
        .send(Problem::now(
            ProblemKind::Shown,
            Some(board_id),
            "simulated warning through event",
        ))
        .await;
    let _ = orders.send(OrderPacket::new(order_id, vec![])).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    // 6. Board disconnects -> `connection/update`.
    let _ = pipe_tx
        .send(ToPipeline::Received(Arc::new(Notification {
            board: board_id,
            at: SystemTime::now(),
            event: Event::Disconnected,
        })))
        .await;

    info!("synthetic scenario complete — keeping frontend heartbeat alive (press Ctrl+C to stop)");

    // 7. Keep frontend alive. Comment out this loop to test the 3 s fatal watchdog!
    let mut hb = tokio::time::interval(Duration::from_secs(1));
    loop {
        hb.tick().await;
        if frontend_tx.send(FrontendEvent::Heartbeat(1)).await.is_err() {
            break;
        }
    }
}

/// Logs every topic published through `websocket::Broker` by `pipeline`.
async fn monitor_broker(sub: Subscriber) {
    let mut conn_sub = sub.subscribe_connections();
    let mut data_sub = sub.subscribe_data();
    let msg_sub = sub.subscribe_messages();
    let prot_sub = sub.subscribe_protections();
    let backend_sub = sub.subscribe_backend_messages();

    let connections = async move {
        while conn_sub.changed().await.is_ok() {
            let snap = conn_sub.borrow_and_update();
            info!(boards = ?snap.0, "broker -> connection/update");
        }
    };

    let data = async move {
        while data_sub.changed().await.is_ok() {
            let snap = data_sub.borrow_and_update();
            for pkt in snap.0.values() {
                info!(
                    id = pkt.id.0,
                    count = pkt.count,
                    cycle_time_ns = pkt.cycle_time,
                    measurements = ?pkt.measurement_updates,
                    "broker -> podData/update"
                );
            }
        }
    };

    let messages = async move {
        let Ok(mut rx) = msg_sub else { return };
        loop {
            match rx.recv().await {
                Ok(msg) => info!(?msg, "broker -> message/update"),
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    warn!(skipped = n, "message/update lagged");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };

    let protections = async move {
        let Ok(mut rx) = prot_sub else { return };
        loop {
            match rx.recv().await {
                Ok(prot) => info!(?prot, "broker -> protection/update"),
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    warn!(skipped = n, "protection/update lagged");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };

    let backend_messages = async move {
        let Ok(mut rx) = backend_sub else { return };
        loop {
            match rx.recv().await {
                Ok(msg) => info!(?msg, "broker -> backend/message"),
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    warn!(skipped = n, "backend/message lagged");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    };

    tokio::join!(connections, data, messages, protections, backend_messages);
}

async fn stand_in_logging(mut queue: mpsc::Receiver<ToLogging>, pod_data: Arc<PodData>) {
    let mut summary = tokio::time::interval(SUMMARY_EVERY);
    summary.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut counts: HashMap<BoardId, u64> = HashMap::new();

    loop {
        tokio::select! {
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

fn order_target(board: Option<BoardId>, pod_data: &PodData) -> String {
    match board {
        Some(board) => name(pod_data, board),
        None => "every board".to_string(),
    }
}

fn name(pod_data: &PodData, board: BoardId) -> String {
    pod_data
        .board_name(board)
        .map_or_else(|| format!("{board:?}"), str::to_owned)
}

fn clock(at: SystemTime) -> String {
    match at.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(since) => format!("{}.{:03}", since.as_secs(), since.subsec_millis()),
        Err(_) => "before 1970".to_string(),
    }
}

fn count_and_trace(
    notification: &Notification,
    counts: &mut HashMap<BoardId, u64>,
    pod_data: &PodData,
) {
    *counts.entry(notification.board).or_insert(0) += 1;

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