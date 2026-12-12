//! Unit tests of the receive path, and tests through a real socket on
//! loopback. Fixtures live in `test_support.rs`.

use super::test_support::*;
use super::*;
use crate::model::AdjId;

// ---------------------------------------------------------------------------
// Error classification
// ---------------------------------------------------------------------------

#[test]
fn a_datagram_that_will_not_decode_faults_the_pod() {
    let error = UdpError::Decode {
        from: example_board_addr(),
        board: Some(TEST_BOARD),
        source: DecodeError::UnknownId(AdjId(9999)),
    };

    assert!(error.is_fatal());
}

#[test]
fn losing_the_socket_faults_the_pod_too() {
    let error = UdpError::Recv {
        source: std::io::Error::from(std::io::ErrorKind::ConnectionReset),
    };

    assert!(error.is_fatal());
}

#[test]
fn a_decode_failure_says_where_it_came_from() {
    let error = UdpError::Decode {
        from: example_board_addr(),
        board: Some(TEST_BOARD),
        source: DecodeError::UnknownId(AdjId(9999)),
    };

    assert!(error.to_string().contains("192.168.1.3:50400"));
}

#[test]
fn a_board_signalling_a_fault_faults_the_pod() {
    let error = UdpError::Fault {
        from: example_board_addr(),
        board: Some(TEST_BOARD),
    };

    assert!(error.is_fatal());
}

#[test]
fn a_fault_says_where_it_came_from() {
    let error = UdpError::Fault {
        from: example_board_addr(),
        board: Some(TEST_BOARD),
    };

    assert!(error.to_string().contains("192.168.1.3:50400"));
}

// ---------------------------------------------------------------------------
// decode_and_report, without a socket
// ---------------------------------------------------------------------------

#[tokio::test]
async fn decode_and_report_notifies_a_valid_datagram() {
    let (reporter, mut sinks) = Reporter::channels(16, 16);
    let index = index_with_empty_data_packet();
    let boards = boards_at(example_board_addr().ip());
    let lookups = Lookups {
        adj: &index,
        boards: &boards,
    };
    let mut traces = ReceiveTraces::default();

    let result = decode_and_report(
        &EMPTY_DATA_DATAGRAM,
        example_board_addr(),
        lookups,
        &reporter,
        &mut traces,
    )
    .await;
    assert_eq!(result, Ok(Some(TEST_BOARD)));

    assert_is_empty_data_packet(receive_notification(&mut sinks).await);
    assert!(
        sinks.errors.try_recv().is_err(),
        "should not have reported an error"
    );
}

#[tokio::test]
async fn decode_and_report_reports_an_unknown_id_with_its_board() {
    let (reporter, mut sinks) = Reporter::channels(16, 16);
    let index = index_with_empty_data_packet();
    let boards = boards_at(example_board_addr().ip());
    let lookups = Lookups {
        adj: &index,
        boards: &boards,
    };
    let mut traces = ReceiveTraces::default();

    let result = decode_and_report(
        &UNKNOWN_ID_DATAGRAM,
        example_board_addr(),
        lookups,
        &reporter,
        &mut traces,
    )
    .await;
    assert_eq!(result, Ok(Some(TEST_BOARD)));

    let report = receive_error_report(&mut sinks).await;
    let crate::net::Error::Udp(UdpError::Decode {
        from,
        board,
        source,
    }) = report.error
    else {
        unreachable!("an undecodable datagram should be reported as udp::UdpError::Decode");
    };
    assert_eq!(from, example_board_addr());
    assert_eq!(board, Some(TEST_BOARD), "resolved from the address");
    assert!(matches!(source, DecodeError::UnknownId(AdjId(0xFFFF))));
    assert!(
        sinks.notifications.try_recv().is_err(),
        "should not have notified a packet"
    );
}

#[tokio::test]
async fn decode_and_report_reports_a_fault_without_looking_at_the_adj() {
    let (reporter, mut sinks) = Reporter::channels(16, 16);
    // Declares id 1000 only: id 0 is unknown to it, and yet it is a fault.
    let index = index_with_empty_data_packet();
    let boards = boards_at(example_board_addr().ip());
    let lookups = Lookups {
        adj: &index,
        boards: &boards,
    };
    let mut traces = ReceiveTraces::default();

    let result = decode_and_report(
        &FAULT_DATAGRAM,
        example_board_addr(),
        lookups,
        &reporter,
        &mut traces,
    )
    .await;
    assert_eq!(result, Ok(Some(TEST_BOARD)));

    let report = receive_error_report(&mut sinks).await;
    let crate::net::Error::Udp(UdpError::Fault { from, board }) = report.error else {
        unreachable!("a datagram with packet id 0 should be reported as udp::UdpError::Fault");
    };
    assert_eq!(from, example_board_addr());
    assert_eq!(board, Some(TEST_BOARD), "resolved from the address");
    assert!(
        sinks.notifications.try_recv().is_err(),
        "should not have notified a packet"
    );
}

