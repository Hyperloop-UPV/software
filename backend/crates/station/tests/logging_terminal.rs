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
    web: Option<SocketAddr>,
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
        Self::start_config(tcp_port, false)
    }

    fn start_config(tcp_port: Option<u16>, web: bool) -> Result<Self, Box<dyn std::error::Error>> {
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
            .args(
                web.then_some(["--web-bind", "127.0.0.1:0"])
                    .into_iter()
                    .flatten(),
            )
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
            web: None,
            _temp: temp,
        };
        program.wait_line("READY ")?;
        if web {
            let line = program.wait_line("WEB http://")?;
            program.web = Some(
                line.trim_start_matches("WEB http://")
                    .trim_end_matches("/logging-test")
                    .parse()?,
            );
        }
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
    for (row, (id, name, parameters)) in rows.iter().zip([
        (1001, "Brake", json!([])),
        (
            1002,
            "Duty",
            json!([{"id":3010,"alias":"duty_command","value":75.0}]),
        ),
        (
            1003,
            "Enable",
            json!([{"id":3011,"alias":"enable_command","value":true}]),
        ),
        (
            1004,
            "Mode",
            json!([{"id":3012,"alias":"mode_command","value":1.0}]),
        ),
    ]) {
        let fields = csv_fields(row);
        assert_eq!(fields.len(), 7);
        fields[0].parse::<u128>()?;
        assert_eq!(&fields[1..5], ["backend", "LCU", &id.to_string(), name]);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&fields[5])?,
            parameters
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

fn csv_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => {
                fields.push(std::mem::take(&mut field));
            }
            _ => field.push(c),
        }
    }
    fields.push(field);
    fields
}

struct WebClient {
    sender: std::sync::Arc<
        tokio::sync::Mutex<
            futures_util::stream::SplitSink<
                tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
                tokio_tungstenite::tungstenite::Message,
            >,
        >,
    >,
    reader: futures_util::stream::SplitStream<
        tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    >,
    heartbeat: tokio::task::JoinHandle<()>,
}

impl WebClient {
    async fn connect(addr: SocketAddr) -> Result<Self, Box<dyn std::error::Error>> {
        use futures_util::{SinkExt, StreamExt};
        let stream = tokio::time::timeout(WAIT, tokio::net::TcpStream::connect(addr)).await??;
        let (socket, _) = tokio::time::timeout(
            WAIT,
            tokio_tungstenite::client_async(format!("ws://{addr}/backend/ws"), stream),
        )
        .await??;
        let (writer, reader) = socket.split();
        let sender = std::sync::Arc::new(tokio::sync::Mutex::new(writer));
        let ping = sender.clone();
        let heartbeat = tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(100));
            loop {
                tick.tick().await;
                if ping
                    .lock()
                    .await
                    .send(tokio_tungstenite::tungstenite::Message::Text(
                        json!({"topic":"connection/heartbeat","payload":{}})
                            .to_string()
                            .into(),
                    ))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let result = Self {
            sender,
            reader,
            heartbeat,
        };
        result
            .send("logger/response", json!({"subscribe":true}))
            .await?;
        result
            .send("backend/message", json!({"subscribe":true}))
            .await?;
        Ok(result)
    }

    async fn send(&self, topic: &str, payload: serde_json::Value) -> TestResult {
        use futures_util::SinkExt;
        tokio::time::timeout(
            WAIT,
            self.sender
                .lock()
                .await
                .send(tokio_tungstenite::tungstenite::Message::Text(
                    json!({"topic":topic,"payload":payload}).to_string().into(),
                )),
        )
        .await??;
        Ok(())
    }

    async fn receive(
        &mut self,
        topic: &str,
        matches: impl Fn(&serde_json::Value) -> bool,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        use futures_util::StreamExt;
        tokio::time::timeout(WAIT, async {
            while let Some(frame) = self.reader.next().await {
                if let tokio_tungstenite::tungstenite::Message::Text(text) = frame? {
                    let message: serde_json::Value = serde_json::from_str(&text)?;
                    if message["topic"] == topic && matches(&message["payload"]) {
                        return Ok(message["payload"].clone());
                    }
                }
            }
            Err("socket closed before expected message".into())
        })
        .await?
    }

    async fn close(&mut self) -> TestResult {
        use futures_util::SinkExt;
        self.heartbeat.abort();
        tokio::time::timeout(WAIT, self.sender.lock().await.close()).await??;
        Ok(())
    }
}
impl Drop for WebClient {
    fn drop(&mut self) {
        self.heartbeat.abort();
    }
}

