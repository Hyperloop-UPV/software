//! Protection rows resolved from a received packet and the ADJ definition.
//! The final time field preserves the duration in the ADJ protection definition.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

use software_core::{
    logger::CsvFile,
    model::{Board, BoardId, Measurement, Protection, ProtectionKind, ProtectionPacket, Severity},
};

use super::{
    Error,
    catalog::Catalog,
    output::{flush_if_due, value_field},
};

#[derive(Debug)]
pub(super) struct ProtectionsLogger {
    directory: PathBuf,
    files: HashMap<BoardId, CsvFile>,
    pub rows_written: u64,
}

impl ProtectionsLogger {
    pub fn open(directory: &Path, boards: &[BoardId], catalog: &Catalog) -> Result<Self, Error> {
        let mut logger = Self {
            directory: directory.join("protections"),
            files: HashMap::new(),
            rows_written: 0,
        };
        for &board in boards {
            logger.file(catalog.board(board)?)?;
        }
        Ok(logger)
    }

    fn file(&mut self, board: &Board) -> Result<&mut CsvFile, Error> {
        if let std::collections::hash_map::Entry::Vacant(entry) = self.files.entry(board.id) {
            entry.insert(CsvFile::create(
                self.directory.join(format!("{}.csv", board.name)),
                &[],
            )?);
        }
        self.files.get_mut(&board.id).ok_or(Error::WorkerClosed)
    }

    pub fn write(
        &mut self,
        instant: u128,
        board: &Board,
        packet: &ProtectionPacket,
        measurement: &Measurement,
        protection: &Protection,
        threshold: u64,
    ) -> Result<(), Error> {
        let (kind, first, second) = match protection.kind {
            ProtectionKind::Above { limit } => ("above", limit, None),
            ProtectionKind::Below { limit } => ("below", limit, None),
            ProtectionKind::Equal { target } => ("equal", target, None),
            ProtectionKind::NotEqual { target } => ("not_equal", target, None),
            ProtectionKind::Range { min, max } => ("range", min, Some(max)),
        };
        let severity = match protection.severity {
            Severity::Fault => "fault",
            Severity::Warning => "warning",
        };
        let file = self.file(board)?;
        let row = file
            .row()
            .instant(instant)
            .text(&board.name)
            .text("backend")
            .int(i64::from(packet.id.0))
            .text(severity)
            .text(kind)
            .num(first);
        let row = match second {
            Some(value) => row.num(value),
            None => row.text(""),
        };
        let row = value_field(row.int(i64::from(measurement.id.0)), &packet.value);
        // This is a property of the protection, independent of the session
        // clock and the board's timestamp in the received packet.
        row.text(&format_time(protection.time)).end()?;
        let result = flush_if_due(file, threshold);
        self.rows_written += 1;
        result
    }

    pub fn files_mut(&mut self) -> impl Iterator<Item = &mut CsvFile> {
        self.files.values_mut()
    }
    pub fn into_files(self) -> impl Iterator<Item = CsvFile> {
        self.files.into_values()
    }
}

/// Match the HTTP catalog's units without losing fractional milliseconds.
/// CSVs explicitly write zero where the catalog omits the optional property.
fn format_time(time: Duration) -> String {
    if time.is_zero() {
        return "0".into();
    }
    let ns = time.as_nanos();
    let (value, unit) = if ns.is_multiple_of(1_000_000) {
        (ns / 1_000_000, "ms")
    } else if ns.is_multiple_of(1_000) {
        (ns / 1_000, "us")
    } else {
        (ns, "ns")
    };
    format!("{value}{unit}")
}
