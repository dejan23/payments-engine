use std::io::Write;

use rust_decimal::Decimal;

use crate::account::Account;
use crate::transaction::ClientId;

/// Writes one row per account, ordered by client.
pub(crate) fn write_accounts<'a, W: Write>(
    accounts: impl Iterator<Item = (ClientId, &'a Account)>,
    output: W,
) -> Result<(), csv::Error> {
    let mut accounts: Vec<_> = accounts.collect();
    accounts.sort_unstable_by_key(|(client, _)| *client);

    let mut writer = csv::Writer::from_writer(output);
    writer.write_record(["client", "available", "held", "total", "locked"])?;
    for (client, account) in accounts {
        writer.write_record([
            client.to_string(),
            format_balance(account.available()),
            format_balance(account.held()),
            format_balance(account.total()),
            account.is_locked().to_string(),
        ])?;
    }
    writer.flush()?;
    Ok(())
}

/// Drops trailing zeros, and with them any negative zero.
fn format_balance(value: Decimal) -> String {
    value.normalize().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_balances_without_trailing_zeros() {
        let format = |text| format_balance(Decimal::from_str_exact(text).unwrap());
        assert_eq!(format("1.5000"), "1.5");
        assert_eq!(format("2.0"), "2");
        assert_eq!(format("0.0001"), "0.0001");
        assert_eq!(format("-8.00"), "-8");
        assert_eq!(format("0.0000"), "0");
        assert_eq!(format("-0.0"), "0");
    }
}
