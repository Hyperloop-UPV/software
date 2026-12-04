# Pipeline (`station::pipeline`)

Transforms [`crate::event::ToPipeline`] items into frontend WebSocket payloads
(`station::payload`), publishes them through
[`crate::websocket::broker::BrokerClient`], and monitors `websocket ↔ front`
session liveness (`connection/heartbeat`).

`event` routes decoded packets and backend outcomes without inspecting their
contents. `pipeline` is the stage that turns those domain events into the exact
shapes the frontend expects: publishing discrete events immediately, tracking
per-board connection state, aggregating high-rate UDP telemetry into 100 ms
windows, and reporting fatal frontend disconnects back to `event`.

## Overview

```text
  event ─────(channels.pipeline: ToPipeline)────► pipeline
  websocket ─(frontend_rx: FrontendEvent)───────►   ├── immediate ──► BrokerClient
                                                    │                   ├── connection/update
                                                    │                   ├── protection/update
                                                    │                   └── message/update
                                                    ├── 100 ms tick ─► BrokerClient
                                                    │                   └── podData/update
                                                    └── fatal loss ──► event (channels.problems)
```

## Files

```text
pipeline.rs              # module root: Config, spawn, biased select! loop, routing
pipeline/
├── accumulator.rs       # 100 ms telemetry windowing (count, cycle_time, last, average)
├── frontend.rs          # websocket <-> front keep-alive & reconnect grace watchdog
├── message.rs           # MessageUpdate builders (board messages, problems, order outcomes)
├── timestamp.rs         # SystemTime / ShortTimestamp -> UTC MessageTimestamp
├── tests.rs             # unit tests against a real Broker (no sockets)
└── README.md
```

## Input-to-Topic Mapping

| Input | Condition / inner event | Target | Action / method | Delivery |
| --- | --- | --- | --- | --- |
| `ToPipeline::Received` | `Event::Connected` / `Event::Disconnected` | `connection/update` | Updates `board_connections`; calls `publish_connection` on change | Immediate |
| `ToPipeline::Received` | `Event::Received(Packet::Data(_))` | `podData/update` | Accumulated; `publish_data` | 100 ms window |
| `ToPipeline::Received` | `Event::Received(Packet::Protection(_))` | `protection/update` | `publish_protection` | Immediate |
| `ToPipeline::Received` | `Event::Received(Packet::Message(_))` | `message/update` | `publish_message` | Immediate |
| `ToPipeline::Received` | `Event::Received(Packet::Order(_))` | — | Ignored (logged as warning) | — |
| `ToPipeline::Problem` | `ProblemKind::Shown` → `warning` | `message/update` | `publish_message` | Immediate |
| `ToPipeline::Problem` | `ProblemKind::Fatal` → `fault` | `message/update` | `publish_message` | Immediate |
| `ToPipeline::Problem` | `ProblemKind::Silent` | — | Ignored | — |
| `ToPipeline::OrderSent` | Confirmed TCP write → `info` | `message/update` | `publish_message` | Immediate |
| `ToPipeline::OrderFailed` | Failed TCP write → `warning` | `message/update` | `publish_message` | Immediate |
| `FrontendEvent` | `Connected(id)` / `Heartbeat(id)` / `Disconnected(id)` | `channels.problems` | Renews/tracks liveness; sends `ProblemKind::Fatal` on fatal loss | Immediate / Timer |

### Topics not handled by `pipeline`

- **Frontend-to-backend control topics** (`order/send`, `logger/enable`,
  `logger/variables`) are handled directly by `websocket`.
- **`logger/response`** is published directly by `logging`.
- **`order/stateOrders`** is not produced yet because `software_core::model::Packet`
  has no state-orders packet variant.

## Board Connections (`pipeline.rs`)

`pipeline` maintains a `HashMap<BoardId, bool>` seeded at startup with every
board declared in `PodData::boards` set to `false` (disconnected).

- On startup, all initial `false` states are published to `connection/update` so
  the frontend immediately sees the full board list.
- Subsequent `Event::Connected` and `Event::Disconnected` notifications update
  the map and only publish to `BrokerClient` when a board's state actually
  changes.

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

## Frontend Liveness & Keep-Alives (`frontend.rs`)

`FrontendWatchdog` tracks `websocket ↔ front` session health via `FrontendEvent`
messages keyed by a per-connection session ID (`u64`):

- **`FrontendEvent::Connected(id)` / `FrontendEvent::Heartbeat(id)`:** registers
  or renews session `id`'s keep-alive deadline (`Config::frontend_heartbeat_timeout`,
  default `3 s`) and cancels any armed reconnect grace deadline.
- **`FrontendEvent::Disconnected(id)`:** removes session `id`. If it was the
  last active session, arms a reconnect grace window
  (`Config::frontend_disconnect_timeout`, default `3 s`).
- **Independent session expiry:** if one tab goes silent without closing TCP
  while another remains active, only the stale session expires after `3 s`.
- **Fatal reporting:**
  - Startup with `0` connected frontends is not fatal; monitoring activates once
    at least one frontend connects.
  - Losing the last live session to a heartbeat timeout reports
    `ProblemKind::Fatal` to `event` (`channels.problems`) immediately (the
    heartbeat window already elapsed).
  - Failing to reconnect before the post-disconnect grace deadline expires
    reports `ProblemKind::Fatal` to `event`.
  - Fatal disconnect is reported at most once.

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

## Loop Priority, Contract & Shutdown

- **Biased `select!` priority:** `run_loop` polls branches in fixed order:
  1. Frontend heartbeat / reconnect timer (`sleep_until`)
  2. Incoming `FrontendEvent` messages from `websocket`
  3. 100 ms telemetry flush tick
  4. Incoming `ToPipeline` items from `event`

  Sustained high-rate UDP traffic cannot starve frontend disconnect detection or
  telemetry flushes.
- **Wait, don't drop.** `pipeline` reads continuously from `channels.pipeline`
  and awaits `BrokerClient` capacity rather than dropping decoded events.
- **No network error policy.** Board/socket error classification and fault
  propagation belong solely to `event`; `pipeline` only reports frontend loss as
  a `ProblemKind::Fatal`.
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
    frontend_rx,
    channels.problems.clone(),
    broker_client,
    pod_data,
    index,
);
```

## Pending Integration (after `websocket` merges)

- Wire `websocket` session transitions (`Connected(id)`, `Disconnected(id)`) and
  inbound `connection/heartbeat` messages (`Heartbeat(id)`) into `frontend_rx`,
  and remove duplicate liveness timers from `websocket`.
- If `websocket` / `payload` splits backend problems onto a dedicated
  `problem/update` topic, switch the `ToPipeline::Problem` arm in `pipeline.rs`
  from `publish_message` to `publish_problem`.

## Tests

Unit tests in `pipeline/tests.rs` wire `pipeline::spawn` to a real `Broker`
instance (no sockets required) and verify:

- Immediate forwarding of board connections, protections, board messages,
  problems, and order outcomes (`OrderSent` / `OrderFailed`).
- 100 ms windowing for `Packet::Data` (cumulative `count`, mean `cycleTime`,
  window `average`, `last`, and flush-on-shutdown).
- Frontend reconnect grace period cancellation and `ProblemKind::Fatal` emission
  on expiry.
- Per-session `connection/heartbeat` renewal, independent stale-session expiry,
  and immediate `ProblemKind::Fatal` when the last live frontend times out.
- UTC calendar conversion on epoch and leap-day timestamps.

Run them with:

```sh
cargo test -p station pipeline
```