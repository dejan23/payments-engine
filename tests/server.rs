//! Tests of the shared ledger over real TCP connections.

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

use payments_engine::{SharedLedger, run, serve};

const HEADER: &str = "type,client,tx,amount\n";

fn start(workers: usize) -> (SocketAddr, Arc<SharedLedger>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let ledger = Arc::new(SharedLedger::new(workers).unwrap());
    let shared = Arc::clone(&ledger);
    thread::spawn(move || serve(&listener, &shared));
    (address, ledger)
}

fn connect(address: SocketAddr) -> TcpStream {
    let stream = TcpStream::connect(address).unwrap();
    // A bug should fail the test, not hang it.
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
}

/// Closes the sending side and returns the server's answer.
fn finish(mut stream: TcpStream) -> String {
    stream.shutdown(Shutdown::Write).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

fn send(address: SocketAddr, text: &str) -> String {
    let mut stream = connect(address);
    stream.write_all(text.as_bytes()).unwrap();
    finish(stream)
}

fn accounts(ledger: &SharedLedger) -> String {
    let mut output = Vec::new();
    ledger.write_accounts(&mut output).unwrap();
    String::from_utf8(output).unwrap()
}

/// Waits for rows of a connection that is still open.
fn wait_for(ledger: &SharedLedger, row: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !accounts(ledger).lines().any(|line| line == row) {
        assert!(Instant::now() < deadline, "no {row}: {}", accounts(ledger));
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn connections_share_one_ledger() {
    let (address, ledger) = start(3);
    assert_eq!(
        send(address, &format!("{HEADER}deposit,1,1,5\ndeposit,2,2,8\n")),
        "skipped 0 of 2 rows\n"
    );
    assert_eq!(
        send(
            address,
            &format!("{HEADER}dispute,1,1,\nwithdrawal,2,3,3\n")
        ),
        "skipped 0 of 2 rows\n"
    );
    assert_eq!(
        accounts(&ledger),
        "client,available,held,total,locked\n1,0,5,5,false\n2,5,0,5,false\n"
    );
}

#[test]
fn rows_are_applied_while_the_connection_stays_open() {
    let (address, ledger) = start(4);
    let mut stream = connect(address);
    stream.write_all(HEADER.as_bytes()).unwrap();
    for (row, account) in [
        ("deposit,7,1,2.5\n", "7,2.5,0,2.5,false"),
        ("dispute,7,1\n", "7,0,2.5,2.5,false"),
        ("chargeback,7,1,\n", "7,0,0,0,true"),
    ] {
        stream.write_all(row.as_bytes()).unwrap();
        wait_for(&ledger, account);
    }
    assert_eq!(finish(stream), "skipped 0 of 3 rows\n");
}

#[test]
fn refused_rows_are_reported_to_their_own_connection() {
    let (address, _ledger) = start(4);
    let rows = "deposit,1,1,5\nwithdrawal,1,2,9\ndeposit,2,3,-1\nresolve,3,9,\n";
    assert_eq!(
        send(address, &format!("{HEADER}{rows}")),
        "skipped 3 of 4 rows\n  row 2: insufficient available funds\n  \
         row 3: amount is not a plain decimal number\n  row 4: no deposit with id 9\n"
    );
    assert_eq!(
        send(address, &format!("{HEADER}deposit,1,4,5\n")),
        "skipped 0 of 1 rows\n"
    );
}

#[test]
fn a_bad_connection_does_not_disturb_the_others() {
    let (address, ledger) = start(2);
    assert_eq!(
        send(address, "deposit,1,1,5\n"),
        "error: the header row has no \"type\" column\n"
    );

    // Leaves in the middle of its second row and never reads the answer.
    let mut leaves = connect(address);
    leaves
        .write_all(format!("{HEADER}deposit,5,10,1\ndepos").as_bytes())
        .unwrap();
    wait_for(&ledger, "5,1,0,1,false");
    drop(leaves);

    assert_eq!(
        send(address, &format!("{HEADER}deposit,5,11,1\n")),
        "skipped 0 of 1 rows\n"
    );
    assert_eq!(
        accounts(&ledger),
        "client,available,held,total,locked\n5,2,0,2,false\n"
    );
}

/// Every connection has its own clients, so the result must equal one run over
/// all files in a row, no matter how the connections interleave.
#[test]
fn many_connections_give_the_same_accounts_as_one_file() {
    const CONNECTIONS: u32 = 64;
    const ROWS: u32 = 400;
    let parts: Vec<String> = (0..CONNECTIONS)
        .map(|connection| {
            (0..ROWS)
                .map(|row| {
                    let client = connection + CONNECTIONS * (row / 4 % 5);
                    let tx = connection * ROWS + row;
                    let deposit = tx - row % 4;
                    match row % 4 {
                        0 => format!("deposit,{client},{tx},{}.5\n", row % 90 + 1),
                        1 => format!("withdrawal,{client},{tx},7\n"),
                        2 => format!("dispute,{client},{deposit},\n"),
                        _ if row % 100 == 99 => format!("chargeback,{client},{deposit},\n"),
                        _ => format!("resolve,{client},{deposit},\n"),
                    }
                })
                .collect()
        })
        .collect();
    let mut expected = Vec::new();
    let whole = format!("{HEADER}{}", parts.concat());
    let summary = run(whole.as_bytes(), &mut expected).unwrap();

    let (address, ledger) = start(4);
    let barrier = Barrier::new(parts.len());
    let skipped: u64 = thread::scope(|scope| {
        let handles: Vec<_> = parts
            .iter()
            .map(|part| {
                let barrier = &barrier;
                scope.spawn(move || {
                    let mut stream = connect(address);
                    stream.write_all(HEADER.as_bytes()).unwrap();
                    barrier.wait();
                    // Small pieces that end in the middle of rows.
                    for piece in part.as_bytes().chunks(101) {
                        stream.write_all(piece).unwrap();
                    }
                    let reply = finish(stream);
                    reply.split(' ').nth(1).unwrap().parse::<u64>().unwrap()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).sum()
    });

    assert_eq!(accounts(&ledger), String::from_utf8(expected).unwrap());
    assert!(summary.skipped > 0);
    assert_eq!(skipped, summary.skipped);
}
