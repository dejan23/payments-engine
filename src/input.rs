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
            // With CSV quoting on, a quote that is never closed would swallow
            // the rows after it. No field here needs one, so `clean` just
            // removes the quotes around a field.
            .quoting(false)
            .from_reader(input);
        let mut headers = reader.headers().map_err(RunError::Read)?.clone();
        clean(&mut headers);
        check_columns(&headers)?;
        Ok(Self {
            reader,
            headers,
            record: StringRecord::new(),
        })
    }

    fn parse(&mut self) -> Result<Transaction, RecordError> {
        clean(&mut self.record);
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

/// Removes padding and quotes around every field.
fn clean(record: &mut StringRecord) {
    // Cleaning copies the whole row, so only do it when there is a need.
    if record.iter().any(|field| clean_field(field) != field) {
        *record = record.iter().map(clean_field).collect();
    }
}

fn clean_field(field: &str) -> &str {
    let field = field.trim();
    field
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .map_or(field, str::trim)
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
