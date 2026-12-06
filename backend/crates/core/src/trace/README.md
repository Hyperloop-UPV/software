# Trace Module

[`trace.rs`](../trace.rs) opens a file and uses `tracing-appender` to write
diagnostic events on a background thread. Enable the `trace` feature to use it.
The caller configures the subscriber, JSON formatting and level filters.

## Configuration

`TraceConfig` has two fields:

| Field | Meaning |
| --- | --- |
| `path` | Destination file. Its parent directory must already exist. Opening creates or truncates the file. |
| `lossy` | `true`: drop entries when the queue is full; `false`: block the emitting thread until capacity is available. |

The module uses the appender's default queue capacity and does not rotate files.
`writer.error_counter().dropped_lines()` counts discarded entries, not disk errors.

## Example

The application depends on `software-core` with `features = ["trace"]`,
plus `tracing` and `tracing-subscriber` with its `json` feature.

```rust
use software_core::trace::{self, TraceConfig};

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    std::fs::create_dir_all("logs")?;
    let (writer, guard) = trace::open(TraceConfig {
        path: "logs/trace.jsonl".into(),
        lossy: true,
    })?;

    tracing_subscriber::fmt()
        .json()
        .with_max_level(tracing::Level::INFO)
        .with_writer(writer)
        .try_init()?;

    tracing::info!("application started");
    // Run the application and stop all producers before closing the trace.
    tracing::info!("application stopped");
    drop(guard);
    Ok(())
}
```

This writes one JSON object per line, including `INFO`, `WARN` and `ERROR`.
`open()` itself does not install or replace a subscriber.

## Lifetime and errors

Keep the returned `WorkerGuard` alive until all modules have finished emitting
events. Dropping it requests the final drain; stopping a logging session does
not require closing a backend-wide trace. Abrupt exits that skip destructors
do not perform this shutdown.

`open()` returns file-opening errors. Background I/O and shutdown follow
`tracing-appender`'s behavior; the guard does not return a flush result.

In station, the intended destination is `logger/<backend-start>/others/trace.jsonl`.
Station chooses that path; core does not manage recording sessions.
