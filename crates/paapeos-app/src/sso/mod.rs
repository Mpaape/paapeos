//! Single sign-on: paapeOS as an OpenID Connect relying party (ADR 17).
//!
//! A person who chooses "Sign in with …" is sent to the provider with the
//! authorization code flow and PKCE ([`Sso::begin`]). The provider sends
//! the browser back with a code, which paapeOS exchanges for an ID token
//! and checks ([`Sso::finish`]):
//!
//! - the `state` is one paapeOS handed out, to this browser, less than ten
//!   minutes ago, and it is used once;
//! - the provider that answers is the configured one: its metadata names
//!   the configured issuer exactly, and an `iss` in the answer
//!   ([RFC 9207]) names it too (mix-up attacks);
//! - the ID token is signed with an asymmetric algorithm by a key the
//!   provider publishes (`none` and HMAC are refused; unknown key ids
//!   refresh the key set at most once a minute);
//! - its issuer, audience, authorized party, expiry, issue time and nonce
//!   are right, and `at_hash` matches when present.
//!
//! What the person may do comes from one claim (`groups` by default):
//! a value listed as an operator group gives `operator`, one listed as a
//! viewer group gives `viewer`, and anything else gives nothing. The default
//! is to refuse.
//!
//! The result is a [`SignedIn`], from which the front end opens the same
//! kind of session a token opens (see [`crate::sessions`]). The session's
//! origin names the provider, the role mapping, the subject and the time of
//! the sign-in, so a session ends when single sign-on is turned off, pointed
//! at another provider or maps roles differently, and when that sign-in is
//! older than [`SsoConfig::reauthenticate_after`] ([`Sso::still_trusted`]);
//! the provider can end it with a back-channel logout
//! ([`Sso::logout_target`]). A name belongs to the first subject that signs
//! in with it.
//!
//! Somebody whose address is an account of a person of the roster signs in
//! as that person instead, with the role the roster gives them, whatever
//! their groups say (ADR 84, [`Sso::person_of`]).
//!
//! [RFC 9207]: https://www.rfc-editor.org/rfc/rfc9207

mod accounts;
mod jws;
#[cfg(test)]
mod tests;

pub(crate) use accounts::cut_event;
use accounts::Bound;
pub use accounts::{Link, BOUND_ACTION, UNLINK_ACTION};
use jws::{JwsError, Verified};
use paapeos_core::identity::{
    ClaimValue, Claims, CodeExchange, IdentityProvider, JwkSet, ProviderMetadata,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::ports::{AuditLog, ProviderError, StateStore};
use paapeos_core::roster::Roster;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

/// The audit action of a refused single sign-on.
pub const SIGN_IN_ACTION: &str = "sso.sign_in";
/// The audit action of a provider's back-channel logout that was refused.
pub const LOGOUT_ACTION: &str = "sso.logout";
/// How long a browser has to come back from the provider, in seconds.
pub const PENDING_FOR: u64 = 600;
/// The most sign-ins in progress at once; beyond it, the oldest is dropped.
pub const MAX_PENDING: usize = 64;
/// The most sign-ins in progress started from one place; beyond it, that
/// place's oldest is dropped, so one place cannot push out everyone's.
pub const MAX_PENDING_PER_PLACE: usize = 8;
/// The most refusals recorded for one place in a window; the next one says
/// that further ones are not recorded, and they are not. Anyone can be
/// refused here without signing in, so without a limit anyone could write
/// to the audit log as fast as they can send requests.
pub const REFUSALS_PER_PLACE: u32 = 10;
/// The most refusals recorded from all places together in a window.
pub const REFUSALS_IN_ALL: u32 = 60;
/// The length of a window of the limits on refusals, in seconds.
pub const REFUSALS_WINDOW: u64 = 60;
/// The most places the refusal limit keeps apart; the rest share one.
const PLACES_KEPT: usize = 256;
/// The longest refusal reason written to the audit log, in characters.
pub const REASON_LIMIT: usize = 300;
/// How far clocks may disagree, in seconds.
pub const LEEWAY: u64 = 60;
/// How long after a fresh sign-in at the provider (one where the person
/// authenticated there again, see [`Sso::begin_fresh`]) its session may
/// grant a role that may act, in seconds.
pub const FRESH_FOR: u64 = 300;
/// How long the provider's metadata and keys are reused, in seconds.
pub const CACHE_FOR: u64 = 3600;
/// The least time between two key fetches caused by an unknown key id,
/// in seconds.
pub const KEYS_REFRESH_EVERY: u64 = 60;
/// How long a failure to fetch the provider's metadata or keys is
/// remembered, in seconds: until then, asking again answers the same
/// failure at once instead of waiting on the provider again.
pub const RETRY_AFTER: u64 = 30;
/// The event a back-channel logout token carries.
pub const BACKCHANNEL_EVENT: &str = "http://schemas.openid.net/event/backchannel-logout";

/// Who gets which role, from one claim of the ID token (or of the userinfo
/// answer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleMapping {
    /// The claim: a name (`groups`), or a dotted path into nested objects
    /// (`realm_access.roles`). A name that exists as it is wins over a path.
    pub claim: String,
    /// Values that make someone an operator.
    pub operator: Vec<String>,
    /// Values that make someone a viewer.
    pub viewer: Vec<String>,
    /// Values that make someone a member (ADR 22): a person who sees only
    /// what is shown to members.
    pub member: Vec<String>,
}

impl RoleMapping {
    /// The role `claims` give: operator first, then viewer, then member,
    /// else none.
    ///
    /// ```
    /// use paapeos_app::sso::RoleMapping;
    /// use paapeos_core::identity::Claims;
    /// use paapeos_core::model::Role;
    ///
    /// let mapping = RoleMapping {
    ///     claim: "groups".into(),
    ///     operator: vec!["lab-admins".into()],
    ///     viewer: vec!["family".into()],
    ///     member: vec!["kids".into()],
    /// };
    /// let claims: Claims = serde_json::from_str(r#"{"groups": ["family", "lab-admins"]}"#)?;
    /// assert_eq!(mapping.role(&claims), Some(Role::Operator));
    /// let claims: Claims = serde_json::from_str(r#"{"groups": ["kids"]}"#)?;
    /// assert_eq!(mapping.role(&claims), Some(Role::Member));
    /// let claims: Claims = serde_json::from_str(r#"{"groups": ["guests"]}"#)?;
    /// assert_eq!(mapping.role(&claims), None);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    #[must_use]
    pub fn role(&self, claims: &Claims) -> Option<Role> {
        let values = claim_texts(claims, &self.claim);
        let any = |listed: &[String]| values.iter().any(|value| listed.iter().any(|l| l == value));
        if any(&self.operator) {
            Some(Role::Operator)
        } else if any(&self.viewer) {
            Some(Role::Viewer)
        } else if any(&self.member) {
            Some(Role::Member)
        } else {
            None
        }
    }
}

/// What proves that somebody is at the provider now, before a role that may
/// act is granted (ADR 84).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Confirm {
    /// They authenticated there again just now, and the provider says when
    /// (`auth_time`). One that never says cannot prove it, and nothing else
    /// is taken in its place.
    #[default]
    Authentication,
    /// They chose the same account there again just now. It proves that this
    /// browser holds the person's session at the provider, which a copied
    /// cookie of paapeOS does not; not that they typed a password.
    Session,
}

