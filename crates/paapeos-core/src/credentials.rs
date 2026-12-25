//! Credentials of programs: an agent, a client, an app, each with a name
//! of its own, kept in paapeOS's internal database (ADR 22).
//!
//! An operator issues one through the API, the command line or the web
//! interface. The program's token is shown once, when it is issued;
//! paapeOS keeps only its digest ([`SecretDigest`]). Revoking one takes
//! effect at the program's next request, without a restart. The tokens of
//! the configuration file (`[[auth.tokens]]`) keep working as before: they
//! are the seed an owner boots with.
//!
//! These types do no I/O and name no transport.

use crate::model::{time, Principal, Role};
use crate::people::{Own, OwnGrant};
use crate::session::SecretDigest;
use serde::{Deserialize, Serialize};

/// What a token of an issued credential starts with, so secret scanners
/// and the server tell it from any other token:
/// `paapeos_cred_<id>_<secret>`.
pub const CREDENTIAL_PREFIX: &str = "paapeos_cred_";

/// What kind of caller an actor is, as `whoami` and the credential list
/// say it.
///
/// # Examples
///
/// ```
/// use paapeos_core::credentials::ActorKind;
///
/// assert_eq!(ActorKind::parse("agent"), Some(ActorKind::Agent));
/// assert_eq!(ActorKind::Agent.slug(), "agent");
/// assert!(ActorKind::Client.for_programs());
/// assert!(!ActorKind::Person.for_programs());
/// let newer: ActorKind = serde_json::from_str("\"robot\"").unwrap();
/// assert_eq!(newer, ActorKind::Unknown);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    /// A person: a token of the configuration file, a session opened with
    /// one, or a sign-in with the identity provider.
    #[default]
    Person,
    /// An AI agent or another program acting on its own.
    Agent,
    /// A client a person uses: a phone app, a desktop or TV client, the
    /// command line approved from another device.
    Client,
    /// An app that talks to paapeOS with a credential of its own.
    App,
    /// A machine of the pool.
    Machine,
    /// A kind this build does not know, read from a newer server.
    #[serde(other)]
    Unknown,
}

impl ActorKind {
    /// The kinds an issued credential may have.
    pub const PROGRAMS: [ActorKind; 4] = [
        ActorKind::Agent,
        ActorKind::Client,
        ActorKind::Machine,
        ActorKind::App,
    ];

    /// The kind as one word.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            ActorKind::Person => "person",
            ActorKind::Agent => "agent",
            ActorKind::Client => "client",
            ActorKind::App => "app",
            ActorKind::Machine => "machine",
            ActorKind::Unknown => "unknown",
        }
    }

    /// The kind a word names; `None` for one this build does not know.
    #[must_use]
    pub fn parse(text: &str) -> Option<ActorKind> {
        [
            ActorKind::Person,
            ActorKind::Agent,
            ActorKind::Client,
            ActorKind::App,
            ActorKind::Machine,
        ]
        .into_iter()
        .find(|kind| kind.slug().eq_ignore_ascii_case(text.trim()))
    }

    /// Whether an issued credential may have this kind: an agent, a
    /// client, a machine or an app. A credential of kind `machine` is a
    /// program on a machine (a backup job, a monitor) with a role of a
    /// person; a machine of the pool joins with its own enrolment instead.
    #[must_use]
    pub fn for_programs(self) -> bool {
        Self::PROGRAMS.contains(&self)
    }
}

