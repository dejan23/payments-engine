use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::shared_ledger::SharedLedger;

/// Less than the default, to keep thousands of threads affordable.
const STACK_BYTES: usize = 256 * 1024;

/// Accepts connections forever and feeds them all into one ledger, with one
/// thread per connection.
///
/// A client sends a CSV with a header row and closes its sending side. It gets
/// back how many rows were skipped, with the reasons for the first few.
pub fn serve(listener: &TcpListener, ledger: &Arc<SharedLedger>) -> ! {
    loop {
        let started = listener.accept().and_then(|(stream, _)| {
            let ledger = Arc::clone(ledger);
            thread::Builder::new()
                .stack_size(STACK_BYTES)
                .spawn(move || answer(&stream, &ledger))
        });
        if started.is_err() {
            // Usually too many open connections. Wait for some to finish.
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn answer(mut stream: &TcpStream, ledger: &SharedLedger) {
    let reply = match ledger.apply_all(stream) {
        Ok(summary) => format!("{summary}\n"),
        Err(error) => format!("error: {error}\n"),
    };
    // A client that has left does not need its reply.
    let _ = stream.write_all(reply.as_bytes());
}
