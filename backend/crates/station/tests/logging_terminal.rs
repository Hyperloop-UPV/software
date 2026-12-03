//! Exercise the built station process, real UDP/event/logging, and terminal I/O.
//! Every wait is bounded and the child is killed on an assertion failure.

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, UdpSocket},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitStatus, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;

type TestResult = Result<(), Box<dyn std::error::Error>>;
const WAIT: Duration = Duration::from_secs(10);

struct Program {
    child: Child,
    input: Option<ChildStdin>,
    lines: mpsc::Receiver<String>,
    output: Vec<String>,
    readers: Vec<thread::JoinHandle<()>>,
    addr: SocketAddr,
    _temp: tempfile::TempDir,
}

fn adj_fixture(root: &Path) -> TestResult {
    fs::create_dir_all(root.join("boards/LCU"))?;
    for (name, value) in [
        ("boards.json", json!({"LCU":"boards/LCU/LCU.json"})),
        (
            "general_info.json",
            json!({"ports":{"UDP":50400},"addresses":{"backend":"127.0.0.1"},"message_ids":{"info":1,"fault":2,"warning":3,"panic":4},"protectionTypes":{}}),
        ),
        (
            "boards/LCU/LCU.json",
            json!({"board_id":1,"mac":"00:00:00:00:00:01","board_ip":"127.0.0.2","measurements":["LCU_measurements.json"],"packets":["packets.json"]}),
        ),
        (
            "boards/LCU/LCU_measurements.json",
            json!([
                {"id":3000,"alias":"speed","name":"Speed","type":"float32","displayUnits":"m/s"},
                {"id":3001,"alias":"enabled","name":"Enabled","type":"bool"},
                {"id":3010,"alias":"duty_command","name":"Duty command","type":"uint32"},
                {"id":3011,"alias":"enable_command","name":"Enable command","type":"bool"},
                {"id":3012,"alias":"mode_command","name":"Mode command","type":"enum","enumValues":["Idle","Running"]}
            ]),
        ),
        (
            "boards/LCU/packets.json",
            json!([
                {"id":1000,"name":"Telemetry","type":"data","variables":["speed","enabled"]},
                {"id":1001,"name":"Brake","type":"order","variables":[]},
                {"id":1002,"name":"Duty","type":"order","variables":["duty_command"]},
                {"id":1003,"name":"Enable","type":"order","variables":["enable_command"]},
                {"id":1004,"name":"Mode","type":"order","variables":["mode_command"]}
            ]),
        ),
    ] {
        fs::write(root.join(name), serde_json::to_vec_pretty(&value)?)?;
    }
    Ok(())
}

impl Program {
    fn start() -> Result<Self, Box<dyn std::error::Error>> {
        Self::start_with_tcp(None)
    }

    fn start_with_tcp(tcp_port: Option<u16>) -> Result<Self, Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let adj = temp.path().join("adj");
        adj_fixture(&adj)?;
        if let Some(port) = tcp_port {
            let general = adj.join("general_info.json");
            let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&general)?)?;
            value["ports"]["TCP_SERVER"] = json!(port);
            value["ports"]["TCP_CLIENT"] = json!(0);
            fs::write(general, serde_json::to_vec(&value)?)?;
        }
        let reservation = UdpSocket::bind("127.0.0.1:0")?;
        let addr = reservation.local_addr()?;
        drop(reservation);
        let mut child = Command::new(env!("CARGO_BIN_EXE_station"))
            .env(
                "STATION_TCP_BOARDS",
                if tcp_port.is_some() { "LCU" } else { "" },
            )
            .args(["--adj-dir"])
            .arg(adj)
            .arg("--log-dir")
            .arg(temp.path().join("logs"))
            .args(["--bind", &addr.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take();
        let stdout = child.stdout.take().ok_or("stdout unavailable")?;
        let stderr = child.stderr.take().ok_or("stderr unavailable")?;
        let (sender, lines) = mpsc::channel();
        let other_sender = sender.clone();
        let readers = vec![
            thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if sender.send(line).is_err() {
                        break;
                    }
                }
            }),
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if other_sender.send(format!("stderr: {line}")).is_err() {
                        break;
                    }
                }
            }),
        ];
        let mut program = Self {
            child,
            input,
            lines,
            output: vec![],
            readers,
            addr,
            _temp: temp,
        };
        program.wait_line("READY ")?;
        Ok(program)
    }

    fn command(&mut self, command: &str) -> TestResult {
        let input = self.input.as_mut().ok_or("stdin already closed")?;
        writeln!(input, "{command}")?;
        input.flush()?;
        Ok(())
    }

    fn wait_line(&mut self, prefix: &str) -> Result<String, Box<dyn std::error::Error>> {
        let deadline = Instant::now() + WAIT;
        loop {
            let line = self
                .lines
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|error| {
                    format!("waiting for {prefix:?}: {error}; output: {:?}", self.output)
                })?;
            self.output.push(line.clone());
            if line.starts_with(prefix) {
                return Ok(line);
            }
        }
    }

    fn start_recording(&mut self) -> Result<PathBuf, Box<dyn std::error::Error>> {
        self.command("1")?;
        let line = self.wait_line("RECORDING ")?;
        Ok(line
            .split_once(" directory=")
            .ok_or("missing session path")?
            .1
            .into())
    }

    fn send_data(&self, count: u16) -> TestResult {
        let socket = UdpSocket::bind("127.0.0.1:0")?;
        for n in 0..count {
            let mut datagram = 1000u16.to_le_bytes().to_vec();
            datagram.extend((f32::from(n) + 0.5).to_le_bytes());
            datagram.push(u8::from(n % 2 == 0));
            socket.send_to(&datagram, self.addr)?;
        }
        Ok(())
    }

    fn wait_received(&mut self, minimum: u64) -> TestResult {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            let line = self.wait_line("METRICS ")?;
            if metric(&line, "received").is_some_and(|count| count >= minimum) {
                return Ok(());
            }
        }
        Err(format!("did not receive {minimum} events: {:?}", self.output).into())
    }

    fn exit_status(&mut self) -> Result<ExitStatus, Box<dyn std::error::Error>> {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err(format!("station did not exit: {:?}", self.output).into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.input.take();
        for reader in self.readers.drain(..) {
            let _ = reader.join();
        }
    }
}

