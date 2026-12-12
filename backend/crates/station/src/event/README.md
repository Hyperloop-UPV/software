# `event`: how station's modules talk to each other

`station::vehicle` (see [`../vehicle/README.md`](../vehicle/README.md))
creates the queues described here and starts every module around them. Queue
sizes, fault timeouts and which boards get a TCP client come from the
configuration file (see [`../config/README.md`](../config/README.md)); fault
propagation is on unless the backend is started with
`--disable-propagate-fault`.

Every module of the backend runs in **its own task**. A task is tokio's
lightweight thread: it runs on its own, at its own pace, and tokio spreads all
the tasks over a handful of OS threads (about one per CPU core). For this
document, think of each task as a thread.

Modules **never call each other's functions** while running. They only talk
through **queues**: one module puts a message in, another takes it out.

**`event` is that communication.** It is not "the UDP module" or "the orders
module": it is the switchboard every module goes through. It does two things:

1. **It prepares every queue between modules**, in one place
   ([`event::channels`](#who-creates-the-queues)), and `vehicle` hands each end to
   the module that uses it.
2. **It routes what goes through them**, in both directions:
   - **towards the front**: what the boards send, and every error, goes to
     `logging` (disk) and `pipeline` (front), in a fixed order of priority:
     **errors, then TCP, then UDP**;
   - **towards the boards**: orders from the front, and the fault, go to TCP.

It does no work on the data. The real work (decoding, writing to disk, building
the front's JSON, writing to a socket) happens in the other tasks.

## Overview

`event` is three tasks: the **routing loop**, which handles everything going
towards the front, and two **workers**, which handle everything going towards
the boards.

**Towards the front:**

```text
  ┌─ task ─────┐ ─① errors──────► ┌─ task ───────────────────┐ ─⑤─► ┌─ task ───┐
  │ net::udp   │ ─④ UDP notif.──► │ event: routing loop      │      │ logging  │ → disk
  └────────────┘                  │                          │      └──────────┘
  ┌─ task ─────┐ ─① errors──────► │ reads in this order:     │
  │ net::tcp   │ ─③ TCP notif.──► │   1. ① ② errors          │ ─⑥⑨► ┌─ task ───┐
  └────────────┘                  │   2. ③ TCP notifications │      │ pipeline │ → websocket → front
  any station   ─② notices─────► │   3. ④ UDP notifications │      └──────────┘
  module                          └────────────┬─────────────┘
                                               │ ⑧ (fatal error, board fault)
                                               ▼
                                         fault worker
```

**Towards the boards:**

```text
  front → websocket ─⑦ orders─► ┌─ task ──────────┐ ──► TCP: write to that board
                                │ orders worker   │ ─⑤─► logging   (sent)
                                │ one at a time   │ ─⑥─► pipeline  (sent or failed)
                                └───────┬─────────┘
                                        │ ⑧ (order id 0 = fault)
                                        ▼
  routing loop ─⑧─────────────► ┌─ task ──────────┐ ──► TCP: fault to every board
                                │ fault worker    │ ─⑤─► logging   (front's fault sent)
                                │ every request   │ ─⑥─► pipeline  (front's fault sent or failed,
                                │                 │                 boards not reached)
                                └─────────────────┘

  main: calls event::channels(), spawns every task with its ends,
        waits for event's Stop, then shuts everything down in order
```

The circled numbers are the queues in [The queues](#the-queues).

Why it is built like this:

- **A slow module does not hold up the others.** Each one works at its own
  pace. The only time one waits for another is when a queue is full, and that
  is on purpose (see "wait, don't drop" below).
- **The two directions never get in each other's way.** An order is never
  stuck behind thousands of telemetry packets, and a slow board never holds up
  the telemetry: orders and the fault have their own tasks.
- **Each module can be tested alone**: fill its input queue by hand and look at
  what comes out of its output queue. No sockets, no other modules.
- **The boundaries are explicit.** What one module can tell another is exactly
  the type of the queue between them, and nothing else.
- **All the decisions are in one module.** What to do about an error, when to
  send the fault and when to stop live in `event`, not scattered across modules.
  `net`, in particular, leaves all of that out on purpose.

## Words used here

- **Queue** (`tokio::sync::mpsc`): a line with a fixed number of slots between
  two tasks. One puts messages in at one end (`Sender`), the other takes them
  out at the other end (`Receiver`). Each queue has a single reader; it can
  have several writers (the `Sender` is cloned).
- **`Reporter` and `Sinks`**: how `net` delivers what happens: the `Reporter` is
  the putting end, held by the UDP or TCP task; the `Sinks` are the taking end,
  held by `event`. They carry **notifications** (`Notification`: "this packet
  arrived", "this board connected") and **errors** (`ErrorReport`). See
  [`net/report.rs`](../../../core/src/net/report.rs).
- **Worker**: a task owned by `event` that does one slow thing (writing an order
  to TCP, sending the fault), so that the routing loop never waits on a socket.
- **Wait, don't drop**: when a queue is full, whoever is putting into it waits
  until there is a free slot. That wait travels back up to the socket, so the
  only thing that can be lost is what the operating system has not handed over
  yet, which has not been decoded yet. `net` works the same way. The one
  exception is the front's copy of telemetry (⑨): see
  [Towards the front](#towards-the-front).
- **Shared copy** (`Arc`): one piece of data in memory that several readers use
  without copying it. It is freed when the last one lets go of it.
- **`select!` in fixed order** (`biased`): `select!` waits on several queues at
  once. With `biased`, when more than one has something, the first one in the
  list always wins. That is how priorities are done.

## Files

```
event.rs             # module root: the public types, channels, spawn
event/
├── router.rs        # the routing loop: everything towards the front
├── policy.rs        # what to do with each error
├── orders.rs        # the orders worker
├── fault.rs         # the fault worker
├── tests.rs         # the routing loop and the workers, with loopback TCP clients
├── manual_tests.rs  # throughput probe, ignored by default
└── README.md
```

## The queues

| # | Queue | From → to | Carries |
|---|---|---|---|
| ① | net errors (one queue per transport) | `net::udp`, `net::tcp` → routing loop | `ErrorReport` |
| ② | notices | any station module → routing loop | `Notice` |
| ③ | TCP notifications | `net::tcp` → routing loop | `Notification` (protections, messages, connected/disconnected) |
| ④ | UDP notifications | `net::udp` → routing loop | `Notification` (data) |
| ⑤ | to logging | routing loop, both workers → `logging` | `ToLogging` |
| ⑥ | to pipeline | routing loop, both workers → `pipeline` | `ToPipeline` (everything but telemetry) |
| ⑦ | orders | `websocket` → orders worker | `OrderPacket` (id 0 = fault) |
| ⑧ | fault requests | routing loop, orders worker → fault worker | `FaultRequest` |
| ⑨ | telemetry to pipeline | routing loop → `pipeline` | `Arc<Notification>` (data packets only) |

**The routing loop reads ① to ④ in that order: errors, then TCP, then UDP.**

- **Errors first**: an error is never stuck behind telemetry.
- **TCP before UDP**: a protection or a board's message is never stuck behind
  thousands of telemetry packets. TCP carries little traffic, so reading it
  first does not starve UDP.
- The order between a TCP and a UDP notification is not kept across the two
  queues; each one carries the instant it was received (`at`), so anyone who
  needs the real order can recover it.
- The order of priority applies **only towards the front**. Orders (⑦) go the
  other way and are not read by the routing loop at all: the orders worker
  reads them itself.

## Who creates the queues

**`event` does, all of them, in one call.** `vehicle` calls it once before
spawning anything and hands each end to whoever uses it:

```rust
let channels = event::channels(&config);

spawn_udp(udp_config, index.clone(), channels.udp)?;             // ① ④
let tcp = Arc::new(tcp::spawn(tcp_config, index.clone(), channels.tcp)); // ① ③
let event = event::spawn(config, channels.event, pod_data, index.clone(), Some(tcp));
logging::spawn(channels.logging, ...);                           // ⑤
pipeline::spawn(config, channels.pipeline, channels.pipeline_data, broker_client, ...); // ⑥ ⑨
OrderForwarder::new(index, channels.orders);                     // ⑦ (websocket)
// channels.notices is cloned for every station module that reports errors or news  ②
```

Why one place, instead of each module creating its own input queue:

- There are **circles**: `event` sends to `logging`, and `logging` reports its
  own failures back to `event` (②); `event` asks TCP to write, and TCP reports
  back to `event` (① ③). If every module created its own queue, someone would
  need the other's end before it existed. Creating everything first, in one
  call, removes the problem.
- **`event` defines the types of all its queues**, including the ones going to
  `logging` and `pipeline`. So it can be written and tested alone, and
  `logging`/`pipeline` depend on `event`, never the other way round.
- The fault requests queue (⑧) is created inside `event::spawn`: nobody outside
  `event` ever sees it.
- `net`'s queues are built with `net`'s own `Reporter::channels` (`core`
  cannot depend on `station`), called **once per transport**: `net::udp` and
  `net::tcp` each get their own `Reporter`, with its own notification queue
  (so that TCP can be read first) and its own error queue. `net` needs no
  change for it.

## Towards the front

| What arrives | `logging` | `pipeline` | fault worker |
|---|---|---|---|
| Notification that is not a data packet (③: connected, disconnected, protections, messages) | yes | yes, on ⑥ | — |
| Data packet (④, telemetry) | yes | yes, on ⑨; dropped if ⑨ is full | — |
| Notice to show (②, or a non-fatal error from ①) | no (trace only) | yes | — |
| Fatal error | no (trace only) | yes, before stopping | yes |
| Fault from a board (packet id 0, ①) | no (trace only) | yes, the first one from each board | yes, every time, if `propagate_fault` is on |
| Protection with severity `Fault`, or message `Fault`/`Panic` (③) | yes | yes, as the notification it is | yes, every time, if `propagate_fault` is on |

**How notifications travel.** One at a time, as soon as they arrive: the routing
loop puts each one in **one shared copy** (`Arc<Notification>`) and sends that
same copy to both `logging` and `pipeline`: to `pipeline` on ⑨ if it is a data
packet, on ⑥ otherwise. Nothing is duplicated in memory,
and each consumer takes what it needs (`logging` its selected measurements,
`pipeline` its counts and averages). `event` never looks inside. Each
`Notification` travels whole, so both times reach the consumers: when it was
received (`at`) and, for protections and messages, the board's own clock
(`ShortTimestamp`).

**When ⑤ or ⑥ is full, `event` waits; it does not drop.** Everything decoded
reaches the disk, the same rule `net` follows, and nothing but telemetry is
lost on its way to the front. While the routing loop waits for a free slot it
does not handle errors either; this is accepted because the disk is expected
to keep up with the incoming rate (about 15–25 Mbit/s), and ⑥ carries little
traffic.

**When ⑨ is full, `event` drops the front's copy of that data packet; it does
not wait.** A full ⑨ means the front is behind, and the front only shows
averages over 100 ms windows: losing some of its samples is better than
slowing down the routing loop, and with it the disk and the reading of `net`.
`logging` already has its copy, so nothing is lost from the record. The routing
loop traces when it starts dropping and, once ⑨ has room again, how many it
dropped; it keeps no timer and allocates nothing per packet for it. Telemetry
on its own queue also means a protection or a message on ⑥ never waits behind
it.

## Towards the boards

- **Orders.** `websocket` validates each order against the ADJ and puts it on
  ⑦. The orders worker takes them **one at a time**: it writes the order and
  waits for TCP to say it went out (or why not) before taking the next one.
  - **"Sent" means written, not queued.** A sent order (`OrderSent`) goes to
    `logging` (⑤) and to `pipeline` (⑥) only once TCP confirms the write.
  - **A failed order** (`OrderFailed`) goes to `pipeline` (⑥), with the reason.
    An order for a board that is not connected fails right away instead of
    waiting in a queue.
  - **The front sees both**: `pipeline` turns them into a message from the
    backend (`backend/message`), so the operator always knows whether an order
    went out.
- **The fault.** The fault worker sends the fault (order id 0) to every board,
  **once per request, every time it is asked**. It gets requests on ⑧ from
  three places:
  - **A fatal error**, from the routing loop, as the first step of stopping.
  - **A board in fault**, from the routing loop, if `propagate_fault` is on
    (the default): every fault a board sends is sent on to every board, each
    time it arrives. A board is in fault when it sends the fault itself (packet
    id 0), a protection the ADJ declares with severity `Fault`, or a message of
    level `Fault` or `Panic`. The protection's severity comes from its
    measurement's declaration and the message's level from `message_ids`, both
    read through the `Index`.
  - **The front**, from the orders worker (an order with id 0). It follows the
    flow of any other order: sent to every board, and the front is told how it
    went. It counts as sent if at least one board got it: `OrderSent` to
    `logging` and `pipeline` (with no board: it goes to every board). If none
    did, `OrderFailed` with the reason.
  - **Boards it did not reach**: a board that is not connected is not a
    failure. Nothing could be written to it and the front already shows it
    disconnected, so it is only traced. A write that was tried and not
    confirmed is a fault that only half landed, exactly what the operator has
    to know: those boards go to `pipeline` as a `Warning` notice, for any fault
    that went out. When the front's reached no board, they are the reason in
    `OrderFailed`.
- **Without TCP** (no TCP client running), every order fails with "TCP not
  available", shown on the front, and an automatic fault is only traced.

Neither worker is ever waited on by the routing loop, except when stopping on a
fatal error (see [Stopping](#stopping)): writing to a socket can take time (a
board that stops reading, a timeout), and the telemetry must not wait for it.

## Errors

**`event`** decides what an error means, not `net`: it looks at the error
itself and does not use `is_fatal()`. The decision lives in a function that
keeps no state between calls (`policy.rs`), so it can be tested on its own.

There are three procedures, and every one of them ends up in the trace:

1. **Not fatal, not shown**: trace only. Either traced where it happens,
   without reaching `event` (e.g. a failed reconnection with backoff), or
   reaching it only to be traced: TCP connect and read failures reported by
   `net`, and a notice a station module sends as `NoticeKind::Silent`.
2. **Not fatal, shown on the front** (`NoticeKind::Warning`): e.g. an order to
   a board that is not connected.
3. **Fatal, shown on the front** (`NoticeKind::Fatal`): send the fault, close
   TCP, shut the backend down safely.

**Not every notice is an error.** A station module can also send news, such as
"recording started", as a `NoticeKind::Info`: it is shown on the front as
information and the backend keeps running. It is not one of the procedures,
since nothing went wrong; it only shares the queue (②) and the way to the front
(⑥).

| Error | What it means | Procedure |
|---|---|---|
| `UdpError::Decode` (any variant) | a datagram that cannot be decoded: the loaded ADJ does not match what the boards send | **3, fatal** |
| `UdpError::Recv` | the socket can no longer be read: telemetry from every board is gone | **3, fatal** |
| `UdpError::Timeout { board }` | a board sent no further UDP datagram for `udp.timeout_ms` (100 ms by default) after its first one; other boards' traffic does not reset its deadline | **3, fatal**: show the board's error, attempt to send the fault, then shut down |
| `UdpError::Fault { from, board }` | a board detected an error and says so (packet id 0) | **board fault**: shown (the first one from each board), sent to every board each time if `propagate_fault` is on; the backend **keeps running** |
| `UdpError::Bind` | the port could not be opened | never arrives: a startup failure, returned by `spawn_udp` |
| TCP frame that cannot be decoded | same as UDP | **3, fatal** |
| `TcpError::Fault { board }` (reserved `00 00` frame) | a board detected an error and says so | **board fault**: shown once per board across TCP and UDP; propagated each time if enabled; backend keeps running |
| `TcpError::Connect` or `TcpError::Read` | a board not up yet, or a connection that dropped | **1**, trace only; the `Disconnected` notification already tells the front |
| `TcpError::Write` | a keep-alive/fault write failed, or an unfinished order write was cancelled | **2, shown** |
| An order that could not be written | the orders worker shows `OrderFailed`; any accompanying `TcpError::Send` is trace-only to avoid a duplicate notice | **2, shown once** |
| `Notice` from a station module (②) | whatever that module reports | what the module says: **1** (`Silent`), **2** (`Warning`) or **3** (`Fatal`); an `Info` is not an error and is only shown |
| `logging` or `pipeline` stops (⑤, ⑥ or ⑨ closed) | nothing is recorded, or nothing is shown | **3, fatal** |

Every decode error is fatal, not only an unknown id: a truncated datagram or an
enum value out of range also say the ADJ does not match the firmware, and
nothing corrupts a packet in flight. A dead `logging` means the run is not
recorded; a dead `pipeline` means the operator sees nothing.

**Which board.** Every error from `net` names its board when there is one:
TCP errors always do, and `UdpError::Decode` and `UdpError::Fault` carry, next
to the address the datagram came from (`from`), the board that address belongs
to, which `net::udp` resolves itself from `UdpConfig::boards`. `event` only
puts the board's name in front of the text, read from the ADJ's `PodData`
(`PodData::board_name`), so the front says "HVSCU" rather than "127.0.0.7";
the texts of TCP errors leave the board out for this. An
address that belongs to no board arrives without a board, and the text carries
the address.

**Board faults on the front.** A fault packet (id 0) arrives as an error, not
as a notification, so the front only sees it through `event`: the first one
from each board is shown, as a `Warning` notice whose text names the board;
repeats are not, since `net` already traces them (at most one line a second,
with how many were skipped). A `Fault` protection or a `Fault`/`Panic` message
reaches the front as the notification it is, so nothing extra is shown for it.
Either way, whether it is also sent to every board is set by `propagate_fault`,
on by default, and it is sent each time one arrives.

**Traces.** Every error ends up in the trace (`tracing`), but never twice: the
module where it happens traces it, and `event` only traces what it decides
itself ("fatal, stopping", "fault sent to every board", "first fault from
HVSCU") and the `Silent` notices it is sent.

## Stopping

**On a fatal error**, the orders worker stops taking new orders. The router
requests the fault while TCP is open and tries to report the fatal notice to
`pipeline`. These steps share `fault_timeout`. After the fault attempt or
its deadline, the router closes its network inputs and forwards buffered
notifications for up to `drain_timeout`. If a consumer has stopped or the fatal
notice could not be shown, the drain is skipped. `event` then stops its workers
and returns `Stop::Fatal(notice)`.

**On Ctrl+C**, `vehicle` sends an explicit shutdown request and aborts UDP. `event`
stops dispatching orders and closes its network inputs. This signals the TCP
supervisors even while they wait for I/O or a retry. The router forwards buffered
notifications within `drain_timeout` and returns `Stop::Requested`. A notification
whose forwarding was already blocked when the request arrived may be lost.

`vehicle` waits for UDP and for TCP supervisors owned by `TcpTasks` when TCP is
configured. When `event` drops its output senders (⑤ ⑥ ⑨), `logging` and
`pipeline` can finish consuming their queues. `vehicle` allows
`shutdown_grace_ms` (five seconds by default) for each phase of stopping
`event` on request and waiting for both consumers, then cancels any remaining
tasks in that phase. `main` turns a requested shutdown into exit code **0**,
and fatal errors or unexpected network termination (`Stop::NetGone`) into
**1**.

## Types

```rust
/// Creates every queue between modules. `vehicle` calls it once, before spawning
/// anything, and hands each end to whoever uses it.
pub fn channels(config: &EventConfig) -> Channels;

pub struct Channels {
    /// For net::udp: reports on ① and ④.
    pub udp: Reporter,
    /// For net::tcp: reports on ① and ③. Dropped if TCP is not started.
    pub tcp: Reporter,
    /// event's own ends (the reading side of ① ② ③ ④ ⑦, the writing side of
    /// ⑤ ⑥ ⑨), for `spawn`. Opaque.
    pub event: EventEnds,
    /// ⑦, for websocket's OrderForwarder.
    pub orders: mpsc::Sender<OrderPacket>,
    /// ②, cloned for every station module that reports notices.
    pub notices: mpsc::Sender<Notice>,
    /// ⑤, for logging.
    pub logging: mpsc::Receiver<ToLogging>,
    /// ⑥, for pipeline: everything but telemetry.
    pub pipeline: mpsc::Receiver<ToPipeline>,
    /// ⑨, for pipeline: data packets only, the same copy logging gets.
    pub pipeline_data: mpsc::Receiver<Arc<Notification>>,
}

/// Starts the routing loop and the two workers. Without a TCP client (`None`),
/// every order fails with "TCP not available" and the fault is only traced.
/// The task ends with the reason it stopped, once the workers have stopped
/// too, so that ⑤ ⑥ ⑨ close behind it.
pub fn spawn(
    config: EventConfig,
    ends: EventEnds,
    pod_data: Arc<PodData>,           // only read for the boards' names
    index: Arc<Index>,                // same index as TCP: destinations and fault severity
    tcp: Option<Arc<BoardClients>>,
) -> JoinHandle<Stop>;

pub enum ToLogging {
    /// A notification, the same copy pipeline gets.
    Received(Arc<Notification>),
    /// An order TCP confirmed it wrote. `board` is `None` for the fault, which
    /// goes to every board.
    OrderSent { at: SystemTime, board: Option<BoardId>, order: OrderPacket },
}

pub enum ToPipeline {
    /// A notification that is not a data packet (those go on ⑨), the same
    /// copy logging gets.
    Received(Arc<Notification>),
    Notice(Notice),
    /// An order the front sent that went out, as in `ToLogging`.
    OrderSent { at: SystemTime, board: Option<BoardId>, order: OrderPacket },
    /// An order the front sent that did not go out, and why.
    OrderFailed { at: SystemTime, order: OrderPacket, reason: String },
}

/// Something the operator is told: an error, or just news. Its kind says
/// which. `Notice::now(kind, board, text)` builds one stamped with the
/// current time.
pub struct Notice {
    pub at: SystemTime,
    /// The board, if it concerns one.
    pub board: Option<BoardId>,
    pub kind: NoticeKind,
    /// The text. For an error, the message with all its causes: "could not
    /// X: because Y: because Z" (`event::full_message` builds it from any
    /// error).
    pub text: String,
}

pub enum NoticeKind {
    /// News, not an error: shown as information, the backend keeps running.
    Info,
    /// Procedure 2: shown as a warning, the backend keeps running.
    Warning,
    /// Procedure 3: the fault is sent, it is shown and the backend stops.
    Fatal,
    /// Procedure 1: only traced, not shown; the backend keeps running.
    Silent,
}

/// Why event ended. `vehicle` reads it and shuts down in order.
pub enum Stop {
    /// An explicit shutdown request was received.
    Requested,
    /// A fatal error, with the notice that told it.
    Fatal(Notice),
    /// `net`'s queues closed: UDP and TCP were stopped.
    NetGone,
}

/// `EventConfig::default()` gives the values in brackets. Every size is
/// clamped to at least 1.
pub struct EventConfig {
    pub errors_queue: usize,          // each of net's two error queues, ① (16)
    pub notices_queue: usize,        // ② (16)
    pub tcp_queue: usize,             // ③ (1,024)
    pub udp_queue: usize,             // ④ (8,192)
    pub logging_queue: usize,         // ⑤ (8,192)
    pub pipeline_queue: usize,        // ⑥ (1,024)
    pub pipeline_data_queue: usize,   // ⑨ (8,192); when full, the front's copy is dropped
    pub orders_queue: usize,          // ⑦ (32)
    pub propagate_fault: bool,        // send a board's fault to the other boards (true)
    pub fault_timeout: Duration,      // fatal fault attempt and reporting (2 s)
    pub drain_timeout: Duration,      // forwarding buffered notifications (2 s)
}
```

`event` shares an `Arc<net::tcp::BoardClients>` between its workers. The
orders worker calls `send`, converts the complete error chain into the failure
reason and uses the same immutable `Index` as TCP to identify the destination
in `OrderSent`. The fault worker calls `broadcast_fault` and reads
`Unreachable` by name: the boards that got the fault, the offline ones and the
failed writes. `FaultRequest` (⑧) is private to `event`.

## The routing loop

```text
loop, select! in fixed order (closed queues are no longer watched):
  1. ① UDP errors, ① TCP errors, then ② notices -> policy:
       fatal       -> stop (see "Stopping")
       board fault -> propagate_fault? request to ⑧ (every time)
                      first from that board? Notice to ⑥
       shown       -> Notice to ⑥
       silent      -> trace only
  2. ③ TCP notifications.recv() -> fault protection or message?
                                     propagate_fault? request to ⑧
                                   forward
  3. ④ UDP notifications.recv() -> forward (same check: telemetry never matches)
  all four of net's queues (① ① ③ ④) closed -> return Stop::NetGone

forward(notification):
  shared = Arc::new(notification)
  ⑤.send(Received(shared.clone())).await   // on failure: fatal
  data packet? ⑨.try_send(shared)          // full: drop the front's copy; closed: fatal
  otherwise    ⑥.send(Received(shared)).await  // on failure: fatal
```

## Performance

The requirement is **25 Mbit/s in 76-byte packets, about 41,000 a second**:
under 24 µs per notification, everything included. On loopback, UDP alone loses
nothing, but a reader with one timer per message already loses 0.7 %. **The
bottleneck is whoever reads `net`'s queues, that is, the routing loop.** Hence:

- one shared copy per notification for both consumers: a small allocation, and
  the packet itself is never copied;
- no timer per notification;
- the routing loop does not look inside notifications: the expensive work
  (picking measurements, computing averages, building JSON) is done by
  `logging` and `pipeline`, each in its own task;
- anything that can wait on a socket is done by a worker, never by the routing
  loop.

Measured with `manual_event_throughput` (see [Tests](#tests)): about 1,000,000
notifications a second through `event`, over 20 times the requirement.

## Contract with the other modules

- **`net`** needs no change: each transport reports through the `Reporter` it
  is given, and `event::channels` hands out one per transport.
- **`net::udp`** reports data on ④, errors on ①, and a fault (packet id 0) as
  `UdpError::Fault` on ①, recognised before decoding.
- **`net::tcp`** reports protections, messages and connected/disconnected on ③,
  errors on ①, and on top of that:
  - reports connection/read failures, which event only traces (procedure 1);
  - recognises reserved `00 00` at frame boundaries before decoding, reports
    `TcpError::Fault { board }` on ① and continues reading the same session;
  - `send` fails right away if the board is not connected, and returns only
    once the order is written;
  - can send the fault to every board and say which boards were offline and
    which writes failed;
  - is handed to `event` directly as `Arc<BoardClients>`, using the same index;
  - stops when either reporting receiver closes; dropping `BoardClients` alone
    does not stop it. `vehicle` retains `TcpTasks` via `spawn_managed` to wait
    for the supervisors.
- **`websocket`** validates each order against the ADJ and puts it on ⑦
  (`OrderForwarder` takes `channels.orders`). The fault is one more order
  there: the ADJ declares order id 0, so it passes that validation. The front's
  logger requests
  (`logger/enable`, variable selection) go straight to `logging`, not through
  `event`.
- **`logging`** reads ⑤, picks which measurements to store following its own
  selection, records the orders that went out, and reports on ② its own
  failures (e.g. the disk, as a `Fatal` notice) and its news (an `Info`, e.g.
  recording started).
- **`pipeline`** reads ⑥ and ⑨, ⑥ first, and turns them into what the front
  shows: telemetry (⑨) into per-packet updates (counts, cycle time, averages);
  any other notification into protection, message or connection updates; a
  `Notice`, and an order that went out or failed (`OrderSent`, `OrderFailed`),
  into a message from the backend (`backend/message`). A notice keeps its kind
  there: `Info` as info, `Warning` as warning, `Fatal` as fault. It drops
  nothing itself (when it falls behind, `event` drops the front's copy of
  telemetry on ⑨), it ends once both queues are closed, and it does not decide
  anything about errors.

## Implementation notes

- **`vehicle` keeps no copy of a `Reporter`**: each one is moved into its task,
  and `channels.tcp` is dropped if TCP is not started. A `Reporter` left alive
  keeps its queues open, and the routing loop never ends.
- **A closed queue is no longer watched** in the `select!`. A closed queue
  answers "closed" instantly, every time, so in fixed order it would win every
  round and the queues below it would never be reached. Each branch has a
  condition (`if open.udp_errors`, and so on). This does happen: at shutdown
  UDP's ① closes while ④ may still have items in it, and without TCP ③ is
  closed from the start.

## Tests

- `policy.rs`: the decision table, one test per row.
- `tests.rs`: the routing loop and workers, with real queues and real
  `BoardClients` connected to loopback peers. Covers priority, the shared copy,
  telemetry on ⑨ and everything else on ⑥, a full ⑨ dropping the front's copy
  without slowing anything down, a closed ⑨ meaning `pipeline` is gone, the
  fatal stop (and that what was queued before the error still gets through),
  board faults (packet id 0 received over real TCP, shown once per board across
  TCP and UDP, and every fault, protection
  or message sent to every board each time; warnings only forwarded), orders
  with and without TCP and the front told either way, the fault from the front
  (sent every time, the front told how it went), a consumer that stops, `net`
  closing, order validation/encoding failures, broadcasts with an offline
  destination (sent and logged, no warning) and which boards a fault warns
  about. Tests verify the bytes each peer receives. The router deadline is
  also tested directly with a fault request that is never acknowledged. Synthetic
  UDP errors enter the router's queue without exposing core's internal reporter
  methods. Every wait is bounded so a broken expectation fails instead of hanging.
- `manual_tests.rs`: `manual_event_throughput`, ignored by default. It pushes
  a million notifications through a `Reporter` into `event` and readers that
  only count, and checks that `logging` got every one (`pipeline` may get
  fewer, if ⑨ filled up). On a development machine, in release: about
  1,000,000 a second, over 20 times the requirement.

  ```sh
  cargo test -p station --release manual_event -- --ignored --nocapture
  ```
