//! One ledger that many threads can feed at the same time.
//!
//! ```text
//! threads that call `apply_all`      parse rows
//!              |
//!     one channel per worker         rows are split by client ID
//!              |
//!           workers                  one `Engine` each
//! ```
//!
//! A client always belongs to the same worker, so no balance is shared and no
//! lock is needed. This works because a dispute only ever concerns a deposit
//! of the client who sends it.

use std::io::{self, Read, Write};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::thread;

use crate::account::Account;
use crate::engine::Engine;
use crate::error::RunError;
use crate::input::{Row, Rows};
use crate::output;
use crate::summary::Summary;
use crate::transaction::{ClientId, Transaction};

/// How many batches may wait for one worker. When its queue is full, the
/// threads that feed it wait, so memory stays bounded.
const QUEUE: usize = 16;

/// Transactions with their row numbers.
type Batch = Vec<(u64, Transaction)>;

enum Request {
    /// Apply these rows and report what happened to them.
    Apply(Batch, Sender<Summary>),
    /// Send back a copy of every account.
    Accounts(Sender<Vec<(ClientId, Account)>>),
}

/// Accounts that several inputs can change at the same time.
///
/// Rows of one input are applied in order. Rows of different inputs are applied
/// in the order they reach a worker.
///
/// Workers do not see each other's deposits. If two clients use the same
/// deposit ID, both deposits can be accepted, unlike in [`run`](crate::run).
pub struct SharedLedger {
    workers: Vec<SyncSender<Request>>,
}

impl SharedLedger {
    /// Starts the worker threads, at least one. They stop when the ledger is
    /// dropped.
    pub fn new(workers: usize) -> io::Result<Self> {
        let workers = (0..workers.max(1))
            .map(|_| {
                let (sender, requests) = sync_channel(QUEUE);
                thread::Builder::new().spawn(move || work(requests))?;
                Ok(sender)
            })
            .collect::<io::Result<_>>()?;
        Ok(Self { workers })
    }

    /// Applies every row of `input` and returns once all of them are applied.
    ///
    /// Bad rows are skipped and counted. If the input fails halfway, the rows
    /// before that stay applied.
    pub fn apply_all<R: Read>(&self, input: R) -> Result<Summary, RunError> {
        let mut rows = Rows::new(Feed::new(input, &self.workers))?;
        while let Some(row) = rows.next() {
            let Row {
                number,
                transaction,
            } = row?;
            let feed = rows.input_mut();
            match transaction {
                Ok(transaction) => feed.add(number, transaction),
                Err(error) => feed.summary.add(number, Err(error)),
            }
        }
        rows.into_input()
            .finish()
            .map_err(|error| RunError::Read(error.into()))
    }

    /// Writes the current accounts, ordered by client.
    ///
    /// Each worker answers between two batches, so while rows are coming in,
    /// clients of different workers can be from slightly different moments.
    pub fn write_accounts<W: Write>(&self, output: W) -> Result<(), RunError> {
        let mut accounts = Vec::new();
        for worker in &self.workers {
            let (answer, answers) = channel();
            send(worker, Request::Accounts(answer))
                .and_then(|()| answers.recv().map_err(|_| worker_stopped()))
                .map(|part| accounts.extend(part))
                .map_err(|error| RunError::Write(error.into()))?;
        }
        let accounts = accounts.iter().map(|(client, account)| (*client, account));
        output::write_accounts(accounts, output).map_err(RunError::Write)
    }
}

/// What every worker thread does until the ledger is dropped.
fn work(requests: Receiver<Request>) {
    let mut engine = Engine::new();
    // Sending an answer fails only if nobody waits for it anymore.
    for request in requests {
        match request {
            Request::Apply(batch, report) => {
                let mut summary = Summary::default();
                for (row, transaction) in batch {
                    summary.add(row, engine.apply(transaction));
                }
                let _ = report.send(summary);
            }
            Request::Accounts(answer) => {
                let accounts = engine.accounts();
                let copy = accounts.map(|(client, account)| (client, account.clone()));
                let _ = answer.send(copy.collect());
            }
        }
    }
}

fn send(worker: &SyncSender<Request>, request: Request) -> io::Result<()> {
    worker.send(request).map_err(|_| worker_stopped())
}

fn worker_stopped() -> io::Error {
    io::Error::other("a ledger worker has stopped")
}

/// Wraps an input and collects its parsed rows into batches for the workers.
///
/// The batches are sent whenever more input is needed. A fast input therefore
/// gives large batches, and a row from a slow one never waits for the next.
struct Feed<'a, R> {
    input: R,
    workers: &'a [SyncSender<Request>],
    batches: Vec<Batch>,
    report: Sender<Summary>,
    reports: Receiver<Summary>,
    summary: Summary,
}

impl<'a, R> Feed<'a, R> {
    fn new(input: R, workers: &'a [SyncSender<Request>]) -> Self {
        let (report, reports) = channel();
        Self {
            input,
            workers,
            batches: workers.iter().map(|_| Batch::new()).collect(),
            report,
            reports,
            summary: Summary::default(),
        }
    }

    fn add(&mut self, row: u64, transaction: Transaction) {
        let worker = usize::from(transaction.client()) % self.workers.len();
        self.batches[worker].push((row, transaction));
    }

    fn send_batches(&mut self) -> io::Result<()> {
        for (worker, batch) in self.workers.iter().zip(&mut self.batches) {
            if !batch.is_empty() {
                let batch = std::mem::take(batch);
                send(worker, Request::Apply(batch, self.report.clone()))?;
            }
        }
        // Collected along the way, so a long input does not pile up reports.
        while let Ok(summary) = self.reports.try_recv() {
            self.summary.merge(summary);
        }
        Ok(())
    }

    /// Sends what is left and waits until the workers have applied everything.
    fn finish(mut self) -> io::Result<Summary> {
        self.send_batches()?;
        // Every waiting batch holds a sender, so this ends after the last one.
        drop(self.report);
        for summary in self.reports {
            self.summary.merge(summary);
        }
        Ok(self.summary)
    }
}

impl<R: Read> Read for Feed<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.send_batches()?;
        self.input.read(buffer)
    }
}
