//! What a person is told when a client does not get through to the server:
//! the cause, as a word a client can act on, and the text that says it in
//! three languages (`connect.*`). What to do next is each client's own: a
//! terminal names a command, an application a button.

use crate::ClientError;
use paapeos_core::session::DeviceRefusal;

/// Why a client did not get through, as far as a person can do something
/// about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Trouble {
    /// Nobody this device trusts signed the server's certificate.
    UnknownAuthority,
    /// The certificate is for another name.
    WrongName,
    /// The certificate has expired, or the clock is wrong.
    Expired,
    /// The certificate is not what it should be in another way: whoever
    /// answers may not be the house.
    Certificate,
    /// The address was asked over `https` and does not speak it.
    NotTls,
    /// The name of the server is not known.
    NoSuchName,
    /// Nothing answers.
    Away,
    /// A proxy answers and the server behind it does not: it restarts.
    Restarting,
    /// Something answers, and it is not paapeOS.
    Elsewhere,
    /// The address is not one.
    Address,
    /// No code or invitation is waiting with what was sent.
    NoSuchCode,
    /// The invitation was used, or its time ran out.
    InvitationOver,
    /// Who asks may not let a device in, or not for that person.
    MayNotLetIn,
    /// Too many codes were asked for in a short time.
    TooManyCodes,
}

impl Trouble {
    /// Every cause.
    pub const ALL: [Trouble; 14] = [
        Trouble::UnknownAuthority,
        Trouble::WrongName,
        Trouble::Expired,
        Trouble::Certificate,
        Trouble::NotTls,
        Trouble::NoSuchName,
        Trouble::Away,
        Trouble::Restarting,
        Trouble::Elsewhere,
        Trouble::Address,
        Trouble::NoSuchCode,
        Trouble::InvitationOver,
        Trouble::MayNotLetIn,
        Trouble::TooManyCodes,
    ];

    /// The key of the text that says it; `{url}` in it is the server's
    /// address.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Trouble::UnknownAuthority => "connect.unknown_authority",
            Trouble::WrongName => "connect.wrong_name",
            Trouble::Expired => "connect.expired",
            Trouble::Certificate => "connect.certificate",
            Trouble::NotTls => "connect.not_tls",
            Trouble::NoSuchName => "connect.no_such_name",
            Trouble::Away => "connect.away",
            Trouble::Restarting => "connect.restarting",
            Trouble::Elsewhere => "connect.elsewhere",
            Trouble::Address => "connect.address",
            Trouble::NoSuchCode => "device.not_found",
            Trouble::InvitationOver => "connect.invitation_over",
            Trouble::MayNotLetIn => "connect.may_not_let_in",
            Trouble::TooManyCodes => "device.too_many",
        }
    }

    /// Whether it passes by itself: a request that waits goes on waiting.
    #[must_use]
    pub fn passes(self) -> bool {
        matches!(self, Trouble::Away | Trouble::Restarting)
    }
}

impl ClientError {
    /// Why the client did not get through, when it is one of the causes a
    /// person can do something about.
    #[must_use]
    pub fn trouble(&self) -> Option<Trouble> {
        match self {
            ClientError::Unreachable(_) if self.untrusted_authority() => {
                Some(Trouble::UnknownAuthority)
            }
            // The TLS and DNS libraries' own words are all that is passed on.
            ClientError::Unreachable(reason) => {
                let says = |words: &[&str]| words.iter().any(|word| reason.contains(word));
                Some(if says(&["NotValidForName", "not valid for name"]) {
                    Trouble::WrongName
                } else if says(&["certificate: Expired", "certificate expired"]) {
                    Trouble::Expired
                } else if says(&["invalid peer certificate"]) {
                    Trouble::Certificate
                } else if says(&["InvalidContentType"]) {
                    Trouble::NotTls
                } else if says(&[
                    "dns error",
                    "failed to lookup",
                    "No such host",
                    "os error 11001",
                ]) {
                    Trouble::NoSuchName
                } else {
                    Trouble::Away
                })
            }
            ClientError::Timeout(_) => Some(Trouble::Away),
            ClientError::Status {
                status: 502 | 503, ..
            } => Some(Trouble::Restarting),
            ClientError::Decode { .. } => Some(Trouble::Elsewhere),
            ClientError::Device { status, code, .. } => match (code, status) {
                (_, 410) => Some(Trouble::InvitationOver),
                (DeviceRefusal::InvalidGrant, _) => Some(Trouble::NoSuchCode),
                (DeviceRefusal::AccessDenied, _) => Some(Trouble::MayNotLetIn),
                (DeviceRefusal::TooManyRequests, _) => Some(Trouble::TooManyCodes),
                _ => None,
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::presentation::i18n::{I18n, Lang};

    #[test]
    fn every_cause_has_its_sentence_in_every_language() {
        let i18n = I18n::load().unwrap();
        for trouble in Trouble::ALL {
            for lang in Lang::ALL {
                assert!(i18n.has(lang, trouble.key()), "{trouble:?} in {lang:?}");
            }
        }
    }

    #[test]
    fn what_the_libraries_say_is_told_apart() {
        let failed = |why: &str| {
            ClientError::Unreachable(format!("connection failed: {why}"))
                .trouble()
                .unwrap()
        };
        let certificate = |why: &str| failed(&format!("invalid peer certificate: {why}"));
        assert_eq!(certificate("UnknownIssuer"), Trouble::UnknownAuthority);
        assert_eq!(certificate("NotValidForName"), Trouble::WrongName);
        assert_eq!(certificate("Expired"), Trouble::Expired);
        assert_eq!(certificate("BadSignature"), Trouble::Certificate);
        assert_eq!(
            failed("received corrupt message of type InvalidContentType"),
            Trouble::NotTls
        );
        assert_eq!(
            failed("failed to lookup address information: Name or service not known"),
            Trouble::NoSuchName
        );
        assert_eq!(failed("Connection refused (os error 111)"), Trouble::Away);
        assert_eq!(
            ClientError::from_status(502, "api/v1/device/token", "<html>").trouble(),
            Some(Trouble::Restarting)
        );
        assert_eq!(ClientError::Unauthorized("x".into()).trouble(), None);
    }

    #[test]
    fn a_refusal_of_a_device_keeps_its_word_and_its_reason() {
        let body = r#"{"error":"invalid_grant","error_description":"no matching device request"}"#;
        let missing = ClientError::from_status(404, "api/v1/device/approve", body);
        assert_eq!(missing.trouble(), Some(Trouble::NoSuchCode));
        assert_eq!(missing.kind(), "not_found");
        assert_eq!(missing.to_string(), "refused: no matching device request");
        let over = ClientError::from_status(410, "api/v1/device/enrol", body);
        assert_eq!(over.trouble(), Some(Trouble::InvitationOver));
        let body = r#"{"error":"access_denied","error_description":"\"zoe\" is not a person"}"#;
        let refused = ClientError::from_status(403, "api/v1/device/invite", body);
        assert_eq!(refused.trouble(), Some(Trouble::MayNotLetIn));
        assert_eq!(refused.kind(), "forbidden");
    }
}
