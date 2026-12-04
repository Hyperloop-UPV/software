//! Interactive UDP/TCP logging runner for Chimera load tests.
//!
//! Loads an ADJv3, starts UDP/TCP -> event -> the real logging writer,
//! and offers start/stop/exit on stdin or an optional WebSocket test page.
//!
//! Terminal orders go through event and TCP; keep-alives and faults are disabled.
//! --web-bind enables the logging test page and WebSocket controls.
//!
//! Set STATION_TCP_BOARDS to a comma-separated list of board names.
//! An empty value enables UDP-only mode.
//! If unset, all ADJ boards are selected.

mod terminal;
mod web_test;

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
    model::{
        AdjId, MeasurementKind, MessageLevel, NumericKind, OrderPacket, PacketType, PodData, Port,
        Value,
    },
    net::{
        Reporter,
        tcp::{self, Backoff, BoardClients, BoardLink, TcpConfig, TcpTasks},
        udp::{UdpConfig, UdpError, spawn_udp},
    },
    protocol::Index,
};

use station::{
    event::{self, ProblemKind, Stop, ToPipeline},
    logging::{
        self, BackendRun, Config, Logging, MeasurementKey, Phase, SessionId, SessionSelection,
        WriterOptions,
    },
};

use tokio::{
    sync::{mpsc, oneshot},
    task::JoinError,
};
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

    #[error("unknown TCP board {0:?}")]
    UnknownTcpBoard(String),

    #[error("TCP client ports overflow starting at {0}")]
    TcpClientPortOverflow(u16),

    #[error("STATION_TCP_BOARDS is not valid Unicode")]
    TcpBoardsEnv(#[source] std::env::VarError),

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

    #[error("logging test HTTP server failed")]
    Web(#[source] std::io::Error),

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
            error!(
                error = %event::full_message(&error),
                "stopping"
            );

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

    // Resolve TCP configuration before starting network tasks.
    let tcp_boards = match std::env::var("STATION_TCP_BOARDS") {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => return Err(StartError::TcpBoardsEnv(error)),
    };

    let tcp_config = tcp_config(&adj, tcp_boards.as_deref())?;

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

    info!(
        directory = %run.directory().display(),
        measurements = selection.measurements.len(),
        "logging service prepared; no session recording yet"
    );

    let runtime = tokio::runtime::Runtime::new().map_err(StartError::Runtime)?;

    runtime.block_on(serve(addr, options, adj, index, run, selection, tcp_config))
}

/// Local mode is read-only: it neither downloads nor switches
/// the supplied ADJ.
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

    info!(
        %commit,
        path = %path.display(),
        boards = adj.pod_data.boards.len(),
        "ADJ loaded"
    );

    Ok((adj, commit))
}

/// Resolve the backend's UDP listening address from the ADJ.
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

/// Resolve TCP connections from the ADJ.
///
/// - None: connect to all declared boards.
/// - Some(""): disable TCP.
/// - Some("VCU,HVBMS"): connect only to those boards.
fn tcp_config(adj: &Adj, selected: Option<&str>) -> Result<Option<TcpConfig>, StartError> {
    let mut boards: Vec<_> = match selected {
        Some(names) => {
            let mut boards = Vec::new();

            for name in names
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
            {
                let board = adj
                    .pod_data
                    .boards
                    .values()
                    .find(|board| board.name == name)
                    .ok_or_else(|| StartError::UnknownTcpBoard(name.to_owned()))?;

                boards.push(board);
            }

            boards
        }

        None => adj.pod_data.boards.values().collect(),
    };

    // Deterministic local port assignment.
    boards.sort_by_key(|board| board.id.0);
    boards.dedup_by_key(|board| board.id);

    if boards.is_empty() {
        return Ok(None);
    }

    let ports = &adj.info.ports;

    // Preserve compatibility with UDP-only ADJs and test fixtures.
    if selected.is_none() && !ports.contains_key("TCP_SERVER") && !ports.contains_key("TCP_CLIENT")
    {
        warn!("ADJ has no TCP ports; running with UDP only");
        return Ok(None);
    }

    let server = ports
        .get("TCP_SERVER")
        .ok_or(StartError::MissingInAdj("ports.TCP_SERVER"))?
        .0;

    let base = ports
        .get("TCP_CLIENT")
        .ok_or(StartError::MissingInAdj("ports.TCP_CLIENT"))?
        .0;

    let boards = boards
        .into_iter()
        .enumerate()
        .map(|(i, board)| {
            let local_port = if base == 0 {
                // Let the operating system choose the local port.
                0
            } else {
                u16::try_from(i)
                    .ok()
                    .and_then(|offset| base.checked_add(offset))
                    .ok_or(StartError::TcpClientPortOverflow(base))?
            };

            Ok(BoardLink {
                board: board.id,
                addr: SocketAddr::new(board.ip, server),
                local_port: Port(local_port),
            })
        })
        .collect::<Result<Vec<_>, StartError>>()?;

    Ok(Some(TcpConfig {
        boards,
        connect_timeout: Duration::from_secs(1),
        write_timeout: Duration::from_secs(2),
        keep_alive: Duration::ZERO,
        backoff: Backoff::new(100, 5000),
    }))
}

