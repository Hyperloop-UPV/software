//! Shared CSV field formatting and explicit close/flush discipline.

use std::io::Write;

use software_core::{
    logger::{CsvFile, Row},
    model::Value,
};

use super::Error;

pub(super) fn flush_if_due(file: &mut CsvFile, threshold: u64) -> Result<(), Error> {
    if file.bytes_since_flush() >= threshold {
        file.flush()?;
    }
    Ok(())
}

pub(super) fn value_field<'a, W: Write>(row: Row<'a, W>, value: &Value) -> Row<'a, W> {
    match value {
        Value::Number(value) => row.num(*value),
        Value::Bool(value) => row.bool(*value),
        Value::Enum(value) => row.text(value),
    }
}

pub(super) fn flush_files<'a, W: Write + 'a>(
    files: impl Iterator<Item = &'a mut CsvFile<W>>,
    threshold: u64,
) -> Vec<Error> {
    let mut errors = Vec::new();
    for file in files {
        if file.bytes_since_flush() >= threshold
            && let Err(error) = file.flush()
        {
            errors.push(error.into());
        }
    }
    errors
}

pub(super) fn close_files<W: Write>(files: impl Iterator<Item = CsvFile<W>>) -> Vec<Error> {
    let mut errors = Vec::new();
    for file in files {
        if let Err(error) = file.close() {
            errors.push(error.into());
        }
    }
    errors
}
