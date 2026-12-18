//! What both runners share: reading rows, writing accounts and the summary.

pub mod multi;
pub mod single;

use std::fmt;
use std::io::{Read, Write};

use csv::StringRecord;
use rust_decimal::Decimal;

use crate::account::Account;
use crate::error::{RecordError, RunError};
use crate::transaction::{ClientId, RawRecord, Transaction};

const COLUMNS: [&str; 4] = ["type", "client", "tx", "amount"];

/// What happened during a run, for reporting to the operator.
#[derive(Debug, Default, PartialEq, Eq)]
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
    const MAX_REASON_CHARS: usize = 200;

    /// `row` counts data rows from 1, so blank lines and the header are not
    /// included.
    fn skip(&mut self, row: u64, reason: &dyn std::fmt::Display) {
        self.skipped += 1;
        if self.samples.len() < Self::MAX_SAMPLES {
            // A reason can quote the bad field, which may be very long.
            let reason: String = reason
                .to_string()
                .chars()
                .take(Self::MAX_REASON_CHARS)
                .collect();
            self.samples.push(format!("row {row}: {reason}"));
        }
    }
}

/// Why a row could not be turned into a transaction.
enum RowError {
    Csv(csv::Error),
    Record(RecordError),
}

impl fmt::Display for RowError {
    /// Leaves out the position the CSV crate adds, because the summary names
    /// the row itself.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Csv(error) => match error.kind() {
                csv::ErrorKind::Utf8 { err, .. } => err.fmt(f),
                csv::ErrorKind::Deserialize { err, .. } => err.fmt(f),
                _ => error.fmt(f),
            },
            Self::Record(error) => error.fmt(f),
        }
    }
}

fn csv_reader<R: Read>(input: R, has_headers: bool) -> csv::Reader<R> {
    csv::ReaderBuilder::new()
        .has_headers(has_headers)
        .trim(csv::Trim::Headers)
        // Dispute rows may leave out the trailing amount column.
        .flexible(true)
        .from_reader(input)
}

fn read_headers<R: Read>(reader: &mut csv::Reader<R>) -> Result<StringRecord, RunError> {
    let headers = reader.headers().map_err(RunError::Read)?.clone();
    check_columns(&headers)?;
    Ok(headers)
}

/// Calls `on_row` for every row in order, with its number counted from 1, and
/// returns how many rows there were. Fails only if the input cannot be read.
fn read_rows<R: Read>(
    reader: &mut csv::Reader<R>,
    headers: &StringRecord,
    mut on_row: impl FnMut(u64, Result<Transaction, RowError>),
) -> Result<u64, RunError> {
    let mut record = StringRecord::new();
    let mut rows = 0;
    loop {
        let parsed = match reader.read_record(&mut record) {
            Ok(true) => parse(&mut record, headers),
            Ok(false) => return Ok(rows),
            Err(error) if error.is_io_error() => return Err(RunError::Read(error)),
            Err(error) => Err(RowError::Csv(error)),
        };
        rows += 1;
        on_row(rows, parsed);
    }
}