fn session_directory(program: &Program) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let root = program._temp.path().join("logs/logger");
    let run = fs::read_dir(root)?
        .next()
        .ok_or("missing backend run")??
        .path();
    let mut sessions = fs::read_dir(run)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|name| name != "others"))
        .collect::<Vec<_>>();
    sessions.sort();
    sessions.pop().ok_or_else(|| "missing session".into())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_controls_record_selection_orders_stop_and_disconnect() -> TestResult {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.2:0").await?;
    let mut program = Program::start_config(Some(listener.local_addr()?.port()), true)?;
    let (mut peer, _) = tokio::time::timeout(WAIT, listener.accept()).await??;
    let addr = program.web.ok_or("missing web address")?;
    // The test page is served by the same HTTP listener as the WS endpoint.
    let mut http = tokio::net::TcpStream::connect(addr).await?;
    http.write_all(
        format!("GET /logging-test HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )
    .await?;
    let mut body = String::new();
    tokio::time::timeout(WAIT, http.read_to_string(&mut body)).await??;
    assert!(body.starts_with("HTTP/1.1 200"));
    assert!(body.contains("Iniciar logging") && body.contains("logger/variables"));
    let mut client = WebClient::connect(addr).await?;
    client.receive("logger/response", |p| p == false).await?;
    client
        .send("logger/variables", json!(["LCU/missing"]))
        .await?;
    client.send("logger/enable", json!(true)).await?;
    client
        .receive("backend/message", |p| {
            p["text"]
                .as_str()
                .is_some_and(|s| s.contains("Cannot start"))
        })
        .await?;
    assert!(session_directory(&program).is_err());
    client.send("logger/variables", json!(["LCU/3000"])).await?;
    client.send("logger/enable", json!(true)).await?;
    client.receive("logger/response", |p| p == true).await?;
    let first = session_directory(&program)?;
    client.send("logger/variables", json!(["LCU/3001"])).await?;
    program.send_data(8)?;
    program.wait_received(8)?;
    client.send("order/send", json!({"id":1002,"fields":{"duty_command":{"value":75,"isEnabled":true,"type":"uint32"}}})).await?;
    client
        .receive("backend/message", |p| {
            p["text"]
                .as_str()
                .is_some_and(|s| s.contains("ORDER SENT id=1002"))
        })
        .await?;
    let mut bytes = [0; 6];
    tokio::time::timeout(WAIT, peer.read_exact(&mut bytes)).await??;
    assert_eq!(bytes, [0xea, 3, 75, 0, 0, 0]);
    client.send("logger/enable", json!(false)).await?;
    client.receive("logger/response", |p| p == false).await?;
    assert_eq!(
        fs::read_to_string(first.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        8
    );
    assert!(!first.join("data/LCU/enabled.csv").exists());
    let metadata: serde_json::Value =
        serde_json::from_slice(&fs::read(first.join("logger_settings.json"))?)?;
    assert_eq!(metadata["selected_variables"], json!(["LCU/3000"]));
    let orders = fs::read_to_string(first.join("order/order.csv"))?;
    assert_eq!(orders.lines().count(), 1);
    let fields = csv_fields(orders.trim_end());
    assert_eq!(fields.len(), 7);
    assert_eq!(&fields[1..5], ["backend", "LCU", "1002", "Duty"]);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&fields[5])?,
        json!([{"id":3010,"alias":"duty_command","value":75.0}])
    );
    // No recording while stopped, despite a live event receiver.
    program.send_data(4)?;
    program.wait_received(12)?;
    assert_eq!(
        fs::read_to_string(first.join("data/LCU/speed.csv"))?
            .lines()
            .count(),
        8
    );
    // A distinct second avoids the specified same-second replacement policy.
    tokio::time::sleep(Duration::from_millis(1050)).await;
    client.send("logger/enable", json!(true)).await?;
    client.receive("logger/response", |p| p == true).await?;
    let second = session_directory(&program)?;
    assert_ne!(first, second);
    program.send_data(4)?;
    program.wait_received(16)?;
    client.close().await?;
    let stopped = program.wait_line("STOPPED ")?;
    // The requested stop above may still be queued on stdout; find Emergency.
    if !stopped.contains("reason=Emergency") {
        assert!(program.wait_line("STOPPED ")?.contains("reason=Emergency"));
    }
    assert!(!second.join("data/LCU/speed.csv").exists());
    assert_eq!(
        fs::read_to_string(second.join("data/LCU/enabled.csv"))?
            .lines()
            .count(),
        4
    );
    assert!(program.child.try_wait()?.is_none());
    // Reconnection works without restarting the backend. Empty selection is
    // explicit and still permits recording order/message/protection events.
    let mut reconnected = WebClient::connect(addr).await?;
    reconnected
        .receive("logger/response", |p| p == false)
        .await?;
    tokio::time::sleep(Duration::from_millis(1050)).await;
    reconnected.send("logger/variables", json!([])).await?;
    reconnected.send("logger/enable", json!(true)).await?;
    reconnected
        .receive("logger/response", |p| p == true)
        .await?;
    let third = session_directory(&program)?;
    assert!(
        !third.join("data/LCU/speed.csv").exists() && !third.join("data/LCU/enabled.csv").exists()
    );
    reconnected.send("logger/enable", json!(false)).await?;
    reconnected
        .receive("logger/response", |p| p == false)
        .await?;
    program.command("3")?;
    program.wait_line("CLOSED ")?;
    assert!(program.exit_status()?.success());
    Ok(())
}