/// How paapeOS signs people in with a provider: the `[auth.oidc]` section,
/// checked.
#[derive(Clone)]
pub struct SsoConfig {
    /// The issuer identifier, exactly as the provider writes it.
    pub issuer: String,
    /// paapeOS's client id at the provider.
    pub client_id: String,
    /// The client secret, for a confidential client.
    pub client_secret: Option<String>,
    /// Where the provider sends the browser back.
    pub redirect_uri: String,
    /// Where the provider sends the browser after signing out there.
    pub post_logout_redirect_uri: String,
    /// The scopes asked for; `openid` is always among them.
    pub scopes: Vec<String>,
    /// The claim that names the person; `sub` when it is missing.
    pub name_claim: String,
    /// Who gets which role.
    pub roles: RoleMapping,
    /// Whether to read the userinfo endpoint too.
    pub userinfo: bool,
    /// Whether signing out of paapeOS also signs out at the provider, when
    /// it offers that.
    pub logout: bool,
    /// How long one sign-in with the provider is trusted, in seconds: the
    /// session it opens, and every device that session approves, ends this
    /// long after it, and the person signs in with the provider again,
    /// which reads their groups again. Not for a person signed in by one of
    /// their accounts, whose role is the roster's (ADR 84).
    pub reauthenticate_after: u64,
    /// What proves that somebody is at the provider now.
    pub confirm: Confirm,
}

impl SsoConfig {
    /// A fingerprint of what gives a person their role and name here: the
    /// role claim, the operator and viewer groups (in any order) and the
    /// name claim.
    fn policy_fingerprint(&self) -> String {
        let listed = |groups: &[String]| {
            let mut groups: Vec<&str> = groups.iter().map(String::as_str).collect();
            groups.sort_unstable();
            groups.dedup();
            groups.join("\u{1f}")
        };
        let mut policy = format!(
            "{}\n{}\n{}\n{}",
            self.roles.claim,
            listed(&self.roles.operator),
            listed(&self.roles.viewer),
            self.name_claim
        );
        if !self.roles.member.is_empty() {
            // Only when set, so the sessions of a server from before
            // members (ADR 22) go on after the upgrade.
            policy.push_str(&format!("\n{}", listed(&self.roles.member)));
        }
        fingerprint(&policy)
    }
}

impl std::fmt::Debug for SsoConfig {
    /// Never shows the client secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SsoConfig")
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "…"))
            .field("redirect_uri", &self.redirect_uri)
            .field("scopes", &self.scopes)
            .field("name_claim", &self.name_claim)
            .field("roles", &self.roles)
            .field("userinfo", &self.userinfo)
            .field("logout", &self.logout)
            .field("reauthenticate_after", &self.reauthenticate_after)
            .field("confirm", &self.confirm)
            .finish()
    }
}

/// Fresh random values for one sign-in, made by the front end: each at
/// least 43 characters of `A-Z a-z 0-9 - . _ ~` (hexadecimal is fine).
#[derive(Clone)]
pub struct Secrets {
    /// The `state`: also kept by the browser, in a cookie.
    pub state: String,
    /// The `nonce` the ID token must carry.
    pub nonce: String,
    /// The PKCE code verifier.
    pub verifier: String,
}

/// A sign-in that was started.
#[derive(Debug, Clone)]
pub struct Started {
    /// Where to send the browser.
    pub authorization_url: String,
}

/// What the provider sent back, as query parameters of the redirect URI.
#[derive(Debug, Clone, Default)]
pub struct Callback {
    /// `state`.
    pub state: Option<String>,
    /// `code`.
    pub code: Option<String>,
    /// `error`, when the provider did not sign the person in.
    pub error: Option<String>,
    /// `iss` (RFC 9207), when the provider sends it.
    pub iss: Option<String>,
}

/// Someone the provider signed in, and what to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedIn {
    /// Who: a person of the roster with their role there, or somebody with
    /// the role the mapping gave.
    pub principal: Principal,
    /// Whether it is a person of the roster, by one of their accounts
    /// (ADR 84).
    pub of_roster: bool,
    /// What their session carries:
    /// `oidc:<provider>:<role mapping>:<subject>:<signed in at>[f|s][:<session>]`,
    /// fingerprints only, and the time of this sign-in in unix seconds,
    /// marked `f` when the person authenticated at the provider during it,
    /// and `s` when they confirmed their session there ([`Confirm`]). For a
    /// person of the roster, a fingerprint of who they are stands where the
    /// role mapping does.
    pub origin: String,
    /// The local page to go to.
    pub next: String,
    /// Whether the person asked to stay signed in on this device.
    pub remember: bool,
    /// The session the browser had when it started the sign-in, which the
    /// new one replaces.
    pub replaces: Option<String>,
}

/// Which sessions a back-channel logout ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogoutTarget {
    provider: String,
    subject: Option<String>,
    session: Option<String>,
}

/// Who a session with `origin` is at its provider, whenever they signed in:
/// the fingerprints of the provider and of the subject. `None` for a session
/// that single sign-on did not open.
#[must_use]
pub fn identity(origin: &str) -> Option<String> {
    let mut parts = origin.strip_prefix("oidc:")?.split(':');
    let provider = parts.next()?;
    let subject = parts.nth(1)?;
    Some(format!("{provider}:{subject}"))
}

/// The parts of a session's origin after `oidc:<provider>:`:
/// `<role mapping>:<subject>:<signed in at>[f|s][:<session>]`, where the
/// mark is what the person proved at the provider just then.
struct OriginParts<'a> {
    /// The fingerprint of the role mapping, or of the person of the roster.
    mapping: &'a str,
    subject: &'a str,
    signed_in_at: u64,
    proved: Option<Confirm>,
    session: Option<&'a str>,
}

impl<'a> OriginParts<'a> {
    fn parse(rest: &'a str) -> Option<OriginParts<'a>> {
        let mut parts = rest.split(':');
        let mapping = parts.next()?;
        let subject = parts.next().filter(|subject| !subject.is_empty())?;
        let time = parts.next()?;
        let marked = |mark: char, proof| Some((time.strip_suffix(mark)?, Some(proof)));
        let (time, proved) = marked('f', Confirm::Authentication)
            .or_else(|| marked('s', Confirm::Session))
            .unwrap_or((time, None));
        let signed_in_at = time.parse().ok()?;
        let session = parts.next();
        if parts.next().is_some() {
            return None;
        }
        Some(OriginParts {
            mapping,
            subject,
            signed_in_at,
            proved,
            session,
        })
    }
}

impl LogoutTarget {
    /// Whether a session with `origin` is one of them.
    #[must_use]
    pub fn matches(&self, origin: &str) -> bool {
        let Some(parts) = origin
            .strip_prefix(&self.provider)
            .and_then(OriginParts::parse)
        else {
            return false;
        };
        let (subject, session) = (parts.subject, parts.session);
        self.subject
            .as_deref()
            .is_none_or(|wanted| wanted == subject)
            && self
                .session
                .as_deref()
                .is_none_or(|wanted| Some(wanted) == session)
    }
}

/// Why single sign-on failed.
#[derive(Debug, Clone, PartialEq)]
pub enum SsoError {
    /// The provider could not be reached, or answered something unreadable.
    Provider(ProviderError),
    /// The provider is not what the configuration says (its metadata names
    /// another issuer, an endpoint is not `https`, it does not take S256).
    Config(String),
    /// The answer does not belong to a sign-in this browser started:
    /// missing, unknown, used, expired or another browser's `state`.
    State(String),
    /// The provider said no (`error=…`), or named another issuer.
    Refused(String),
    /// A token did not pass the checks.
    Token(String),
    /// Signed in at the provider, but given no role here.
    NotAllowed(String),
    /// The address is a person's account here, and the provider does not say
    /// that it checked it.
    NotVerified(String),
    /// The address is a person's account here, and belongs to another
    /// account at the provider.
    AccountTaken(String),
    /// Asked to confirm who they are, somebody came back as another account.
    /// The session they had stays; `next` is the page they came from.
    OtherAccount {
        /// The local page.
        next: String,
    },
    /// The provider never says when somebody authenticated, so it cannot
    /// prove that they did just now.
    NoProof,
}

impl std::fmt::Display for SsoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SsoError::Provider(error) => write!(f, "the identity provider: {error}"),
            SsoError::Config(why) => write!(f, "single sign-on is misconfigured: {why}"),
            SsoError::State(why) => write!(f, "this sign-in cannot be completed: {why}"),
            SsoError::Refused(why) => write!(f, "the identity provider refused: {why}"),
            SsoError::Token(why) => write!(f, "the identity provider's token was refused: {why}"),
            SsoError::NotAllowed(why)
            | SsoError::NotVerified(why)
            | SsoError::AccountTaken(why) => write!(f, "{why}"),
            SsoError::OtherAccount { .. } => {
                f.write_str("the confirmation came from another account at the provider")
            }
            SsoError::NoProof => f.write_str(
                "the provider does not say when somebody authenticated (auth_time), so it cannot confirm a new authentication",
            ),
        }
    }
}

