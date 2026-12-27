use super::*;
use serde_json::json;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn example() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("config.json")
}

#[test]
fn the_example_file_holds_the_defaults() -> TestResult {
    let config = load(&example())?;
    assert!(!config.tcp.boards.is_empty());
    // Only the boards differ from the defaults: the file is the reference
    // the operator copies, so it must not drift from the code.
    assert_eq!(config, Config::new(config.tcp.boards.clone()));
    Ok(())
}

#[test]
fn the_dev_file_is_valid() -> TestResult {
    let dev = load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("config-dev.json"))?;
    assert!(!dev.tcp.boards.is_empty());
    Ok(())
}

#[test]
fn only_the_boards_are_required() -> TestResult {
    let config: Config = serde_json::from_value(json!({ "tcp": { "boards": ["LCU"] } }))?;
    assert_eq!(config, Config::new(vec!["LCU".to_owned()]));

    let empty: Config = serde_json::from_value(json!({ "tcp": { "boards": [] } }))?;
    assert!(empty.tcp.boards.is_empty());

    for missing in [
        json!({}),
        json!({ "tcp": {} }),
        json!({ "tcp": { "boards": null } }),
    ] {
        assert!(serde_json::from_value::<Config>(missing).is_err());
    }
    Ok(())
}

#[test]
fn unknown_fields_are_refused_at_every_level() {
    for typo in [
        json!({ "tcp": { "boards": [] }, "propagate_fault": false }),
        json!({ "tcp": { "boards": [], "keepalive_ms": 0 } }),
        json!({ "tcp": { "boards": [] }, "event": { "queues": { "udp_queue": 1 } } }),
        json!({ "tcp": { "boards": [] }, "logging": { "path": "." } }),
    ] {
        assert!(
            serde_json::from_value::<Config>(typo.clone()).is_err(),
            "accepted {typo}"
        );
    }
}

#[test]
fn milliseconds_become_the_modules_own_types() -> TestResult {
    let config: Config = serde_json::from_value(json!({
        "tcp": { "boards": [], "connect_timeout_ms": 7, "heartbeat_ms": 0, "write_timeout_ms": 9 },
        "websocket": { "heartbeat_timeout_ms": 1500 },
        "pipeline": { "data_flush_interval_ms": 20 },
        "logging": { "time_unit": "ms", "logging_path": "/tmp/recordings",
                     "flush_interval_ms": 30, "flush_bytes": 4096 },
        "event": { "fault_timeout_ms": 40, "drain_timeout_ms": 50, "queues": { "udp": 3 } },
        "shutdown_grace_ms": 60
    }))?;

    assert_eq!(config.tcp.connect_timeout(), Duration::from_millis(7));
    assert_eq!(config.tcp.heartbeat(), Duration::ZERO);
    assert_eq!(config.tcp.write_timeout(), Duration::from_millis(9));
    assert_eq!(config.tcp.backoff(), Backoff::new(100, 5000));
    assert_eq!(
        config.websocket.heartbeat_timeout(),
        Duration::from_millis(1500)
    );
    assert_eq!(
        config.pipeline.pipeline_config().data_flush_interval,
        Duration::from_millis(20)
    );
    assert_eq!(
        config.logging.logging_config(),
        logging::Config {
            time_unit: TimeUnit::Milliseconds,
            logging_path: PathBuf::from("/tmp/recordings"),
        }
    );
    let writer = config.logging.writer_options();
    assert_eq!(writer.flush_interval, Duration::from_millis(30));
    assert_eq!(writer.flush_bytes, 4096);
    assert_eq!(config.shutdown_grace(), Duration::from_millis(60));

    let event = config.event.event_config(false);
    assert_eq!(
        event,
        EventConfig {
            udp_queue: 3,
            propagate_fault: false,
            fault_timeout: Duration::from_millis(40),
            drain_timeout: Duration::from_millis(50),
            ..EventConfig::default()
        }
    );
    assert!(config.event.event_config(true).propagate_fault);
    Ok(())
}

#[test]
fn the_defaults_are_those_of_each_module() {
    let config = Config::new(Vec::new());
    assert_eq!(
        config.event.event_config(true),
        EventConfig::default(),
        "event's own default propagates the fault"
    );
    assert_eq!(
        config.pipeline.pipeline_config(),
        pipeline::Config::default()
    );
    assert_eq!(config.logging.logging_config(), logging::Config::default());
    let (writer, default) = (config.logging.writer_options(), WriterOptions::default());
    assert_eq!(
        (writer.flush_interval, writer.flush_bytes),
        (default.flush_interval, default.flush_bytes)
    );
}

#[test]
fn udp_timeout_must_be_at_least_80_ms() -> TestResult {
    let folder = tempfile::tempdir()?;
    let path = folder.path().join("config.json");
    let config =
        |timeout_ms| json!({ "tcp": { "boards": [] }, "udp": { "timeout_ms": timeout_ms } });

    fs::write(&path, config(79).to_string())?;
    assert!(matches!(
        load(&path),
        Err(ConfigError::InvalidValue { field: "udp.timeout_ms", value, .. }) if value == "79"
    ));

    fs::write(&path, config(80).to_string())?;
    assert_eq!(load(&path)?.udp.timeout_ms, 80);
    Ok(())
}

#[test]
fn errors_name_the_file() -> TestResult {
    let folder = tempfile::tempdir()?;

    let missing = folder.path().join("missing.json");
    let error = load(&missing).err().ok_or("a missing file was read")?;
    assert!(matches!(&error, ConfigError::Read { path, .. } if *path == missing));
    assert!(error.to_string().contains("missing.json"));

    let broken = folder.path().join("broken.json");
    fs::write(&broken, "{ \"tcp\": ")?;
    let error = load(&broken).err().ok_or("a broken file was parsed")?;
    assert!(matches!(&error, ConfigError::Parse { path, .. } if *path == broken));
    Ok(())
}

#[test]
fn os_keep_alive_fills_omitted_fields_and_converts_seconds() -> TestResult {
    let config: Config = serde_json::from_value(json!({
        "tcp": { "boards": [], "os_keep_alive": { "time_s": 10 } }
    }))?;

    let keep_alive = config.tcp.os_keep_alive();
    assert!(keep_alive.enable);
    assert_eq!(keep_alive.time, Duration::from_secs(10));
    assert_eq!(keep_alive.interval, Duration::from_secs(5));
    assert_eq!(keep_alive.retries.get(), 2);
    Ok(())
}

#[test]
fn os_keep_alive_refuses_zero_times_and_retries() {
    for field in ["time_s", "interval_s", "retries"] {
        let zero = json!({ "tcp": { "boards": [], "os_keep_alive": { field: 0 } } });
        assert!(
            serde_json::from_value::<Config>(zero.clone()).is_err(),
            "accepted {zero}"
        );
    }
}
