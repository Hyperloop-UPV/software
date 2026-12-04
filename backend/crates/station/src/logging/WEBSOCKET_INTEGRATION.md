# Logging Integration with WebSocket

This document collects the agreed behavior and remaining work for integrating
both branches. It describes the planned adaptation; creating this file does not
connect the modules. File organization and CSV formats are documented in the
[README](README.md).

The `backend/logging-test` branch now has an optional test integration enabled
by `--web-bind`: a small HTML page, real HTTP/WebSocket endpoints and
`logging::websocket::spawn_controls`. See [the runner README](../../README.md)
for startup and the tested behavior. It bridges the bounded logger command queue
to the existing lifecycle handle and publishes actual state through the broker;
it does not replace the writer's private shutdown/control channel.

The test adapter resolves numeric IDs or aliases, snapshots selections per
session, treats omitted selection as all and explicit empty selection as none,
and rejects invalid selections before a new start. Browser disconnects trigger
an emergency session stop after two seconds, with reconnection available. This
uses `websocket::run_logging_test`; production `websocket::run` retains its
existing disconnect policy. Full production wiring, all pipeline publications
and the review checklist below remain independent of this test surface.

Reviewed references: `backend/websocket` and `origin/backend/websocket`, both at
commit `152ad49d`, on December 3, 2026. Check the types again if the branch changes
before the merge.

## 1. Agreed Behavior

- Logging starts once with the backend and keeps running throughout its lifetime.
- The service consumes events even when no session is recording.
- A session starts when the frontend enables the logger, using the variable
  selection for that session.
- Stopping a session drains its buffers and closes its files. The service remains
  available to start another session.
- Variables may change between sessions. A selection received while recording is
  saved for the next session.
- Backend shutdown must flush buffers and wait for the writer to finish.

**Service running** and **session recording** are separate states.
`logger/response = false` means no session is recording; the logging service may
still be running and consuming events.

## 2. Topics and Channels

| Topic | Direction | Payload | Meaning |
| --- | --- | --- | --- |
| `logger/enable` | Frontend → backend | `bool` | Request a session start or stop. |
| `logger/variables` | Frontend → backend | `Vec<String>` | Select variables for the next session. |
| `logger/response` | Backend → frontend | `bool` | Report the actual recording state. |

WebSocket combines both incoming requests into one bounded channel:

```rust
enum LoggerCommand {
    Enable(bool),
    Variables(Vec<String>),
}
```

In the reviewed branch, `Commands.logger` holds an
`Option<mpsc::Sender<LoggerCommand>>`. Logging must consume the corresponding
receiver. `LoggerCommand` and that field have `pub(crate)` visibility, so other
`station` modules can use them.

Responses are published through `BrokerClient::publish_logger(bool)`. This uses
the broker's shared input and its logger `watch` state; it is not another dedicated
command `mpsc` between logging and WebSocket. The frontend subscribes to
`logger/response` to receive the initial state and subsequent updates.

The planned connections are:

```text
event ── bounded mpsc<ToLogging> ───────────────────▶ writer
WebSocket ── bounded mpsc<LoggerCommand> ────────────▶ writer
backend ── independent stop/shutdown signal ────────▶ writer
writer ── watch<Status> ──▶ integration ──▶ broker ──▶ WebSocket/frontend
```

All recorded content, including orders, arrives from `event`. WebSocket supplies
the logger commands.

## 3. Changes to the Current Code

| Element | Current implementation | Planned change |
| --- | --- | --- |
| `writer.input` | `mpsc::Receiver<ToLogging>` | Keep the channel from `event`. |
| `writer.controls` | Internal `mpsc::UnboundedReceiver<Control>` | Replace it with the bounded `LoggerCommand` receiver. |
| `writer.updates` | `watch::Sender<Status>` | Keep the complete state for observers. |
| `Control::{Play, Stop, Shutdown}` | Internal requests with `oneshot` replies | Remove or adapt them when changing the control input; avoid a second queue forwarding the same commands. |
| `Logging::{play, stop, emergency_stop, shutdown}` | API built on that internal channel | Review its implementation and callers alongside the channel change. |
| Startup in `main` | Runs real logging with terminal controls on the load-test branch | Adapt the startup wiring for WebSocket and pass its command receiver. |

The logic that prepares, stops and closes sessions remains necessary. Changing
the channel does not mean removing those operations.

`LoggerCommand` includes neither `Shutdown` nor an emergency-stop request.
Those cases need an independent signal that remains usable when the frontend
queue is full and during synchronous `Drop`. The specific mechanism remains to
be chosen; do not introduce another unbounded channel by default.

