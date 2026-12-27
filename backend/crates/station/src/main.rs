// "Vuestras dudas no hacen más que reforzar mi fe."
// "Your doubts only strengthen my faith."
//
// (A reinterpretation of James 1:3)

//! The station backend: reads its flags, the configuration file and the ADJ,
//! and hands them to [`station::vehicle`], which starts everything else.
//!
//! From `backend/`:
//!
//! ```sh
//! cargo run -p station --release -- --config crates/station/config.json
//! cargo run -p station -- --help
//! ```
//!
//! It stops on Ctrl+C (exit code 0) or on a fatal error (exit code 1), such
//! as a datagram that cannot be decoded, or every frontend gone for longer
//! than the websocket's heartbeat timeout. A fault sent by a board is shown
//! and, unless `--disable-propagate-fault`, sent to every other board too.
//!
//! The ADJ goes into `core::git`'s default folder
//! (`~/.cache/hyperloop-control-station/adj` on Linux), the same one the Go
//! backend uses: whatever was there is replaced by the `--adj-branch` branch.
//! Offline, whatever is in that folder is used, whichever branch it is.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use software_core::adj::{self, Adj, LoadError};
use software_core::git::{self, GitError};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::LevelFilter;

use station::config::{self, ConfigError};
use station::event::{self, Stop};
use station::vehicle::{RunError, StartError, Vehicle};

/// The Hyperloop UPV control station backend.
#[derive(Debug, Parser)]
#[command(about)]
struct Flags {
    /// Configuration file (JSON). It must exist and name the TCP boards.
    #[arg(long, default_value = "config.json")]
    config: PathBuf,

    /// Branch of the ADJ repository to download.
    #[arg(long, default_value = "adjv3-software")]
    adj_branch: String,

    /// Load the ADJ from this directory instead of downloading it.
    /// `--adj-branch` is ignored then.
    #[arg(long)]
    adj_dir: Option<PathBuf>,

    /// Do not send the fault a board sends to the other boards.
    #[arg(long)]
    disable_propagate_fault: bool,

    /// Tracing level: off, error, warn, info, debug or trace. `RUST_LOG`,
    /// when set, takes precedence.
    #[arg(long, default_value = "info")]
    trace: LevelFilter,
}

/// Everything that stops the program before or around [`Vehicle::start`].
#[derive(Debug, thiserror::Error)]
enum MainError {
    #[error(transparent)]
    Config(ConfigError),
    #[error("could not get the ADJ (branch {branch})")]
    Download {
        branch: String,
        #[source]
        source: GitError,
    },
    #[error("the downloaded ADJ has no working directory")]
    NoWorkdir,
    #[error("could not load the ADJ from {path}")]
    Load {
        path: PathBuf,
        #[source]
        source: LoadError,
    },
    #[error("the configuration does not fit the ADJ")]
    Start(#[source] StartError),
    #[error("could not start tokio")]
    Runtime(#[source] std::io::Error),
    #[error(transparent)]
    Run(RunError),
}

fn main() -> ExitCode {
    // Get flags.
    let flags = Flags::parse();

    // Tracing: RUST_LOG if set, otherwise --trace.
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::default().add_directive(flags.trace.into()));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    // Run; any error is traced and exits with 1.
    match run(flags) {
        Ok(code) => code,
        Err(error) => {
            error!(error = %event::full_message(&error), "stopping");
            ExitCode::FAILURE
        }
    }
}

fn run(flags: Flags) -> Result<ExitCode, MainError> {
    // Load config.
    let config = config::load(&flags.config).map_err(MainError::Config)?;
    info!(path = %flags.config.display(), "configuration loaded");

    // Download the ADJ, or load it from --adj-dir.
    let (adj, commit) = match &flags.adj_dir {
        Some(path) => {
            let adj = load_adj(path.clone())?;
            info!(path = %path.display(), boards = adj.pod_data.boards.len(), "local ADJ loaded");
            (adj, "local".to_owned())
        }
        None => download_adj(&flags.adj_branch)?,
    };

    // Propagate faults unless --disable-propagate-fault.
    let propagate_fault = !flags.disable_propagate_fault;
    if !propagate_fault {
        warn!("a board's fault is not sent to the other boards (--disable-propagate-fault)");
    }

    // Check the config against the ADJ.
    let vehicle = Vehicle::new(config, adj, commit, propagate_fault).map_err(MainError::Start)?;

    // Start everything; it runs until Ctrl+C or a fatal error.
    let runtime = tokio::runtime::Runtime::new().map_err(MainError::Runtime)?;
    let stop = runtime.block_on(vehicle.start()).map_err(MainError::Run)?;

    // Exit code: 0 after Ctrl+C, 1 otherwise.
    match stop {
        Stop::Requested => {
            info!("stopped");
            Ok(ExitCode::SUCCESS)
        }
        Stop::Fatal(notice) => {
            info!(reason = %notice.text, "stopped after a fatal error");
            Ok(ExitCode::FAILURE)
        }
        Stop::NetGone => {
            error!("network transports stopped on their own");
            Ok(ExitCode::FAILURE)
        }
    }
}

/// Downloads `branch` of the ADJ and loads it, with its commit.
///
/// `update_adj` blocks while downloading (network and disk), so it is called
/// before tokio starts.
fn download_adj(branch: &str) -> Result<(Adj, String), MainError> {
    let download = |source| MainError::Download {
        branch: branch.to_owned(),
        source,
    };
    let commit = git::update_adj(None, branch).map_err(download)?;

    // `update_adj` does not return the folder; it is read from the repository.
    let repo = git::open_repo(None).map_err(download)?;
    let path = repo.workdir().ok_or(MainError::NoWorkdir)?.to_path_buf();

    let adj = load_adj(path.clone())?;
    info!(
        branch,
        %commit,
        path = %path.display(),
        boards = adj.pod_data.boards.len(),
        "ADJ loaded"
    );
    Ok((adj, commit))
}

fn load_adj(path: PathBuf) -> Result<Adj, MainError> {
    adj::load_from_dir(&path).map_err(|source| MainError::Load { path, source })
}

// <-- Hall of Fame -->
// <-- Go Backend -->
// H09 -- Zürich    -- PM Juan Martínez, Marc Sanchis                      -- Winners
// H10 -- Groningen -- PM Marc Sanchis, Joan Física   					   -- 3rd Place
// H11 -- Groningen -- PM Alejandro González, Javier Ribal, Vasyl Klymenko -- 2nd Place
//
// <-- Rust Backend -->
// H12 -- Zürich    -- PM Javier Ribal, Pau Minguet, Gazi Halawani         -- ???