impl std::error::Error for SsoError {}

impl SsoError {
    /// The error in at most [`REASON_LIMIT`] characters, for the audit log
    /// and the server's log: a refused token may carry whatever its sender
    /// wrote, at any length.
    #[must_use]
    pub fn brief(&self) -> String {
        let text = self.to_string();
        if text.chars().count() <= REASON_LIMIT {
            return text;
        }
        let mut short: String = text.chars().take(REASON_LIMIT - 1).collect();
        short.push('…');
        short
    }
}

struct Pending {
    nonce: String,
    verifier: String,
    next: String,
    remember: bool,
    place: String,
    replaces: Option<String>,
    asked: Asked,
    started_at: u64,
}

/// What the provider is asked to do with a session that is open there.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    /// Whatever it usually does: most often, answer at once.
    Nothing,
    /// Let the person choose the account.
    Choose,
    /// Authenticate the person again, and say when.
    Authenticate,
    /// Let the person choose the account of this subject (its fingerprint)
    /// again.
    Confirm(String),
}

/// Refusals recorded in the current window, per place and in all.
#[derive(Default)]
pub(crate) struct Refusals {
    places: HashMap<String, (u64, u32)>,
    all: (u64, u32),
}

/// What to write to the audit log for a refusal.
pub(crate) enum Recording {
    /// The refusal itself.
    Refusal,
    /// That this place, or every place, reached its limit.
    Limit(String),
    /// Nothing: the limit was already reached and recorded.
    Nothing,
}

impl Refusals {
    pub(crate) fn admit(&mut self, place: &str, now: u64) -> Recording {
        self.places
            .retain(|_, (start, _)| now < *start + REFUSALS_WINDOW);
        let key = if self.places.contains_key(place) || self.places.len() < PLACES_KEPT {
            place
        } else {
            "many places"
        };
        let (_, count) = self.places.entry(key.to_string()).or_insert((now, 0));
        *count = count.saturating_add(1);
        let wanted = match *count {
            n if n <= REFUSALS_PER_PLACE => Recording::Refusal,
            n if n == REFUSALS_PER_PLACE + 1 => Recording::Limit(format!(
                "more than {REFUSALS_PER_PLACE} refusals in {REFUSALS_WINDOW} s from {key}: further ones in this window are refused without being recorded"
            )),
            _ => return Recording::Nothing,
        };
        if now >= self.all.0 + REFUSALS_WINDOW {
            self.all = (now, 0);
        }
        self.all.1 = self.all.1.saturating_add(1);
        match self.all.1 {
            n if n <= REFUSALS_IN_ALL => wanted,
            n if n == REFUSALS_IN_ALL + 1 => Recording::Limit(format!(
                "more than {REFUSALS_IN_ALL} refusals in {REFUSALS_WINDOW} s: further ones in this window are refused without being recorded"
            )),
            _ => Recording::Nothing,
        }
    }
}

/// `place` as the limits and the audit log name it.
pub(crate) fn place_name(place: &str) -> String {
    let place: String = place.chars().filter(|c| !c.is_control()).take(80).collect();
    if place.is_empty() {
        "an unknown place".to_string()
    } else {
        place
    }
}

#[derive(Default)]
struct Keys {
    set: Option<JwkSet>,
    fetched_at: u64,
    forced_at: Option<u64>,
    failed: Option<(SsoError, u64)>,
}

#[derive(Default)]
struct Metadata {
    fetched: Option<(ProviderMetadata, u64)>,
    failed: Option<(SsoError, u64)>,
}

impl Metadata {
    /// What a request at `now` gets without asking the provider: the
    /// metadata while it is fresh, or the last failure while it is recent.
    fn cached(&self, now: u64) -> Option<Result<ProviderMetadata, SsoError>> {
        if let Some((metadata, at)) = &self.fetched {
            if now < at + CACHE_FOR {
                return Some(Ok(metadata.clone()));
            }
        }
        match &self.failed {
            Some((error, at)) if now < at + RETRY_AFTER => Some(Err(error.clone())),
            _ => None,
        }
    }
}

/// The single sign-on use case: one provider, its cached metadata and keys,
/// and the sign-ins in progress (in memory: a restart cancels them).
pub struct Sso {
    config: SsoConfig,
    provider: Arc<dyn IdentityProvider>,
    audit: Arc<dyn AuditLog>,
    /// Which subject each name belongs to: a name is bound to the first
    /// subject that signs in with it.
    names: Arc<dyn StateStore>,
    /// Held while a name or an account is looked up and bound.
    naming: tokio::sync::Mutex<()>,
    /// The people of the roster, with their accounts (ADR 84).
    roster: Arc<RwLock<Roster>>,
    /// Whose each subject is: the records of the store, by the subject's
    /// fingerprint.
    bound: RwLock<HashMap<String, Bound>>,
    /// The fingerprint of the issuer and the client id.
    provider_id: String,
    /// `oidc:<fingerprint of issuer and client id>:`.
    prefix: String,
    /// The fingerprint of the role mapping and the name claim.
    mapping: String,
    metadata: Mutex<Metadata>,
    keys: Mutex<Keys>,
    /// Held while the provider is asked for its metadata or keys, so that
    /// requests arriving meanwhile wait for that one answer instead of each
    /// asking again.
    fetching: tokio::sync::Mutex<()>,
    pending: Mutex<HashMap<String, Pending>>,
    seen_logouts: Mutex<HashMap<String, u64>>,
    refusals: Mutex<Refusals>,
}

impl Sso {
    /// The button the provider prescribes, when it does.
    #[must_use]
    pub fn button(&self) -> Option<paapeos_core::identity::ProviderButton> {
        self.provider.button(&self.config.issuer)
    }