## 4. Backend Startup

- [ ] Retain and share the complete `Arc<Adj>` and its `Arc<Index>`, consistent
  with networking. The current `main` moves `adj.pod_data` out of the ADJ.
- [ ] Supply the ADJ hash and the `logging_path`/`time_unit` configuration.
- [ ] Create `BackendRun` and `others/logger_settings.json` at startup. To reflect
  a startup time captured before loading the ADJ, capture that timestamp and use
  `BackendRun::new_at`.
- [ ] Create a single bounded `LoggerCommand` queue and connect both ends.
  Define its capacity in the startup configuration.
- [ ] Start the writer with the event receiver, command receiver, shutdown signal
  and observable state, without opening a recording session yet.
- [ ] Start the broker and state publication with `false`.
- [ ] Adapt the terminal runner without introducing two consumers for the same receiver.

## 5. Variable Selection and Session Start

In `testing-view`, `startLogging()` sends `logger/variables` first, followed by
`logger/enable = true`. These are separate messages, not an atomic request.
Both enter the same `mpsc` if WebSocket accepts the sends.

In `competition-view`, only `logger/enable = true` is sent. The frontend expects
all variables to be recorded when there is no explicit selection.

When receiving `Variables(...)`:

- Resolve the board and measurement through the ADJ and validate the selection.
- Prepare the `MeasurementKey { board: BoardId, measurement_id: AdjId }` entries.
- Retain the selection for the next start and its representation in
  `logger_settings.json`.
- Keep an already recording session's selection unchanged.

The frontend builds entries as `${boardName}/${m.id}`. Check the catalog it
actually consumes: the backend HTTP catalog distinguishes numeric `id` from
textual `alias`. Do not assume `"LCU/speed"` and `"LCU/3000"` are equivalent
without agreeing on and testing their resolution.

When receiving `Enable(true)`:

1. Take a snapshot of the validated selection for that session.
2. Discard the inactive backlog and establish the session's time origin.
3. Prepare directories, metadata and files for the selected variables.
4. Publish `Recording` and respond with `true` after successful preparation.

A repeated start while recording retains the existing session. A new start in
the same second as a previously stopped session replaces its directory, as
agreed, after the previous files have been closed.

## 6. Session Stop and Shutdown

When receiving `Enable(false)`, drain the session's pending input prefix, flush
buffers, close all session files and publish the final state. The stop must
finish even if events keep arriving.

Keep the event receiver open after a normal stop, session emergency stop,
saturation or write failure. `event` treats losing the logging consumer as fatal.
While the service remains alive, it must consume events without recording them
when inactive.

Coordinate backend shutdown in this order:

1. Stop producers and allow `event` to deliver pending data.
2. Let logging process its input and close the session files.
3. Wait for the writer and collect write or close errors.
4. Keep the broker available for final state publication while useful; then close
   the adapters and broker.

The independent signal allows shutdown requests even when the command queue is
full. Using it must not close the event input prematurely while `event` still
needs to deliver data. `Drop` retains a fallback exit path; explicit shutdown
must allow errors to be collected.

## 7. Responses and Errors

`updates` holds `Status`: phase, session, last stop and last error.
The integration observes that state and publishes the `logger/response` boolean.
The writer must keep draining data without waiting for frontend network I/O.

| Situation | Expected response |
| --- | --- |
| Service started without a session | `false`. |
| Session preparation completed | `true`. |
| Start rejected while inactive | `false`, retaining the error. |
| Stop completed | `false`. |
| Session stopped by an error or saturation | `false`, retaining the reason. |

Do not confirm a start before opening the files or a stop before attempting to
drain and close the buffers. During stopping, retain the previous state until
completion. Repeated `Enable` requests need a response even if the state does
not change, because the frontend waits for confirmation.

`logger/response` contains only a boolean: it cannot explain an error or confirm
which variables were accepted. Define how those details are reported through
the existing problem/message mechanisms.

The `watch` retains the latest state and may coalesce intermediate changes.
If every incident must be reported, do not rely solely on observing boolean
transitions. Also publish the current state when creating the observer to avoid
missing a startup change.

## 8. Cases Requiring an Explicit Decision