/// Start the TCP supervisors when TCP is enabled.
///
/// Keep the clients for event's order worker and the tasks for orderly shutdown.
fn start_tcp(
    config: Option<TcpConfig>,
    index: Arc<Index>,
    reporter: Reporter,
) -> Option<(Arc<BoardClients>, TcpTasks)> {
    let config = config?;

    let (clients, tasks) = tcp::spawn_managed(config, index, reporter);

    Some((Arc::new(clients), tasks))
}

/// Resolve terminal values against the ADJ before queuing an order. The real
/// protocol encoder checks field ranges and enum indices; TCP encodes it again
/// when sending. Integer arguments must be whole to avoid silently truncating.
fn terminal_order(index: &Index, id: u16, arguments: &[String]) -> Result<OrderPacket, String> {
    let definition = index
        .packet(AdjId(id))
        .ok_or_else(|| format!("unknown order {id}"))?;
    let PacketType::Order(fields) = &definition.packet_type else {
        return Err(format!("{id} is not an order"));
    };
    if arguments.len() != fields.len() {
        return Err(format!(
            "order {id} expects {} values, got {}",
            fields.len(),
            arguments.len()
        ));
    }
    let values = fields
        .iter()
        .zip(arguments)
        .map(|(field, text)| {
            let invalid = || format!("invalid value {text:?} for {}", field.alias);
            match &field.kind {
                MeasurementKind::Boolean => {
                    text.parse::<bool>().map(Value::Bool).map_err(|_| invalid())
                }
                kind => {
                    let number = text.parse::<f64>().map_err(|_| invalid())?;
                    if !number.is_finite() {
                        return Err(invalid());
                    }
                    if matches!(kind, MeasurementKind::Numeric { wire_type }
                    if !matches!(wire_type, NumericKind::F32 | NumericKind::F64))
                        && number.fract() != 0.0
                    {
                        return Err(invalid());
                    }
                    Ok(Value::Number(number))
                }
            }
        })
        .collect::<Result<Vec<_>, String>>()?;
    let order = OrderPacket::new(AdjId(id), values);
    software_core::protocol::tcp::encode_order(&order, index)
        .map_err(|error| event::full_message(&error))?;
    Ok(order)
}

/// Select all declared data measurements, deduplicating variables
/// repeated in more than one packet.
///
/// No frontend or live connection list is used.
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

