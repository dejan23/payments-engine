use std::env;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use payments_engine::run;

const USAGE_ERROR: u8 = 2;

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let (Some(path), None) = (args.next(), args.next()) else {
        print_error("usage: payments-engine <transactions.csv>");
        return ExitCode::from(USAGE_ERROR);
    };

    let input = match File::open(&path) {
        Ok(file) => file,
        Err(error) => {
            print_error(&format!("error: cannot open {}: {error}", path.display()));
            return ExitCode::FAILURE;
        }
    };

    // `run` flushes the output itself, so a failed write is reported here too.
    match run(input, BufWriter::new(io::stdout().lock())) {
        Ok(summary) => {
            if summary.skipped() > 0 {
                print_error(&summary.to_string());
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            print_error(&format!("error: {error}"));
            ExitCode::FAILURE
        }
    }
}

/// Unlike `eprintln!`, this does not panic when nobody is reading stderr.
fn print_error(message: &str) {
    let _ = writeln!(io::stderr(), "{message}");
}
