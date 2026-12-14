# `config`: the station's configuration file

The backend reads one JSON file at startup, given with `--config <path>`
(`config.json` in the working directory by default). Without it, the backend
does not start. Two files come with the crate:

- [`../../config.json`](../../config.json): every field, at its default.
- [`../../config-dev.json`](../../config-dev.json): for a local run against a
  board simulator and a frontend in development mode (`pnpm dev`). It
  connects to every board and gives the frontend a 1 s heartbeat. Every other
  field is left out, so it keeps its default.

`config` only reads the file. It turns each part into the type the module
it configures takes (`EventConfig`, `pipeline::Config`, `logging::Config`,
`WriterOptions`...), so no module, and nothing in `core`, reads a file of its
own. Addresses and ports are not here: they come from the ADJ, and
[`vehicle`](../vehicle/README.md) combines both.

## Rules

- **`tcp.boards` is required.** Every other field can be left out, and then
  takes the default listed below.
- **Unknown fields are refused**, at every level, so a typo stops the backend
  instead of silently leaving a default in place. The error gives the line
  and column.
- **Times are integers** in milliseconds (`_ms`) or seconds (`_s`).

## Fields

### `tcp`

Which boards get a TCP client, and how they connect. Each client connects to
the board's IP in the ADJ, on `ports.TCP_SERVER`. The local port is
`ports.TCP_CLIENT` plus the board's position by id; a `TCP_CLIENT` of zero
lets the OS choose.

| Field | Default | Meaning |
|---|---|---|
| `boards` | required | Board names, as the ADJ declares them. A name the ADJ does not declare stops the backend. Repeated names count once. `[]` means no TCP at all: UDP only. |
| `connect_timeout_ms` | `1000` | Bound on each connection attempt. |
| `backoff_min_ms` | `100` | First wait between attempts. |
| `backoff_max_ms` | `5000` | Longest wait: each failed attempt doubles the wait up to this. The wait goes back to the first after a session that lasted at least this long. |
| `heartbeat_ms` | `50` | Period of the application heartbeat sent to each board. `0` disables it. |
| `write_timeout_ms` | `2000` | Bound on writing an order, or the fault, to a board. |
| `os_keep_alive.enable` | `true` | Enable OS TCP keep-alive on each new socket, including reconnections. Independent of `heartbeat_ms`. |
| `os_keep_alive.time_s` | `3` | Idle time before the first TCP keep-alive probe. |
| `os_keep_alive.interval_s` | `5` | Time between unanswered TCP keep-alive probes. |
| `os_keep_alive.retries` | `2` | Number of unanswered probes before TCP considers the connection lost. |

Each omitted field in `os_keep_alive` uses the default listed above. The
timings and retry count apply when `enable` is `true`.

### `udp`

| Field | Default | Meaning |
|---|---|---|
| `recv_buffer` | `2097152` | `SO_RCVBUF` to request, in bytes. It absorbs any stall of the receive loop. The OS may grant less, and the backend warns when it does. See `UdpConfig::recv_buffer` in `core::net::udp`. |
| `timeout_ms` | `100` | Longest silence allowed from a board once it has sent its first datagram; at least `80`. Expiry is fatal: the fault is sent and the backend stops. See `UdpConfig::timeout` in `core::net::udp`. |

The socket listens on the ADJ's `addresses.backend` and `ports.UDP`.

### `http`

| Field | Default | Meaning |
|---|---|---|
| `address` | `"127.0.0.1:4000"` | Where the ADJ catalogs and the WebSocket endpoint are served. The frontends expect this address. |

### `websocket`

| Field | Default | Meaning |
|---|---|---|
| `heartbeat_timeout_ms` | `5000` | How long the backend waits without a message from any frontend. After that, every frontend counts as gone, which is fatal: the fault is sent and the backend stops. |

### `pipeline`

| Field | Default | Meaning |
|---|---|---|
| `data_flush_interval_ms` | `100` | How often the accumulated telemetry is sent to the front. |

### `logging`

| Field | Default | Meaning |
|---|---|---|
| `time_unit` | `"us"` | Unit of the instants in the CSV files: `"ns"`, `"us"`, `"ms"` or `"s"`. |
| `logging_path` | `"."` | Directory that gets `logger/<backend start>/`. A relative path is relative to the working directory. |
| `flush_interval_ms` | `250` | Longest time between flushes while a session records. Must be nonzero. |
| `flush_bytes` | `65536` | Bytes buffered for one file before it is flushed. Must be nonzero. |

### `sntp`

| Field | Default | Meaning |
|---|---|---|
| `sntp` | `false` | Runs an SNTP server for the boards, on the ADJ's `addresses.backend` (IPv4 only) and `ports.SNTP`, or port `8123` if the ADJ has no `ports.SNTP`. If it cannot listen (port 123 usually needs privileges), the error is traced and the backend keeps running. |

### `event`

The queues between modules and the limits of a fatal stop. The numbers ①–⑨
are those of [`../event/README.md`](../event/README.md).

| Field | Default | Meaning |
|---|---|---|
| `fault_timeout_ms` | `2000` | How long a fatal stop waits for the fault to be sent. |
| `drain_timeout_ms` | `2000` | How long a stop may take to forward the network notifications already queued. |
| `queues.errors` | `16` | ①: errors from each transport. |
| `queues.notices` | `16` | ②: notices from station's modules. |
| `queues.tcp` | `1024` | ③: TCP notifications. |
| `queues.udp` | `8192` | ④: UDP notifications, the only queue between the socket and `event`. |
| `queues.logging` | `8192` | ⑤: to `logging`. |
| `queues.pipeline` | `1024` | ⑥: to `pipeline`, everything but telemetry. |
| `queues.pipeline_data` | `8192` | ⑨: telemetry to `pipeline`. When it is full, the front's copy is dropped; `logging` still gets it. |
| `queues.orders` | `32` | ⑦: orders from the front. |

A queue size of `0` counts as `1`.

### Top level

| Field | Default | Meaning |
|---|---|---|
| `shutdown_grace_ms` | `5000` | How long a stop waits for `event` to finish. After that, it waits the same time again for `logging`, `pipeline` and the websocket. |

## Command-line flags

These are not in the file:

| Flag | Default | Meaning |
|---|---|---|
| `--config <path>` | `config.json` | This file. |
| `--adj-branch <branch>` | `adjv3-software` | Branch of the ADJ repository to download. |
| `--adj-dir <path>` | — | Load the ADJ from a directory instead of downloading it. `--adj-branch` is ignored then. |
| `--disable-propagate-fault` | off | Do not send the fault a board sends to the other boards. Without the flag, every fault is propagated. |
| `--trace <level>` | `info` | Tracing level: `off`, `error`, `warn`, `info`, `debug` or `trace`. `RUST_LOG`, when set, takes precedence (e.g. `RUST_LOG=info,station=debug`). |
