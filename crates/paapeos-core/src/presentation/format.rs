//! Number formatting that respects the reader's language.
//!
//! These are the only places where a number of the model becomes text, so
//! every front end that uses them writes sizes and percentages alike.

use super::i18n::Lang;

const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];

/// `text` without control characters (each becomes a space) or invisible
/// direction marks (dropped), and cut at `max` bytes on a character boundary,
/// with `…` when cut: a text of somebody else, safe to show.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::format::clean_to;
///
/// assert_eq!(clean_to("a\u{1b}[31mb", 128), "a [31mb");
/// assert_eq!(clean_to("abcdefgh", 6), "abc…");
/// ```
#[must_use]
pub fn clean_to(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max));
    for c in text.chars() {
        // Invisible direction marks would let an app show text reversed or
        // reordered (a spoofed file name): they are dropped.
        if crate::sections::is_hidden_format(c) {
            continue;
        }
        let c = if c.is_control() { ' ' } else { c };
        if out.len() + c.len_utf8() > max.saturating_sub('…'.len_utf8()) {
            out.push('…');
            return out;
        }
        out.push(c);
    }
    out
}

/// `text` in at most `max` characters, the last one `…` when it was cut.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::format::shortened;
///
/// assert_eq!(shortened("Mercado", 8), "Mercado");
/// assert_eq!(shortened("Mercado e feira", 9), "Mercado…");
/// ```
#[must_use]
pub fn shortened(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// A size in bytes, in binary multiples, with one decimal below 10.
///
/// The decimal separator follows `lang`. Units are written `KB`, `MB`... and
/// mean powers of 1024, as most tools for machines show them.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::format::bytes;
/// use paapeos_core::presentation::i18n::Lang;
///
/// assert_eq!(bytes(Lang::En, 1536), "1.5 KB");
/// assert_eq!(bytes(Lang::Pt, 1536), "1,5 KB");
/// assert_eq!(bytes(Lang::En, 55_701_336_064), "52 GB");
/// ```
#[must_use]
pub fn bytes(lang: Lang, value: u64) -> String {
    // Precision lost above 2^53 bytes (8 PiB) does not show at one decimal.
    #[allow(clippy::cast_precision_loss)]
    let mut amount = value as f64;
    let mut unit = 0;
    while amount >= 1024.0 && unit < UNITS.len() - 1 {
        amount /= 1024.0;
        unit += 1;
    }
    let number = if unit == 0 || amount >= 10.0 {
        format!("{amount:.0}")
    } else {
        decimal(lang, format!("{amount:.1}"))
    };
    format!("{number} {}", UNITS[unit])
}

/// A percentage rounded to a whole number and kept between 0 and 100.
///
/// `NaN`, which a metric gives when it divides by zero, is written as a dash
/// rather than as a number.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::format::percent;
///
/// assert_eq!(percent(83.96), "84%");
/// assert_eq!(percent(140.0), "100%");
/// assert_eq!(percent(f64::NAN), "–");
/// ```
#[must_use]
pub fn percent(value: f64) -> String {
    if value.is_nan() {
        return "–".to_string();
    }
    format!("{:.0}%", value.clamp(0.0, 100.0))
}

/// An RFC 3339 timestamp, shortened to the minute.
///
/// Text that is not a timestamp is returned as it is.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::format::timestamp;
///
/// assert_eq!(timestamp("2026-12-13T03:20:59.625Z"), "2026-12-13 03:20 UTC");
/// assert_eq!(timestamp("yesterday"), "yesterday");
/// ```
#[must_use]
pub fn timestamp(rfc3339: &str) -> String {
    match (rfc3339.get(0..10), rfc3339.get(11..16)) {
        (Some(date), Some(time)) if rfc3339.ends_with('Z') => format!("{date} {time} UTC"),
        (Some(date), Some(time)) => format!("{date} {time}"),
        _ => rfc3339.to_string(),
    }
}

/// Thousandths of a processor as processors, with at most one decimal
/// (rounded down, so free capacity is never overstated), in `lang`.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::format::processors;
/// use paapeos_core::presentation::i18n::Lang;
///
/// assert_eq!(processors(Lang::En, 12_500), "12.5");
/// assert_eq!(processors(Lang::Pt, 1_250), "1,2");
/// assert_eq!(processors(Lang::En, 16_000), "16");
/// ```
#[must_use]
pub fn processors(lang: Lang, millis: u64) -> String {
    let tenths = millis / 100;
    if tenths.is_multiple_of(10) {
        (tenths / 10).to_string()
    } else {
        decimal(lang, format!("{}.{}", tenths / 10, tenths % 10))
    }
}

/// A measured value in `lang`, with at most one decimal, or two below 1 so
/// that a small one does not read as nothing; a dash for one that is not
/// finite.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::format::number;
/// use paapeos_core::presentation::i18n::Lang;
///
/// assert_eq!(number(Lang::En, 12.0), "12");
/// assert_eq!(number(Lang::Pt, 8.25), "8,2");
/// assert_eq!(number(Lang::En, 1.0 / 30.0), "0.03");
/// assert_eq!(number(Lang::En, -0.001), "0");
/// ```
#[must_use]
pub fn number(lang: Lang, value: f64) -> String {
    if !value.is_finite() {
        return "–".to_string();
    }
    // Hundreds of digits say nothing.
    if value.abs() >= 1e15 {
        return decimal(lang, format!("{value:.1e}"));
    }
    let text = if value.abs() < 1.0 {
        format!("{value:.2}")
    } else {
        format!("{value:.1}")
    };
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let text = if text == "-0" { "0" } else { text };
    decimal(lang, text.to_string())
}

fn decimal(lang: Lang, number: String) -> String {
    match lang {
        Lang::En => number,
        Lang::Es | Lang::Pt => number.replace('.', ","),
    }
}

/// A day written as `YYYY-MM-DD`, in words: "14 January 2027". `None` for
/// anything that is not a day.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::{format::day, i18n::Lang};
///
/// assert_eq!(day(Lang::En, "2027-01-14").as_deref(), Some("14 January 2027"));
/// assert_eq!(day(Lang::Es, "2027-01-04").as_deref(), Some("4 de enero de 2027"));
/// assert_eq!(day(Lang::Pt, "2027-03-14").as_deref(), Some("14 de março de 2027"));
/// for text in ["2027-13-01", "2027-01-32", "2027-01", "soon", "2027-01-1x"] {
///     assert_eq!(day(Lang::En, text), None, "{text}");
/// }
/// ```
#[must_use]
pub fn day(lang: Lang, date: &str) -> Option<String> {
    let mut parts = date.split('-');
    let mut number = |digits: usize| {
        let part = parts.next().filter(|part| part.len() == digits)?;
        let digits = part.bytes().all(|byte| byte.is_ascii_digit());
        digits.then(|| part.parse::<usize>().ok()).flatten()
    };
    let (year, month, day) = (number(4)?, number(2)?, number(2)?);
    if parts.next().is_some() || !(1..=31).contains(&day) {
        return None;
    }
    let months = match lang {
        Lang::En => {
            "January February March April May June July August September October November December"
        }
        Lang::Es => {
            "enero febrero marzo abril mayo junio julio agosto septiembre octubre noviembre diciembre"
        }
        Lang::Pt => {
            "janeiro fevereiro março abril maio junho julho agosto setembro outubro novembro dezembro"
        }
    };
    let month = months.split(' ').nth(month.checked_sub(1)?)?;
    Some(match lang {
        Lang::En => format!("{day} {month} {year}"),
        Lang::Es | Lang::Pt => format!("{day} de {month} de {year}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_use_binary_multiples() {
        assert_eq!(bytes(Lang::En, 0), "0 B");
        assert_eq!(bytes(Lang::En, 512), "512 B");
        assert_eq!(bytes(Lang::En, 1536), "1.5 KB");
        assert_eq!(bytes(Lang::En, 55_701_336_064), "52 GB");
        assert_eq!(bytes(Lang::En, 8 * 1024u64.pow(4)), "8.0 TB");
        assert_eq!(bytes(Lang::En, u64::MAX), "16384 PB");
    }

    #[test]
    fn decimal_separator_follows_the_language() {
        assert_eq!(bytes(Lang::Pt, 1536), "1,5 KB");
        assert_eq!(bytes(Lang::Es, 1536), "1,5 KB");
    }

    #[test]
    fn an_unknown_percentage_is_not_shown_as_a_number() {
        assert_eq!(percent(f64::NAN), "–");
        assert_eq!(percent(f64::INFINITY), "100%");
        assert_eq!(percent(-3.0), "0%");
    }

    #[test]
    fn percent_is_clamped() {
        assert_eq!(percent(83.96), "84%");
        assert_eq!(percent(140.0), "100%");
    }

    #[test]
    fn processors_never_overstate() {
        assert_eq!(processors(Lang::En, 0), "0");
        assert_eq!(processors(Lang::En, 999), "0.9");
        assert_eq!(processors(Lang::Es, 2_050), "2");
        assert_eq!(processors(Lang::Pt, 500), "0,5");
    }

    #[test]
    fn timestamps_are_shortened() {
        assert_eq!(
            timestamp("2026-12-13T03:20:59.625Z"),
            "2026-12-13 03:20 UTC"
        );
        assert_eq!(timestamp("garbage"), "garbage");
    }
}