/// Whether `name` may name a credential: 1 to 64 letters, digits, `-`,
/// `_` and `.`, not starting with `sso-` (the names single sign-on makes
/// up). The same rule as the names of `[[auth.tokens]]`, so a credential's
/// name can never be mistaken for a person signed in with the provider
/// under another spelling.
///
/// ```
/// use paapeos_core::credentials::valid_name;
///
/// assert!(valid_name("hermes"));
/// assert!(valid_name("vpn-client.2"));
/// assert!(!valid_name(""));
/// assert!(!valid_name("a b"));
/// assert!(!valid_name("phone/cli"));
/// assert!(!valid_name("sso-1234"));
/// ```
#[must_use]
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.to_ascii_lowercase().starts_with("sso-")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The person a name acts for: the name itself, or what comes before the
/// first `/` of a program approved from another device
/// (`<approver>/<program>`, ADR 22).
///
/// ```
/// use paapeos_core::credentials::holder;
///
/// assert_eq!(holder("phone"), "phone");
/// assert_eq!(holder("phone/hermes"), "phone");
/// ```
#[must_use]
pub fn holder(name: &str) -> &str {
    name.split_once('/').map_or(name, |(holder, _)| holder)
}

/// What paapeOS keeps about one issued credential. Never the token: only
/// the digest of its secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialRecord {
    /// 32 hexadecimal digits; part of the token, and what names the
    /// credential when revoking it. Not a secret by itself.
    pub id: String,
    /// The program's own name: what the audit log records as the actor.
    pub name: String,
    /// What kind of program holds it.
    pub kind: ActorKind,
    /// What it may do: viewer or operator.
    pub role: Role,
    /// Who issued it.
    pub owner: String,
    /// When it was issued, in unix seconds.
    pub created_at: u64,
    /// When it stops working, in unix seconds; `None` for never.
    #[serde(default)]
    pub expires_at: Option<u64>,
    /// The digest of the token's secret.
    pub secret: SecretDigest,
    /// What it reads of its issuer's own things (ADR 31); nothing when
    /// empty, which is every credential issued before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<Own>,
    /// When it was last used, in unix seconds, to the minute; `None` when
    /// never, or not known (ADR 44).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<u64>,
    /// The issuer's access generation when they are in the roster
    /// ([`crate::roster::Person::access_generation`]). Role changes and a
    /// recycled identity invalidate the credential and its personal grants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_generation: Option<u64>,
    /// Set when it rests on somebody known only through single sign-on,
    /// whose leaving the server cannot see: it then lasts at most 30 days
    /// past their last sign-in (ADR 52).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sso: Option<SsoBound>,
    /// When the session it was issued from was opened, in unix seconds: it
    /// goes when the approval that let that device in is undone (ADR 86).
    /// `None` for one issued with a token, or before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
}

/// What a credential of somebody known only through single sign-on rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoBound {
    /// Who they are at the provider: fingerprints only.
    pub person: String,
    /// When it was asked to end, in unix seconds; `None` for never. A
    /// sign-in never extends it past this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_until: Option<u64>,
}

impl CredentialRecord {
    /// Whether it still works at `now`.
    #[must_use]
    pub fn live(&self, now: u64) -> bool {
        self.expires_at.is_none_or(|end| now < end)
    }

    /// Who a request carrying it is.
    #[must_use]
    pub fn principal(&self) -> Principal {
        Principal {
            name: self.name.clone(),
            role: self.role,
        }
    }

    /// What it was granted of its issuer's own things, if anything.
    #[must_use]
    pub fn grant(&self) -> Option<OwnGrant> {
        (!self.reads.is_empty()).then(|| OwnGrant {
            person: self.owner.clone(),
            reads: self.reads.clone(),
        })
    }

    /// The credential as lists show it: never the digest.
    #[must_use]
    pub fn info(&self) -> CredentialInfo {
        CredentialInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind,
            role: self.role,
            owner: self.owner.clone(),
            created_at: time::rfc3339(self.created_at),
            expires_at: self.expires_at.map(time::rfc3339),
            reads: self.reads.clone(),
            last_used_at: self.last_used_at.map(time::rfc3339),
        }
    }
}

