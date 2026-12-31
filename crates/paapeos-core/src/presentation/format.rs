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

/// The hour and minute of an RFC 3339 timestamp, in UTC, as `HH:MM`.
///
/// Text that is not a timestamp is returned as it is.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::format::clock;
///
/// assert_eq!(clock("2026-12-30T00:32:00Z"), "00:32");
/// assert_eq!(clock("yesterday"), "yesterday");
/// ```
#[must_use]
pub fn clock(rfc3339: &str) -> String {
    match rfc3339.get(11..16) {
        Some(time)
            if time.len() == 5
                && time.as_bytes()[2] == b':'
                && time
                    .bytes()
                    .enumerate()
                    .all(|(at, byte)| at == 2 || byte.is_ascii_digit()) =>
        {
            time.to_string()
        }
        _ => rfc3339.to_string(),
    }
}

/// Seconds as a countdown in large figures: `1:30`, or `1:02:03` with hours.
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::format::timer;
///
/// assert_eq!(timer(90), "1:30");
/// assert_eq!(timer(5), "0:05");
/// assert_eq!(timer(3_723), "1:02:03");
/// ```
#[must_use]
pub fn timer(seconds: u32) -> String {
    let hours = seconds / 3600;
    let minutes = seconds / 60 % 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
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

fn split_day(date: &str) -> Option<(usize, usize, usize)> {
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
    Some((year, month, day))
}

fn month_name(lang: Lang, month: usize) -> Option<&'static str> {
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
    months.split(' ').nth(month.checked_sub(1)?)
}

fn month_day(lang: Lang, date: &str) -> Option<String> {
    let (_, month, day) = split_day(date)?;
    let month = month_name(lang, month)?;
    Some(match lang {
        Lang::En => format!("{day} {month}"),
        Lang::Es | Lang::Pt => format!("{day} de {month}"),
    })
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
    let (year, month, day) = split_day(date)?;
    let month = month_name(lang, month)?;
    Some(match lang {
        Lang::En => format!("{day} {month} {year}"),
        Lang::Es | Lang::Pt => format!("{day} de {month} de {year}"),
    })
}

/// When a day at `due` unix seconds is, in `lang`, seen from `now`: "today",
/// "tomorrow", or the day and month without the year ("3 January", "3 de
/// enero", "3 de janeiro"). A day already passed is "today".
///
/// # Examples
///
/// ```
/// use paapeos_core::presentation::{format::near_day, i18n::Lang};
///
/// const DAY: u64 = 86_400;
/// assert_eq!(near_day(Lang::Pt, 0, 0), "hoje");
/// assert_eq!(near_day(Lang::Pt, 0, DAY), "amanhã");
/// assert_eq!(near_day(Lang::Pt, 0, 2 * DAY), "3 de janeiro");
/// assert_eq!(near_day(Lang::En, 0, 2 * DAY), "3 January");
/// assert_eq!(near_day(Lang::Es, 0, 2 * DAY), "3 de enero");
/// ```
#[must_use]
pub fn near_day(lang: Lang, now: u64, due: u64) -> String {
    const DAY: u64 = 86_400;
    let (today, when) = (now / DAY, due / DAY);
    if when <= today {
        return match lang {
            Lang::En => "today",
            Lang::Es => "hoy",
            Lang::Pt => "hoje",
        }
        .to_string();
    }
    if when == today + 1 {
        return match lang {
            Lang::En => "tomorrow",
            Lang::Es => "mañana",
            Lang::Pt => "amanhã",
        }
        .to_string();
    }
    let text = crate::model::time::rfc3339(due);
    let date = text.get(0..10).unwrap_or_default();
    month_day(lang, date).unwrap_or_else(|| date.to_string())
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
        assert_eq!(clock("2026-12-13T03:20:59.625Z"), "03:20");
        assert_eq!(clock("garbage"), "garbage");
    }

    #[test]
    fn a_countdown_is_written_in_large_figures() {
        assert_eq!(timer(0), "0:00");
        assert_eq!(timer(5), "0:05");
        assert_eq!(timer(90), "1:30");
        assert_eq!(timer(3_600), "1:00:00");
        assert_eq!(timer(3_723), "1:02:03");
    }

    #[test]
    fn a_day_near_is_told_in_the_readers_language() {
        const DAY: u64 = 86_400;
        for (lang, today, tomorrow, january) in [
            (Lang::En, "today", "tomorrow", "3 January"),
            (Lang::Es, "hoy", "mañana", "3 de enero"),
            (Lang::Pt, "hoje", "amanhã", "3 de janeiro"),
        ] {
            assert_eq!(near_day(lang, 0, 0), today);
            assert_eq!(near_day(lang, 0, DAY / 2), today);
            assert_eq!(near_day(lang, DAY, 0), today);
            assert_eq!(near_day(lang, 0, DAY), tomorrow);
            assert_eq!(near_day(lang, 0, 2 * DAY), january);
        }
        assert_eq!(near_day(Lang::Pt, 0, 31 * DAY), "1 de fevereiro");
        assert_eq!(near_day(Lang::En, 0, 31 * DAY), "1 February");
    }
}
