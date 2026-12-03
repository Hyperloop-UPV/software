//! Selected measurement CSVs. IDs stay numeric internally; filenames use ADJ aliases.

use std::{collections::HashMap, path::Path};

use software_core::{
    logger::CsvFile,
    model::{AdjId, Board, BoardId, DataPacket, Measurement},
};

use super::{
    Error,
    catalog::Catalog,
    output::{flush_if_due, value_field},
    session::MeasurementKey,
};

#[derive(Debug)]
pub(super) struct DataLogger {
    files: HashMap<BoardId, HashMap<AdjId, CsvFile>>,
    pub rows_written: u64,
}

impl DataLogger {
    /// Open only the selected measurement files, resolving labels once from ADJ.
    pub fn open(
        directory: &Path,
        selected: &[MeasurementKey],
        catalog: &Catalog,
    ) -> Result<Self, Error> {
        let mut files = HashMap::<BoardId, HashMap<AdjId, CsvFile>>::new();
        for variable in selected {
            let measurements = files.entry(variable.board).or_default();
            if let std::collections::hash_map::Entry::Vacant(entry) =
                measurements.entry(variable.measurement_id)
            {
                let board = catalog.board(variable.board)?;
                let measurement = catalog.measurement(variable.board, variable.measurement_id)?;
                let path = directory
                    .join("data")
                    .join(&board.name)
                    .join(format!("{}.csv", measurement.alias));
                entry.insert(CsvFile::create(path, &[])?);
            }
        }
        Ok(Self {
            files,
            rows_written: 0,
        })
    }

    /// Positional packet values are matched with their ADJ measurement definitions.
    pub fn write(
        &mut self,
        instant: u128,
        board: &Board,
        packet: &DataPacket,
        measurements: &[Measurement],
        threshold: u64,
    ) -> Result<(), Error> {
        if measurements.len() != packet.values.len() {
            return Err(Error::MeasurementCount(packet.id));
        }
        if let Some(files) = self.files.get_mut(&board.id) {
            for (measurement, value) in measurements.iter().zip(&packet.values) {
                if let Some(file) = files.get_mut(&measurement.id) {
                    value_field(
                        file.row()
                            .instant(instant)
                            .text(&board.name)
                            .text("backend"),
                        value,
                    )
                    .end()?;
                    self.rows_written += 1;
                    flush_if_due(file, threshold)?;
                }
            }
        }
        Ok(())
    }

    pub fn files_mut(&mut self) -> impl Iterator<Item = &mut CsvFile> {
        self.files
            .values_mut()
            .flat_map(|measurements| measurements.values_mut())
    }

    pub fn into_files(self) -> impl Iterator<Item = CsvFile> {
        self.files
            .into_values()
            .flat_map(|measurements| measurements.into_values())
    }
}
