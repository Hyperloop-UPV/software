# WebSocket

`broker.rs` provides `Broker`, the clonable `BrokerClient` that publishes to
its state and event topics, and the clonable `Subscriber` that subscribes to
them, using the types from `crate::payload`, exposed publicly as `station::payload`.
See the [payload models README](../payload/README.md) for all topic payloads,
JSON templates, and complete message examples. Every payload sent to the
frontend implements `TopicPayload`, whose `to_message()` builds the JSON
message the sender writes.

| Topic | Publish through `BrokerClient` | Subscribe through `Subscriber` | Initial state |
| --- | --- | --- | --- |
| `connection/update` | `publish_connections(connections)` | `subscribe_connections()` | `{}` |
| `logger/response` | `publish_logger(recording)` | `subscribe_logger()` | `false` |
| `podData/update` | `publish_data(data)` | `subscribe_data()` | `{}` |
| `message/update` | `publish_message(message)` | `subscribe_messages()` | No initial event |
| `protection/update` | `publish_protection(protection)` | `subscribe_protections()` | No initial event |
| `backend/message` | `publish_backend_message(message)` | `subscribe_backend_messages()` | No initial event |

- `Broker::new()` creates the broker, a `BrokerClient` and the initial topic
  states. `BrokerClient::subscriber()` returns a `Subscriber`.
- `Broker::run()` consumes a bounded `mpsc` channel of typed updates and
  relays them as received, state through `watch` and events through
  `broadcast`. It neither merges nor batches: publishers decide what each
  update holds and how often to send it. It stops after all
  `BrokerClient` instances are dropped and pending updates have been processed.
  A `Subscriber` does not keep it running; `Subscriber::closed()` waits until it stops.
- Publication waits for capacity and returns `Error::BrokerClosed` if the
  broker closed. Every state publication carries the complete value and
  replaces the previous one: a board or packet missing from a map is no longer
  published, and an empty map clears the topic. Every publication notifies the
  subscribers, even if the value did not change.
- State subscriptions return a `watch` receiver. Read the initial state with
  `borrow_and_update()`, then await `changed()` and read again. Intermediate
  changes may be coalesced; each value contains the complete current state.
- Each event topic has a separate `broadcast` buffer of 128 events. A
  subscription starts with the next event. If a receiver reports `Lagged`,
  the socket task logs the topic and number of missed events and closes that
  session.

`logger/enable` and `logger/variables` queue `LoggerCommand::Enable(bool)` and
`LoggerCommand::Variables(Vec<String>)` for the logger. Both use the same
bounded `mpsc` queue. Invalid payloads and requests that cannot be queued are
logged, and the WebSocket session stays open. The logger reports its applied
state through `BrokerClient::publish_logger`, which feeds `logger/response`.

`publish_data` accepts the complete telemetry map, keyed by packet id. Each
session serializes the whole map for every update it sends, so the publisher
keeps the last value of quiet packets and limits the update rate itself. The
publisher also supplies packet counts, cycle times, measurement values and
averages; the broker preserves them as received.

The logging load-test binary exposes a minimal page at `/logging-test` and the
real `/backend/ws` endpoint when started with `--web-bind IP:PORT`. See the
[runner README](../../README.md) for recording, selections and orders. Its
`run_logging_test` policy notifies the logger and keeps accepting sockets after
losing the last frontend; production `run` retains the return policy below.

To expose `/backend/ws` from another caller, bind a listener and pass it and the sender of a bounded socket
channel to `station::http::serve`. Create the broker and client with
`station::websocket::broker::Broker::new()` and start `broker.run()` as a Tokio task.
Pass the socket receiver, `client.subscriber()`, the command destinations, and a
heartbeat timeout, normally `station::websocket::DEFAULT_HEARTBEAT_TIMEOUT`,
to `station::websocket::run`.
`Commands::default()` leaves the order and logger destinations unset.

Each socket has independent reading and writing futures, coordinated by
`handler.rs`. Either future finishing closes the session, and so does the
broker stopping.

Station shuts down in a cascade: each module stops when its input closes.
When the last `BrokerClient` is dropped, the broker processes what is queued
and stops, every session closes its socket, and `websocket::run` returns
`Ok(())` once all of them have ended. Until then `run` keeps the order and
logger senders in `Commands`, so their consumers stop on their own input
rather than waiting for those queues to close. Closing the HTTP handoff channel
only stops accepting sockets: open sessions and the heartbeat timeout carry on.

`websocket::run` returns `FrontendDisconnected` when every session has ended
and no frontend has sent a valid application message for the heartbeat timeout,
100 ms with `DEFAULT_HEARTBEAT_TIMEOUT`. The period counts from the last message
of any session, not from the moment a socket closes: a frontend that disconnects
has only the rest of that period to reconnect, and a session that timed out
leaves none. Sessions the backend closes, such as one that lags behind an event
topic, count like any other closure. There is no deadline before the first
frontend connects. `run` traces this error with `tracing::error!` and returns
it as soon as the period ends: a session reports its end before waiting for
its socket to close. The station startup task can report this error as a
`ProblemKind::Fatal` on `channels.problems` so `event` requests the fault and
stops the backend.

`run` also traces, at `info`, each frontend that connects, each session that
ends with the number still active, and the broker stopping. A session that
ends with an error, including its own heartbeat timeout, is traced at `warn`
with the cause.

Connect to `/backend/ws` on the listener's address and port and send this
message to subscribe to `connection/update`.

```json
{"topic":"connection/update","payload":{"subscribe":true}}
```

The same subscription format applies to all topics in the table. The sender
publishes the current state immediately for `watch` topics, then complete
updates. For event topics it sends events published after subscribing.
An empty payload `{}` also subscribes. Set `subscribe` to `false` to stop
receiving a topic. Duplicate requests to subscribe or unsubscribe are
idempotent. The receiver opens each topic subscription and passes it to the
socket writer through a bounded `mpsc` queue. A full queue closes that session.

`receiver.rs` consumes `connection/heartbeat` without publishing a response.
It uses `timeout_at` with the caller's heartbeat timeout. Each valid JSON
application message renews the deadline. WebSocket ping/pong frames do not renew it.
The frontend kit sends a heartbeat as soon as the socket opens and then every
25 ms, several within each 100 ms period.
Unknown topics are logged and ignored while their handlers are implemented.

`sender.rs` turns each update into a text frame with `TopicPayload::to_message()`
and releases each watch borrow before awaiting socket I/O.

`order/send` checks parameter aliases, types and wire ranges against the ADJ.
It arranges values in ADJ order and queues the resulting `OrderPacket` for
the vehicle module. Rejected requests, including a full or closed order queue,
are logged and the WebSocket session stays open.
