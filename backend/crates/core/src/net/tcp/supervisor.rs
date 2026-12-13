//! Connection retries without retaining application orders between sessions.
use super::{
    BoardLink, TcpConfig,
    connection::connect,
    endpoint, keep_alive,
    session::{self, SessionEnd},
};
use crate::{
    net::{Closed, Event, Reporter},
    protocol::Index,
};
use tokio::time::{Instant, sleep};

/// Reconnects indefinitely with independent backoff. Each session installs a new
/// writer endpoint and clears it before Disconnected; neither orders nor fault
/// writes migrate between sessions. Closing either Reporter consumer cancels
/// all I/O, publication and retry waits. Dropping BoardClients alone does not
/// stop supervision. No order channel determines task lifetime.
/// Startup and recovery both use connection::connect(), including its failure
/// retries. After a session ends, this supervisor waits one interval from the
/// same backoff state before connecting again. A session that lasted at least
/// the longest wait starts the backoff over; a shorter one keeps it growing.
pub(super) async fn supervise(
    link: &BoardLink,
    config: &TcpConfig,
    index: &Index,
    reporter: &Reporter,
    endpoint: &endpoint::Endpoint,
) -> Result<(), Closed> {
    let supervising = async {
        let mut backoff = config.backoff;
        loop {
            let stream = connect(link, config.connect_timeout, &mut backoff, reporter).await?;
            tracing::info!(board = ?link.board, addr = %link.addr, "TCP board connected");
            let started = Instant::now();
            let end = session::run(
                stream,
                link.board,
                index,
                reporter,
                endpoint,
                keep_alive::Settings {
                    write_timeout: config.write_timeout,
                    keep_alive: config.keep_alive,
                },
                config.adj_hash,
            )
            .await;
            match end {
                Ok(SessionEnd::ConsumerClosed) => return Err(Closed),
                // The session reported its error while the board could still be written to.
                Ok(SessionEnd::PeerClosed | SessionEnd::Undecodable) => (),
                // The order's caller has the error; only the reason for closing is logged.
                Ok(SessionEnd::WriteFailed) => {
                    tracing::info!(board = ?link.board, addr = %link.addr,
                        "TCP session closed after an order write failed");
                }
                Err(error) => {
                    tracing::warn!(board = ?link.board, addr = %link.addr, error = ?error,
                        "TCP session failed");
                    reporter.report(error).await?;
                }
            }
            tracing::info!(board = ?link.board, addr = %link.addr, "TCP board disconnected");
            backoff.reset_after(started.elapsed());
            reporter.notify(link.board, Event::Disconnected).await?;
            sleep(backoff.get_interval()).await;
        }
    };
    let result =
        tokio::select! { result = supervising => result, () = reporter.closed() => Err(Closed) };
    tracing::debug!(board = ?link.board, addr = %link.addr, "TCP supervisor stopped");
    result
}

