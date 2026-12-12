//! Tests of the routing loop and workers with real queues and loopback TCP clients.
//!
//! Every wait is bounded ([`next`], [`stops`] and socket timeouts), so that a
//! broken expectation fails instead of hanging.

use super::*;
use software_core::model::{
    AdjId, Board, DataPacket, MacAddress, MessageLevel, Packet, PacketDef, PacketType, Port, Value,
};
use software_core::net::tcp::{self, Backoff, BoardLink, OsKeepAlive, TcpConfig, Unreachable};
use software_core::net::udp::UdpError;
use software_core::net::{ErrorReport, Event};
use software_core::protocol::DecodeError;
use std::collections::HashMap;
use std::error::Error;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::time::{sleep, timeout};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const WAIT: Duration = Duration::from_secs(3);
const HVSCU: BoardId = BoardId(1);
const VCU: BoardId = BoardId(2);

fn hvscu_addr() -> SocketAddr {
    SocketAddr::new(IpAddr::from([127, 0, 0, 7]), 50400)
}

fn vcu_addr() -> SocketAddr {
    SocketAddr::new(IpAddr::from([127, 0, 0, 8]), 50400)
}

fn board(id: BoardId, name: &str, addr: SocketAddr) -> Board {
    Board {
        id,
        name: name.to_string(),
        ip: addr.ip(),
        mac: MacAddress([0; 6]),
        packets: HashMap::from([{
            let order_id = AdjId(if id == HVSCU { 600 } else { 601 });
            (
                order_id,
                PacketDef {
                    id: order_id,
                    board: id,
                    name: format!("order_{}", order_id.0),
                    packet_type: PacketType::Order(vec![]),
                },
            )
        }]),
    }
}

/// The ADJ lookups: which protections and messages mean fault (see
/// [`policy::index_with_faults`]).
fn index() -> Arc<Index> {
    let mut pod = (*pod_data()).clone();
    let faults = policy::index_with_faults();
    let Some(board) = pod.boards.get_mut(&HVSCU) else {
        unreachable!("fixture board");
    };
    for slot in [1, 2] {
        let id = AdjId((slot << 13) | 3000);
        let Some(protection) = faults.packet(id) else {
            unreachable!("fixture protection");
        };
        board.packets.insert(id, protection.clone());
    }
    let levels = HashMap::from([
        (AdjId(2), MessageLevel::Fault),
        (AdjId(3), MessageLevel::Panic),
        (AdjId(4), MessageLevel::Warning),
        (AdjId(5), MessageLevel::Info),
    ]);
    Arc::new(Index::new(&pod, Some(&levels)))
}

fn pod_data() -> Arc<PodData> {
    Arc::new(PodData {
        boards: HashMap::from([
            (HVSCU, board(HVSCU, "HVSCU", hvscu_addr())),
            (VCU, board(VCU, "VCU", vcu_addr())),
        ]),
    })
}

fn data() -> Event {
    Event::Received(Packet::Data(DataPacket::new(AdjId(1000), vec![])))
}

/// A fault as `net::udp` reports it: with the address and the board it
/// resolved that address to.
fn fault_from(from: SocketAddr, board: BoardId) -> UdpError {
    UdpError::Fault {
        from,
        board: Some(board),
    }
}

fn decode_error() -> UdpError {
    UdpError::Decode {
        from: hvscu_addr(),
        board: Some(HVSCU),
        source: DecodeError::UnknownId(AdjId(9999)),
    }
}

fn order(id: u16) -> OrderPacket {
    OrderPacket::new(AdjId(id), vec![])
}

/// The next message on `queue`, failing if none arrives within [`WAIT`].
async fn next<T>(queue: &mut mpsc::Receiver<T>) -> Result<T, Box<dyn Error>> {
    timeout(WAIT, queue.recv())
        .await?
        .ok_or_else(|| "the queue closed".into())
}

/// How `event` stopped, failing if it does not within [`WAIT`].
async fn stops(event: JoinHandle<Stop>) -> Result<Stop, Box<dyn Error>> {
    Ok(timeout(WAIT, event).await??)
}

/// Inject errors directly into the router's input without exposing core's
/// internal Reporter::report method to station.
fn udp_errors(channels: &mut Channels) -> mpsc::Sender<ErrorReport> {
    let (sender, receiver) = mpsc::channel(16);
    channels.event.router.udp.errors = receiver;
    sender
}

async fn report(sender: &mpsc::Sender<ErrorReport>, error: UdpError) -> TestResult {
    sender
        .send(ErrorReport {
            at: SystemTime::now(),
            error: error.into(),
        })
        .await?;
    Ok(())
}

