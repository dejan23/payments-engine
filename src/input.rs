use std::io::Read;

use csv::StringRecord;

use crate::error::{RecordError, RunError};
use crate::transaction::{RawRecord, Transaction};

const COLUMNS: [&str; 4] = ["type", "client", "tx", "amount"];

/// Reads a CSV of transactions one row at a time.
pub struct TransactionReader<R> {
    reader: csv::Reader<R>,
    headers: StringRecord,
    /// The current row, reused so that rows do not each need their own memory.
    record: StringRecord,
}

impl<R: Read> TransactionReader<R> {
    /// Reads the header row and fails unless it names every column once.
    pub fn new(input: R) -> Result<Self, RunError> {
        let mut reader = csv::ReaderBuilder::new()
            // Dispute rows may leave out the trailing amount column.
            .flexible(true)
            .from_reader(input);
        let mut headers = reader.headers().map_err(RunError::Read)?.clone();
        // Checked first, because trimming would remove a break at the edge.
        if has_line_break(&headers) {
            return Err(RunError::HeaderLineBreak);
        }
        headers.trim();
        check_columns(&headers)?;
        Ok(Self {
            reader,
            headers,
            record: StringRecord::new(),
        })
    }

    fn parse(&mut self) -> Result<Transaction, RecordError> {
        if has_line_break(&self.record) {
            return Err(RecordError::LineBreak);
        }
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

/// Gives one item per data row. The outer error means the input itself failed
/// and reading has to stop, the inner one that just this row is malformed.
impl<R: Read> Iterator for TransactionReader<R> {
    type Item = Result<Result<Transaction, RecordError>, RunError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.reader.read_record(&mut self.record) {
            Ok(true) => Some(Ok(self.parse())),
            Ok(false) => None,
            Err(error) if error.is_io_error() => Some(Err(RunError::Read(error))),
            Err(error) => Some(Ok(Err(RecordError::Unreadable(reason(&error))))),
        }
    }
}

/// Fails on a missing, misspelled or repeated column, which would otherwise make
/// every row look malformed. Other columns are ignored. An empty file has no
/// header and no rows, and is fine.
fn check_columns(headers: &StringRecord) -> Result<(), RunError> {
    if headers.is_empty() {
        return Ok(());
    }
    for column in COLUMNS {
        match headers.iter().filter(|header| *header == column).count() {
            0 => return Err(RunError::MissingColumn(column)),
            1 => {}
            _ => return Err(RunError::DuplicateColumn(column)),
        }
    }
    Ok(())
}

/// Only a quoted field can contain a line break. No transaction needs one, and
/// an unclosed quote pulls the rows after it into the field, so accepting it
/// could lose those rows without a word.
fn has_line_break(record: &StringRecord) -> bool {
    record
        .as_slice()
        .bytes()
        .any(|byte| matches!(byte, b'\n' | b'\r'))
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
