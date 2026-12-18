//! The shared ledger must give the same result as a plain run.

use std::fs;
use std::io::Read;
use std::path::Path;

use payments_engine::{RunError, SharedLedger, Summary, run};

fn run_plain(input: &[u8]) -> (String, Summary) {
    let mut output = Vec::new();
    let summary = run(input, &mut output).unwrap();
    (String::from_utf8(output).unwrap(), summary)
}

fn run_shared(input: &[u8], workers: usize) -> (String, Summary) {
    let ledger = SharedLedger::new(workers).unwrap();
    let summary = ledger.apply_all(input).unwrap();
    (accounts(&ledger), summary)
}

fn accounts(ledger: &SharedLedger) -> String {
    let mut output = Vec::new();
    ledger.write_accounts(&mut output).unwrap();
    String::from_utf8(output).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    fs::read(fixtures.join(name)).unwrap()
}

#[test]
fn matches_a_plain_run_on_the_fixtures() {
    for name in [
        "basic.csv",
        "chargeback.csv",
        "empty.csv",
        "invalid.csv",
        "precision.csv",
        "resolve.csv",
        "spent_chargeback.csv",
        "spent_dispute.csv",
        "unknown_references.csv",
        "whitespace.csv",
    ] {
        let input = fixture(name);
        for workers in [1, 2, 3, 8] {
            assert_eq!(run_shared(&input, workers), run_plain(&input), "{name}");
        }
    }
}

#[test]
fn matches_a_plain_run_on_a_longer_file() {
    let mut input = String::from("type,client,tx,amount\n");
    for tx in 0..5000 {
        let client = tx * 7 % 23;
        input.push_str(&format!("deposit,{client},{tx},{}.25\n", tx % 50));
        input.push_str(&match tx % 5 {
            0 => format!("withdrawal,{client},{},30\n", 5000 + tx),
            1 => format!("dispute, {client} ,{tx}\n"),
            2 => format!("dispute,{client},{tx},\nresolve,{client},{tx},\n"),
            3 => format!("refund,{client},{tx},1\n"),
            _ if tx % 500 == 4 => format!("dispute,{client},{tx},\nchargeback,{client},{tx},\n"),
            _ => String::new(),
        });
    }
    let expected = run_plain(input.as_bytes());
    assert!(expected.1.skipped > 1000);
    for workers in [1, 2, 3, 8] {
        assert_eq!(run_shared(input.as_bytes(), workers), expected);
    }
}

/// The known difference: workers do not see each other's deposits.
#[test]
fn a_deposit_id_shared_by_two_clients_can_be_accepted_twice() {
    let input = b"type,client,tx,amount\ndeposit,1,1,15\ndeposit,2,1,7\n";
    assert_eq!(run_plain(input).1.skipped, 1);
    assert_eq!(run_shared(input, 1).1.skipped, 1);
    assert_eq!(run_shared(input, 2).1.skipped, 0);
}

#[test]
fn rows_before_a_read_error_stay_applied() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("connection reset"))
        }
    }
    let ledger = SharedLedger::new(2).unwrap();
    let start = &b"type,client,tx,amount\ndeposit,1,1,5\n"[..];
    let result = ledger.apply_all(start.chain(Broken));
    assert!(matches!(result, Err(RunError::Read(_))));
    assert_eq!(
        accounts(&ledger),
        "client,available,held,total,locked\n1,5,0,5,false\n"
    );
}
