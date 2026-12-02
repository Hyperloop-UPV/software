use std::{fs, time::Duration};

use serde_json::json;
use software_core::logger::read_json;

use super::*;
use crate::logging::TimeUnit;

type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

fn config(directory: &Path) -> Config {
    Config {
        logging_path: directory.to_path_buf(),
        time_unit: TimeUnit::Microseconds,
    }
}

#[test]
fn backend_and_session_settings_have_their_own_dates_and_selection() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut run = BackendRun::new_at(
        config(temp.path()),
        "adj-commit",
        "2026-11-27T14:30:00Z".parse()?,
    )?;
    let backend_directory = temp.path().join("logger/2026-11-27T15-30-00");
    assert_eq!(run.directory(), backend_directory);
    assert!(backend_directory.join("others").is_dir());

    let selected = json!({"LCU": ["speed", "temperature"]});
    let clock_origin = Instant::now();
    let session =
        run.prepare_session_at(&selected, "2026-11-27T14:31:05Z".parse()?, clock_origin)?;
    let backend_settings: Value = read_json(backend_directory.join("others").join(SETTINGS_FILE))?;
    let session_settings: Value = read_json(session.directory().join(SETTINGS_FILE))?;
    assert_eq!(
        backend_settings,
        json!({
            "adj_commit_hash": "adj-commit", "time_unit": "us", "date": "2026-11-27T15-30-00"
        })
    );
    assert_eq!(
        session_settings,
        json!({
            "adj_commit_hash": "adj-commit", "time_unit": "us", "date": "2026-11-27T15-31-05",
            "selected_variables": selected
        })
    );
    assert_eq!(session.selected_variables(), &selected);
    assert_eq!(session.settings().date, "2026-11-27T15-31-05");
    for name in ["data", "protections", "order", "messages"] {
        assert!(session.directory().join(name).is_dir());
        assert_eq!(fs::read_dir(session.directory().join(name))?.count(), 0);
    }
    assert_eq!(session.instant_at(clock_origin), Some(0));
    assert_eq!(
        session.instant_at(clock_origin + Duration::from_millis(35)),
        Some(35000)
    );
    if let Some(earlier) = clock_origin.checked_sub(Duration::from_millis(1)) {
        assert_eq!(session.instant_at(earlier), None);
    }
    Ok(())
}

#[test]
fn session_replacement_removes_stale_files_and_keeps_backend_files() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut run = BackendRun::new_at(config(temp.path()), "adj", "2026-07-15T13:30:00Z".parse()?)?;
    // Both calls fall in the same named second, despite different subsecond times.
    let first = run.prepare_session_at(
        json!(["LCU/old"]),
        "2026-07-15T13:31:00.100Z".parse()?,
        Instant::now(),
    )?;
    assert_eq!(first.settings().date, "2026-07-15T15-31-00");
    fs::create_dir(first.directory().join("data/LCU"))?;
    fs::write(first.directory().join("data/LCU/old.csv"), "old data")?;
    let previous_directory = first.directory().to_path_buf();
    drop(first);
    let trace = run.directory().join("others/existing-trace.jsonl");
    fs::write(&trace, "preserve this")?;

    let replacement = run.prepare_session_at(
        json!(["PCU/new"]),
        "2026-07-15T13:31:00.900Z".parse()?,
        Instant::now(),
    )?;
    assert_eq!(replacement.directory(), previous_directory);
    assert!(!replacement.directory().join("data/LCU").exists());
    let settings: Value = read_json(replacement.directory().join(SETTINGS_FILE))?;
    assert_eq!(settings["selected_variables"], json!(["PCU/new"]));
    assert_eq!(fs::read_to_string(trace)?, "preserve this");
    Ok(())
}

#[test]
fn colliding_backend_startups_do_not_share_or_overwrite_a_run() -> TestResult {
    let temp = tempfile::tempdir()?;
    let timestamp: Timestamp = "2026-11-27T14:30:00Z".parse()?;
    let first = BackendRun::new_at(config(temp.path()), "first", timestamp)?;
    let result = BackendRun::new_at(config(temp.path()), "second", timestamp);
    assert!(
        matches!(result, Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::AlreadyExists)
    );
    let settings: Settings = read_json(first.directory().join("others").join(SETTINGS_FILE))?;
    assert_eq!(settings.adj_commit_hash, "first");
    Ok(())
}

#[test]
fn relative_logging_paths_are_resolved_against_the_working_directory() -> TestResult {
    let cwd = std::env::current_dir()?;
    let temp = tempfile::tempdir_in(&cwd)?;
    let relative = temp.path().strip_prefix(&cwd)?;
    let run = BackendRun::new_at(config(relative), "adj", "2026-11-27T14:30:00Z".parse()?)?;
    assert_eq!(
        run.directory(),
        temp.path().join("logger/2026-11-27T15-30-00")
    );
    Ok(())
}

#[test]
fn invalid_selection_does_not_delete_an_existing_session() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut run = BackendRun::new_at(config(temp.path()), "adj", "2026-11-27T14:30:00Z".parse()?)?;
    let timestamp: Timestamp = "2026-11-27T14:31:00Z".parse()?;
    let session = run.prepare_session_at(json!(["speed"]), timestamp, Instant::now())?;
    let settings_file = session.directory().join(SETTINGS_FILE);
    let before = fs::read(&settings_file)?;
    drop(session);
    // A JSON object cannot have an array as a key.
    let invalid = std::collections::BTreeMap::from([(vec![1, 2], "invalid")]);
    assert!(matches!(
        run.prepare_session_at(invalid, timestamp, Instant::now()),
        Err(Error::Selection(_))
    ));
    assert_eq!(fs::read(settings_file)?, before);
    Ok(())
}

#[cfg(unix)]
#[test]
fn session_replacement_does_not_follow_symlinks() -> TestResult {
    let temp = tempfile::tempdir()?;
    let mut run = BackendRun::new_at(config(temp.path()), "adj", "2026-11-27T14:30:00Z".parse()?)?;
    let outside = temp.path().join("outside");
    fs::create_dir(&outside)?;
    fs::write(outside.join("keep.txt"), "keep")?;
    std::os::unix::fs::symlink(&outside, run.directory().join("2026-11-27T15-31-00"))?;
    assert!(matches!(
        run.prepare_session_at(json!([]), "2026-11-27T14:31:00Z".parse()?, Instant::now()),
        Err(Error::InvalidSessionPath(_))
    ));
    assert_eq!(fs::read_to_string(outside.join("keep.txt"))?, "keep");
    Ok(())
}

#[test]
fn directory_errors_include_the_destination() -> TestResult {
    let temp = tempfile::tempdir()?;
    fs::write(
        temp.path().join("logger"),
        "a file cannot contain run directories",
    )?;
    assert!(matches!(
        BackendRun::new_at(config(temp.path()), "adj", "2026-11-27T14:30:00Z".parse()?),
        Err(Error::Io { path, .. }) if path == temp.path().join("logger")
    ));
    Ok(())
}
