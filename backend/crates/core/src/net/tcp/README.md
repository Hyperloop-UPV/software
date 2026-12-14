# `net::tcp` — reconnecting TCP clients (feature `net`)

TCP is a client with one independently reconnecting connection per configured board. It receives messages, protections and reserved fault frames, and writes orders, heartbeats and faults.
It connects to each board's `TCP_SERVER` port and never listens.

Application policy, ADJ loading, logging to disk and frontend integration belong outside this module. Transport errors, received protections and received faults never trigger a broadcast automatically. See the [parent module](../README.md) for shared reporting types, channel semantics and the status of other transports.

## Public API

| Entry point / type                                                | Purpose                                                                              |
| ----------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| `tcp::spawn(TcpConfig, Arc<Index>, Reporter) -> BoardClients`     | Start configured clients without waiting for connections. Requires a Tokio runtime.  |
| `tcp::spawn_managed(TcpConfig, Arc<Index>, Reporter) -> (BoardClients, TcpTasks)` | Start clients and retain ownership of their supervisors. |
| `TcpTasks::shutdown().await` | Cancel the supervisors and wait for cleanup. |
| `tcp::TcpConfig`, `BoardLink`, `Backoff::new(initial_ms, max_ms)` | Supply board addresses, local ports, timeouts, retry intervals and heartbeat period. |
| `BoardClients::send(OrderPacket)`                                 | Resolve the destination, validate, encode and write an order to its current session.     |
| `BoardClients::broadcast_fault()`                                 | Attempt fault writes on all configured boards and report offline boards and unconfirmed writes. |
| `BoardClients::board(BoardId)`, `BoardHandle::board()`            | Read-only lookup of configured boards; presence does not mean connected.             |
| `tcp::SendError`, `Unreachable`, `tcp::TcpError`                     | Inspect send, broadcast and TCP failures.                                            |

Connection/session helpers, writer coordination, direct board sends and TCP error publication are internal. Applications use `BoardClients` to route orders to their declared destinations.

## Usage

Load the matching ADJ outside `net`, build `Arc<Index>` from it, and resolve the desired boards into `TcpConfig::boards`. Each `BoardLink` supplies a board ID, remote IP/`TCP_SERVER` port and local port; local port zero lets the OS choose. For example, use `Backoff::new(500, 5000)`, a five-second `connect_timeout`, a two-second `write_timeout` and a one-second `heartbeat` period.

