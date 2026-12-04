# Station: terminal logging load runner

This branch runs the real `UDP/TCP → event → logging → CSV` path for load tests
with Chimera. It starts the logging service immediately, without a recording
session, and controls sessions and outgoing orders from the terminal. TCP
connects to the boards; HTTP/WebSocket is optional through `--web-bind`. The pipeline receiver is
drained with a data-event counter and no per-packet telemetry console output.

## Run with a local ADJ

Build and run in release mode for performance measurements:

```sh
cargo run -p station --release -- \
  --adj-dir /path/to/adj-v3 \
  --log-dir ./load-test-logs \
  --bind 127.0.0.9:50400 \
  --logging-queue 8192 \
  --time-unit us
```

`--adj-dir` loads the supplied ADJ without downloading, switching or modifying
its repository. Its HEAD hash is used when available; otherwise metadata uses
`local-unversioned`. Record the actual ADJ revision and any local changes when
comparing runs.
La librería ([`lib.rs`](src/lib.rs)) expone los módulos [HTTP](src/http/README.md)
y [WebSocket](src/websocket/README.md) como `station::http` y
`station::websocket`.

## Ejecutar la demo

```sh
cargo run -p station -- "Hyperloop UPV"
```

El binario ([`main.rs`](src/main.rs)) ejecuta la [demo de saludo](../../readme-demo.md).
El arranque del backend y la carga de la configuración quedan pendientes.

Chimera can use ADJv2, but the backend requires the equivalent ADJv3. They must
agree on data packet IDs, field order, numeric widths, boolean/enum encoding,
byte order and the destination address/UDP port. A v2 directory cannot be passed
directly to the v3 loader. Test a few known values before increasing the rate.

Without `--adj-dir`, the previous download/cache behavior remains: load the
`adjv3-software` branch through `software_core::git`. Prefer local mode for
repeatable measurements.

## Browser controls for logging tests

Start Chimera with the equivalent ADJv2, then start this runner with the ADJv3
checkout and an HTTP bind address:

```sh
STATION_TCP_BOARDS=VCU,LCU,PCU,HVBMS cargo run -p station --release -- \
  --adj-dir /home/pau/Escritorio/hyperloop/adj \
  --log-dir ./load-test-logs \
  --web-bind 127.0.0.1:4000
```

Open <http://127.0.0.1:4000/logging-test> and click **Conectar**. No frontend
build, npm process or external assets are needed. The page loads the HTTP ADJ
catalogs and uses the existing `logger/variables`, `logger/enable`,
`logger/response`, `order/send` and `backend/message` topics. Its controls are
intentionally limited to recording and sending orders; telemetry charts are
not part of this test.

Select variables, start, send orders, wait for their `ORDER SENT` feedback,
then stop. `logger/response=true` is published after session files are ready;
`false` follows the completed stop/flush. The activity panel shows the session
directory. Read the resulting CSVs there. Order success means a complete local
TCP write, not firmware execution; a disconnected board must produce a failure
and no order row.

Selection entries use `board/numeric-measurement-id`; the adapter also accepts
`board/alias`, rejects unknown or ambiguous identifiers, and deduplicates entries.
Only telemetry fields are selectable. No selection command means all telemetry;
an explicit empty list means no telemetry CSV files. Orders, messages and
protections remain eligible. Changing variables during recording applies to the
next session. An invalid selection blocks the next start until corrected, rather
than silently recording everything. Metadata stores canonical `board/id` entries.

The page sends a heartbeat every 250 ms. This test mode uses a two-second
heartbeat/disconnect deadline. Losing the last frontend after that grace stops
and flushes the session using `emergency_stop`, but keeps the backend and HTTP
listener running for reconnection. Closing one of several live pages does not
stop recording. Keep the page active during a test; browser timer suspension
can be treated as a lost frontend. This is a test policy: production
`websocket::run` retains its existing `FrontendDisconnected` behavior.

