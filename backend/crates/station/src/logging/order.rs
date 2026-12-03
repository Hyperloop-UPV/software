//! Order recording in the session's single `order/order.csv` file.
//!
//! Columns, in order: `instant,from,to,order_id,payload,timestamp`.
//! `timestamp` is the order's wall-clock time formatted as
//! `YYYY-MM-DDTHH-MM-SS` followed by the applicable `Europe/Madrid` UTC offset
//! (`+01:00` for CET or `+02:00` for CEST).
//! Orders come from event's `OrderSent`, using its TCP confirmation time.
//! `payload` is the OrderPacket as compact JSON in one CSV cell. No header.
//!
//! This component owns a `software_core::logger::CsvFile` and formats rows.

use std::path::Path;

use serde::{Serialize, Serializer, ser::SerializeSeq};
use software_core::{
    logger::CsvFile,
    model::{OrderPacket, Value},
};

use super::{Error, output::flush_if_due, session::RecordTime};

#[derive(Debug)]
pub(super) struct OrderLogger {
    pub file: CsvFile,
    pub rows_written: u64,
}

impl OrderLogger {
    /// Creates and/or opens the order.csv file
    pub fn open(directory: &Path) -> Result<Self, Error> {
        Ok(Self {
            file: CsvFile::create(directory.join("order/order.csv"), &[])?,
            rows_written: 0,
        })
    }

    /// Serialize the confirmed packet before starting a row, so a payload
    /// failure cannot leave a partial CSV record. Values remain positional.
    pub fn write(
        &mut self,
        time: RecordTime,
        order: &OrderPacket,
        to: &str,
        threshold: u64,
    ) -> Result<(), Error> {
        let payload = serde_json::to_string(&Payload {
            id: order.id.0,
            values: &order.values,
        })
        .map_err(Error::OrderPayload)?;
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
            .int(i64::from(order.id.0))
            .text(&payload)
            .text(&timestamp)
            .end()?; // validates row and ends it
        self.rows_written += 1;
        flush_if_due(&mut self.file, threshold)?;
        Ok(())
    }
}

/// A borrowed JSON view keeps logging's representation out of core's model
/// and avoids copying packet values or building an intermediate JSON tree.
#[derive(Serialize)]
struct Payload<'a> {
    id: u16,
    #[serde(serialize_with = "serialize_values")]
    values: &'a [Value],
}

fn serialize_values<S: Serializer>(values: &[Value], serializer: S) -> Result<S::Ok, S::Error> {
    let mut sequence = serializer.serialize_seq(Some(values.len()))?;
    for value in values {
        match value {
            Value::Number(value) => {
                // JSON has no NaN/infinity; never silently replace a value
                // with null and present that as the packet that was sent.
                if !value.is_finite() {
                    return Err(serde::ser::Error::custom("non-finite order value"));
                }
                sequence.serialize_element(value)?;
            }
            Value::Bool(value) => sequence.serialize_element(value)?,
            Value::Enum(value) => sequence.serialize_element(value)?,
        }
    }
    sequence.end()
}