struct TcpPeers {
    index: Arc<Index>,
    clients: Arc<BoardClients>,
    peers: Vec<TcpStream>,
    // Reserve the offline port so another parallel test cannot listen on it.
    _offline: Option<TcpSocket>,
}

impl TcpPeers {
    async fn faults(&mut self, count: usize) -> TestResult {
        for peer in &mut self.peers {
            let mut bytes = vec![0xff; count * 2];
            timeout(WAIT, peer.read_exact(&mut bytes)).await??;
            assert_eq!(bytes, vec![0; count * 2]);
        }
        Ok(())
    }

    async fn no_frames(&mut self) -> TestResult {
        for peer in &mut self.peers {
            let mut byte = [0];
            assert!(
                timeout(Duration::from_millis(50), peer.read(&mut byte))
                    .await
                    .is_err(),
                "no extra frame should reach a board"
            );
        }
        Ok(())
    }

    async fn receive(&mut self, event: Event) -> TestResult {
        let index = &self.index;
        let bytes = match event {
            Event::Received(Packet::Protection(packet)) => {
                software_core::protocol::packet::protection::encode(&packet, index)?
            }
            Event::Received(Packet::Message(packet)) => {
                software_core::protocol::packet::message::encode(&packet, index)?
            }
            _ => return Err("fixture only sends protections and messages".into()),
        };
        timeout(WAIT, self.peers[0].write_all(&bytes)).await??;
        Ok(())
    }
}

/// Start two real clients and consume their initial Connected notifications so
/// each test starts with empty logging/pipeline queues. VCU can stay offline.
async fn start_tcp(channels: &mut Channels, offline_vcu: bool) -> TestResult<TcpPeers> {
    let first = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let mut listeners = vec![first];
    let mut links = vec![BoardLink {
        board: HVSCU,
        addr: listeners[0].local_addr()?,
        local_port: Port(0),
    }];
    let offline = if offline_vcu {
        let socket = TcpSocket::new_v4()?;
        socket.bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        links.push(BoardLink {
            board: VCU,
            addr: socket.local_addr()?,
            local_port: Port(0),
        });
        Some(socket)
    } else {
        let second = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        links.push(BoardLink {
            board: VCU,
            addr: second.local_addr()?,
            local_port: Port(0),
        });
        listeners.push(second);
        None
    };
    let index = index();
    let clients = Arc::new(tcp::spawn(
        TcpConfig {
            boards: links,
            connect_timeout: WAIT,
            backoff: Backoff::new(1000, 1000),
            heartbeat: Duration::ZERO,
            write_timeout: Duration::from_millis(200),
            os_keep_alive: OsKeepAlive {
                enable: false,
                time: Duration::ZERO,
                interval: Duration::ZERO,
                retries: 0,
            },
        },
        index.clone(),
        channels.tcp.clone(),
    ));
    let mut peers = Vec::new();
    for listener in listeners {
        peers.push(timeout(WAIT, listener.accept()).await??.0);
    }
    for _ in &peers {
        let notification = next(&mut channels.event.router.tcp.notifications).await?;
        assert!(matches!(notification.event, Event::Connected));
    }
    Ok(TcpPeers {
        index,
        clients,
        peers,
        _offline: offline,
    })
}

/// The next `n` notifications on `pipeline`, failing on anything else.
async fn shown(
    pipeline: &mut mpsc::Receiver<ToPipeline>,
    n: usize,
) -> Result<Vec<Arc<Notification>>, Box<dyn Error>> {
    let mut notifications = Vec::with_capacity(n);
    for _ in 0..n {
        let ToPipeline::Received(notification) = next(pipeline).await? else {
            return Err("expected a notification on pipeline".into());
        };
        notifications.push(notification);
    }
    Ok(notifications)
}

/// The next `n` data packets on ⑨, the telemetry queue to `pipeline`.
async fn shown_data(
    pipeline_data: &mut mpsc::Receiver<Arc<Notification>>,
    n: usize,
) -> Result<Vec<Arc<Notification>>, Box<dyn Error>> {
    let mut notifications = Vec::with_capacity(n);
    for _ in 0..n {
        let notification = next(pipeline_data).await?;
        assert!(
            matches!(notification.event, Event::Received(Packet::Data(_))),
            "only data packets go on ⑨"
        );
        notifications.push(notification);
    }
    Ok(notifications)
}

/// The next `n` notifications on `logging`, failing on anything else.
async fn logged(
    logging: &mut mpsc::Receiver<ToLogging>,
    n: usize,
) -> Result<Vec<Arc<Notification>>, Box<dyn Error>> {
    let mut notifications = Vec::with_capacity(n);
    for _ in 0..n {
        let ToLogging::Received(notification) = next(logging).await? else {
            return Err("expected a notification on logging".into());
        };
        notifications.push(notification);
    }
    Ok(notifications)
}