fn parse(record: &mut StringRecord, headers: &StringRecord) -> Result<Transaction, RowError> {
    // Trimming copies the whole row, so only do it when there is padding.
    if record.iter().any(|field| field.trim().len() != field.len()) {
        record.trim();
    }
    if record.len() > headers.len() {
        return Err(RowError::Record(RecordError::TooManyFields));
    }
    let raw: RawRecord = record.deserialize(Some(headers)).map_err(RowError::Csv)?;
    Transaction::try_from(raw).map_err(RowError::Record)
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

fn write_accounts<'a, W: Write>(
    accounts: impl Iterator<Item = (ClientId, &'a Account)>,
    output: W,
) -> Result<(), csv::Error> {
    let mut accounts: Vec<_> = accounts.collect();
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

    const THREADS: [usize; 4] = [1, 2, 3, 8];

    /// One thread means the single-threaded runner.
    fn run<R: Read, W: Write>(threads: usize, input: R, output: W) -> Result<Summary, RunError> {
        match threads {
            1 => single::run(input, output),
            _ => multi::run(input, output, threads),
        }
    }

    /// Runs both runners, checks that they agree and returns the result.
    fn run_bytes(input: &[u8]) -> (String, Summary) {
        let [first, rest @ ..] = THREADS.map(|threads| {
            let mut output = Vec::new();
            let summary = run(threads, input, &mut output).unwrap();
            (String::from_utf8(output).unwrap(), summary)
        });
        for other in rest {
            assert_eq!(first, other);
        }
        first
    }

    fn run_text(input: &str) -> (String, Summary) {
        run_bytes(input.as_bytes())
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
    fn reports_skipped_rows_with_their_number() {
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
                "row 2: amount is not a plain decimal number",
                "row 3: insufficient available funds",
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
        let (output, summary) = run_bytes(&input);
        assert_eq!(
            output,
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
        for threads in THREADS {
            for start in ["", "type,client,tx,amount\ndeposit,1,1,5\n"] {
                let mut output = Vec::new();
                let result = run(threads, start.as_bytes().chain(Broken), &mut output);
                assert!(matches!(result, Err(RunError::Read(_))));
                assert!(output.is_empty());
            }
        }
    }

    #[test]
    fn a_failing_writer_is_reported() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("disk full"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        for threads in THREADS {
            let result = run(threads, &b""[..], Full);
            assert!(matches!(result, Err(RunError::Write(_))));
        }
    }

    #[test]
    fn a_missing_column_stops_the_run() {
        for (input, column) in [
            ("deposit,1,1,5\n", "type"),
            ("type;client;tx;amount\ndeposit;1;1;5\n", "type"),
            ("type,client,tx\ndeposit,1,1\n", "amount"),
        ] {
            for threads in THREADS {
                let mut output = Vec::new();
                match run(threads, input.as_bytes(), &mut output) {
                    Err(RunError::MissingColumn(missing)) => assert_eq!(missing, column),
                    other => panic!("{input:?}: {other:?}"),
                }
                assert!(output.is_empty());
            }
        }
    }

    #[test]
    fn columns_are_matched_by_name() {
        let (output, _) = run_text("amount,tx,note,client,type\n5,1,x,2,deposit\n");
        assert_eq!(
            output,
            "client,available,held,total,locked\n2,5,0,5,false\n"
        );
    }

    #[test]
    fn accepts_csv_from_different_tools() {
        let expected = "client,available,held,total,locked\n\
                        1,0,4.5,4.5,false\n65535,2,0,2,false\n";
        for input in [
            // Byte order mark, Windows line endings, padding, a blank line
            // and no final newline.
            "\u{feff}type , client, tx, amount\r\n deposit, 1, 1, 4.5\r\n\r\n\
             deposit, 65535, 4294967295, 2\r\ndispute, 1, 1",
            // Carriage returns only.
            "type,client,tx,amount\rdeposit,1,1,4.5\r\
             deposit,65535,4294967295,2\rdispute,1,1,\r",
            // Everything quoted, with padding inside the quotes.
            "\"type\",\"client\",\"tx\",\"amount\"\n\"deposit\",\"1\",\"1\",\" 4.5 \"\n\
             \"deposit\",\"65535\",\"4294967295\",\"2\"\n\"dispute\",\"1\",\"1\",\"\"\n",
        ] {
            let (output, summary) = run_text(input);
            assert_eq!(output, expected, "{input:?}");
            assert_eq!(summary.skipped, 0, "{input:?}");
        }
    }

    #[test]
    fn row_numbers_ignore_line_endings_and_blank_lines() {
        let (_, summary) =
            run_text("type,client,tx,amount\r\n\r\ndeposit,1,1,5\r\n\r\nrefund,1,2,1\r\n");
        assert_eq!(summary.samples.len(), 1);
        assert!(summary.samples[0].starts_with("row 2: "));
    }

    #[test]
    fn long_fields_do_not_flood_the_report() {
        let (_, summary) = run_text(&format!(
            "type,client,tx,amount\n{},1,1,5\n",
            "x".repeat(100_000)
        ));
        assert!(summary.samples[0].len() < 300);
    }
}