fn metric(line: &str, name: &str) -> Option<u64> {
    line.split_whitespace().find_map(|field| {
        let (key, value) = field.split_once('=')?;
        (key == name).then(|| value.parse().ok()).flatten()
    })
}

#[test]
fn terminal_start_stop_restart_and_exit_persist_real_udp_rows() -> TestResult {
    let mut program = Program::start()?;
    let first = program.start_recording()?;
    program.send_data(64)?;
    program.wait_received(64)?;
    program.command("2")?;
    let stopped = program.wait_line("STOPPED ")?;
    assert!(stopped.contains("reason=Requested"));
    let speeds = fs::read_to_string(first.join("data/LCU/speed.csv"))?;
    let enabled = fs::read_to_string(first.join("data/LCU/enabled.csv"))?;
    assert_eq!(speeds.lines().count(), 64);
    assert_eq!(enabled.lines().count(), 64);
    for row in speeds.lines() {
        assert_eq!(row.split(',').count(), 4);
        row.split(',')
            .next()
            .ok_or("missing instant")?
            .parse::<u128>()?;
    }
    assert!(speeds.ends_with(",LCU,backend,63.5\n"));
    assert!(enabled.ends_with(",LCU,backend,false\n"));
    let metadata: serde_json::Value =
        serde_json::from_slice(&fs::read(first.join("logger_settings.json"))?)?;
    assert_eq!(
        metadata["selected_variables"],
        json!(["LCU/speed", "LCU/enabled"])
    );

    program.send_data(8)?;
    program.wait_received(72)?;
    assert_eq!(
        fs::read_to_string(first.join("data/LCU/speed.csv"))?,
        speeds
    );
    let second = program.start_recording()?;
    program.send_data(16)?;
    program.wait_received(88)?;
    program.command("3")?;
    program.wait_line("CLOSED ")?;
    assert!(program.exit_status()?.success());
    assert_eq!(
        fs::read_to_string(second.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        16
    );
    let final_metrics = program
        .output
        .iter()
        .rev()
        .find(|line| line.starts_with("METRICS "))
        .ok_or("no metrics")?;
    assert_eq!(metric(final_metrics, "received"), Some(88));
    assert_eq!(metric(final_metrics, "consumed"), Some(88));
    assert_eq!(metric(final_metrics, "rows"), Some(160));
    Ok(())
}

#[test]
fn eof_closes_an_active_session() -> TestResult {
    let mut program = Program::start()?;
    let session = program.start_recording()?;
    program.send_data(8)?;
    program.wait_received(8)?;
    program.input.take();
    program.wait_line("CLOSED ")?;
    assert!(program.exit_status()?.success());
    assert_eq!(
        fs::read_to_string(session.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        8
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn ctrl_c_exits_even_when_stdin_is_still_open() -> TestResult {
    let mut program = Program::start()?;
    let session = program.start_recording()?;
    program.send_data(8)?;
    program.wait_received(8)?;
    assert!(
        Command::new("kill")
            .args(["-INT", &program.child.id().to_string()])
            .status()?
            .success()
    );
    program.wait_line("CLOSED ")?;
    assert!(program.exit_status()?.success());
    assert_eq!(
        fs::read_to_string(session.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        8
    );
    Ok(())
}

#[test]
fn a_fatal_decode_error_closes_the_session_and_exits_with_failure() -> TestResult {
    let mut program = Program::start()?;
    program.start_recording()?;
    UdpSocket::bind("127.0.0.1:0")?.send_to(&[0xFF], program.addr)?;
    program.wait_line("CLOSED ")?;
    assert!(!program.exit_status()?.success());
    Ok(())
}

#[test]
fn terminal_orders_reach_tcp_and_are_logged_after_success() -> TestResult {
    let listener = TcpListener::bind("127.0.0.2:0")?;
    listener.set_nonblocking(true)?;
    let mut program = Program::start_with_tcp(Some(listener.local_addr()?.port()))?;
    let deadline = Instant::now() + WAIT;
    let mut peer = loop {
        match listener.accept() {
            Ok((peer, _)) => break peer,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err("TCP did not connect".into());
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error.into()),
        }
    };
    peer.set_read_timeout(Some(WAIT))?;
    let session = program.start_recording()?;
    for (command, id, expected) in [
        ("order 1001", 1001, vec![0xe9, 0x03]),
        ("order 1002 75", 1002, vec![0xea, 0x03, 75, 0, 0, 0]),
        ("order 1003 true", 1003, vec![0xeb, 0x03, 1]),
        ("order 1004 1", 1004, vec![0xec, 0x03, 1]),
    ] {
        program.command(command)?;
        program.wait_line(&format!("ORDER SENT id={id} board=LCU"))?;
        let mut bytes = vec![0; expected.len()];
        peer.read_exact(&mut bytes)?;
        assert_eq!(bytes, expected);
    }
    program.command("2")?;
    program.wait_line("STOPPED ")?;
    let csv = fs::read_to_string(session.join("order/order.csv"))?;
    let rows: Vec<_> = csv.lines().collect();
    assert_eq!(rows.len(), 4, "{csv}");
    for (row, (id, values)) in rows.iter().zip([
        (1001, "[]"),
        (1002, "[75.0]"),
        (1003, "[true]"),
        (1004, "[1.0]"),
    ]) {
        let payload = format!("\"{{\"\"id\"\":{id},\"\"values\"\":{values}}}\"");
        assert!(
            row.contains(&format!(",backend,LCU,{id},{payload},")),
            "{row}"
        );
        assert!(
            row.split(',')
                .next()
                .ok_or("missing instant")?
                .parse::<u128>()
                .is_ok()
        );
    }
    program.command("3")?;
    program.wait_line("CLOSED ")?;
    assert!(program.exit_status()?.success());
    Ok(())
}

#[test]
fn rejected_and_offline_orders_do_not_create_csv_rows() -> TestResult {
    let mut program = Program::start()?;
    let session = program.start_recording()?;
    for command in [
        "order 65535",
        "order 1000",
        "order 1002",
        "order 1002 -1",
        "order 1002 1.5",
        "order 1002 NaN",
        "order 1002 4294967296",
        "order 1003 yes",
        "order 1004 2",
    ] {
        program.command(command)?;
        program.wait_line("stderr: ORDER REJECTED ")?;
    }
    program.command("order 1002 75")?;
    program.wait_line("ORDER FAILED id=1002: TCP not available")?;
    program.command("2")?;
    program.wait_line("STOPPED ")?;
    assert!(fs::read_to_string(session.join("order/order.csv"))?.is_empty());
    program.command("3")?;
    program.wait_line("CLOSED ")?;
    assert!(program.exit_status()?.success());
    Ok(())
}

#[test]
fn a_disconnected_tcp_board_fails_without_logging_an_order() -> TestResult {
    // Reserve the TCP address without listening: no other test can take it.
    let offline = tokio::net::TcpSocket::new_v4()?;
    offline.bind("127.0.0.2:0".parse()?)?;
    let mut program = Program::start_with_tcp(Some(offline.local_addr()?.port()))?;
    let session = program.start_recording()?;
    program.command("order 1002 75")?;
    program.wait_line("ORDER FAILED id=1002:")?;
    program.command("2")?;
    program.wait_line("STOPPED ")?;
    assert!(fs::read_to_string(session.join("order/order.csv"))?.is_empty());
    program.command("3")?;
    program.wait_line("CLOSED ")?;
    assert!(program.exit_status()?.success());
    Ok(())
}
