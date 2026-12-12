# `net` — Real Sockets (feature `net`)

Owns the actual tokio sockets. `protocol` turns bytes into packets and never
touches a socket; `net` owns the socket and calls into `protocol`. Nothing above
`net` (WebSocket, disk, aggregation) is known here.

Two submodules do the I/O, and **this directory's shared part opens nothing**:

```
src/
├── net.rs        # module root and re-exports
└── net/
    ├── report.rs # Event, Notification, ErrorReport, Reporter, Sinks
    ├── error.rs  # Error wraps TcpError and UdpError
    ├── tcp.rs    # TCP clients and task ownership
    ├── tcp/      # TCP implementation and tests
    ├── udp.rs    # shared UDP socket
    └── udp/      # UDP tests and load probe
```

## The shared part

### Identity: the board travels with everything

Every notification carries its board, whatever the event:

```rust
Notification { board: BoardId, at: SystemTime, event: Event }
```

It is never a second source of truth, though — it is resolved from what the ADJ
already says, once, inside `net`. A TCP task was spawned for one board and knows
it without asking; `udp` resolves it from the decoded packet's id through `Index`
(every `PacketDef` carries its `board`), which is one `HashMap` lookup per
datagram instead of one per consumer downstream.

And the board is all the identity there is: one connection per board, one shared
socket for UDP, so nothing needs telling apart beyond it.

TCP error reports identify the board. UDP reports for individual datagrams
include their source address and any board resolved from that address.

### `Event` and `Notification` — what happened, and when

```rust
enum Event {
    Connected,        // TCP only
    Disconnected,     // TCP only
    Received(model::Packet),
}
```

`Event::Received` carries a decoded data packet (UDP), protection or message
(TCP). The result of `BoardClients::send` confirms whether a normal order was
written to the local socket. There is no successful-send notification or firmware
acknowledgement.

`board` and `at` sit in the envelope rather than inside the variants so that
**everything** that travels down the channel carries them, and so a notification
**cannot be built without a timestamp**. `Reporter::notify` takes the timestamp
before waiting for queue capacity, so delays in the channel do not skew it.
The board clock on protections and messages (`ShortTimestamp`) contains only a
time of day.

### Reporting

```rust
let (reporter, sinks) = Reporter::channels(notifications, errors);
// Pass reporter to the transport and read sinks.notifications and sinks.errors.
```

Each transport uses a cloneable `Reporter`. Both channels are bounded and
publication waits when either destination queue is full. Consume notifications
and errors concurrently to prevent a stalled consumer from blocking transport
work. The channels have separate ordering, so an error may be consumed before a
related lifecycle notification. Cancelling I/O during shutdown may discard an
unpublished report. Reports already queued can still be drained.

`ErrorReport` carries **no board**, unlike a notification: the identity of what
failed lives inside the `Error` variant, which is the only place that always has
it. A datagram that fails to decode has no id to resolve a board from — it is not
in the ADJ, so there is no `PacketDef` to ask — so `udp::UdpError::Decode` holds the
address it came from and the board that address belongs to, if it belongs to one
(`UdpConfig::boards`). `UdpError::Fault` carries the same two.

### `Error` — aggregation only

`net::Error` wraps `TcpError` or `UdpError`. Messages and any underlying
`io::Error` or `DecodeError` come from the wrapped error. Each transport defines
its own `is_fatal()` helper. Application policy can match the variants directly.

## The contract for the two submodules

|  | `tcp` | `udp` |
|---|---|---|
| Entry point | `spawn(...)` returns `BoardClients`. `spawn_managed(...)` returns `(BoardClients, TcpTasks)`. | `spawn_udp(...)` binds the socket and returns `Result<JoinHandle<()>, UdpError>`. |
| Configuration | `TcpConfig`: board links, timeouts, backoff and keep-alive | `UdpConfig`: bind address, `SO_RCVBUF`, IP → board map and receive timeout |
| Role | client only; one connection per board, one task each | one shared socket, receive-only, one task |
| Framing | buffer per connection; report a terminal decode failure as soon as a frame cannot be decoded | `recv_from` delivers whole datagrams into a reused 64 KiB buffer |
| Writing | orders, keep-alive and faults share one exclusive writer per session | none |
| On a decode error | stop reading and report the terminal error, keep the session writable for up to `write_timeout` so the response reaches that board, then close it and retry the connection | report the error and keep receiving |
| `Connected`/`Disconnected` | per board | never |
| Received fault | reserved `00 00` at a frame boundary produces `TcpError::Fault { board }` and the session stays open | id 0 produces `UdpError::Fault { from, board }` before decoding |
| Shutdown | closing either reporting receiver cancels supervisors; `TcpTasks::shutdown().await` cancels and joins managed tasks | abort and await the returned task to stop it, including while idle |

UDP watches each board separately using `UdpConfig::timeout` (`station` uses
100 ms). A board's first identified datagram starts its deadline; only its own
traffic resets it. Boards that have never sent are not watched. When a board
falls silent, UDP reports `UdpError::Timeout { board }` and stops receiving.

Both transports take their configuration, a shared read-only `Arc<Index>` and
a `Reporter`. The caller loads the ADJ and resolves board addresses and ports.
See the [TCP API](tcp/README.md) for examples and the
[station startup settings](../../../station/src/event/README.md) for board
selection and local ADJ configuration.

### Faults and fatal errors

The application decides whether to call `BoardClients::broadcast_fault()`.
The call attempts to write the reserved frame through each configured board's
current session and reports any unconfirmed writes.

`TcpError::is_fatal()` returns true for terminal decode failures only.
`UdpError::is_fatal()` also returns true for received fault datagrams. Station's
policy matches errors directly and treats board faults from either transport
as nonfatal to the backend. It shows the first fault per board across TCP and
UDP and requests propagation when enabled and the fault queue has room.

Station treats terminal TCP decode errors and UDP decode, receive or timeout errors
as fatal. It gives the fault attempt a deadline while TCP is still available,
then shuts down. A UDP bind failure is returned to the caller during startup.
An ADJ mismatch is one possible cause of a decode failure.

## Why TCP needs a buffer and UDP does not

TCP is a byte stream and preserves no write boundaries, so one read can deliver
half a frame or two frames glued together — both are normal, and the glued case is
the frequent one. Our frames carry no length prefix: a protection's length is
fixed but derivable only from the ADJ (`2 + 4 + 2 + the watched measurement's wire
width`), and a message ends at the second NUL byte of its two variable-length
strings. The receive loop parses buffered bytes to find each frame boundary and
waits for more data when a frame is incomplete. A reserved fault frame is two bytes.

The Go backend never faced this because it read straight off the connection, where
a blocking read simply waits mid-frame. That state has to live somewhere: in Go it
lived in the blocked goroutine's stack, and here it lives in an explicit buffer —
which is also what lets `protocol` stay synchronous and socket-free, reusable by a
sniffer against a capture.

UDP has none of it: the kernel hands over a whole datagram or nothing.
