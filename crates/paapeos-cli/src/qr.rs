//! A link as a QR code a camera reads from the terminal.

use crate::CliError;
use qrcodegen::{QrCode, QrCodeEcc};

/// Each character encodes two rows of modules, with a four-module
/// quiet zone. Keep the background light on a dark terminal.
pub(crate) fn terminal(link: &str, color: bool) -> Result<String, CliError> {
    let code = QrCode::encode_text(link, QrCodeEcc::Medium)
        .map_err(|_| CliError::NotDone("link too long for a QR code".into()))?;
    let mut rows = String::new();
    for y in (-4..code.size() + 4).step_by(2) {
        if color {
            rows.push_str("\x1b[97;40m");
        }
        for x in -4..code.size() + 4 {
            rows.push(match (code.get_module(x, y), code.get_module(x, y + 1)) {
                (true, true) => ' ',
                (false, false) => '█',
                (false, true) => '▀',
                (true, false) => '▄',
            });
        }
        if color {
            rows.push_str("\x1b[0m");
        }
        rows.push('\n');
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_modules_drawn_are_those_of_the_address() {
        let link = "https://paapeos.example.org/pool/phone#paapeos_enrol_0123456789abcdef";
        let code = QrCode::encode_text(link, QrCodeEcc::Medium).unwrap();
        let drawn = terminal(link, false).unwrap();
        for (row, line) in drawn.lines().enumerate() {
            let y = i32::try_from(row).unwrap() * 2 - 4;
            assert_eq!(
                line.chars().count(),
                usize::try_from(code.size() + 8).unwrap()
            );
            for (x, c) in (-4..).zip(line.chars()) {
                // A lit half is a light module.
                let (top, bottom) = match c {
                    ' ' => (true, true),
                    '█' => (false, false),
                    '▀' => (false, true),
                    '▄' => (true, false),
                    other => panic!("{other:?}"),
                };
                assert_eq!(code.get_module(x, y), top, "{x},{y}");
                assert_eq!(code.get_module(x, y + 1), bottom, "{x},{y}");
            }
        }
        let rows = i32::try_from(drawn.lines().count()).unwrap();
        assert!(
            rows * 2 >= code.size() + 8,
            "the whole code and its quiet zone"
        );
    }
}
