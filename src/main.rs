use std::env;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

use payments_engine::{Summary, multi, single};

const USAGE: &str = "usage: payments-engine [--threads <1 to 64>] <transactions.csv>";
const USAGE_ERROR: u8 = 2;

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let Some((threads, path)) = parse_args(&args) else {
        print_error(USAGE);
        return ExitCode::from(USAGE_ERROR);
    };

    let input = match File::open(path) {
        Ok(file) => file,
        Err(error) => {
            print_error(&format!(
                "error: cannot open {}: {error}",
                path.to_string_lossy()
            ));
            return ExitCode::FAILURE;
        }
    };

    // `run` flushes the output itself, so a failed write is reported here too.
    let output = BufWriter::new(io::stdout().lock());
    let result = match threads {
        1 => single::run(input, output),
        _ => multi::run(input, output, threads),
    };
    match result {
        Ok(summary) => {
            if summary.skipped > 0 {
                print_error(&describe(&summary));
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            print_error(&format!("error: {error}"));
            ExitCode::FAILURE
        }
    }
}

/// The number of threads, one unless asked otherwise, and the input path.
fn parse_args(args: &[OsString]) -> Option<(usize, &OsString)> {
    match args {
        [path] if path != "--threads" => Some((1, path)),
        [flag, threads, path] if flag == "--threads" => {
            let threads = threads.to_str()?.parse().ok()?;
            (1..=64).contains(&threads).then_some((threads, path))
        }
        _ => None,
    }
}

/// Unlike `eprintln!`, this does not panic when nobody is reading stderr.
fn print_error(message: &str) {
    let _ = writeln!(io::stderr(), "{message}");
}

/// Lists the skipped rows for the operator.
fn describe(summary: &Summary) -> String {
    let total = summary.applied + summary.skipped;
    let mut text = format!("skipped {} of {total} rows", summary.skipped);
    for sample in &summary.samples {
        text.push_str(&format!("\n  {sample}"));
    }
    let hidden = summary.skipped - summary.samples.len() as u64;
    if hidden > 0 {
        text.push_str(&format!("\n  and {hidden} more"));
    }
    text
}
