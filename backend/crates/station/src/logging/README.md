# Station Logging

This module manages backend logging sessions: what is recorded, when a session
starts and ends, how its files are organized, and when buffers are flushed.
Write operations use
[software_core::logger](../../../core/src/logger/README.md).

The agreed WebSocket wiring and remaining integration work are collected in
[WEBSOCKET_INTEGRATION.md](WEBSOCKET_INTEGRATION.md).

## Current Status

The module uses the native `event` and `core::net` types now present in this
checkout. Application startup and frontend integration remain pending.

The input contract is `tokio::sync::mpsc::Receiver<event::ToLogging>`. The
application passes the `Arc<PodData>` and `Arc<protocol::Index>` that `net` and
`event` already share to `Logging`.
The CSV writers consume decoded `model` packets and borrow their metadata from
these shared definitions; callers no longer assemble `DataRecord`,
`ProtectionRecord`, `MessageRecord` or `OrderRecord` DTOs.

Production code and logging tests compile against those modules directly.
Tests build native ADJ definitions and send decoded packets through the real
`ToLogging` channel; no duplicate event contracts or temporary stubs are used.

Session preparation and the buffer lifecycle are retained. The writer now
consumes event's existing bounded channel directly, with no second data queue
or forwarding task. The application's channel for `play`, `stop` and
`emergency_stop` is still to be defined. Startup integration, trace setup and
the validator remain pending.

### Input and Shared ADJ

`event` creates the inter-module queue and passes its receiver to logging:

```text
event -> mpsc<ToLogging> -> writer thread -> logger -> CSV
                                ^
                            ADJ / Index
```

`service.rs` is a small lifecycle facade. The writer owns session state and all
CSV handles. A separate internal channel carries lifecycle requests, so controls
do not need a free slot in the data channel. `status.rs` exposes snapshots and
notifications through a Tokio watch channel. There is no manual `record` or
capture API: the writer uses the reception timestamp carried by each event.
The application's future control-channel contract remains separate from these
internal controls.

`ToLogging` has these variants in the reviewed branch:

- `Received(Arc<Notification>)`: carries `board: BoardId`, `at: SystemTime`
  and a connection event or a decoded `Packet`.
- `OrderSent { at, board, order }`: confirms that an order was written to TCP.
  Logging uses `at` for both elapsed and calendar time and stores the packet
  with its ADJ name in a CSV column and its resolved parameters as a JSON array.

`Catalog` keeps the supplied ADJ and protocol index shared. It builds a small
measurement locator once, using `(BoardId, AdjId)` as keys. It resolves:

- Board names from `PodData`.
- Positional data values through the packet's ADJ measurement definitions.
- Measurement aliases for CSV filenames, while filters and file maps use IDs.
- Protection severity, kind, thresholds and associated measurement from ADJ.
- Message severity through the supplied `protocol::Index`; message origin and
  text are borrowed directly from `MessagePacket`.

The supplied ADJ and Index must describe the same checkout used by networking.
Unknown IDs, board/packet mismatches and invalid data value counts are rejected
before writing CSV rows. Connection notifications are consumed without a CSV
row; they do not define a session-control protocol.

### Available Internal API

`Config` represents `[logging]`, defaulting to `time_unit = "us"` and
`logging_path = "."`. Supported units are `ns`, `us`, `ms` and `s`.

`BackendRun::new(config, adj_commit_hash)` creates the run directory and writes
`others/logger_settings.json`. `new_at` accepts an earlier startup timestamp.
Dates use `Europe/Madrid`, including daylight-saving rules. A colliding backend
run directory is an error; a colliding session directory is replaced.

`Logging::new(run, pod_data, index, receiver, notices, options)` starts the
writer thread and moves event's receiver into it. `notices` is a clone of
event's ② sender (`Channels::notices`), used to report write errors.
Share the service through `Arc<Logging>`.

The writer keeps consuming events while inactive, so stopping a session does
not close event's receiver. Input channel closure flushes the active session
and ends the worker. `shutdown()` also closes input and joins the worker.

