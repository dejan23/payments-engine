//! A small payments engine: it reads a CSV of transactions, keeps one account
//! per client and writes the final balances as CSV.

mod account;
mod engine;
mod error;
mod input;
mod output;
mod summary;
mod transaction;

use std::io::{Read, Write};

pub use error::RunError;
pub use summary::Summary;

use engine::Engine;
use input::TransactionReader;

/// Reads transactions from `input` one row at a time, then writes every
/// account to `output` ordered by client.
///
/// A bad row is skipped and counted. The run stops if the input cannot be
/// read, has no usable header or the output cannot be written. Output starts
/// only after all input was read, so just a failed write can leave it partial.
pub fn run<R: Read, W: Write>(input: R, output: W) -> Result<Summary, RunError> {
    let mut engine = Engine::new();
    let mut summary = Summary::default();

    for (row, transaction) in (1..).zip(TransactionReader::new(input)?) {
        match transaction? {
            Ok(transaction) => summary.add(row, engine.apply(transaction)),
            Err(error) => summary.add(row, Err(error)),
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
        assert_eq!((summary.applied(), summary.skipped()), (0, 0));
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
        assert_eq!((summary.applied(), summary.skipped()), (2, 1));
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
    fn a_repeated_required_column_stops_the_run() {
        for (header, column) in [
            ("type,type,client,tx,amount", "type"),
            ("type,client,tx,amount,client", "client"),
            ("type,client,tx, tx ,amount", "tx"),
            ("type, amount,client,tx,\tamount ", "amount"),
        ] {
            let mut output = Vec::new();
            match run(header.as_bytes(), &mut output) {
                Err(RunError::DuplicateColumn(duplicate)) => assert_eq!(duplicate, column),
                other => panic!("{header:?}: {other:?}"),
            }
            assert!(output.is_empty());
        }
    }

    #[test]
    fn rows_lost_to_a_quote_are_reported() {
        let reason = "row has a line break in it, possibly from an unclosed quote";
        for (input, accounts, report) in [
            // A dispute ignores its amount, so nothing else would notice.
            (
                "type,client,tx,amount\ndeposit,1,1,5\ndispute,1,1,\"\ndeposit,2,2,7\n",
                "1,5,0,5,false\n",
                format!("skipped 1 of 2 rows\n  row 2: {reason}"),
            ),
            // The same in a column the engine does not know. The quote is
            // closed two rows later, after which reading goes on as usual.
            (
                "type,client,tx,amount,note\ndeposit,1,1,5,\"a\r\ndeposit,2,2,7,b\"\r\n\
                 deposit,3,3,9,c\r\n",
                "3,9,0,9,false\n",
                format!("skipped 1 of 2 rows\n  row 1: {reason}"),
            ),
        ] {
            let (output, summary) = run_text(input);
            let expected = format!("client,available,held,total,locked\n{accounts}");
            assert_eq!(output, expected, "{input:?}");
            assert_eq!(summary.to_string(), report, "{input:?}");
        }
    }

    #[test]
    fn a_line_break_in_the_header_stops_the_run() {
        for input in [
            "type,client,tx,amount,\"note\ndeposit,1,1,5,x\n",
            // Line breaks only at the edges, where trimming would remove them.
            "type,client,tx,amount,\"\ndeposit,1,1,5\n",
            "type,client,tx,\"amount\n\"\ndeposit,1,1,5\n",
        ] {
            let mut output = Vec::new();
            let result = run(input.as_bytes(), &mut output);
            assert!(
                matches!(result, Err(RunError::HeaderLineBreak)),
                "{input:?}"
            );
            assert!(output.is_empty());
        }
    }

    #[test]
    fn special_characters_in_a_type_are_escaped() {
        let (_, summary) = run_text("type,client,tx,amount\n\u{1b}[31mred,1,1,5\n");
        assert_eq!(
            summary.to_string(),
            "skipped 1 of 1 rows\n  row 1: unknown transaction type \"\\u{1b}[31mred\""
        );
    }

    #[test]
    fn unknown_columns_may_repeat() {
        let (output, _) = run_text("note,type,client,tx,amount,note\nx,deposit,2,1,5,y\n");
        assert_eq!(
            output,
            "client,available,held,total,locked\n2,5,0,5,false\n"
        );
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
            assert_eq!(summary.skipped(), 0, "{input:?}");
        }
    }

    #[test]
    fn row_numbers_ignore_line_endings_and_blank_lines() {
        let (_, summary) =
            run_text("type,client,tx,amount\r\n\r\ndeposit,1,1,5\r\n\r\nrefund,1,2,1\r\n");
        assert!(summary.to_string().contains("\n  row 2: "));
    }
}
