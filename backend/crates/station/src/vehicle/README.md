# `vehicle`: what starts and stops everything

`vehicle` is the composition root of the backend. It builds every module
from the configuration and the ADJ, connects them through `event`'s queues,
starts them, and shuts them down in order. It has no logic of its own: what
each module does is in that module's documentation.

`model::PodData` is the vehicle as data: boards, packets, measurements, as
the ADJ describes them. `station::vehicle` is the process that puts that data
to work.

```rust
let vehicle = Vehicle::new(config, adj, adj_commit, propagate_fault)?; // before tokio
let stop = vehicle.start().await?;                                     // until Ctrl+C or a fatal error
```

`main` reads the flags, the configuration file
([`../config/README.md`](../config/README.md)) and the ADJ, and only calls
these two functions.

## `Vehicle::new`: checking before starting

`new` resolves everything that needs the configuration and the ADJ together,
so that a mistake stops the backend before anything starts:

- the UDP address: the ADJ's `addresses.backend` and `ports.UDP`;
- one TCP client per board in `tcp.boards`, at the board's ADJ IP and
  `ports.TCP_SERVER`. A name the ADJ does not declare is an error;
- the SNTP address, if `sntp` is on: `addresses.backend` (IPv4) and
  `ports.SNTP`, or `8123` if the ADJ has no `ports.SNTP`;
- the logging options, which must be nonzero.

Only when all of that is valid does it create the recordings directory,
`<logging_path>/logger/<start>/`. It is blocking, like loading the ADJ, so it
runs before tokio starts.

## `Vehicle::start`: startup order

1. `event::channels` creates every queue between modules.
2. `logging` starts its writer thread on ⑤. Then HTTP binds its address, and
   UDP opens its socket on ④. These are the steps that can fail: if one does,
   `start` returns the error and nothing is left running.
3. The TCP clients start on ③, if `tcp.boards` names any.
4. The `websocket` broker starts. `pipeline` reads ⑥ and ⑨ and publishes
   through it, and `logging::serve_commands` answers the frontends' logger
   commands through it.
5. `websocket` runs the frontend sessions. Orders go to ⑦ through
   `OrderForwarder`, and logger commands go to `serve_commands`. If every
   frontend is gone for longer than `heartbeat_timeout_ms`, it sends a `Fatal`
   notice on ②, and `event` sends the fault and stops.
6. HTTP serves the ADJ catalogs and hands upgraded WebSockets to
   `websocket`.
7. The SNTP server starts, if `sntp` is on. If it fails, the error is traced
   and the backend keeps running.
8. `event` starts routing, with the TCP clients to send orders and the fault.

Only `logging` and `websocket` hold a sender of ② (notices).

## Shutdown order

`start` returns when `event` stops, either after a fatal error or on Ctrl+C:

1. **On Ctrl+C**, `vehicle` asks `event` to stop and aborts UDP. `event`
   forwards what is queued and returns `Stop::Requested`. After
   `shutdown_grace_ms`, it is cancelled. **On a fatal error**, `event` has
   already sent the fault and returned `Stop::Fatal`.
2. UDP is joined. Then the TCP clients are stopped and joined. `event` may
   need TCP for the fault, which is why TCP stops after `event`.
3. With `event` gone, its output queues are closed. `logging` closes its
   files, `pipeline` sends what it has accumulated, the broker stops once
   both have dropped their clients, and the websocket sessions close with it.
   All of this gets another `shutdown_grace_ms`.
4. HTTP and SNTP are aborted.

`start` returns why `event` stopped (`Stop`). `main` turns `Stop::Requested`
into exit code 0, and everything else into 1.

## Tests

`vehicle/tests.rs` checks how the configuration is resolved against the
bundled test ADJ (TCP ports by board id, unknown boards, missing ports, the
SNTP port and its fallback, and that a rejected configuration creates no
directory). It also checks that stopping joins TCP with one connected board
and one offline board.
`start_until` is `start` with the stop signal given by the caller, so the
test can stop it without Ctrl+C.
