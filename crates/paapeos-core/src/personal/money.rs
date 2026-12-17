//! Exact amounts of money: a decimal number and its currency, never a
//! floating-point number.
//!
//! A [`Decimal`] is an integer of units and a scale (`12345` and `2` are
//! `123.45`). It is read from and written to text, so the JSON API carries
//! `"123.45"`, never `123.45`: no reader can lose a cent to binary
//! fractions. Amounts of different currencies are never added together.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// The most digits after the point a [`Decimal`] keeps.
pub const SCALE_MAX: u32 = 18;

/// The most digits a [`Decimal`] is read with, before and after the point.
pub const DIGITS_MAX: usize = 36;

/// An exact decimal number: `units / 10^scale`.
///
/// # Examples
///
/// ```
/// use paapeos_core::personal::money::Decimal;
///
/// let a: Decimal = "0.10".parse()?;
/// let b: Decimal = "0.20".parse()?;
/// assert_eq!(a.checked_add(b).unwrap().to_string(), "0.3");
/// assert_eq!("-1234.500000000000".parse::<Decimal>()?.to_string(), "-1234.5");
/// # Ok::<(), paapeos_core::personal::money::DecimalError>(())
/// ```
#[derive(Debug, Clone, Copy)]
pub struct Decimal {
    units: i128,
    scale: u32,
}

/// Why a text is not a [`Decimal`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a decimal number: {0}")]
pub struct DecimalError(&'static str);

impl Decimal {
    /// Zero.
    pub const ZERO: Decimal = Decimal { units: 0, scale: 0 };

    /// `units / 10^scale`.
    ///
    /// # Errors
    ///
    /// [`DecimalError`] when `scale` is above [`SCALE_MAX`].
    pub fn new(units: i128, scale: u32) -> Result<Decimal, DecimalError> {
        if scale > SCALE_MAX {
            return Err(DecimalError("too many digits after the point"));
        }
        Ok(Decimal { units, scale }.normalized())
    }

    /// The integer of units and the scale, after trailing zeros were
    /// dropped: `1.50` is `(15, 1)`.
    #[must_use]
    pub fn parts(self) -> (i128, u32) {
        (self.units, self.scale)
    }

    /// Whether it is below zero.
    #[must_use]
    pub fn is_negative(self) -> bool {
        self.units < 0
    }

    /// Whether it is zero.
    #[must_use]
    pub fn is_zero(self) -> bool {
        self.units == 0
    }

    fn normalized(mut self) -> Decimal {
        while self.scale > 0 && self.units % 10 == 0 {
            self.units /= 10;
            self.scale -= 1;
        }
        if self.units == 0 {
            self.scale = 0;
        }
        self
    }

    /// `units` written with `scale` digits after the point.
    fn rescaled(self, scale: u32) -> Option<i128> {
        self.units
            .checked_mul(10i128.checked_pow(scale - self.scale)?)
    }

    /// The exact sum, or `None` when it does not fit.
    #[must_use]
    pub fn checked_add(self, other: Decimal) -> Option<Decimal> {
        let scale = self.scale.max(other.scale);
        let units = self.rescaled(scale)?.checked_add(other.rescaled(scale)?)?;
        Some(Decimal { units, scale }.normalized())
    }

    /// The exact difference, or `None` when it does not fit.
    #[must_use]
    pub fn checked_sub(self, other: Decimal) -> Option<Decimal> {
        self.checked_add(Decimal {
            units: other.units.checked_neg()?,
            scale: other.scale,
        })
    }

    /// Text with exactly `places` digits after the point, the last one
    /// rounded half away from zero when the number has more, and the
    /// integer part grouped by three with `group`: `(2, '.', ',')` writes
    /// `1234.5` as `1,234.50`. For showing only: the value itself is never
    /// rounded.
    #[must_use]
    pub fn format(self, places: u32, point: char, group: char) -> String {
        let places = places.min(SCALE_MAX);
        let negative = self.units < 0;
        let mut magnitude = self.units.unsigned_abs();
        if self.scale > places {
            let divisor = 10u128.pow(self.scale - places);
            let rest = magnitude % divisor;
            magnitude /= divisor;
            if rest * 2 >= divisor {
                magnitude += 1;
            }
        } else {
            magnitude = magnitude.saturating_mul(10u128.pow(places - self.scale));
        }
        let digits = magnitude.to_string();
        let width = places as usize + 1;
        let digits = format!("{digits:0>width$}");
        let (whole, fraction) = digits.split_at(digits.len() - places as usize);
        let mut out = String::new();
        if negative && magnitude != 0 {
            out.push('-');
        }
        for (index, digit) in whole.chars().enumerate() {
            if index > 0 && (whole.len() - index) % 3 == 0 {
                out.push(group);
            }
            out.push(digit);
        }
        if places > 0 {
            out.push(point);
            out.push_str(fraction);
        }
        out
    }
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Decimal) -> bool {
        let (a, b) = (self.normalized(), other.normalized());
        a.units == b.units && a.scale == b.scale
    }
}

