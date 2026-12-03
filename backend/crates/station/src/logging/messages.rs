//! Message recording in the session's single `messages/messages.csv` file.
//!
//! Columns, in order: `instant,from,to,board,source,severity,message`.
//! There is no header.
//! `board` identifies the board that emitted the message; `source` preserves
//! the received TCP message's `origin`, including file and line when present.
//!
//! This component owns a `software_core::logger::CsvFile` and formats rows.

use std::path::Path;

use software_core::{
    logger::CsvFile,
    model::{Board, MessageLevel, MessagePacket},
};

use super::{Error, output::flush_if_due};

#[derive(Debug)]
pub(super) struct MessagesLogger {
    pub file: CsvFile,
    pub rows_written: u64,
}

impl MessagesLogger {
    /// Creates and/or opens messages.csv without a header.
    pub fn open(directory: &Path) -> Result<Self, Error> {
        Ok(Self {
            file: CsvFile::create(directory.join("messages/messages.csv"), &[])?,
            rows_written: 0,
        })
    }

    /// `origin` and text are borrowed directly from the received model packet.
    pub fn write(
        &mut self,
        instant: u128,
        board: &Board,
        packet: &MessagePacket,
        severity: MessageLevel,
        threshold: u64,
    ) -> Result<(), Error> {
        self.file
            .row()
            .instant(instant)
            .text(&board.name)
            .text("backend")
            .text(&board.name)
            .text(&packet.origin)
            .text(severity.name())
            .text(&packet.message)
            .end()?;
        self.rows_written += 1;
        flush_if_due(&mut self.file, threshold)?;
        Ok(())
    }
}
