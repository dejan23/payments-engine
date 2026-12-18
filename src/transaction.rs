use std::str::FromStr;

use rust_decimal::Decimal;
use serde::Deserialize;

use crate::error::RecordError;

pub type ClientId = u16;
pub type TxId = u32;

/// A strictly positive amount of money with at most four decimal places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Amount(Decimal);

impl Amount {
    pub const MAX_DECIMALS: u32 = 4;

    /// Upper bound for a single amount and for every account balance.
    ///
    /// `Decimal` carries about 28 significant digits. Staying this far below
    /// that keeps every sum and difference exact, with no silent rounding.
    ///
    /// The value is 10^18, spelled as the low and middle 32-bit words that
    /// the `const` constructor takes.
    pub const LIMIT: Decimal = Decimal::from_parts(0xA764_0000, 0x0DE0_B6B3, 0, false, 0);

    pub fn new(value: Decimal) -> Result<Self, RecordError> {
        if value <= Decimal::ZERO {
            return Err(RecordError::NonPositiveAmount);
        }
        if value.normalize().scale() > Self::MAX_DECIMALS {
            return Err(RecordError::TooManyDecimals);
        }
        if value > Self::LIMIT {
            return Err(RecordError::AmountTooLarge);
        }
        Ok(Self(value))
    }

    pub fn value(self) -> Decimal {
        self.0
    }
}

impl FromStr for Amount {
    type Err = RecordError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // The decimal parser also takes signs and digit separators. Only
        // plain digits with an optional decimal point are valid here.
        if !text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
        {
            return Err(RecordError::MalformedAmount);
        }
        let value = Decimal::from_str_exact(text).map_err(|_| RecordError::MalformedAmount)?;
        Self::new(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transaction {
    Deposit {
        client: ClientId,
        tx: TxId,
        amount: Amount,
    },
    Withdrawal {
        client: ClientId,
        tx: TxId,
        amount: Amount,
    },
    Dispute {
        client: ClientId,
        tx: TxId,
    },
    Resolve {
        client: ClientId,
        tx: TxId,
    },
    Chargeback {
        client: ClientId,
        tx: TxId,
    },
}

impl Transaction {
    /// The client who sent this transaction.
    pub fn client(&self) -> ClientId {
        match *self {
            Self::Deposit { client, .. }
            | Self::Withdrawal { client, .. }
            | Self::Dispute { client, .. }
            | Self::Resolve { client, .. }
            | Self::Chargeback { client, .. } => client,
        }
    }
}

/// One CSV row exactly as it appears in the input, before validation.
#[derive(Debug, Deserialize)]
pub(crate) struct RawRecord<'a> {
    #[serde(rename = "type")]
    kind: Kind,
    client: ClientId,
    tx: TxId,
    // Kept as text so the amount is never parsed through a float.
    #[serde(default)]
    amount: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Deposit,
    Withdrawal,
    Dispute,
    Resolve,
    Chargeback,
}

impl TryFrom<RawRecord<'_>> for Transaction {
    type Error = RecordError;

