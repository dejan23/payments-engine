//! Spreads parsing and applying over several threads.
//!
//! ```text
//! calling thread      parsers              workers
//! cuts the input  ->  parse the chunks ->  one Engine each,
//! into chunks         and split rows       for its own clients
//!                     by client
//! ```
//!
//! Every client belongs to one worker, so no balance is shared and nothing is
//! locked. Chunks go to the parsers in turn, and every parser has its own
//! channel to every worker. A worker that reads its channels in the same turn
//! order sees the rows of each client in file order.

use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::{self, ScopedJoinHandle};

use csv::StringRecord;

use super::{Summary, csv_reader, read_headers, read_rows, write_accounts};
use crate::engine::Engine;
use crate::error::RunError;
use crate::transaction::Transaction;

const CHUNK_BYTES: usize = 1 << 20;
/// How many items may wait in a channel, which keeps memory bounded when one
/// side is slower.
const QUEUE: usize = 2;

/// Where a row is: its chunk, then its number inside that chunk.
type Position = (usize, u64);
type Chunk = (usize, Vec<u8>);
type Batch = Vec<(Position, Transaction)>;

/// Does the same as [`single::run`](super::single::run) on `threads` threads,
/// half of them parsing and half applying, next to the calling thread that
/// reads the input. Fewer than two threads count as two.
///
/// The result differs from a single-threaded run in two cases:
///
/// - Workers do not see each other's deposits. A deposit ID reused by a client
///   on another worker is accepted, and a dispute that names such a client's
///   deposit is reported as unknown.
/// - Chunks are cut at line feeds, so a quoted field that contains one can be
///   cut in half.
pub fn run<R: Read, W: Write>(input: R, output: W, threads: usize) -> Result<Summary, RunError> {
    run_chunks(input, output, threads, CHUNK_BYTES)
}

fn run_chunks<R: Read, W: Write>(
    mut input: R,
    output: W,
    threads: usize,
    chunk_bytes: usize,
) -> Result<Summary, RunError> {
    let workers = (threads / 2).max(1);
    let parsers = threads.saturating_sub(workers).max(1);

    let mut rest = Vec::new();
    let first = next_chunk(&mut input, &mut rest, chunk_bytes)?.unwrap_or_default();
    let headers = read_headers(&mut csv_reader(first.as_slice(), true))?;
    let headers = &headers;

    let (rows, engines, skipped) = thread::scope(|scope| {
        let (to_workers, from_parsers) = connect(parsers, workers);
        let worker_handles: Vec<_> = from_parsers
            .into_iter()
            .map(|batches| scope.spawn(move || apply_batches(&batches)))
            .collect();
        let (to_parsers, parser_handles): (Vec<_>, Vec<_>) = to_workers
            .into_iter()
            .map(|workers| {
                let (sender, chunks) = sync_channel(QUEUE);
                let handle = scope.spawn(move || parse_chunks(chunks, &workers, headers));
                (sender, handle)
            })
            .unzip();

        let mut next = Some(first);
        let mut chunks = 0;
        while let Some(bytes) = next {
            // Sending fails only if the thread panicked, which `join` reports.
            let _ = to_parsers[chunks % parsers].send((chunks, bytes));
            chunks += 1;
            next = next_chunk(&mut input, &mut rest, chunk_bytes)?;
        }
        // Tells the parsers to finish, and they in turn tell the workers.
        drop(to_parsers);

        let mut rows = vec![0; chunks];
        let mut skipped = Vec::new();
        for handle in parser_handles {
            let (counts, parser_skipped) = join(handle)?;
            for (chunk, count) in counts {
                rows[chunk] = count;
            }
            skipped.push(parser_skipped);
        }
        let mut engines = Vec::new();
        for handle in worker_handles {
            let (engine, worker_skipped) = join(handle);
            engines.push(engine);
            skipped.push(worker_skipped);
        }
        Ok::<_, RunError>((rows, engines, skipped))
    })?;

    write_accounts(engines.iter().flat_map(Engine::accounts), output).map_err(RunError::Write)?;
    Ok(summarize(&rows, skipped))
}

/// Reads about `chunk_bytes` and cuts after the last line feed. What follows
/// it stays in `rest` for the next call.
fn next_chunk<R: Read>(
    input: &mut R,
    rest: &mut Vec<u8>,
    chunk_bytes: usize,
) -> Result<Option<Vec<u8>>, RunError> {
    let mut chunk = Vec::with_capacity(rest.len() + chunk_bytes);
    chunk.append(rest);
    loop {
        let read = input
            .by_ref()
            .take(chunk_bytes as u64)
            .read_to_end(&mut chunk)
            .map_err(|error| RunError::Read(error.into()))?;
        if read == 0 {
            return Ok((!chunk.is_empty()).then_some(chunk));
        }
        if let Some(end) = chunk.iter().rposition(|&byte| byte == b'\n') {
            *rest = chunk.split_off(end + 1);
            return Ok(Some(chunk));
        }
    }
}

type Senders = Vec<SyncSender<Batch>>;
type Receivers = Vec<Receiver<Batch>>;