#[cfg(test)]
mod tests {
    use crate::{
        model::AdjId,
        net::{
            Event, Reporter,
            tcp::{HashOrder, SendError, TcpError, spawn, test_support::*},
        },
    };
    use std::{
        net::{Ipv4Addr, SocketAddr},
        time::Duration,
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpSocket},
        time::timeout,
    };

    #[tokio::test]
    async fn sends_the_configured_hash_before_orders_on_every_connection() -> TestResult {
        bounded(async {
            for (kind, id) in [(HashOrder::Fault, 2), (HashOrder::Warning, 3)] {
                let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
                let mut config = config(listener.local_addr()?);
                config.adj_hash = Some((kind, [0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01]));
                let (reporter, mut sinks) = Reporter::channels(16, 16);
                let clients = spawn(config, index(), reporter);

                for _ in 0..2 {
                    let (mut peer, _) = listener.accept().await?;
                    connected(&mut sinks).await?;
                    clients.send(order(600, 22.0)).await?;

                    let mut received = [0; 13];
                    peer.read_exact(&mut received).await?;
                    assert_eq!(
                        received,
                        [
                            id, 0, 0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01, 0x58, 2, 22
                        ]
                    );

                    drop(peer);
                    assert!(matches!(
                        event(&mut sinks).await?.event,
                        Event::Disconnected
                    ));
                }
            }
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn offline_and_disconnected_orders_never_appear_after_connection_or_reconnection()
    -> TestResult {
        bounded(async {
            let socket = TcpSocket::new_v4()?;
            socket.bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
            let addr = socket.local_addr()?; // Bound but not listening: no port-reuse race.
            let (reporter, mut sinks) = Reporter::channels(32, 64);
            let clients = spawn(config(addr), index(), reporter);
            assert!(matches!(
                clients.send(order(600, 11.0)).await,
                Err(SendError::Disconnected(BOARD))
            ));
            let listener = socket.listen(8)?;
            let (mut peer, _) = listener.accept().await?;
            connected(&mut sinks).await?;
            clients.send(order(600, 22.0)).await?;
            let mut bytes = [0; 3];
            peer.read_exact(&mut bytes).await?;
            assert_eq!(bytes, [0x58, 2, 22]);
            let old_session = clients
                .board(BOARD)
                .ok_or("missing board")?
                .endpoint
                .current_writer()
                .ok_or("missing session")?;
            drop(peer);
            assert!(matches!(
                event(&mut sinks).await?.event,
                Event::Disconnected
            ));
            assert!(matches!(
                clients.send(order(600, 33.0)).await,
                Err(SendError::Disconnected(BOARD))
            ));
            let (mut peer, _) = listener.accept().await?;
            connected(&mut sinks).await?;
            assert!(matches!(
                old_session.write_order(BOARD, &[0x58, 2, 44], LIMIT).await,
                Err(SendError::Disconnected(BOARD))
            ));
            clients.send(order(600, 55.0)).await?;
            peer.read_exact(&mut bytes).await?;
            assert_eq!(bytes, [0x58, 2, 55]);
            assert!(
                timeout(Duration::from_millis(20), peer.read(&mut bytes))
                    .await
                    .is_err()
            );
            let mut rejected = vec![];
            while let Ok(report) = sinks.errors.try_recv() {
                if let crate::net::Error::Tcp(TcpError::Send {
                    board,
                    order,
                    source,
                }) = report.error
                {
                    assert_eq!(board, BOARD);
                    assert_eq!(order, AdjId(600));
                    assert_eq!(source.kind(), std::io::ErrorKind::NotConnected);
                    rejected.push(order);
                }
            }
            assert_eq!(rejected.len(), 2);
            sinks.errors.close();
            peer_closed(&mut peer).await?;
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn closing_either_consumer_stops_an_idle_session_and_invalidates_its_writer() -> TestResult
    {
        bounded(async {
            for errors in [false, true] {
                let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
                let (reporter, mut sinks) = Reporter::channels(16, 16);
                let clients = spawn(config(listener.local_addr()?), index(), reporter);
                let (mut peer, _) = listener.accept().await?;
                connected(&mut sinks).await?;
                let old = clients
                    .board(BOARD)
                    .ok_or("board missing")?
                    .endpoint
                    .current_writer()
                    .ok_or("session missing")?;
                if errors {
                    sinks.errors.close();
                } else {
                    sinks.notifications.close();
                }
                peer_closed(&mut peer).await?;
                assert!(matches!(
                    old.write_order(BOARD, &[0x58, 2, 22], LIMIT).await,
                    Err(SendError::Disconnected(BOARD))
                ));
            }
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn a_board_that_drops_every_connection_at_once_is_retried_ever_more_slowly() -> TestResult
    {
        bounded(async {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
            let (reporter, mut sinks) = Reporter::channels(64, 64);
            let mut config = config(listener.local_addr()?);
            config.backoff = crate::net::tcp::Backoff::new(50, 400);
            let _clients = spawn(config, index(), reporter);
            let mut accepted = Vec::new();
            for _ in 0..4 {
                let (peer, _) = listener.accept().await?;
                accepted.push(tokio::time::Instant::now());
                drop(peer);
            }
            // Waits of 50, 100 and 200 ms; the initial 50 ms every time would
            // mean a reconnection storm.
            let last_gap = accepted[3] - accepted[2];
            assert!(last_gap >= Duration::from_millis(150), "{last_gap:?}");
            sinks.notifications.close();
            Ok(())
        })
        .await
    }

    #[tokio::test]
    async fn receive_decode_errors_are_reported_before_reopening_the_session() -> TestResult {
        bounded(async {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
            let (reporter, mut sinks) = Reporter::channels(16, 16);
            let clients = spawn(config(listener.local_addr()?), index(), reporter);
            let (mut peer, _) = listener.accept().await?;
            connected(&mut sinks).await?;
            peer.write_all(&[0xff; 375]).await?;
            let report = sinks.errors.recv().await.ok_or("missing decode error")?;
            assert!(matches!(
                report.error,
                crate::net::Error::Tcp(TcpError::Decode { board: BOARD, .. })
            ));
            assert!(matches!(
                event(&mut sinks).await?.event,
                Event::Disconnected
            ));
            let (mut peer, _) = listener.accept().await?;
            connected(&mut sinks).await?;
            clients.send(order(600, 22.0)).await?;
            let mut bytes = [0; 3];
            peer.read_exact(&mut bytes).await?;
            assert_eq!(bytes, [0x58, 2, 22]);
            sinks.notifications.close();
            Ok(())
        })
        .await
    }
}
