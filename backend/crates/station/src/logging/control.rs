//! Private lifecycle requests, independent of the event data channel.
//! The frontend control-channel contract remains the application's concern.

use std::time::SystemTime;

use tokio::sync::oneshot;

use super::{Error, SessionInfo, SessionSelection, StopReason, StopReport};

#[derive(Debug)]
pub(super) enum Control {
    Play {
        selection: SessionSelection,
        reply: oneshot::Sender<Result<SessionInfo, Error>>,
    },
    Stop {
        reason: StopReason,
        at: SystemTime,
        reply: oneshot::Sender<Result<Option<StopReport>, Error>>,
    },
    Shutdown {
        at: SystemTime,
        reply: Option<oneshot::Sender<()>>,
    },
}