`SessionSelection` contains `MeasurementKey { board: BoardId, measurement_id:
AdjId }`, connected board IDs, and the original selection JSON. Its control
payload is pending. Selection validation resolves names and aliases through
ADJ before any existing session directory is replaced.

The existing internal methods remain available: `play`, `stop`,
`emergency_stop`, `shutdown`, `status` and `subscribe`. They have not been
connected to a new frontend control channel.

### Example of the Data-Channel Wiring

This example does not start a session: session control will be specified later.
The consumer can already run and drain notifications while inactive.

```rust
use std::sync::Arc;
use software_core::{model::PodData, protocol::Index};
use station::{
    event::{Notice, ToLogging},
    logging::{BackendRun, Error, Logging, WriterOptions},
};
use tokio::sync::mpsc;

fn start_logging_consumer(
    run: BackendRun,
    pod_data: Arc<PodData>,
    index: Arc<Index>,
    receiver: mpsc::Receiver<ToLogging>,
    notices: mpsc::Sender<Notice>,
) -> Result<Arc<Logging>, Error> {
    Ok(Arc::new(Logging::new(
        run, pod_data, index, receiver, notices, WriterOptions::default(),
    )?))
}
```

### Contract Follow-ups

These are deliberately not filled in with reconstructed or guessed data:

- **Controls:** the session-control channel and multi-frontend disconnect rule
  remain pending.

## Module Diagnostics

Logging emits structured `tracing` events at three levels:

| Level | Events |
| --- | --- |
| `INFO` | Writer ready, session started after opening files, session stopped after draining and attempting every file close, and service closed. |
| `WARN` | Rejected configuration or selection, discarded invalid input, and a write-error notice that could not be queued on ②. |
| `ERROR` | Writer startup/runtime failure, session creation failure, file write/flush/close failure, exhausted session IDs, or unexpected writer exit. |

Events include session IDs, directories, stop reasons and full error chains
where applicable. Identical
file failures are reported once per session; the final stop event summarizes
the reason and error count without repeating their causes. A closed service
event includes whether the retained status contains an error; closure alone
does not imply that recording succeeded.

Repeated play/stop calls with no state change do not emit lifecycle events.
Successful measurements, orders, protections and messages do not each emit a
diagnostic event, and periodic successful flushes remain silent. The module
does not emit `DEBUG` or `TRACE` events.

The application owns the subscriber and its filter. For example,
`RUST_LOG=station::logging=info` enables these module events with an
`EnvFilter` subscriber. The module neither installs a subscriber nor writes
the pending `others/` JSONL trace itself.

## File Structure for a Backend Run

Each backend startup creates a directory named after its start date and time,
using the `YYYY-MM-DDTHH-MM-SS` format. It contains `others/` and the directories
for the logging sessions started during that run.

Each session is created when **Start logger** is pressed in the frontend. Its
directory uses the same format, but with the session's start date and time.

```text
<logging_path>/logger/
└── 2026-11-27T15-30-00/                 # Backend startup
    ├── others/
    │   ├── <adj-validator-output>.txt
    │   ├── logger_settings.json
    │   └── <trace>.jsonl
    ├── 2026-11-27T15-31-05/             # First session
    │   ├── logger_settings.json
    │   ├── data/
    │   │   └── <board_name>/
    │   │       ├── <measurement_alias_1>.csv
    │   │       └── <measurement_alias_2>.csv
    │   ├── protections/
    │   │   └── <board_name>.csv
    │   ├── order/
    │   │   └── order.csv
    │   └── messages/
    │       └── messages.csv
    └── 2026-11-27T15-35-20/             # Another session in the same run
        └── ...
```

Names inside `<...>` are placeholders, not final filenames. The exact names
of the validator TXT file and the trace JSONL file are still pending.

Relative and empty `logging_path` values are resolved against the backend's
working directory, matching the old backend's behavior.

If a new session has the same name as an existing one, the agreed behavior is
to overwrite it. Replacement must avoid mixing old files with the new session's
selection. A collision can occur when starting, stopping, and starting again
within the same second. Another `play()` while a session is active returns
the existing session unchanged, preventing a double click from truncating it.

## Metadata: logger_settings.json