impl Eq for Decimal {}

impl std::str::FromStr for Decimal {
    type Err = DecimalError;

    /// `123`, `-123.45`, `+0.5`: an optional sign, digits, and optionally a
    /// point and more digits. No exponent, no grouping, no blanks.
    fn from_str(text: &str) -> Result<Decimal, DecimalError> {
        let (negative, rest) = match text.as_bytes().first() {
            Some(b'-') => (true, &text[1..]),
            Some(b'+') => (false, &text[1..]),
            _ => (false, text),
        };
        let (whole, fraction) = rest.split_once('.').unwrap_or((rest, ""));
        if whole.is_empty() && fraction.is_empty() {
            return Err(DecimalError("no digits"));
        }
        if !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
        {
            return Err(DecimalError("only digits, a sign and one point"));
        }
        let fraction = fraction.trim_end_matches('0');
        let whole = whole.trim_start_matches('0');
        if whole.len() + fraction.len() > DIGITS_MAX {
            return Err(DecimalError("too many digits"));
        }
        let scale = u32::try_from(fraction.len()).unwrap_or(u32::MAX);
        if scale > SCALE_MAX {
            return Err(DecimalError("too many digits after the point"));
        }
        let mut units: i128 = 0;
        for byte in whole.bytes().chain(fraction.bytes()) {
            units = units * 10 + i128::from(byte - b'0');
        }
        if negative {
            units = -units;
        }
        Decimal::new(units, scale)
    }
}

impl fmt::Display for Decimal {
    /// The shortest exact text: `-1234.5`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = self.units.unsigned_abs().to_string();
        let scale = self.scale as usize;
        let digits = format!("{digits:0>width$}", width = scale + 1);
        let (whole, fraction) = digits.split_at(digits.len() - scale);
        if self.units < 0 {
            f.write_str("-")?;
        }
        f.write_str(whole)?;
        if scale > 0 {
            write!(f, ".{fraction}")?;
        }
        Ok(())
    }
}

impl Serialize for Decimal {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Decimal {
    /// From text only: a JSON number may already have lost digits.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Decimal, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// A currency, by its code: `EUR`, `BRL`, or a code the owner made up in
/// their finance manager. 1 to 12 characters, ASCII letters and digits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Currency(String);

impl Currency {
    /// The currency of `code`, upper-cased, when it is one.
    ///
    /// # Errors
    ///
    /// [`DecimalError`] when it is empty, too long, or not letters and digits.
    pub fn new(code: &str) -> Result<Currency, DecimalError> {
        if (1..=12).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric()) {
            Ok(Currency(code.to_ascii_uppercase()))
        } else {
            Err(DecimalError("a currency code is 1 to 12 letters or digits"))
        }
    }

    /// The code.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Currency {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Currency, D::Error> {
        let text = String::deserialize(deserializer)?;
        Currency::new(&text).map_err(serde::de::Error::custom)
    }
}

/// An amount in one currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Money {
    /// How much, exactly.
    pub amount: Decimal,
    /// Of what.
    pub currency: Currency,
    /// How many digits after the point the currency is written with (2 for
    /// most, 0 for some, 8 for some coins).
    pub places: u32,
}

impl Money {
    /// The exact sum of two amounts of the same currency; `None` for two
    /// currencies, or a sum that does not fit.
    #[must_use]
    pub fn checked_add(&self, other: &Money) -> Option<Money> {
        (self.currency == other.currency).then_some(())?;
        Some(Money {
            amount: self.amount.checked_add(other.amount)?,
            currency: self.currency.clone(),
            places: self.places.max(other.places),
        })
    }
}

