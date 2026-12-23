//! QR codes as SVG, drawn on the server, so a phone can open a link shown on
//! another screen without anyone typing it.
//!
//! The image is one `<path>` of dark squares on a light square, with the
//! four-module quiet zone scanners need. Its colours are fixed (dark on
//! light, whatever the theme), because many scanners read nothing else, and
//! are SVG attributes, which the content security policy allows.

use qrcodegen::{QrCode, QrCodeEcc};
use std::fmt::Write as _;

/// Modules of light margin around the code, as the standard asks.
const QUIET_ZONE: i32 = 4;

/// `text` as a QR code in an SVG image labelled `label`, or `None` when it
/// is too long for a QR code (about 2,300 characters at this level).
///
/// Medium error correction: a phone held at an angle, or a screen with a
/// glare, still reads it.
pub(crate) fn svg(text: &str, label: &str) -> Option<String> {
    let (side, path) = squares(text)?;
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" class="qr" viewBox="0 0 {side} {side}" role="img" aria-label="{label}" shape-rendering="crispEdges"><rect width="{side}" height="{side}" fill="#ffffff"/><path d="{path}" fill="#000000"/></svg>"##,
        label = escape(label),
    ))
}

/// The code of `text` as a front end draws it: how many modules one side
/// has, quiet zone included, and the `d` of the path of its dark squares.
pub(crate) fn squares(text: &str) -> Option<(i32, String)> {
    let code = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let size = code.size();
    let mut path = String::new();
    for y in 0..size {
        for x in 0..size {
            if code.get_module(x, y) {
                let _ = write!(path, "M{},{}h1v1h-1z", x + QUIET_ZONE, y + QUIET_ZONE);
            }
        }
    }
    Some((size + 2 * QUIET_ZONE, path))
}

/// `text` safe inside a double-quoted XML attribute.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            c => escaped.push(c),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_becomes_a_square_svg_with_a_quiet_zone() {
        let image = svg(
            "https://paapeos.example.org/device?code=BCDF-GHJK",
            "QR code \"x\" <y>",
        )
        .expect("short enough");
        assert!(image.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(image.ends_with("</svg>"));
        let size = QrCode::encode_text(
            "https://paapeos.example.org/device?code=BCDF-GHJK",
            QrCodeEcc::Medium,
        )
        .unwrap()
        .size();
        let side = size + 2 * QUIET_ZONE;
        assert!(
            image.contains(&format!("viewBox=\"0 0 {side} {side}\"")),
            "{image}"
        );
        assert!(image.contains("aria-label=\"QR code &quot;x&quot; &lt;y&gt;\""));
        assert!(!image.contains("style="), "no inline style");
        // The finder pattern's corner sits just inside the quiet zone.
        assert!(image.contains("M4,4h1v1h-1z"));
        assert!(!image.contains("M3,"), "nothing drawn in the margin");
    }

    #[test]
    fn the_same_text_draws_the_same_code_and_too_much_text_none() {
        assert_eq!(svg("abc", "x"), svg("abc", "x"));
        assert_ne!(svg("abc", "x"), svg("abd", "x"));
        assert_eq!(svg(&"x".repeat(4000), "x"), None);
    }
}
