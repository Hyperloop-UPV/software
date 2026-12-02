//! Order recording in the session's single `order/order.csv` file.
//!
//! Columns, in order: `instant,from,to,order_id,payload,timestamp`.
//! `timestamp` is the order's wall-clock time formatted as
//! `YYYY-MM-DDTHH-MM-SS` followed by the applicable `Europe/Madrid` UTC offset
//! (`+01:00` for CET or `+02:00` for CEST).
//! Orders are recorded when received from the frontend over WebSocket;
//! `payload` preserves the received JSON as text. There is no header.
//!
//! This component owns a `software_core::logger::CsvFile` and formats rows.

use std::path::Path;

use software_core::{logger::CsvFile, model::AdjId};

use super::{Error, output::flush_if_due, session::RecordTime};

#[derive(Debug)]
pub(super) struct OrderLogger {
    pub file: CsvFile,
}

impl OrderLogger {
    /// Creates and/or opens the order.csv file
    pub fn open(directory: &Path) -> Result<Self, Error> {
        Ok(Self {
            file: CsvFile::create(directory.join("order/order.csv"), &[])?,
        })
    }

    /// Pending input contract: only call with the original frontend JSON.
    /// Writes a complete row in the order.csv file, following this order per columns
    /// instant,from,to,order_id,payload,timestamp
    pub fn write(
        &mut self,
        time: RecordTime,
        id: AdjId,
        to: &str,
        payload: &str,
        threshold: u64,
    ) -> Result<(), Error> {
        let timestamp = time
            .wall_time
            .in_tz("Europe/Madrid")?
            .strftime("%Y-%m-%dT%H-%M-%S%:z")
            .to_string();
        self.file
            .row() // new row
            .instant(time.instant)
            .text("backend") // orders will always come from the backend and never from the boards
            .text(to)
            .int(i64::from(id.0))
            .text(payload)
            .text(&timestamp)
            .end()?; // validates row and ends it
        flush_if_due(&mut self.file, threshold)?;
        Ok(())
    }
}