    fn try_from(record: RawRecord<'_>) -> Result<Self, Self::Error> {
        let RawRecord {
            kind,
            client,
            tx,
            amount,
        } = record;
        let amount = || amount.ok_or(RecordError::MissingAmount)?.parse::<Amount>();

        Ok(match kind {
            Kind::Deposit => Transaction::Deposit {
                client,
                tx,
                amount: amount()?,
            },
            Kind::Withdrawal => Transaction::Withdrawal {
                client,
                tx,
                amount: amount()?,
            },
            Kind::Dispute => Transaction::Dispute { client, tx },
            Kind::Resolve => Transaction::Resolve { client, tx },
            Kind::Chargeback => Transaction::Chargeback { client, tx },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(text: &str) -> Result<Decimal, RecordError> {
        text.parse::<Amount>().map(Amount::value)
    }

    fn decimal(text: &str) -> Decimal {
        Decimal::from_str_exact(text).unwrap()
    }

    #[test]
    fn limit_is_ten_to_the_eighteenth() {
        assert_eq!(Amount::LIMIT, decimal("1000000000000000000"));
    }

    #[test]
    fn accepts_up_to_four_decimal_places() {
        assert_eq!(amount("1"), Ok(decimal("1")));
        assert_eq!(amount("1.5"), Ok(decimal("1.5")));
        assert_eq!(amount("1."), Ok(decimal("1")));
        assert_eq!(amount(".5"), Ok(decimal("0.5")));
        assert_eq!(amount("01.5"), Ok(decimal("1.5")));
        assert_eq!(amount("0.0001"), Ok(decimal("0.0001")));
        assert_eq!(amount("123456.7891"), Ok(decimal("123456.7891")));
    }

    #[test]
    fn trailing_zeros_do_not_count_as_precision() {
        assert_eq!(amount("2.500000"), Ok(decimal("2.5")));
    }

    #[test]
    fn rejects_more_than_four_decimal_places() {
        assert_eq!(amount("1.00001"), Err(RecordError::TooManyDecimals));
        assert_eq!(amount("0.12345"), Err(RecordError::TooManyDecimals));
    }

    #[test]
    fn rejects_zero() {
        assert_eq!(amount("0"), Err(RecordError::NonPositiveAmount));
        assert_eq!(amount("0.0000"), Err(RecordError::NonPositiveAmount));
    }

    #[test]
    fn rejects_anything_but_plain_digits() {
        for text in [
            "", "-1", "+1", "1e3", "1_000", "abc", "1.2.3", "$5", "1,5", "NaN", ".",
        ] {
            assert_eq!(amount(text), Err(RecordError::MalformedAmount), "{text:?}");
        }
    }

    #[test]
    fn rejects_digits_beyond_what_a_decimal_can_hold() {
        let text = format!("1.{}1", "0".repeat(40));
        assert_eq!(amount(&text), Err(RecordError::MalformedAmount));
    }

    #[test]
    fn enforces_the_limit() {
        assert_eq!(amount("1000000000000000000"), Ok(Amount::LIMIT));
        assert_eq!(
            amount("1000000000000000000.0001"),
            Err(RecordError::AmountTooLarge)
        );
    }

    #[test]
    fn new_rejects_negative_values() {
        assert_eq!(
            Amount::new(decimal("-1")),
            Err(RecordError::NonPositiveAmount)
        );
    }

    fn parse(row: &str) -> Result<Transaction, String> {
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .trim(csv::Trim::All)
            .from_reader(row.as_bytes());
        let headers = csv::StringRecord::from(vec!["type", "client", "tx", "amount"]);
        let record = reader.records().next().unwrap().unwrap();
        let raw: RawRecord = record
            .deserialize(Some(&headers))
            .map_err(|error| error.to_string())?;
        Transaction::try_from(raw).map_err(|error| error.to_string())
    }

    #[test]
    fn parses_every_transaction_type() {
        let amount = "2.5".parse::<Amount>().unwrap();
        assert_eq!(
            parse("deposit,1,10,2.5"),
            Ok(Transaction::Deposit {
                client: 1,
                tx: 10,
                amount
            })
        );
        assert_eq!(
            parse("withdrawal,1,11,2.5"),
            Ok(Transaction::Withdrawal {
                client: 1,
                tx: 11,
                amount
            })
        );
        assert_eq!(
            parse("dispute,1,10,"),
            Ok(Transaction::Dispute { client: 1, tx: 10 })
        );
        assert_eq!(
            parse("resolve,1,10,"),
            Ok(Transaction::Resolve { client: 1, tx: 10 })
        );
        assert_eq!(
            parse("chargeback,1,10,"),
            Ok(Transaction::Chargeback { client: 1, tx: 10 })
        );
    }

    #[test]
    fn accepts_surrounding_whitespace() {
        assert_eq!(
            parse("  deposit ,  7,8 ,  1.25  "),
            parse("deposit,7,8,1.25")
        );
    }

    #[test]
    fn accepts_rows_without_the_amount_column() {
        assert_eq!(
            parse("dispute,1,10"),
            Ok(Transaction::Dispute { client: 1, tx: 10 })
        );
    }

    #[test]
    fn ignores_an_amount_on_dispute_rows() {
        assert_eq!(
            parse("resolve,1,10,99.5"),
            Ok(Transaction::Resolve { client: 1, tx: 10 })
        );
        assert_eq!(
            parse("dispute,1,10,nonsense"),
            Ok(Transaction::Dispute { client: 1, tx: 10 })
        );
    }

    #[test]
    fn deposits_and_withdrawals_need_an_amount() {
        let missing = Err(RecordError::MissingAmount.to_string());
        assert_eq!(parse("deposit,1,10,"), missing);
        assert_eq!(parse("withdrawal,1,10"), missing);
    }

    #[test]
    fn rejects_unknown_types_and_out_of_range_ids() {
        assert!(parse("transfer,1,10,1").is_err());
        assert!(parse("Deposit,1,10,1").is_err());
        assert!(parse("deposit,65536,10,1").is_err());
        assert!(parse("deposit,-1,10,1").is_err());
        assert!(parse("deposit,one,10,1").is_err());
        assert!(parse("deposit,1,4294967296,1").is_err());
        assert!(parse("deposit,1,,1").is_err());
    }
}
