# WebSocket Message Models (`payload`)

JSON models for telemetry, connections, orders, messages, protection events,
the backend's own messages and logger control. The public module is `station::payload`, declared in
[`../payload.rs`](../payload.rs), with its implementation in `src/payload/`.

The Rust types describe the payload of each topic. Messages sent over the
WebSocket wrap that payload in `{topic, payload}`, as shown in the templates
and example files below. Connections, subscriptions, channels and the broker
are handled by the [WebSocket module](../websocket/README.md). Shared
serialization helpers live in [serialize.rs](serialize.rs), and domain types
such as `AdjId`, `Value` and `ProtectionPacket` come from `software_core::model`.

## Files

| File | Models and responsibility |
| --- | --- |
| [`../payload.rs`](../payload.rs) | Public re-exports, the `TopicPayload` trait and logger payloads. |
| [`data.rs`](data.rs) | `DataUpdate`, `DataPacketUpdate` and measurement values. |
| [`connection.rs`](connection.rs) | `ConnectionUpdate` and `Connection`. |
| [`order.rs`](order.rs) | `OrderSend` and `OrderField`. |
| [`message.rs`](message.rs) | `MessageUpdate`, its content and calendar timestamp, and `protection_level`. |
| [`protection.rs`](protection.rs) | `ProtectionUpdate`, built from a `ProtectionPacket`, and legacy `ProtectionPayload`. |
| [`backend.rs`](backend.rs) | `BackendMessage`, a message the backend itself produces. |
| [`serialize.rs`](serialize.rs) | Internal Serde adapters for `AdjId`, `Value` and `MessageLevel`. |

## Topics

| Topic | Payload type | Direction | JSON example |
| --- | --- | --- | --- |
| `podData/update` | `DataUpdate` | Backend → frontend | [data.json](example/data.json) |
| `connection/update` | `ConnectionUpdate` | Backend → frontend | [connection.json](example/connection.json) |
| `order/send` | `OrderSend` | Frontend → backend | [order.json](example/order.json) |
| `message/update` | `MessageUpdate` | Backend → frontend | [message.json](example/message.json) |
| `protection/update` | `ProtectionUpdate` | Backend → frontend | [protection.json](example/protection.json) |
| `backend/message` | `BackendMessage` | Backend → frontend | [backend_message.json](example/backend_message.json) |
| `logger/enable` | `LoggerEnable` | Frontend → backend | [logger_enable.json](example/logger_enable.json) |
| `logger/response` | `LoggerResponse` | Backend → frontend | [logger_response.json](example/logger_response.json) |
| `logger/variables` | `LoggerVariables` | Frontend → backend | [logger_variables.json](example/logger_variables.json) |

Directions describe the topic's data flow. A subscription request is handled
separately by the broker. Each example is an illustrative complete message,
independent of the bundled ADJ fixture and HTTP catalog examples. Tests check
that `to_message()` produces each backend → frontend example exactly.

## Usage

The payload module is compiled as part of station, without a separate feature.
With a decoded `packet: software_core::model::ProtectionPacket`:

```rust
use station::payload::{OrderSend, ProtectionUpdate, TopicPayload};

let request: OrderSend = serde_json::from_str(r#"{"id":1002,"fields":{}}"#)?;
// `timestamp` is a `MessageTimestamp` built from the packet's time and the receive date.
let protection = ProtectionUpdate::new(packet, timestamp);
// {"topic":"protection/update","payload":{...}}
let message = protection.to_message()?;
```

Every backend → frontend payload (`DataUpdate`, `ConnectionUpdate`,
`MessageUpdate`, `ProtectionUpdate`, `BackendMessage` and `LoggerResponse`) implements
`TopicPayload`. Its `TOPIC` constant is the topic name, and `to_message()`
serializes the complete `{topic, payload}` message in one pass: the text the
WebSocket sends. `ConnectionUpdate`, `DataUpdate` and `LoggerResponse` wrap a
map or a `bool` in their own type, so each type belongs to exactly one topic;
their JSON is the wrapped value. `OrderSend` and `OrderField` implement
`serde::Deserialize`; `LoggerEnable` and `LoggerVariables` are aliases of
`bool` and `Vec<String>`. Within station itself, import these types through
`crate::payload`. The implementation submodules are private; use the types
re-exported by `payload`.

