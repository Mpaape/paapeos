//! Number formatting that respects the reader's language.

use super::i18n::Lang;

const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];

/// A size in bytes, in binary multiples, with one decimal below 10.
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

pub fn percent(value: f64) -> String {
    if value.is_nan() {
        return "–".to_string();
    }
    format!("{:.0}%", value.clamp(0.0, 100.0))
}

/// `2026-12-13T03:20:59.625Z` becomes `2026-12-13 03:20 UTC`.
pub fn timestamp(rfc3339: &str) -> String {
    match (rfc3339.get(0..10), rfc3339.get(11..16)) {
        (Some(date), Some(time)) if rfc3339.ends_with('Z') => format!("{date} {time} UTC"),
        (Some(date), Some(time)) => format!("{date} {time}"),
        _ => rfc3339.to_string(),
    }
}

fn decimal(lang: Lang, number: String) -> String {
    match lang {
        Lang::En => number,
        Lang::Es | Lang::Pt => number.replace('.', ","),
    }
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
    fn timestamps_are_shortened() {
        assert_eq!(
            timestamp("2026-12-13T03:20:59.625Z"),
            "2026-12-13 03:20 UTC"
        );
        assert_eq!(timestamp("garbage"), "garbage");
    }
}