#[tokio::test]
async fn an_address_that_belongs_to_no_board_is_reported_without_one() {
    let (reporter, mut sinks) = Reporter::channels(16, 16);
    let index = index_with_empty_data_packet();
    let boards = boards_at(example_board_addr().ip());
    let lookups = Lookups {
        adj: &index,
        boards: &boards,
    };
    let mut traces = ReceiveTraces::default();

    let result = decode_and_report(
        &FAULT_DATAGRAM,
        stranger_addr(),
        lookups,
        &reporter,
        &mut traces,
    )
    .await;
    assert_eq!(result, Ok(None));
    let result = decode_and_report(
        &UNKNOWN_ID_DATAGRAM,
        stranger_addr(),
        lookups,
        &reporter,
        &mut traces,
    )
    .await;
    assert_eq!(result, Ok(None));

    // Still reported, with the address: only the board is missing.
    let fault = receive_error_report(&mut sinks).await;
    let crate::net::Error::Udp(UdpError::Fault { from, board: None }) = fault.error else {
        unreachable!("a fault from an unknown address should carry no board");
    };
    assert_eq!(from, stranger_addr());
    let decode = receive_error_report(&mut sinks).await;
    let crate::net::Error::Udp(UdpError::Decode { board: None, .. }) = decode.error else {
        unreachable!("a decode failure from an unknown address should carry no board");
    };
}

#[tokio::test]
async fn whatever_follows_the_fault_id_is_not_read() {
    let (reporter, mut sinks) = Reporter::channels(16, 16);
    let index = index_with_empty_data_packet();
    let boards = HashMap::new();
    let lookups = Lookups {
        adj: &index,
        boards: &boards,
    };
    let mut traces = ReceiveTraces::default();

    let result = decode_and_report(
        &[0x00, 0x00, 0xAB, 0xCD],
        example_board_addr(),
        lookups,
        &reporter,
        &mut traces,
    )
    .await;
    assert_eq!(result, Ok(None));

    let report = receive_error_report(&mut sinks).await;
    assert!(matches!(
        report.error,
        crate::net::Error::Udp(UdpError::Fault { .. })
    ));
}

#[tokio::test]
async fn a_single_zero_byte_is_not_a_fault() {
    let (reporter, mut sinks) = Reporter::channels(16, 16);
    let index = index_with_empty_data_packet();
    let boards = HashMap::new();
    let lookups = Lookups {
        adj: &index,
        boards: &boards,
    };
    let mut traces = ReceiveTraces::default();

    // An id takes two bytes: one zero byte is a truncated datagram.
    let result = decode_and_report(
        &[0x00],
        example_board_addr(),
        lookups,
        &reporter,
        &mut traces,
    )
    .await;
    assert_eq!(result, Ok(None));

    let report = receive_error_report(&mut sinks).await;
    let crate::net::Error::Udp(UdpError::Decode { source, .. }) = report.error else {
        unreachable!("a one-byte datagram should be a decode failure, not a fault");
    };
    assert!(matches!(source, DecodeError::UnexpectedEof));
}

#[tokio::test]
async fn decode_and_report_stops_once_nobody_listens() {
    let (reporter, sinks) = Reporter::channels(16, 16);
    let index = index_with_empty_data_packet();
    let boards = HashMap::new();
    let lookups = Lookups {
        adj: &index,
        boards: &boards,
    };
    let mut traces = ReceiveTraces::default();
    drop(sinks);

    // With the receivers gone, reporting tells the loop to stop.
    let result = decode_and_report(
        &UNKNOWN_ID_DATAGRAM,
        example_board_addr(),
        lookups,
        &reporter,
        &mut traces,
    )
    .await;
    assert_eq!(result, Err(Closed));
}

// ---------------------------------------------------------------------------
// Rate limit of the decode-failure trace
// ---------------------------------------------------------------------------

#[test]
fn decode_failures_are_traced_at_most_once_a_second() {
    let mut trace = TraceRateLimit::default();
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);

    assert_eq!(
        trace.should_trace(at(0)),
        Some(0),
        "the first one is traced"
    );
    assert_eq!(
        trace.should_trace(at(300)),
        None,
        "within the second: counted"
    );
    assert_eq!(
        trace.should_trace(at(900)),
        None,
        "within the second: counted"
    );
    assert_eq!(
        trace.should_trace(at(1100)),
        Some(2),
        "after a second: traced, with the two left out"
    );
    assert_eq!(trace.should_trace(at(1500)), None);
    assert_eq!(
        trace.should_trace(at(2200)),
        Some(1),
        "the window restarts at the last traced one"
    );
}

