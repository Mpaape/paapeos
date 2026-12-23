//! A mail as SMTP sends it: RFC 5322 headers and a MIME body.
//!
//! Every header value comes from checked text: the subject and the
//! sender's name hold no control character (the core refuses them before
//! they get here, and [`encode_header_text`] encodes anything that is not
//! plain printable ASCII), addresses are plain `local@domain`. Bodies are
//! sent base64-encoded, so no line of the data can start with a dot or
//! run past the line limit, whatever the text holds.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use paapeos_core::comms::Envelope;
use paapeos_core::model::time;

/// The longest line of base64 in a body.
const BASE64_LINE: usize = 76;

/// A header's text: as it is when it is printable ASCII, otherwise RFC 2047
/// encoded words (UTF-8, base64), each short enough for a header line.
/// Control characters never get through: they are replaced by spaces.
///
/// # Examples
///
/// ```
/// use paapeos_providers::comms::encode_header_text;
///
/// assert_eq!(encode_header_text("Disk full"), "Disk full");
/// assert_eq!(encode_header_text("Ação"), "=?UTF-8?B?QcOnw6Nv?=");
/// assert!(!encode_header_text("a\r\nBcc: x").contains('\n'));
/// ```
#[must_use]
pub fn encode_header_text(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if clean.chars().all(|c| c.is_ascii() && !c.is_ascii_control()) && !clean.contains("=?") {
        return clean;
    }
    // At most 45 bytes of text per encoded word (60 of base64): whole
    // characters only, so no word splits one.
    let mut words = Vec::new();
    let mut chunk = String::new();
    for c in clean.chars() {
        if chunk.len() + c.len_utf8() > 45 {
            words.push(format!("=?UTF-8?B?{}?=", STANDARD.encode(chunk.as_bytes())));
            chunk.clear();
        }
        chunk.push(c);
    }
    if !chunk.is_empty() {
        words.push(format!("=?UTF-8?B?{}?=", STANDARD.encode(chunk.as_bytes())));
    }
    words.join("\r\n ")
}

fn base64_lines(text: &str) -> String {
    let encoded = STANDARD.encode(text.as_bytes());
    let mut out = String::with_capacity(encoded.len() + encoded.len() / BASE64_LINE * 2 + 2);
    for line in encoded.as_bytes().chunks(BASE64_LINE) {
        out.push_str(std::str::from_utf8(line).unwrap_or_default());
        out.push_str("\r\n");
    }
    out
}

