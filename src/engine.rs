use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use crate::account::Account;
use crate::error::LedgerError;
use crate::transaction::{Amount, ClientId, Transaction, TxId};

/// Applies transactions in order and keeps the resulting account balances.
#[derive(Debug, Default)]
pub struct Engine {
    accounts: HashMap<ClientId, Account>,
    deposits: HashMap<TxId, Deposit>,
    // Withdrawals cannot be disputed. Their IDs are kept only to refuse a
    // second transaction with the same one.
    withdrawals: HashSet<TxId>,
}

#[derive(Debug)]
struct Deposit {
    client: ClientId,
    amount: Amount,
    state: DepositState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DepositState {
    Settled,
    Disputed,
    ChargedBack,
}

impl Engine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one transaction. On error nothing has changed, except that a
    /// deposit or withdrawal always makes sure its client has an account.
    pub fn apply(&mut self, transaction: Transaction) -> Result<(), LedgerError> {
        match transaction {
            Transaction::Deposit { client, tx, amount } => self.deposit(client, tx, amount),
            Transaction::Withdrawal { client, tx, amount } => self.withdraw(client, tx, amount),
            Transaction::Dispute { client, tx } => self.dispute(client, tx),
            Transaction::Resolve { client, tx } => self.resolve(client, tx),
            Transaction::Chargeback { client, tx } => self.chargeback(client, tx),
        }
    }

    /// Every account seen so far, in no particular order.
    pub fn accounts(&self) -> impl Iterator<Item = (ClientId, &Account)> {
        self.accounts
            .iter()
            .map(|(client, account)| (*client, account))
    }

    fn deposit(&mut self, client: ClientId, tx: TxId, amount: Amount) -> Result<(), LedgerError> {
        let account = self.accounts.entry(client).or_default();
        if self.withdrawals.contains(&tx) {
            return Err(LedgerError::DuplicateTransaction(tx));
        }
        let Entry::Vacant(slot) = self.deposits.entry(tx) else {
            return Err(LedgerError::DuplicateTransaction(tx));
        };
        account.deposit(amount)?;
        slot.insert(Deposit {
            client,
            amount,
            state: DepositState::Settled,
        });
        Ok(())
    }

    fn withdraw(&mut self, client: ClientId, tx: TxId, amount: Amount) -> Result<(), LedgerError> {
        let account = self.accounts.entry(client).or_default();
        if self.deposits.contains_key(&tx) || self.withdrawals.contains(&tx) {
            return Err(LedgerError::DuplicateTransaction(tx));
        }
        account.withdraw(amount)?;
        self.withdrawals.insert(tx);
        Ok(())
    }

    fn dispute(&mut self, client: ClientId, tx: TxId) -> Result<(), LedgerError> {
        let (deposit, account) = self.deposit_and_account(client, tx)?;
        match deposit.state {
            DepositState::Settled => {}
            DepositState::Disputed => return Err(LedgerError::AlreadyDisputed(tx)),
            DepositState::ChargedBack => return Err(LedgerError::ChargedBack(tx)),
        }
        account.hold(deposit.amount)?;
        deposit.state = DepositState::Disputed;
        Ok(())
    }

    fn resolve(&mut self, client: ClientId, tx: TxId) -> Result<(), LedgerError> {
        let (deposit, account) = self.disputed_deposit_and_account(client, tx)?;
        account.release(deposit.amount)?;
        deposit.state = DepositState::Settled;
        Ok(())
    }

    fn chargeback(&mut self, client: ClientId, tx: TxId) -> Result<(), LedgerError> {
        let (deposit, account) = self.disputed_deposit_and_account(client, tx)?;
        account.charge_back(deposit.amount)?;
        deposit.state = DepositState::ChargedBack;
        Ok(())
    }

    fn disputed_deposit_and_account(
        &mut self,
        client: ClientId,
        tx: TxId,
    ) -> Result<(&mut Deposit, &mut Account), LedgerError> {
        let (deposit, account) = self.deposit_and_account(client, tx)?;
        match deposit.state {
            DepositState::Disputed => Ok((deposit, account)),
            DepositState::Settled => Err(LedgerError::NotDisputed(tx)),
            DepositState::ChargedBack => Err(LedgerError::ChargedBack(tx)),
        }
    }

