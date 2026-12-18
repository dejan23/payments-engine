use thiserror::Error;

use crate::transaction::TxId;

/// Why a CSV row could not be turned into a transaction.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum RecordError {
    /// Not valid UTF-8, or a field that is missing or has the wrong type.
    #[error("{0}")]
    Unreadable(String),
    #[error("row has a line break in it, possibly from an unclosed quote")]
    LineBreak,
    #[error("row has more fields than the header")]
    TooManyFields,
    /// Printed with special characters escaped, since it can be any text.
    #[error("unknown transaction type {0:?}")]
    UnknownType(String),
    #[error("deposits and withdrawals need an amount")]
    MissingAmount,
    #[error("amount is not a plain decimal number")]
    MalformedAmount,
    #[error("amount must be greater than zero")]
    NonPositiveAmount,
    #[error("amount has more than four decimal places")]
    TooManyDecimals,
    #[error("amount is too large")]
    AmountTooLarge,
}

/// Why a well-formed transaction was not applied. The ledger is left untouched.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum LedgerError {
    #[error("account is locked")]
    AccountLocked,
    #[error("insufficient available funds")]
    InsufficientFunds,
    #[error("balance would leave the supported range")]
    BalanceOutOfRange,
    #[error("transaction {0} already exists")]
    DuplicateTransaction(TxId),
    #[error("no deposit with id {0}")]
    UnknownDeposit(TxId),
    #[error("deposit {0} belongs to another client")]
    ClientMismatch(TxId),
    #[error("deposit {0} is already under dispute")]
    AlreadyDisputed(TxId),
    #[error("deposit {0} is not under dispute")]
    NotDisputed(TxId),
    #[error("deposit {0} was already charged back")]
    ChargedBack(TxId),
}

/// A failure that stops the whole run, as opposed to a single bad row.
#[derive(Debug, Error)]
pub enum RunError {
    #[error("cannot read input: {0}")]
    Read(#[source] csv::Error),
    #[error("the header row has a line break in it, possibly from an unclosed quote")]
    HeaderLineBreak,
    #[error("the header row has no {0:?} column")]
    MissingColumn(&'static str),
    #[error("the header row has more than one {0:?} column")]
    DuplicateColumn(&'static str),
    #[error("cannot write output: {0}")]
    Write(#[source] csv::Error),
}