    /// Single sign-on with the provider `config` names, reached through
    /// `provider`, recording refusals in `audit` and which subject each name
    /// belongs to in `names`.
    #[must_use]
    pub fn new(
        config: SsoConfig,
        provider: Arc<dyn IdentityProvider>,
        audit: Arc<dyn AuditLog>,
        names: Arc<dyn StateStore>,
    ) -> Sso {
        let provider_id = fingerprint(&format!("{}\n{}", config.issuer, config.client_id));
        let prefix = format!("oidc:{provider_id}:");
        let mapping = config.policy_fingerprint();
        Sso {
            roster: Arc::default(),
            bound: RwLock::default(),
            mapping,
            config,
            provider,
            audit,
            names,
            naming: tokio::sync::Mutex::new(()),
            provider_id,
            prefix,
            metadata: Mutex::new(Metadata::default()),
            keys: Mutex::new(Keys::default()),
            fetching: tokio::sync::Mutex::new(()),
            pending: Mutex::new(HashMap::new()),
            seen_logouts: Mutex::new(HashMap::new()),
            refusals: Mutex::new(Refusals::default()),
        }
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> &SsoConfig {
        &self.config
    }

    /// Whether a session with `origin` was opened through this provider,
    /// with this client id, while roles and names were given as they are
    /// now. A session opened before the owner changed `operator_groups`,
    /// `viewer_groups`, the role claim or the name claim is not: its role
    /// came from a mapping that no longer holds.
    #[must_use]
    pub fn owns(&self, origin: &str) -> bool {
        self.parts(origin)
            .is_some_and(|parts| parts.mapping == self.mapping)
    }

    /// The parts of an `origin` of this provider and client id.
    fn parts<'o>(&self, origin: &'o str) -> Option<OriginParts<'o>> {
        OriginParts::parse(origin.strip_prefix(&self.prefix)?)
    }

    /// Whether a session with `origin` comes from a sign-in, at most
    /// [`FRESH_FOR`] seconds before `now`, in which the person authenticated
    /// at the provider again (an `auth_time` within the sign-in): proof
    /// enough to grant a role that may act, as typing a token is. A
    /// provider session that is still open does not make a sign-in fresh,
    /// unless the owner chose [`Confirm::Session`] and the person confirmed
    /// it ([`Sso::begin_confirm`]).
    #[must_use]
    pub fn fresh(&self, origin: &str, now: u64) -> bool {
        self.parts(origin).is_some_and(|parts| {
            let proof = match parts.proved {
                Some(Confirm::Authentication) => true,
                Some(Confirm::Session) => self.config.confirm == Confirm::Session,
                None => false,
            };
            proof && now < parts.signed_in_at.saturating_add(FRESH_FOR)
        })
    }

    /// Whether a session with `origin` may still be used at `now`, or why
    /// not: it must be [owned](Sso::owns), and the sign-in with the
    /// provider behind it, which read the person's groups, must be less than
    /// [`SsoConfig::reauthenticate_after`] old. That holds for the devices
    /// such a session approved too, which carry its origin: approving one
    /// never starts the time again.
    ///
    /// # Errors
    ///
    /// A sentence saying why the session has ended.
    pub fn still_trusted(&self, origin: &str, now: u64) -> Result<(), String> {
        let parts = self
            .parts(origin)
            .filter(|parts| parts.mapping == self.mapping)
            .ok_or("single sign-on uses another provider, gives roles or names differently now, or no longer knows this account as this person's")?;
        if now
            >= parts
                .signed_in_at
                .saturating_add(self.config.reauthenticate_after)
        {
            return Err(format!(
                "the sign-in with the provider behind it is more than {} hours old: sign in with the provider again, which reads the groups again",
                self.config.reauthenticate_after / 3600
            ));
        }
        Ok(())
    }

    /// The provider's metadata, fetched at most once an hour. A failure is
    /// answered again for [`RETRY_AFTER`] seconds without asking the
    /// provider, and requests that arrive while it is being asked wait for
    /// that one answer.
    ///
    /// # Errors
    ///
    /// [`SsoError::Provider`] when it cannot be fetched, and
    /// [`SsoError::Config`] when it names another issuer or an endpoint that
    /// is not `https` (unless the issuer itself is a local `http` address).
    pub async fn metadata(&self, now: u64) -> Result<ProviderMetadata, SsoError> {
        if let Some(cached) = lock(&self.metadata).cached(now) {
            return cached;
        }
        let _fetching = self.fetching.lock().await;
        if let Some(cached) = lock(&self.metadata).cached(now) {
            return cached;
        }
        let fetched = self.fetch_metadata().await;
        let mut metadata = lock(&self.metadata);
        match &fetched {
            Ok(fresh) => {
                metadata.fetched = Some((fresh.clone(), now));
                metadata.failed = None;
            }
            Err(error) => metadata.failed = Some((error.clone(), now)),
        }
        fetched
    }

    async fn fetch_metadata(&self) -> Result<ProviderMetadata, SsoError> {
        let metadata = self
            .provider
            .metadata(&self.config.issuer)
            .await
            .map_err(SsoError::Provider)?;
        if metadata.issuer != self.config.issuer {
            return Err(SsoError::Config(format!(
                "the provider at {} calls itself {:?}; the issuer must match exactly",
                self.config.issuer, metadata.issuer
            )));
        }
        let endpoints = [
            Some(&metadata.authorization_endpoint),
            Some(&metadata.token_endpoint),
            Some(&metadata.jwks_uri),
            metadata.userinfo_endpoint.as_ref(),
            metadata.end_session_endpoint.as_ref(),
        ];
        for endpoint in endpoints.into_iter().flatten() {
            if !secure(endpoint, &self.config.issuer) {
                return Err(SsoError::Config(format!(
                    "the provider's endpoint {endpoint:?} is not an https address"
                )));
            }
        }
        if let Some(methods) = &metadata.code_challenge_methods_supported {
            if !methods.iter().any(|method| method == "S256") {
                return Err(SsoError::Config(
                    "the provider does not accept PKCE with S256".to_string(),
                ));
            }
        }
        Ok(metadata)
    }

    /// Starts a sign-in that comes back to `next` (a local path the front
    /// end checked), remembered on this device when `remember`, for a
    /// browser at `place` (its address, as the front end tells it). Returns
    /// where to send the browser; the browser keeps `secrets.state`.
    ///
    /// When the browser already has a session, [`Sso::replacing`] names it:
    /// the answer comes back from another site, without the browser's
    /// `SameSite=Strict` session cookie, so it is remembered here.
    ///
    /// # Errors
    ///
    /// As [`Sso::metadata`].
    pub async fn begin(
        &self,
        secrets: &Secrets,
        next: String,
        remember: bool,
        place: &str,
        now: u64,
    ) -> Result<Started, SsoError> {
        self.start(secrets, next, remember, place, Asked::Nothing, now)
            .await
    }

    /// As [`Sso::begin`], and the provider lets the person choose the
    /// account, also when one is open there: after an account was refused,
    /// the same one would otherwise answer at once.
    ///
    /// # Errors
    ///
    /// As [`Sso::metadata`].
    pub async fn begin_choosing(
        &self,
        secrets: &Secrets,
        next: String,
        remember: bool,
        place: &str,
        now: u64,
    ) -> Result<Started, SsoError> {
        self.start(secrets, next, remember, place, Asked::Choose, now)
            .await
    }

    /// As [`Sso::begin_choosing`], for the holder of a session with `origin`
    /// to confirm that they are at the provider ([`Confirm::Session`]): the
    /// answer is refused when it is about another subject, or comes back
    /// more than [`FRESH_FOR`] seconds later. The session it opens is
    /// [fresh](Sso::fresh).
    ///
    /// # Errors
    ///
    /// As [`Sso::metadata`], and [`SsoError::State`] when `origin` is not of
    /// this provider.
    pub async fn begin_confirm(
        &self,
        secrets: &Secrets,
        next: String,
        remember: bool,
        place: &str,
        origin: &str,
        now: u64,
    ) -> Result<Started, SsoError> {
        let subject = self
            .parts(origin)
            .map(|parts| parts.subject.to_string())
            .ok_or_else(|| {
                SsoError::State("the session was not opened with this provider".into())
            })?;
        self.start(secrets, next, remember, place, Asked::Confirm(subject), now)
            .await
    }

    /// Whether the provider can say when somebody authenticated there: it
    /// lists `auth_time` among its claims, or does not list its claims.
    ///
    /// # Errors
    ///
    /// As [`Sso::metadata`].
    pub async fn says_when(&self, now: u64) -> Result<bool, SsoError> {
        Ok(self
            .metadata(now)
            .await?
            .claims_supported
            .is_none_or(|claims| claims.iter().any(|claim| claim == "auth_time")))
    }

    /// As [`Sso::begin`], and the person must authenticate at the provider
    /// again, even with a session open there (`prompt=login`,
    /// `max_age=0`): the answer is refused unless its `auth_time` falls
    /// within this sign-in. The session it opens is [fresh](Sso::fresh).
    ///
    /// # Errors
    ///
    /// As [`Sso::metadata`], and [`SsoError::NoProof`] when the provider
    /// [never says](Sso::says_when) when somebody authenticated: it is not
    /// asked for what it cannot answer.
    pub async fn begin_fresh(
        &self,
        secrets: &Secrets,
        next: String,
        remember: bool,
        place: &str,
        now: u64,
    ) -> Result<Started, SsoError> {
        if !self.says_when(now).await? {
            return Err(SsoError::NoProof);
        }
        self.start(secrets, next, remember, place, Asked::Authenticate, now)
            .await
    }

    async fn start(
        &self,
        secrets: &Secrets,
        next: String,
        remember: bool,
        place: &str,
        asked: Asked,
        now: u64,
    ) -> Result<Started, SsoError> {
        let metadata = self.metadata(now).await?;
        let challenge = jws::b64url(&Sha256::digest(secrets.verifier.as_bytes()));
        let mut scopes = vec!["openid".to_string()];
        for scope in &self.config.scopes {
            if !scopes.contains(scope) {
                scopes.push(scope.clone());
            }
        }
        let scope = scopes.join(" ");
        let mut query = vec![
            ("response_type", "code"),
            ("client_id", self.config.client_id.as_str()),
            ("redirect_uri", self.config.redirect_uri.as_str()),
            ("scope", scope.as_str()),
            ("state", secrets.state.as_str()),
            ("nonce", secrets.nonce.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ];
        match asked {
            Asked::Nothing => {}
            // OpenID Connect Core 3.1.2.1: authenticate again, and send
            // auth_time (required in the answer when max_age is asked).
            Asked::Authenticate => query.extend([("prompt", "login"), ("max_age", "0")]),
            Asked::Choose | Asked::Confirm(_) => query.push(("prompt", "select_account")),
        }
        let authorization_url = with_query(&metadata.authorization_endpoint, &query);
        let place = place_name(place);
        let mut pending = lock(&self.pending);
        pending.retain(|_, waiting| now < waiting.started_at + PENDING_FOR);
        // One place first, then everyone: the oldest goes.
        let oldest = |pending: &HashMap<String, Pending>, here: Option<&str>| {
            pending
                .iter()
                .filter(|(_, waiting)| here.is_none_or(|here| waiting.place == here))
                .min_by_key(|(_, waiting)| waiting.started_at)
                .map(|(key, _)| key.clone())
        };
        while pending
            .values()
            .filter(|waiting| waiting.place == place)
            .count()
            >= MAX_PENDING_PER_PLACE
        {
            match oldest(&pending, Some(&place)) {
                Some(key) => pending.remove(&key),
                None => break,
            };
        }
        while pending.len() >= MAX_PENDING {
            match oldest(&pending, None) {
                Some(key) => pending.remove(&key),
                None => break,
            };
        }
        pending.insert(
            fingerprint(&secrets.state),
            Pending {
                nonce: secrets.nonce.clone(),
                verifier: secrets.verifier.clone(),
                next,
                remember,
                place,
                replaces: None,
                asked,
                started_at: now,
            },
        );
        Ok(Started { authorization_url })
    }

    /// Notes that the sign-in started with `state` replaces the session
    /// `session` the browser had: it is ended once the new one is open.
    pub fn replacing(&self, state: &str, session: &str) {
        if let Some(pending) = lock(&self.pending).get_mut(&fingerprint(state)) {
            pending.replaces = Some(session.to_string());
        }
    }

    /// Completes the sign-in the provider's answer `callback` belongs to,
    /// brought by a browser at `place`. `browser_state` is the `state` the
    /// browser kept. A refusal is recorded in the audit log, within the
    /// limits on refusals ([`REFUSALS_PER_PLACE`], [`REFUSALS_IN_ALL`]).
    ///
    /// # Errors
    ///
    /// [`SsoError::State`] when the answer belongs to no sign-in this browser
    /// started (or it was already used, or is too old);
    /// [`SsoError::Refused`] when the provider said no or names another
    /// issuer; [`SsoError::Provider`] and [`SsoError::Config`] as
    /// [`Sso::metadata`]; [`SsoError::Token`] when a token fails a check;
    /// [`SsoError::NotAllowed`] when the person gets no role;
    /// [`SsoError::NotVerified`] and [`SsoError::AccountTaken`] when their
    /// address is a person's account and is not proven theirs;
    /// [`SsoError::OtherAccount`] when they confirmed as somebody else.
    pub async fn finish(
        &self,
        callback: &Callback,
        browser_state: Option<&str>,
        place: &str,
        now: u64,
    ) -> Result<SignedIn, SsoError> {
        let Some(state) = callback.state.as_deref().filter(|state| !state.is_empty()) else {
            return Err(self
                .refuse(
                    "unknown",
                    SsoError::State("the answer has no state".into()),
                    place,
                    now,
                )
                .await);
        };
        // The sign-in is used up whatever happens next.
        let pending = lock(&self.pending).remove(&fingerprint(state));
        let Some(pending) = pending else {
            return Err(self
                .refuse(
                    "unknown",
                    SsoError::State(
                        "it is unknown, was already used, or the server restarted".into(),
                    ),
                    place,
                    now,
                )
                .await);
        };
        let same_browser = browser_state.is_some_and(|kept| {
            use subtle_eq::ConstantTimeEq;
            kept.as_bytes().ct_eq(state.as_bytes())
        });
        if !same_browser {
            return Err(self
                .refuse(
                    "unknown",
                    SsoError::State("it was started in another browser".into()),
                    place,
                    now,
                )
                .await);
        }
        if now >= pending.started_at + PENDING_FOR {
            return Err(self
                .refuse(
                    "unknown",
                    SsoError::State("it took more than ten minutes".into()),
                    place,
                    now,
                )
                .await);
        }
        match self.complete(callback, &pending, place, now).await {
            Ok(signed_in) => Ok(signed_in),
            Err((who, error)) => Err(self.refuse(&who, error, place, now).await),
        }
    }

    async fn complete(
        &self,
        callback: &Callback,
        pending: &Pending,
        place: &str,
        now: u64,
    ) -> Result<SignedIn, (String, SsoError)> {
        let unknown = |error| ("unknown".to_string(), error);
        let metadata = self.metadata(now).await.map_err(unknown)?;
        // Mix-up: an answer must come from this provider.
        match &callback.iss {
            Some(iss) if iss != &self.config.issuer => {
                return Err(unknown(SsoError::Refused(format!(
                    "the answer comes from the issuer {iss:?}, not the configured one"
                ))))
            }
            None if metadata.authorization_response_iss_parameter_supported == Some(true) => {
                return Err(unknown(SsoError::Refused(
                    "the answer does not name its issuer, though the provider says it always does"
                        .into(),
                )))
            }
            _ => {}
        }
        if let Some(error) = &callback.error {
            return Err(unknown(SsoError::Refused(plain(error))));
        }
        let Some(code) = callback.code.as_deref().filter(|code| !code.is_empty()) else {
            return Err(unknown(SsoError::Refused("the answer has no code".into())));
        };
        let tokens = self
            .provider
            .exchange(&CodeExchange {
                token_endpoint: metadata.token_endpoint.clone(),
                code: code.to_string(),
                redirect_uri: self.config.redirect_uri.clone(),
                client_id: self.config.client_id.clone(),
                client_secret: self.config.client_secret.clone(),
                code_verifier: pending.verifier.clone(),
            })
            .await
            .map_err(|error| unknown(SsoError::Provider(error)))?;
        let Some(id_token) = tokens.id_token.as_deref() else {
            return Err(unknown(SsoError::Token(
                "the provider sent no ID token (is the openid scope allowed?)".into(),
            )));
        };
        let verified = self
            .verify(id_token, &metadata, now)
            .await
            .map_err(unknown)?;
        let subject = self
            .check_id_token(&verified.claims, &pending.nonce, now)
            .map_err(|why| unknown(SsoError::Token(why)))?;
        if let (Some(ClaimValue::Text(at_hash)), Some(access_token)) = (
            verified.claims.get("at_hash"),
            tokens.access_token.as_deref(),
        ) {
            if at_hash != &jws::left_half_hash(verified.alg, access_token) {
                return Err(unknown(SsoError::Token(
                    "at_hash does not match the access token".into(),
                )));
            }
        }
        let mut claims = verified.claims;
        let mut address = accounts::Address::of(&claims);
        if self.config.userinfo {
            if let (Some(endpoint), Some(access_token)) =
                (&metadata.userinfo_endpoint, tokens.access_token.as_deref())
            {
                let extra = self
                    .provider
                    .userinfo(endpoint, access_token)
                    .await
                    .map_err(|error| unknown(SsoError::Provider(error)))?;
                if extra.get("sub").and_then(ClaimValue::as_text) != Some(subject.as_str()) {
                    return Err(unknown(SsoError::Token(
                        "the userinfo answer is about another subject".into(),
                    )));
                }
                address = address.or_from(&extra);
                for (name, value) in extra {
                    // The signed token's claims win over the userinfo answer.
                    claims.entry(name).or_insert(value);
                }
            }
        }
        if let Asked::Confirm(expected) = &pending.asked {
            // Before anything else is decided about whoever this is: the
            // session they had stays as it was.
            if &fingerprint(&subject) != expected {
                return Err(unknown(SsoError::OtherAccount {
                    next: pending.next.clone(),
                }));
            }
            if now >= pending.started_at.saturating_add(FRESH_FOR) {
                return Err(unknown(SsoError::State(
                    "the confirmation took more than five minutes".into(),
                )));
            }
        }
        // Fresh: the person authenticated at the provider during this
        // sign-in, not earlier in a provider session that was still open.
        let authenticated_now = number(&claims, "auth_time").is_some_and(|at| {
            at.saturating_add(LEEWAY) >= pending.started_at && at <= now + LEEWAY
        });
        if pending.asked == Asked::Authenticate && !authenticated_now {
            return Err((
                self.name_for(&claims, &subject),
                SsoError::Token(
                    "the provider did not ask for the password again (auth_time is missing or older than this sign-in)"
                        .into(),
                ),
            ));
        }
        // Who it is: the person of the roster whose account it is (ADR 84),
        // else whoever the provider's groups say.
        let person = self.person_for(&subject, &address, place, now).await?;
        let of_roster = person.is_some();
        let (principal, mapping) = match person {
            Some(found) => found,
            None => (
                self.by_groups(&claims, &subject).await?,
                self.mapping.clone(),
            ),
        };
        let mark = if authenticated_now {
            "f"
        } else if matches!(pending.asked, Asked::Confirm(_)) {
            "s"
        } else {
            ""
        };
        let mut origin = format!(
            "{}{mapping}:{}:{now}{mark}",
            self.prefix,
            fingerprint(&subject),
        );
        if let Some(sid) = claims.get("sid").and_then(ClaimValue::as_text) {
            origin.push(':');
            origin.push_str(&fingerprint(sid));
        }
        Ok(SignedIn {
            principal,
            of_roster,
            origin,
            next: pending.next.clone(),
            remember: pending.remember,
            replaces: pending.replaces.clone(),
        })
    }

    /// Whoever the claims describe, with the role their groups give, or the
    /// refusal of somebody in none.
    async fn by_groups(
        &self,
        claims: &Claims,
        subject: &str,
    ) -> Result<Principal, (String, SsoError)> {
        let name = self.name_for(claims, subject);
        let Some(role) = self.config.roles.role(claims) else {
            // Never an address: this is written to the server's log too.
            let who = if name.contains('@') {
                "somebody"
            } else {
                &name
            };
            let why = format!(
                "{who} signed in at the provider, but no value of the claim {:?} is listed as an operator, viewer or member group, and their address is no person's account",
                self.config.roles.claim
            );
            return Err((name, SsoError::NotAllowed(why)));
        };
        let name = self
            .bind_name(name, subject)
            .await
            .map_err(|error| ("unknown".to_string(), error))?;
        Ok(Principal { name, role })
    }

    /// Records a sign-in of `who`, from `place`, refused at `now` for
    /// `error` (within the limits on refusals), and returns the error: for
    /// the checks this use case does, and for the front end's own (a name
    /// that is taken).
    pub async fn refuse(&self, who: &str, error: SsoError, place: &str, now: u64) -> SsoError {
        self.record(who, SIGN_IN_ACTION, &error, place, now).await;
        error
    }

    async fn record(&self, who: &str, action: &str, error: &SsoError, place: &str, now: u64) {
        let place = place_name(place);
        let reason = match lock(&self.refusals).admit(&place, now) {
            Recording::Refusal => error.brief(),
            Recording::Limit(reason) => reason,
            Recording::Nothing => return,
        };
        let event = AuditEvent {
            id: String::new(),
            via: None,
            reason: None,
            at: time::rfc3339(now),
            actor: who.chars().take(REASON_LIMIT).collect(),
            action: action.to_string(),
            target: format!("{} from {place}", self.config.issuer),
            outcome: AuditOutcome::Refused(reason),
            operation: None,
        };
        // A refusal changes nothing, so it goes ahead even unrecorded.
        let _ = self.audit.record(event).await;
    }

    /// Checks `token`'s signature with the provider's keys, fetching them
    /// again when the token names a key that is not known yet.
    async fn verify(
        &self,
        token: &str,
        metadata: &ProviderMetadata,
        now: u64,
    ) -> Result<Verified, SsoError> {
        let parsed = jws::parse(token).map_err(token_error)?;
        let set = self.key_set(metadata, now, false).await?;
        match parsed.verify(&set) {
            Err(JwsError::UnknownKey) if self.may_refresh(now) => {
                let set = self.key_set(metadata, now, true).await?;
                parsed.verify(&set).map_err(token_error)
            }
            other => other.map_err(token_error),
        }
    }

    fn may_refresh(&self, now: u64) -> bool {
        let mut keys = lock(&self.keys);
        let allowed = keys
            .forced_at
            .is_none_or(|at| now >= at + KEYS_REFRESH_EVERY);
        if allowed {
            keys.forced_at = Some(now);
        }
        allowed
    }

    /// The provider's keys: the cached set while it is fresh (unless
    /// `force`), the last failure while it is recent, else fetched, by one
    /// request at a time.
    async fn key_set(
        &self,
        metadata: &ProviderMetadata,
        now: u64,
        force: bool,
    ) -> Result<JwkSet, SsoError> {
        let cached = |keys: &Keys, since: Option<u64>| -> Option<Result<JwkSet, SsoError>> {
            if let Some(set) = &keys.set {
                let fresh = match since {
                    // Forced: only a set fetched while this request waited.
                    Some(since) => keys.fetched_at > since,
                    None => now < keys.fetched_at + CACHE_FOR,
                };
                if fresh {
                    return Some(Ok(set.clone()));
                }
            }
            match &keys.failed {
                Some((error, at)) if now < at + RETRY_AFTER => Some(Err(error.clone())),
                _ => None,
            }
        };
        let since = force.then(|| lock(&self.keys).fetched_at);
        if !force {
            if let Some(cached) = cached(&lock(&self.keys), None) {
                return cached;
            }
        }
        let _fetching = self.fetching.lock().await;
        if let Some(cached) = cached(&lock(&self.keys), since) {
            return cached;
        }
        let fetched = self
            .provider
            .keys(&metadata.jwks_uri)
            .await
            .map_err(SsoError::Provider);
        let mut keys = lock(&self.keys);
        match &fetched {
            Ok(set) => {
                keys.set = Some(set.clone());
                keys.fetched_at = now;
                keys.failed = None;
            }
            Err(error) => keys.failed = Some((error.clone(), now)),
        }
        fetched
    }

    /// Checks the claims every token from the provider must have right:
    /// issuer, audience and authorized party.
    fn check_common(&self, claims: &Claims) -> Result<(), String> {
        match claims.get("iss").and_then(ClaimValue::as_text) {
            Some(iss) if iss == self.config.issuer => {}
            Some(iss) => return Err(format!("it was issued by {iss:?}")),
            None => return Err("it names no issuer".into()),
        }
        let client = self.config.client_id.as_str();
        let audiences: Vec<&str> = match claims.get("aud") {
            Some(ClaimValue::Text(aud)) => vec![aud.as_str()],
            Some(ClaimValue::List(list)) => list.iter().filter_map(ClaimValue::as_text).collect(),
            _ => Vec::new(),
        };
        if !audiences.contains(&client) {
            return Err("it is meant for another client (aud)".into());
        }
        match claims.get("azp").and_then(ClaimValue::as_text) {
            Some(azp) if azp != client => {
                return Err("it was obtained by another client (azp)".into())
            }
            None if audiences.len() > 1 => {
                return Err("it has several audiences and no authorized party (azp)".into())
            }
            _ => {}
        }
        Ok(())
    }

    /// Checks an ID token's claims at `now`; returns its subject.
    fn check_id_token(&self, claims: &Claims, nonce: &str, now: u64) -> Result<String, String> {
        self.check_common(claims)?;
        let exp = number(claims, "exp").ok_or("it has no expiry (exp)")?;
        if now >= exp.saturating_add(LEEWAY) {
            return Err("it has expired".into());
        }
        let iat = number(claims, "iat").ok_or("it has no issue time (iat)")?;
        if iat > now + LEEWAY {
            return Err("it was issued in the future".into());
        }
        not_before(claims, now)?;
        match claims.get("nonce").and_then(ClaimValue::as_text) {
            Some(sent) if sent == nonce => {}
            Some(_) => return Err("its nonce belongs to another sign-in".into()),
            None => return Err("it has no nonce".into()),
        }
        subject(claims)
    }

    /// `name`, if it belongs to `subject`: the first subject that signs in
    /// with a name keeps it. Another subject with the same name (a provider
    /// that lets people change their username, a name freed and taken
    /// again, two upstream directories with the same user) gets
    /// `sso-` and a fingerprint of its subject instead, so it never shares
    /// sessions, notifications or limits with the first.
    ///
    /// OpenID Connect Core 5.1 says a relying party must not rely on
    /// `preferred_username` being unique; the subject is.
    async fn bind_name(&self, name: String, subject: &str) -> Result<String, SsoError> {
        let fallback = fallback_name(subject);
        if name == fallback {
            return Ok(name);
        }
        let owner = fingerprint(subject);
        let key = format!("sso/names/{}/{name}", self.provider_id);
        let _naming = self.naming.lock().await;
        let program = format!("{}{name}", crate::credentials::NAME_PREFIX);
        if self
            .names
            .get(&program)
            .await
            .map_err(SsoError::Provider)?
            .is_some()
        {
            // A program's credential has this name (ADR 22): the person
            // gets a name of their own, never the program's actor.
            return Ok(fallback);
        }
        match self.names.get(&key).await.map_err(SsoError::Provider)? {
            None => {
                self.names
                    .put(&key, owner.into_bytes())
                    .await
                    .map_err(SsoError::Provider)?;
                Ok(name)
            }
            Some(bound) if bound == owner.as_bytes() => Ok(name),
            Some(_) => Ok(fallback),
        }
    }

    /// The name of the person in `claims`: the configured claim when it is
    /// a plain name (letters, digits, `- _ . @`, at most 64, not starting
    /// with `sso-`), else `sso-` and a fingerprint of the subject.
    fn name_for(&self, claims: &Claims, subject: &str) -> String {
        let named = claim_texts(claims, &self.config.name_claim)
            .first()
            .map(|name| (*name).to_string())
            .unwrap_or_else(|| subject.to_string());
        let plain = !named.is_empty()
            && named.len() <= 64
            && !named.to_ascii_lowercase().starts_with("sso-")
            && named
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'));
        if plain {
            named
        } else {
            fallback_name(subject)
        }
    }

    /// Reads a back-channel logout token posted from `place` at `now`, and
    /// says which sessions it ends. A refused token is recorded, within the
    /// limits on refusals.
    ///
    /// # Errors
    ///
    /// [`SsoError::Token`] when the token fails a check (signature, issuer,
    /// audience, age, the logout event, a nonce, no subject or session, a
    /// `jti` seen before), and [`SsoError::Provider`] or
    /// [`SsoError::Config`] when the provider's keys cannot be read.
    pub async fn logout_target(
        &self,
        token: &str,
        place: &str,
        now: u64,
    ) -> Result<LogoutTarget, SsoError> {
        match self.read_logout(token, now).await {
            Ok(target) => Ok(target),
            Err(error) => {
                self.record("provider", LOGOUT_ACTION, &error, place, now)
                    .await;
                Err(error)
            }
        }
    }

    async fn read_logout(&self, token: &str, now: u64) -> Result<LogoutTarget, SsoError> {
        let metadata = self.metadata(now).await?;
        let verified = self.verify(token, &metadata, now).await?;
        if let Some(typ) = &verified.typ {
            let typ = typ.to_ascii_lowercase();
            if typ != "logout+jwt" && typ != "application/logout+jwt" {
                return Err(SsoError::Token(format!("its type is {typ:?}")));
            }
        }
        let claims = &verified.claims;
        self.check_common(claims).map_err(SsoError::Token)?;
        let iat = number(claims, "iat").ok_or(SsoError::Token("it has no issue time".into()))?;
        if iat > now + LEEWAY || now > iat + PENDING_FOR {
            return Err(SsoError::Token("it is too old or from the future".into()));
        }
        if number(claims, "exp").is_some_and(|exp| now >= exp.saturating_add(LEEWAY)) {
            return Err(SsoError::Token("it has expired".into()));
        }
        not_before(claims, now).map_err(SsoError::Token)?;
        let is_logout = matches!(
            claims.get("events"),
            Some(ClaimValue::Map(events)) if matches!(events.get(BACKCHANNEL_EVENT), Some(ClaimValue::Map(_)))
        );
        if !is_logout {
            return Err(SsoError::Token("it is not a logout token".into()));
        }
        if claims.contains_key("nonce") {
            return Err(SsoError::Token("a logout token has no nonce".into()));
        }
        let subject = claims.get("sub").and_then(ClaimValue::as_text);
        let session = claims.get("sid").and_then(ClaimValue::as_text);
        if subject.is_none() && session.is_none() {
            return Err(SsoError::Token(
                "it names neither a subject nor a session".into(),
            ));
        }
        let jti = claims
            .get("jti")
            .and_then(ClaimValue::as_text)
            .ok_or(SsoError::Token("it has no jti".into()))?;
        {
            let mut seen = lock(&self.seen_logouts);
            seen.retain(|_, until| now < *until);
            let key = fingerprint(jti);
            if seen.contains_key(&key) {
                return Err(SsoError::Token("it was already used (jti)".into()));
            }
            seen.insert(key, iat + PENDING_FOR + LEEWAY);
        }
        Ok(LogoutTarget {
            provider: self.prefix.clone(),
            subject: subject.map(fingerprint),
            session: session.map(fingerprint),
        })
    }

    /// Where to send a browser to sign out at the provider too, when the
    /// configuration asks for it and the provider offers it.
    pub async fn end_session_url(&self, now: u64) -> Option<String> {
        if !self.config.logout {
            return None;
        }
        let metadata = self.metadata(now).await.ok()?;
        let endpoint = metadata.end_session_endpoint?;
        Some(with_query(
            &endpoint,
            &[
                ("client_id", &self.config.client_id),
                (
                    "post_logout_redirect_uri",
                    &self.config.post_logout_redirect_uri,
                ),
            ],
        ))
    }
}

