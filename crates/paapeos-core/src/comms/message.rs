//! What a message is: its kind, priority, recipient and text, and the
//! checks every message passes before anything stores or sends it.

use serde::{Deserialize, Serialize};

/// The longest subject, in characters.
pub const SUBJECT_MAX: usize = 200;
/// The longest plain text body, in bytes.
pub const TEXT_MAX: usize = 64 * 1024;
/// The longest HTML body, in bytes.
pub const HTML_MAX: usize = 256 * 1024;
/// The longest deduplication key, in bytes.
pub const DEDUP_KEY_MAX: usize = 128;
/// The longest user name, in bytes (the same rule as a token's name).
pub const USER_MAX: usize = 64;
/// The longest e-mail address, in bytes (RFC 5321's path limit).
pub const ADDRESS_MAX: usize = 254;

/// What a message is for. The policy routes each kind to channels.
///
/// # Examples
///
/// ```
/// use paapeos_core::comms::MessageKind;
///
/// assert_eq!("alert".parse::<MessageKind>(), Ok(MessageKind::Alert));
/// assert_eq!(MessageKind::Digest.slug(), "digest");
/// assert!("gossip".parse::<MessageKind>().is_err());
/// ```
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum MessageKind {
    /// Something is wrong and a person should look now.
    Alert,
    /// Something a person should know, without hurry.
    Notice,
    /// The answer to something a person did (a sign-in link, a receipt).
    /// It is never held back by quiet hours.
    Transactional,
    /// Collected and sent together, at the digest's time.
    Digest,
    /// A kind this build does not know, read from a newer server. It is
    /// never parsed from text and never sent.
    #[serde(other)]
    Unknown,
}

impl MessageKind {
    /// Every kind a message may have.
    pub const ALL: [MessageKind; 4] = [
        MessageKind::Alert,
        MessageKind::Notice,
        MessageKind::Transactional,
        MessageKind::Digest,
    ];

    /// The kind as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            MessageKind::Alert => "alert",
            MessageKind::Notice => "notice",
            MessageKind::Transactional => "transactional",
            MessageKind::Digest => "digest",
            MessageKind::Unknown => "unknown",
        }
    }
}

impl std::str::FromStr for MessageKind {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        MessageKind::ALL
            .into_iter()
            .find(|kind| kind.slug() == text)
            .ok_or_else(|| {
                format!(
                    "\"{}\" is not a kind: alert, notice, transactional or digest",
                    text.escape_default()
                )
            })
    }
}

/// How urgent a message is, from [`Priority::Low`] to [`Priority::Urgent`].
///
/// # Examples
///
/// ```
/// use paapeos_core::comms::Priority;
///
/// assert!(Priority::Urgent > Priority::High && Priority::Normal > Priority::Low);
/// assert_eq!("high".parse::<Priority>(), Ok(Priority::High));
/// assert_eq!(Priority::default(), Priority::Normal);
/// ```
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// Whenever is fine.
    Low,
    /// The usual.
    #[default]
    Normal,
    /// Sooner than the rest.
    High,
    /// Now, even in quiet hours (unless the policy says otherwise).
    Urgent,
}

impl Priority {
    /// Every priority, lowest first.
    pub const ALL: [Priority; 4] = [
        Priority::Low,
        Priority::Normal,
        Priority::High,
        Priority::Urgent,
    ];

    /// The priority as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
            Priority::Urgent => "urgent",
        }
    }

    /// One step quieter; the lowest stays as it is.
    ///
    /// ```
    /// use paapeos_core::comms::Priority;
    ///
    /// assert_eq!(Priority::Urgent.quieter(), Priority::High);
    /// assert_eq!(Priority::Low.quieter(), Priority::Low);
    /// ```
    #[must_use]
    pub fn quieter(self) -> Priority {
        match self {
            Priority::Low | Priority::Normal => Priority::Low,
            Priority::High => Priority::Normal,
            Priority::Urgent => Priority::High,
        }
    }
}

impl std::str::FromStr for Priority {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Priority::ALL
            .into_iter()
            .find(|priority| priority.slug() == text)
            .ok_or_else(|| {
                format!(
                    "\"{}\" is not a priority: low, normal, high or urgent",
                    text.escape_default()
                )
            })
    }
}

/// Who a message is for: a user of paapeOS, whose addresses the
/// configuration lists (`[comms.users.<name>]`), or one e-mail address.
///
/// In JSON, `{"user": "ana"}` or `{"address": "ops@example.com"}`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recipient {
    /// A user, by the name their token or session carries.
    User(String),
    /// One e-mail address.
    Address(String),
}

impl Recipient {
    /// A stable text for the recipient, used to key deduplication and rate
    /// limits: `user:<name>` or `address:<address, lower case>`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::comms::Recipient;
    ///
    /// assert_eq!(Recipient::Address("Ops@Example.com".into()).key(), "address:ops@example.com");
    /// assert_eq!(Recipient::User("ana".into()).key(), "user:ana");
    /// ```
    #[must_use]
    pub fn key(&self) -> String {
        match self {
            Recipient::User(name) => format!("user:{name}"),
            Recipient::Address(address) => format!("address:{}", address.to_ascii_lowercase()),
        }
    }

