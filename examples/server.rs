//! A TCP server with one ledger for all connections.
//!
//! cargo run --release --example server
//! nc 127.0.0.1 4000 < transactions.csv    (on Linux: nc -N)
//!
//! Press Enter to print the accounts and Ctrl-D to stop. It has no login or
//! encryption and only listens on this machine.

use std::error::Error;
use std::io::{self, BufRead, BufWriter};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;

use payments_engine::{SharedLedger, serve};

const ADDRESS: &str = "127.0.0.1:4000";
const WORKERS: usize = 4;

fn main() -> Result<(), Box<dyn Error>> {
    let ledger = Arc::new(SharedLedger::new(WORKERS)?);
    let listener = TcpListener::bind(ADDRESS)?;
    eprintln!("listening on {ADDRESS}");

    let shared = Arc::clone(&ledger);
    thread::spawn(move || serve(&listener, &shared));

    for line in io::stdin().lock().lines() {
        line?;
        ledger.write_accounts(BufWriter::new(io::stdout().lock()))?;
    }
    Ok(())
}