#[tokio::test]
async fn each_notification_reaches_logging_and_pipeline_as_the_same_copy() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    for _ in 0..3 {
        channels.udp.notify(HVSCU, data()).await?;
    }
    let _event = spawn(config, channels.event, pod_data(), index(), None);

    let logged = logged(&mut channels.logging, 3).await?;
    let shown = shown_data(&mut channels.pipeline_data, 3).await?;
    for (logged, shown) in logged.iter().zip(&shown) {
        assert!(Arc::ptr_eq(logged, shown), "one copy, shared");
    }
    Ok(())
}

#[tokio::test]
async fn errors_come_first_then_tcp_then_udp() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let errors = udp_errors(&mut channels);
    // Queued in the opposite order to the one they must come out in.
    channels.udp.notify(HVSCU, data()).await?;
    channels.tcp.notify(VCU, Event::Connected).await?;
    report(&errors, fault_from(hvscu_addr(), HVSCU)).await?;
    let _event = spawn(config, channels.event, pod_data(), index(), None);

    let ToPipeline::Notice(notice) = next(&mut channels.pipeline).await? else {
        unreachable!("the error comes first");
    };
    assert!(notice.text.contains("signalled a fault"), "{}", notice.text);

    let ToPipeline::Received(tcp) = next(&mut channels.pipeline).await? else {
        unreachable!("then the TCP notification");
    };
    assert!(matches!(tcp.event, Event::Connected));

    // Logging keeps the order across transports; pipeline gets the data on ⑨.
    let logged = logged(&mut channels.logging, 2).await?;
    assert!(matches!(logged[0].event, Event::Connected));
    assert!(matches!(logged[1].event, Event::Received(Packet::Data(_))));
    shown_data(&mut channels.pipeline_data, 1).await?;
    Ok(())
}

#[tokio::test]
async fn a_fatal_error_passes_on_what_was_queued_and_stops() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let errors = udp_errors(&mut channels);
    channels.udp.notify(HVSCU, data()).await?;
    channels.udp.notify(HVSCU, data()).await?;
    report(&errors, decode_error()).await?;
    let event = spawn(config, channels.event, pod_data(), index(), None);

    let ToPipeline::Notice(notice) = next(&mut channels.pipeline).await? else {
        unreachable!("the fatal error is shown first");
    };
    assert_eq!(notice.kind, NoticeKind::Fatal);
    assert_eq!(notice.board, Some(HVSCU), "the board the error carries");
    assert!(notice.text.starts_with("HVSCU: "), "{}", notice.text);

    // The data that arrived before the error still gets through, to both.
    shown_data(&mut channels.pipeline_data, 2).await?;
    logged(&mut channels.logging, 2).await?;

    let Stop::Fatal(stopped_by) = stops(event).await? else {
        unreachable!("a decode error is fatal");
    };
    assert_eq!(stopped_by, notice);
    Ok(())
}

#[tokio::test]
async fn a_board_fault_is_shown_once_per_board_and_sent_to_every_board_each_time() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let errors = udp_errors(&mut channels);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    for _ in 0..3 {
        report(&errors, fault_from(hvscu_addr(), HVSCU)).await?;
    }
    report(&errors, fault_from(vcu_addr(), VCU)).await?;
    // A marker: whatever comes before it on pipeline is all there is.
    channels.tcp.notify(HVSCU, Event::Connected).await?;

    let ToPipeline::Notice(first) = next(&mut channels.pipeline).await? else {
        unreachable!("HVSCU's first fault is shown");
    };
    let ToPipeline::Notice(second) = next(&mut channels.pipeline).await? else {
        unreachable!("VCU's first fault is shown");
    };
    let ToPipeline::Received(_) = next(&mut channels.pipeline).await? else {
        unreachable!("HVSCU's repeats are not shown");
    };
    assert_eq!(first.board, Some(HVSCU));
    assert_eq!(second.board, Some(VCU));
    assert_eq!(first.kind, NoticeKind::Warning);

    // Four faults arrived, so the fault goes out four times.
    tcp.faults(4).await?;
    assert!(
        !event.is_finished(),
        "a board fault does not stop the backend"
    );
    Ok(())
}

