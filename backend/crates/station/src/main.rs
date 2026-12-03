//! Interactive UDP logging runner for Chimera load tests.
//!
//! Loads an ADJv3, starts UDP -> event -> the real logging writer, and offers
//! start/stop/exit on stdin. TCP and WebSocket are not started in this runner.
//! Use --help for local ADJ, log directory, bind address and queue options.

mod terminal;

use std::{
    collections::HashSet,
    net::SocketAddr,
    path::PathBuf,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use software_core::{
    adj::{self, Adj, LoadError},
    git::{self, GitError},
    model::{PacketType, PodData},
    net::udp::{UdpConfig, UdpError, spawn_udp},
    protocol::Index,
};
use station::{
    event::{self, ProblemKind, Stop, ToPipeline},
    logging::{
        self, BackendRun, Config, Logging, MeasurementKey, Phase, SessionId, SessionSelection,
        WriterOptions,
    },
};
use tokio::{sync::mpsc, task::JoinError};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use terminal::{Command, Options, Probe};

const ADJ_BRANCH: &str = "adjv3-software";
const RECV_BUFFER: usize = 2 * 1024 * 1024;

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
    #[error("the ADJ has no data measurements to record")]
    NoMeasurements,
    #[error("could not start tokio")]
    Runtime(#[source] std::io::Error),
    #[error("terminal control failed")]
    Terminal(#[source] std::io::Error),
    #[error("could not listen for Ctrl+C")]
    CtrlC(#[source] std::io::Error),
    #[error("could not open the UDP port")]
    Bind(#[source] UdpError),
    #[error("a station task failed")]
    Task(#[source] JoinError),
    #[error(transparent)]
    Logging(#[from] logging::Error),
}

fn main() -> ExitCode {
    let options = match Options::parse(std::env::args().skip(1)) {
        Ok(Some(options)) => options,
        Ok(None) => {
            print!("{}", terminal::HELP);
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
    match run(options) {
        Ok(code) => code,
        Err(error) => {
            error!(error = %event::full_message(&error), "stopping");
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> Result<ExitCode, StartError> {
    let started_at = jiff::Timestamp::now();
    let (adj, commit) = load_adj(options.adj_dir.as_deref())?;
    let addr = match options.bind {
        Some(addr) => addr,
        None => udp_addr(&adj)?,
    };
    let selection = all_measurements(&adj);
    if selection.measurements.is_empty() {
        return Err(StartError::NoMeasurements);
    }
    let index = Arc::new(Index::new(&adj.pod_data, Some(&adj.info.message_levels)));
    let adj = Arc::new(adj);
    let run = BackendRun::new_at(
        Config {
            logging_path: options.log_dir.clone(),
            time_unit: options.time_unit,
        },
        commit,
        started_at,
    )?;
    info!(directory = %run.directory().display(), measurements = selection.measurements.len(), "logging service prepared; no session recording yet");
    let runtime = tokio::runtime::Runtime::new().map_err(StartError::Runtime)?;
    runtime.block_on(serve(addr, options, adj, index, run, selection))
}

/// Local mode is read-only: it neither downloads nor switches the supplied ADJ.
fn load_adj(local: Option<&std::path::Path>) -> Result<(Adj, String), StartError> {
    let (path, commit) = if let Some(path) = local {
        let commit = git::open_repo(Some(path.to_path_buf()))
            .ok()
            .and_then(|repo| repo.head_id().ok().map(|id| id.to_string()))
            .unwrap_or_else(|| "local-unversioned".into());
        (path.to_path_buf(), commit)
    } else {
        let commit = git::update_adj(None, ADJ_BRANCH).map_err(StartError::Download)?;
        let repo = git::open_repo(None).map_err(StartError::Download)?;
        (
            repo.workdir().ok_or(StartError::NoWorkdir)?.to_path_buf(),
            commit,
        )
    };
    let adj = adj::load_from_dir(&path).map_err(|source| StartError::Load {
        path: path.clone(),
        source,
    })?;
    info!(%commit, path = %path.display(), boards = adj.pod_data.boards.len(), "ADJ loaded");
    Ok((adj, commit))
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

/// This runner selects all declared data measurements, deduplicating variables
/// repeated in more than one packet. No frontend or live connection list is used.
fn all_measurements(adj: &Adj) -> SessionSelection {
    let mut measurements = Vec::new();
    let mut selected_variables = Vec::new();
    let mut seen = HashSet::new();
    let mut boards: Vec<_> = adj.pod_data.boards.values().collect();
    boards.sort_by_key(|board| board.id.0);
    for board in &boards {
        let mut packets: Vec<_> = board.packets.values().collect();
        packets.sort_by_key(|packet| packet.id.0);
        for packet in packets {
            if let PacketType::Data(fields) = &packet.packet_type {
                for field in fields {
                    if seen.insert((board.id, field.id)) {
                        measurements.push(MeasurementKey {
                            board: board.id,
                            measurement_id: field.id,
                        });
                        selected_variables.push(format!("{}/{}", board.name, field.alias));
                    }
                }
            }
        }
    }
    SessionSelection {
        measurements,
        connected_boards: boards.iter().map(|board| board.id).collect(),
        selected_variables: serde_json::json!(selected_variables),
    }
}

async fn serve(
    addr: SocketAddr,
    options: Options,
    adj: Arc<Adj>,
    index: Arc<Index>,
    run: BackendRun,
    selection: SessionSelection,
) -> Result<ExitCode, StartError> {
    let config = event::EventConfig {
        logging_queue: options.logging_queue,
        ..Default::default()
    };
    let event::Channels {
        udp,
        tcp,
        event: ends,
        orders,
        problems,
        logging: input,
        pipeline,
    } = event::channels(&config);
    drop((tcp, orders, problems));
    let logger = Logging::new(
        run,
        adj.clone(),
        index.clone(),
        input,
        WriterOptions::default(),
    )?;
    let mut commands = terminal::commands().map_err(StartError::Terminal)?;
    let udp_task = spawn_udp(
        UdpConfig {
            addr,
            recv_buffer: RECV_BUFFER,
            boards: adj.pod_data.boards_by_ip(),
        },
        index.clone(),
        udp,
    )
    .map_err(StartError::Bind)?;
    let received = Arc::new(AtomicU64::new(0));
    let pod_data = Arc::new(adj.pod_data.clone());
    let pipeline_task = tokio::spawn(drain_pipeline(pipeline, pod_data.clone(), received.clone()));
    let mut event_task = event::spawn(config, ends, pod_data, index, None);
    let mut changes = logger.subscribe();
    let mut probe = Probe::new();
    let mut timer = tokio::time::interval(Duration::from_secs(1));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    timer.tick().await;
    let mut shown_stop = None;
    let mut event_finished = None;
    let mut terminal_error = None;
    let mut requested_exit = false;
    println!(
        "READY udp={addr} queue_capacity={} recording=false",
        options.logging_queue
    );
    terminal::menu();
    loop {
        tokio::select! {
            biased;
            signal = tokio::signal::ctrl_c() => {
                if let Err(error) = signal { terminal_error = Some(StartError::CtrlC(error)); }
                requested_exit = true;
                break;
            }
            result = &mut event_task => { event_finished = Some(result); break; }
            status = changes.changed() => {
                show_stop(&logger, &mut shown_stop, None);
                if status.is_err() || logger.status().phase == Phase::Closed { break; }
            }
            _ = timer.tick() => probe.print(logger.status().metrics, received.load(Ordering::Relaxed)),
            command = commands.recv() => match command {
                Some(Ok(Command::Start)) => {
                    match logger.play(selection.clone()).await {
                        Ok(session) => println!("RECORDING session={} directory={}", session.id.get(), session.directory.display()),
                        Err(error) => eprintln!("START FAILED: {}", event::full_message(&error)),
                    }
                }
                Some(Ok(Command::Stop)) => {
                    let started = Instant::now();
                    if let Err(error) = logger.stop().await { eprintln!("STOP FAILED: {}", event::full_message(&error)); }
                    if !show_stop(&logger, &mut shown_stop, Some(started.elapsed())) {
                        println!("Logging is already stopped.");
                    }
                    probe.print(logger.status().metrics, received.load(Ordering::Relaxed));
                }
                Some(Ok(Command::Exit)) | None => { requested_exit = true; break; }
                Some(Err(error)) => { terminal_error = Some(StartError::Terminal(error)); break; }
            },
        }
    }

    // First close the network producer, then let event drain and drop its
    // logging senders. Only then close/join logging: closing it earlier would
    // make event report a lost consumer as a fatal error.
    let shutdown_started = Instant::now();
    udp_task.abort();
    let _ = udp_task.await;
    let event_result = match event_finished {
        Some(result) => result,
        None => event_task.await,
    };
    let logging_result = logger.shutdown().await;
    let pipeline_result = pipeline_task.await;
    show_stop(&logger, &mut shown_stop, None);
    probe.print(logger.status().metrics, received.load(Ordering::Relaxed));
    println!(
        "CLOSED shutdown_ms={:.3}",
        shutdown_started.elapsed().as_secs_f64() * 1000.0
    );
    if let Some(error) = terminal_error {
        return Err(error);
    }
    logging_result?;
    pipeline_result.map_err(StartError::Task)?;
    match event_result.map_err(StartError::Task)? {
        Stop::Fatal(problem) => {
            error!(reason = %problem.text, "event stopped after a fatal error");
            Ok(ExitCode::FAILURE)
        }
        Stop::NetGone if requested_exit => Ok(ExitCode::SUCCESS),
        Stop::NetGone => {
            error!("network transports stopped on their own");
            Ok(ExitCode::FAILURE)
        }
    }
}

fn show_stop(logger: &Logging, shown: &mut Option<SessionId>, elapsed: Option<Duration>) -> bool {
    let status = logger.status();
    let Some(report) = status.last_stop else {
        return false;
    };
    if *shown == Some(report.session.id) {
        return false;
    }
    *shown = Some(report.session.id);
    println!(
        "STOPPED session={} reason={:?} errors={} drain_ms={} directory={}",
        report.session.id.get(),
        report.reason,
        report.errors.len(),
        elapsed
            .map(|time| format!("{:.3}", time.as_secs_f64() * 1000.0))
            .unwrap_or_else(|| "n/a".into()),
        report.session.directory.display()
    );
    for error in report.errors {
        eprintln!("LOGGING ERROR: {error}");
    }
    true
}

/// Keep pipeline draining with one counter per data notification, without
/// printing packets or formatting board names on the telemetry path.
async fn drain_pipeline(
    mut input: mpsc::Receiver<ToPipeline>,
    pod_data: Arc<PodData>,
    received: Arc<AtomicU64>,
) {
    while let Some(message) = input.recv().await {
        match message {
            ToPipeline::Received(notification) => {
                if matches!(
                    &notification.event,
                    software_core::net::Event::Received(software_core::model::Packet::Data(_))
                ) {
                    received.fetch_add(1, Ordering::Relaxed);
                }
            }
            ToPipeline::Problem(problem) => {
                let board = problem.board.and_then(|id| pod_data.board_name(id));
                match problem.kind {
                    ProblemKind::Fatal => error!(?board, text = %problem.text, "fatal problem"),
                    ProblemKind::Shown => warn!(?board, text = %problem.text, "problem"),
                    ProblemKind::Silent => {}
                }
            }
            ToPipeline::OrderSent { .. } | ToPipeline::OrderFailed { .. } => {}
        }
    }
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