    /// Looks up a deposit together with its owner's account, refusing the
    /// request when it names a different client than the one who deposited.
    fn deposit_and_account(
        &mut self,
        client: ClientId,
        tx: TxId,
    ) -> Result<(&mut Deposit, &mut Account), LedgerError> {
        let deposit = self
            .deposits
            .get_mut(&tx)
            .ok_or(LedgerError::UnknownDeposit(tx))?;
        if deposit.client != client {
            return Err(LedgerError::ClientMismatch(tx));
        }
        // A stored deposit always has an account, because the account is
        // created before the deposit is recorded.
        let account = self
            .accounts
            .get_mut(&client)
            .ok_or(LedgerError::UnknownDeposit(tx))?;
        Ok((deposit, account))
    }
}

#[cfg(test)]
mod tests {
    use rust_decimal::Decimal;

    use super::*;

    fn amount(text: &str) -> Amount {
        text.parse().unwrap()
    }

    fn deposit(client: ClientId, tx: TxId, value: &str) -> Transaction {
        Transaction::Deposit {
            client,
            tx,
            amount: amount(value),
        }
    }

    fn withdrawal(client: ClientId, tx: TxId, value: &str) -> Transaction {
        Transaction::Withdrawal {
            client,
            tx,
            amount: amount(value),
        }
    }

    fn dispute(client: ClientId, tx: TxId) -> Transaction {
        Transaction::Dispute { client, tx }
    }

    fn resolve(client: ClientId, tx: TxId) -> Transaction {
        Transaction::Resolve { client, tx }
    }

    fn chargeback(client: ClientId, tx: TxId) -> Transaction {
        Transaction::Chargeback { client, tx }
    }

    fn engine_with(transactions: &[Transaction]) -> Engine {
        let mut engine = Engine::new();
        for transaction in transactions {
            engine.apply(*transaction).unwrap();
        }
        engine
    }

    /// Available, held, total and locked for one client.
    fn state(engine: &Engine, client: ClientId) -> (String, String, String, bool) {
        let account = &engine.accounts[&client];
        (
            account.available().normalize().to_string(),
            account.held().normalize().to_string(),
            account.total().normalize().to_string(),
            account.is_locked(),
        )
    }

    fn expect(
        available: &str,
        held: &str,
        total: &str,
        locked: bool,
    ) -> (String, String, String, bool) {
        (available.into(), held.into(), total.into(), locked)
    }

    #[test]
    fn deposits_and_withdrawals_update_the_right_client() {
        let engine = engine_with(&[
            deposit(1, 1, "5"),
            deposit(2, 2, "7.5"),
            withdrawal(1, 3, "1.25"),
        ]);
        assert_eq!(state(&engine, 1), expect("3.75", "0", "3.75", false));
        assert_eq!(state(&engine, 2), expect("7.5", "0", "7.5", false));
    }

    #[test]
    fn failed_withdrawal_for_new_client_creates_an_empty_account() {
        let mut engine = Engine::new();
        assert_eq!(
            engine.apply(withdrawal(9, 1, "1")),
            Err(LedgerError::InsufficientFunds)
        );
        assert_eq!(state(&engine, 9), expect("0", "0", "0", false));
    }

    #[test]
    fn duplicate_deposit_id_is_rejected() {
        let mut engine = engine_with(&[deposit(1, 1, "5")]);
        assert_eq!(
            engine.apply(deposit(1, 1, "5")),
            Err(LedgerError::DuplicateTransaction(1))
        );
        assert_eq!(
            engine.apply(deposit(2, 1, "5")),
            Err(LedgerError::DuplicateTransaction(1))
        );
        assert_eq!(state(&engine, 1), expect("5", "0", "5", false));
        assert_eq!(state(&engine, 2), expect("0", "0", "0", false));
    }

