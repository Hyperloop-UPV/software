# Station Logging

This module manages backend logging sessions: what is recorded, when a session
starts and ends, how its files are organized, and when buffers are flushed.
Write operations use
[software_core::logger](../../../core/src/logger/README.md).

## Current Status

The module currently consists of a scaffold with documented responsibilities.
It is declared in `main.rs`, and `station` enables the `logger` feature of
`software-core`.

The logging service, control functions, writer, event formats, and integration
with the frontend and backend startup are not implemented yet. The following
sections describe the agreed requirements and planned design, rather than
features that are already operational.

## File Structure for a Backend Run

Each backend startup creates a directory named after its start date and time,
using the `YYYY-MM-DDTHH-MM-SS` format. It contains `others/` and the directories
for the logging sessions started during that run.

Each session is created when **Start logger** is pressed in the frontend. Its
directory uses the same format, but with the session's start date and time.

```text
<logs_root>/
└── 2026-11-27T15-30-00/                 # Backend startup
    ├── others/
    │   ├── <adj-validator-output>.txt
    │   ├── logger_settings.json
    │   └── <trace>.jsonl
    ├── 2026-11-27T15-31-05/             # First session
    │   ├── logger_settings.json
    │   ├── data/
    │   │   └── <board_name>/
    │   │       ├── <measurement_id_1>.csv
    │   │       └── <measurement_id_2>.csv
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

If a new session has the same name as an existing one, the agreed behavior is
to overwrite it. Replacement must avoid mixing old files with the new session's
selection. A collision can occur when starting, stopping, and starting again
within the same second. Handling another `play()` while a session is active
remains undecided; ignoring it has been proposed to prevent a double click
from truncating an ongoing session.

## Metadata: logger_settings.json

The name uses an **underscore**, both in `others/` and in each session, to
match the file expected by the frontend viewer.

### Backend Run Settings

`others/logger_settings.json` initially contains:

```json
{
  "adj_commit_hash": "<hash of the ADJ in use>",
  "time_unit": "us",
  "date": "2026-11-27T15-30-00"
}
```

| Field | Meaning |
| --- | --- |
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

Metadata will be written using `logger::write_json` or `logger::JsonDocument`.

## Record Timing

### instant

`instant` is an **integer** representing the elapsed time since the logging
session started. It is neither a Unix timestamp nor the time since backend
startup.

The counter starts at zero when each session begins. This does not require
the first row to contain zero: if the first measurement arrives 35 ms after
startup, its `instant` will be `35` with `time_unit = "ms"`, or `35000` with
`"us"`.

A monotonic clock (`std::time::Instant`) is planned as the session's time
origin. The instant must be captured when the event is received, before
queuing it, so that writing delays do not change the recorded time.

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

A directory is created for each connected board, using its name. It contains
one CSV per selected measurement, named after its string ID:

```text
data/<board_name>/<measurement_id>.csv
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
instant,from,to,id,payload,timestamp
```

| Field | Content |
| --- | --- |
| `instant` | Time since the session started, in `time_unit`. |
| `from` | Order source. |
| `to` | Order destination. |
| `id` | Order ID. |
| `payload` | JSON received from the frontend over WebSocket, preserved as text. |
| `timestamp` | Order date and time, using the format and offset described above. |

An order is recorded **when it is received from the frontend**. Recording does
not wait for it to be sent to the board or for execution confirmation. Its
times are captured at that point of reception.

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
| `time` | Timing result sent by the board for `timeacumulation`, as a string containing time and units; `0` for other types. |

Both threshold fields are always present, even when the second one is empty.
The thresholds and the value that triggered the event are separate fields.

The `timeacumulation` data comes from the board. It is not calculated from the
session clock or `time_unit`; its extraction remains to be specified when
integrating the received packet with recording.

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

The planned functions are `play()`, `stop()`, and `emergency_stop()`. Their
signatures are not implemented yet, and no WebSocket control protocol has
been defined.

### play()

Prepares a new session's directory, settings, variable selection, and files.
Establishes the time origin and starts accepting records once the session
is ready.

The planned states are:

```text
Inactive -> Starting -> Recording -> Stopping -> Inactive
```

### stop()

Stops the session in this order:

1. Stops accepting new records for that session.
2. Processes all events already accepted into the queue.
3. Flushes the buffers and closes the session files.
4. Returns the stop result to the frontend.

Pending events from one session must not be written into another.
The `others/` directory belongs to the backend run and is preserved between
sessions.

### emergency_stop()

Used when the backend shuts down and also when the frontend closes or
disconnects. It reuses the session stop logic and waits for its buffers to be
flushed and its files to be closed before completing the controlled shutdown.

If the backend remains running after the frontend disconnects, starting
another session later must be possible. The trace belongs to the backend and
may remain active; its final flush takes place during backend shutdown.

When multiple frontends are connected, it remains undecided whether a
session stops when any frontend disconnects or only when the frontend that
started it disconnects.

## Efficient Writing

The planned design uses a dedicated thread for synchronous
`software_core::logger` writes, separate from asynchronous network tasks:

```text
Event reception
        |
        v
Capture instant and associate with session
        |
        v
Queue with limited capacity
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

The writer will own the files. It will keep them open throughout the session
and reuse the buffers already provided by `logger`, avoiding opening, writing,
and closing a file for every record.

Buffers are planned to be flushed periodically and when a byte threshold is
reached, using `bytes_since_flush()`. Exact capacities and intervals will be
chosen during implementation. Stopping must explicitly call
`flush()`/`close()` and report errors, rather than relying solely on `Drop`.

### Queue Saturation

If records arrive faster than they can be written for long enough to fill
the queue, the agreed behavior is to **stop logging and notify the frontend**:

1. Stop accepting new records.
2. Write records that have already been accepted.
3. Flush and close the session files.
4. Indicate that the session ended because of saturation.

The backend continues running. Records must not keep being silently dropped
while the session is presented as active.

A write error must be reported and cannot be treated as a successful stop.
The exact policy for disk failures and frontend status messages remains
undecided.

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

| File | Planned responsibility |
| --- | --- |
| `../logging.rs` | Logging service, coordination, and control API. |
| `session.rs` | Identity, paths, clock, and state of each session. |
| `settings.rs` | Backend run and session metadata. |
| `event.rs` | Typed events with their instant and target session. |
| `writer.rs` | Bounded queue, writer thread, flushing, and orderly shutdown. |
| `data.rs` | Measurement files by board and variable. |
| `protections.rs` | Protection files by board. |
| `order.rs` | Order recording in a single CSV. |
| `messages.rs` | Message recording in a single CSV. |
| `error.rs` | Configuration, session, queue, and write errors. |

`station::logging` knows about the ADJ, boards, selections, and sessions.
`software_core::logger` provides CSV, text, and JSON writing, field escaping,
buffers, and explicit flush and close operations.

## Pending Decisions

- Names of the validator TXT file and trace JSONL file.
- Running `adj-validator` and obtaining its output.
- Trace levels and filters, and their connection to the JSONL file.
- Exact schema of `selected_variables` in JSON and frontend control.
- Final position of the text column in `messages.csv`.
- Behavior of repeated `play()` calls during an active session.
- Disconnection stop rule when multiple frontends are connected.
- Write error policy and frontend notification format.
- Queue/buffer capacities, flush intervals, and configuration parameters.