/// One channel from every parser to every worker. The first list has the
/// senders of each parser, the second the receivers of each worker.
fn connect(parsers: usize, workers: usize) -> (Vec<Senders>, Vec<Receivers>) {
    let mut to_workers: Vec<Senders> = (0..parsers).map(|_| Vec::new()).collect();
    let mut from_parsers: Vec<Receivers> = (0..workers).map(|_| Vec::new()).collect();
    for senders in &mut to_workers {
        for receivers in &mut from_parsers {
            let (sender, receiver) = sync_channel(QUEUE);
            senders.push(sender);
            receivers.push(receiver);
        }
    }
    (to_workers, from_parsers)
}

/// The rows counted in each chunk, and the rows that were malformed.
type Parsed = (Vec<(usize, u64)>, Skipped);

fn parse_chunks(
    chunks: Receiver<Chunk>,
    workers: &[SyncSender<Batch>],
    headers: &StringRecord,
) -> Result<Parsed, RunError> {
    let mut counts = Vec::new();
    let mut skipped = Skipped::default();
    for (chunk, bytes) in chunks {
        let mut batches: Vec<Batch> = workers.iter().map(|_| Vec::new()).collect();
        // Only the first chunk starts with the header row.
        let mut reader = csv_reader(bytes.as_slice(), chunk == 0);
        let rows = read_rows(&mut reader, headers, |row, parsed| match parsed {
            Ok(transaction) => {
                let worker = usize::from(transaction.client()) % workers.len();
                batches[worker].push(((chunk, row), transaction));
            }
            Err(error) => skipped.add((chunk, row), &error),
        })?;
        counts.push((chunk, rows));
        // Sent even when empty, so that the workers can keep taking turns.
        for (worker, batch) in workers.iter().zip(batches) {
            let _ = worker.send(batch);
        }
    }
    Ok((counts, skipped))
}

fn apply_batches(parsers: &[Receiver<Batch>]) -> (Engine, Skipped) {
    let mut engine = Engine::new();
    let mut skipped = Skipped::default();
    // The first parser with nothing left marks the end of the input.
    for batch in parsers
        .iter()
        .cycle()
        .map_while(|parser| parser.recv().ok())
    {
        for (position, transaction) in batch {
            if let Err(error) = engine.apply(transaction) {
                skipped.add(position, &error);
            }
        }
    }
    (engine, skipped)
}

fn join<T>(handle: ScopedJoinHandle<'_, T>) -> T {
    handle
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// Rows one thread skipped, with the reasons for its first few. The first few
/// of the whole run are always among them.
#[derive(Default)]
struct Skipped {
    count: u64,
    samples: Vec<(Position, String)>,
}

impl Skipped {
    fn add(&mut self, position: Position, reason: &dyn std::fmt::Display) {
        self.count += 1;
        if self.samples.len() < Summary::MAX_SAMPLES {
            self.samples.push((position, reason.to_string()));
        }
    }
}

/// `rows` holds the number of rows in each chunk.
fn summarize(rows: &[u64], skipped: Vec<Skipped>) -> Summary {
    let count: u64 = skipped.iter().map(|part| part.count).sum();
    let mut samples: Vec<_> = skipped.into_iter().flat_map(|part| part.samples).collect();
    samples.sort();

    let mut summary = Summary::default();
    for ((chunk, row), reason) in samples.into_iter().take(Summary::MAX_SAMPLES) {
        let before: u64 = rows[..chunk].iter().sum();
        summary.skip(before + row, &reason);
    }
    summary.skipped = count;
    summary.applied = rows.iter().sum::<u64>() - count;
    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::single;

    /// Many clients, disputes that follow their deposit, and bad rows.
    fn sample_file(line_ending: &str) -> String {
        let mut lines = vec!["type,client,tx,amount".to_string()];
        for tx in 0..200_u32 {
            let client = tx * 7 % 23;
            lines.push(format!("deposit,{client},{tx},{}.25", tx % 50));
            match tx % 5 {
                0 => lines.push(format!("withdrawal,{client},{},30", 1000 + tx)),
                1 => lines.push(format!("dispute, {client} ,{tx}")),
                2 => lines.push(format!("dispute,{client},{tx},\nresolve,{client},{tx},")),
                3 => lines.push(format!("refund,{client},{tx},1\n")),
                _ => {}
            }
            if tx % 97 == 1 {
                lines.push(format!("chargeback,{client},{tx},"));
            }
        }
        lines.join("\n").replace('\n', line_ending)
    }

    #[test]
    fn matches_the_single_threaded_run_wherever_the_input_is_cut() {
        for line_ending in ["\n", "\r\n", "\r"] {
            let input = sample_file(line_ending);
            let mut expected = Vec::new();
            let expected_summary = single::run(input.as_bytes(), &mut expected).unwrap();
            assert!(expected_summary.skipped > 40);

            for chunk_bytes in [1, 64, 1000, 1 << 20] {
                for threads in [0, 2, 3, 4, 7] {
                    let mut output = Vec::new();
                    let summary =
                        run_chunks(input.as_bytes(), &mut output, threads, chunk_bytes).unwrap();
                    assert_eq!(output, expected, "{threads} threads, {chunk_bytes} bytes");
                    assert_eq!(summary, expected_summary);
                }
            }
        }
    }

    #[test]
    fn a_read_error_after_many_chunks_stops_every_thread() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("connection reset"))
            }
        }
        let input = sample_file("\n");
        let mut output = Vec::new();
        let result = run_chunks(input.as_bytes().chain(Broken), &mut output, 4, 64);
        assert!(matches!(result, Err(RunError::Read(_))));
        assert!(output.is_empty());
    }
}
