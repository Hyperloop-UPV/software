//! Throwaway test runner: serves station's HTTP API and WebSocket without an
//! ADJ and publishes fake updates on every frontend topic.
//!
//! ```sh
//! cargo run -p station --example ws_test -- [--bind 127.0.0.1:4000] [--heartbeat-ms N] [--interval-ms N]
//! ```
//!
//! `--heartbeat-ms` defaults to a day so manual clients that send no heartbeats
//! stay connected; pass `100` to test the production timeout. Orders and logger
//! commands have no destination here: they are only traced.

use std::{
    collections::HashMap,
    error::Error,
    net::SocketAddr,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::json;
use software_core::{
    adj::Adj,
    model::{AdjId, MessageLevel, Value},
};
use station::{
    payload::{
        BackendMessage, Connection, ConnectionUpdate, DataPacketUpdate, DataUpdate,
        MeasurementUpdate, MessagePayload, MessageTimestamp, MessageUpdate, ProtectionPayload,
        ProtectionUpdate,
    },
    websocket::{
        self, Commands,
        broker::{self, Broker, BrokerClient},
    },
};
use tokio::{net::TcpListener, sync::mpsc, time::interval};
use tracing_subscriber::EnvFilter;

const PACKET: AdjId = AdjId(211);
const NUMERIC: AdjId = AdjId(512);
const BOOLEAN: AdjId = AdjId(513);
const ENUM: AdjId = AdjId(514);
/// Protection on `NUMERIC`: position 1 in the high bits, as the ADJ composes them.
const PROTECTION: AdjId = AdjId((1 << 13) | NUMERIC.0);
const EVENT_PERIOD: Duration = Duration::from_secs(3);

#[derive(Debug)]
struct Options {
    bind: SocketAddr,
    heartbeat: Duration,
    interval: Duration,
}

impl Options {
    fn parse() -> Result<Self, Box<dyn Error>> {
        let mut options = Self {
            bind: SocketAddr::from(([127, 0, 0, 1], 4000)),
            heartbeat: Duration::from_secs(24 * 60 * 60),
            interval: Duration::from_millis(500),
        };
        let mut args = std::env::args().skip(1);
        while let Some(flag) = args.next() {
            let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
            match flag.as_str() {
                "--bind" => options.bind = value.parse()?,
                "--heartbeat-ms" => options.heartbeat = Duration::from_millis(value.parse()?),
                "--interval-ms" => options.interval = Duration::from_millis(value.parse()?),
                _ => return Err(format!("unknown argument {flag}").into()),
            }
        }
        if options.interval.is_zero() {
            return Err("--interval-ms must be greater than 0".into());
        }
        Ok(options)
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let options = Options::parse()?;

    let listener = TcpListener::bind(options.bind).await?;
    let address = listener.local_addr()?;
    let (sockets, connections) = mpsc::channel(16);
    let mut http = tokio::spawn(async move {
        let adj = Adj::default();
        station::http::serve(listener, &adj, Some(sockets)).await
    });

    let (broker, client) = Broker::new();
    let broker = tokio::spawn(broker.run());
    let mut frontends = tokio::spawn(websocket::run(
        connections,
        client.subscriber(),
        Commands::default(),
        options.heartbeat,
    ));
    // The publisher owns the only BrokerClient: stopping it stops the broker.
    let publisher = tokio::spawn(publish_fake_updates(client, options.interval));

    println!("HTTP  http://{address}/backend/adj/DataPackets");
    println!("WS    ws://{address}/backend/ws");
    println!(r#"      {{"topic":"podData/update","payload":{{"subscribe":true}}}}"#);
    println!("Ctrl+C to stop");

    tokio::select! {
        signal = tokio::signal::ctrl_c() => signal?,
        // Only with a short heartbeat: run has already traced FrontendDisconnected.
        result = &mut frontends => return Ok(result??),
        result = &mut http => {
            result??;
            return Err("HTTP server stopped".into());
        }
    }

    tracing::info!("stopping");
    publisher.abort();
    let _ = publisher.await;
    broker.await?;
    frontends.await??;
    http.abort();
    Ok(())
}

async fn publish_fake_updates(client: BrokerClient, period: Duration) -> Result<(), broker::Error> {
    let start = Instant::now();
    let cycle_time = u64::try_from(period.as_nanos()).unwrap_or(u64::MAX);
    let mut data_ticker = interval(period);
    let mut event_ticker = interval(EVENT_PERIOD);
    let mut count = 0;
    let mut event = 0_u32;

    loop {
        let reading = 50.0 + 25.0 * start.elapsed().as_secs_f64().sin();
        tokio::select! {
            _ = data_ticker.tick() => {
                count += 1;
                let pcu_connected = (start.elapsed().as_secs() / 5).is_multiple_of(2);
                client.publish_connections(connections(pcu_connected)).await?;
                client.publish_data(data(reading, count, cycle_time)).await?;
            }
            _ = event_ticker.tick() => {
                match event % 4 {
                    0 => client.publish_message(message(
                        MessageLevel::Info,
                        "Fake info",
                        MessagePayload::Text("Text payload from ws_test".into()),
                    )).await?,
                    1 => client.publish_message(message(
                        MessageLevel::Warning,
                        "Fake protection message",
                        MessagePayload::Protection(ProtectionPayload::UpperBound {
                            bound: json!(70.0),
                            value: json!(reading),
                        }),
                    )).await?,
                    2 => client.publish_protection(ProtectionUpdate {
                        id: PROTECTION,
                        value: Value::Number(reading),
                        timestamp: now(),
                    }).await?,
                    _ => client.publish_backend_message(BackendMessage::new(
                        MessageLevel::Warning,
                        Some("PCU".into()),
                        "Fake backend message",
                        now(),
                    )).await?,
                }
                event += 1;
            }
        }
    }
}

fn connections(pcu_connected: bool) -> ConnectionUpdate {
    let board = |name: &str, is_connected| {
        (
            name.to_owned(),
            Connection {
                name: name.to_owned(),
                is_connected,
            },
        )
    };
    ConnectionUpdate(HashMap::from([
        board("VCU", true),
        board("PCU", pcu_connected),
    ]))
}

fn data(reading: f64, count: u64, cycle_time: u64) -> DataUpdate {
    let high = reading > 50.0;
    let measurement_updates = HashMap::from([
        (
            NUMERIC,
            MeasurementUpdate::Numeric {
                last: reading,
                average: 50.0,
            },
        ),
        (BOOLEAN, MeasurementUpdate::Boolean(high)),
        (
            ENUM,
            MeasurementUpdate::Enum(if high { "Operational" } else { "Idle" }.into()),
        ),
    ]);
    DataUpdate(HashMap::from([(
        PACKET,
        DataPacketUpdate {
            id: PACKET,
            count,
            cycle_time,
            measurement_updates,
        },
    )]))
}

fn message(kind: MessageLevel, name: &str, payload: MessagePayload) -> MessageUpdate {
    MessageUpdate {
        kind,
        payload,
        board: "VCU".into(),
        origin: String::new(),
        name: name.into(),
        timestamp: now(),
    }
}

/// Current UTC time from the system clock.
fn now() -> MessageTimestamp {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (year, month, day) = civil_from_days(seconds / 86_400);
    let time = seconds % 86_400;
    MessageTimestamp {
        second: (time % 60) as u8,
        minute: (time / 60 % 60) as u8,
        hour: (time / 3600) as u8,
        day,
        month,
        year,
    }
}

/// Days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's algorithm).
fn civil_from_days(days: u64) -> (u16, u8, u8) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year as u16, month as u8, day as u8)
}
