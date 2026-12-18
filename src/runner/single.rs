//! Runs everything on the calling thread.

use std::io::{Read, Write};

use super::{Summary, csv_reader, read_headers, read_rows, write_accounts};
use crate::engine::Engine;
use crate::error::RunError;

/// Reads transactions from `input` one row at a time, then writes every
/// account to `output` ordered by client.
///
/// A bad row is skipped and counted. The run stops if the input cannot be
/// read, has no usable header or the output cannot be written. Output starts
/// only after all input was read, so just a failed write can leave it partial.
pub fn run<R: Read, W: Write>(input: R, output: W) -> Result<Summary, RunError> {
    let mut reader = csv_reader(input, true);
    let headers = read_headers(&mut reader)?;

    let mut engine = Engine::new();
    let mut summary = Summary::default();
    read_rows(&mut reader, &headers, |row, parsed| match parsed {
        Ok(transaction) => match engine.apply(transaction) {
            Ok(()) => summary.applied += 1,
            Err(error) => summary.skip(row, &error),
        },
        Err(error) => summary.skip(row, &error),
    })?;

    write_accounts(engine.accounts(), output).map_err(RunError::Write)?;
    Ok(summary)
}
