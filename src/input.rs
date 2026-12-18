use std::io::Read;

use csv::StringRecord;

use crate::error::{RecordError, RunError};
use crate::transaction::{RawRecord, Transaction};

/// Larger reads give `SharedLedger` larger batches, which cost less per row.
const BUFFER_BYTES: usize = 64 * 1024;
const COLUMNS: [&str; 4] = ["type", "client", "tx", "amount"];

/// One data row of the input.
pub(crate) struct Row {
    /// Counts from 1, without the header and blank lines.
    pub number: u64,
    pub transaction: Result<Transaction, RecordError>,
}

/// Reads a CSV of transactions one row at a time.
pub(crate) struct Rows<R> {
    reader: csv::Reader<R>,
    headers: StringRecord,
    record: StringRecord,
    number: u64,
}

impl<R: Read> Rows<R> {
    /// Reads the header row and fails if a column is missing.
    pub fn new(input: R) -> Result<Self, RunError> {
        let mut reader = csv::ReaderBuilder::new()
            .trim(csv::Trim::Headers)
            // Dispute rows may leave out the trailing amount column.
            .flexible(true)
            .buffer_capacity(BUFFER_BYTES)
            .from_reader(input);
        let headers = reader.headers().map_err(RunError::Read)?.clone();
        check_columns(&headers)?;
        Ok(Self {
            reader,
            headers,
            record: StringRecord::new(),
            number: 0,
        })
    }

    pub fn input_mut(&mut self) -> &mut R {
        self.reader.get_mut()
    }

    pub fn into_input(self) -> R {
        self.reader.into_inner()
    }

    fn parse(&mut self) -> Result<Transaction, RecordError> {
        // Trimming copies the whole row, so only do it when there is padding.
        if self.record.iter().any(|field| field.trim() != field) {
            self.record.trim();
        }
        if self.record.len() > self.headers.len() {
            return Err(RecordError::TooManyFields);
        }
        let raw: RawRecord = self
            .record
            .deserialize(Some(&self.headers))
            .map_err(|error| RecordError::Unreadable(reason(&error)))?;
        raw.try_into()
    }
}

/// An `Err` item means the input itself failed, and nothing useful follows. A
/// row that cannot be understood is an `Ok` item with an error inside.
impl<R: Read> Iterator for Rows<R> {
    type Item = Result<Row, RunError>;

    fn next(&mut self) -> Option<Self::Item> {
        let transaction = match self.reader.read_record(&mut self.record) {
            Ok(true) => self.parse(),
            Ok(false) => return None,
            Err(error) if error.is_io_error() => return Some(Err(RunError::Read(error))),
            Err(error) => Err(RecordError::Unreadable(reason(&error))),
        };
        self.number += 1;
        Some(Ok(Row {
            number: self.number,
            transaction,
        }))
    }
}

/// Fails on a missing or misspelled header, which would otherwise make every
/// row look malformed. An empty file has no header and no rows, and is fine.
fn check_columns(headers: &csv::StringRecord) -> Result<(), RunError> {
    if headers.is_empty() {
        return Ok(());
    }
    for column in COLUMNS {
        if !headers.iter().any(|header| header == column) {
            return Err(RunError::MissingColumn(column));
        }
    }
    Ok(())
}

/// The cause of a row error without the position the CSV crate adds, because
/// the summary names the row itself.
fn reason(error: &csv::Error) -> String {
    match error.kind() {
        csv::ErrorKind::Utf8 { err, .. } => err.to_string(),
        csv::ErrorKind::Deserialize { err, .. } => err.to_string(),
        _ => error.to_string(),
    }
}
