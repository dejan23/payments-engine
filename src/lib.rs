//! A small payments engine: it reads a CSV of transactions, keeps one account
//! per client and writes the final balances as CSV.

mod account;
mod engine;
mod error;
mod transaction;

use std::io::{Read, Write};

use rust_decimal::Decimal;

pub use account::Account;
pub use engine::Engine;
pub use error::{LedgerError, RecordError, RunError};
pub use transaction::{Amount, ClientId, RawRecord, Transaction, TxId};

/// What happened during a run, for reporting to the operator.
#[derive(Debug, Default)]
pub struct Summary {
    /// Rows that changed the ledger.
    pub applied: u64,
    /// Rows that were malformed or refused by the ledger.
    pub skipped: u64,
    /// The first few skipped rows with their reason, at most
    /// [`Summary::MAX_SAMPLES`] of them.
    pub samples: Vec<String>,
}

impl Summary {
    pub const MAX_SAMPLES: usize = 10;

    fn skip(&mut self, line: Option<u64>, reason: &dyn std::fmt::Display) {
        self.skipped += 1;
        if self.samples.len() < Self::MAX_SAMPLES {
            self.samples.push(match line {
                Some(line) => format!("line {line}: {reason}"),
                None => reason.to_string(),
            });
        }
    }
}

/// Reads transactions from `input` one row at a time, then writes every
/// account to `output` ordered by client.
///
/// A bad row is skipped and counted. Only a failure to read the input or to
/// write the output stops the run, and in that case nothing has been written.
pub fn run<R: Read, W: Write>(input: R, output: W) -> Result<Summary, RunError> {
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        // Dispute rows may leave out the trailing amount column.
        .flexible(true)
        .from_reader(input);
    let headers = reader.headers().map_err(RunError::Read)?.clone();

    let mut engine = Engine::new();
    let mut summary = Summary::default();
    let mut record = csv::StringRecord::new();

    loop {
        match reader.read_record(&mut record) {
            Ok(true) => {}
            Ok(false) => break,
            Err(error) if error.is_io_error() => return Err(RunError::Read(error)),
            // A CSV error already names its own line.
            Err(error) => {
                summary.skip(None, &error);
                continue;
            }
        }
        let line = record.position().map(csv::Position::line);

        if record.len() > headers.len() {
            summary.skip(line, &RecordError::TooManyFields);
            continue;
        }
        let raw: RawRecord = match record.deserialize(Some(&headers)) {
            Ok(raw) => raw,
            Err(error) => {
                summary.skip(None, &error);
                continue;
            }
        };
        let transaction = match Transaction::try_from(raw) {
            Ok(transaction) => transaction,
            Err(error) => {
                summary.skip(line, &error);
                continue;
            }
        };
        match engine.apply(transaction) {
            Ok(()) => summary.applied += 1,
            Err(error) => summary.skip(line, &error),
        }
    }

    write_accounts(&engine, output).map_err(RunError::Write)?;
    Ok(summary)
}

fn write_accounts<W: Write>(engine: &Engine, output: W) -> Result<(), csv::Error> {
    let mut accounts: Vec<_> = engine.accounts().collect();
    accounts.sort_unstable_by_key(|(client, _)| *client);

    let mut writer = csv::Writer::from_writer(output);
    writer.write_record(["client", "available", "held", "total", "locked"])?;
    for (client, account) in accounts {
        writer.write_record([
            client.to_string(),
            format_balance(account.available()),
            format_balance(account.held()),
            format_balance(account.total()),
            account.is_locked().to_string(),
        ])?;
    }
    writer.flush()?;
    Ok(())
}

/// Drops trailing zeros, and with them any negative zero.
fn format_balance(value: Decimal) -> String {
    value.normalize().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_text(input: &str) -> (String, Summary) {
        let mut output = Vec::new();
        let summary = run(input.as_bytes(), &mut output).unwrap();
        (String::from_utf8(output).unwrap(), summary)
    }

    #[test]
    fn formats_balances_without_trailing_zeros() {
        let format = |text| format_balance(Decimal::from_str_exact(text).unwrap());
        assert_eq!(format("1.5000"), "1.5");
        assert_eq!(format("2.0"), "2");
        assert_eq!(format("0.0001"), "0.0001");
        assert_eq!(format("-8.00"), "-8");
        assert_eq!(format("0.0000"), "0");
        assert_eq!(format("-0.0"), "0");
    }

    #[test]
    fn writes_the_header_even_without_accounts() {
        let (output, summary) = run_text("");
        assert_eq!(output, "client,available,held,total,locked\n");
        assert_eq!((summary.applied, summary.skipped), (0, 0));
    }

    #[test]
    fn reports_skipped_rows_with_their_line() {
        let (output, summary) = run_text(
            "type,client,tx,amount\n\
             deposit,1,1,5\n\
             deposit,1,2,-5\n\
             withdrawal,1,3,9\n",
        );
        assert_eq!(
            output,
            "client,available,held,total,locked\n1,5,0,5,false\n"
        );
        assert_eq!((summary.applied, summary.skipped), (1, 2));
        assert_eq!(
            summary.samples,
            [
                "line 3: amount is not a plain decimal number",
                "line 4: insufficient available funds",
            ]
        );
    }

    #[test]
    fn keeps_only_the_first_few_samples() {
        let mut input = String::from("type,client,tx,amount\n");
        for tx in 0..1000 {
            input.push_str(&format!("resolve,1,{tx},\n"));
        }
        let (_, summary) = run_text(&input);
        assert_eq!(summary.skipped, 1000);
        assert_eq!(summary.samples.len(), Summary::MAX_SAMPLES);
    }

    #[test]
    fn a_row_that_is_not_utf8_is_skipped() {
        let mut input = b"type,client,tx,amount\ndeposit,1,1,5\n".to_vec();
        input.extend_from_slice(b"deposit,1,2,\xff\xfe\n");
        input.extend_from_slice(b"deposit,1,3,2\n");
        let mut output = Vec::new();
        let summary = run(input.as_slice(), &mut output).unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "client,available,held,total,locked\n1,7,0,7,false\n"
        );
        assert_eq!((summary.applied, summary.skipped), (2, 1));
    }

    #[test]
    fn a_failing_reader_stops_the_run_and_writes_nothing() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("connection reset"))
            }
        }
        let mut output = Vec::new();
        assert!(matches!(run(Broken, &mut output), Err(RunError::Read(_))));
        assert!(output.is_empty());
    }
}