#[tokio::test]
async fn tcp_faults_are_shown_once_per_board_and_propagated_without_disconnecting() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    for peer in [0, 0, 1] {
        timeout(WAIT, tcp.peers[peer].write_all(&[0, 0])).await??;
        tcp.faults(1).await?;
    }
    for expected in [HVSCU, VCU] {
        let ToPipeline::Notice(notice) = next(&mut channels.pipeline).await? else {
            unreachable!("each board's first fault is shown");
        };
        assert_eq!(notice.board, Some(expected));
        assert_eq!(notice.kind, NoticeKind::Warning);
        assert!(notice.text.contains("signalled a fault"));
    }

    // The repeated HVSCU fault must not precede this marker as a third notice.
    tcp.receive(policy::message_sent(5)).await?;
    shown(&mut channels.pipeline, 1).await?;
    logged(&mut channels.logging, 1).await?;
    assert!(
        !event.is_finished(),
        "a board fault keeps the backend running"
    );

    // The same VCU session can still receive a normal order after its fault.
    channels.orders.send(order(601)).await?;
    let ToPipeline::OrderSent {
        board: Some(VCU), ..
    } = next(&mut channels.pipeline).await?
    else {
        unreachable!("the fault did not disconnect VCU");
    };
    let ToLogging::OrderSent {
        board: Some(VCU), ..
    } = next(&mut channels.logging).await?
    else {
        unreachable!("only the normal order is logged as sent");
    };
    let mut bytes = [0; 2];
    timeout(WAIT, tcp.peers[1].read_exact(&mut bytes)).await??;
    assert_eq!(bytes, 601_u16.to_le_bytes());
    tcp.no_frames().await?;
    Ok(())
}

#[tokio::test]
async fn faults_from_the_same_board_over_udp_and_tcp_share_one_notice() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let errors = udp_errors(&mut channels);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    report(&errors, fault_from(hvscu_addr(), HVSCU)).await?;
    let ToPipeline::Notice(notice) = next(&mut channels.pipeline).await? else {
        unreachable!("the first UDP fault is shown");
    };
    assert_eq!(notice.board, Some(HVSCU));
    tcp.faults(1).await?;
    timeout(WAIT, tcp.peers[0].write_all(&[0, 0])).await??;
    tcp.faults(1).await?;
    // Reporting on TCP must not add another notice for the same board.
    tcp.receive(policy::message_sent(5)).await?;
    shown(&mut channels.pipeline, 1).await?;
    Ok(())
}

#[tokio::test]
async fn a_tcp_fault_is_shown_without_broadcast_when_propagation_is_disabled() -> TestResult {
    let config = EventConfig {
        propagate_fault: false,
        ..EventConfig::default()
    };
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );
    timeout(WAIT, tcp.peers[0].write_all(&[0, 0])).await??;
    let ToPipeline::Notice(notice) = next(&mut channels.pipeline).await? else {
        unreachable!("the fault is shown even without propagation");
    };
    assert_eq!(notice.board, Some(HVSCU));
    assert_eq!(notice.kind, NoticeKind::Warning);
    tcp.no_frames().await?;
    assert!(!event.is_finished());
    Ok(())
}

#[tokio::test]
async fn a_fault_protection_or_message_is_forwarded_and_sent_to_every_board() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    tcp.receive(policy::protection_triggered(1)).await?;
    tcp.receive(policy::message_sent(2)).await?;
    tcp.receive(policy::message_sent(3)).await?;

    // They still reach the front as what they are, not as extra notices.
    shown(&mut channels.pipeline, 3).await?;
    logged(&mut channels.logging, 3).await?;
    tcp.faults(3).await?;
    Ok(())
}

#[tokio::test]
async fn a_warning_protection_or_message_is_only_forwarded() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    tcp.receive(policy::protection_triggered(2)).await?;
    tcp.receive(policy::message_sent(4)).await?;
    tcp.receive(policy::message_sent(5)).await?;

    shown(&mut channels.pipeline, 3).await?;
    tcp.no_frames().await?;
    Ok(())
}

#[tokio::test]
async fn a_fault_from_the_front_does_not_stop_a_board_fault_from_going_out() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    channels.orders.send(order(0)).await?;
    tcp.faults(1).await?;

    tcp.receive(policy::protection_triggered(1)).await?;
    tcp.faults(1).await?;
    Ok(())
}

#[tokio::test]
async fn propagating_a_board_fault_can_be_turned_off() -> TestResult {
    let config = EventConfig {
        propagate_fault: false,
        ..EventConfig::default()
    };
    let mut channels = channels(&config);
    let errors = udp_errors(&mut channels);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    report(&errors, fault_from(hvscu_addr(), HVSCU)).await?;
    let ToPipeline::Notice(_) = next(&mut channels.pipeline).await? else {
        unreachable!("the fault is still shown");
    };
    tcp.receive(policy::protection_triggered(1)).await?;
    shown(&mut channels.pipeline, 1).await?;
    tcp.no_frames().await?;
    Ok(())
}