Deserializing an order checks its JSON structure and the unsigned 16-bit ID.
The [WebSocket order handler](../websocket/order.rs) then validates the order
ID, parameter aliases, types and wire ranges against the ADJ, arranges the
values in ADJ order and queues an `OrderPacket` for the vehicle. Callers that
deserialize `OrderSend` directly must perform that validation themselves.

## JSON Structure Templates

These templates keep the JSON object and array structure, replacing values
with their types: `number`, `string`, or `boolean`. Quoted topic names and
discriminators are literals; keys in angle brackets represent map entries.
Comments describe alternative values and constraints. These are documentation
templates, not valid JSON messages; the linked `.json` files contain concrete
values.

Maps and arrays show representative entries and may be empty. Numeric IDs
are unsigned 16-bit integers. When an ID is an object key, JSON represents
it as a string.

### Telemetry (`DataUpdate`)

```jsonc
{
  "topic": "podData/update",
  "payload": {
    "<packet id>": {
      "id": number,
      "count": number,
      "cycleTime": number,
      "measurementUpdates": {
        "<numeric measurement id>": {
          "last": number,
          "average": number
        },
        "<boolean measurement id>": boolean,
        "<enum measurement id>": string
      }
    }
  }
}
```

The outer key matches the packet's `id`. Each `measurementUpdates` key is a
measurement's numeric ADJ `id`, the same `id` the HTTP data catalog lists for
it, not its textual alias. `count` is the received packet count;
`cycleTime` is the averaged interval between packet receptions, in the legacy
timestamp's units. This module does not convert it. The publisher supplies
these statistics.

`MeasurementUpdate` has three JSON forms: `{last, average}` for a number,
a boolean, or an enum variant string. There is no additional discriminator
around a measurement value.

### Connections (`ConnectionUpdate`)

```jsonc
{
  "topic": "connection/update",
  "payload": {
    "<board name>": {
      "name": string,
      "isConnected": boolean
    }
  }
}
```

The map key matches `name`. The state describes the connection between the
backend and the board. Disconnected boards remain in the broker's snapshot
with `isConnected: false`.

### Send Order (`OrderSend`)

```jsonc
{
  "topic": "order/send",
  "payload": {
    "id": number,
    "fields": {
      "<parameter alias>": {
        "value": number, // A boolean or enum string is also possible.
        "isEnabled": boolean,
        "type": string
      }
    }
  }
}
```

An order without parameters has `fields: {}`. Parameter names are aliases.
`isEnabled` preserves the legacy frontend flag and defaults to `false` when
omitted. As in the Go backend, it does not skip validation or encoding:
all parameters declared by the ADJ must be supplied, even with `isEnabled: false`.
The application uses the ADJ to place their values in wire order. The `value`
field remains raw JSON until validation. Integer fields must contain whole
numbers that fit both the wire type and the packet's `f64` representation.
Enum fields use the option name from the ADJ.

Numeric `type` names are `"uint8"`, `"uint16"`, `"uint32"`, `"uint64"`,
`"int8"`, `"int16"`, `"int32"`, `"int64"`, `"float32"` and `"float64"`.
Boolean and enum parameters use `"bool"` and `"enum"`, respectively.

### Messages (`MessageUpdate`)

```jsonc
{
  "topic": "message/update",
  "payload": {
    "kind": string, // "info", "warning", "fault" or "panic".
    "payload": string, // Alternatively, the detailed object shown below.
    "board": string,
    "origin": string,
    "name": string,
    "timestamp": {
      "second": number,
      "minute": number,
      "hour": number,
      "day": number,
      "month": number,
      "year": number
    }
  }
}
```

The outer `kind` is a `software_core::model::MessageLevel`, written with its
ADJ name (`MessageLevel::name`). A protection shown as a message takes the level
of its severity, given by `protection_level`.

