use super::*;
use software_core::adj;
use software_core::model::BoardId;
use software_core::net::tcp::{Backoff, OsKeepAlive};
use std::{io::ErrorKind, net::Ipv4Addr, path::PathBuf};
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpSocket},
    time::timeout,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn fixture_adj() -> Result<Adj, adj::LoadError> {
    adj::load_from_dir(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../core/src/adj/test/adj"))
}

fn names(boards: &[&str]) -> Vec<String> {
    boards.iter().map(|&name| name.to_owned()).collect()
}

/// A configuration for `boards` that records into `recordings`.
fn config(boards: &[&str], recordings: &std::path::Path) -> Config {
    let mut config = Config::new(names(boards));
    config.logging.logging_path = recordings.to_path_buf();
    config
}

#[test]
fn tcp_uses_adj_addresses_and_assigns_local_ports_in_board_id_order() -> TestResult {
    let adj = fixture_adj()?;
    let selected = tcp_config(&adj, &TcpSection::new(names(&["HVBMS", "VCU", "HVBMS"])))?
        .ok_or("missing TCP config")?;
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
    let all = tcp_config(
        &adj,
        &TcpSection::new(names(&["VCU", "LCU", "PCU", "HVBMS"])),
    )?
    .ok_or("missing TCP config for every board")?;
    assert_eq!(all.boards.len(), adj.pod_data.boards.len());
    assert!(tcp_config(&adj, &TcpSection::new(Vec::new()))?.is_none());
    Ok(())
}

#[test]
fn tcp_takes_its_times_from_the_configuration() -> TestResult {
    let adj = fixture_adj()?;
    let mut section = TcpSection::new(names(&["LCU"]));
    section.connect_timeout_ms = 10;
    section.backoff_min_ms = 20;
    section.backoff_max_ms = 30;
    section.heartbeat_ms = 0;
    section.write_timeout_ms = 40;
    let tcp = tcp_config(&adj, &section)?.ok_or("missing TCP config")?;
    assert_eq!(tcp.connect_timeout, Duration::from_millis(10));
    assert_eq!(tcp.backoff, Backoff::new(20, 30));
    assert_eq!(tcp.heartbeat, Duration::ZERO);
    assert_eq!(tcp.write_timeout, Duration::from_millis(40));
    Ok(())
}

#[test]
fn tcp_rejects_unknown_boards_and_invalid_port_configuration() -> TestResult {
    let mut adj = fixture_adj()?;
    let every = TcpSection::new(names(&["VCU", "LCU", "PCU", "HVBMS"]));
    assert!(matches!(
        tcp_config(&adj, &TcpSection::new(names(&["LCU", "NOT_A_BOARD"]))),
        Err(StartError::UnknownTcpBoard(name)) if name == "NOT_A_BOARD"
    ));
    adj.info
        .ports
        .insert("TCP_CLIENT".to_owned(), Port(u16::MAX));
    assert!(matches!(
        tcp_config(&adj, &every),
        Err(StartError::TcpClientPortOverflow(u16::MAX))
    ));
    adj.info.ports.remove("TCP_SERVER");
    assert!(matches!(
        tcp_config(&adj, &every),
        Err(StartError::MissingInAdj("ports.TCP_SERVER"))
    ));
    Ok(())
}

#[test]
fn new_resolves_udp_and_sntp_from_the_adj() -> TestResult {
    let recordings = tempfile::tempdir()?;
    let mut config = config(&["LCU"], recordings.path());
    config.sntp = true;
    let vehicle = Vehicle::new(config, fixture_adj()?, "test", false)?;

    let backend = Ipv4Addr::new(192, 168, 0, 9);
    assert_eq!(vehicle.udp.addr, SocketAddr::from((backend, 50400)));
    assert_eq!(vehicle.sntp, Some(SocketAddrV4::new(backend, 123)));
    assert_eq!(vehicle.tcp.map(|tcp| tcp.boards.len()), Some(1));
    assert!(!vehicle.event.propagate_fault);
    assert!(vehicle.run.directory().starts_with(recordings.path()));
    Ok(())
}

#[test]
fn sntp_falls_back_to_the_default_port_without_one_in_the_adj() -> TestResult {
    let recordings = tempfile::tempdir()?;
    let mut adj = fixture_adj()?;
    adj.info.ports.remove("SNTP");
    let mut config = config(&[], recordings.path());
    config.sntp = true;
    let vehicle = Vehicle::new(config, adj, "test", true)?;

    let backend = Ipv4Addr::new(192, 168, 0, 9);
    assert_eq!(
        vehicle.sntp,
        Some(SocketAddrV4::new(backend, NTP_DEFAULT_PORT.0))
    );
    Ok(())
}

#[test]
fn new_creates_nothing_when_the_configuration_does_not_fit_the_adj() -> TestResult {
    let recordings = tempfile::tempdir()?;

    let unknown = Vehicle::new(
        config(&["NOT_A_BOARD"], recordings.path()),
        fixture_adj()?,
        "test",
        true,
    );
    assert!(matches!(unknown, Err(StartError::UnknownTcpBoard(_))));

    let mut zero_flush = config(&[], recordings.path());
    zero_flush.logging.flush_interval_ms = 0;
    assert!(matches!(
        Vehicle::new(zero_flush, fixture_adj()?, "test", true),
        Err(StartError::Logging(logging::Error::InvalidWriterOptions))
    ));

    let mut no_backend = fixture_adj()?;
    no_backend.info.addresses.remove("backend");
    assert!(matches!(
        Vehicle::new(config(&[], recordings.path()), no_backend, "test", true),
        Err(StartError::MissingInAdj("addresses.backend"))
    ));

    assert!(
        std::fs::read_dir(recordings.path())?.next().is_none(),
        "a rejected configuration must not leave a recordings directory"
    );
    Ok(())
}

#[tokio::test]
async fn shutdown_joins_tcp_with_a_connected_and_an_offline_board() -> TestResult {
    let wait = Duration::from_secs(3);
    let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
    let listener = TcpListener::bind(local).await?;
    // Keep the address reserved without listening so reconnects cannot succeed.
    let offline = TcpSocket::new_v4()?;
    offline.bind(local)?;
    let tcp = TcpConfig {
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
        heartbeat: Duration::ZERO,
        write_timeout: wait,
        os_keep_alive: OsKeepAlive {
            enable: false,
            time: Duration::ZERO,
            interval: Duration::ZERO,
            retries: 0,
        },
    };
    let recordings = tempfile::tempdir()?;
    let config = config(&[], recordings.path());
    let vehicle = Vehicle {
        adj: Adj::default(),
        run: BackendRun::new(config.logging.logging_config(), "test")?,
        udp: UdpConfig {
            addr: local,
            recv_buffer: config.udp.recv_buffer,
            boards: Default::default(),
        },
        tcp: Some(tcp),
        http: local,
        sntp: None,
        event: config.event.event_config(true),
        pipeline: config.pipeline.pipeline_config(),
        writer: config.logging.writer_options(),
        heartbeat: config.websocket.heartbeat_timeout(),
        shutdown_grace: config.shutdown_grace(),
    };
    let (shutdown, request) = oneshot::channel();
    let station =
        tokio::spawn(vehicle.start_until(async { request.await.map_err(std::io::Error::other) }));

    let (mut peer, _) = timeout(wait, listener.accept()).await??;
    shutdown.send(()).map_err(|()| "station stopped early")?;
    assert!(matches!(timeout(wait, station).await???, Stop::Requested));
    let result = timeout(wait, peer.read(&mut [0])).await?;
    assert!(
        matches!(result, Ok(0))
            || matches!(result, Err(error) if error.kind() == ErrorKind::ConnectionReset),
        "TCP socket must be closed by the time station returns"
    );
    Ok(())
}