The name uses an **underscore**, both in `others/` and in each session, to
match the file expected by the frontend viewer.

### Backend Run Settings

`others/logger_settings.json` initially contains:

```json
{
  "logger_version": "2",
  "adj_commit_hash": "<hash of the ADJ in use>",
  "time_unit": "us",
  "date": "2026-11-27T15-30-00"
}
```

| Field | Meaning |
| --- | --- |
| `logger_version` | Version of the recording format, always `"2"` for this logger (`LOGGER_VERSION`), so a reader can tell its files from older ones. |
| `adj_commit_hash` | Commit hash of the ADJ used by the backend. |
| `time_unit` | Unit used for the instants recorded in the CSV files. |
| `date` | Startup date and time, exactly matching the parent directory name. |

This structure may be extended in the future.

### Session Settings

Each session keeps its own copy of the settings, with these changes:

- `date` becomes that session's start date and time, matching its directory
  name.
- `selected_variables` is added to represent the variables selected for
  recording during that session. Its exact JSON schema is still pending.

The selection may change between sessions. Only selected variables are
recorded, and only files corresponding to that selection are created;
no CSV files are created for unselected measurements.

Metadata is written using `logger::write_json`.

## Record Timing

### instant

`instant` is an **integer** representing the elapsed time since the logging
session started. It is neither a Unix timestamp nor the time since backend
startup.

The counter starts at zero when each session begins, again for every
session of the same backend run. This does not require the first row to
contain zero: if the first measurement arrives 35 ms after the session
started, its `instant` will be `35` with `time_unit = "ms"`, or `35000` with
`"us"`, however long the backend had been running.

The session stores its startup time as `SystemTime`. The writer subtracts that
origin from the upstream `Notification::at` or `OrderSent::at`, then converts
the duration to `time_unit`. Queue delays are not added to `instant`. An event
whose `at` precedes the session origin is discarded instead of receiving a
fabricated zero.

Using the machine's calendar clock is intentional: changing that clock during
a session may make elapsed instants jump. No additional monotonic clock or
timestamp field is required by this contract. The board's `ShortTimestamp`
is separate from the backend reception time used for `instant`.

The units verified in the frontend are:

| time_unit | Unit |
| --- | --- |
| `ns` | Nanoseconds |
| `us` | Microseconds |
| `ms` | Milliseconds |
| `s` | Seconds |

### Order Timestamp

In addition to `instant`, orders include a calendar date and time in the
`YYYY-MM-DDTHH-MM-SS` format, followed by the `Europe/Madrid` UTC offset
applicable to that date:

```text
2026-07-15T15-30-05+02:00   # CEST, summer
2026-11-27T15-30-05+01:00   # CET, winter
```

The offset is not always `+02:00`. This additional information has been agreed
for the orders' `timestamp` column; directory names retain the
`YYYY-MM-DDTHH-MM-SS` format.

## CSV Format

**No CSV file has a header.** The column lists in this document describe the
field order and must not be written as the first row.

Text fields, including order JSON and message text, must use the CSV escaping
provided by `logger::Row::text`. This correctly preserves commas, quotation
marks, and line breaks within a field. Rows must not be built by manually
joining fields with commas.

### Measurements: data/

A directory is created for each board with a selected measurement, using its
name. It contains one CSV per selected measurement, named after its ADJ
`alias` (selection and lookups use the numeric ID; only the filename uses the
alias):

```text
data/<board_name>/<measurement_alias>.csv
```

Columns, in order:

```text
instant,from,to,value
```

| Field | Content |
| --- | --- |
| `instant` | Time since the session started, in `time_unit`. |
| `from` | Name of the source board. |
| `to` | `backend` or the name of another destination board. |
| `value` | Measurement value. |

### Orders: order/order.csv

There is a single `order.csv` file inside `order/`.

Columns, in order:

```text
instant,from,to,id,name,parameters,timestamp
```

