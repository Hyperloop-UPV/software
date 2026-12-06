# Pipeline (`station::pipeline`)

Transforms what `event` routes to the front into frontend WebSocket payloads
(`station::payload`) and publishes them through
[`crate::websocket::broker::BrokerClient`]. It reads two queues from `event`:
⑥ ([`crate::event::ToPipeline`]: everything but telemetry) and ⑨ (telemetry
only: `Arc<Notification>`, every one a `Packet::Data`).

`event` routes decoded packets and backend outcomes without inspecting their
contents. `pipeline` is the stage that turns them into the exact shapes the
frontend expects: it publishes discrete events immediately, tracks per-board
connection state, and aggregates high-rate UDP telemetry into 100 ms windows.

## Overview

```text
  event ─⑥ ToPipeline──────────► pipeline
                                   ├── immediate ──► BrokerClient
                                   │                   ├── connection/update
                                   │                   ├── protection/update
                                   │                   ├── message/update   (board messages)
                                   │                   └── backend/message  (notices, order outcomes)
  event ─⑨ Arc<Notification>───►   └── 100 ms tick ─► BrokerClient
         (data packets only)                            └── podData/update
```

## Files

```text
pipeline.rs              # module root: Config, spawn, biased select! loop, routing
pipeline/
├── accumulator.rs       # 100 ms telemetry windowing (count, cycle_time, last, average)
├── message.rs           # message/update and backend/message builders
├── timestamp.rs         # SystemTime / ShortTimestamp -> UTC MessageTimestamp
├── tests.rs             # unit tests against a real Broker (no sockets)
└── README.md
```

## Input-to-Topic Mapping

| Input | Condition / inner event | Topic | Broker method | Delivery |
| --- | --- | --- | --- | --- |
| `ToPipeline::Received` | `Event::Connected` / `Event::Disconnected` | `connection/update` | `publish_connections`, on change | Immediate |
| ⑨ telemetry | `Event::Received(Packet::Data(_))` | `podData/update` | `publish_data` | 100 ms window |
| `ToPipeline::Received` | `Event::Received(Packet::Protection(_))` | `protection/update` | `publish_protection` | Immediate |
| `ToPipeline::Received` | `Event::Received(Packet::Message(_))` | `message/update` | `publish_message` | Immediate |
| `ToPipeline::Received` | `Event::Received(Packet::Order(_))` | — | Ignored (traced as a warning) | — |
| `ToPipeline::Notice` | `Info` → `info`, `Warning` → `warning`, `Fatal` → `fault` | `backend/message` | `publish_backend_message` | Immediate |
| `ToPipeline::Notice` | `Silent` | — | Ignored | — |
| `ToPipeline::OrderSent` | Confirmed TCP write → `info` | `backend/message` | `publish_backend_message` | Immediate |
| `ToPipeline::OrderFailed` | Failed write → `warning` | `backend/message` | `publish_backend_message` | Immediate |

### Not handled by `pipeline`

- **Frontend-to-backend topics** (`order/send`, `logger/enable`,
  `logger/variables`, `connection/heartbeat`) are handled by `websocket`.
- **Frontend liveness** is `websocket`'s: it tracks the heartbeats and reports
  a lost frontend to `event` itself.
- **`logger/response`** is published by `logging`.
- **`order/stateOrders`** is not produced: `software_core::model::Packet` has
  no state-orders packet variant.

## Board Connections (`pipeline.rs`)

`pipeline` keeps a `HashMap<BoardId, bool>` seeded at startup with every board
declared in `PodData::boards`, all disconnected.

- On startup, the full map is published to `connection/update` so the frontend
  sees every board at once.
- `Event::Connected` and `Event::Disconnected` update the map, and the full map
  is published again only when a board's state actually changes.

## 100 ms Data Aggregation (`accumulator.rs`)

High-frequency telemetry (`Packet::Data`) is accumulated per packet ID and
flushed every `Config::data_flush_interval` (default `100 ms`).

- **Per packet:**
  - `count`: packets received under that `AdjId` since startup.
  - `cycleTime`: mean interval between receptions, in nanoseconds, over the
    packets received in the current window (the previous reception time
    carries over from one window to the next).
