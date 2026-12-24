//! The address or single-use invitation a person gives the client.

use paapeos_client::Url;
use std::fmt;

/// The scheme of what a page of a server hands over in the phone's browser:
/// an invitation, `paapeos://<server>/device/enrol/<ticket>`, or the server's
/// address alone, `paapeos://<server>/`, from its page of applications. The
/// address that carries it to Android keeps its fragment for itself, so the
/// ticket is the end of the path. It always means a server reached over HTTPS.
const HANDED_OVER: &str = "paapeos";
/// The path of the page an invitation's link opens.
const ENROL: &str = "/device/enrol";

/// A server address and an optional invitation that must never be logged.
#[derive(Clone)]
pub struct Entry {
    /// Canonical base address of the server.
    pub server: Url,
    ticket: Option<String>,
    linked: bool,
}

impl Entry {
    /// The single-use ticket to redeem, if this entry is an invitation.
    #[must_use]
    pub fn ticket(&self) -> Option<&str> {
        self.ticket.as_deref()
    }

    /// Whether a link brought it, and not the person's own hand. Any page may
    /// hold such a link: nothing is sent to that server before the person
    /// sees its address and answers.
    #[must_use]
    pub fn linked(&self) -> bool {
        self.linked
    }

    /// The same, once the person saw the address and went on: from then on it
    /// is as one they typed.
    #[must_use]
    pub fn confirmed(self) -> Entry {
        Entry {
            linked: false,
            ..self
        }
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
        if path.ends_with('/') && !path.trim_end_matches('/').ends_with(ENROL) {
            return Ok(Entry {
                server,
                ticket: None,
                linked: true,
            });
        }
        let (page, ticket) = path.rsplit_once('/').ok_or(Refusal::Invitation)?;
        let base = page.strip_suffix(ENROL).ok_or(Refusal::Invitation)?;
        let ticket = usable(ticket)?;
        server.set_path(&format!("{base}/"));
        return Ok(Entry {
            server,
            ticket: Some(ticket),
            linked: true,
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
    Ok(Entry {
        server,
        ticket,
        linked: false,
    })
}

/// What another application handed over: the address of a link, or shared
/// text.
#[derive(Debug, Clone)]
pub enum Handed {
    /// An invitation: the form is shown with it, for the person to confirm.
    Invitation(Entry),
    /// The address of a server, by the link of its own page: where one is
    /// being asked for, the client goes on to it.
    Server(Entry),
    /// An address that could be a server's, or of anything else. It is
    /// offered only where a server's address is being asked for.
    Address(Entry),
    /// Nothing the client can use.
    Other,
}

/// Reads what another application handed over. Only an invitation, by its
/// link or as its page hands it over, is for this client whatever it shows.
///
/// # Examples
///
/// ```
/// use paapeos_android::entry::{handed, Handed};
///
/// let invitation = ["https://paapeos.example.org/device/enrol#3f9c"];
/// assert!(matches!(handed(invitation), Handed::Invitation(_)));
/// let article = ["https://news.example.org/today"];
/// assert!(matches!(handed(article), Handed::Address(_)));
/// ```
pub fn handed<'a>(texts: impl IntoIterator<Item = &'a str>) -> Handed {
    let mut found = Handed::Other;
    for entry in texts.into_iter().filter_map(|text| parse(text).ok()) {
        if entry.ticket.is_some() {
            return Handed::Invitation(entry);
        }
        if matches!(found, Handed::Other) {
            found = if entry.linked {
                Handed::Server(entry)
            } else {
                Handed::Address(entry)
            };
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_invitation_is_for_the_client_whatever_it_shows() {
        let link = "https://example.org/device/enrol#synthetic";
        for invitation in [link, "paapeos://example.org/device/enrol/synthetic"] {
            for texts in [
                vec![invitation],
                // Beside anything else Android gives with it.
                vec!["content://media/1", "https://example.org/x", invitation],
            ] {
                match handed(texts) {
                    Handed::Invitation(entry) => assert_eq!(entry.link(), link),
                    other => panic!("{invitation}: {other:?}"),
                }
            }
        }
        for address in ["https://example.org/", "https://example.org/watch/abc"] {
            assert!(matches!(handed([address]), Handed::Address(_)), "{address}");
        }
        for other in [
            // As Android hands over text that is no address.
            "data:text/plain,remember%20the%20milk",
            "https://example.org/watch?v=abc",
            "https://example.org/a#part",
            "https://example.org/device/enrol",
            "https://example.org/device/enrol?ticket=x",
            "paapeos://example.org/settings",
            "http://example.org/",
            "content://media/1",
            "mailto:someone@example.org",
            "",
        ] {
            assert!(matches!(handed([other]), Handed::Other), "{other}");
        }
        assert!(matches!(handed([]), Handed::Other));
    }

    #[test]
    fn a_link_to_a_server_carries_its_address_and_nothing_else() {
        for (link, server) in [
            ("paapeos://example.org/", "https://example.org/"),
            ("paapeos://example.org", "https://example.org/"),
            (
                "paapeos://Example.org:8443/paapeos/",
                "https://example.org:8443/paapeos/",
            ),
        ] {
            let Handed::Server(entry) = handed([link]) else {
                panic!("{link}")
            };
            assert_eq!(entry.server.as_str(), server);
            assert_eq!(entry.ticket(), None);
            assert!(entry.linked(), "{link}");
        }
        // The same address typed is the person's own.
        assert!(!parse("https://example.org/").unwrap().linked());
        assert!(!parse("example.org").unwrap().linked());
        // An invitation beside it is what the person came for.
        let both = [
            "paapeos://example.org/",
            "paapeos://example.org/device/enrol/x",
        ];
        assert!(matches!(handed(both), Handed::Invitation(_)));
    }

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
            ("paapeos://example.org/settings/x", Refusal::Invitation),
            (
                "paapeos://user@example.org/device/enrol/x",
                Refusal::Address,
            ),
            ("paapeos://example.org/device/enrol/x?y=z", Refusal::Address),
            ("paapeos://example.org/settings", Refusal::Invitation),
            ("paapeos://user@example.org/", Refusal::Address),
            ("paapeos://example.org/?next=/x", Refusal::Address),
            ("paapeos://example.org/#x", Refusal::Invitation),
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
