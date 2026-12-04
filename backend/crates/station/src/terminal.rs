//! Terminal controls and process-level observations for the logging load runner.

use std::{
    io::{self, BufRead},
    net::SocketAddr,
    path::PathBuf,
    time::Instant,
};

use station::logging::{Metrics, TimeUnit};
use tokio::sync::mpsc;

pub const HELP: &str = "Logging UDP/TCP load runner
Usage: station [--adj-dir PATH] [--log-dir PATH] [--bind IP:PORT]
               [--logging-queue N] [--time-unit ns|us|ms|s] [--web-bind IP:PORT]

Without --adj-dir, the existing ADJ download/cache behavior is used.
With --adj-dir, the local ADJv3 is loaded without updating or switching it.
Chimera must use an ADJv2 with matching packet IDs, field order and wire types.

Commands (press Enter): 1/start = record, 2/stop = flush session, 3/exit = close.
order ID [values...] sends an ADJ order through event and TCP.
Use numbers, true/false for booleans, and numeric indices for enums.
STATION_TCP_BOARDS selects comma-separated board names (empty disables TCP).
Optional --web-bind serves /logging-test and /backend/ws on that address.
EOF and Ctrl+C also perform an orderly shutdown.
";

#[derive(Debug)]
pub struct Options {
    pub adj_dir: Option<PathBuf>,
    pub log_dir: PathBuf,
    pub bind: Option<SocketAddr>,
    pub web_bind: Option<SocketAddr>,
    pub logging_queue: usize,
    pub time_unit: TimeUnit,
}

impl Options {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Option<Self>, String> {
        let mut options = Self {
            adj_dir: None,
            log_dir: PathBuf::from("."),
            bind: None,
            web_bind: None,
            logging_queue: 8192,
            time_unit: TimeUnit::Microseconds,
        };
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            if matches!(flag.as_str(), "-h" | "--help") {
                return Ok(None);
            }
            if !matches!(
                flag.as_str(),
                "--adj-dir"
                    | "--log-dir"
                    | "--bind"
                    | "--logging-queue"
                    | "--time-unit"
                    | "--web-bind"
            ) {
                return Err(format!("unknown argument {flag:?}; use --help"));
            }
            let value = args
                .next()
                .ok_or_else(|| format!("missing value for {flag}"))?;
            match flag.as_str() {
                "--adj-dir" => options.adj_dir = Some(value.into()),
                "--log-dir" => options.log_dir = value.into(),
                "--bind" => {
                    options.bind = Some(value.parse().map_err(|_| "--bind must be IP:PORT")?)
                }
                "--web-bind" => {
                    options.web_bind =
                        Some(value.parse().map_err(|_| "--web-bind must be IP:PORT")?)
                }
                "--logging-queue" => {
                    options.logging_queue = value
                        .parse()
                        .map_err(|_| "--logging-queue must be a positive integer")?;
                    if options.logging_queue == 0 {
                        return Err("--logging-queue must be positive".into());
                    }
                }
                "--time-unit" => {
                    options.time_unit = match value.as_str() {
                        "ns" => TimeUnit::Nanoseconds,
                        "us" => TimeUnit::Microseconds,
                        "ms" => TimeUnit::Milliseconds,
                        "s" => TimeUnit::Seconds,
                        _ => return Err("--time-unit must be ns, us, ms or s".into()),
                    }
                }
                _ => return Err(format!("unknown argument {flag:?}; use --help")),
            }
        }
        Ok(Some(options))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Start,
    Stop,
    Exit,
    Order { id: u16, values: Vec<String> },
}

fn parse_command(line: &str) -> Result<Option<Command>, String> {
    let mut words = line.split_whitespace();
    let Some(command) = words.next() else {
        return Ok(None);
    };
    if command.eq_ignore_ascii_case("order") {
        let id = words
            .next()
            .ok_or("Usage: order ID [values...]")?
            .parse()
            .map_err(|_| "Order ID must be an unsigned 16-bit integer")?;
        return Ok(Some(Command::Order {
            id,
            values: words.map(str::to_owned).collect(),
        }));
    }
    if words.next().is_some() {
        return Err("Unexpected arguments; use order ID [values...] for orders".into());
    }
    match command.to_ascii_lowercase().as_str() {
        "1" | "start" => Ok(Some(Command::Start)),
        "2" | "stop" => Ok(Some(Command::Stop)),
        "3" | "exit" | "quit" => Ok(Some(Command::Exit)),
        _ => Err("Choose 1/start, 2/stop, 3/exit or order ID [values...]".into()),
    }
}