/// Start the network transports, event router and logging service.
async fn serve(
    addr: SocketAddr,
    options: Options,
    adj: Arc<Adj>,
    index: Arc<Index>,
    run: BackendRun,
    selection: SessionSelection,
    tcp_config: Option<TcpConfig>,
) -> Result<ExitCode, StartError> {
    let config = event::EventConfig {
        logging_queue: options.logging_queue,

        // This is a logging test runner, not the control station.
        propagate_fault: false,

        ..Default::default()
    };

    // Create all communication channels.
    let event::Channels {
        udp,
        tcp,
        event: ends,
        orders,
        problems,
        logging: input,
        pipeline,
    } = event::channels(&config);

    // Terminal commands use orders; there are no external problem producers.
    drop(problems);

    // Start the logging service.
    let logger = Arc::new(Logging::new(
        run,
        adj.clone(),
        index.clone(),
        input,
        WriterOptions::default(),
    )?);
    // Bind before starting producers so an unavailable HTTP port fails cleanly.
    let web_listener = match options.web_bind {
        Some(addr) => Some(
            tokio::net::TcpListener::bind(addr)
                .await
                .map_err(StartError::Web)?,
        ),
        None => None,
    };
    let web_address = web_listener
        .as_ref()
        .map(|listener| listener.local_addr())
        .transpose()
        .map_err(StartError::Web)?;

    let mut commands = terminal::commands().map_err(StartError::Terminal)?;

    // Start UDP reception.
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

    // Start TCP reception.
    let tcp_board_count = tcp_config.as_ref().map_or(0, |config| config.boards.len());

    let (tcp_clients, tcp_tasks) = match start_tcp(tcp_config, index.clone(), tcp) {
        Some((clients, tasks)) => (Some(clients), Some(tasks)),
        None => (None, None),
    };

    info!(
        %addr,
        tcp_boards = tcp_board_count,
        "network transports started"
    );

    let mut web = web_listener.map(|listener| {
        web_test::WebTest::start(
            listener,
            adj.clone(),
            index.clone(),
            orders.clone(),
            logger.clone(),
        )
    });
    let web_client = web.as_ref().map(|server| server.client.clone());
    let received = Arc::new(AtomicU64::new(0));
    let pod_data = Arc::new(adj.pod_data.clone());

    // Drain pipeline events so the event router never blocks
    // because of an inactive frontend.
    let pipeline_task = tokio::spawn(drain_pipeline(
        pipeline,
        pod_data.clone(),
        received.clone(),
        web_client,
    ));

    // TCP and UDP notifications and terminal orders all pass through event.
    // BoardClients retain Reporter senders, so channel closure alone cannot
    // signal shutdown while event still owns the clients. Request it explicitly.
    let (stop_event, shutdown_event) = oneshot::channel();
    let mut event_task = event::spawn_with_shutdown(
        config,
        ends,
        pod_data,
        index.clone(),
        tcp_clients,
        shutdown_event,
    );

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
        "READY udp={addr} tcp_boards={tcp_board_count} \
         queue_capacity={} recording=false",
        options.logging_queue
    );

    if let Some(addr) = web_address {
        println!("WEB http://{addr}/logging-test");
    }
    terminal::menu();

    // Terminal control and service monitoring.
    loop {
        tokio::select! {
            biased;

            signal = tokio::signal::ctrl_c() => {
                if let Err(error) = signal {
                    terminal_error = Some(StartError::CtrlC(error));
                }

                requested_exit = true;
                break;
            }

            result = async {
                match &mut web { Some(server) => server.failed().await, None => std::future::pending().await }
            } => {
                terminal_error = Some(StartError::Web(result.err().unwrap_or_else(|| std::io::Error::other("HTTP stopped"))));
                break;
            }

            result = &mut event_task => {
                event_finished = Some(result);
                break;
            }

            status = changes.changed() => {
                show_stop(&logger, &mut shown_stop, None);

                if status.is_err()
                    || logger.status().phase == Phase::Closed
                {
                    break;
                }
            }

            _ = timer.tick() => {
                probe.print(
                    logger.status().metrics,
                    received.load(Ordering::Relaxed),
                );
            }

            command = commands.recv() => match command {
                Some(Ok(Command::Start)) => {
                    match logger.play(selection.clone()).await {
                        Ok(session) => {
                            println!(
                                "RECORDING session={} directory={}",
                                session.id.get(),
                                session.directory.display()
                            );
                        }

                        Err(error) => {
                            eprintln!(
                                "START FAILED: {}",
                                event::full_message(&error)
                            );
                        }
                    }
                }

                Some(Ok(Command::Stop)) => {
                    let started = Instant::now();

                    if let Err(error) = logger.stop().await {
                        eprintln!(
                            "STOP FAILED: {}",
                            event::full_message(&error)
                        );
                    }

                    if !show_stop(
                        &logger,
                        &mut shown_stop,
                        Some(started.elapsed()),
                    ) {
                        println!("Logging is already stopped.");
                    }

                    probe.print(
                        logger.status().metrics,
                        received.load(Ordering::Relaxed),
                    );
                }

                Some(Ok(Command::Order { id, values })) => {
                    match terminal_order(&index, id, &values) {
                        Ok(order) => match orders.try_send(order) {
                            Ok(()) => println!("ORDER QUEUED id={id}"),
                            Err(error) => eprintln!("ORDER REJECTED id={id}: {error}"),
                        },
                        Err(error) => eprintln!("ORDER REJECTED id={id}: {error}"),
                    }
                }

                Some(Ok(Command::Exit)) | None => {
                    requested_exit = true;
                    break;
                }

                Some(Err(error)) => {
                    terminal_error =
                        Some(StartError::Terminal(error));

                    break;
                }
            },
        }
    }

    // Shutdown:
    // 1. Stop UDP and TCP producers.
    // 2. Wait for event to drain its queues.
    // 3. Flush and close logging.
    // 4. Join pipeline.
    let shutdown_started = Instant::now();

    drop(orders);

    udp_task.abort();
    let _ = udp_task.await;

    if let Some(tasks) = tcp_tasks {
        tasks.shutdown().await;
    }

    let _ = stop_event.send(());

    let event_result = match event_finished {
        Some(result) => result,
        None => event_task.await,
    };

    let logging_result = logger.shutdown().await;
    let pipeline_result = pipeline_task.await;
    if let Some(web) = web {
        web.shutdown().await;
    }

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
            error!(
                reason = %problem.text,
                "event stopped after a fatal error"
            );

            Ok(ExitCode::FAILURE)
        }

        Stop::Requested => Ok(ExitCode::SUCCESS),

        Stop::NetGone if requested_exit => Ok(ExitCode::SUCCESS),

        Stop::NetGone => {
            error!("network transports stopped on their own");

            Ok(ExitCode::FAILURE)
        }
    }
}