See [station's startup settings](../../../../station/src/event/README.md) for the actual board selection, local ports and timing defaults used by the binary.

`Reporter::channels(notifications, errors)` returns the `Reporter` passed to `tcp::spawn` or `tcp::spawn_managed` and a `Sinks` value kept by the application:

- `sinks.notifications` receives board lifecycle events and decoded packets (`Notification`).
- `sinks.errors` receives transport failures and board fault signals (`ErrorReport`), wrapped as `net::Error::Tcp(TcpError::...)`. The direct result of an order send uses `SendError`.

The two arguments set the bounded channel capacities. Consume **both** reporting channels concurrently with application operations so a full channel does not block transport reporting:

```rust
use software_core::{
    net::{tcp, Reporter},
    protocol::Index,
};
use std::sync::Arc;

async fn run(
    config: tcp::TcpConfig,
    index: Arc<Index>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (reporter, mut sinks) = Reporter::channels(256, 16);
    let (clients, tasks) = tcp::spawn_managed(config, index, reporter);
    let application = async {
        // For each fresh application command, call:
        // clients.send(order).await? confirms a complete socket write.
        // Call clients.broadcast_fault().await when application policy requires it.
        tokio::signal::ctrl_c().await?;
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let reporting = async {
        tokio::join!(
            async {
                while let Some(notification) = sinks.notifications.recv().await {
                    println!("{notification:?}");
                }
            },
            async {
                while let Some(report) = sinks.errors.recv().await {
                    eprintln!("{report:?}");
                }
            },
        );
    };
    let result = tokio::select! {
        result = application => result,
        () = reporting => Err(std::io::Error::other("reporting stopped").into()),
    };
    sinks.notifications.close();
    sinks.errors.close();
    tasks.shutdown().await;
    drop(clients);
    result
}
```

Both spawn functions return before connecting. Wait for the destination's `Connected` event before attempting an order. The connection may still end before the send, so handle every result. After a write failure or timeout, firmware may already have received some or all of the order. The application should avoid automatically retrying it.

TCP publishes `Connected`, `Disconnected` and `Received(Packet)` through the [shared reporting channels](../README.md#reporting). Keep both consumers active to avoid blocking transport tasks on backpressure.

## Guarantees

### Connections and normal orders

- `spawn` starts one supervisor per distinct board ID. Duplicate IDs keep the first link and warn; an empty config opens nothing.
- When `os_keep_alive.enable` is true, each new socket, including on reconnection, uses the configured idle time, probe interval and retry count. The OS counts both times in whole seconds, so they are rounded down and anything under one second becomes one; the retry count is a `NonZeroU32`, because the kernel rejects zero. OS TCP keep-alive runs independently of the application heartbeat (`heartbeat`).
- Startup and recovery use `connection::connect()`, which retries indefinitely with capped exponential backoff. Startup attempts immediately; after session loss the supervisor waits one interval. Only a session that lasted at least the longest wait (`max_ms`) starts the backoff over; after a shorter one it keeps growing, so a board that accepts and drops every connection at once is retried more and more slowly instead of ten times a second.
- `send` accepts only declared order IDs and routes through the immutable index. Encoding validates wire representation, not application safety rules.
- After encoding, a send snapshots the current session. Offline boards fail with `Disconnected`; sends never wait for a connection or move to a newer session.
- Orders, heartbeats and faults all wait for one asynchronous socket mutex. There are no priority reservations, control channels or `Busy` rejections. Tokio's mutex serves lock waiters in the order they enter its queue; concurrent API invocations are not themselves an ordering guarantee.
- `write_timeout` covers both waiting for that mutex and the complete `write_all`. Encoding and error publication are outside this budget. A zero budget sends nothing.
- Expiry or cancellation before writing starts leaves the session and any active frame untouched. Once writing starts, an error, timeout or cancellation closes the session before another frame can write. Some or all bytes may already have reached firmware; the order is never replayed. Closing for a failed write does not lose what the board had already sent: the reader first publishes the frames it holds and those already in the socket's receive buffer (up to 1 MiB), then the session ends and reconnects.
- Waiting orders remain in their callers' futures. There is no background order queue or detached task per send. Waiting does not retain an order across reconnection; retained references to the old writer become disconnected.
- **Success means `write_all` completed**, so the local socket accepted the frame. It does not confirm firmware receipt or execution. There is no order ACK or separate successful-send event.
- Heartbeat is reserved frame `01 00`. A zero `heartbeat` disables it. Otherwise the first write waits one period, and the next period starts after the preceding attempt ends; there are no catch-up bursts. A heartbeat whose writer wait expires is skipped. A heartbeat that fails after writing begins closes the session. There is no production read timeout.

### Send results and error reporting

| Result | Meaning | Reporting |
| --- | --- | --- |
| `Ok(())` | Complete local socket write; no firmware ACK. | No sent event. |
| `UnknownId(id)` | ID absent or declared as a different packet type. | Returned only. |
| `NoClient(board)` | Destination absent from the configured boards. | Returned only. |
| `Encode { board, source }` | Invalid parameters or unrepresentable value. | Returned only. |
| `Disconnected(board)` | No current session, or the captured session ended. | `TcpError::Send`, source kind `NotConnected`. |
| `Timeout(board)` | Writer wait or frame write exceeded the shared deadline. Only expiry during writing closes the session. | `TcpError::Send`, source kind `TimedOut`. |
| `Write { board, source }` | Socket write failure; session closed. | `TcpError::Send`, original shared I/O source. |

Each transport failure is returned and published once as `TcpError::Send { board, order, source }`. The order ID is not a unique request ID. A failed normal write does not also produce a duplicate supervisor `TcpError::Write`. An unfinished write cancelled by its caller instead produces `TcpError::Write` with `Interrupted`, because there is no caller left to receive its result. Heartbeat/fault failures during writing are also reported by the supervisor. A heartbeat cut short because the session ends for another reason, such as the board closing the connection, is part of that teardown and reports nothing.

Consume both Reporter channels concurrently. Error publication can wait for capacity after the transport attempt ends, outside `write_timeout`. A full error channel cannot cause a failed order to be sent later. There is no cross-channel ordering guarantee between errors and lifecycle notifications.

### Explicit fault broadcast

`broadcast_fault()` writes reserved bytes `00 00`, independently of the ADJ. It snapshots the configured boards' current writers and polls all attempts concurrently under one absolute `write_timeout` deadline, including each wait for its mutex. Faults use the same write path as orders and heartbeats, without priority or a separate request queue. They never interrupt an existing frame.

Boards without a session are reported as offline at once, with nothing written to them. Expired or cancelled waits send nothing and cannot reappear on a later session. Cancelling a fault that has started writing closes that session, just like cancelling an order. There is no detached fault write.

`Unreachable` keeps the boards that were `offline`, which got nothing, apart from those whose write `failed`, which was not confirmed but can still mean partial or complete delivery. It also lists the boards the fault was `sent` to. All three lists are sorted by ID. An empty configuration succeeds. Fault does not install a persistent order lock; automatic triggers, a fault latch and recovery policy belong to the application.

### Reporting, framing and cancellation

At each frame boundary, TCP recognises reserved bytes `00 00` as a complete
fault before consulting the ADJ. A split ID waits for its second byte. Each fault
is published as `TcpError::Fault { board }` on the error channel, including
repeats; no `Received` notification is generated for it. Reporting waits for
error-channel capacity. The session remains open and continues parsing any
following frames, without automatically broadcasting a fault. `is_fatal()` is
false for this report: application policy decides whether to propagate the board
fault or show it to the operator. Zeros inside ordinary frames are payload, not
separate faults.

For ordinary packets, TCP accumulates partial input and extracts complete ADJ-dependent frames. Only an incomplete frame waits for more bytes. A frame that cannot be decoded, such as an unknown ID or an invalid value, is reported at once as `TcpError::Decode` and the connection is reopened: more bytes cannot fix it, and without its length the stream cannot be resynchronised. Reading stops at once, but the session stays registered for writing for up to `write_timeout` after the report, or until the board closes or a write fails, so the application's response, such as the fault, still reaches the board that sent the frame. Only then is the connection closed and retried. A frame still incomplete beyond the 374-byte framing limit is also a `Decode`. EOF in a partial frame is `TcpError::Read`. Only decode failures are classified as fatal by `is_fatal()`; the application decides the response.

Closing either Reporter consumer cancels supervisors even during idle I/O or offline retries. With `spawn_managed`, the owner can also call `TcpTasks::shutdown().await` to cancel any remaining supervisors and join them. Dropping `TcpTasks` requests cancellation without waiting. Dropping `BoardClients` alone does not stop them. Cancellation may omit a final `Disconnected` event and discard buffered input or an unpublished packet; queued notifications remain drainable.

Sockets use zero linger (abortive close), not a lossless-delivery guarantee. The write half never half-closes the socket (no FIN): it resets once the read half drops too, so no TIME_WAIT is left on the fixed local port and the next connection from it, even after a restart, succeeds. Teardown signals the writer's closure so both active and waiting operations can stop. Idle sockets drop immediately; an active write drops its socket when polled or cancelled. No operation transfers to a new connection.

### Implementation structure

| File | Responsibility |
| --- | --- |
| `tcp.rs` | Configuration and one supervisor per board. |
| `backoff.rs` | Waits between connection attempts: doubling, capped, and started over only after a lasting session. |
| `board_clients.rs` | ADJ routing and concurrent explicit fault broadcasts. |
| `board_handle.rs` | Encode, snapshot a session, send and report transport errors. |
| `connection.rs`, `supervisor.rs` | Connection attempts, backoff (growing across sessions that end at once), reconnects and lifecycle reports. |
| `session.rs` | Register a writer and drive reading/heartbeat until the session ends. |
| `endpoint.rs` | Publish the current writer and invalidate it when its registration is dropped. |
| `writer.rs` | Shared mutex, complete-frame writes, deadlines and cancellation safety. |
| `heartbeat.rs` | Periodic heartbeat using the writer's control method. |
| `reader.rs`, `framing.rs` | Incoming message/protection decoding, reserved fault recognition and publication. |

The send path is `encode → current_writer → write_order → result/report`. Each connection owns a fresh `Arc<SessionWriter<OwnedWriteHalf>>`; `Endpoint` holds only the current writer. The registration guard closes and removes it on every session exit, including cancellation while publishing `Connected`. `Endpoint::request_fault` snapshots its writer before its returned future is polled, so delayed polling cannot retarget a reconnect.

`write_order` and `write_control` share `write_frame`, which has three phases: `acquire_socket`, `FrameGuard::write_all` and `FrameGuard::finish`. Waiting owns no frame guard, so cancelling a waiter leaves the active write untouched. After acquisition, the guard closes an unfinished write before releasing the socket mutex. `finish` handles success or failure and disarms cancellation cleanup. One absolute deadline covers both waiting and writing.

`FailureReporter` selects the reporting owner: orders report through their caller, while heartbeats and faults report through the session supervisor. The writer retains the first terminal `WriteFailure`; `take_unreported_failure` returns only a failure the supervisor still needs to publish. When the session ends for its own reasons it calls `end()` first, so a write cut short afterwards is not recorded as a failure. The `heartbeat` module uses writer methods to observe closure and send heartbeats; it does not access the socket directly. The writer's generic `W` defaults to the real TCP write half; tests substitute deterministic partial writers.

## Tests

From `backend/`:

```sh
cargo test -p software-core --features net
```

Automated tests live in an inline `#[cfg(test)] mod tests` beside the implementation they exercise:

| Owner | Test responsibility |
| --- | --- |
| `backoff.rs`, `error.rs` | Backoff arithmetic, reset after a lasting session, and error classification/identity. |
| `connection.rs` | Socket options, connect failures, retry timing, cancellation and error-channel backpressure. |
| `framing.rs`, `reader.rs` | Partial/coalesced frames, variable field widths, framing limits, EOF/reset, reserved faults and reporting backpressure. |
| `board_clients.rs` | ADJ routing/validation and multi-board explicit fault delivery. |
| `board_handle.rs` | Send-result reporting, concurrent sends/faults and failed-order reporting across reconnection. |
| `session.rs`, `supervisor.rs` | Registration cancellation, session invalidation, reconnect/no-replay, consumer shutdown, a decode error that still lets the fault reach its board, and a failed order that still publishes what the board had sent. |
| `endpoint.rs` | Shared order/fault registration, captured sessions, teardown and no redirection across reconnects. |
| `writer.rs` | Serialized complete/partial writes, waiting deadlines, errors and cancellation. |
| `heartbeat.rs` | Heartbeat timing, serialized writes, skipped waits and failures. |

Shared ADJ, socket and event fixtures live in [test_support.rs](test_support.rs). Its `writes` module contains the controlled `AsyncWrite` fixture. Manual probes live in [manual_tests.rs](manual_tests.rs) and are ignored by default.

Run a focused group with a Cargo name filter, for example:

```sh
cargo test -p software-core --features net net::tcp::writer::tests
cargo test -p software-core --features net net::tcp::connection::tests
cargo test -p software-core --features net net::tcp::board_clients::tests
```

The three manual probes below require `ADJ_DIR` and `TCP_BOARD`. `TCP_LOCAL_PORT` defaults to 0 and `TCP_HEARTBEAT_MS` to 1000 (zero disables heartbeat). The board IP and `TCP_SERVER` port come from the ADJ.

```sh
# Observe connections, messages and protections; no normal orders or faults.
ADJ_DIR=/path/to/adj TCP_BOARD=TEST \
cargo test -p software-core --features net manual_tcp_spawn -- --ignored --nocapture

# WARNING: sends a REAL fault once after the first Connected event.
ADJ_DIR=/path/to/adj TCP_BOARD=TEST \
cargo test -p software-core --features net manual_tcp_fault -- --ignored --nocapture

# WARNING: sends order 1001 once; inspect the test's parameter before using hardware.
ADJ_DIR=/path/to/adj TCP_BOARD=TEST \
cargo test -p software-core --features net manual_tcp_supervisor -- --ignored --nocapture
```

Use a safe test setup. These probes print both channels until Ctrl+C. The fault probe fails on an unconfirmed write and never repeats its request on reconnect. Verify firmware's actual fault state separately.

For a simulator, use a **private ADJ copy** with the selected board IP set to `127.0.0.1`. If `TCP_SERVER` is 50500, start this before the probe:

```sh
nc -l 50500 | od -An -tx1 -v -w2
```

The receive-only probe also uses connection retries and consumes both report channels; its 30-second overall deadline includes connection/backoff and reading. The fault probe produces `00 00` once, then heartbeats `01 00`. Restarting `nc` should reconnect without another fault. The separate `manual_tcp_receive` test uses the bundled fixture and loopback; its scripted peer command is in [manual_tests.rs](manual_tests.rs).

## Limitations

No hash exchange/handshake, order ACKs or successful-order write notifications are implemented. The send result itself confirms the normal write. Physical-link loss is noticed only when TCP detects failure; heartbeat writes are not application-level ACKs.

Implementation details and focused test contracts live in the corresponding Rust modules, rather than defining additional public entry points here.