| Field | Content |
| --- | --- |
| `instant` | Time since the session started, in `time_unit`. |
| `from` | `backend`. |
| `to` | ADJ board name, or `all` when `OrderSent.board` is `None`. |
| `id` | Order ID. |
| `name` | Order name from the ADJ. |
| `parameters` | Compact JSON array of objects containing only measurement `id`, `alias` and confirmed `value`, in ADJ parameter order. |
| `timestamp` | TCP confirmation date and time from `OrderSent.at`, using the format and offset described above. |

Orders are recorded from `event::ToLogging::OrderSent` while a session is
active. Its `at` supplies both the elapsed `instant` and calendar `timestamp`.
Only confirmed sends are recorded; incoming network `Packet::Order` events
produce no order row. Logger controls arrive separately from WebSocket.

The `parameters` cell is directly a JSON array, for example:

```json
[{"id":3032,"alias":"duty_command","value":75}]
```

Names and parameter definitions are resolved with `Index::packet(order.id)`;
parameter values are paired positionally with `PacketType::Order` fields.
The order ID and name appear only in their CSV columns. Each parameter's `id`
is its measurement ID, not the order ID. The array has no enclosing object,
repeated order metadata or `type` field. Orders without parameters use `[]`.

This seven-column layout replaces the previous six-column layout with a
`payload` object. Readers must handle the new `name` and `parameters` columns;
existing recordings are not rewritten.

Unknown orders, wrong packet kinds, mismatched destinations, incorrect
parameter counts and non-finite numbers (NaN, ±infinity, which JSON cannot
represent) are discarded with a warning before writing; the session keeps
recording. The reserved
broadcast fault (ID 0, destination `all`) requires no Index entry and is recorded
with `name` equal to `Fault` and `parameters` equal to `[]`; it must have no values.

Values retain their packet order and use JSON numbers, booleans and strings
for model `Number`, `Bool` and `Enum` values. JSON escapes embedded newlines;
`logger::Row::text` then escapes the JSON array and the order name for CSV.
There is no separate JSONL file or extra newline within the JSON array cell.

### Protections: protections/

One file is created per connected board:

```text
protections/<board_name>.csv
```

Columns, in order:

```text
instant,from,to,protection_id,severity,protection_type,threshold_1,threshold_2,measurement_id,value,time
```

| Field | Content |
| --- | --- |
| `instant` | Time since the session started, in `time_unit`. |
| `from` | Event source. |
| `to` | Event destination. |
| `protection_id` | ID of the triggered protection. |
| `severity` | Severity level. |
| `protection_type` | Protection type. |
| `threshold_1` | First trigger value or threshold of the protection. |
| `threshold_2` | Second threshold for `range` protections; empty for other types. |
| `measurement_id` | ID of the associated measurement. |
| `value` | Measurement value that triggered the protection. |
| `time` | The resolved ADJ definition's `Protection.time`, formatted as duration and unit; `0` when the duration is zero. |

Both threshold fields are always present, even when the second one is empty.
The thresholds and the value that triggered the event are separate fields.

The time-accumulation field is a property of the protection definition resolved
from the received compound ID. Logging records it without measuring an elapsed
accumulation or changing the packet protocol. It is independent of the session
clock, `time_unit` and the packet's time-of-day timestamp. A duration can
accompany any protection kind, such as `above` or `range`.

Nonzero durations follow the HTTP catalog's formatting rule without losing
precision: use `ms` for multiples of a millisecond, otherwise `us` for multiples
of a microsecond, otherwise `ns`. For example, 500 ms becomes `500ms`, one second
becomes `1000ms`, and 1500 microseconds becomes `1500us`. Zero is written as `0`.

### Messages: messages/messages.csv

There is a single `messages.csv` file inside `messages/`.

The agreed columns, in order, are:

```text
instant,from,to,board,source,severity,message
```

| Field | Content |
| --- | --- |
| `instant` | Time since the session started, in `time_unit`. |
| `from` | Event source. |
| `to` | Event destination. |
| `board` | Name of the board that emitted the message. |
| `source` | The `origin` field of the message received over TCP. |
| `severity` | Message severity. |
| `message` | Text of the received message. |

File and line are kept together in `source` when the message contains that
information. The received `origin` is preserved without moving the line to
another column or reconstructing its format.

## Frontend Control and Shutdown