/// Display the most recent logging stop report only once.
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
        "STOPPED session={} reason={:?} errors={} \
         drain_ms={} directory={}",
        report.session.id.get(),
        report.reason,
        report.errors.len(),
        elapsed
            .map(|time| { format!("{:.3}", time.as_secs_f64() * 1000.0) })
            .unwrap_or_else(|| "n/a".into()),
        report.session.directory.display()
    );

    for error in report.errors {
        eprintln!("LOGGING ERROR: {error}");
    }

    true
}

/// Keep pipeline draining without printing packets or formatting
/// board names on the telemetry path.
///
/// Only data packets contribute to the original telemetry
/// counter. TCP messages and protections are still recorded
/// by the logging service.
async fn drain_pipeline(
    mut input: mpsc::Receiver<ToPipeline>,
    pod_data: Arc<PodData>,
    received: Arc<AtomicU64>,
    broker: Option<station::websocket::broker::BrokerClient>,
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
                    ProblemKind::Fatal => {
                        error!(
                            ?board,
                            text = %problem.text,
                            "fatal problem"
                        );
                    }

                    ProblemKind::Shown => {
                        warn!(
                            ?board,
                            text = %problem.text,
                            "problem"
                        );
                    }

                    ProblemKind::Silent => {}
                }
            }

            ToPipeline::OrderSent { board, order, .. } => {
                let board = board
                    .and_then(|id| pod_data.board_name(id))
                    .unwrap_or("all");
                let text = format!("ORDER SENT id={} board={board}", order.id.0);
                println!("{text}");
                if let Some(broker) = &broker {
                    logging::websocket::publish_notice(broker, MessageLevel::Info, text).await;
                }
            }
            ToPipeline::OrderFailed { order, reason, .. } => {
                let text = format!("ORDER FAILED id={}: {reason}", order.id.0);
                println!("{text}");
                if let Some(broker) = &broker {
                    logging::websocket::publish_notice(broker, MessageLevel::Warning, text).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use software_core::model::BoardId;

    use std::{io::ErrorKind, net::Ipv4Addr};

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpSocket},
        time::timeout,
    };

    fn fixture_adj() -> Result<Adj, StartError> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../core/src/adj/test/adj");

        load_adj(Some(&path)).map(|(adj, _)| adj)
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
                (3, SocketAddr::from(([192, 168, 1, 3], 50500)), 50401,),
                (7, SocketAddr::from(([192, 168, 1, 7], 50500)), 50402,),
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
            Err(StartError::UnknownTcpBoard(name))
                if name == "NOT_A_BOARD"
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
    async fn tcp_message_is_logged_and_shutdown_joins_connected_and_offline_boards()
    -> Result<(), Box<dyn std::error::Error>> {
        let wait = Duration::from_secs(3);

        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));

        let listener = TcpListener::bind(local).await?;

        // Reserve an address without listening, so this board
        // remains offline and cannot reconnect.
        let offline = TcpSocket::new_v4()?;
        offline.bind(local)?;

        let config = TcpConfig {
            boards: vec![
                BoardLink {
                    board: BoardId(3),
                    addr: listener.local_addr()?,
                    local_port: Port(0),
                },
                BoardLink {
                    board: BoardId(7),
                    addr: offline.local_addr()?,
                    local_port: Port(0),
                },
            ],

            connect_timeout: wait,
            backoff: Backoff::new(60_000, 60_000),
            keep_alive: Duration::ZERO,
            write_timeout: wait,
        };

        let adj = Arc::new(fixture_adj()?);

        let index = Arc::new(Index::new(&adj.pod_data, Some(&adj.info.message_levels)));

        let temp = tempfile::tempdir()?;

        let run = BackendRun::new_at(
            Config {
                logging_path: temp.path().to_path_buf(),
                time_unit: station::logging::TimeUnit::Microseconds,
            },
            "test",
            jiff::Timestamp::now(),
        )?;

        let event_config = event::EventConfig {
            propagate_fault: false,
            ..Default::default()
        };

        let event::Channels {
            udp,
            tcp,
            event: ends,
            orders,
            problems,
            logging,
            mut pipeline,
        } = event::channels(&event_config);

        drop((udp, orders, problems));

        let logger = Logging::new(
            run,
            adj.clone(),
            index.clone(),
            logging,
            WriterOptions::default(),
        )?;

        let session = logger.play(all_measurements(&adj)).await?;

        let (_, tcp_tasks) =
            start_tcp(Some(config), index.clone(), tcp).ok_or("TCP not started")?;

        let event_task = event::spawn(
            event_config,
            ends,
            Arc::new(adj.pod_data.clone()),
            index,
            None,
        );

        // Simulate the board's TCP server.
        let (mut peer, _) = timeout(wait, listener.accept()).await??;

        // Message ID 3 is declared as Warning in the fixture.
        peer.write_all(b"\x03\x00\x0c\x1e\x00\x00test\x00TCP logging test\x00")
            .await?;

        // Wait until the TCP notification has been routed.
        timeout(wait, async {
            while let Some(message) = pipeline.recv().await {
                if let ToPipeline::Received(notification) = message
                    && matches!(
                        &notification.event,
                        software_core::net::Event::Received(
                            software_core::model::Packet::Message(packet)
                        ) if packet.message == "TCP logging test"
                    )
                {
                    return Ok(());
                }
            }

            Err("pipeline closed before receiving the TCP message")
        })
        .await??;

        // Stop recording and verify that the TCP message reached disk.
        logger.stop().await?;

        let messages = std::fs::read_to_string(session.directory.join("messages/messages.csv"))?;

        assert!(messages.contains("TCP logging test"), "{messages}");

        // Both connected and offline supervisors must stop.
        timeout(wait, tcp_tasks.shutdown()).await?;

        assert!(matches!(timeout(wait, event_task).await??, Stop::NetGone));

        logger.shutdown().await?;

        let result = timeout(wait, peer.read(&mut [0])).await?;

        assert!(
            matches!(result, Ok(0))
                || matches!(
                    result,
                    Err(error)
                        if error.kind() == ErrorKind::ConnectionReset
                ),
            "TCP socket must be closed by the time station returns"
        );

        Ok(())
    }
}
