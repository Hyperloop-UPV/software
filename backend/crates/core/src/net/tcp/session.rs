//! One connection's reader, keep-alive loop, and shared frame writer.
use super::{
    BoardHandle, HashOrder, TcpError, endpoint, keep_alive, reader,
    writer::{AbortiveWriteHalf, SessionWriter, deadline_after},
};
use crate::{
    model::BoardId,
    net::{Event, Reporter},
    protocol::Index,
};
use std::{convert::Infallible, future::pending, pin::pin, sync::Arc};
use tokio::{
    net::{TcpStream, tcp::OwnedReadHalf},
    time::Instant,
};

/// Session completion without a transport failure.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum SessionEnd {
    PeerClosed,
    ConsumerClosed,
    /// A frame could not be decoded; the session already reported it.
    Undecodable,
    /// An order write failed part-way, so this side closed the session after
    /// publishing what the board had already sent. The order's caller reports it.
    WriteFailed,
}

/// Sends the configured ADJ hash, registers the writer, publishes Connected,
/// and then drives reads and control I/O.
/// Orders execute in their callers through that same exclusive writer. The registration
/// guard closes the writer on every exit, including cancellation while publishing
/// Connected. Old session references are invalidated and cannot target a reconnect.
/// A failed order reports [`TcpError::Send`] through its caller; cancelled writes and
/// control-write failures are reported as [`TcpError::Write`] by the supervisor.
/// A failed write ends the session, but only after the reader has published
/// the frames that had already arrived. A heartbeat cut short because the
/// session ends for another reason is part of the teardown, not a failure.
pub(super) async fn run(
    stream: TcpStream,
    board: BoardId,
    index: &Index,
    reporter: &Reporter,
    endpoint: &endpoint::Endpoint,
    settings: keep_alive::Settings,
    adj_hash: Option<(HashOrder, [u8; 8])>,
) -> Result<SessionEnd, TcpError> {
    let (read_half, write_half) = stream.into_split();
    let writer = Arc::new(SessionWriter::new(AbortiveWriteHalf::new(write_half)));
    if let Some((kind, hash)) = adj_hash {
        let deadline = deadline_after(Instant::now(), settings.write_timeout);
        BoardHandle::send_hash(&writer, kind, hash, deadline)
            .await
            .map_err(|error| TcpError::Write {
                board,
                source: error.to_io_error(),
            })?;
    }
    let registration = endpoint.register(Arc::clone(&writer));
    if reporter.notify(board, Event::Connected).await.is_err() {
        return Ok(SessionEnd::ConsumerClosed);
    }
    let result = drive(read_half, board, index, reporter, &writer, settings).await;
    // Unregister before collecting a terminal write failure.
    drop(registration);
    if let Some(source) = writer.take_unreported_failure() {
        return Err(TcpError::Write { board, source });
    }
    result
}