fn crlf(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

/// The whole mail for `envelope`, from `from` (with an optional display
/// name), ending with a line break, ready for SMTP's `DATA` (dot-stuffing
/// is the sender's job).
///
/// The `Message-ID` is made of the delivery's number, so every attempt of
/// one delivery carries the same one and a receiving system can drop a
/// copy; `Auto-Submitted: auto-generated` tells autoresponders not to
/// answer (RFC 3834), which is how a mail loop starts.
///
/// # Examples
///
/// ```
/// use paapeos_core::comms::{DeliveryId, Envelope, Message, MessageId, MessageKind, Priority, Recipient};
/// use paapeos_providers::comms::mail;
///
/// let envelope = Envelope {
///     delivery: DeliveryId(7),
///     message_id: MessageId(3),
///     attempt: 1,
///     message: Message {
///         kind: MessageKind::Notice,
///         priority: Priority::Normal,
///         recipient: Recipient::Address("ops@example.com".into()),
///         subject: "Backup done".into(),
///         text: "All good.".into(),
///         html: None,
///         dedup_key: None,
///         place: None,
///     },
///     address: "ops@example.com".into(),
///     source: "backups".into(),
///     created_at: 0,
/// };
/// let text = mail(&envelope, "paapeos@example.com", None, 0);
/// assert!(text.contains("Message-ID: <paapeos.7@example.com>\r\n"));
/// assert!(text.contains("Auto-Submitted: auto-generated\r\n"));
/// ```
#[must_use]
pub fn mail(envelope: &Envelope, from: &str, from_name: Option<&str>, now: u64) -> String {
    let domain = from
        .rsplit_once('@')
        .map_or("localhost", |(_, domain)| domain);
    let message = &envelope.message;
    let from_header = match from_name {
        Some(name) => format!("{} <{from}>", quoted_name(name)),
        None => from.to_string(),
    };
    let mut out = String::new();
    let mut header = |name: &str, value: &str| {
        out.push_str(name);
        out.push_str(": ");
        out.push_str(value);
        out.push_str("\r\n");
    };
    header("Date", &time::rfc5322(now));
    header("From", &from_header);
    header("To", &envelope.address);
    header("Subject", &encode_header_text(&message.subject));
    header(
        "Message-ID",
        &format!("<paapeos.{}@{domain}>", envelope.delivery),
    );
    header("Auto-Submitted", "auto-generated");
    header("X-Auto-Response-Suppress", "All");
    header("X-Paapeos-Kind", message.kind.slug());
    header("X-Paapeos-Priority", message.priority.slug());
    header("MIME-Version", "1.0");
    match &message.html {
        None => {
            header("Content-Type", "text/plain; charset=utf-8");
            header("Content-Transfer-Encoding", "base64");
            out.push_str("\r\n");
            out.push_str(&base64_lines(&crlf(&message.text)));
        }
        Some(html) => {
            // "=_" never appears in base64, so the boundary cannot either.
            let boundary = format!("=_paapeos_{}", envelope.delivery);
            header(
                "Content-Type",
                &format!("multipart/alternative; boundary=\"{boundary}\""),
            );
            out.push_str("\r\n");
            for (kind, body) in [("text/plain", &message.text), ("text/html", html)] {
                out.push_str(&format!("--{boundary}\r\n"));
                out.push_str(&format!("Content-Type: {kind}; charset=utf-8\r\n"));
                out.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
                out.push_str(&base64_lines(&crlf(body)));
            }
            out.push_str(&format!("--{boundary}--\r\n"));
        }
    }
    out
}

/// A display name for `From`: a quoted string when it is plain ASCII,
/// encoded words otherwise.
fn quoted_name(name: &str) -> String {
    let encoded = encode_header_text(name);
    if encoded.starts_with("=?") {
        encoded
    } else {
        format!("\"{}\"", encoded.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::comms::{DeliveryId, Message, MessageId, MessageKind, Priority, Recipient};

    fn envelope(subject: &str, html: Option<&str>) -> Envelope {
        Envelope {
            delivery: DeliveryId(42),
            message_id: MessageId(1),
            attempt: 2,
            message: Message {
                kind: MessageKind::Alert,
                priority: Priority::High,
                recipient: Recipient::Address("ops@example.com".into()),
                subject: subject.into(),
                text: ".hidden line\nsecond\n".into(),
                html: html.map(str::to_string),
                dedup_key: None,
                place: None,
            },
            address: "ops@example.com".into(),
            source: "test".into(),
            created_at: 0,
        }
    }

    #[test]
    fn a_plain_mail_has_its_headers_and_a_safe_body() {
        let text = mail(
            &envelope("Disk full", None),
            "lab@example.com",
            Some("Home \"lab\""),
            0,
        );
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        assert!(head.contains("From: \"Home \\\"lab\\\"\" <lab@example.com>"));
        assert!(head.contains("Subject: Disk full"));
        assert!(head.contains("Date: Thu, 01 Jan 1970 00:00:00 +0000"));
        assert!(head.contains("Message-ID: <paapeos.42@example.com>"));
        assert!(!body.lines().any(|line| line.starts_with('.')));
        assert!(body.lines().all(|line| line.len() <= BASE64_LINE));
        let decoded = STANDARD.decode(body.replace("\r\n", "")).unwrap();
        assert_eq!(decoded, b".hidden line\r\nsecond\r\n");
        assert!(text.ends_with("\r\n"));
    }

    #[test]
    fn html_makes_two_alternatives() {
        let text = mail(
            &envelope("Disk", Some("<p>x</p>")),
            "lab@example.com",
            None,
            0,
        );
        assert!(text.contains("multipart/alternative; boundary=\"=_paapeos_42\""));
        assert_eq!(text.matches("--=_paapeos_42\r\n").count(), 2);
        assert!(text.ends_with("--=_paapeos_42--\r\n"));
    }

    #[test]
    fn non_ascii_headers_are_encoded_on_short_lines() {
        let subject = "Atenção: o disco está quase cheio no nó principal do laboratório";
        let encoded = encode_header_text(subject);
        assert!(
            encoded.split("\r\n ").all(|word| word.len() <= 75),
            "{encoded}"
        );
        let back: String = encoded
            .split("\r\n ")
            .map(|word| {
                let inner = word.trim_start_matches("=?UTF-8?B?").trim_end_matches("?=");
                String::from_utf8(STANDARD.decode(inner).unwrap()).unwrap()
            })
            .collect();
        assert_eq!(back, subject);
        assert!(encode_header_text("=?UTF-8?B?x?=").starts_with("=?UTF-8?B?"));
        assert_eq!(encode_header_text("a\nb"), "a b");
    }
}
