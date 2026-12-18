use rust_decimal::Decimal;

use crate::error::LedgerError;
use crate::transaction::Amount;

/// A client's balances. `total` is always derived, never stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    available: Decimal,
    held: Decimal,
    locked: bool,
}

impl Account {
    pub fn available(&self) -> Decimal {
        self.available
    }

    pub fn held(&self) -> Decimal {
        self.held
    }

    pub fn total(&self) -> Decimal {
        // `set_balances` keeps both parts and their sum within `Amount::LIMIT`,
        // so this never saturates. It is only here to rule out a panic.
        self.available.saturating_add(self.held)
    }

    pub fn is_locked(&self) -> bool {
        self.locked
    }

    pub fn deposit(&mut self, amount: Amount) -> Result<(), LedgerError> {
        self.ensure_unlocked()?;
        self.set_balances(self.available.checked_add(amount.value()), Some(self.held))
    }

    pub fn withdraw(&mut self, amount: Amount) -> Result<(), LedgerError> {
        self.ensure_unlocked()?;
        if self.available < amount.value() {
            return Err(LedgerError::InsufficientFunds);
        }
        self.set_balances(self.available.checked_sub(amount.value()), Some(self.held))
    }

    /// Moves disputed funds from available to held. Available may go negative
    /// when the client has already spent part of the deposit.
    pub fn hold(&mut self, amount: Amount) -> Result<(), LedgerError> {
        self.set_balances(
            self.available.checked_sub(amount.value()),
            self.held.checked_add(amount.value()),
        )
    }

    /// Returns held funds to available after a dispute is resolved.
    pub fn release(&mut self, amount: Amount) -> Result<(), LedgerError> {
        self.set_balances(
            self.available.checked_add(amount.value()),
            self.held.checked_sub(amount.value()),
        )
    }

    /// Removes held funds for good and locks the account.
    pub fn charge_back(&mut self, amount: Amount) -> Result<(), LedgerError> {
        self.set_balances(Some(self.available), self.held.checked_sub(amount.value()))?;
        self.locked = true;
        Ok(())
    }

    fn ensure_unlocked(&self) -> Result<(), LedgerError> {
        if self.locked {
            Err(LedgerError::AccountLocked)
        } else {
            Ok(())
        }
    }

    /// The only place balances change. Both are replaced together or not at
    /// all, so a rejected operation cannot leave the account half updated.
    fn set_balances(
        &mut self,
        available: Option<Decimal>,
        held: Option<Decimal>,
    ) -> Result<(), LedgerError> {
        let within_limit = |value: &Decimal| value.abs() <= Amount::LIMIT;

        let (Some(available), Some(held)) = (available, held) else {
            return Err(LedgerError::BalanceOutOfRange);
        };
        let total = available
            .checked_add(held)
            .ok_or(LedgerError::BalanceOutOfRange)?;
        if ![available, held, total].iter().all(within_limit) {
            return Err(LedgerError::BalanceOutOfRange);
        }

        self.available = available;
        self.held = held;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(text: &str) -> Amount {
        text.parse().unwrap()
    }

    fn decimal(text: &str) -> Decimal {
        Decimal::from_str_exact(text).unwrap()
    }

    fn balances(account: &Account) -> (Decimal, Decimal, Decimal, bool) {
        (
            account.available(),
            account.held(),
            account.total(),
            account.is_locked(),
        )
    }

    fn expect(
        available: &str,
        held: &str,
        total: &str,
        locked: bool,
    ) -> (Decimal, Decimal, Decimal, bool) {
        (decimal(available), decimal(held), decimal(total), locked)
    }

    #[test]
    fn new_account_is_empty_and_unlocked() {
        assert_eq!(balances(&Account::default()), expect("0", "0", "0", false));
    }

    #[test]
    fn deposit_increases_available_and_total() {
        let mut account = Account::default();
        account.deposit(amount("10.5")).unwrap();
        account.deposit(amount("0.0001")).unwrap();
        assert_eq!(balances(&account), expect("10.5001", "0", "10.5001", false));
    }

    #[test]
    fn withdraw_decreases_available_and_total() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();
        account.withdraw(amount("3.25")).unwrap();
        assert_eq!(balances(&account), expect("6.75", "0", "6.75", false));
    }