/// Use an OS thread, not spawn_blocking: Tokio waits for blocking tasks during
/// runtime shutdown, which would hang Ctrl+C while stdin was still open.
pub fn commands() -> io::Result<mpsc::Receiver<io::Result<Command>>> {
    let (sender, receiver) = mpsc::channel(8);
    std::thread::Builder::new()
        .name("logging-terminal".into())
        .spawn(move || {
            for line in io::stdin().lock().lines() {
                let command = match line {
                    Ok(line) => match parse_command(&line) {
                        Ok(Some(command)) => Ok(command),
                        Ok(None) => continue,
                        Err(error) => {
                            eprintln!("{error}");
                            continue;
                        }
                    },
                    Err(error) => Err(error),
                };
                let ending = matches!(&command, Ok(Command::Exit) | Err(_));
                if sender.blocking_send(command).is_err() || ending {
                    return;
                }
            }
            let _ = sender.blocking_send(Ok(Command::Exit));
        })?;
    Ok(receiver)
}

pub fn menu() {
    println!("1/start: start recording all ADJ data measurements");
    println!("2/stop: flush and stop the session; keep receiving UDP/TCP");
    println!("3/exit: stop reception, drain and close (also EOF or Ctrl+C)");
    println!("order ID [values...]: send an order (e.g. order 1001 or order 1002 75)");
}

/// Linux resource observations are optional. No platform-specific unsafe code
/// or extra timer is introduced in the packet-processing path.
#[derive(Debug)]
pub struct Probe {
    started: Instant,
    sampled: Instant,
    previous: Metrics,
    previous_received: u64,
    cpu_ticks: Option<u64>,
    clock_hz: Option<f64>,
    udp_errors: Option<u64>,
}

impl Probe {
    pub fn new() -> Self {
        let clock_hz = std::process::Command::new("getconf")
            .arg("CLK_TCK")
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .and_then(|text| text.trim().parse::<f64>().ok())
            .filter(|hz| *hz > 0.0);
        Self {
            started: Instant::now(),
            sampled: Instant::now(),
            previous: Metrics::default(),
            previous_received: 0,
            cpu_ticks: cpu_ticks(),
            clock_hz,
            udp_errors: udp_rcvbuf_errors(),
        }
    }

    pub fn print(&mut self, metrics: Metrics, received: u64) {
        let now = Instant::now();
        let seconds = now.duration_since(self.sampled).as_secs_f64().max(0.000001);
        let ticks = cpu_ticks();
        let cpu = match (self.cpu_ticks, ticks, self.clock_hz) {
            (Some(before), Some(after), Some(hz)) => format!(
                "{:.1}",
                100.0 * after.saturating_sub(before) as f64 / hz / seconds
            ),
            _ => "n/a".into(),
        };
        let rss = rss_kib()
            .map(|kib| format!("{:.1}", kib as f64 / 1024.0))
            .unwrap_or_else(|| "n/a".into());
        let drops = self
            .udp_errors
            .zip(udp_rcvbuf_errors())
            .map(|(before, after)| after.saturating_sub(before).to_string())
            .unwrap_or_else(|| "n/a".into());
        println!(
            "METRICS elapsed_s={:.1} received={} consumed={} rows={} skipped={} invalid={} queue={}/{} queue_peak={} received_per_s={:.0} rows_per_s={:.0} cpu_pct={} rss_mib={} host_udp_rcvbuf_errors_delta={}",
            now.duration_since(self.started).as_secs_f64(),
            received,
            metrics.events_consumed,
            metrics.rows_written,
            metrics.skipped_events,
            metrics.invalid_events,
            metrics.queue_current,
            metrics.queue_capacity,
            metrics.queue_peak,
            received.saturating_sub(self.previous_received) as f64 / seconds,
            metrics
                .rows_written
                .saturating_sub(self.previous.rows_written) as f64
                / seconds,
            cpu,
            rss,
            drops
        );
        self.sampled = now;
        self.previous = metrics;
        self.previous_received = received;
        self.cpu_ticks = ticks;
    }
}

fn cpu_ticks() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The parenthesized process name may contain spaces or parentheses.
    let (_, fields) = stat.rsplit_once(')')?;
    let fields: Vec<_> = fields.split_whitespace().collect();
    Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
}

fn rss_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmRSS:")?
                .split_whitespace()
                .next()?
                .parse()
                .ok()
        })
}

fn udp_rcvbuf_errors() -> Option<u64> {
    let snmp = std::fs::read_to_string("/proc/net/snmp").ok()?;
    let mut udp = snmp.lines().filter(|line| line.starts_with("Udp:"));
    let column = udp
        .next()?
        .split_whitespace()
        .position(|name| name == "RcvbufErrors")?;
    udp.next()?.split_whitespace().nth(column)?.parse().ok()
}
