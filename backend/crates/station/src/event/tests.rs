//! Tests of the routing loop and the workers, with real queues and a fake
//! TCP client. No sockets.
//!
//! Every wait is bounded ([`next`], [`stops`], [`eventually`]), so that a
//! broken expectation fails instead of hanging.

use super::*;
use software_core::model::{AdjId, Board, DataPacket, MacAddress, Packet};
use software_core::net::Event;
use software_core::net::udp::UdpError;
use software_core::protocol::DecodeError;
use std::collections::HashMap;
use std::error::Error;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::time::{sleep, timeout};

type TestResult = Result<(), Box<dyn Error>>;

const WAIT: Duration = Duration::from_secs(1);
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
        packets: HashMap::new(),
    }
}

/// The ADJ lookups: which protections and messages mean fault (see
/// [`policy::index_with_faults`]).
fn index() -> Arc<Index> {
    Arc::new(policy::index_with_faults())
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

/// Waits until `condition` holds, failing after [`WAIT`].
async fn eventually(condition: impl Fn() -> bool) -> TestResult {
    timeout(WAIT, async {
        while !condition() {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    Ok(())
}

/// A TCP client that counts what it is asked to do.
#[derive(Debug, Default)]
struct FakeTcp {
    orders: AtomicUsize,
    faults: AtomicUsize,
    /// Every order fails with this reason.
    refuse_orders: Option<&'static str>,
    /// The fault does not reach these boards.
    unreachable: Vec<BoardId>,
    /// The fault never finishes sending.
    fault_hangs: bool,
}

impl TcpLink for FakeTcp {
    fn send(&self, _order: OrderPacket) -> BoxFuture<'_, Result<BoardId, String>> {
        Box::pin(async move {
            self.orders.fetch_add(1, Ordering::SeqCst);
            match self.refuse_orders {
                Some(reason) => Err(reason.to_string()),
                None => Ok(HVSCU),
            }
        })
    }

    fn send_fault(&self) -> BoxFuture<'_, Result<(), Vec<BoardId>>> {
        Box::pin(async move {
            self.faults.fetch_add(1, Ordering::SeqCst);
            if self.fault_hangs {
                std::future::pending::<()>().await;
            }
            if self.unreachable.is_empty() {
                Ok(())
            } else {
                Err(self.unreachable.clone())
            }
        })
    }
}

fn as_link(fake: &Arc<FakeTcp>) -> Option<Arc<dyn TcpLink>> {
    let link: Arc<dyn TcpLink> = fake.clone();
    Some(link)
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
    // Queued in the opposite order to the one they must come out in.
    channels.udp.notify(HVSCU, data()).await?;
    channels.tcp.notify(VCU, Event::Connected).await?;
    channels.udp.report(fault_from(hvscu_addr(), HVSCU)).await?;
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
    channels.udp.notify(HVSCU, data()).await?;
    channels.udp.notify(HVSCU, data()).await?;
    channels.udp.report(decode_error()).await?;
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
    let fake = Arc::new(FakeTcp::default());
    let event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    for _ in 0..3 {
        channels.udp.report(fault_from(hvscu_addr(), HVSCU)).await?;
    }
    channels.udp.report(fault_from(vcu_addr(), VCU)).await?;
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
    eventually(|| fake.faults.load(Ordering::SeqCst) == 4).await?;
    assert!(
        !event.is_finished(),
        "a board fault does not stop the backend"
    );
    Ok(())
}

#[tokio::test]
async fn a_fault_protection_or_message_is_forwarded_and_sent_to_every_board() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let fake = Arc::new(FakeTcp::default());
    let _event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    channels
        .tcp
        .notify(HVSCU, policy::protection_triggered(1))
        .await?;
    channels.tcp.notify(HVSCU, policy::message_sent(2)).await?;
    channels.tcp.notify(HVSCU, policy::message_sent(3)).await?;

    // They still reach the front as what they are, not as extra notices.
    shown(&mut channels.pipeline, 3).await?;
    logged(&mut channels.logging, 3).await?;
    eventually(|| fake.faults.load(Ordering::SeqCst) == 3).await?;
    Ok(())
}

#[tokio::test]
async fn a_warning_protection_or_message_is_only_forwarded() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let fake = Arc::new(FakeTcp::default());
    let _event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    channels
        .tcp
        .notify(HVSCU, policy::protection_triggered(2))
        .await?;
    channels.tcp.notify(HVSCU, policy::message_sent(4)).await?;
    channels.tcp.notify(HVSCU, policy::message_sent(5)).await?;

    shown(&mut channels.pipeline, 3).await?;
    sleep(Duration::from_millis(50)).await;
    assert_eq!(fake.faults.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn a_fault_from_the_front_does_not_stop_a_board_fault_from_going_out() -> TestResult {
    let config = EventConfig::default();
    let channels = channels(&config);
    let fake = Arc::new(FakeTcp::default());
    let _event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    channels.orders.send(order(0)).await?;
    eventually(|| fake.faults.load(Ordering::SeqCst) == 1).await?;

    channels
        .tcp
        .notify(HVSCU, policy::protection_triggered(1))
        .await?;
    eventually(|| fake.faults.load(Ordering::SeqCst) == 2).await?;
    Ok(())
}

#[tokio::test]
async fn propagating_a_board_fault_can_be_turned_off() -> TestResult {
    let config = EventConfig {
        propagate_fault: false,
        ..EventConfig::default()
    };
    let mut channels = channels(&config);
    let fake = Arc::new(FakeTcp::default());
    let _event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    channels.udp.report(fault_from(hvscu_addr(), HVSCU)).await?;
    let ToPipeline::Notice(_) = next(&mut channels.pipeline).await? else {
        unreachable!("the fault is still shown");
    };
    channels
        .tcp
        .notify(HVSCU, policy::protection_triggered(1))
        .await?;
    shown(&mut channels.pipeline, 1).await?;
    sleep(Duration::from_millis(50)).await;
    assert_eq!(fake.faults.load(Ordering::SeqCst), 0);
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

    channels.orders.send(order(5)).await?;
    let ToPipeline::OrderFailed { order, reason, .. } = next(&mut channels.pipeline).await? else {
        unreachable!("the order fails");
    };
    assert_eq!(order.id, AdjId(5));
    assert_eq!(reason, orders::TCP_NOT_AVAILABLE);
    Ok(())
}

#[tokio::test]
async fn a_written_order_is_logged_and_shown() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let fake = Arc::new(FakeTcp::default());
    let _event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    channels.orders.send(order(5)).await?;
    let ToLogging::OrderSent { board, order, .. } = next(&mut channels.logging).await? else {
        unreachable!("the order is logged");
    };
    assert_eq!(board, Some(HVSCU));
    assert_eq!(order.id, AdjId(5));

    let ToPipeline::OrderSent { board, order, .. } = next(&mut channels.pipeline).await? else {
        unreachable!("the front is told the order went out");
    };
    assert_eq!(board, Some(HVSCU));
    assert_eq!(order.id, AdjId(5));
    Ok(())
}

#[tokio::test]
async fn an_order_that_was_not_written_is_shown() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let fake = Arc::new(FakeTcp {
        refuse_orders: Some("board not connected"),
        ..FakeTcp::default()
    });
    let _event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    channels.orders.send(order(5)).await?;
    let ToPipeline::OrderFailed { reason, .. } = next(&mut channels.pipeline).await? else {
        unreachable!("the order is shown as failed");
    };
    assert_eq!(reason, "board not connected");
    Ok(())
}