The internal functions are `play()`, `stop()`, and `emergency_stop()`.
`serve_commands` connects them to the frontend: it consumes websocket's
`LoggerCommand` queue and answers on `logger/response` through the broker.

- `logger/variables` replaces the selection for the next start, as
  `"<board>/<measurement alias>"` entries (what testing-view sends). A session
  that is already recording keeps its own. Unknown entries are skipped with a
  warning.
- Until a selection arrives, a start records every data measurement of every
  board: competition-view only sends `logger/enable`. An empty list records no
  measurement files.
- Every `logger/enable` is answered with the actual recording state, even
  when nothing changes, because the frontend waits for the answer. A session
  that ends on its own is answered with `false` too.
- Protection files are prepared for every board, whatever the selection.

The task holds a broker client, so it ends when the writer closes; the broker
can then stop.

### play()

Prepares a new session's directory, settings, variable selection, and files.
Discards the finite inactive backlog, establishes the time origin and starts
writing records once the session is ready. Events with older reception times
are ignored even if they arrive later.

The states are:

```text
Inactive -> Starting -> Recording -> Stopping -> Inactive
```

### stop()

Stops the session in this order:

1. Captures the stop request's reception-time cutoff.
2. Processes the finite number of ready events observed when handling the
   control, excluding events timestamped after that cutoff.
3. Flushes the buffers and closes the session files.
4. Returns the stop result to the frontend.

Pending events from one session must not be written into another.
The `others/` directory belongs to the backend run and is preserved between
sessions.

The writer serializes control calls and gives them priority over data.
Cancelling a control future does not cancel a queued transition or its drain.
Controls use their own channel and remain usable when data capacity is
exhausted. The stop drain has a fixed size, so producers cannot extend it
indefinitely. The input receiver stays open and resumes consuming without
recording. Sends that have not yet queued a ready event at the stop boundary
are outside that drain.

### emergency_stop()

Used when the backend shuts down and also when the frontend closes or
disconnects. It reuses the session stop logic and waits for its buffers to be
flushed and its files to be closed before completing the controlled shutdown.

If the backend remains running after the frontend disconnects, starting
another session later must be possible. The trace belongs to the backend and
may remain active; its final flush takes place during backend shutdown.

Backend shutdown should finish with `shutdown().await` to join the writer.
The application must separately flush its trace when that integration exists.
`Drop` provides a synchronous fallback drain and join, while explicit controls
are required to receive write errors.

When multiple frontends are connected, it remains undecided whether a
session stops when any frontend disconnects or only when the frontend that
started it disconnects.

## Efficient Writing

The service uses a dedicated thread for synchronous
`software_core::logger` writes, separate from asynchronous network tasks:

```text
Event reception
        |
        v
Attach reception timestamp
        |
        v
Event's existing bounded mpsc channel
        |
        v
Writer thread and format components
        |
        v
software_core::logger
        |
        v
Buffered files
```

The writer owns the files. It keeps them open throughout the session
and reuses the buffers already provided by `logger`, avoiding opening, writing,
and closing a file for every record.

Buffers are flushed periodically and when a per-file byte threshold is reached,
using `bytes_since_flush()`. After each row, only the affected file is checked;
periodic flushing visits dirty files. A private Tokio runtime on the writer
thread waits for events, controls and flush deadlines. When inactive, it drains
events without writing them. Stopping explicitly closes every file and reports
errors.

`WriterOptions` configures these initial defaults:

| Option | Default |
| --- | --- |
| `flush_interval` | 250 ms |
| `flush_bytes` | 64 KiB per file |

Both limits must be positive. Data capacity belongs to event's
`EventConfig::logging_queue`; logging does not configure another queue.
Control commands do not consume data capacity. CSV row buffers are reused.
Unsigned integer fields preserve the
session clock's `u128` values without narrowing or converting to floating point.

### A Full Input Queue

A full data channel is ordinary backpressure: `event` waits for a free slot,
and the writer keeps recording. The session is not stopped and nothing is
dropped; the telemetry copy that `event` drops when the frontend falls behind
is pipeline's, never logging's.

### Write Errors

