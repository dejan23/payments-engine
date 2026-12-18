//! Prints a reproducible CSV of random transactions, for performance runs.
//!
//! cargo run --release --example generate -- 1000000 > transactions.csv

use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

const RECENT_DEPOSITS: usize = 4096;

/// SplitMix64. A fixed seed makes every run produce the same file.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
}

fn main() -> ExitCode {
    let Some(rows) = std::env::args().nth(1).and_then(|arg| arg.parse().ok()) else {
        eprintln!("usage: generate <rows>");
        return ExitCode::from(2);
    };
    match generate(rows, BufWriter::new(io::stdout().lock())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Roughly 55% deposits, 38% withdrawals and 7% dispute, resolve and
/// chargeback rows that refer to recent deposits.
fn generate(rows: u32, mut output: impl Write) -> io::Result<()> {
    let mut random = Random(42);
    let mut recent: Vec<(u64, u32)> = Vec::with_capacity(RECENT_DEPOSITS);

    writeln!(output, "type,client,tx,amount")?;
    for tx in 1..=rows {
        let roll = random.below(1000);
        if roll < 930 || recent.is_empty() {
            let client = random.below(1 << 16);
            let is_deposit = roll < 550 || recent.is_empty();
            let kind = if is_deposit { "deposit" } else { "withdrawal" };
            let units = random.below(1000);
            let fraction = random.below(10_000);
            writeln!(output, "{kind},{client},{tx},{units}.{fraction:04}")?;

            if is_deposit {
                if recent.len() < RECENT_DEPOSITS {
                    recent.push((client, tx));
                } else {
                    let slot = random.below(RECENT_DEPOSITS as u64) as usize;
                    recent[slot] = (client, tx);
                }
            }
        } else {
            let (client, deposit) = recent[random.below(recent.len() as u64) as usize];
            let kind = match roll {
                930..970 => "dispute",
                970..995 => "resolve",
                _ => "chargeback",
            };
            writeln!(output, "{kind},{client},{deposit},")?;
        }
    }
    output.flush()
}
