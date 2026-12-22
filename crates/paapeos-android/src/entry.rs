//! The address or single-use invitation a person gives the client.

use paapeos_client::Url;
use std::fmt;

/// The scheme of an invitation handed over by its page in the phone's
/// browser: `paapeos://<server>/device/enrol/<ticket>`. The address that
/// carries it to Android keeps its fragment for itself, so the ticket is the
/// end of the path. It always means a server reached over HTTPS.
const HANDED_OVER: &str = "paapeos";
/// The path of the page an invitation's link opens.
const ENROL: &str = "/device/enrol";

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

    /// The address as a person was given it, for the form: an invitation's
    /// link, its ticket included, however it reached the application. Never
    /// log it.
    #[must_use]
    pub fn link(&self) -> String {
        match &self.ticket {
            Some(ticket) => format!(
                "{}{ENROL}#{ticket}",
                self.server.as_str().trim_end_matches('/')
            ),
            None => self.server.to_string(),
        }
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

/// The ticket itself, when it can be one.
fn usable(ticket: &str) -> Result<String, Refusal> {
    let accepted = !ticket.is_empty()
        && ticket.len() <= 2048
        && ticket
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'));
    accepted.then(|| ticket.to_owned()).ok_or(Refusal::Ticket)
}

/// Parses a server address or a single-use invitation: its link, or what
/// its page hands over to the application.
///
/// # Examples
///
/// ```
/// use paapeos_android::entry::parse;
///
/// let shared = parse("https://paapeos.example.org/device/enrol#3f9c")?;
/// let handed_over = parse("paapeos://paapeos.example.org/device/enrol/3f9c")?;
/// assert_eq!(handed_over.server, shared.server);
/// assert_eq!(handed_over.ticket(), Some("3f9c"));
/// # Ok::<(), paapeos_android::entry::Refusal>(())
/// ```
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
    let (full, handed_over) = match text.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case(HANDED_OVER) => {
            (format!("https://{rest}"), true)
        }
        Some(_) => (text.to_owned(), false),
        None => (format!("https://{text}"), false),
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
    if handed_over {
        if server.fragment().is_some() {
            return Err(Refusal::Invitation);
        }
        let path = server.path().to_owned();
        let (page, ticket) = path.rsplit_once('/').ok_or(Refusal::Invitation)?;
        let base = page.strip_suffix(ENROL).ok_or(Refusal::Invitation)?;
        let ticket = usable(ticket)?;
        server.set_path(&format!("{base}/"));
        return Ok(Entry {
            server,
            ticket: Some(ticket),
        });
    }
    let ticket = if let Some(base) = server.path().strip_suffix(ENROL) {
        let ticket = usable(server.fragment().unwrap_or_default())?;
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

    #[test]
    fn an_invitation_handed_over_by_its_page_is_the_same_as_its_link() {
        for (handed_over, link, server) in [
            (
                "paapeos://example.org/device/enrol/synthetic_secret",
                "https://example.org/device/enrol#synthetic_secret",
                "https://example.org/",
            ),
            (
                "PAAPEOS://Example.org:8443/paapeos/device/enrol/synthetic_secret",
                "https://example.org:8443/paapeos/device/enrol#synthetic_secret",
                "https://example.org:8443/paapeos/",
            ),
            (
                "paapeos://192.0.2.7:8443/device/enrol/synthetic_secret",
                "https://192.0.2.7:8443/device/enrol#synthetic_secret",
                "https://192.0.2.7:8443/",
            ),
            (
                "paapeos://[2001:db8::7]/device/enrol/synthetic_secret",
                "https://[2001:db8::7]/device/enrol#synthetic_secret",
                "https://[2001:db8::7]/",
            ),
        ] {
            let entry = parse(handed_over).unwrap();
            assert_eq!(entry.server.as_str(), server);
            assert_eq!(entry.ticket(), Some("synthetic_secret"));
            assert_eq!(entry.link(), link, "what the form shows");
            assert!(!format!("{entry:?}").contains("synthetic_secret"));
            let shared = parse(link).unwrap();
            assert_eq!(shared.server, entry.server);
            assert_eq!(shared.ticket(), entry.ticket());
        }
        let server = parse("example.org/paapeos").unwrap();
        assert_eq!(server.link(), "https://example.org/paapeos/");
    }

    #[test]
    fn what_is_handed_over_without_a_usable_invitation_is_refused() {
        for (address, refusal) in [
            ("paapeos://example.org/device/enrol/", Refusal::Ticket),
            ("paapeos://example.org/device/enrol/a%20b", Refusal::Ticket),
            ("paapeos://example.org/device/enrol", Refusal::Invitation),
            ("paapeos://example.org/device/enrol#x", Refusal::Invitation),
            (
                "paapeos://example.org/device/enrol/x#y",
                Refusal::Invitation,
            ),
            ("paapeos://example.org/", Refusal::Invitation),
            ("paapeos://example.org/settings/x", Refusal::Invitation),
            (
                "paapeos://user@example.org/device/enrol/x",
                Refusal::Address,
            ),
            ("paapeos://example.org/device/enrol/x?y=z", Refusal::Address),
            ("paapeos:///device/enrol", Refusal::Invitation),
            ("paapeos://", Refusal::Address),
            // Plain HTTP has no such form, and its link stays refused.
            ("http://example.org/device/enrol/x", Refusal::Insecure),
            (
                "paapeos+http://example.org/device/enrol/x",
                Refusal::Address,
            ),
        ] {
            assert_eq!(parse(address).unwrap_err(), refusal, "{address}");
        }
        let long = "a".repeat(2049);
        let address = format!("paapeos://example.org/device/enrol/{long}");
        assert_eq!(parse(&address).unwrap_err(), Refusal::Ticket);
        let longer = "a".repeat(8192);
        let address = format!("paapeos://example.org/device/enrol/{longer}");
        assert_eq!(parse(&address).unwrap_err(), Refusal::Address);
    }
}