- **Per measurement**, keyed by its numeric ADJ `id` (as `payload` defines it):
  - Numeric measurements carry `{ "last": f64, "average": f64 }`: the latest
    sample and the arithmetic mean over the window.
  - Boolean and enum measurements carry their latest value.
- **Snapshot:** the broker replaces the whole `podData/update` map on every
  publication, so `pipeline` keeps the latest update of every packet and
  publishes all of them on each flush. A packet with no frames in a window
  keeps its previous values; a window with no frames at all publishes nothing.

## Messages & Timestamps (`message.rs`, `timestamp.rs`)

- **Board messages** (`message/update`): `kind` and `name` are the level the
  ADJ assigns to the message id (`name` is its ADJ name, such as `"warning"`),
  `origin` is the packet's `origin` (where on the board it was produced) and
  `payload` its text.
- **Backend messages** (`backend/message`): a notice keeps its board, or
  `null` when it concerns no single board. Order outcomes name the order as
  the ADJ does (`"Order Start sent"`, `"Order Start not sent: <reason>"`), on
  the order's board; the fault (order id 0) concerns every board, so its board
  is `null`.
- **Board names** come from `PodData::board_name`, falling back to the board's
  id, as in `event`.
- **Timestamps** are UTC calendar times. Backend messages take them from the
  moment the backend produced them. Board messages and protections combine the
  reception date with the board's `ShortTimestamp` time of day.

## Loop Priority, Contract & Shutdown

- **Biased `select!` priority:** `run_loop` polls, in this order, the 100 ms
  flush tick, ⑥ and ⑨. Sustained telemetry cannot starve flushes, and a
  protection or a message never waits behind telemetry.
- **Saturation is `event`'s.** `pipeline` drops nothing: recording a data
  packet never waits, and publishing awaits `BrokerClient` capacity. When
  `pipeline` falls behind and ⑨ fills up, `event` drops the front's copy of
  telemetry instead of waiting (`logging` still gets it), so a slow front
  never slows down the backend. `count` is then the packets `pipeline`
  received, not every packet the board sent.
- **No error policy.** Classifying errors and sending the fault belong to
  `event`; `pipeline` only shows what it receives.
- **Clean shutdown.**
  - A closed queue is no longer polled. Once `event` has closed both ⑥ and ⑨,
    `pipeline` flushes any pending telemetry and exits, dropping its
    `BrokerClient`.
  - If `BrokerClient` returns `Error::BrokerClosed`, `pipeline` traces the
    error and exits immediately; `event` then sees ⑥ and ⑨ closed.

## Usage

```rust
use station::pipeline::{self, Config};

let pipeline_handle = pipeline::spawn(
    Config::default(),
    channels.pipeline,      // ⑥
    channels.pipeline_data, // ⑨
    broker_client,
    pod_data,
    index,
);
```

## Tests

Unit tests in `pipeline/tests.rs` wire `pipeline::spawn` to a real `Broker`
(no sockets), on an ADJ fixture with two boards, and check:

- immediate forwarding of board connections, protections and board messages,
  with `origin`/`name` as in `payload/example/message.json`;
- every board published as disconnected at startup, and the connection map
  published again only when a board's state changes;
- notices of every kind and both order outcomes on `backend/message`, and
  nothing the backend produces on `message/update`;
- 100 ms windowing for `Packet::Data` (cumulative `count`, mean `cycleTime`,
  window `average`, `last`, and flush on shutdown);
- the whole `podData/update` map on every flush (a packet with no frames
  keeps its values), and nothing published for an empty window;
- telemetry still read after ⑥ closes, and the task ending, with a final
  flush, only once both queues are closed;
- the task ending as soon as the broker is gone, which closes ⑥ and ⑨;
- the accumulator's defensive paths: packets the ADJ does not declare as
  `Data`, a clock that steps back, and values missing or of another kind;
- UTC calendar conversion on epoch and leap-day timestamps.

```sh
cargo test -p station pipeline
```