#[tokio::test]
async fn closed_queues_do_not_hide_the_others() -> TestResult {
    let config = EventConfig::default();
    let Channels {
        udp,
        tcp,
        event,
        orders,
        notices,
        mut logging,
        pipeline: _pipeline,
        pipeline_data: _pipeline_data,
    } = channels(&config);
    drop((tcp, orders, notices));
    let _event = spawn(config, event, pod_data(), index(), None);

    udp.notify(HVSCU, data()).await?;
    let ToLogging::Received(notification) = next(&mut logging).await? else {
        unreachable!("the UDP notification gets through");
    };
    assert!(matches!(notification.event, Event::Received(_)));
    Ok(())
}

#[tokio::test]
async fn without_tcp_an_order_fails() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let _event = spawn(config, channels.event, pod_data(), index(), None);

    channels.orders.send(order(600)).await?;
    let ToPipeline::OrderFailed { order, reason, .. } = next(&mut channels.pipeline).await? else {
        unreachable!("the order fails");
    };
    assert_eq!(order.id, AdjId(600));
    assert_eq!(reason, orders::TCP_NOT_AVAILABLE);
    Ok(())
}

#[tokio::test]
async fn a_written_order_is_logged_and_shown() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    for (peer, id, expected_board) in [(0, 600, HVSCU), (1, 601, VCU)] {
        channels.orders.send(order(id)).await?;
        let ToLogging::OrderSent { board, order, at } = next(&mut channels.logging).await? else {
            unreachable!("the order is logged");
        };
        assert_eq!(board, Some(expected_board));
        assert_eq!(order.id, AdjId(id));
        let ToPipeline::OrderSent {
            board,
            order,
            at: shown_at,
        } = next(&mut channels.pipeline).await?
        else {
            unreachable!("the front is told the order went out");
        };
        assert_eq!(board, Some(expected_board));
        assert_eq!(order.id, AdjId(id));
        assert_eq!(at, shown_at);
        let mut bytes = [0xff; 2];
        timeout(WAIT, tcp.peers[peer].read_exact(&mut bytes)).await??;
        assert_eq!(bytes, id.to_le_bytes());
    }
    tcp.no_frames().await?;
    Ok(())
}

#[tokio::test]
async fn an_order_that_was_not_written_is_shown() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, true).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    channels.orders.send(order(601)).await?;
    let ToPipeline::OrderFailed { order, reason, .. } = next(&mut channels.pipeline).await? else {
        unreachable!("the order is shown as failed");
    };
    assert_eq!(order.id, AdjId(601));
    // The front shows the board's name next to the reason: no raw id in it.
    assert!(!reason.contains("BoardId"), "{reason}");
    assert!(reason.contains("disconnected"), "{reason}");
    // A marker on the same transport: the Send error queued before the direct
    // failure has now been consumed, without a duplicate Notice on pipeline.
    channels.tcp.notify(HVSCU, Event::Connected).await?;
    let ToPipeline::Received(_) = next(&mut channels.pipeline).await? else {
        unreachable!("send errors must not duplicate OrderFailed as a Notice");
    };
    let ToLogging::Received(_) = next(&mut channels.logging).await? else {
        unreachable!("failed orders must not be logged as sent");
    };
    tcp.no_frames().await?;
    Ok(())
}

#[tokio::test]
async fn invalid_orders_are_rejected_without_writing_or_logging_success() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    for rejected in [
        order(9999),
        order(2),
        OrderPacket::new(AdjId(600), vec![Value::Bool(true)]),
    ] {
        channels.orders.send(rejected.clone()).await?;
        let ToPipeline::OrderFailed { order, reason, .. } = next(&mut channels.pipeline).await?
        else {
            unreachable!("invalid orders must fail");
        };
        assert_eq!(order, rejected);
        if rejected.id == AdjId(600) {
            assert!(reason.contains("could not encode order"), "{reason}");
            // Preserve the protocol cause, not just SendError's outer message.
            assert!(
                reason.contains("needs 0 field(s)") && reason.contains("got 1"),
                "{reason}"
            );
        } else {
            assert!(reason.contains("no order is declared"), "{reason}");
        }
        assert!(channels.logging.try_recv().is_err());
    }
    tcp.no_frames().await?;
    Ok(())
}

#[tokio::test]
async fn order_id_0_is_the_fault_and_the_front_is_told() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    channels.orders.send(order(0)).await?;
    let ToPipeline::OrderSent { board, order, .. } = next(&mut channels.pipeline).await? else {
        unreachable!("the front is told the fault went out");
    };
    assert_eq!(board, None, "the fault goes to every board");
    assert_eq!(order.id, AdjId(0));
    let ToLogging::OrderSent { board: None, .. } = next(&mut channels.logging).await? else {
        unreachable!("the fault is logged");
    };

    tcp.faults(1).await?;
    tcp.no_frames().await?;
    Ok(())
}

