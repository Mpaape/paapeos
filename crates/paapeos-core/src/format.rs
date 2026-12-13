//! Number formatting that respects the reader's language.

use crate::i18n::Lang;

const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];

/// A size in bytes, in binary multiples, with one decimal below 10.
pub fn bytes(lang: Lang, value: f64) -> String {
    if !value.is_finite() || value < 0.0 {
        return "–".to_string();
    }
    let mut amount = value;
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
        assert_eq!(bytes(Lang::En, 512.0), "512 B");
        assert_eq!(bytes(Lang::En, 1536.0), "1.5 KB");
        assert_eq!(bytes(Lang::En, 55_701_336_064.0), "52 GB");
        assert_eq!(bytes(Lang::En, 8.0 * 1024f64.powi(4)), "8.0 TB");
    }

    #[test]
    fn decimal_separator_follows_the_language() {
        assert_eq!(bytes(Lang::Pt, 1536.0), "1,5 KB");
        assert_eq!(bytes(Lang::Es, 1536.0), "1,5 KB");
    }

    #[test]
    fn invalid_sizes_are_not_shown_as_numbers() {
        assert_eq!(bytes(Lang::En, f64::NAN), "–");
        assert_eq!(bytes(Lang::En, -1.0), "–");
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