    /// Checks the user name or the address.
    ///
    /// # Errors
    ///
    /// [`MessageError`] when the name is not a valid user name or the
    /// address is not a plain e-mail address.
    pub fn validate(&self) -> Result<(), MessageError> {
        match self {
            Recipient::User(name) => validate_user(name),
            Recipient::Address(address) => validate_address(address),
        }
    }
}

impl std::fmt::Display for Recipient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Recipient::User(name) => write!(f, "user {name}"),
            Recipient::Address(address) => f.write_str(address),
        }
    }
}

/// One message, as an app or an operator hands it to paapeOS.
///
/// # Examples
///
/// ```
/// use paapeos_core::comms::{Message, MessageKind, Priority, Recipient};
///
/// let message = Message {
///     kind: MessageKind::Alert,
///     priority: Priority::High,
///     recipient: Recipient::Address("ops@example.com".into()),
///     subject: "Disk almost full on node-1".into(),
///     text: "92% used.".into(),
///     html: None,
///     dedup_key: Some("disk-full/node-1".into()),
///     place: None,
/// };
/// assert!(message.validate().is_ok());
///
/// let injected = Message { subject: "Hi\r\nBcc: everyone@example.com".into(), ..message };
/// assert!(injected.validate().is_err());
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    /// What it is for.
    pub kind: MessageKind,
    /// How urgent it is.
    #[serde(default)]
    pub priority: Priority,
    /// Who it is for.
    pub recipient: Recipient,
    /// One line, at most [`SUBJECT_MAX`] characters, without control
    /// characters.
    pub subject: String,
    /// The body in plain text, at most [`TEXT_MAX`] bytes. Every channel
    /// can send it.
    pub text: String,
    /// The body in HTML, at most [`HTML_MAX`] bytes, for the channels that
    /// show it (e-mail). Optional; the plain text is always sent too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    /// When set, a second message with the same key for the same recipient
    /// is not sent again while the first is kept (see
    /// [`CommsSettings::dedup_seconds`](crate::comms::CommsSettings::dedup_seconds)).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dedup_key: Option<String>,
    /// The place inside paapeOS it is about: the notification centre leads
    /// there, and every other channel writes its address under the text when
    /// the server knows its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<crate::presentation::ui::Target>,
}

/// Why a message, or a part of it, was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageError(pub String);

impl std::fmt::Display for MessageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MessageError {}

fn invalid(text: impl Into<String>) -> MessageError {
    MessageError(text.into())
}

impl Message {
    /// Checks every field: the kind is known, the subject is one short
    /// line, the bodies are within their limits and hold no control
    /// characters but line breaks and tabs, the recipient and the
    /// deduplication key are well formed.
    ///
    /// # Errors
    ///
    /// [`MessageError`] naming the first field that is wrong.
    pub fn validate(&self) -> Result<(), MessageError> {
        if self.kind == MessageKind::Unknown {
            return Err(invalid(
                "the kind must be alert, notice, transactional or digest",
            ));
        }
        self.recipient.validate()?;
        validate_subject(&self.subject)?;
        validate_body("text", &self.text, TEXT_MAX)?;
        if let Some(html) = &self.html {
            validate_body("html", html, HTML_MAX)?;
        }
        if let Some(key) = &self.dedup_key {
            validate_dedup_key(key)?;
        }
        Ok(())
    }
}

/// Checks a subject: not empty, one line, at most [`SUBJECT_MAX`]
/// characters, no control character at all. A line break in a subject is
/// how a header is injected into a mail, so it is refused, never cleaned.
///
/// # Errors
///
/// [`MessageError`] saying what is wrong.
pub fn validate_subject(subject: &str) -> Result<(), MessageError> {
    if subject.trim().is_empty() {
        return Err(invalid("the subject is empty"));
    }
    if subject.chars().count() > SUBJECT_MAX {
        return Err(invalid(format!(
            "the subject is longer than {SUBJECT_MAX} characters"
        )));
    }
    if subject.chars().any(char::is_control) {
        return Err(invalid(
            "the subject holds a control character (a line break, for one)",
        ));
    }
    Ok(())
}

fn validate_body(what: &str, body: &str, max: usize) -> Result<(), MessageError> {
    if body.len() > max {
        return Err(invalid(format!("the {what} is longer than {max} bytes")));
    }
    if body
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(invalid(format!(
            "the {what} holds a control character other than a line break or a tab"
        )));
    }
    Ok(())
}

/// Checks a deduplication key: 1 to [`DEDUP_KEY_MAX`] bytes of letters,
/// digits and `. _ - : / @`.
///
/// # Errors
///
/// [`MessageError`] when it is empty, too long or holds another character.
pub fn validate_dedup_key(key: &str) -> Result<(), MessageError> {
    let valid = !key.is_empty()
        && key.len() <= DEDUP_KEY_MAX
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/' | '@'));
    if valid {
        Ok(())
    } else {
        Err(invalid(format!(
            "the deduplication key takes 1 to {DEDUP_KEY_MAX} letters, digits and . _ - : / @"
        )))
    }
}