#[tokio::test]
async fn a_fault_from_the_front_goes_out_even_if_one_was_sent_already() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let errors = udp_errors(&mut channels);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    // An automatic fault first: a board's, propagated to the others.
    report(&errors, fault_from(hvscu_addr(), HVSCU)).await?;
    tcp.faults(1).await?;

    channels.orders.send(order(0)).await?;
    let ToPipeline::Notice(_) = next(&mut channels.pipeline).await? else {
        unreachable!("the board's fault is shown first");
    };
    let ToPipeline::OrderSent { .. } = next(&mut channels.pipeline).await? else {
        unreachable!("then the front's fault, which went out again");
    };
    tcp.faults(1).await?;
    Ok(())
}

#[tokio::test]
async fn without_tcp_a_fault_from_the_front_fails() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let _event = spawn(config, channels.event, pod_data(), index(), None);

    channels.orders.send(order(0)).await?;
    let ToPipeline::OrderFailed { order, reason, .. } = next(&mut channels.pipeline).await? else {
        unreachable!("the front is told the fault did not go out");
    };
    assert_eq!(order.id, AdjId(0));
    assert_eq!(reason, orders::TCP_NOT_AVAILABLE);
    Ok(())
}

#[tokio::test]
async fn a_fault_from_the_front_is_sent_and_logged_with_a_board_offline() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, true).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    // Twice: the worker would send a warning for the first one before it
    // takes the second.
    for _ in 0..2 {
        channels.orders.send(order(0)).await?;
        let ToPipeline::OrderSent { board: None, .. } = next(&mut channels.pipeline).await? else {
            unreachable!("it reached every connected board, with no warning about VCU");
        };
        let ToLogging::OrderSent { board: None, .. } = next(&mut channels.logging).await? else {
            unreachable!("so it is logged");
        };
        tcp.faults(1).await?;
    }
    Ok(())
}

#[tokio::test]
async fn an_automatic_fault_does_not_warn_about_an_offline_board() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let errors = udp_errors(&mut channels);
    let mut tcp = start_tcp(&mut channels, true).await?;
    let _event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );

    report(&errors, fault_from(hvscu_addr(), HVSCU)).await?;
    let ToPipeline::Notice(fault) = next(&mut channels.pipeline).await? else {
        unreachable!("the board's fault is shown");
    };
    assert!(fault.text.contains("signalled a fault"), "{}", fault.text);
    tcp.faults(1).await?;

    // The worker takes this one after the automatic fault: a warning about
    // VCU would come first.
    channels.orders.send(order(0)).await?;
    let ToPipeline::OrderSent { board: None, .. } = next(&mut channels.pipeline).await? else {
        unreachable!("no warning: VCU is not connected, nothing failed");
    };
    tcp.faults(1).await?;
    Ok(())
}

#[test]
fn a_fault_warns_only_about_the_boards_whose_write_failed() {
    let pod_data = pod_data();
    let delivery = |sent, offline, failed| {
        fault::Delivery::new(
            Err(Unreachable {
                sent,
                offline,
                failed,
            }),
            &pod_data,
        )
    };

    let everyone = fault::Delivery::new(Ok(()), &pod_data);
    assert!(everyone.reached_any);
    assert_eq!(everyone.warning(), None);

    // The front already shows an offline board as disconnected.
    let offline = delivery(vec![HVSCU], vec![VCU], vec![]);
    assert!(offline.reached_any);
    assert_eq!(offline.warning(), None);

    // A write that was tried and failed may have left VCU without it.
    let failed = delivery(vec![HVSCU], vec![], vec![VCU]);
    assert!(failed.reached_any);
    let warning = failed.warning().unwrap_or_default();
    assert!(
        warning.contains("VCU") && !warning.contains("HVSCU"),
        "{warning}"
    );

    // Nothing went out: the reason says why.
    let nobody = delivery(vec![], vec![HVSCU, VCU], vec![]);
    assert!(!nobody.reached_any);
    assert_eq!(nobody.reason(), fault::NO_BOARD_CONNECTED);
    let nobody = delivery(vec![], vec![HVSCU], vec![VCU]);
    assert!(!nobody.reached_any);
    assert!(nobody.reason().contains("VCU"), "{}", nobody.reason());
}