`origin` repeats the `origin` field of the board's message packet: where on the
board the message was produced, such as a source file, at most 47 characters.
It is empty for messages the backend produces itself, such as order notices
and protections shown as messages.

`MessagePayload::Text` is a JSON string. `MessagePayload::Protection` is an
object with its own `kind` and `data`. The outer `kind` always describes
severity; the inner `kind` describes the condition:

```jsonc
{
  "kind": "UPPER_BOUND",
  "data": {
    "bound": number,
    "value": number
  }
}
```

The detailed forms are:

| Inner `kind` | `data` template |
| --- | --- |
| `LOWER_BOUND` | `{"bound": number, "value": number}` |
| `UPPER_BOUND` | `{"bound": number, "value": number}` |
| `OUT_OF_BOUNDS` | `{"bounds": [number, number], "value": number}` |
| `EQUALS` | `{"value": number}` |
| `NOT_EQUALS` | `{"want": number, "value": number}` |
| `TIME_ACCUMULATION` | `{"value": number, "bound": number, "timelimit": number}` |
| `ERROR_HANDLER` | `string` |
| `WARNING` | `string` |

Measured values and thresholds can also be booleans when appropriate for
the condition. `bounds` contains exactly two elements, lower then upper;
`timelimit` is expressed in seconds. The application validates the detailed
values against the ADJ.

### Protection Events (`ProtectionUpdate`)

```jsonc
{
  "topic": "protection/update",
  "payload": {
    "id": number,
    "value": number, // A boolean or enum string is also possible.
    "timestamp": {
      "second": number,
      "minute": number,
      "hour": number,
      "day": number,
      "month": number,
      "year": number
    }
  }
}
```

The payload contains only the compound protection ID, the value that triggered
it and when it triggered, in the same timestamp format as `message/update`.
The ADJ catalog supplies the protection's name, condition and severity.
`ProtectionUpdate::new(packet, timestamp)` takes the id and value from a domain
`ProtectionPacket`; the publisher builds `timestamp` from the packet's time of
day and the receive date.

### Backend Messages (`BackendMessage`)

```jsonc
{
  "topic": "backend/message",
  "payload": {
    "kind": string, // info, warning, fault or panic
    "board": string, // null when it concerns no single board
    "text": string,
    "timestamp": {
      "second": number,
      "minute": number,
      "hour": number,
      "day": number,
      "month": number,
      "year": number
    }
  }
}
```

A message the backend itself produces for the operator, such as a problem it
detected, rather than one a board sent. `kind` is a `MessageLevel` written with
its ADJ name, as in `message/update`. `board` names the board it concerns and
is `null` when it concerns no single board or the board is not known. `text`
carries the message with all its causes. The timestamp has the same format as
`message/update`; the publisher builds it from the moment the backend produced
the message. `BackendMessage::new(kind, board, text, timestamp)` builds one.

### Logger Control (`LoggerEnable`, `LoggerResponse`, `LoggerVariables`)

Request the desired recording state:

```jsonc
{
  "topic": "logger/enable",
  "payload": boolean
}
```

Report the actual recording state:

```jsonc
{
  "topic": "logger/response",
  "payload": boolean
}
```

Select the measurement names to record:

```jsonc
{
  "topic": "logger/variables",
  "payload": [string]
}
```

## IDs, Ordering, and Timestamps

- Protection IDs are composed as `(position << 13) | measurement_id`.
  The high 3 bits hold the one-based protection position (`1–7`); the low
  13 bits identify the watched measurement.
- Map keys have no guaranteed order. An empty map is `{}` and an empty
  list is `[]`. Declared structure fields remain present.
- `message/update`, `protection/update` and `backend/message` use
  `MessageTimestamp`, with calendar date and time of day down to the second.
  These values are represented without timezone conversion.
- Boards send a `ShortTimestamp`: the time of day and a raw `subsecond` byte,
  with no calendar date. That byte's unit is unresolved, and `MessageTimestamp`
  does not carry it. The publisher adds the date from the receive context.