    #[test]
    fn withdraw_may_empty_the_account() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();
        account.withdraw(amount("10")).unwrap();
        assert_eq!(balances(&account), expect("0", "0", "0", false));
    }

    #[test]
    fn withdraw_beyond_available_changes_nothing() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();
        assert_eq!(
            account.withdraw(amount("10.0001")),
            Err(LedgerError::InsufficientFunds)
        );
        assert_eq!(balances(&account), expect("10", "0", "10", false));
    }

    #[test]
    fn held_funds_cannot_be_withdrawn() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();
        account.hold(amount("6")).unwrap();
        assert_eq!(
            account.withdraw(amount("5")),
            Err(LedgerError::InsufficientFunds)
        );
        assert_eq!(balances(&account), expect("4", "6", "10", false));
    }

    #[test]
    fn hold_and_release_keep_the_total() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();

        account.hold(amount("4")).unwrap();
        assert_eq!(balances(&account), expect("6", "4", "10", false));

        account.release(amount("4")).unwrap();
        assert_eq!(balances(&account), expect("10", "0", "10", false));
    }

    #[test]
    fn hold_may_take_available_below_zero() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();
        account.withdraw(amount("8")).unwrap();
        account.hold(amount("10")).unwrap();
        assert_eq!(balances(&account), expect("-8", "10", "2", false));
    }

    #[test]
    fn charge_back_removes_held_funds_and_locks() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();
        account.hold(amount("10")).unwrap();
        account.charge_back(amount("10")).unwrap();
        assert_eq!(balances(&account), expect("0", "0", "0", true));
    }

    #[test]
    fn locked_account_rejects_deposits_and_withdrawals() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();
        account.deposit(amount("5")).unwrap();
        account.hold(amount("10")).unwrap();
        account.charge_back(amount("10")).unwrap();

        assert_eq!(
            account.deposit(amount("1")),
            Err(LedgerError::AccountLocked)
        );
        assert_eq!(
            account.withdraw(amount("1")),
            Err(LedgerError::AccountLocked)
        );
        assert_eq!(balances(&account), expect("5", "0", "5", true));
    }

    #[test]
    fn locked_account_still_allows_dispute_movements() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();
        account.deposit(amount("5")).unwrap();
        account.hold(amount("10")).unwrap();
        account.charge_back(amount("10")).unwrap();

        account.hold(amount("5")).unwrap();
        assert_eq!(balances(&account), expect("0", "5", "5", true));
        account.release(amount("5")).unwrap();
        assert_eq!(balances(&account), expect("5", "0", "5", true));
    }

    #[test]
    fn deposit_past_the_limit_changes_nothing() {
        let limit = Amount::new(Amount::LIMIT).unwrap();
        let mut account = Account::default();
        account.deposit(limit).unwrap();

        assert_eq!(
            account.deposit(amount("0.0001")),
            Err(LedgerError::BalanceOutOfRange)
        );
        assert_eq!(account.available(), Amount::LIMIT);
        assert_eq!(account.total(), Amount::LIMIT);
    }

    #[test]
    fn total_is_limited_even_when_each_part_fits() {
        let limit = Amount::new(Amount::LIMIT).unwrap();
        let mut account = Account::default();
        account.deposit(limit).unwrap();
        account.hold(limit).unwrap();
        assert_eq!(balances(&account).0, Decimal::ZERO);

        assert_eq!(
            account.deposit(amount("1")),
            Err(LedgerError::BalanceOutOfRange)
        );
        assert_eq!(account.total(), Amount::LIMIT);
    }

    #[test]
    fn charge_back_past_the_negative_limit_changes_nothing() {
        let limit = Amount::new(Amount::LIMIT).unwrap();
        let mut account = Account::default();
        // Deposit and withdraw the limit twice, then reverse both deposits.
        account.deposit(limit).unwrap();
        account.withdraw(limit).unwrap();
        account.deposit(limit).unwrap();
        account.withdraw(limit).unwrap();
        account.hold(limit).unwrap();
        account.charge_back(limit).unwrap();
        assert_eq!(account.total(), -Amount::LIMIT);

        let before = account.clone();
        assert_eq!(account.hold(limit), Err(LedgerError::BalanceOutOfRange));
        assert_eq!(account, before);
    }

    #[test]
    fn balances_stay_exact_at_the_limit() {
        let mut account = Account::default();
        account
            .deposit(Amount::new(Amount::LIMIT).unwrap())
            .unwrap();
        account.withdraw(amount("0.0001")).unwrap();
        assert_eq!(account.available(), decimal("999999999999999999.9999"));
    }

    #[test]
    fn a_balance_returning_to_zero_is_not_negative_zero() {
        let mut account = Account::default();
        account.deposit(amount("10")).unwrap();
        account.withdraw(amount("8")).unwrap();
        account.hold(amount("10")).unwrap();
        account.deposit(amount("8")).unwrap();
        assert_eq!(account.available().to_string(), "0");
    }
}