/// Reads until the session ends, with heartbeats alongside, then ends the
/// writer on purpose: a heartbeat still mid-frame is dropped on return, as
/// part of the teardown.
async fn drive(
    read_half: OwnedReadHalf,
    board: BoardId,
    index: &Index,
    reporter: &Reporter,
    writer: &SessionWriter,
    settings: keep_alive::Settings,
) -> Result<SessionEnd, TcpError> {
    // Heartbeats stop once the writer closes; the session then ends through the reader.
    let mut keep_alive = pin!(async {
        keep_alive::run_keep_alive(writer, settings).await;
        pending::<Infallible>().await
    });
    // The reader outlives a closed writer just long enough to publish what arrived.
    let result = tokio::select! {
        result = reader::receive(read_half, board, index, reporter, writer.closed()) => {
            result.map(|end| match end {
                reader::ReceiveEnd::PeerClosed => SessionEnd::PeerClosed,
                reader::ReceiveEnd::ConsumerClosed => SessionEnd::ConsumerClosed,
                reader::ReceiveEnd::Stopped => SessionEnd::WriteFailed,
            })
        }
        never = &mut keep_alive => match never {},
    };
    let result = match result {
        Err(error @ TcpError::Decode { .. }) => {
            // More bytes cannot fix the stream, so reading stops here. Report it
            // while the board can still be written to: the application's response,
            // such as the fault, must reach the very board that sent the frame.
            tracing::warn!(board = ?board, error = ?error,
                "TCP frame undecodable; the board stays writable for the response");
            if reporter.report(error).await.is_err() {
                Ok(SessionEnd::ConsumerClosed)
            } else {
                tokio::select! {
                    biased;
                    () = writer.closed() => {}
                    never = &mut keep_alive => match never {},
                    () = tokio::time::sleep(settings.write_timeout) => {}
                }
                Ok(SessionEnd::Undecodable)
            }
        }
        other => other,
    };
    writer.end();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::tcp::{SendError, test_support::*};
    use std::{future::Future, time::Duration};

    #[tokio::test]
    async fn hash_timeout_leaves_the_session_unregistered() -> TestResult {
        let (stream, mut peer) = socket_pair(LIMIT).await?;
        let (reporter, mut sinks) = Reporter::channels(16, 16);
        let endpoint = endpoint::Endpoint::default();
        let result = run(
            stream,
            BOARD,
            &index(),
            &reporter,
            &endpoint,
            keep_alive::Settings {
                write_timeout: Duration::ZERO,
                keep_alive: Duration::ZERO,
            },
            Some((HashOrder::Warning, [0; 8])),
        )
        .await;
        assert!(matches!(
            result,
            Err(TcpError::Write { board: BOARD, source })
                if source.kind() == std::io::ErrorKind::TimedOut
        ));
        assert!(endpoint.current_writer().is_none());
        assert!(sinks.notifications.try_recv().is_err());
        peer_closed(&mut peer).await
    }

    #[tokio::test]
    async fn cancellation_during_connected_publication_closes_and_unregisters_the_session()
    -> TestResult {
        bounded(async {
            let (stream, mut peer) = socket_pair(LIMIT).await?;
            let (reporter, mut sinks) = Reporter::channels(1, 16);
            reporter.notify(BOARD, Event::Connected).await?; // Fill notification capacity.
            let endpoint = endpoint::Endpoint::default();
            let index = index();
            let mut session = Box::pin(run(
                stream,
                BOARD,
                &index,
                &reporter,
                &endpoint,
                keep_alive::Settings {
                    write_timeout: LIMIT,
                    keep_alive: Duration::ZERO,
                },
                None,
            ));
            std::future::poll_fn(|cx| {
                assert!(session.as_mut().poll(cx).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
            let old = endpoint.current_writer().ok_or("session not registered")?;
            drop(session);
            assert!(endpoint.current_writer().is_none());
            assert_eq!(
                endpoint
                    .request_fault(tokio::time::Instant::now() + LIMIT)
                    .await,
                endpoint::FaultAttempt::Offline
            );
            assert!(matches!(
                old.write_order(BOARD, &[2, 3], LIMIT).await,
                Err(SendError::Disconnected(BOARD))
            ));
            peer_closed(&mut peer).await?;
            assert!(sinks.errors.try_recv().is_err());
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn an_undecodable_frame_is_reported_at_once_and_the_board_still_gets_the_fault()
    -> TestResult {
        use crate::net::Error;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        bounded(async {
            let (stream, mut peer) = socket_pair(LIMIT).await?;
            let (reporter, mut sinks) = Reporter::channels(16, 16);
            let endpoint = endpoint::Endpoint::default();
            let index = index();
            let grace = Duration::from_millis(300);
            let session = run(
                stream,
                BOARD,
                &index,
                &reporter,
                &endpoint,
                keep_alive::Settings {
                    write_timeout: grace,
                    keep_alive: Duration::ZERO,
                },
                None,
            );
            let board = async {
                peer.write_all(&[0xff, 0xff]).await?;
                let report = sinks.errors.recv().await.ok_or("no error report")?;
                assert!(
                    matches!(
                        report.error,
                        Error::Tcp(TcpError::Decode { board: BOARD, .. })
                    ),
                    "{:?}",
                    report.error
                );
                // The fault the application sends in response still lands.
                let deadline = tokio::time::Instant::now() + LIMIT;
                assert_eq!(
                    endpoint.request_fault(deadline).await,
                    endpoint::FaultAttempt::Sent
                );
                let mut fault = [0xaa; 2];
                peer.read_exact(&mut fault).await?;
                assert_eq!(fault, [0, 0]);
                TestResult::Ok(())
            };
            let (end, board) = tokio::join!(session, board);
            board?;
            assert_eq!(end?, SessionEnd::Undecodable);
            assert!(endpoint.current_writer().is_none());
            peer_closed(&mut peer).await
        })
        .await
    }

    #[tokio::test]
    async fn a_failed_order_write_still_publishes_what_the_board_already_sent() -> TestResult {
        use crate::{model::Packet, protocol::tcp::TcpFrame};
        use tokio::io::AsyncWriteExt;

        bounded(async {
            let (stream, mut peer) = socket_pair(LIMIT).await?;
            // Small buffers, and a board that never reads: the order below cannot fit.
            socket2::SockRef::from(&stream).set_send_buffer_size(4096)?;
            socket2::SockRef::from(&peer).set_recv_buffer_size(4096)?;
            let (index, frames) = inbound_frames();
            let sent: Vec<u8> = frames.iter().flat_map(|(_, bytes)| bytes.clone()).collect();
            peer.write_all(&sent).await?;
            // Room for `Connected` only: the reader holds the frames it has read.
            let (reporter, mut sinks) = Reporter::channels(1, 16);
            let endpoint = endpoint::Endpoint::default();
            let session = run(
                stream,
                BOARD,
                &index,
                &reporter,
                &endpoint,
                keep_alive::Settings {
                    write_timeout: LIMIT,
                    keep_alive: Duration::ZERO,
                },
                None,
            );
            let operator = async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let writer = endpoint.current_writer().ok_or("session not registered")?;
                let order = vec![0; 4 << 20];
                assert!(matches!(
                    writer
                        .write_order(BOARD, &order, Duration::from_millis(200))
                        .await,
                    Err(SendError::Timeout(BOARD))
                ));
                connected(&mut sinks).await?;
                for (frame, _) in frames.iter().cloned() {
                    let expected = match frame {
                        TcpFrame::Message(message) => Packet::Message(message),
                        TcpFrame::Protection(protection) => Packet::Protection(protection),
                    };
                    let notification = event(&mut sinks).await?;
                    assert!(
                        matches!(&notification.event, Event::Received(packet) if *packet == expected),
                        "{notification:?}"
                    );
                }
                TestResult::Ok(())
            };
            let (end, operator) = tokio::join!(session, operator);
            operator?;
            assert_eq!(end?, SessionEnd::WriteFailed);
            Ok(())
        })
        .await
    }
}
