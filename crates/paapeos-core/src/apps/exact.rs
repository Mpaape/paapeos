//! Values that are exact (ADR 87, part 2): a calendar day without an hour or
//! a zone, and a number kept as whole digits. Neither is ever read as a
//! floating-point number, which has no `0.1`.

use crate::model::time::{civil_from_days, days_from_civil};
use std::cmp::Ordering;
use std::fmt;

/// The most digits of a number before its decimal mark.
pub const WHOLE_DIGITS_MAX: usize = 12;
/// The most digits of a number after its decimal mark.
pub const PLACES_MAX: u8 = 6;
/// One, in the unit numbers are compared in: [`PLACES_MAX`] places.
const ONE: i64 = 1_000_000;

/// A calendar day that exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    year: u16,
    month: u8,
    day: u8,
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// The day `text` names as `YYYY-MM-DD`, when that day exists.
///
/// # Examples
///
/// ```
/// use paapeos_core::apps::exact::date;
///
/// assert!(date("2028-02-29").is_some());
/// assert!(date("2027-02-29").is_none());
/// assert!(date("2027-2-3").is_none());
/// assert!(date("2027-02-03T10:00").is_none());
/// ```
#[must_use]
pub fn date(text: &str) -> Option<Date> {
    let bytes = text.as_bytes();
    let formed = bytes.len() == 10
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !formed {
        return None;
    }
    let year: u16 = text[..4].parse().ok()?;
    let month: u8 = text[5..7].parse().ok()?;
    let day: u8 = text[8..].parse().ok()?;
    if year == 0 || !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    // The calendar repeats every 400 years, and the days of the model count
    // from 1970: the same day of a later cycle exists when this one does.
    let (cycle, month_, day_) = (
        2000 + u64::from(year % 400),
        u64::from(month),
        u64::from(day),
    );
    let there = civil_from_days(days_from_civil(cycle, month_, day_)) == (cycle, month_, day_);
    there.then_some(Date { year, month, day })
}

/// A number as its text, with what it is worth in whole units.
#[derive(Debug, Clone)]
pub struct Decimal {
    text: String,
    scaled: i64,
}

impl Decimal {
    /// The number `text` writes: an optional `-`, 1 to
    /// [`WHOLE_DIGITS_MAX`] digits, and after a dot at most `places` more.
    /// `places` is a limit and not a format: `12` is a good amount.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::apps::exact::Decimal;
    ///
    /// assert_eq!(Decimal::read("1.5", 2), Decimal::read("1.50", 2));
    /// assert!(Decimal::read("1.505", 2).is_none());
    /// assert!(Decimal::read("1,5", 2).is_none());
    /// ```
    #[must_use]
    pub fn read(text: &str, places: u8) -> Option<Decimal> {
        let (negative, digits) = match text.strip_prefix('-') {
            Some(digits) => (true, digits),
            None => (false, text),
        };
        let (whole, after) = match digits.split_once('.') {
            Some((_, "")) => return None,
            Some((whole, after)) => (whole, after),
            None => (digits, ""),
        };
        let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
        if whole.is_empty()
            || whole.len() > WHOLE_DIGITS_MAX
            || after.len() > usize::from(places.min(PLACES_MAX))
            || !digits(whole)
            || !digits(after)
        {
            return None;
        }
        // Eighteen digits at most: within an `i64`.
        let full = format!("{whole}{after:0<width$}", width = usize::from(PLACES_MAX));
        let scaled: i64 = full.parse().ok()?;
        Some(Decimal {
            text: text.to_string(),
            scaled: if negative { -scaled } else { scaled },
        })
    }

    /// As it was written, with a dot.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Whether it is above zero.
    #[must_use]
    pub fn is_positive(&self) -> bool {
        self.scaled > 0
    }

    /// Whether it is a whole number of `step`s from `from`, or from zero.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::apps::exact::Decimal;
    ///
    /// let number = |text| Decimal::read(text, 2).unwrap();
    /// assert!(number("0.3").on_step(None, &number("0.1")));
    /// assert!(!number("12").on_step(Some(&number("5")), &number("5")));
    /// ```
    #[must_use]
    pub fn on_step(&self, from: Option<&Decimal>, step: &Decimal) -> bool {
        let start = from.map_or(0, |from| from.scaled);
        step.scaled > 0 && (self.scaled - start) % step.scaled == 0
    }

    /// The whole number of thousandths of thousandths it is worth, for whom
    /// must count with it.
    #[must_use]
    pub fn millionths(&self) -> i64 {
        self.scaled
    }

    /// The whole part, when nothing is after the mark but zeros.
    #[must_use]
    pub fn whole(&self) -> Option<i64> {
        (self.scaled % ONE == 0).then_some(self.scaled / ONE)
    }
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Decimal) -> bool {
        self.scaled == other.scaled
    }
}

