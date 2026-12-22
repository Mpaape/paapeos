//! The address or single-use invitation a person gives the client.

use paapeos_client::Url;
use std::fmt;

/// A server address and an optional invitation that must never be logged.
#[derive(Clone)]
pub struct Entry {
    /// Canonical base address of the server.
    pub server: Url,
    ticket: Option<String>,
}

impl Entry {
    /// The single-use ticket to redeem, if this entry is an invitation.
    #[must_use]
    pub fn ticket(&self) -> Option<&str> {
        self.ticket.as_deref()
    }
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("server", &self.server.origin().ascii_serialization())
            .field("ticket", &self.ticket.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Why an address or an invitation was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// Not the address of a server.
    #[error("invalid address")]
    Address,
    /// Plain HTTP to another machine.
    #[error("use the server's HTTPS address")]
    Insecure,
    /// An invitation without a usable ticket.
    #[error("this invitation has no valid ticket")]
    Ticket,
    /// A fragment on an address that is not an invitation.
    #[error("this is not a device invitation")]
    Invitation,
}

/// Parses a server address or a single-use invitation.
///
/// # Errors
/// An invalid or insecure address.
pub fn parse(text: &str) -> Result<Entry, Refusal> {
    let text = text.trim();
    if text.is_empty()
        || text.len() > 8192
        || text.chars().any(char::is_control)
        || text.contains('\\')
    {
        return Err(Refusal::Address);
    }
    let full = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    let mut server = Url::parse(&full).map_err(|_| Refusal::Address)?;
    if !matches!(server.scheme(), "http" | "https")
        || server.host_str().is_none()
        || !server.username().is_empty()
        || server.password().is_some()
        || server.query().is_some()
    {
        return Err(Refusal::Address);
    }
    if server.scheme() == "http" && !paapeos_desktop::config::is_loopback(&server) {
        return Err(Refusal::Insecure);
    }
    let ticket = if let Some(base) = server.path().strip_suffix("/device/enrol") {
        let ticket = server
            .fragment()
            .filter(|ticket| {
                !ticket.is_empty()
                    && ticket.len() <= 2048
                    && ticket.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~')
                    })
            })
            .ok_or(Refusal::Ticket)?
            .to_owned();
        let base = format!("{base}/");
        server.set_path(&base);
        server.set_fragment(None);
        Some(ticket)
    } else {
        if server.fragment().is_some() {
            return Err(Refusal::Invitation);
        }
        if !server.path().ends_with('/') {
            let path = format!("{}/", server.path());
            server.set_path(&path);
        }
        None
    };
    Ok(Entry { server, ticket })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_invitation_uses_its_fragment_and_keeps_its_server_path() {
        let entry = parse("https://example.org/paapeos/device/enrol#synthetic_secret").unwrap();
        assert_eq!(entry.server.as_str(), "https://example.org/paapeos/");
        assert_eq!(entry.ticket(), Some("synthetic_secret"));
        assert!(!format!("{entry:?}").contains("synthetic_secret"));
    }

    #[test]
    fn the_invitation_cannot_be_redeemed_over_cleartext_to_another_machine() {
        assert!(parse("http://example.org/device/enrol#secret").is_err());
        assert!(parse("https://user@example.org/device/enrol#secret").is_err());
        assert!(parse("https://example.org/device/enrol?ticket=secret").is_err());
        assert!(parse("https://example.org/device/enrol#").is_err());
    }
}
