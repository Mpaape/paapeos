//! Personal finance: what the owner's accounts hold, read from a finance
//! manager. Sensitive (ADR 25).

use crate::personal::money::{totals, DecimalError, Money};
use serde::{Deserialize, Serialize};

/// What kind of account it is, in words that fit every finance manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum AccountKind {
    /// An everyday account.
    Checking,
    /// Savings.
    Savings,
    /// A credit card.
    CreditCard,
    /// Cash in a wallet.
    Cash,
    /// An account shared with someone else.
    Shared,
    /// Any other kind of asset account.
    Other,
    /// A kind this build does not know, sent by a newer server.
    #[serde(other)]
    Unknown,
}

impl AccountKind {
    /// Its name in the JSON API and in translations (`finance.kind.<slug>`).
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            AccountKind::Checking => "checking",
            AccountKind::Savings => "savings",
            AccountKind::CreditCard => "credit_card",
            AccountKind::Cash => "cash",
            AccountKind::Shared => "shared",
            AccountKind::Other => "other",
            AccountKind::Unknown => "unknown",
        }
    }
}

/// One account and what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Its name, as the owner wrote it.
    pub name: String,
    /// What kind of account it is.
    pub kind: AccountKind,
    /// What it holds now, exactly, in its currency.
    pub balance: Money,
    /// Whether the owner counts it in their net worth; only those enter
    /// [`Finance::totals`].
    pub counted: bool,
}

/// What the owner's accounts hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finance {
    /// One total per currency of the counted accounts, never converted:
    /// the main thing a screen shows.
    pub totals: Vec<Money>,
    /// The active accounts, largest balance first within each currency.
    pub accounts: Vec<Account>,
}

impl Finance {
    /// The accounts and their totals.
    ///
    /// # Errors
    ///
    /// [`DecimalError`] when a total does not fit.
    pub fn new(mut accounts: Vec<Account>) -> Result<Finance, DecimalError> {
        let totals = totals(
            accounts
                .iter()
                .filter(|account| account.counted)
                .map(|account| &account.balance),
        )?;
        accounts.sort_by(|a, b| {
            a.balance
                .currency
                .cmp(&b.balance.currency)
                .then_with(|| compare(&b.balance, &a.balance))
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(Finance { totals, accounts })
    }
}

/// Orders two amounts of the same currency.
fn compare(a: &Money, b: &Money) -> std::cmp::Ordering {
    let (a_units, a_scale) = a.amount.parts();
    let (b_units, b_scale) = b.amount.parts();
    let scale = a_scale.max(b_scale);
    let widen = |units: i128, from: u32| {
        10i128
            .checked_pow(scale - from)
            .and_then(|factor| units.checked_mul(factor))
    };
    match (widen(a_units, a_scale), widen(b_units, b_scale)) {
        (Some(a), Some(b)) => a.cmp(&b),
        _ => std::cmp::Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personal::money::Currency;

    fn account(name: &str, amount: &str, currency: &str, counted: bool) -> Account {
        Account {
            name: name.into(),
            kind: AccountKind::Checking,
            balance: Money {
                amount: amount.parse().unwrap(),
                currency: Currency::new(currency).unwrap(),
                places: 2,
            },
            counted,
        }
    }

    #[test]
    fn totals_are_per_currency_and_only_of_counted_accounts() {
        let finance = Finance::new(vec![
            account("Wallet", "10.05", "EUR", true),
            account("Bank", "1000.10", "EUR", true),
            account("Kept apart", "500", "EUR", false),
            account("Travel", "-3.5", "USD", true),
        ])
        .unwrap();
        assert_eq!(finance.totals.len(), 2);
        assert_eq!(finance.totals[0].amount.to_string(), "1010.15");
        assert_eq!(finance.totals[1].amount.to_string(), "-3.5");
        let names: Vec<&str> = finance.accounts.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["Bank", "Kept apart", "Wallet", "Travel"]);
    }

    #[test]
    fn a_kind_this_build_does_not_know_still_reads() {
        let kind: AccountKind = serde_json::from_str("\"crypto_vault\"").unwrap();
        assert_eq!(kind, AccountKind::Unknown);
    }
}
