//! The same job as the main program, but with several worker threads. Used by
//! `scripts/bench.sh` to compare the two.
//!
//! cargo run --release --example threaded -- <workers> transactions.csv

use std::error::Error;
use std::fs::File;
use std::io::{self, BufWriter};

use payments_engine::SharedLedger;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [workers, path] = args.as_slice() else {
        return Err("usage: threaded <workers> <transactions.csv>".into());
    };

    let ledger = SharedLedger::new(workers.parse()?)?;
    let summary = ledger.apply_all(File::open(path)?)?;
    ledger.write_accounts(BufWriter::new(io::stdout().lock()))?;
    if summary.skipped > 0 {
        eprintln!("{summary}");
    }
    Ok(())
}