/// A tiny constant-time comparison, so the app crate needs no other crate
/// for it.
mod subtle_eq {
    pub(super) trait ConstantTimeEq {
        fn ct_eq(&self, other: &Self) -> bool;
    }

    impl ConstantTimeEq for [u8] {
        fn ct_eq(&self, other: &[u8]) -> bool {
            if self.len() != other.len() {
                return false;
            }
            let mut diff = 0u8;
            for (a, b) in self.iter().zip(other) {
                diff |= a ^ b;
            }
            std::hint::black_box(diff) == 0
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn token_error(error: JwsError) -> SsoError {
    SsoError::Token(error.to_string())
}

/// The first 16 hexadecimal digits of the SHA-256 of `text`.
fn fingerprint(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The name of a subject whose own name cannot be used: `sso-` and 12
/// hexadecimal digits of its fingerprint. No claimed name starts with
/// `sso-`, so nobody can take another person's.
fn fallback_name(subject: &str) -> String {
    format!("sso-{}", &fingerprint(subject)[..12])
}

/// A whole number of seconds a claim holds.
fn number(claims: &Claims, name: &str) -> Option<u64> {
    let value = claims.get(name)?.as_number()?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let whole = value as u64;
    (value.is_finite() && value >= 0.0).then_some(whole)
}

/// Refuses a token not valid yet at `now`: `nbf` (RFC 7519, 4.1.5), when
/// present, must not be more than [`LEEWAY`] ahead. An `nbf` that is not a
/// number is refused too.
fn not_before(claims: &Claims, now: u64) -> Result<(), String> {
    match claims.get("nbf") {
        None => Ok(()),
        Some(_) => match number(claims, "nbf") {
            Some(nbf) if nbf <= now + LEEWAY => Ok(()),
            Some(_) => Err("it is not valid yet (nbf)".into()),
            None => Err("its nbf is not a time".into()),
        },
    }
}

fn subject(claims: &Claims) -> Result<String, String> {
    match claims.get("sub").and_then(ClaimValue::as_text) {
        Some(sub) if !sub.is_empty() && sub.len() <= 255 => Ok(sub.to_string()),
        _ => Err("it has no valid subject (sub)".into()),
    }
}

/// The strings a claim holds: itself, or the strings of its list. `path`
/// is a claim name, or a dotted path into nested objects.
fn claim_texts<'a>(claims: &'a Claims, path: &str) -> Vec<&'a str> {
    let value = claims.get(path).or_else(|| {
        let mut parts = path.split('.');
        let mut value = claims.get(parts.next()?)?;
        for part in parts {
            match value {
                ClaimValue::Map(map) => value = map.get(part)?,
                _ => return None,
            }
        }
        Some(value)
    });
    match value {
        Some(ClaimValue::Text(text)) => vec![text.as_str()],
        Some(ClaimValue::List(list)) => list.iter().filter_map(ClaimValue::as_text).collect(),
        _ => Vec::new(),
    }
}

/// Whether `endpoint` may be used with the provider `issuer`: `https`, or
/// `http` on this machine when the issuer itself is a local `http` address.
/// The code, the PKCE verifier and the client secret never cross the
/// network in clear text.
fn secure(endpoint: &str, issuer: &str) -> bool {
    endpoint.starts_with("https://")
        || (local_http(issuer).is_some() && local_http(endpoint).is_some())
}

/// The host of a plain `http` address on this machine (`localhost`,
/// `127.0.0.1`, `[::1]`); `None` for any other address.
fn local_http(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("http://")?;
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    if authority.contains('@') {
        return None;
    }
    let host = if authority.starts_with('[') {
        let end = authority.find(']')?;
        let after = &authority[end + 1..];
        if !after.is_empty() && !after.starts_with(':') {
            return None;
        }
        &authority[..=end]
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    ["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .any(|local| host.eq_ignore_ascii_case(local))
        .then_some(host)
}

/// The provider's error code, kept to plain characters and 100 of them.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
        .take(100)
        .collect()
}

/// `base` with `pairs` added to its query, percent-encoded.
fn with_query(base: &str, pairs: &[(&str, &str)]) -> String {
    let mut url = base.to_string();
    let mut separator = if base.contains('?') { '&' } else { '?' };
    for (name, value) in pairs {
        url.push(separator);
        url.push_str(&encode(name));
        url.push('=');
        url.push_str(&encode(value));
        separator = '&';
    }
    url
}

/// Percent-encodes everything but the unreserved characters (RFC 3986).
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
