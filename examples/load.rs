//! Load test for the TCP server. It keeps all connections open at once, sends
//! their rows in turns and compares the accounts with a plain run.
//!
//! cargo run --release --example load -- <connections> <rows per connection>

use std::error::Error;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use payments_engine::{SharedLedger, run, serve};

const HEADER: &str = "type,client,tx,amount\n";
const WORKERS: usize = 4;
const ROWS_PER_TURN: usize = 100;
/// The system drops connections that arrive faster than they are accepted.
const PAUSE_BETWEEN_CONNECTIONS: Duration = Duration::from_micros(200);

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [connections, rows] = args.as_slice() else {
        return Err("usage: load <connections> <rows per connection>".into());
    };
    let (connections, rows): (u16, u32) = (connections.parse()?, rows.parse()?);

    let ledger = Arc::new(SharedLedger::new(WORKERS)?);
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let shared = Arc::clone(&ledger);
    thread::spawn(move || serve(&listener, &shared));

    let inputs: Vec<String> = (0..connections).map(|client| input(client, rows)).collect();
    let mut streams = Vec::new();
    for _ in &inputs {
        let mut stream = TcpStream::connect(address)?;
        stream.write_all(HEADER.as_bytes())?;
        streams.push(stream);
        thread::sleep(PAUSE_BETWEEN_CONNECTIONS);
    }

    let start = Instant::now();
    let mut unsent: Vec<_> = inputs.iter().map(|input| input.lines()).collect();
    for _ in 0..rows.div_ceil(ROWS_PER_TURN as u32) {
        for (stream, lines) in streams.iter_mut().zip(&mut unsent) {
            let mut turn = String::new();
            for line in lines.take(ROWS_PER_TURN) {
                turn.push_str(line);
                turn.push('\n');
            }
            stream.write_all(turn.as_bytes())?;
        }
    }
    for stream in &mut streams {
        stream.shutdown(Shutdown::Write)?;
        // The server answers once every row of this connection is applied.
        let mut reply = String::new();
        stream.read_to_string(&mut reply)?;
        if !reply.starts_with("skipped ") {
            return Err(format!("unexpected reply: {reply:?}").into());
        }
    }
    let seconds = start.elapsed().as_secs_f64();

    let mut accounts = Vec::new();
    ledger.write_accounts(&mut accounts)?;
    let mut expected = Vec::new();
    run(
        format!("{HEADER}{}", inputs.concat()).as_bytes(),
        &mut expected,
    )?;
    if accounts != expected {
        return Err("the accounts differ from a plain run".into());
    }

    let total = u64::from(connections) * u64::from(rows);
    println!(
        "{connections} connections, {total} rows in {seconds:.2} s ({:.1} million per second), \
         accounts correct",
        total as f64 / seconds / 1e6
    );
    Ok(())
}

/// Every connection is one client, so the order between connections does not
/// change the result.
fn input(client: u16, rows: u32) -> String {
    let first = u32::from(client) * rows;
    (0..rows)
        .map(|row| {
            let tx = first + row;
            match row % 5 {
                0 | 1 => format!("deposit,{client},{tx},{}.5\n", row % 500 + 1),
                2 => format!("withdrawal,{client},{tx},{}.25\n", row % 300 + 1),
                3 => format!("dispute,{client},{},\n", tx - 3),
                _ => format!("resolve,{client},{},\n", tx - 4),
            }
        })
        .collect()
}