    #[test]
    fn withdrawal_ids_cannot_be_reused() {
        let mut engine = engine_with(&[deposit(1, 1, "10"), withdrawal(1, 2, "4")]);
        for transaction in [
            withdrawal(1, 2, "4"),
            withdrawal(1, 1, "4"),
            deposit(1, 2, "5"),
        ] {
            assert!(matches!(
                engine.apply(transaction),
                Err(LedgerError::DuplicateTransaction(_))
            ));
        }
        assert_eq!(
            engine.apply(dispute(1, 2)),
            Err(LedgerError::UnknownDeposit(2))
        );
        assert_eq!(state(&engine, 1), expect("6", "0", "6", false));
    }

    #[test]
    fn refused_withdrawal_can_be_sent_again() {
        let mut engine = Engine::new();
        assert_eq!(
            engine.apply(withdrawal(1, 2, "4")),
            Err(LedgerError::InsufficientFunds)
        );
        engine.apply(deposit(1, 1, "10")).unwrap();
        engine.apply(withdrawal(1, 2, "4")).unwrap();
        assert_eq!(state(&engine, 1), expect("6", "0", "6", false));
    }

    #[test]
    fn rejected_deposit_is_not_remembered() {
        let mut engine = engine_with(&[deposit(1, 1, "5"), dispute(1, 1), chargeback(1, 1)]);
        assert_eq!(
            engine.apply(deposit(1, 2, "5")),
            Err(LedgerError::AccountLocked)
        );
        assert_eq!(
            engine.apply(dispute(1, 2)),
            Err(LedgerError::UnknownDeposit(2))
        );
    }

    #[test]
    fn dispute_holds_the_deposit() {
        let engine = engine_with(&[deposit(1, 1, "5"), deposit(1, 2, "3"), dispute(1, 1)]);
        assert_eq!(state(&engine, 1), expect("3", "5", "8", false));
    }

    #[test]
    fn resolve_releases_the_deposit() {
        let engine = engine_with(&[deposit(1, 1, "5"), dispute(1, 1), resolve(1, 1)]);
        assert_eq!(state(&engine, 1), expect("5", "0", "5", false));
    }

    #[test]
    fn chargeback_removes_the_deposit_and_locks() {
        let engine = engine_with(&[
            deposit(1, 1, "5"),
            deposit(1, 2, "3"),
            dispute(1, 1),
            chargeback(1, 1),
        ]);
        assert_eq!(state(&engine, 1), expect("3", "0", "3", true));
    }

    #[test]
    fn disputing_spent_funds_takes_available_negative() {
        let mut engine = engine_with(&[deposit(1, 1, "10"), withdrawal(1, 2, "8"), dispute(1, 1)]);
        assert_eq!(state(&engine, 1), expect("-8", "10", "2", false));

        engine.apply(chargeback(1, 1)).unwrap();
        assert_eq!(state(&engine, 1), expect("-8", "0", "-8", true));
    }

    #[test]
    fn deposit_can_be_disputed_again_after_resolve() {
        let engine = engine_with(&[
            deposit(1, 1, "5"),
            dispute(1, 1),
            resolve(1, 1),
            dispute(1, 1),
            chargeback(1, 1),
        ]);
        assert_eq!(state(&engine, 1), expect("0", "0", "0", true));
    }

    #[test]
    fn double_dispute_is_rejected() {
        let mut engine = engine_with(&[deposit(1, 1, "5"), dispute(1, 1)]);
        assert_eq!(
            engine.apply(dispute(1, 1)),
            Err(LedgerError::AlreadyDisputed(1))
        );
        assert_eq!(state(&engine, 1), expect("0", "5", "5", false));
    }

    #[test]
    fn resolve_and_chargeback_need_an_open_dispute() {
        let mut engine = engine_with(&[deposit(1, 1, "5")]);
        assert_eq!(
            engine.apply(resolve(1, 1)),
            Err(LedgerError::NotDisputed(1))
        );
        assert_eq!(
            engine.apply(chargeback(1, 1)),
            Err(LedgerError::NotDisputed(1))
        );
        assert_eq!(state(&engine, 1), expect("5", "0", "5", false));

        // A resolved dispute is closed again.
        engine.apply(dispute(1, 1)).unwrap();
        engine.apply(resolve(1, 1)).unwrap();
        assert_eq!(
            engine.apply(resolve(1, 1)),
            Err(LedgerError::NotDisputed(1))
        );
        assert_eq!(
            engine.apply(chargeback(1, 1)),
            Err(LedgerError::NotDisputed(1))
        );
        assert_eq!(state(&engine, 1), expect("5", "0", "5", false));
    }