Terminal controls remain available. Ctrl+C, EOF or `3` shuts down the whole
runner, stops producers, drains event/logging, then closes the broker and sockets.
Do not mix terminal starts and browser selection changes when checking a
particular selection; terminal `start` retains its original all-variable behavior.
The page is not exposed unless `--web-bind` is supplied. Validator/trace output
in `others/` and the full production frontend/pipeline remain separate work.

The process test `websocket_controls_record_selection_orders_stop_and_disconnect`
uses real WebSocket, UDP and TCP connections and checks the written files,
selection snapshots, seven-column orders, stopped recording, emergency flush,
empty selection, reconnection and shutdown.

## Terminal commands

Press Enter after each command:

| Command | Action |
| --- | --- |
| `1` or `start` | Start a session recording every data measurement declared in the ADJ. |
| `2` or `stop` | Drain the ready session input, flush buffers and close the files; UDP/TCP reception continues. |
| `3`, `exit` or `quit` | Stop UDP/TCP, let event finish forwarding pending notifications, close/join logging and exit. |
| `order ID [values...]` | Queue an ADJ order through event and TCP, e.g. `order 1001` or `order 1002 75` for the logging fixture. |

TCP uses board IPs and `TCP_SERVER` from the ADJ. `STATION_TCP_BOARDS=VCU,LCU`
selects boards by name; unset selects all boards, and an empty value disables
TCP. ADJs without either TCP port retain UDP-only operation. Keep-alives and
automatic fault propagation are disabled for these tests.

Order values follow ADJ field order: numbers for numeric fields, `true`/`false`
for booleans, and zero-based numeric indices for enums. IDs, argument counts,
types and wire ranges are checked before queuing. Invalid commands leave the
runner active. A full command queue rejects the order without blocking terminal
controls.

`ORDER QUEUED` only confirms enqueueing. `ORDER SENT` confirms a completed TCP
write, not a firmware ACK. `ORDER FAILED` reports a send failure. Successful
orders are recorded through event's `OrderSent` in `order/order.csv` while a
session is active, with columns `instant,from,to,id,name,parameters,timestamp`. Parameters are a JSON array containing measurement `id`, `alias` and `value`.
Rejected or failed orders do not create order rows. Orders can still be sent
while recording is stopped. Wait for `ORDER SENT` before stopping recording or
exiting when checking an order's CSV row; queued commands may still be pending.

For a manual check, start Chimera, start recording, run `order 1001` and
`order 1002 75`, check their reception in Chimera, then stop and inspect the two
CSV rows. With TCP disabled or the board disconnected, expect `ORDER FAILED`
and no corresponding order row.

EOF and Ctrl+C use the same orderly shutdown. The stdin reader uses its own
OS thread so an open terminal does not hold Tokio runtime shutdown hostage.

A successful start prints `RECORDING` with the session directory. Starting again
while active returns the same session. A successful stop prints `STOPPED`, its
reason and the observed control/drain/close duration in milliseconds. Errors
are shown and the logger's error state is retained.

All data measurements are selected, deduplicated by board and measurement ID.
All ADJ boards are included in the test session; this runner does not maintain
a frontend's connected-board selection. Selection is stored as `board/alias`
strings in session metadata. Logging is inactive until the first start command.

Session directories use second-resolution names. Stop/start in the same second
can replace the previous directory, as specified by logging. Preserve a session
or wait for the next second when comparing its files with a later run.

## Options

| Option | Default | Meaning |
| --- | --- | --- |
| `--adj-dir PATH` | ADJ download/cache | Read a local ADJv3 checkout. |
| `--log-dir PATH` | `.` | Parent directory of `logger/<backend-start>/`. |
| `--bind IP:PORT` | Backend address and UDP port from the ADJ | Override the receiver address for local tests. |
| `--web-bind IP:PORT` | Disabled | Serve the logging test page, ADJ catalogs and WebSocket on this address. |
| `--logging-queue N` | `8192` | Positive capacity of event's existing logging channel. |
| `--time-unit UNIT` | `us` | CSV elapsed-time unit: `ns`, `us`, `ms` or `s`. |
| `--help` | — | Print usage without loading an ADJ or opening a socket. |