/// One total per currency, in the order each currency first appears.
///
/// # Errors
///
/// [`DecimalError`] when a total does not fit.
///
/// # Examples
///
/// ```
/// use paapeos_core::personal::money::{totals, Currency, Money};
///
/// let eur = |amount: &str| Money { amount: amount.parse().unwrap(), currency: Currency::new("EUR").unwrap(), places: 2 };
/// let brl = Money { amount: "5".parse()?, currency: Currency::new("BRL")?, places: 2 };
/// let all = totals([&eur("0.10"), &brl, &eur("0.20")])?;
/// assert_eq!(all.len(), 2);
/// assert_eq!(all[0].amount.to_string(), "0.3");
/// # Ok::<(), paapeos_core::personal::money::DecimalError>(())
/// ```
pub fn totals<'a>(
    amounts: impl IntoIterator<Item = &'a Money>,
) -> Result<Vec<Money>, DecimalError> {
    let mut sums: Vec<Money> = Vec::new();
    for money in amounts {
        match sums.iter_mut().find(|sum| sum.currency == money.currency) {
            Some(sum) => {
                *sum = sum
                    .checked_add(money)
                    .ok_or(DecimalError("a total is too large"))?;
            }
            None => sums.push(money.clone()),
        }
    }
    Ok(sums)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    #[test]
    fn it_reads_and_writes_exactly() {
        for (text, shown) in [
            ("0", "0"),
            ("-0.00", "0"),
            ("123.450000000000", "123.45"),
            ("+7", "7"),
            (".5", "0.5"),
            ("5.", "5"),
            ("-0.000000000000000001", "-0.000000000000000001"),
            ("00012.0100", "12.01"),
        ] {
            assert_eq!(d(text).to_string(), shown, "{text}");
        }
        for bad in [
            "",
            "-",
            ".",
            "1e5",
            "1,5",
            " 1",
            "1 ",
            "NaN",
            "0x10",
            "1.2.3",
            "--1",
            "1-",
            "0.0000000000000000001",
        ] {
            assert!(bad.parse::<Decimal>().is_err(), "{bad:?}");
        }
        assert!("1".repeat(DIGITS_MAX + 1).parse::<Decimal>().is_err());
        assert_eq!(d("1.50"), d("1.5"));
        assert_eq!(d("1.50").parts(), (15, 1));
    }

    #[test]
    fn sums_are_exact_where_floats_are_not() {
        let mut sum = Decimal::ZERO;
        for _ in 0..10 {
            sum = sum.checked_add(d("0.1")).unwrap();
        }
        assert_eq!(sum, d("1"));
        assert_eq!(d("0.1").checked_add(d("0.2")).unwrap().to_string(), "0.3");
        assert_eq!(d("-5.25").checked_add(d("5.25")).unwrap(), Decimal::ZERO);
        assert_eq!(
            d("80.1").checked_sub(d("80.3")).unwrap().to_string(),
            "-0.2"
        );
        let huge = Decimal::new(i128::MAX, 0).unwrap();
        assert!(huge.checked_add(d("1")).is_none());
    }

    #[test]
    fn showing_rounds_only_the_text() {
        assert_eq!(d("1234.5").format(2, '.', ','), "1,234.50");
        assert_eq!(d("-1234567.891").format(2, ',', '.'), "-1.234.567,89");
        assert_eq!(d("0.005").format(2, '.', ','), "0.01");
        assert_eq!(d("-0.004").format(2, '.', ','), "0.00");
        assert_eq!(d("999.995").format(2, '.', ','), "1,000.00");
        assert_eq!(d("12").format(0, '.', ','), "12");
        assert_eq!(d("0.5").format(0, '.', ','), "1");
    }

    #[test]
    fn json_carries_text_never_a_number() {
        let money = Money {
            amount: d("10.10"),
            currency: Currency::new("eur").unwrap(),
            places: 2,
        };
        let json = serde_json::to_value(&money).unwrap();
        assert_eq!(json["amount"], "10.1");
        assert_eq!(json["currency"], "EUR");
        let back: Money = serde_json::from_value(json).unwrap();
        assert_eq!(back, money);
        assert!(serde_json::from_str::<Decimal>("10.1").is_err());
        assert!(serde_json::from_str::<Currency>("\"E U R\"").is_err());
    }

    #[test]
    fn currencies_are_never_added_together() {
        let eur = Money {
            amount: d("1"),
            currency: Currency::new("EUR").unwrap(),
            places: 2,
        };
        let usd = Money {
            currency: Currency::new("USD").unwrap(),
            ..eur.clone()
        };
        assert!(eur.checked_add(&usd).is_none());
        let all = totals([&eur, &usd, &eur]).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].amount, d("2"));
        assert_eq!(all[1].amount, d("1"));
    }
}