/// One credential, as `GET /api/v1/credentials` lists it. Never a token
/// nor a digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialInfo {
    /// What names it when revoking it.
    pub id: String,
    /// The program's name, as the audit log records it.
    pub name: String,
    /// What kind of program holds it.
    pub kind: ActorKind,
    /// What it may do.
    pub role: Role,
    /// Who issued it.
    pub owner: String,
    /// When it was issued, as an RFC 3339 timestamp in UTC.
    pub created_at: String,
    /// When it stops working, as an RFC 3339 timestamp in UTC; absent for
    /// never.
    #[serde(default)]
    pub expires_at: Option<String>,
    /// What it reads of its issuer's own things (ADR 31).
    #[serde(default)]
    pub reads: Vec<Own>,
    /// When it was last used, as an RFC 3339 timestamp in UTC, to the
    /// minute; absent when never (ADR 44).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<String>,
}

/// What `POST /api/v1/credentials` takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCredential {
    /// The program's name ([`valid_name`]).
    pub name: String,
    /// What kind of program: agent, client or app.
    pub kind: ActorKind,
    /// What it may do; viewer when absent. At most the issuer's role.
    #[serde(default = "viewer")]
    pub role: Role,
    /// How many days it works; forever when absent.
    #[serde(default)]
    pub expires_in_days: Option<u64>,
    /// What it may read of the issuer's own things: `messages`, `photos`,
    /// `study` (ADR 31). Nothing when absent: a program reads no one's own
    /// things unless it is granted them here, explicitly.
    #[serde(default)]
    pub reads: Vec<Own>,
}

fn viewer() -> Role {
    Role::Viewer
}

/// What issuing a credential answers: the token, once, and the credential.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuedCredential {
    /// The token, `paapeos_cred_<id>_<secret>`. Shown this once; the
    /// server keeps only the digest of its secret.
    pub token: String,
    /// The credential, as lists show it.
    pub credential: CredentialInfo,
}

impl std::fmt::Debug for IssuedCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedCredential")
            .field("token", &"<redacted>")
            .field("credential", &self.credential)
            .finish()
    }
}

/// The id and the secret of a token `paapeos_cred_<id>_<secret>`: 32 and
/// 64 hexadecimal digits; `None` for anything else.
///
/// ```
/// use paapeos_core::credentials::split_token;
///
/// let token = format!("paapeos_cred_{}_{}", "a".repeat(32), "b".repeat(64));
/// assert!(split_token(&token).is_some());
/// assert!(split_token("paapeos_cred_x_y").is_none());
/// ```
#[must_use]
pub fn split_token(token: &str) -> Option<(&str, &str)> {
    let (id, secret) = token
        .trim()
        .strip_prefix(CREDENTIAL_PREFIX)?
        .split_once('_')?;
    let hex_of =
        |text: &str, len: usize| text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit());
    (hex_of(id, 32) && hex_of(secret, 64)).then_some((id, secret))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_never_shows_its_digest() {
        let record = CredentialRecord {
            id: "0".repeat(32),
            name: "hermes".into(),
            kind: ActorKind::Agent,
            role: Role::Viewer,
            owner: "phone".into(),
            created_at: 0,
            expires_at: Some(10),
            secret: SecretDigest([7; 32]),
            reads: Vec::new(),
            last_used_at: None,
            owner_generation: None,
            sso: None,
            from: None,
        };
        let shown = serde_json::to_string(&record.info()).unwrap();
        assert!(!shown.contains(&SecretDigest([7; 32]).to_hex()));
        assert!(record.live(9));
        assert!(!record.live(10));
        let back: CredentialRecord =
            serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
        assert_eq!(back, record);
    }

    #[test]
    fn a_request_reads_with_defaults() {
        let new: NewCredential =
            serde_json::from_str(r#"{"name":"hermes","kind":"agent"}"#).expect("valid");
        assert_eq!(new.role, Role::Viewer);
        assert!(new.expires_in_days.is_none());
        assert!(
            serde_json::from_str::<NewCredential>(r#"{"name":"x","kind":"agent","x":1}"#).is_err()
        );
    }
}
