//! Text that came from the server, made safe and measured for a terminal.

use unicode_width::UnicodeWidthStr;

/// Characters that reorder text on screen (bidirectional overrides and
/// isolates): a name holding one could make a line read differently from
/// what it is.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}')
}

fn escape(c: char, out: &mut String) {
    let code = u32::from(c);
    if code <= 0xFF {
        out.push_str(&format!("\\x{code:02X}"));
    } else {
        out.push_str(&format!("\\u{{{code:X}}}"));
    }
}

/// One line of text from a provider, safe to print: control characters
/// (escape sequences, carriage returns, bells) and bidirectional overrides
/// are shown escaped, as `\x1B`; tabs and line breaks become spaces.
///
/// # Examples
///
/// ```
/// use paapeos_cli::text::clean;
///
/// assert_eq!(clean("ok\x1b[31m"), "ok\\x1B[31m");
/// assert_eq!(clean("a\tb\nc"), "a b c");
/// ```
#[must_use]
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' | '\n' => out.push(' '),
            c if c.is_control() || is_bidi_control(c) => escape(c, &mut out),
            c => out.push(c),
        }
    }
    out
}

/// Like [`clean`], for a document of many lines: line breaks and tabs stay.
#[must_use]
pub fn clean_document(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' | '\n' => out.push(c),
            c if c.is_control() || is_bidi_control(c) => escape(c, &mut out),
            c => out.push(c),
        }
    }
    out
}

/// How many terminal columns the text takes.
#[must_use]
pub fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// The text cut to at most `max` columns, with `…` when it was cut.
#[must_use]
pub fn truncate(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > max - 1 {
            break;
        }
        used += w;
        out.push(c);
    }
    out.push('…');
    out
}

/// Pads the text with spaces to `columns`, on the right or on the left.
#[must_use]
pub fn pad(text: &str, columns: usize, right_align: bool) -> String {
    let fill = " ".repeat(columns.saturating_sub(width(text)));
    if right_align {
        format!("{fill}{text}")
    } else {
        format!("{text}{fill}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_bytes_and_bidi_overrides_are_shown_not_obeyed() {
        assert_eq!(clean("\u{7}bell\r"), "\\x07bell\\x0D");
        assert_eq!(clean("a\u{202E}b"), "a\\u{202E}b");
        assert_eq!(clean("\u{9b}31m"), "\\x9B31m");
        assert_eq!(clean_document("# t\n\tx\x1b"), "# t\n\tx\\x1B");
    }

    #[test]
    fn wide_characters_count_twice() {
        assert_eq!(width("日本"), 4);
        assert_eq!(pad("日本", 6, false), "日本  ");
        assert_eq!(pad("7", 3, true), "  7");
        assert_eq!(truncate("日本語です", 5), "日本…");
        assert_eq!(truncate("short", 10), "short");
    }
}