CSV buffering keeps logging's existing defaults: 250 ms flush interval and
64 KiB per-file flush threshold. UDP requests a 2 MiB receive buffer; the UDP
module reports when the operating system grants a smaller buffer.

## Metrics and their limits

One `METRICS` line is printed per second, after a requested stop and at shutdown.
Counters are cumulative for the process, across recording and inactive periods.
They do not reset when a session or its directory is replaced.

| Field | Meaning |
| --- | --- |
| `received` | Decoded data notifications delivered to the pipeline counter by event. This is not a raw socket datagram count. |
| `consumed` | All `ToLogging` inputs consumed by the writer, including inactive/backlogged events. |
| `rows` | CSV rows successfully written into logger buffers, including any successful rows before a later packet/file error. |
| `skipped` | Inputs ignored while inactive, outside the session/cutoff, or without a CSV row such as connection notifications. |
| `invalid` | Inputs rejected by logging's ADJ/metadata checks. Network decoding failures are reported through event instead. |
| `queue` | Last sampled logging-channel occupancy and configured capacity. |
| `queue_peak` | Maximum occupancy observed by the consumer over the process lifetime. Transient peaks can escape observation. |
| `received_per_s`, `rows_per_s` | Changes in the corresponding counters since the previous printed sample. |
| `cpu_pct` | Process CPU use across all threads; 100% is one core, so values above 100% are possible. |
| `rss_mib` | Resident process memory on Linux. |
| `host_udp_rcvbuf_errors_delta` | Host-wide Linux UDP receive-buffer errors since probe startup. Includes other processes. |

Writer counters are local integer increments. State snapshots are published on
flush ticks (also while inactive) and lifecycle transitions, not for each packet.
Samples can lag by the flush interval or longer during slow writes. Pipeline
and writer totals may temporarily differ while channels are draining.

A row counted in a buffer is not yet a durable disk write. Successful session
stop confirms that flush and close completed; failures are reported explicitly.
One event can generate multiple CSV rows, so compare expected rows using each
packet's measurement count. The tests verify this distinction.

CPU, RSS and kernel-drop observations are optional. Unsupported platforms or
unavailable process information print `n/a`. `getconf CLK_TCK` is queried once
at startup to interpret Linux process CPU ticks.

## Suggested measurement sequence

1. Start the runner, leave recording stopped and measure reception at a fixed
   Chimera rate. This gives a baseline with decoding and routing active.
2. Start a session at the same rate. Compare throughput, CPU, RSS and queue peak.
3. Increase the rate in steps, keeping packet definitions, selected variables,
   disk destination and run duration fixed.
4. Stop the sender and wait for queues to settle before the final logging stop.
   Compare Chimera's transmitted count, received events and persisted CSV rows.
5. Measure stop latency under load as a separate test, with Chimera still sending.

The existing saturation policy remains enabled: the writer stops a session when
it observes a full input channel and continues consuming while inactive. This
branch does not change event's awaited sends or guarantee detection of every
transient full condition. A stopped session must not be interpreted as sustained
recording throughput merely because UDP reception continues.

## Verification

```sh
cargo test -p station --offline
cargo clippy -p station --bin station --offline -- -D clippy::all
```

The process tests launch the built runner with a temporary local ADJ, send real
UDP datagrams and drive start/stop/restart/exit through stdin. They also cover
EOF, Ctrl+C with stdin still open, and fatal decode-error shutdown. Socket tests
need permission to bind loopback ports. Tests use synthetic UDP frames; an actual
Chimera performance run requires its compatible ADJ and sender configuration.
