use std::env;
use std::fs::File;
use std::io::{self, BufWriter};
use std::process::ExitCode;

use payments_engine::{Summary, run};

const USAGE_ERROR: u8 = 2;

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let (Some(path), None) = (args.next(), args.next()) else {
        eprintln!("usage: payments-engine <transactions.csv>");
        return ExitCode::from(USAGE_ERROR);
    };

    let input = match File::open(&path) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("error: cannot open {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };

    // `run` flushes the output itself, so a failed write is reported here too.
    match run(input, BufWriter::new(io::stdout().lock())) {
        Ok(summary) => {
            report(&summary);
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Tells the operator about skipped rows without touching stdout.
fn report(summary: &Summary) {
    if summary.skipped == 0 {
        return;
    }
    eprintln!(
        "skipped {} of {} rows",
        summary.skipped,
        summary.applied + summary.skipped
    );
    for sample in &summary.samples {
        eprintln!("  {sample}");
    }
    let hidden = summary.skipped - summary.samples.len() as u64;
    if hidden > 0 {
        eprintln!("  and {hidden} more");
    }
}
