//! A small payments engine: it reads a CSV of transactions, keeps one account
//! per client and writes the final balances as CSV.
//!
//! There are two ways to run it, with the same rules and the same output:
//! [`single::run`] uses one thread, [`multi::run`] uses several.

mod account;
mod engine;
mod error;
mod runner;
mod transaction;

pub use account::Account;
pub use engine::Engine;
pub use error::{LedgerError, RecordError, RunError};
pub use runner::{Summary, multi, single};
pub use transaction::{Amount, ClientId, Transaction, TxId};