// ---------------------------------------------------------------------------
// Through a real socket on loopback
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn receive_deadline_starts_on_first_datagram_and_resets_on_each_datagram() {
    // Cover a single datagram and an ongoing stream with different timeout values.
    for (timeout_ms, datagrams) in [(100, 1), (250, 4)] {
        let timeout = Duration::from_millis(timeout_ms);
        let (reporter, mut sinks) = Reporter::channels(16, 16);
        let (addr, handle) = start_receiving_on_loopback(reporter, timeout);
        let board = bind_fake_board().await;
        tokio::task::yield_now().await;

        // Initial silence must not arm or expire the receive deadline.
        tokio::time::advance(timeout * 3).await;
        tokio::task::yield_now().await;
        assert!(sinks.errors.try_recv().is_err());
        assert!(!handle.is_finished());

        for _ in 0..datagrams {
            tokio::time::advance(timeout / 2).await;
            send_datagram(&board, &EMPTY_DATA_DATAGRAM, addr).await;
            assert_is_empty_data_packet(receive_notification(&mut sinks).await);
            assert!(sinks.errors.try_recv().is_err());
        }

        tokio::time::advance(timeout - Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert!(sinks.errors.try_recv().is_err());
        assert!(!handle.is_finished());
        tokio::time::advance(Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        let Ok(report) = sinks.errors.try_recv() else {
            unreachable!("the receive timeout should expire after {timeout:?}");
        };
        let crate::net::Error::Udp(error @ UdpError::Timeout { board }) = report.error else {
            unreachable!("silence should be reported as UdpError::Timeout");
        };
        assert_eq!(board, TEST_BOARD);
        assert!(error.is_fatal());
        assert!(handle.await.is_ok());
        assert!(sinks.errors.recv().await.is_none(), "reported only once");
    }
}

#[tokio::test(start_paused = true)]
async fn datagrams_queued_during_a_stalled_report_are_not_a_timeout() {
    let timeout = Duration::from_millis(100);
    // Room for one notification: the second datagram stalls the loop on reporting.
    let (reporter, mut sinks) = Reporter::channels(1, 16);
    let (addr, handle) = start_receiving_on_loopback(reporter, timeout);
    let board = bind_fake_board().await;

    send_datagram(&board, &EMPTY_DATA_DATAGRAM, addr).await;
    tokio::time::sleep(Duration::from_millis(1)).await;
    send_datagram(&board, &EMPTY_DATA_DATAGRAM, addr).await;
    tokio::time::sleep(Duration::from_millis(1)).await;
    // Arrives while the loop is blocked, and waits in the socket.
    send_datagram(&board, &EMPTY_DATA_DATAGRAM, addr).await;
    tokio::time::sleep(Duration::from_millis(1)).await;

    // The stall outlasts the deadline set by the second datagram.
    tokio::time::advance(timeout + timeout / 2).await;

    // Unblocking the loop must read the queued datagram, not report silence.
    for _ in 0..3 {
        assert_is_empty_data_packet(receive_notification(&mut sinks).await);
    }
    assert!(sinks.errors.try_recv().is_err());
    assert!(!handle.is_finished());
    handle.abort();
}

#[tokio::test(start_paused = true)]
async fn traffic_from_one_board_does_not_hide_another_boards_timeout() {
    let first = TEST_BOARD;
    let second = BoardId(2);
    for silent in [first, second] {
        let active = if silent == first { second } else { first };
        let (reporter, mut sinks) = Reporter::channels(16, 16);
        let (socket, addr) = bind_on_loopback(256 * 1024);
        let index = Arc::new(index_with_empty_data_packets(&[
            (first, AdjId(1000)),
            (second, AdjId(1001)),
        ]));
        // Both packet ids use one sender; normal telemetry identifies boards by id.
        let handle = tokio::spawn(receive_telemetry(
            socket,
            index,
            HashMap::new(),
            reporter,
            Duration::from_millis(100),
        ));
        let sender = bind_fake_board().await;
        let bytes = |board| if board == first { 1000u16 } else { 1001u16 }.to_le_bytes();

        // A board that has not sent yet must not time out.
        for _ in 0..4 {
            send_datagram(&sender, &bytes(active), addr).await;
            assert_eq!(receive_notification(&mut sinks).await.board, active);
            tokio::time::advance(Duration::from_millis(60)).await;
            tokio::task::yield_now().await;
            assert!(sinks.errors.try_recv().is_err());
        }

        // Start watching the other board, then keep only the active one sending.
        send_datagram(&sender, &bytes(silent), addr).await;
        assert_eq!(receive_notification(&mut sinks).await.board, silent);
        for _ in 0..3 {
            tokio::time::advance(Duration::from_millis(30)).await;
            send_datagram(&sender, &bytes(active), addr).await;
            assert_eq!(receive_notification(&mut sinks).await.board, active);
        }
        tokio::time::advance(Duration::from_millis(9)).await;
        tokio::task::yield_now().await;
        assert!(sinks.errors.try_recv().is_err());
        tokio::time::advance(Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        let Ok(report) = sinks.errors.try_recv() else {
            unreachable!("the silent board should time out despite the other's traffic");
        };
        assert!(
            matches!(report.error, crate::net::Error::Udp(UdpError::Timeout { board }) if board == silent)
        );
        assert!(handle.await.is_ok());
    }
}

#[tokio::test]
async fn a_datagram_sent_to_the_socket_arrives_as_a_notification() {
    let (reporter, mut sinks) = Reporter::channels(16, 16);
    let (addr, handle) = start_receiving_on_loopback(reporter, Duration::from_millis(100));
    let board = bind_fake_board().await;

    send_datagram(&board, &EMPTY_DATA_DATAGRAM, addr).await;

    assert_is_empty_data_packet(receive_notification(&mut sinks).await);
    handle.abort();
}

#[tokio::test]
async fn an_undecodable_datagram_is_reported_with_its_sender_and_board() {
    let (reporter, mut sinks) = Reporter::channels(16, 16);
    let (addr, handle) = start_receiving_on_loopback(reporter, Duration::from_millis(100));
    let board = bind_fake_board().await;
    let Ok(board_addr) = board.local_addr() else {
        unreachable!("a bound socket has a local address");
    };

    send_datagram(&board, &UNKNOWN_ID_DATAGRAM, addr).await;

    let report = receive_error_report(&mut sinks).await;
    let crate::net::Error::Udp(UdpError::Decode { from, board, .. }) = report.error else {
        unreachable!("an undecodable datagram should be reported as udp::UdpError::Decode");
    };
    assert_eq!(from, board_addr);
    assert_eq!(board, Some(TEST_BOARD));
    handle.abort();
}

#[tokio::test]
async fn a_fault_sent_to_the_socket_is_reported_with_its_sender_and_board() {
    let (reporter, mut sinks) = Reporter::channels(16, 16);
    let (addr, handle) = start_receiving_on_loopback(reporter, Duration::from_millis(100));
    let board = bind_fake_board().await;
    let Ok(board_addr) = board.local_addr() else {
        unreachable!("a bound socket has a local address");
    };

    send_datagram(&board, &FAULT_DATAGRAM, addr).await;

    let report = receive_error_report(&mut sinks).await;
    let crate::net::Error::Udp(UdpError::Fault { from, board }) = report.error else {
        unreachable!("a datagram with packet id 0 should be reported as udp::UdpError::Fault");
    };
    assert_eq!(from, board_addr);
    assert_eq!(board, Some(TEST_BOARD));
    handle.abort();
}

#[tokio::test]
async fn the_loop_stops_on_the_next_datagram_once_nobody_listens() {
    let (reporter, sinks) = Reporter::channels(16, 16);
    let (addr, handle) = start_receiving_on_loopback(reporter, Duration::from_millis(100));
    drop(sinks);
    let board = bind_fake_board().await;

    // The next datagram makes the loop notice the closed consumer without
    // waiting for the receive deadline.
    send_datagram(&board, &EMPTY_DATA_DATAGRAM, addr).await;

    let Ok(Ok(())) = tokio::time::timeout(RECEIVE_TIMEOUT, handle).await else {
        unreachable!("the loop should end once a report finds nobody listening");
    };
}

#[tokio::test]
async fn binding_an_address_already_in_use_is_a_bind_error() {
    let (_first, taken) = bind_on_loopback(256 * 1024);

    let second = bind_telemetry_socket(&UdpConfig {
        addr: taken,
        recv_buffer: 256 * 1024,
        boards: HashMap::new(),
        timeout: Duration::from_millis(100),
    });

    let Err(UdpError::Bind { addr, .. }) = second else {
        unreachable!("binding an address already in use should fail with UdpError::Bind");
    };
    assert_eq!(addr, taken);
}