    #[test]
    fn charged_back_deposit_is_final() {
        let mut engine = engine_with(&[deposit(1, 1, "5"), dispute(1, 1), chargeback(1, 1)]);
        for transaction in [dispute(1, 1), resolve(1, 1), chargeback(1, 1)] {
            assert_eq!(engine.apply(transaction), Err(LedgerError::ChargedBack(1)));
        }
        assert_eq!(state(&engine, 1), expect("0", "0", "0", true));
    }

    #[test]
    fn unknown_deposit_is_rejected_without_creating_an_account() {
        let mut engine = Engine::new();
        for transaction in [dispute(1, 7), resolve(1, 7), chargeback(1, 7)] {
            assert_eq!(
                engine.apply(transaction),
                Err(LedgerError::UnknownDeposit(7))
            );
        }
        assert_eq!(engine.accounts().count(), 0);
    }

    #[test]
    fn withdrawals_cannot_be_disputed() {
        let mut engine = engine_with(&[deposit(1, 1, "5"), withdrawal(1, 2, "2")]);
        assert_eq!(
            engine.apply(dispute(1, 2)),
            Err(LedgerError::UnknownDeposit(2))
        );
        assert_eq!(state(&engine, 1), expect("3", "0", "3", false));
    }

    #[test]
    fn another_client_cannot_touch_a_deposit() {
        let mut engine = engine_with(&[deposit(1, 1, "5"), deposit(2, 2, "1")]);
        assert_eq!(
            engine.apply(dispute(2, 1)),
            Err(LedgerError::ClientMismatch(1))
        );

        engine.apply(dispute(1, 1)).unwrap();
        assert_eq!(
            engine.apply(resolve(2, 1)),
            Err(LedgerError::ClientMismatch(1))
        );
        assert_eq!(
            engine.apply(chargeback(2, 1)),
            Err(LedgerError::ClientMismatch(1))
        );
        assert_eq!(state(&engine, 1), expect("0", "5", "5", false));
        assert_eq!(state(&engine, 2), expect("1", "0", "1", false));
    }

    #[test]
    fn locked_account_still_settles_earlier_deposits() {
        let mut engine = engine_with(&[
            deposit(1, 1, "5"),
            deposit(1, 2, "3"),
            deposit(1, 3, "2"),
            dispute(1, 1),
            chargeback(1, 1),
        ]);
        assert_eq!(
            engine.apply(withdrawal(1, 4, "1")),
            Err(LedgerError::AccountLocked)
        );

        engine.apply(dispute(1, 2)).unwrap();
        engine.apply(resolve(1, 2)).unwrap();
        engine.apply(dispute(1, 3)).unwrap();
        engine.apply(chargeback(1, 3)).unwrap();
        assert_eq!(state(&engine, 1), expect("3", "0", "3", true));
    }

    #[test]
    fn rejected_dispute_leaves_the_deposit_settled() {
        let limit = Amount::new(Amount::LIMIT).unwrap();
        let big_deposit = |tx| Transaction::Deposit {
            client: 1,
            tx,
            amount: limit,
        };
        let big_withdrawal = |tx| Transaction::Withdrawal {
            client: 1,
            tx,
            amount: limit,
        };
        let mut engine = engine_with(&[
            big_deposit(1),
            big_withdrawal(2),
            big_deposit(3),
            big_withdrawal(4),
            dispute(1, 1),
        ]);

        // Holding the second deposit as well would push available past the limit.
        assert_eq!(
            engine.apply(dispute(1, 3)),
            Err(LedgerError::BalanceOutOfRange)
        );
        assert_eq!(engine.accounts[&1].available(), -Amount::LIMIT);
        assert_eq!(engine.accounts[&1].held(), Amount::LIMIT);

        // Still settled, so it can be disputed once there is room again.
        engine.apply(resolve(1, 1)).unwrap();
        engine.apply(dispute(1, 3)).unwrap();
        assert_eq!(engine.accounts[&1].total(), Decimal::ZERO);
    }
}