#[tokio::test]
async fn a_station_notice_is_traced_shown_or_stops_as_its_module_says() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let event = spawn(config, channels.event, pod_data(), index(), None);

    let silent = Notice::now(NoticeKind::Silent, None, "only for the trace");
    let info = Notice::now(NoticeKind::Info, None, "recording started");
    let warning = Notice::now(NoticeKind::Warning, None, "something to show");
    channels.notices.send(silent).await?;
    channels.notices.send(info.clone()).await?;
    channels.notices.send(warning.clone()).await?;
    // The silent one went first, but only to the trace.
    let ToPipeline::Notice(first) = next(&mut channels.pipeline).await? else {
        unreachable!("an info notice reaches pipeline");
    };
    let ToPipeline::Notice(second) = next(&mut channels.pipeline).await? else {
        unreachable!("a warning reaches pipeline");
    };
    assert_eq!(first, info);
    assert_eq!(second, warning);
    assert!(!event.is_finished(), "neither stops the backend");

    let fatal = Notice::now(NoticeKind::Fatal, None, "the disk is full");
    channels.notices.send(fatal.clone()).await?;
    let Stop::Fatal(stopped_by) = stops(event).await? else {
        unreachable!("a fatal notice stops event");
    };
    assert_eq!(stopped_by, fatal);
    Ok(())
}

#[tokio::test]
async fn when_logging_stops_event_stops_and_tells_pipeline() -> TestResult {
    let config = EventConfig::default();
    let Channels {
        udp,
        tcp: _tcp,
        event,
        orders: _orders,
        notices: _notices,
        logging,
        mut pipeline,
        pipeline_data: _pipeline_data,
    } = channels(&config);
    drop(logging);
    let event = spawn(config, event, pod_data(), index(), None);

    udp.notify(HVSCU, data()).await?;
    let ToPipeline::Notice(notice) = next(&mut pipeline).await? else {
        unreachable!("pipeline is told that logging stopped");
    };
    assert_eq!(notice.kind, NoticeKind::Fatal);
    assert!(notice.text.contains("logging"), "{}", notice.text);

    let Stop::Fatal(_) = stops(event).await? else {
        unreachable!("losing logging is fatal");
    };
    Ok(())
}

#[tokio::test]
async fn when_net_closes_what_was_left_is_passed_on_and_event_stops() -> TestResult {
    let config = EventConfig::default();
    let Channels {
        udp,
        tcp,
        event,
        orders: _orders,
        notices: _notices,
        mut logging,
        pipeline: _pipeline,
        pipeline_data: _pipeline_data,
    } = channels(&config);
    udp.notify(HVSCU, data()).await?;
    udp.notify(HVSCU, data()).await?;
    drop((udp, tcp));
    let event = spawn(config, event, pod_data(), index(), None);

    // What was queued gets through.
    logged(&mut logging, 2).await?;

    let Stop::NetGone = stops(event).await? else {
        unreachable!("both transports are gone");
    };
    // Once event has stopped, logging's queue closes: logging can finish.
    assert!(timeout(WAIT, logging.recv()).await?.is_none());
    Ok(())
}

#[tokio::test]
async fn requested_shutdown_drains_notifications_with_live_reporters() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    channels.tcp.notify(VCU, Event::Connected).await?;
    channels.udp.notify(HVSCU, data()).await?;
    let (shutdown, request) = oneshot::channel();
    shutdown.send(()).map_err(|()| "shutdown receiver closed")?;
    let event = spawn_with_shutdown(config, channels.event, pod_data(), index(), None, request);

    assert!(matches!(stops(event).await?, Stop::Requested));
    shown(&mut channels.pipeline, 1).await?;
    shown_data(&mut channels.pipeline_data, 1).await?;
    logged(&mut channels.logging, 2).await?;
    assert!(channels.udp.notify(HVSCU, data()).await.is_err());
    assert!(channels.tcp.notify(VCU, Event::Connected).await.is_err());
    assert!(channels.orders.send(order(600)).await.is_err());
    Ok(())
}

#[tokio::test]
async fn requested_shutdown_interrupts_routing_blocked_on_a_consumer() -> TestResult {
    let config = EventConfig {
        logging_queue: 1,
        pipeline_queue: 1,
        drain_timeout: Duration::from_millis(50),
        ..EventConfig::default()
    };
    let mut channels = channels(&config);
    // Not telemetry: it goes on ⑥, which blocks when full (⑨ never does).
    for _ in 0..3 {
        channels.tcp.notify(VCU, Event::Connected).await?;
    }
    let (shutdown, request) = oneshot::channel();
    let event = spawn_with_shutdown(config, channels.event, pod_data(), index(), None, request);
    // Let a second notification reach logging. Pipeline is still full, so
    // the router cannot finish forwarding that notification.
    logged(&mut channels.logging, 2).await?;
    shutdown.send(()).map_err(|()| "shutdown receiver closed")?;
    assert!(matches!(stops(event).await?, Stop::Requested));
    Ok(())
}

