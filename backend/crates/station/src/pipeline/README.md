# Pipeline (`station::pipeline`)

Transforms [`crate::event::ToPipeline`] items into frontend WebSocket payloads
(`station::payload`) and publishes them through [`crate::websocket::broker::BrokerClient`].

`event` routes decoded packets and backend outcomes without inspecting their
contents. `pipeline` is the stage that turns those domain events into the exact
shapes the frontend expects: publishing discrete events immediately and
aggregating high-rate UDP telemetry into 100 ms windows.

## Overview

```text
  event ──(channels.pipeline: ToPipeline)──► pipeline
                                                ├── immediate ──► BrokerClient
                                                │                   ├── connection/update
                                                │                   ├── protection/update
                                                │                   └── message/update
                                                └── 100 ms tick ─► BrokerClient
                                                                    └── podData/update
```

## Files

```text
pipeline.rs              # module root: Config, spawn, select! loop, routing
pipeline/
├── accumulator.rs       # 100 ms telemetry windowing (count, cycle_time, last, average)
├── message.rs           # MessageUpdate builders (board messages, problems, order outcomes)
├── timestamp.rs         # SystemTime / ShortTimestamp -> UTC MessageTimestamp
├── tests.rs             # unit tests against a real Broker
└── README.md
```

## Input-to-Topic Mapping

| `ToPipeline` variant | Condition / inner event | Target topic | `BrokerClient` method | Delivery |
| --- | --- | --- | --- | --- |
| `Received(Notification)` | `Event::Connected` / `Event::Disconnected` | `connection/update` | `publish_connection` | Immediate |
| `Received(Notification)` | `Event::Received(Packet::Data(_))` | `podData/update` | `publish_data` | 100 ms window |
| `Received(Notification)` | `Event::Received(Packet::Protection(_))` | `protection/update` | `publish_protection` | Immediate |
| `Received(Notification)` | `Event::Received(Packet::Message(_))` | `message/update` | `publish_message` | Immediate |
| `Received(Notification)` | `Event::Received(Packet::Order(_))` | — | Ignored (logged as warning) | — |
| `Problem(Problem)` | `ProblemKind::Shown` → `warning` | `message/update` | `publish_message` | Immediate |
| `Problem(Problem)` | `ProblemKind::Fatal` → `fault` | `message/update` | `publish_message` | Immediate |
| `Problem(Problem)` | `ProblemKind::Silent` | — | Ignored | — |
| `OrderSent` | Confirmed TCP write → `info` | `message/update` | `publish_message` | Immediate |
| `OrderFailed` | Failed TCP write → `warning` | `message/update` | `publish_message` | Immediate |

### Topics not handled by `pipeline`

- **Frontend-to-backend topics** (`order/send`, `logger/enable`,
  `logger/variables`, `connection/heartbeat`) are handled directly by `websocket`.
- **`logger/response`** is published directly by `logging`.
- **`order/stateOrders`** is not produced yet because `software_core::model::Packet`
  has no state-orders packet variant.

## 100 ms Data Aggregation (`accumulator.rs`)

High-frequency telemetry (`Packet::Data`) is accumulated in place per packet ID
and flushed every `Config::data_flush_interval` (default `100 ms`).

- **Per-packet statistics:**
  - `count`: cumulative number of packets received for that `AdjId` since startup.
  - `cycleTime`: mean inter-arrival interval in nanoseconds across packets
    received in the current window (`last_at` persists across window boundaries).
  - `hexValue`: left empty (`""`), as `Notification` carries decoded `Value`s
    rather than raw UDP bytes.
- **Per-measurement updates** (keyed by each measurement's ADJ `alias`):
  - Numeric measurements emit `{ "last": f64, "average": f64 }`, where `last` is
    the most recent sample and `average` is the arithmetic mean over the window.
  - Boolean and enum measurements emit their latest value directly.
- **Idle packets** (no frames received during a window) are skipped on flush; the
  WebSocket broker retains their previous snapshot.
- **Starvation protection:** the main `tokio::select!` uses `biased;` with the
  flush timer polled first so sustained UDP rates cannot delay telemetry flushes.

## Messages & Timestamps (`message.rs`, `timestamp.rs`)

- **Board names** are resolved from `PodData::boards` (falling back to
  `"board-<id>"`). Backend-wide problems use `"backend"`, and broadcast fault
  orders (`board = None` or `AdjId(0)`) use `"all"`.
- **Order notices** use the numeric order ID as `name` (`order.id.0.to_string()`),
  matching the legacy frontend convention.
- **UTC calendar conversion** uses a zero-dependency civil-date calculation from
  `SystemTime`:
  - Backend-generated messages (`Problem`, `OrderSent`, `OrderFailed`) populate
    `timestamp` from `at`, with `counter` set to milliseconds (`0–999`).
  - Board messages (`Packet::Message`) combine the reception calendar date from
    `Notification::at` with the board's `ShortTimestamp` (`hour`, `minute`,
    `second`) and store its raw `subsecond` byte in `counter`.

## Contract & Shutdown

- **Wait, don't drop.** `pipeline` reads continuously from `channels.pipeline`
  and awaits `BrokerClient` capacity rather than dropping decoded events.
- **No error policy.** Error classification and fault propagation belong solely
  to `event`.
- **Clean shutdown.**
  - When `event` closes `channels.pipeline` (`recv()` returns `None`), `pipeline`
    flushes any dirty telemetry in the accumulator to the broker and exits.
  - If `BrokerClient` returns `Error::BrokerClosed`, `pipeline` logs the error
    and exits immediately.

## Usage

```rust
use station::pipeline::{self, Config};

let pipeline_handle = pipeline::spawn(
    Config::default(),
    channels.pipeline,
    broker_client,
    pod_data,
    index,
);
```

## Tests

Unit tests in `pipeline/tests.rs` wire `pipeline::spawn` to a real `Broker`
instance (no sockets required) and verify:

- Immediate forwarding of connections, protections, board messages, problems,
  and order outcomes (`OrderSent` / `OrderFailed`).
- 100 ms windowing for `Packet::Data` (cumulative `count`, mean `cycleTime`,
  window `average`, `last`, and flush-on-shutdown).
- UTC calendar conversion on epoch and leap-day timestamps.

Run them with:

```sh
cargo test -p station pipeline
```