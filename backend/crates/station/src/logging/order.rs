//! Order recording in the session's single `order/order.csv` file.
//!
//! Columns, in order: `instant,from,to,id,name,parameters,timestamp`.
//! `timestamp` is the order's wall-clock time formatted as
//! `YYYY-MM-DDTHH-MM-SS` followed by the applicable `Europe/Madrid` UTC offset
//! (`+01:00` for CET or `+02:00` for CEST).
//! Orders come from event's `OrderSent`, using its TCP confirmation time.
//! `name` comes from the ADJ. `parameters` is a compact JSON array of
//! measurement IDs, aliases and values in one CSV cell. No header.
//!
//! This component owns a `software_core::logger::CsvFile` and formats rows.

use std::path::Path;

use serde::{Serialize, Serializer, ser::SerializeSeq};
use software_core::{
    logger::CsvFile,
    model::{AdjId, Measurement, OrderPacket, PacketDef, PacketType, Value},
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

    /// Serialize the confirmed packet before starting a row, so a parameters serialization
    /// failure cannot leave a partial CSV record. ADJ parameters retain their order.
    pub fn write(
        &mut self,
        time: RecordTime,
        order: &OrderPacket,
        to: &str,
        definition: Option<&PacketDef>,
        threshold: u64,
    ) -> Result<(), Error> {
        let (name, fields) = match definition {
            Some(PacketDef {
                id,
                name,
                packet_type: PacketType::Order(fields),
                ..
            }) if *id == order.id => (name.as_str(), fields.as_slice()),
            None if order.id == AdjId(0) => ("Fault", &[][..]),
            _ => return Err(Error::UnexpectedPacketType(order.id)),
        };
        if fields.len() != order.values.len() {
            return Err(Error::MeasurementCount(order.id));
        }
        let parameters = serde_json::to_string(&Parameters {
            fields,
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
            .text(name)
            .text(&parameters)
            .text(&timestamp)
            .end()?; // validates row and ends it
        self.rows_written += 1;
        flush_if_due(&mut self.file, threshold)?;
        Ok(())
    }
}

/// A borrowed JSON view keeps logging's representation out of core's model
/// and avoids copying packet values or building an intermediate JSON tree.
struct Parameters<'a> {
    fields: &'a [Measurement],
    values: &'a [Value],
}

impl Serialize for Parameters<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(Some(self.fields.len()))?;
        for (field, value) in self.fields.iter().zip(self.values) {
            sequence.serialize_element(&Parameter {
                id: field.id.0,
                alias: &field.alias,
                value,
            })?;
        }
        sequence.end()
    }
}

#[derive(Serialize)]
struct Parameter<'a> {
    id: u16,
    alias: &'a str,
    #[serde(serialize_with = "serialize_value")]
    value: &'a Value,
}

fn serialize_value<S: Serializer>(value: &Value, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Value::Number(value) if !value.is_finite() => {
            Err(serde::ser::Error::custom("non-finite order value"))
        }
        Value::Number(value) => serializer.serialize_f64(*value),
        Value::Bool(value) => serializer.serialize_bool(*value),
        Value::Enum(value) => serializer.serialize_str(value),
    }
}
