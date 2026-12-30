//! A text without what people leave out when they type it.

/// `text` in small letters and without its accents, whichever way they were
/// written: a letter with its accent, or a letter and then the accent, as
/// macOS names files.
///
/// ```
/// use paapeos_core::plain::plain;
///
/// assert_eq!(plain("Ação"), "acao");
/// assert_eq!(plain("Ac\u{327}a\u{303}o"), "acao");
/// assert_eq!(plain("Rally™"), "rallytm");
/// ```
#[must_use]
pub fn plain(text: &str) -> String {
    // Taken apart first: that may bring capitals (`™` is `TM`).
    let bare: String = icu_normalizer::DecomposingNormalizerBorrowed::new_nfkd()
        .normalize(text)
        .chars()
        .filter(|letter| !('\u{300}'..='\u{36f}').contains(letter))
        .collect();
    bare.to_lowercase()
}
