//! A small payments engine: it reads a CSV of transactions, keeps one account
//! per client and writes the final balances as CSV.
//!
//! [`run`] does all of that for one input on one thread, and is what the
//! binary uses. [`SharedLedger`] and [`serve`] are for a server that gets many
//! inputs at once.

mod account;
mod engine;
mod error;
mod input;
mod output;
mod server;
mod shared_ledger;
mod summary;
mod transaction;

use std::io::{Read, Write};

pub use account::Account;
pub use engine::Engine;
pub use error::{LedgerError, RecordError, RunError};
pub use server::serve;
pub use shared_ledger::SharedLedger;
pub use summary::Summary;
pub use transaction::{Amount, ClientId, Transaction, TxId};

use input::{Row, Rows};

/// Reads transactions from `input` one row at a time, then writes every
/// account to `output` ordered by client.
///
/// A bad row is skipped and counted. The run stops if the input cannot be
/// read, has no usable header or the output cannot be written. Output starts
/// only after all input was read, so just a failed write can leave it partial.
pub fn run<R: Read, W: Write>(input: R, output: W) -> Result<Summary, RunError> {
    let mut engine = Engine::new();
    let mut summary = Summary::default();

    for row in Rows::new(input)? {
        let Row {
            number,
            transaction,
        } = row?;
        match transaction {
            Ok(transaction) => summary.add(number, engine.apply(transaction)),
            Err(error) => summary.add(number, Err(error)),
        }
    }

    output::write_accounts(engine.accounts(), output).map_err(RunError::Write)?;
    Ok(summary)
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
        assert_eq!(
            summary.to_string(),
            "skipped 2 of 3 rows\n  \
             row 2: amount is not a plain decimal number\n  \
             row 3: insufficient available funds"
        );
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

        let cut_off = "type,client,tx,amount\ndeposit,1,1,5\n".as_bytes();
        let result = run(cut_off.chain(Broken), &mut output);
        assert!(matches!(result, Err(RunError::Read(_))));
        assert!(output.is_empty());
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
        assert!(matches!(run(&b""[..], Full), Err(RunError::Write(_))));
    }

    #[test]
    fn a_missing_column_stops_the_run() {
        for (input, column) in [
            ("deposit,1,1,5\n", "type"),
            ("type;client;tx;amount\ndeposit;1;1;5\n", "type"),
            ("type,client,tx\ndeposit,1,1\n", "amount"),
        ] {
            let mut output = Vec::new();
            match run(input.as_bytes(), &mut output) {
                Err(RunError::MissingColumn(missing)) => assert_eq!(missing, column),
                other => panic!("{input:?}: {other:?}"),
            }
            assert!(output.is_empty());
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
        assert!(summary.to_string().contains("\n  row 2: "));
    }
}