impl Eq for Decimal {}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Decimal) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal {
    fn cmp(&self, other: &Decimal) -> Ordering {
        self.scaled.cmp(&other.scaled)
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// Why a number a person typed cannot be read as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// It has a second mark, or a mark of thousands: which one is the
    /// decimal is a guess.
    Grouped,
}

/// What a person typed as a number, as the wire wants it: a comma or a dot,
/// the one mark it has, is a dot, and spaces around it go. What is no number
/// comes back as it is, for the parameter to refuse.
///
/// # Errors
///
/// [`Written::Grouped`].
///
/// # Examples
///
/// ```
/// use paapeos_core::apps::exact::{written, Written};
///
/// assert_eq!(written(" 1,5 ").unwrap(), "1.5");
/// assert_eq!(written("1.5").unwrap(), "1.5");
/// assert_eq!(written("1.234,5"), Err(Written::Grouped));
/// ```
pub fn written(text: &str) -> Result<String, Written> {
    let text = text.trim();
    let marks = text.matches([',', '.']).count();
    // Thousands are also written apart by a space, thin or not, or by an
    // apostrophe, straight or curved.
    let apart = |c: char| c.is_whitespace() || matches!(c, '\'' | '\u{2019}' | '_');
    let numeric = text
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '-' | ',' | '.') || apart(c));
    if numeric && (marks > 1 || text.contains(apart)) {
        return Err(Written::Grouped);
    }
    Ok(if numeric {
        text.replace(',', ".")
    } else {
        text.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_exists_or_is_none() {
        for good in [
            "2027-01-31",
            "2028-02-29",
            "2000-02-29",
            "1950-06-01",
            "1600-02-29",
            "0001-01-01",
            "9999-12-31",
        ] {
            assert_eq!(
                date(good).map(|day| day.to_string()).as_deref(),
                Some(good)
            );
        }
        for bad in [
            "2027-02-30",
            "2027-02-29",
            "1900-02-29",
            "2027-04-31",
            "2027-2-3",
            "2027-13-01",
            "2027-00-10",
            "2027-01-00",
            "0000-01-01",
            "2027-01-01T00:00",
            "2027-01-01 ",
            " 2027-01-01",
            "2027/01/01",
            "01-01-2027",
            "+027-01-01",
            "2027-+1-01",
            "202\u{0967}-01",
            "",
        ] {
            assert_eq!(date(bad), None, "{bad}");
        }
        assert!(date("2026-12-31") < date("2027-01-01"));
        assert!(date("2027-01-31") < date("2027-02-01"));
    }

    #[test]
    fn a_number_is_its_digits() {
        for (text, places) in [
            ("0", 0),
            ("12", 2),
            ("1234.50", 2),
            ("-3.5", 1),
            ("999999999999.999999", 6),
            ("-999999999999.999999", 6),
            ("007", 0),
        ] {
            let read = Decimal::read(text, places).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(read.as_str(), text);
        }
        for (text, places) in [
            ("", 2),
            ("-", 2),
            (".5", 2),
            ("5.", 2),
            ("1.234", 2),
            ("1.2", 0),
            ("1,2", 2),
            ("+1", 2),
            ("1e3", 2),
            ("NaN", 2),
            ("inf", 2),
            ("1 000", 2),
            ("1.2.3", 6),
            ("--1", 2),
            ("1234567890123", 2),
            ("1.1234567", 6),
            ("1.1234567", 9),
            ("\u{0661}", 2),
        ] {
            assert!(Decimal::read(text, places).is_none(), "{text}");
        }
    }

    #[test]
    fn numbers_are_compared_as_whole_ones() {
        let number = |text| Decimal::read(text, 6).unwrap();
        assert_eq!(number("0.1"), number("0.100000"));
        assert_eq!(number("-0"), number("0"));
        assert!(number("999999999999.999998") < number("999999999999.999999"));
        assert!(number("-1.5") < number("-1.4"));
        // As floating point, 0.3 is not three steps of 0.1.
        assert!(number("0.3").on_step(None, &number("0.1")));
        assert!(number("70.2").on_step(Some(&number("30.1")), &number("0.1")));
        assert!(number("-10").on_step(Some(&number("5")), &number("5")));
        assert!(!number("70.25").on_step(Some(&number("30")), &number("0.1")));
        assert!(!number("1").on_step(None, &number("0")));
        assert!(number("999999999999").on_step(
            Some(&number("-999999999999")),
            &number("2")
        ));
        assert!(number("0.000001").is_positive() && !number("-0.0").is_positive());
        assert_eq!(number("600.000").whole(), Some(600));
        assert_eq!(number("0.5").whole(), None);
        assert_eq!(number("0.5").millionths(), 500_000);
    }

    #[test]
    fn what_was_typed_has_one_mark() {
        for (typed, wire) in [
            ("1,5", "1.5"),
            ("1.5", "1.5"),
            (" 12 ", "12"),
            ("-3,25", "-3.25"),
            ("1.234", "1.234"),
            ("\u{a0}7", "7"),
            // Not a number: refused by the parameter, not read here.
            ("abc", "abc"),
            ("R$ 5,00", "R$ 5,00"),
            ("1,5 kg", "1,5 kg"),
            ("", ""),
        ] {
            assert_eq!(written(typed).as_deref(), Ok(wire), "{typed}");
        }
        for grouped in [
            "1.234,5",
            "1,234.5",
            "1.234.567",
            "1 234",
            "1\u{a0}234,50",
            "1\u{202f}234",
            "1'234",
            "1\u{2019}234.50",
            "1,,5",
        ] {
            assert_eq!(written(grouped), Err(Written::Grouped), "{grouped}");
        }
    }
}