A write or flush error stops recording. The writer attempts the ready
input prefix and closes every file, including healthy files after another
file fails. The stop report contains the errors and uses `StopReason::WriteError`;
`stop`, `emergency_stop` and `shutdown` return an error instead of reporting a
successful drain. Failed files cannot be assumed to contain all accepted data.

The operator is told: the writer sends a `Warning` notice ("recording stopped,
its files may be incomplete: <first error>") on `event`'s notices queue (②),
which the frontend shows as a message from the backend. The backend keeps
running and a new session can be started. The notice is sent with `try_send`,
never awaited: `event`'s router may be waiting for room in logging's input at
that moment, and waiting on ② would then block both. If ② is full or closed,
the writer traces a warning; the error itself is already traced.

## Files in others/

`others/` contains three files for the entire backend run:

| File | Content | Design status |
| --- | --- | --- |
| Validator TXT | Output of `adj-validator`. | Name and method of obtaining the output pending. |
| `logger_settings.json` | Backend startup metadata. | Initial fields defined. |
| Trace JSONL | Backend trace, with one JSON object per line. | Name, levels/filters, and integration pending. |

The old backend was investigated: it runs the Python script included in the
ADJ repository with `--no-color`, captures stdout and stderr together, attempts
to save the output, and then checks the process result. That implementation
serves as a reference, but **running the validator and obtaining its output
were left undecided**. This flow has not been implemented in the new backend.

## Responsibilities of Module Files

| File | Responsibility |
| --- | --- |
| `../logging.rs` | Public API exports. |
| `catalog.rs` | Shared ADJ/Index lookups and measurement locators. |
| `commands.rs` | Frontend logger commands (`logger/variables`, `logger/enable`) applied to sessions, answered on `logger/response`. |
| `service.rs` | Small public facade for construction, lifecycle controls and status access. |
| `control.rs` | Private writer lifecycle requests and acknowledgements. |
| `status.rs` | Public lifecycle snapshots, stop reports and notifications. |
| `session.rs` | Selection, identity, paths and clocks of each session; writer stamps are private. |
| `settings.rs` | Backend run and session metadata. |
| `writer.rs` | Event consumer, session state, CSV ownership, flushing, and shutdown. |
| `output.rs` | Shared value formatting and flush/close error handling. |
| `data.rs` | Measurement files by board and variable. |
| `protections.rs` | Protection files by board. |
| `order.rs` | Order recording in a single CSV. |
| `messages.rs` | Message recording in a single CSV. |
| `error.rs` | Configuration, session, control, and write errors. |

`station::logging` knows about the ADJ, boards, selections, and sessions.
`software_core::logger` provides CSV, text, and JSON writing, field escaping,
buffers, and explicit flush and close operations.

## Pending Decisions

- Names of the validator TXT file and trace JSONL file.
- Running `adj-validator` and obtaining its output.
- Trace levels and filters, and their connection to the JSONL file.
- Exact schema of `selected_variables` in JSON and the session-control channel.
- Disconnection stop rule when multiple frontends are connected.
- Frontend notification format and integration through the application modules.
- Wiring `WriterOptions` into application configuration if these defaults need UI controls.

## Verification

Run the logging tests with `cargo test -p station --lib logging --offline`, or
the whole station suite with `cargo test -p station --offline`. The HTTP
WebSocket tests in the full suite need permission to open local sockets.

`test_support.rs` supplies shared native ADJ, Index and packet fixtures.
Service tests cover variable selection, restarts, old reception timestamps,
buffer flushing, concurrent producers, write failures, cancelled control
replies, fallback drop and input closure. An integration scenario connects
`event::channels` and the real event router to `Logging`, stops and restarts
sessions, then checks the persisted CSVs and orderly shutdown.

Writer tests check headerless CSVs, escaping, protection metadata and duration
precision, event-supplied reception times, serialized OrderPacket values and timezone offsets,
large integer instants and failed closes.
Order tests also cover event routing, confirmation timestamps, broadcast
destinations and rejected non-finite numbers. Connecting the real logging
service to application startup remains pending.

`rustfmt` and `git diff --check` validate formatting and whitespace.