#[tokio::test]
async fn order_id_0_is_the_fault_and_the_front_is_told() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let fake = Arc::new(FakeTcp::default());
    let _event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    channels.orders.send(order(0)).await?;
    let ToPipeline::OrderSent { board, order, .. } = next(&mut channels.pipeline).await? else {
        unreachable!("the front is told the fault went out");
    };
    assert_eq!(board, None, "the fault goes to every board");
    assert_eq!(order.id, AdjId(0));
    let ToLogging::OrderSent { board: None, .. } = next(&mut channels.logging).await? else {
        unreachable!("the fault is logged");
    };

    assert_eq!(fake.faults.load(Ordering::SeqCst), 1);
    assert_eq!(
        fake.orders.load(Ordering::SeqCst),
        0,
        "not written as an order"
    );
    Ok(())
}

#[tokio::test]
async fn a_fault_from_the_front_goes_out_even_if_one_was_sent_already() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let fake = Arc::new(FakeTcp::default());
    let _event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    // An automatic fault first: a board's, propagated to the others.
    channels.udp.report(fault_from(hvscu_addr(), HVSCU)).await?;
    eventually(|| fake.faults.load(Ordering::SeqCst) == 1).await?;

    channels.orders.send(order(0)).await?;
    let ToPipeline::Notice(_) = next(&mut channels.pipeline).await? else {
        unreachable!("the board's fault is shown first");
    };
    let ToPipeline::OrderSent { .. } = next(&mut channels.pipeline).await? else {
        unreachable!("then the front's fault, which went out again");
    };
    assert_eq!(fake.faults.load(Ordering::SeqCst), 2);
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
async fn a_fault_from_the_front_that_misses_boards_fails() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let fake = Arc::new(FakeTcp {
        unreachable: vec![VCU],
        ..FakeTcp::default()
    });
    let _event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    channels.orders.send(order(0)).await?;
    let ToPipeline::OrderFailed { reason, .. } = next(&mut channels.pipeline).await? else {
        unreachable!("the front is told which boards it missed");
    };
    assert!(reason.contains("VCU"), "{reason}");
    Ok(())
}

#[tokio::test]
async fn a_fault_that_misses_boards_is_shown() -> TestResult {
    let config = EventConfig::default();
    let mut channels = channels(&config);
    let fake = Arc::new(FakeTcp {
        unreachable: vec![VCU],
        ..FakeTcp::default()
    });
    let _event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    channels.udp.report(fault_from(hvscu_addr(), HVSCU)).await?;
    let ToPipeline::Notice(fault) = next(&mut channels.pipeline).await? else {
        unreachable!("the board's fault is shown");
    };
    let ToPipeline::Notice(missed) = next(&mut channels.pipeline).await? else {
        unreachable!("then the boards the fault did not reach");
    };
    assert!(fault.text.contains("signalled a fault"), "{}", fault.text);
    assert_eq!(missed.kind, NoticeKind::Warning);
    assert!(missed.text.contains("VCU"), "{}", missed.text);
    Ok(())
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
async fn a_fault_that_never_goes_out_does_not_block_the_stop() -> TestResult {
    let config = EventConfig {
        fault_timeout: Duration::from_millis(50),
        ..EventConfig::default()
    };
    let channels = channels(&config);
    let fake = Arc::new(FakeTcp {
        fault_hangs: true,
        ..FakeTcp::default()
    });
    let event = spawn(config, channels.event, pod_data(), index(), as_link(&fake));

    channels.udp.report(decode_error()).await?;
    let Stop::Fatal(_) = stops(event).await? else {
        unreachable!("a decode error is fatal");
    };
    assert_eq!(
        fake.faults.load(Ordering::SeqCst),
        1,
        "the fault was attempted"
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