/// Checks a user name: 1 to [`USER_MAX`] letters, digits and `- _ .`, the
/// rule of a token's name.
///
/// # Errors
///
/// [`MessageError`] when it is not one.
pub fn validate_user(name: &str) -> Result<(), MessageError> {
    let valid = !name.is_empty()
        && name.len() <= USER_MAX
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if valid {
        Ok(())
    } else {
        Err(invalid(format!(
            "\"{}\" is not a user name: 1 to {USER_MAX} letters, digits and - _ .",
            name.escape_default()
        )))
    }
}

/// Checks a plain e-mail address, `local@domain`: ASCII only, a dot-atom
/// local part (no quoting, no comments), a domain of at least two labels of
/// letters, digits and hyphens, at most [`ADDRESS_MAX`] bytes. Anything that
/// could carry a second address or a header (spaces, `<>`, `,`, `;`, line
/// breaks) is refused.
///
/// # Errors
///
/// [`MessageError`] when it is not one.
///
/// # Examples
///
/// ```
/// use paapeos_core::comms::validate_address;
///
/// assert!(validate_address("ops+alerts@mail.example.com").is_ok());
/// assert!(validate_address("ops@example.com>\r\nRCPT TO:<x@example.org").is_err());
/// assert!(validate_address("a@b").is_err());
/// ```
pub fn validate_address(address: &str) -> Result<(), MessageError> {
    let refuse = || {
        invalid(format!(
            "\"{}\" is not a plain e-mail address",
            address.escape_default()
        ))
    };
    if address.len() > ADDRESS_MAX || !address.is_ascii() {
        return Err(refuse());
    }
    let Some((local, domain)) = address.rsplit_once('@') else {
        return Err(refuse());
    };
    let atext = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c);
    let local_ok = !local.is_empty()
        && local.len() <= 64
        && local
            .split('.')
            .all(|atom| !atom.is_empty() && atom.chars().all(atext));
    let labels: Vec<&str> = domain.split('.').collect();
    let domain_ok = labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    if local_ok && domain_ok {
        Ok(())
    } else {
        Err(refuse())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> Message {
        Message {
            kind: MessageKind::Notice,
            priority: Priority::Normal,
            recipient: Recipient::User("ana".into()),
            subject: "Backup finished".into(),
            text: "All good.\nNothing to do.".into(),
            html: Some("<p>All good.</p>".into()),
            dedup_key: None,
            place: None,
        }
    }

    #[test]
    fn a_plain_message_is_valid() {
        assert_eq!(message().validate(), Ok(()));
    }

    #[test]
    fn headers_cannot_be_injected_through_any_field() {
        for subject in [
            "a\r\nBcc: x@example.com",
            "a\nb",
            "a\rb",
            "a\u{0}b",
            "a\u{85}b",
        ] {
            let bad = Message {
                subject: subject.into(),
                ..message()
            };
            assert!(bad.validate().is_err(), "{subject:?}");
        }
        for address in [
            "ops@example.com\r\n",
            "<ops@example.com>",
            "ops@example.com, x@example.org",
            "ops @example.com",
            "ops@exa mple.com",
            "\"ops\"@example.com",
            "ops@-example.com",
            "ops..x@example.com",
            "opś@example.com",
        ] {
            let bad = Message {
                recipient: Recipient::Address(address.into()),
                ..message()
            };
            assert!(bad.validate().is_err(), "{address:?}");
        }
        let bad = Message {
            recipient: Recipient::User("ana\nbob".into()),
            ..message()
        };
        assert!(bad.validate().is_err());
        let bad = Message {
            dedup_key: Some("a b".into()),
            ..message()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn limits_are_enforced() {
        let long = Message {
            subject: "x".repeat(SUBJECT_MAX + 1),
            ..message()
        };
        assert!(long.validate().is_err());
        let exact = Message {
            subject: "é".repeat(SUBJECT_MAX),
            ..message()
        };
        assert!(exact.validate().is_ok(), "counted in characters");
        let big = Message {
            text: "x".repeat(TEXT_MAX + 1),
            ..message()
        };
        assert!(big.validate().is_err());
        let bell = Message {
            text: "ding\u{7}".into(),
            ..message()
        };
        assert!(bell.validate().is_err());
        let empty = Message {
            subject: "  ".into(),
            ..message()
        };
        assert!(empty.validate().is_err());
    }

    #[test]
    fn json_is_plain_and_strict() {
        let parsed: Message = serde_json::from_value(serde_json::json!({
            "kind": "alert",
            "recipient": {"address": "ops@example.com"},
            "subject": "s",
            "text": "t"
        }))
        .unwrap();
        assert_eq!(parsed.priority, Priority::Normal);
        assert!(serde_json::from_value::<Message>(serde_json::json!({
            "kind": "alert", "recipient": {"user": "ana"}, "subject": "s", "text": "t", "bcc": "x"
        }))
        .is_err());
        let newer: MessageKind = serde_json::from_value(serde_json::json!("page")).unwrap();
        assert_eq!(newer, MessageKind::Unknown);
        assert!(Message {
            kind: newer,
            ..message()
        }
        .validate()
        .is_err());
    }
}