#[tokio::test]
async fn fatal_shutdown_attempts_the_fault_even_when_pipeline_is_full() -> TestResult {
    let config = EventConfig {
        pipeline_queue: 1,
        fault_timeout: Duration::from_millis(300),
        ..EventConfig::default()
    };
    let mut channels = channels(&config);
    let mut tcp = start_tcp(&mut channels, false).await?;
    let event = spawn(
        config,
        channels.event,
        pod_data(),
        tcp.index.clone(),
        Some(tcp.clients.clone()),
    );
    // Not telemetry, so it takes ⑥'s only slot (⑨ never blocks). The slot
    // stays full throughout shutdown.
    channels.tcp.notify(HVSCU, Event::Connected).await?;
    logged(&mut channels.logging, 1).await?;
    channels
        .notices
        .send(Notice::now(NoticeKind::Fatal, None, "fatal test"))
        .await?;
    tcp.faults(1).await?;
    assert!(matches!(stops(event).await?, Stop::Fatal(notice) if notice.text == "fatal test"));
    Ok(())
}

#[tokio::test]
async fn a_fault_that_never_goes_out_does_not_block_the_stop() -> TestResult {
    let config = EventConfig {
        fault_timeout: Duration::from_millis(50),
        ..EventConfig::default()
    };
    let mut channels = channels(&config);
    let errors = udp_errors(&mut channels);
    // Exercise the router deadline directly: the receiver accepts the request
    // but deliberately never acknowledges it. No fake TCP implementation needed.
    let (fault_tx, mut fault_rx) = mpsc::channel(1);
    let mut router = Router::new(config, pod_data(), index(), channels.event.router, fault_tx);
    let event = tokio::spawn(async move {
        let halt = router.route().await;
        router.finish(halt).await
    });
    report(&errors, decode_error()).await?;
    let fault::FaultRequest::Automatic { done: Some(done) } = next(&mut fault_rx).await? else {
        unreachable!("the fault was requested with a completion signal");
    };
    let Stop::Fatal(_) = stops(event).await? else {
        unreachable!("a decode error is fatal");
    };
    assert!(
        done.is_closed(),
        "the router stopped waiting after its deadline"
    );
    Ok(())
}

#[tokio::test]
async fn data_goes_to_its_own_queue_and_everything_else_to_pipeline() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    channels.tcp.notify(HVSCU, Event::Connected).await?;
    channels
        .tcp
        .notify(HVSCU, policy::protection_triggered(2))
        .await?;
    channels.udp.notify(HVSCU, data()).await?;
    let _event = spawn(config, channels.event, pod_data(), index(), None);

    let shown = shown(&mut channels.pipeline, 2).await?;
    assert!(matches!(shown[0].event, Event::Connected));
    assert!(matches!(
        shown[1].event,
        Event::Received(Packet::Protection(_))
    ));
    shown_data(&mut channels.pipeline_data, 1).await?;

    sleep(Duration::from_millis(50)).await;
    assert!(channels.pipeline.try_recv().is_err(), "nothing else on ⑥");
    assert!(
        channels.pipeline_data.try_recv().is_err(),
        "nothing else on ⑨"
    );
    Ok(())
}

#[tokio::test]
async fn a_full_data_queue_drops_the_front_copy_without_stopping_event() -> TestResult {
    let config = EventConfig {
        pipeline_data_queue: 2,
        ..EventConfig::default()
    };
    let mut channels = channels(&config);
    let event = spawn(config, channels.event, pod_data(), index(), None);

    // ⑨ is never read meanwhile: pipeline is behind.
    for _ in 0..5 {
        channels.udp.notify(HVSCU, data()).await?;
    }
    channels.tcp.notify(HVSCU, Event::Connected).await?;

    // Logging gets everything, and event keeps routing: what comes after
    // the data still reaches pipeline on ⑥.
    logged(&mut channels.logging, 6).await?;
    let shown = shown(&mut channels.pipeline, 1).await?;
    assert!(matches!(shown[0].event, Event::Connected));

    // ⑨ holds what fit; the front's copy of the rest was dropped.
    shown_data(&mut channels.pipeline_data, 2).await?;
    assert!(channels.pipeline_data.try_recv().is_err());
    assert!(
        !event.is_finished(),
        "a slow front does not stop the backend"
    );
    Ok(())
}

#[tokio::test]
async fn closing_the_data_queue_means_pipeline_is_gone() -> TestResult {
    let config = EventConfig::default();
    let Channels {
        udp,
        tcp: _tcp,
        event,
        orders: _orders,
        notices: _notices,
        logging: _logging,
        pipeline: _pipeline,
        pipeline_data,
    } = channels(&config);
    drop(pipeline_data);
    let event = spawn(config, event, pod_data(), index(), None);

    udp.notify(HVSCU, data()).await?;
    let Stop::Fatal(notice) = stops(event).await? else {
        unreachable!("losing pipeline is fatal");
    };
    assert!(notice.text.contains("pipeline"), "{}", notice.text);
    Ok(())
}