| Case | What needs to be resolved |
| --- | --- |
| `Variables` has never been received | Support competition-view's behavior: all variables; specify which boards this includes. |
| `Variables([])` | Decide whether this means no variables or all variables. Distinguish it from never receiving a selection. |
| Unknown or malformed variable | Define the response and avoid silently starting with an older selection. |
| Switching frontend between sessions | Prevent competition-view from unintentionally inheriting testing-view's filter. The current command does not identify its sender. |
| Two frontends send commands | Define the global scope of the selection and session; the shared channel does not guarantee that one client's `Variables` and `Enable` stay together. |
| Command queue fills up | WebSocket uses `try_send`: it logs rejection and keeps the socket open. Agree on reporting and preventing a start with an outdated selection if only one of the two messages is accepted. |
| Command channel closes | Decide whether to stop just the session or the service. Do not automatically equate this with a frontend disconnection. |
| Stop timestamp | `LoggerCommand` carries no timestamp. Define whether the cutoff is taken at WebSocket reception or when logging processes the command. |

### Frontend Disconnection

The WebSocket branch returns `FrontendDisconnected` when the last frontend is
lost, according to its heartbeat and reconnection policy. With the documented
three-second timeout, the last client's heartbeat expiration ends supervision
immediately; other closures allow a reconnection window. The timeout is
configurable.

Disconnection does not arrive as a `LoggerCommand`. The supervisor must connect
it to emergency stop and, when appropriate, backend shutdown. Confirm whether
logging stops when any frontend closes or when the last one is lost after that
window; the reviewed branch uses the latter policy to detect frontend loss.

If a session is tied to a specific client, the current contract needs additional
identity information.

### Data-Channel Saturation

The `event → logging` channel is separate from the command channel. Currently,
`event` waits with `send().await`, and the writer stops the session when it
observes a full input. A transient full condition can escape that check.

To guarantee “channel fills → stop logging and notify”, agree on detection at
the producer and signaling to the writer while keeping the receiver alive and
draining pending data. Avoid letting logging's wait unnecessarily block delivery
to pipeline. Distinguish this saturation from rejecting frontend commands.

## 9. Settled Contracts and Independent Pending Work

Orders arrive from `event` as `ToLogging::OrderSent`. The CSV columns are
`instant,from,to,id,name,parameters,timestamp`. Its `at` supplies `instant` and
`timestamp`. `Index::packet(order.id)` supplies the order `name` and parameter
metadata. `parameters` is directly a JSON array:
`[{"id":4000,"alias":"enabled_command","value":true}]`. Each object has only
measurement `id`, `alias` and confirmed `value`; order ID/name are not repeated
inside it. An order without parameters uses `[]`. `from` is `backend`; `to` is
the board's name or `all` for the reserved fault broadcast, whose name is `Fault`.

This is already implemented in logging and tested with the event router.
Do not require the original frontend JSON or frontend reception time again.

Protection CSVs record the resolved ADJ definition's `Protection.time`: `0`
for a zero duration, otherwise a duration with units such as `500ms`. This is
a property of the protection; logging does not calculate an accumulation or
require a new field in `ProtectionPacket`. Nonzero durations follow the HTTP
catalog's precision-preserving `ms`/`us`/`ns` formatting rule.

Elapsed `instant` uses the event's `Notification.at` or `OrderSent.at` minus
the session's startup time, converted to `time_unit`. Both use `SystemTime`.
Calendar-clock adjustments can affect the result; this is an accepted
limitation. Unused monotonic session helpers have been removed, and the
WebSocket merge does not need to add monotonic timestamps to `event`.

The JSONL trace and validator output in `others/` remain pending independently
of the WebSocket merge.

## 10. Implementation Checks

- [ ] Startup without a session: service alive, state `false`, no session CSVs.
- [ ] `Variables` followed by `Enable(true)`: correct selection and metadata.
- [ ] Start without a selection, with an empty selection and with an invalid
  selection: agreed behavior.
- [ ] Selection changes while recording: affect only the next session.
- [ ] Repeated starts and stops: no accidental truncation, and a response is sent.
- [ ] Stop with pending data and active producers: finite drain and flush.
- [ ] New session after stop: no old events or files for unselected variables.
- [ ] Full command queue: observable rejection and consistent selection.
- [ ] Saturation or write failure: session stopped, state `false`, reason retained
  and event input still available.
- [ ] Disconnection, reconnection and multiple frontends: agreed policy.
- [ ] Backend shutdown with a full command queue: independent signal, pending data
  processed and writer finished.
- [ ] Slow or closed broker: the writer does not wait for the frontend.
- [ ] Confirmed orders: name column, parameters array in one cell, and timing from `OrderSent.at`.
- [ ] Update tests, README examples and callers of the previous API.

Integration is complete when the backend uses the real service and these paths
have been tested together. Having the types in both branches does not replace
connecting them at startup.
