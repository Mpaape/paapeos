//! Who is calling: API tokens, sign-in sessions and the access policy.
//!
//! - **API tokens** are random strings an owner creates with `paaped token
//!   new`. The configuration holds only their SHA-256 hash (or the path of a
//!   file with the token, for a Kubernetes Secret), each with a name and a
//!   [`Role`]. Clients send them as `Authorization: Bearer <token>`.
//! - **Sessions** are for people with a browser: the sign-in form exchanges
//!   a token for an `HttpOnly`, `Secure`, `SameSite=Strict` cookie holding
//!   the session's id and a random secret, `<id>.<secret>`. Only the
//!   secret's digest is kept, by the sessions use case
//!   ([`paapeos_app::sessions`]) in paapeOS's own store, so sessions survive
//!   a restart when `[state] path` is set. A person may ask to stay signed
//!   in on a device ("remember this device"): the session then renews
//!   itself as it is used. The secret is replaced as the session is used,
//!   and every form that changes something carries the session's CSRF
//!   token. See ADR 12.
//! - **Signing in from another device** ([`paapeos_app::device_login`]): a
//!   new device asks for a code, a person approves it from a device that is
//!   signed in, and the new device collects a remembered browser session,
//!   or, for a program such as the command line, a credential of its own
//!   (`paapeos_device_<id>_<secret>`), sent as a bearer token and listed
//!   and revoked like any session.
//! - **The policy** (`[auth] mode`): in `open` mode anyone may read, as
//!   before; in `token` mode reading needs a token or a session too. Actions
//!   always need a signed-in caller, and an operator (see ADR 4).
//! - **Machines of the pool** (ADR 10) send their own credential as a bearer
//!   token. It is not configured here: it comes from joining the pool, and
//!   gives the role `machine`, which reaches only the pool's routes about
//!   that machine. It never opens a browser session, and no
//!   `[[auth.tokens]]` entry may have that role.
//!
//! A session lasts only while the token it was opened with is still in the
//! configuration with the same role: removing or replacing a token, or
//! changing its role, ends its sessions at their next request.
//!
//! Tokens, session secrets and CSRF tokens are compared in constant time.

mod second_factor;

pub(crate) use second_factor::CodeError;

use paapeos_app::approvals::{Approvals, Given};
use paapeos_app::credentials::{CredentialError, Credentials, Issue};
use paapeos_app::device_login::{
    self, AdmissionNotice, Admitted, Answer, Approver, Asking, Decision, DeviceAdmission,
    DeviceError, DeviceLogins, DeviceRequest, InvitationWaiting, InvitedPerson, NewInvitation,
    Poll, Redeemer, Redeeming, Waiting, Whom,
};
use paapeos_app::forward_auth::Passes;
use paapeos_app::openid::OpenId;
use paapeos_app::passwords::{
    Checked as CheckedPassword, Chosen, Holder, PasswordError, Passwords,
};
use paapeos_app::second_factor::SecondFactors;
use paapeos_app::sessions::{
    Checked, FirstDay, NewSession, Policy, Renewal, SessionError, Sessions, SignedOut, Unlocked,
    FIRST_DAY,
};
use paapeos_app::sso::{Confirm, LogoutTarget, SignedIn, Sso, FRESH_FOR};
use paapeos_core::access::Subject;
use paapeos_core::credentials::{
    split_token, ActorKind, CredentialRecord, IssuedCredential, NewCredential, CREDENTIAL_PREFIX,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::people::{Asker, Own, OwnGrant};
use paapeos_core::pool::MachineId;
use paapeos_core::ports::{AuditLog, SessionStore, StateStore};
use paapeos_core::roster::{Person, Roster, PERSON_ORIGIN};
use paapeos_core::session::{
    same_secret, Approval, DeviceCredential, SecretDigest, SessionKind, SessionRecord,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

/// What the origin of a session opened through single sign-on starts with.
const SSO_ORIGIN: &str = "oidc:";
/// What the origin of a session opened with an API token starts with.
const TOKEN_ORIGIN: &str = "token:";
/// The cookie that holds a sign-in session. The `__Host-` prefix makes
/// browsers refuse it unless this very host set it (`Secure`, `Path=/`, no
/// `Domain`): another application under the same parent domain, the usual
/// shape of a homelab, cannot plant one of its own.
pub(crate) const SESSION_COOKIE: &str = "__Host-paapeos_session";
/// The session cookie's name up to 0.14, still read so that nobody is
/// signed out by the upgrade; it is taken off as soon as a new one is set.
pub(crate) const OLD_SESSION_COOKIE: &str = "paapeos_session";
/// The cookie that holds a browser's device code while it waits for
/// approval. With the prefix for the same reason: a planted one would show
/// the planter's code, and hand the approval to whoever planted it.
pub(crate) const DEVICE_LOGIN_COOKIE: &str = "__Host-paapeos_device_login";
/// The cookie of a browser whose name and password were right and that is
/// asked for a code (ADR 90). It opens nothing: it names that sign-in alone.
pub(crate) const CODE_COOKIE: &str = "__Host-paapeos_code";
/// The page of a browser that waits for approval.
pub(crate) const DEVICE_LOGIN_PATH: &str = "/login/device";
/// Seconds the waiting cookie outlives its code, for the page to say that
/// the code expired instead of starting again without a word.
const DEVICE_LOGIN_GRACE: u64 = 15 * 60;

/// How many events of the audit log are read, once, to find an administrator
/// who came before that was noted.
const AUDIT_READ: usize = 100_000;

/// For how long after signing in a user may choose another password without
/// typing the one they have: long enough for who forgot it and came in some
/// other way.
pub(crate) const PASSWORD_FRESH: u64 = 15 * 60;

/// The state store's note that an administrator has signed in once: the
/// server is set up from then on.
const ENTERED_KEY: &str = "auth/administrator-entered";

/// What a program's credential starts with, so secret scanners and the
/// server tell it from an API token.
pub const DEVICE_CREDENTIAL_PREFIX: &str = "paapeos_device_";
/// What every token `paaped token new` creates starts with, so secret
/// scanners can recognise one.
pub const TOKEN_PREFIX: &str = "paapeos_";
/// The shortest token accepted from a token file.
const MIN_TOKEN_LEN: usize = 24;
/// The longest a remembered device may stay signed in, in days. Browsers
/// cap a cookie's lifetime at 400 days.
pub const MAX_REMEMBER_DAYS: u64 = 400;
/// The longest a session that is not remembered may last, in hours.
pub const MAX_SESSION_HOURS: u64 = 24 * MAX_REMEMBER_DAYS;

/// Who may read without signing in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    /// Anyone who reaches the server reads every page, the JSON API, the
    /// context for agents and the MCP tools. Actions still need an operator
    /// token. The default, so existing installations keep working.
    #[default]
    Open,
    /// Everything but the liveness probe, the stylesheet and the sign-in
    /// page needs a token or a session.
    Token,
    /// As `token`, and people also sign in with an OpenID Connect provider
    /// (`[auth.oidc]`, ADR 17). API tokens keep working for machines,
    /// agents and the owner.
    Oidc,
}

impl AuthMode {
    /// `open` or `token`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            AuthMode::Open => "open",
            AuthMode::Token => "token",
            AuthMode::Oidc => "oidc",
        }
    }
}

/// The `[auth]` section of the configuration file.
///
/// ```toml
/// [auth]
/// mode = "token"
/// session_hours = 12
/// remember_idle_days = 30
/// remember_max_days = 90
///
/// [[auth.tokens]]
/// name = "phone"
/// role = "operator"
/// sha256 = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
///
/// [[auth.tokens]]
/// name = "agent"
/// role = "viewer"
/// token_file = "/run/secrets/paapeos/agent-token"
/// ```
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AuthSettings {
    /// Who may read without signing in.
    pub mode: AuthMode,
    /// How long a browser session lasts when the device is not remembered,
    /// in hours, from sign-in.
    pub session_hours: u64,
    /// How long a remembered device stays signed in without being used, in
    /// days.
    pub remember_idle_days: u64,
    /// The longest a remembered device stays signed in, used or not, in
    /// days. At least `remember_idle_days`, at most 400.
    pub remember_max_days: u64,
    /// The API tokens.
    pub tokens: Vec<TokenEntry>,
    /// Single sign-on with an OpenID Connect provider; only with
    /// `mode = "oidc"`.
    pub oidc: Option<crate::sso::OidcSettings>,
}

impl Default for AuthSettings {
    fn default() -> Self {
        AuthSettings {
            mode: AuthMode::Open,
            session_hours: 12,
            remember_idle_days: 30,
            remember_max_days: 90,
            tokens: Vec::new(),
            oidc: None,
        }
    }
}

impl AuthSettings {
    /// How long sessions last, as the sessions use case takes it.
    ///
    /// # Errors
    ///
    /// A sentence naming the key when a duration is out of its range:
    /// `session_hours` from 1 to 9600, `remember_idle_days` from 1 to
    /// `remember_max_days`, and `remember_max_days` up to 400.
    pub fn policy(&self) -> Result<Policy, String> {
        if !(1..=MAX_SESSION_HOURS).contains(&self.session_hours) {
            return Err(format!(
                "auth.session_hours must be from 1 to {MAX_SESSION_HOURS}"
            ));
        }
        if !(1..=MAX_REMEMBER_DAYS).contains(&self.remember_max_days) {
            return Err(format!(
                "auth.remember_max_days must be from 1 to {MAX_REMEMBER_DAYS} (browsers keep a cookie 400 days at most)"
            ));
        }
        if !(1..=self.remember_max_days).contains(&self.remember_idle_days) {
            return Err("auth.remember_idle_days must be from 1 to remember_max_days".to_string());
        }
        Ok(Policy {
            short: Duration::from_secs(self.session_hours * 3600),
            idle: Duration::from_secs(self.remember_idle_days * 86_400),
            max: Duration::from_secs(self.remember_max_days * 86_400),
        })
    }
}

/// One `[[auth.tokens]]` entry. Exactly one of `sha256` and `token_file`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenEntry {
    /// Who holds the token; what the audit log records. Letters, digits,
    /// `-`, `_` and `.`.
    pub name: String,
    /// What the holder may do.
    pub role: Role,
    /// The SHA-256 of the token, as 64 hexadecimal digits.
    pub sha256: Option<String>,
    /// A file whose content is the token itself, read once at start.
    pub token_file: Option<PathBuf>,
}

/// How the caller proved who they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// Nothing: an anonymous caller.
    Nothing,
    /// An `Authorization: Bearer` token.
    Token,
    /// A session cookie.
    Session,
}

/// A browser session opened with the identity provider, as the approval
/// page needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProviderSession {
    /// It may grant a role that may act: the person proved at the provider
    /// that it is them, within the last five minutes.
    pub fresh: bool,
    /// It is remembered on this device.
    pub remember: bool,
    /// How they prove it there; `None` when the provider cannot confirm it.
    pub proof: Option<Confirm>,
    /// Whether a token of the file is theirs, which proves it too.
    pub token: bool,
}

/// What the holder of a personal API token asks for a device they approve.
pub(crate) struct Asked<'a> {
    /// The role; the lesser of theirs and viewer when absent.
    pub role: Option<Role>,
    /// Whether a browser stays signed in.
    pub remember: bool,
    /// A program's name.
    pub name: Option<&'a str>,
    /// What a program reads of their own things (ADR 52).
    pub reads: Vec<Own>,
}

/// Why a device let in for someone else is granted nothing to read.
pub(crate) const NOT_ANOTHERS: &str =
    "only your own program is granted what you own, never a device let in for someone else";

/// Whom an approved device is for: a program's own name, or the person it
/// is let in for when that is not the approver (ADR 22, 43).
#[derive(Clone, Copy, Default)]
pub(crate) struct Named<'a> {
    /// The program's name: it acts as `<approver>/<name>`.
    pub program: Option<&'a str>,
    /// The person it is let in for, with their role.
    pub person: Option<&'a str>,
    /// Whether this approval created that person.
    pub made: bool,
    /// The private admission notice, when admitting for a person.
    pub notice: Option<&'a AdmissionNotice<'a>>,
}

/// The caller of one request, as the `identify` middleware found it.
#[derive(Debug, Clone)]
pub struct Caller {
    /// Who, when known.
    pub principal: Option<Principal>,
    /// How they proved it.
    pub via: Via,
    /// The session's CSRF token, for forms.
    pub csrf: Option<String>,
    /// The id of the caller's session, when they came with one: a browser's
    /// cookie or a program's credential.
    pub session: Option<String>,
    /// The server's mode.
    pub mode: AuthMode,
    /// The machine of the pool the caller is, when it sent a machine
    /// credential; its principal then has the role `machine`.
    pub machine: Option<MachineId>,
    /// What kind of caller it is, when known: a person, or the kind of
    /// program its credential was issued for (ADR 22).
    pub kind: Option<ActorKind>,
    /// The person a program acts for: who approved it, or who issued its
    /// credential. What it reaches of a service with a rule is what they
    /// are granted (ADR 49). `None` for a person, who acts for themselves.
    pub owner: Option<String>,
    /// What an issued credential was granted of its issuer's own things
    /// (ADR 31).
    pub grant: Option<OwnGrant>,
    /// The roster identity generation of the person, or of a program grant's
    /// target person, whose state this caller reads (ADR 44).
    pub generation: u64,
    /// The first day of the caller's device, while it lasts: what it may not
    /// do yet (ADR 86).
    pub first_day: Option<FirstDay>,
    /// Whether all that is known of the caller is the cookie of a session
    /// whose holder did not prove who they are in the last five minutes, or
    /// the credential of a program that such a cookie let in.
    pub cookie_alone: bool,
}

impl Caller {
    /// Nobody: no principal, no session, in `mode`.
    #[must_use]
    pub fn nobody(mode: AuthMode) -> Caller {
        Caller {
            principal: None,
            via: Via::Nothing,
            csrf: None,
            session: None,
            mode,
            machine: None,
            kind: None,
            owner: None,
            grant: None,
            generation: 0,
            first_day: None,
            cookie_alone: false,
        }
    }

    /// Whether this caller may read the modules: a viewer or an operator,
    /// or anyone anonymous in open mode. A machine of the pool never.
    #[must_use]
    pub fn may_read(&self) -> bool {
        match &self.principal {
            Some(principal) => principal.role.may_read(),
            None => self.mode == AuthMode::Open,
        }
    }

    /// Whether a member signed in: a person who sees only what is shown to
    /// members (ADR 22).
    #[must_use]
    pub fn is_member(&self) -> bool {
        self.principal
            .as_ref()
            .is_some_and(|principal| principal.role.for_people() && !principal.role.may_read())
    }

    /// Whether a person signed in: a token or a session of a member, a
    /// viewer or an operator, not a machine.
    #[must_use]
    pub fn is_person(&self) -> bool {
        self.principal
            .as_ref()
            .is_some_and(|principal| principal.role.for_people())
    }

    /// The person behind a request and the session it came with: of their
    /// browser, or of an application on a device of their own (ADR 44). A
    /// program that acts for somebody has none.
    pub(crate) fn person_in_session(&self) -> Option<(&Principal, &str)> {
        let person = self.principal.as_ref().filter(|_| self.is_person())?;
        let own = self.via == Via::Session || self.kind == Some(ActorKind::Person);
        Some((person, self.session.as_deref().filter(|_| own)?))
    }

    /// Whether a form that sent `csrf` is the caller's own. No page of another
    /// site has a browser add the credential of an application, as it does a
    /// cookie: that one needs nothing more.
    pub(crate) fn sent_the_form(&self, csrf: &str) -> bool {
        self.via == Via::Token || self.csrf_matches(csrf)
    }

    /// Who asks, for the use cases that decide whose own things a caller
    /// reads (ADR 31). A caller of no known kind is never a person.
    #[must_use]
    pub fn asker(&self) -> Asker {
        Asker {
            principal: self.principal.clone(),
            kind: self.kind,
            grant: self.grant.clone(),
            generation: self.generation,
        }
    }

    /// Who asks, for the rules of `[access]` (ADR 49); `None` for a caller
    /// who only reaches what is public, or a machine's own routes.
    #[must_use]
    pub fn subject(&self) -> Option<Subject<'_>> {
        if self.machine.is_some() {
            return None;
        }
        match &self.principal {
            None => (self.mode == AuthMode::Open).then(Subject::nobody),
            Some(principal) => Some(match self.kind {
                Some(ActorKind::Person) => Subject::person(principal),
                kind => Subject::program(
                    principal,
                    kind.unwrap_or(ActorKind::Unknown),
                    self.owner.as_deref(),
                ),
            }),
        }
    }

    /// The caller's generation-scoped notification owner, when a person.
    #[must_use]
    pub fn state_key(&self) -> Option<String> {
        self.principal
            .as_ref()
            .filter(|_| self.is_person())
            .map(|who| paapeos_core::roster::state_key(&who.name, self.generation))
    }

    /// Whether `sent` is this session's CSRF token.
    #[must_use]
    pub fn csrf_matches(&self, sent: &str) -> bool {
        self.csrf
            .as_deref()
            .is_some_and(|csrf| same_secret(csrf.as_bytes(), sent.as_bytes()))
    }
}

/// A configured token: the hash of the token, who holds it, and the
/// fingerprint sessions opened with it carry.
#[derive(Debug, Clone)]
struct Token {
    hash: [u8; 32],
    principal: Principal,
    origin: String,
}

/// A session found from its cookie, for one request.
#[derive(Debug, Clone)]
pub(crate) struct Resumed {
    /// Who, with the role the configuration gives them now.
    pub(crate) principal: Principal,
    /// The session's id.
    pub(crate) id: String,
    /// The session's CSRF token.
    pub(crate) csrf: String,
    /// What holds the session.
    pub(crate) kind: SessionKind,
    /// Whether the device is remembered: its cookie then outlives the
    /// browser.
    pub(crate) remember: bool,
    /// Whether it was let in for a person (ADR 44): a program holding it
    /// is that person's own device, not a program acting for them.
    pub(crate) for_person: bool,
    /// Whether its cookie is all that says who it is
    /// ([`Caller::cookie_alone`]).
    pub(crate) cookie_alone: bool,
    /// What a program approved from another device reads of its
    /// approver's own things (ADR 52).
    pub(crate) grant: Option<OwnGrant>,
    /// The first day of the device that holds it, while it lasts (ADR 86).
    pub(crate) first_day: Option<FirstDay>,
    /// The digest of the secret the request presented.
    presented: SecretDigest,
}

/// A cookie to send: its value, how many seconds the session lasts, and
/// whether the browser keeps the cookie once it is closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionCookie {
    pub(crate) value: String,
    pub(crate) max_age: u64,
    /// Whether the device is remembered. When it is not, the cookie has no
    /// `Max-Age` and goes when the browser closes; the server still ends
    /// the session after `max_age`.
    pub(crate) persistent: bool,
}

impl SessionCookie {
    /// The `Set-Cookie` header value.
    pub(crate) fn header(&self) -> String {
        let lifetime = if self.persistent {
            format!("Max-Age={}; ", self.max_age)
        } else {
            String::new()
        };
        format!(
            "{SESSION_COOKIE}={}; Path=/; {lifetime}HttpOnly; Secure; SameSite=Strict",
            self.value
        )
    }

    /// The `Set-Cookie` header value that removes the session cookie.
    pub(crate) fn clear() -> String {
        format!("{SESSION_COOKIE}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Strict")
    }

    /// The `Set-Cookie` header value that removes the session cookie of the
    /// name before this one.
    pub(crate) fn clear_old() -> String {
        format!("{OLD_SESSION_COOKIE}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Strict")
    }

    /// The `Set-Cookie` header value of a browser's device code, `value`,
    /// that expires in `expires_in` seconds.
    pub(crate) fn device_login(value: &str, expires_in: u64) -> String {
        format!(
            "{DEVICE_LOGIN_COOKIE}={value}; Path=/; Max-Age={}; HttpOnly; Secure; SameSite=Strict",
            expires_in.saturating_add(DEVICE_LOGIN_GRACE)
        )
    }

    /// The `Set-Cookie` header value of a sign-in that waits for a code,
    /// named by `ticket`. It outlives it a little, for the page to say that it
    /// ended.
    pub(crate) fn code(ticket: &str) -> String {
        let max_age = paapeos_app::second_factor::SIGN_IN_FOR + DEVICE_LOGIN_GRACE;
        format!(
            "{CODE_COOKIE}={ticket}; Path=/; Max-Age={max_age}; HttpOnly; Secure; SameSite=Strict"
        )
    }

    /// The `Set-Cookie` header value that removes that cookie.
    pub(crate) fn clear_code() -> String {
        format!("{CODE_COOKIE}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Strict")
    }

    /// The `Set-Cookie` header value that removes the device-code cookie.
    pub(crate) fn clear_device_login() -> String {
        format!("{DEVICE_LOGIN_COOKIE}=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Strict")
    }
}

/// How this server is installed, as far as it can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installation {
    /// In a cluster.
    Cluster,
    /// In a container.
    Container,
    /// As a service of the system, or by hand.
    Service,
}

/// The line that runs the server's own `approve` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLine {
    /// For which installation.
    pub on: Installation,
    /// The whole line.
    pub line: String,
}

/// The server's own command, as the composition root sets it up (ADR 86).
#[derive(Debug, Clone, Default)]
pub struct ServerCommand {
    /// What the command shows to be answered; without one it is refused.
    pub key: Option<String>,
    /// The one address this server listens on, when it does not listen on
    /// loopback: the command then calls from it to it.
    pub own_address: Option<std::net::IpAddr>,
    /// The lines the sign-in pages show, this installation's first.
    pub lines: Vec<CommandLine>,
}

/// What the sign-in page is for now (ADR 86).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Door {
    /// No administrator ever signed in: the server's own command lets the
    /// first one in.
    Setup {
        /// Whether some person is an administrator already, who never came.
        registered: bool,
    },
    /// Nobody who could approve a device is signed in anywhere. Said to the
    /// local networks only.
    NoApprover,
    /// Everything else.
    Ordinary,
}

/// The ways in that stand beside the one a page of signing in is about, as
/// this server has them for whoever reads it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Ways {
    /// Some user has a password: a name and a password come first (ADR 89).
    pub(crate) password: bool,
    /// The configuration has a token to sign in with.
    pub(crate) token: bool,
    /// The server's own command lets a device in. Said to the local networks
    /// only, as [`Door::NoApprover`] is.
    pub(crate) server: bool,
}

/// A device that asks to sign in, as the front end finds it.
pub(crate) struct NewAsk {
    /// A browser, or a program.
    pub(crate) kind: SessionKind,
    /// Its rough name.
    pub(crate) device: String,
    /// Where it asks from, as the approval page shows it.
    pub(crate) from: String,
    /// The same as the limits count it.
    pub(crate) place: String,
    /// Whether that is certainly inside the local networks.
    pub(crate) inside: bool,
    /// The name typed; empty for a program.
    pub(crate) name: String,
    /// Whether it asks for the server's own command.
    pub(crate) by_server: bool,
    /// The marker of the "Add device" it opened; `name` is then its owner's.
    pub(crate) marker: Option<String>,
}

/// What a device that asks to sign in is given, as the front end shows it.
#[derive(Debug, Clone)]
pub(crate) struct DeviceCode {
    /// `<id>.<secret>`: for the device only.
    pub(crate) device_code: String,
    /// The user code, in two groups of four.
    pub(crate) user_code: String,
    /// The code whoever approves compares.
    pub(crate) verification: String,
    /// Seconds until it expires.
    pub(crate) expires_in: u64,
    /// Seconds between two polls.
    pub(crate) interval: u64,
}

/// What a device that polls collects.
#[derive(Debug)]
pub(crate) enum Collected {
    /// Nobody decided yet.
    Waiting,
    /// Polled too soon: wait `interval` seconds from now on.
    SlowDown {
        /// Seconds.
        interval: u64,
    },
    /// Let in as the first administrator, who gives a name now.
    Founding,
    /// Denied by a person.
    Denied,
    /// Ended by a wrong verification code.
    Mismatch,
    /// Approved, and taken back before it was collected.
    Undone,
    /// Expired before anyone approved it, or was already collected.
    Expired,
    /// Not a device code this server handed out.
    Invalid,
    /// Approved: a browser's new session.
    Cookie(SessionCookie),
    /// Approved: a program's new credential.
    Credential(DeviceCredential),
}

impl Collected {
    /// The session that was opened, by its id.
    pub(crate) fn session(&self) -> Option<&str> {
        match self {
            Collected::Cookie(cookie) => cookie.value.split_once('.').map(|(id, _)| id),
            Collected::Credential(credential) => Some(&credential.session),
            _ => None,
        }
    }
}

/// Why signing in from another device failed.
#[derive(Debug)]
pub(crate) enum DeviceLoginError {
    /// Not available: no session store.
    Unavailable,
    /// The system has no randomness to give.
    NoRandomness,
    /// The device-login use case refused or failed.
    Refused(DeviceError),
    /// The session could not be opened.
    Sessions(SessionError),
}

impl std::fmt::Display for DeviceLoginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeviceLoginError::Unavailable => {
                f.write_str("signing in from another device needs a session store")
            }
            DeviceLoginError::NoRandomness => f.write_str("no randomness available"),
            DeviceLoginError::Refused(error) => write!(f, "{error}"),
            DeviceLoginError::Sessions(error) => write!(f, "{error}"),
        }
    }
}

/// A device let in within the last day, for whoever may undo it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LetIn {
    /// Who let it in, and what undoes it.
    pub(crate) approval: Approval,
    /// Whom it signed in as.
    pub(crate) name: String,
    /// As what.
    pub(crate) role: Role,
    /// Its rough name.
    pub(crate) device: String,
    /// When, in unix seconds.
    pub(crate) at: u64,
    /// Its session; `None` until the device collected it.
    pub(crate) session: Option<String>,
}

/// What was taken back with the approval of a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LostWhat {
    /// The password chosen on it.
    Password,
    /// The second factor turned on from it (ADR 90).
    SecondFactor,
}

/// A password, or a second factor, that was taken back with the approval of a
/// device.
pub(crate) struct Lost {
    pub(crate) what: LostWhat,
    /// Whose it was.
    pub(crate) user: String,
    /// The rough name of the device it was chosen on.
    pub(crate) device: String,
}

/// What undoing an approval took back.
pub(crate) struct Undone {
    /// The device it had let in.
    pub(crate) one: LetIn,
    /// The users created by it or by what came of it, each with the role
    /// they were given.
    pub(crate) made: Vec<(String, Role)>,
}

impl LetIn {
    fn given(one: &Given) -> LetIn {
        LetIn {
            approval: one.approval.clone(),
            name: one.name.clone(),
            role: one.role,
            device: one.device.clone(),
            at: one.at,
            session: Some(one.session.clone()),
        }
    }

    fn of(record: SessionRecord) -> Option<LetIn> {
        Some(LetIn {
            approval: record.approval?,
            name: record.principal.name,
            role: record.principal.role,
            device: record.device,
            at: record.created_at,
            session: Some(record.id),
        })
    }
}

/// What a browser's cookie says of a session its holder signed out of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Known {
    /// Nothing: no such session, or an open one.
    Nobody,
    /// It waits to be opened again.
    Locked(Box<Locked>),
    /// Its approval was undone: said once, with the name it had.
    Undone {
        /// Who it was signed in as.
        name: String,
    },
    /// A remembered one that is ended now (its limit passed, or the person
    /// was removed or has another role): the name it had fills the form.
    Over {
        /// Who, as the roster or the token named them.
        name: String,
    },
}

/// A signed-out session, as its own browser sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Locked {
    /// Who, as the roster or the token names them.
    pub(crate) name: String,
    /// What they may do once in.
    pub(crate) role: Role,
    /// The rough name of the device.
    pub(crate) device: String,
    /// What names the session.
    pub(crate) id: String,
    /// The CSRF token of its forms.
    pub(crate) csrf: String,
}

/// Why a session could not be opened.
#[derive(Debug)]
pub(crate) enum OpenError {
    /// Browser sessions are not available: no session store was given.
    Unavailable,
    /// The system has no randomness to give.
    NoRandomness,
    /// The sessions use case refused or failed.
    Sessions(SessionError),
}

/// The token holders, the sessions and the access mode.
///
/// A clone shares the sessions, the devices waiting for approval and the
/// CSRF key: settings applied live (ADR 30) hand the same `Auth` to the
/// new state.
#[derive(Clone)]
pub struct Auth {
    mode: AuthMode,
    policy: Policy,
    tokens: Vec<Token>,
    sessions: Option<Arc<Sessions>>,
    devices: Option<Arc<DeviceLogins>>,
    /// Made up once per process: CSRF tokens are derived from it and the
    /// session id, so a form from before a restart is refused, and nothing
    /// secret is stored for them.
    csrf_key: Arc<OnceLock<Option<[u8; 32]>>>,
    /// Single sign-on, once the composition root adds it.
    sso: Option<Arc<Sso>>,
    /// The provider's name on the sign-in button.
    sso_name: Option<String>,
    /// The credentials of programs kept in the internal database (ADR 22).
    credentials: Option<Arc<Credentials>>,
    /// The people of the house, as the merged configuration gives them now
    /// (ADR 44): shared by every clone, replaced whenever settings apply.
    roster: Arc<RwLock<Roster>>,
    pub(crate) media_playback: Arc<crate::media_playback::Tickets>,
    /// Whether an administrator has signed in once.
    entered: Arc<AtomicBool>,
    /// Where that is kept.
    state: Option<Arc<dyn StateStore>>,
    /// What happened here, read once: whether an administrator ever came.
    audit: Option<Arc<dyn AuditLog>>,
    /// The server's own command (ADR 86).
    command: Arc<ServerCommand>,
    /// The tickets and passes to the applications behind the reverse proxy
    /// (ADR 85), once the composition root adds them.
    pub(crate) passes: Option<Arc<Passes>>,
    /// What the applications that sign people in with paapeOS are given
    /// (ADR 85), once the composition root adds it.
    pub(crate) openid: Option<Arc<OpenId>>,
    /// The passwords of users (ADR 89), once the composition root adds them.
    passwords: Option<Arc<Passwords>>,
    /// Their second factors (ADR 90): wherever passwords are, so that none is
    /// ever asked without the other being looked for.
    second_factors: Option<Arc<SecondFactors>>,
    /// The versions of the programs that came by.
    programs: Arc<second_factor::Programs>,
    /// Shared by whoever lets a device in, from the look at the session that
    /// gives its word to the writing; held alone while an approval is undone
    /// or a session is revoked. Nothing is on its way then: what was done
    /// before is found and ends too, and what comes after finds its session
    /// ended.
    letting_in: Arc<tokio::sync::RwLock<()>>,
    /// Held by whoever makes the first administrator, from the look at whether
    /// there is one to the opening of their session.
    founding: Arc<tokio::sync::Mutex<()>>,
}

impl Default for Auth {
    /// Open mode with no token and no session store: what a configuration
    /// without `[auth]` gets before the composition root adds the store.
    fn default() -> Self {
        Auth {
            mode: AuthMode::Open,
            policy: Policy::default(),
            tokens: Vec::new(),
            sessions: None,
            devices: None,
            csrf_key: Arc::new(OnceLock::new()),
            sso: None,
            sso_name: None,
            credentials: None,
            roster: Arc::new(RwLock::new(Roster::default())),
            media_playback: Arc::default(),
            entered: Arc::default(),
            state: None,
            audit: None,
            command: Arc::default(),
            passes: None,
            openid: None,
            passwords: None,
            second_factors: None,
            programs: Arc::default(),
            letting_in: Arc::default(),
            founding: Arc::default(),
        }
    }
}

impl Auth {
    /// Checks `[auth]` and reads the token files.
    ///
    /// Browser sessions need a store: add one with [`Auth::with_sessions`].
    ///
    /// # Errors
    ///
    /// A name that is empty, repeated or has other characters; an entry with
    /// both or neither of `sha256` and `token_file`; a hash that is not 64
    /// hexadecimal digits; a token file that cannot be read or holds fewer
    /// than 24 characters; two entries with the same token; a duration out
    /// of its range ([`AuthSettings::policy`]).
    pub fn from_settings(settings: &AuthSettings) -> Result<Auth, String> {
        let policy = settings.policy()?;
        let mut tokens: Vec<Token> = Vec::new();
        for entry in &settings.tokens {
            let valid_name = !entry.name.is_empty()
                && entry.name.len() <= 64
                && entry
                    .name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
            if !valid_name {
                return Err(format!(
                    "auth.tokens: \"{}\" is not a valid name (letters, digits, - _ .)",
                    entry.name
                ));
            }
            if !entry.role.for_people() {
                // `Role` reads a word it does not know as `Unknown`, so a
                // newer server's answer still parses; in the configuration
                // that is a mistake, not a role with no rights. `machine` is
                // only ever given by joining the pool.
                return Err(format!(
                    "auth.tokens: \"{}\" has a role that is not viewer or operator",
                    entry.name
                ));
            }
            if tokens
                .iter()
                .any(|known| known.principal.name == entry.name)
            {
                return Err(format!("auth.tokens: \"{}\" is listed twice", entry.name));
            }
            let hash = match (&entry.sha256, &entry.token_file) {
                (Some(hex), None) => parse_hash(hex).ok_or_else(|| {
                    format!(
                        "auth.tokens \"{}\": sha256 must be 64 hexadecimal digits",
                        entry.name
                    )
                })?,
                (None, Some(path)) => {
                    let token = std::fs::read_to_string(path).map_err(|error| {
                        format!(
                            "auth.tokens \"{}\": cannot read {}: {error}",
                            entry.name,
                            path.display()
                        )
                    })?;
                    let token = token.trim();
                    if token.len() < MIN_TOKEN_LEN {
                        return Err(format!(
                            "auth.tokens \"{}\": the token in {} is shorter than {MIN_TOKEN_LEN} characters",
                            entry.name,
                            path.display()
                        ));
                    }
                    digest(token)
                }
                _ => {
                    return Err(format!(
                        "auth.tokens \"{}\": give exactly one of sha256 and token_file",
                        entry.name
                    ))
                }
            };
            if tokens.iter().any(|known| known.hash == hash) {
                return Err(format!(
                    "auth.tokens \"{}\": the same token is listed twice",
                    entry.name
                ));
            }
            tokens.push(Token {
                hash,
                principal: Principal {
                    name: entry.name.clone(),
                    role: entry.role,
                },
                origin: origin_of(&hash),
            });
        }
        match (settings.mode, &settings.oidc) {
            (AuthMode::Oidc, None) => {
                return Err(
                    "auth.mode is \"oidc\" but [auth.oidc] is missing: nobody could sign in with a provider"
                        .to_string(),
                )
            }
            (AuthMode::Open | AuthMode::Token, Some(_)) => {
                return Err(
                    "[auth.oidc] is set but auth.mode is not \"oidc\": set mode = \"oidc\" to turn single sign-on on, or remove the section".to_string(),
                )
            }
            _ => {}
        }
        let roster = Roster::of_tokens(
            tokens
                .iter()
                .map(|token| (token.principal.name.clone(), token.principal.role)),
        );
        Ok(Auth {
            roster: Arc::new(RwLock::new(roster)),
            media_playback: Arc::default(),
            passes: None,
            openid: None,
            passwords: None,
            second_factors: None,
            programs: Arc::default(),
            letting_in: Arc::default(),
            founding: Arc::default(),
            mode: settings.mode,
            policy,
            tokens,
            sessions: None,
            devices: None,
            csrf_key: Arc::new(OnceLock::new()),
            sso: None,
            sso_name: settings
                .oidc
                .as_ref()
                .map(|oidc| oidc.provider_name.trim().to_string()),
            credentials: None,
            entered: Arc::default(),
            state: None,
            audit: None,
            command: Arc::default(),
        })
    }

    /// Lets the server's own command in, and shows how it is run (ADR 86).
    #[must_use]
    pub fn with_command(mut self, command: ServerCommand) -> Auth {
        self.command = Arc::new(command);
        self
    }

    /// The lines that run the server's own command.
    pub(crate) fn command_lines(&self) -> &[CommandLine] {
        &self.command.lines
    }

    /// Whether `peer` is this machine's own address, where the server
    /// listens and nowhere else.
    pub(crate) fn is_own_address(&self, peer: std::net::IpAddr) -> bool {
        self.command.own_address == Some(peer)
    }

    /// Whether `sent` is the key of the server's own command.
    pub(crate) fn is_local_key(&self, sent: &str) -> bool {
        self.command
            .key
            .as_deref()
            .is_some_and(|key| same_secret(key.as_bytes(), sent.as_bytes()))
    }

    /// Whether the server still waits for its first administrator: it asks
    /// for a sign-in, and none of an administrator ever happened. A token in
    /// the configuration says nothing about it.
    #[must_use]
    pub fn in_setup(&self) -> bool {
        self.mode != AuthMode::Open
            && self.has_device_login()
            && !self.entered.load(Ordering::Relaxed)
    }

    /// Reads whether an administrator has signed in once. A server from before
    /// this was noted finds it in its sessions or, when its administrator had
    /// signed out or only ever used a program, in what they did, which the
    /// audit log keeps. Called at start.
    pub async fn remember_setup(&self) {
        let noted = match &self.state {
            Some(state) => match state.get(ENTERED_KEY).await {
                Ok(noted) => noted.is_some(),
                Err(error) => {
                    // Not taken for a new server because its store failed.
                    eprintln!("paapeos-web: whether an administrator signed in before could not be read: {error}");
                    true
                }
            },
            None => false,
        };
        if noted {
            self.entered.store(true, Ordering::Relaxed);
        } else if self.administrator_connected().await || self.administrator_acted().await {
            self.administrator_entered().await;
        }
    }

    /// Whether the audit log holds something that somebody who is an
    /// administrator today did, or a program of theirs. Nothing the server
    /// does by itself, and nobody who only asked, has such a name.
    async fn administrator_acted(&self) -> bool {
        let Some(audit) = &self.audit else {
            return false;
        };
        let events = match audit.recent(AUDIT_READ).await {
            Ok(events) => events,
            Err(error) => {
                eprintln!("paapeos-web: what was done here before could not be read: {error}");
                return true;
            }
        };
        let roster = self.roster();
        events.iter().any(|event| {
            let who = event.actor.split('/').next().unwrap_or_default();
            roster.role(who) == Some(Role::Operator)
        })
    }

    /// Notes that an administrator signed in.
    pub(crate) async fn administrator_entered(&self) {
        if self.entered.swap(true, Ordering::Relaxed) {
            return;
        }
        if let Some(state) = &self.state {
            if let Err(error) = state.put(ENTERED_KEY, b"1".to_vec()).await {
                eprintln!(
                    "paapeos-web: that an administrator signed in could not be kept: {error}"
                );
            }
        }
    }

    /// Whether an administrator is signed in on some device, a browser or a
    /// program, and could approve another. Taken to be so when the store
    /// cannot say: a server is not new, nor alone, because its store failed.
    pub(crate) async fn administrator_connected(&self) -> bool {
        let everyone = Principal {
            name: String::new(),
            role: Role::Operator,
        };
        let now = time::now_unix();
        let records = match self.list(&everyone).await {
            Ok(records) => records,
            Err(error) => {
                eprintln!("paapeos-web: who is signed in could not be read: {error}");
                return true;
            }
        };
        records.iter().any(|record| {
            // Signed out, it can approve nothing.
            record.locked_at.is_none()
                && self
                    .still_valid(record, now)
                    .is_ok_and(|principal| principal.role == Role::Operator)
        })
    }

    /// How many devices are signed in now, for the server's own command.
    pub(crate) async fn connected(&self) -> usize {
        let everyone = Principal {
            name: String::new(),
            role: Role::Operator,
        };
        let now = time::now_unix();
        let records = self.list(&everyone).await.unwrap_or_default();
        let signed_in = records
            .iter()
            .filter(|record| record.locked_at.is_none() && self.still_valid(record, now).is_ok());
        signed_in.count()
    }

    /// What the sign-in page is for a request, `inside` the local networks
    /// or not.
    pub(crate) async fn door(&self, inside: bool) -> Door {
        if self.in_setup() {
            return Door::Setup {
                registered: self.has_administrator(),
            };
        }
        let asked_in = self.mode != AuthMode::Open && self.has_device_login();
        if inside && asked_in && !self.administrator_connected().await {
            return Door::NoApprover;
        }
        Door::Ordinary
    }

    /// The other ways in, for a request `inside` the local networks or not.
    /// Somebody who lost every signed-in device finds the server's own
    /// command on every page that can wait for an answer in vain.
    pub(crate) fn ways(&self, inside: bool) -> Ways {
        Ways {
            password: self.takes_passwords(),
            token: !self.tokens.is_empty(),
            server: inside && self.has_device_login() && !self.command_lines().is_empty(),
        }
    }

    /// Whether some person of the roster is an administrator.
    pub(crate) fn has_administrator(&self) -> bool {
        self.roster()
            .people()
            .any(|person| person.role == Role::Operator)
    }

    /// Keeps browser sessions in `store`, recording sign-ins, sign-outs and
    /// revocations in `audit`. `persistent` says whether the store survives
    /// a restart; only then may a device be remembered. Signing in from
    /// another device comes with it.
    #[must_use]
    pub fn with_sessions(
        mut self,
        store: Arc<dyn SessionStore>,
        audit: Arc<dyn AuditLog>,
        persistent: bool,
    ) -> Auth {
        self.devices = Some(Arc::new(DeviceLogins::new(audit.clone())));
        self.audit = Some(audit.clone());
        self.sessions = Some(Arc::new(Sessions::new(
            store,
            audit,
            self.policy,
            persistent,
        )));
        self
    }

    /// How many codes and failed proofs each person has in a window; for a
    /// test, after [`with_sessions`](Self::with_sessions).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_lookup_limit(mut self, limit: paapeos_app::ActionLimit) -> Auth {
        let devices = self.devices.take().and_then(Arc::into_inner);
        self.devices = devices.map(|devices| Arc::new(devices.with_limits(limit, limit)));
        self
    }

    /// Keeps the credentials of programs in `store`, recording each one
    /// issued and revoked in `audit` (ADR 22).
    #[must_use]
    pub fn with_credentials(
        mut self,
        store: Arc<dyn StateStore>,
        audit: Arc<dyn AuditLog>,
    ) -> Auth {
        self.state = Some(store.clone());
        self.credentials = Some(Arc::new(Credentials::new(store, audit)));
        self
    }

    /// Lets users sign in with their name and a password (ADR 89), kept in
    /// `store`. Who has one is read by [`Auth::remember_passwords`]. The second
    /// factors that go with them are kept there too (ADR 90).
    #[must_use]
    pub fn with_passwords(mut self, store: Arc<dyn StateStore>, audit: Arc<dyn AuditLog>) -> Auth {
        let factors = SecondFactors::new(store.clone(), audit.clone());
        self.second_factors = Some(Arc::new(factors));
        self.passwords = Some(Arc::new(Passwords::new(store, audit)));
        self
    }

    /// Reads who has a password. Called at start; a store that cannot say
    /// leaves the other ways in.
    pub async fn remember_passwords(&self) {
        if let Some(passwords) = &self.passwords {
            if let Err(error) = passwords.load().await {
                eprintln!("paapeos-web: who has a password could not be read: {error}");
            }
        }
    }

    /// Whether the sign-in page asks for a name and a password: some user
    /// has one, and a session can be opened.
    pub(crate) fn takes_passwords(&self) -> bool {
        let (Some(passwords), Some(_), Ok(roster)) =
            (&self.passwords, &self.sessions, self.roster.read())
        else {
            return false;
        };
        self.mode != AuthMode::Open && passwords.any(roster.people().map(Holder::from))
    }

    /// Whether the user `name` may have a password: `Some(true)` when they
    /// do; `None` for who is not in the roster, and where none are kept.
    pub(crate) fn has_password(&self, name: &str) -> Option<bool> {
        let passwords = self.passwords.as_ref()?;
        let roster = self.roster.read().ok()?;
        Some(passwords.has(holder_in(&roster, name)?))
    }

    /// Whether `person`, of this roster or of one about to be, signs in with
    /// a password (ADR 89).
    #[must_use]
    pub fn signs_in_with_a_password(&self, person: &Person) -> bool {
        let passwords = self.passwords.as_ref();
        passwords.is_some_and(|passwords| passwords.has(Holder::from(person)))
    }

    /// Whether a session of `principal` may choose the password of that
    /// user. A password signs in with all a user may do, and outlives the
    /// session it was chosen from: so only a session that has all of it, and
    /// not one another device let in within a day when it reads the whole
    /// system (ADR 86, 89).
    pub(crate) fn may_choose_password(
        &self,
        principal: &Principal,
        first_day: Option<FirstDay>,
    ) -> bool {
        let whole = self.roster().role(&principal.name) == Some(principal.role);
        whole && !(first_day.is_some() && principal.role.may_read())
    }

    /// [`look_at_password`](Self::look_at_password), where nothing is asked
    /// after it: the right one forgets the attempts of its address.
    pub(crate) async fn by_password(
        &self,
        typed: &str,
        password: &str,
        place: &str,
        now: u64,
    ) -> Result<Option<(Person, CheckedPassword)>, PasswordError> {
        let right = self.look_at_password(typed, password, place, now).await?;
        if let Some((person, _)) = &right {
            self.came_in(person, place, 1);
        }
        Ok(right)
    }

    /// `person` came in from `place` with `right` attempts that were right.
    pub(crate) fn came_in(&self, person: &Person, place: &str, right: u32) {
        if let Some(passwords) = &self.passwords {
            passwords.came_in(Holder::from(person), place, right);
        }
    }

    /// Whether `password` is the one of the user a typed name means: by the
    /// name, or by an account's address. The user, when it is, and which
    /// password it was. It stays counted among the attempts until
    /// [`came_in`](Self::came_in).
    pub(crate) async fn look_at_password(
        &self,
        typed: &str,
        password: &str,
        place: &str,
        now: u64,
    ) -> Result<Option<(Person, CheckedPassword)>, PasswordError> {
        let passwords = self
            .passwords
            .as_ref()
            .ok_or_else(|| PasswordError::Unavailable("none are kept here".into()))?;
        let roster = self.roster();
        let person = roster.called(typed).or_else(|| roster.account(typed));
        let holder = person.and_then(|person| holder_in(&roster, &person.name));
        let right = passwords.look(holder, typed, password, place, now).await?;
        Ok(person.cloned().zip(right))
    }

    /// Whether the password of the user `name` confirms who they are; `None`
    /// when they have none, or none is asked for here.
    pub(crate) fn password_confirms(&self, name: &str) -> Option<bool> {
        let passwords = self.passwords.as_ref().filter(|_| self.takes_passwords())?;
        let roster = self.roster.read().ok()?;
        passwords.confirms(holder_in(&roster, name)?)
    }

    /// Whether the password of the user `name` was chosen on a device in its
    /// first day: what it opens has that day too.
    pub(crate) async fn password_is_of_today(&self, name: &str) -> bool {
        let roster = self.roster();
        let (Some(passwords), Some(who)) = (&self.passwords, holder_in(&roster, name)) else {
            return false;
        };
        match passwords.chosen_under(who).await {
            Ok(Some(id)) => self.first_day_under(&id, time::now_unix()).await.is_some(),
            // One that cannot be read signs nobody in either.
            Ok(None) | Err(_) => false,
        }
    }

    /// Makes `password` the one of the user `name`, by the word of `by`, from
    /// the session `session` when one chose it, whose holder gave the
    /// `current` one when it was asked. `false` when nobody has that name.
    pub(crate) async fn set_password(
        &self,
        by: &str,
        name: &str,
        password: &str,
        session: Option<&str>,
        current: Option<&CheckedPassword>,
    ) -> Result<bool, PasswordError> {
        let passwords = self
            .passwords
            .as_ref()
            .ok_or_else(|| PasswordError::Unavailable("none are kept here".into()))?;
        let roster = self.roster();
        let Some(holder) = holder_in(&roster, name) else {
            return Ok(false);
        };
        let ended = || PasswordError::Unavailable("the session has ended".into());
        let from = match session {
            Some(id) => Some(self.record_of(id).await.ok_or_else(ended)?),
            None => None,
        };
        let now = time::now_unix();
        // The one they had says who chooses another, and so does a proof
        // with which this session was opened a moment ago. A cookie does not.
        let proved = current.is_some_and(|current| !current.unproven)
            || from.as_ref().is_none_or(|record| {
                now < record.created_at.saturating_add(PASSWORD_FRESH)
                    && self.just_proved(record, record.created_at)
            });
        let chosen = Chosen {
            came_of: from.as_ref().and_then(SessionRecord::came_of),
            unproven: !proved,
        };
        let set = passwords.set(by, holder, password, chosen, now).await?;
        // It took a moment to keep: the session may have been undone
        // meanwhile, and then so is what was chosen from it.
        if let Some(id) = session {
            if !self.session_live(id, now).await {
                passwords.withdraw(name, &set, now).await?;
                return Err(ended());
            }
        }
        Ok(true)
    }

    /// Opens a session for `person`, who proved who they are with the
    /// password `checked`: a browser's, or the credential of a program. It
    /// lives as one of a device let in for them does. `None` when that
    /// password was changed or taken back meanwhile.
    pub(crate) async fn open_for(
        &self,
        person: &Person,
        checked: &CheckedPassword,
        kind: SessionKind,
        device: String,
        remember: bool,
    ) -> Result<Option<Collected>, OpenError> {
        let now = time::now_unix();
        let (record, secret) = self
            .open(
                |id, secret| NewSession {
                    id,
                    secret,
                    principal: Principal {
                        name: person.name.clone(),
                        role: person.role,
                    },
                    origin: paapeos_core::roster::person_origin(
                        &person.name,
                        person.access_generation,
                    ),
                    origin_role: person.role,
                    kind,
                    device,
                    approved_from: None,
                    approved_by: None,
                    reads: Vec::new(),
                    owner_generation: None,
                    approval: None,
                    password_of: checked.came_of.clone(),
                    unproven: checked.unproven,
                    first_day: None,
                    remember,
                },
                now,
            )
            .await?;
        let still = match &self.passwords {
            Some(passwords) => passwords.still(&person.name, checked).await,
            None => Ok(false),
        };
        if !still.unwrap_or(false) {
            self.end_session(&record.id).await;
            return Ok(None);
        }
        Ok(Some(Self::collected(record, secret, now)))
    }

    /// The session `id`, live or not.
    pub(crate) async fn record_of(&self, id: &str) -> Option<SessionRecord> {
        self.sessions.as_ref()?.session(id).await.ok()?
    }

    /// How many seconds ago the session `id` was opened with a proof of who
    /// holds it; `None` when there is no such session, or when it signed out
    /// and was opened again with its button, which proves nothing (ADR 86).
    pub(crate) async fn age_of(&self, id: &str) -> Option<u64> {
        let record = self.record_of(id).await?;
        if record.reopened_at.is_some() {
            return None;
        }
        Some(time::now_unix().saturating_sub(record.created_at))
    }

    /// Lets browsers that signed in through to the applications of
    /// `[forward_auth]` (ADR 85): the key of their passes is kept in
    /// `store`, and who enters is recorded in `audit`.
    #[must_use]
    pub fn with_passes(mut self, store: Arc<dyn StateStore>, audit: Arc<dyn AuditLog>) -> Auth {
        self.passes = Some(Arc::new(Passes::new(store, audit)));
        self
    }

    /// Signs people in to the applications of `[openid_provider]` (ADR 85).
    #[must_use]
    pub fn with_openid(mut self, openid: OpenId) -> Auth {
        self.openid = Some(Arc::new(openid));
        self
    }

    /// Replaces the live roster. Every clone sees the new authority at once.
    pub fn set_roster(&self, roster: Roster) {
        if let Ok(mut current) = self.roster.write() {
            *current = roster;
        }
    }

    /// Ends sessions and program credentials whose roster authority no longer
    /// holds. This also reconciles records after a restart between persisting
    /// settings and ending access. Records issued under the current authority
    /// survive, including after a role change followed by a restart.
    pub async fn reconcile_roster_access(&self, by: &str) {
        let now = time::now_unix();
        let reason = "the roster no longer authorizes this access";
        if let Some(sessions) = &self.sessions {
            if let Err(error) = sessions
                .end_where(
                    |record| {
                        self.of_the_roster(&record.origin) && self.still_valid(record, now).is_err()
                    },
                    by,
                    reason,
                    now,
                )
                .await
            {
                report(&error);
            }
        }
        if let Some(credentials) = &self.credentials {
            if let Err(error) = credentials
                .revoke_where(|record| !self.still_owned(record), by, reason, now)
                .await
            {
                eprintln!("paapeos-web: reconciling credentials: {error}");
            }
            if let Err(error) = credentials.cleanup_orphans().await {
                eprintln!("paapeos-web: cleaning credential leftovers: {error}");
            }
        }
        if let Some(sso) = &self.sso {
            if let Err(error) = sso.forget_unlisted().await {
                eprintln!("paapeos-web: forgetting accounts taken out: {error}");
            }
        }
    }

    /// Whether a session with `origin` rests on the roster. One of somebody
    /// known by their groups does not, and until single sign-on is on
    /// nothing is known of any the provider opened: those are checked when
    /// they are used.
    fn of_the_roster(&self, origin: &str) -> bool {
        !origin.starts_with(SSO_ORIGIN) || self.sso.as_ref().is_some_and(|sso| !sso.owns(origin))
    }

    /// Whether the credential `record` still belongs to its issuer: not
    /// when they were removed from the roster, nor when the person of
    /// that name now is another one (ADR 44).
    fn still_owned(&self, record: &CredentialRecord) -> bool {
        self.still_the_same(&record.owner, record.owner_generation)
    }

    /// Whether `owner`, who granted something at access generation `then`,
    /// is still the same person with the same access.
    fn still_the_same(&self, owner: &str, then: Option<u64>) -> bool {
        let Ok(roster) = self.roster.read() else {
            return false;
        };
        let owner = paapeos_core::credentials::holder(owner);
        if roster.removed(owner) {
            return false;
        }
        match (then, roster.access_generation(owner)) {
            (Some(then), Some(now)) => then == now,
            (Some(_), None) => false,
            (None, None | Some(0)) => true,
            (None, Some(_)) => false,
        }
    }

    /// The live roster handle, for adapters that scope delivery to the
    /// identity generation current when they commit.
    #[must_use]
    pub fn roster_handle(&self) -> Arc<RwLock<Roster>> {
        self.roster.clone()
    }

    /// The people of the house now.
    #[must_use]
    pub fn roster(&self) -> Roster {
        self.roster
            .read()
            .map(|roster| roster.clone())
            .unwrap_or_default()
    }

    /// Who a token of the file is now: its holder with the role the roster
    /// gives them, or nobody when they were taken out of the roster.
    fn holder_of(&self, token: &Token) -> Option<Principal> {
        let roster = self.roster.read().ok()?;
        let name = &token.principal.name;
        if roster.removed(name)
            || roster
                .generation(name)
                .is_some_and(|generation| generation != 0)
        {
            return None;
        }
        Some(Principal {
            name: name.clone(),
            role: roster.role(name).unwrap_or(token.principal.role),
        })
    }

    /// Whether credentials of programs can be issued: a store was given.
    #[must_use]
    pub fn has_credentials(&self) -> bool {
        self.credentials.is_some()
    }

    /// Who an issued credential's token is, at `now`.
    /// `Ok(None)` for a token that is no live credential; `Err` when the
    /// store cannot be read.
    pub(crate) async fn verify_credential(
        &self,
        token: &str,
        now: u64,
    ) -> Result<Option<paapeos_app::credentials::Verified>, String> {
        let (Some(credentials), Some((id, secret))) = (&self.credentials, split_token(token))
        else {
            return Ok(None);
        };
        credentials
            .verify_owned(id, &SecretDigest(digest(secret)), now, |record| {
                self.still_owned(record)
            })
            .await
            .map_err(|error| error.to_string())
    }

    /// The credentials `by` reaches: every one for an operator, their own
    /// for a person signed in as themselves (`by_person`).
    pub(crate) async fn credentials(
        &self,
        by: &Principal,
        by_person: bool,
    ) -> Result<Vec<CredentialRecord>, CredentialError> {
        let still = |record: &CredentialRecord| self.still_owned(record);
        let theirs: &(dyn Fn(&CredentialRecord) -> bool + Send + Sync) = &still;
        self.credentials_use_case()?
            .list(by, by_person.then_some(theirs))
            .await
    }

    /// Issues the credential `request` describes, for `by`: the token,
    /// shown this once, and the credential. A name already held by an API
    /// token of the configuration is refused. From a browser's session, one
    /// that may act needs its holder's own `proof`, as approving a device
    /// does: the token typed again, or a fresh sign-in at the provider.
    pub(crate) async fn issue_credential(
        &self,
        by: &Principal,
        by_person: bool,
        session: Option<&str>,
        proof: &str,
        request: NewCredential,
    ) -> Result<IssuedCredential, CredentialError> {
        let credentials = self.credentials_use_case()?;
        if request.role.may_act() && !self.proved(by, session, proof).await? {
            return Err(CredentialError::NeedsProof);
        }
        let sso = self.known_only_through_sso(by, session).await?;
        let came_of = match (&self.sessions, session) {
            (Some(sessions), Some(id)) => sessions
                .session(id)
                .await
                .map_err(|error| CredentialError::Store(error.to_string()))?
                .and_then(|record| record.came_of().map(str::to_string)),
            _ => None,
        };
        let randomness = || CredentialError::Store("no randomness to make a token".into());
        let id = random_hex::<16>().map_err(|_| randomness())?;
        let secret = random_hex::<32>().map_err(|_| randomness())?;
        let issue = Issue {
            request,
            id,
            secret: SecretDigest(digest(&secret)),
            by_person,
            owner_generation: self
                .roster()
                .access_generation(paapeos_core::credentials::holder(&by.name)),
            sso,
            came_of,
        };
        let record = credentials
            .issue(by, issue, |name| self.is_token_name(name), time::now_unix())
            .await?;
        // Its device may have been put out while it asked.
        if let Some(session) = session {
            let now = time::now_unix();
            if !self.session_live(session, now).await {
                let why = "the device it was issued from was signed out meanwhile";
                let this = |one: &CredentialRecord| one.id == record.id;
                credentials.revoke_where(this, &by.name, why, now).await?;
                return Err(CredentialError::NotAllowed(why.into()));
            }
        }
        Ok(IssuedCredential {
            token: format!("{CREDENTIAL_PREFIX}{}_{secret}", record.id),
            credential: record.info(),
        })
    }

    /// Whether what `by` asks with the session `session` is not only a
    /// cookie's word. Anything but a browser's session proves itself, since
    /// its token came with the request, unless a cookie let it in. A failed
    /// proof is counted with the codes looked up, so a token cannot be
    /// guessed here.
    async fn proved(
        &self,
        by: &Principal,
        session: Option<&str>,
        proof: &str,
    ) -> Result<bool, CredentialError> {
        let (Some(sessions), Some(id)) = (&self.sessions, session) else {
            return Ok(true);
        };
        let store = |error: String| CredentialError::Store(error);
        let record = sessions
            .session(id)
            .await
            .map_err(|error| store(error.to_string()))?;
        let Some(record) = record else {
            // Revoked while it asked: it proves nothing any more.
            return Ok(false);
        };
        if record.kind != SessionKind::Browser {
            return Ok(!record.unproven);
        }
        self.proof_holds(by, &record, proof)
            .await
            .map_err(|error| match error {
                DeviceError::TooMany { retry_after } => CredentialError::TooMany { retry_after },
                error => store(error.to_string()),
            })
    }

    /// Who `by`, asking with the session `session`, is at the identity
    /// provider, when that sign-in is all the server knows of them: the
    /// session was opened through single sign-on and no person of the roster
    /// has their name (ADR 52).
    async fn known_only_through_sso(
        &self,
        by: &Principal,
        session: Option<&str>,
    ) -> Result<Option<String>, CredentialError> {
        let (Some(sessions), Some(id)) = (&self.sessions, session) else {
            return Ok(None);
        };
        let holder = paapeos_core::credentials::holder(&by.name);
        if self.roster().get(holder).is_some() {
            return Ok(None);
        }
        let record = sessions
            .session(id)
            .await
            .map_err(|error| CredentialError::Store(error.to_string()))?;
        Ok(record.and_then(|record| paapeos_app::sso::identity(&record.origin)))
    }

    /// Revokes the credential `id` for `by`; `None` when `by` reaches none
    /// of that id, as for [`Auth::credentials`].
    pub(crate) async fn revoke_credential(
        &self,
        by: &Principal,
        by_person: bool,
        id: &str,
    ) -> Result<Option<AuditEvent>, CredentialError> {
        let still = |record: &CredentialRecord| self.still_owned(record);
        let theirs: &(dyn Fn(&CredentialRecord) -> bool + Send + Sync) = &still;
        self.credentials_use_case()?
            .revoke(by, id, by_person.then_some(theirs), time::now_unix())
            .await
    }

    fn credentials_use_case(&self) -> Result<&Credentials, CredentialError> {
        self.credentials.as_deref().ok_or_else(|| {
            CredentialError::Store(
                "credentials of programs need the internal database ([state])".into(),
            )
        })
    }

    /// The configured mode.
    #[must_use]
    pub fn mode(&self) -> AuthMode {
        self.mode
    }

    /// How many tokens are configured.
    #[must_use]
    pub fn token_count(&self) -> usize {
        self.tokens.len()
    }

    /// How long sessions last.
    #[must_use]
    pub fn policy(&self) -> Policy {
        self.policy
    }

    /// Whether browsers can sign in: a session store was given.
    #[must_use]
    pub fn has_sessions(&self) -> bool {
        self.sessions.is_some()
    }

    /// Whether a device can be remembered: sessions survive a restart.
    #[must_use]
    pub fn remembers(&self) -> bool {
        self.sessions
            .as_ref()
            .is_some_and(|sessions| sessions.persistent())
    }

    /// The holder of `token`, if it is one of the configured tokens. Every
    /// configured hash is compared, in constant time, whatever matches.
    #[must_use]
    pub fn verify(&self, token: &str) -> Option<Principal> {
        self.token(token).and_then(|token| self.holder_of(token))
    }

    fn token_origin(&self, token: &Token) -> String {
        match self
            .roster()
            .access_generation(&token.principal.name)
            .unwrap_or(0)
        {
            0 => token.origin.clone(),
            generation => format!("{}#{generation}", token.origin),
        }
    }

    /// Only a configured personal token proves the holder's identity here.
    /// A device bearer or issued key cannot stand in for that token.
    /// The person whose personal API token is `bearer`, approving or
    /// inviting from the API; `from` is the caller's address, as the
    /// trusted-proxy rule gives it, and names where they approved from.
    fn token_approver(&self, bearer: &str, from: &str) -> Result<Approver, DeviceLoginError> {
        let token = self
            .token(bearer)
            .filter(|token| token.principal.role.for_people())
            .ok_or_else(|| {
                DeviceLoginError::Refused(DeviceError::NotAllowed(
                    "a personal API token is required".to_string(),
                ))
            })?;
        let holder = self.holder_of(token).ok_or_else(|| {
            DeviceLoginError::Refused(DeviceError::NotAllowed(
                "this person can no longer sign in".to_string(),
            ))
        })?;
        let from: String = from.chars().take(80).collect();
        Ok(Approver {
            session: None,
            came_of: None,
            principal: holder.clone(),
            origin: self.token_origin(token),
            origin_role: holder.role,
            // A configured token is a person signing in as themselves, and
            // came with the request.
            by_person: true,
            proved: true,
            owner_generation: self.roster().access_generation(&holder.name),
            device: if from.is_empty() {
                "API".to_string()
            } else {
                format!("API ({from})")
            },
        })
    }

    /// The request waiting with `code`, for the holder of the personal API
    /// token `bearer` to see before approving it.
    pub(crate) async fn lookup_with_token(
        &self,
        bearer: &str,
        code: &str,
    ) -> Result<Option<Waiting>, DeviceLoginError> {
        let by = self.token_approver(bearer, "")?;
        self.lookup_device(&by.principal, code).await
    }

    pub(crate) async fn approve_with_token(
        &self,
        bearer: &str,
        from: &str,
        code: &str,
        asked: Asked<'_>,
    ) -> Result<Option<Admitted>, DeviceLoginError> {
        let Asked {
            role,
            remember,
            name,
            reads,
        } = asked;
        let by = self.token_approver(bearer, from)?;
        let role = role.unwrap_or_else(|| by.principal.role.min(Role::Viewer));
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        devices
            .decide_named(
                &by,
                code,
                Decision::Approve {
                    role,
                    remember,
                    reads,
                },
                name,
                time::now_unix(),
            )
            .await
            .map_err(DeviceLoginError::Refused)
    }

    /// Makes a single-use invitation for `device`, with `role`, by the
    /// operator whose own token is `bearer`, calling from `from`. Returns
    /// the ticket (never kept: only its digest is), the invitation's id,
    /// which names it in the audit log, and its lifetime in seconds.
    pub(crate) async fn invite_device(
        &self,
        bearer: &str,
        from: &str,
        device: String,
        role: Role,
    ) -> Result<(String, String, u64), DeviceLoginError> {
        let by = self.token_approver(bearer, from)?;
        self.make_invitation(&by, device, role, None, false).await
    }

    /// The same for the person `name` of the roster (ADR 44), by the
    /// operator whose own token is `bearer`: the device that redeems it
    /// signs in as them.
    pub(crate) async fn invite_person_with_token(
        &self,
        bearer: &str,
        from: &str,
        name: &str,
    ) -> Result<(String, String, u64), DeviceLoginError> {
        let by = self.token_approver(bearer, from)?;
        self.invite_person(&by, name, false).await
    }

    /// The same for the browser session `session` of `principal`; `made` says
    /// whether the person was created for it. No proof of the operator's own
    /// is asked (ADR 86).
    pub(crate) async fn invite_person_with_session(
        &self,
        principal: &Principal,
        session: &str,
        name: &str,
        made: bool,
    ) -> Result<(String, String, u64), DeviceLoginError> {
        let _letting_in = self.letting_in.read().await;
        let by = self.approver(principal, session).await?;
        self.invite_person(&by, name, made).await
    }

    async fn invite_person(
        &self,
        by: &Approver,
        name: &str,
        made: bool,
    ) -> Result<(String, String, u64), DeviceLoginError> {
        let roster = self.roster();
        let target = roster.get(name).ok_or_else(|| {
            DeviceLoginError::Refused(DeviceError::NotAllowed(format!(
                "\"{name}\" is not a user of this server"
            )))
        })?;
        let person = InvitedPerson {
            name: name.to_string(),
            generation: target.access_generation,
            identity_generation: target.generation,
        };
        // Their device names itself when it redeems; until then, theirs.
        let device = name.to_string();
        self.make_invitation(by, device, target.role, Some(person), made)
            .await
    }

    async fn make_invitation(
        &self,
        by: &Approver,
        device: String,
        role: Role,
        person: Option<InvitedPerson>,
        made: bool,
    ) -> Result<(String, String, u64), DeviceLoginError> {
        if !self.remembers() {
            return Err(DeviceLoginError::Unavailable);
        }
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        let ticket = random_hex::<32>().map_err(|_| DeviceLoginError::NoRandomness)?;
        let id = random_hex::<4>().map_err(|_| DeviceLoginError::NoRandomness)?;
        let lifetime = devices
            .invite(
                by,
                NewInvitation {
                    id: id.clone(),
                    secret: SecretDigest(digest(&ticket)),
                    device,
                    role,
                    person,
                    made,
                },
                time::now_unix(),
            )
            .await
            .map_err(DeviceLoginError::Refused)?;
        Ok((ticket, id, lifetime))
    }

    /// Whether `ticket` is an invitation's shape: 64 hexadecimal digits.
    pub(crate) fn ticket_shape(ticket: &str) -> bool {
        ticket.len() == 64 && ticket.bytes().all(|b| b.is_ascii_hexdigit())
    }

    /// Whether `by`, who holds the session `record`, proves with `proof` that
    /// it is them. A failed proof is counted with the codes they look up,
    /// and past that limit every one is refused, the right one too: who holds
    /// a copied cookie learns nothing by guessing on.
    ///
    /// # Errors
    ///
    /// [`DeviceError::TooMany`] until the window ends, and
    /// [`DeviceError::NotAudited`] when that cannot be recorded.
    async fn proof_holds(
        &self,
        by: &Principal,
        record: &SessionRecord,
        proof: &str,
    ) -> Result<bool, DeviceError> {
        let now = time::now_unix();
        let Some(devices) = &self.devices else {
            return Ok(self.confirmed(record, proof, now));
        };
        devices.may_prove(by, now).await?;
        if self.confirmed(record, proof, now) {
            return Ok(true);
        }
        devices.count_failed_proof(by, now).await?;
        Ok(false)
    }

    /// Whether `record`'s holder proved just now that it is them: the token
    /// the session was opened with, typed again, or a sign-in at the
    /// identity provider just now. A copy of the cookie alone is neither.
    /// Only [`proof_holds`](Self::proof_holds) asks, which counts.
    ///
    /// The holder of a session opened by an account of theirs (ADR 84) typed
    /// no token for it: any token of the file that is theirs is their word.
    fn confirmed(&self, record: &SessionRecord, confirm: &str, now: u64) -> bool {
        // A sign-in at the provider counts only when the person
        // authenticated there again during it (not a provider session
        // that was still open), less than five minutes ago, in this
        // browser itself rather than one it approved.
        self.token(confirm).is_some_and(|token| {
            self.token_origin(token) == record.origin
                || (record.kind == SessionKind::Browser
                    && self.holder_of(token).is_some_and(|holder| {
                        self.account_holder(&record.origin).as_deref() == Some(&holder.name)
                    }))
        }) || self.proved_there(record, now)
    }

    /// Whether the holder of the browser session `record` proved who they
    /// are just now, in this browser itself: at the identity provider, with
    /// their password (ADR 89), or by the server's own command, which let
    /// this browser in (ADR 86). An administrator may have one proof alone.
    /// Opening a signed-out browser again with its button proves nothing, so
    /// the proof it was opened with no longer counts (ADR 86, 89).
    fn proved_there(&self, record: &SessionRecord, now: u64) -> bool {
        if record.reopened_at.is_some() {
            return false;
        }
        let itself = record.approved_from.is_none();
        let there = itself
            && self
                .sso
                .as_ref()
                .is_some_and(|sso| sso.fresh(&record.origin, now));
        // Nothing else opens a session of a user that nobody approved.
        let by_password = itself && record.origin.starts_with(PERSON_ORIGIN) && !record.unproven;
        let here = (by_password || device_login::let_in_by_the_server(record))
            && now < record.created_at.saturating_add(FRESH_FOR);
        record.kind == SessionKind::Browser && (there || here)
    }

    /// Whether the holder of the browser session `id` proved just now who they
    /// are, so that nothing is typed again to issue a program that may act.
    pub(crate) async fn proved_now(&self, id: &str) -> bool {
        let record = self.record_of(id).await;
        record.is_some_and(|record| self.proved_there(&record, time::now_unix()))
    }

    /// Whether the browser session `record` was opened less than five
    /// minutes ago by a token typed in it, or by one of the proofs of
    /// [`proved_there`](Self::proved_there). A copy of an older cookie is none
    /// of them, and signing in again replaces it.
    fn just_proved(&self, record: &SessionRecord, now: u64) -> bool {
        if record.reopened_at.is_some() {
            return false;
        }
        self.proved_there(record, now)
            || (record.kind == SessionKind::Browser
                && record.approved_from.is_none()
                && record.origin.starts_with(TOKEN_ORIGIN)
                && now < record.created_at.saturating_add(FRESH_FOR))
    }

    /// Spends the invitation `ticket` for `by` and opens its session.
    /// [`Collected::Invalid`] for a ticket that is not an invitation's
    /// shape; unknown, spent and expired ones are refused alike
    /// ([`DeviceError::NotFound`]). Also returns what was let in, for whoever
    /// may undo it.
    pub(crate) async fn enrol_device(
        &self,
        ticket: &str,
        by: &Redeemer,
        notice: Option<&AdmissionNotice<'_>>,
    ) -> Result<(Collected, Option<LetIn>), DeviceLoginError> {
        if !Self::ticket_shape(ticket) {
            return Ok((Collected::Invalid, None));
        }
        let now = time::now_unix();
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        let roster = self.roster();
        let standing = |name: &str| {
            roster
                .get(name)
                .map(|person| (person.role, person.access_generation))
        };
        let check = Redeeming {
            standing: &standing,
            notice,
        };
        let secret = SecretDigest(digest(ticket));
        let _letting_in = self.letting_in.read().await;
        if let Some(inviter) = devices.invited_on(&secret).await {
            let sessions = self
                .sessions
                .as_ref()
                .ok_or(DeviceLoginError::Unavailable)?;
            let kept = sessions
                .kept(&inviter, now)
                .await
                .map_err(DeviceLoginError::Sessions)?;
            if !kept.is_some_and(|record| self.still_valid(&record, now).is_ok()) {
                devices.inviter_gone(&secret, now).await;
            }
        }
        let (grant, spent) = devices
            .redeem(&secret, by, &check, now)
            .await
            .map_err(DeviceLoginError::Refused)?;
        let (record, secret) = match self.open_grant(grant, now).await {
            Ok(opened) => opened,
            Err(error) => {
                // Nobody came in with it: it may be used again.
                devices.unspend(spent).await;
                return Err(match error {
                    OpenError::Unavailable => DeviceLoginError::Unavailable,
                    OpenError::NoRandomness => DeviceLoginError::NoRandomness,
                    OpenError::Sessions(error) => DeviceLoginError::Sessions(error),
                });
            }
        };
        let let_in = LetIn::of(record.clone());
        Ok((Self::collected(record, secret, now), let_in))
    }

    /// Whether `ticket` is of a live invitation, asked from `place`. It
    /// stays good, and nothing is written. `None` when `place` has asked too
    /// often, which is said before the ticket is looked at.
    pub(crate) async fn invited(&self, ticket: &str, place: &str) -> Option<bool> {
        let Some(devices) = &self.devices else {
            return Some(false);
        };
        if !devices.may_ask_for_application(place) {
            return None;
        }
        if !Self::ticket_shape(ticket) {
            return Some(false);
        }
        let roster = self.roster();
        let standing = |name: &str| {
            roster
                .get(name)
                .map(|person| (person.role, person.access_generation))
        };
        let secret = SecretDigest(digest(ticket));
        Some(devices.invited(&secret, &standing, time::now_unix()).await)
    }

    async fn open_grant(
        &self,
        grant: device_login::Grant,
        now: u64,
    ) -> Result<(SessionRecord, String), OpenError> {
        self.open(
            |id, secret| {
                let mut principal = grant.principal;
                // An invited native client gets its own audit identity, just
                // like an unnamed program approved through a short code. One
                // invited for a person is that person's own (ADR 44).
                if grant.kind == SessionKind::Device
                    && !principal.name.contains('/')
                    && !grant.origin.starts_with(PERSON_ORIGIN)
                {
                    principal.name = format!("{}/program-{}", principal.name, &id[..8]);
                }
                NewSession {
                    id,
                    secret,
                    principal,
                    origin: grant.origin,
                    origin_role: grant.origin_role,
                    kind: grant.kind,
                    device: grant.device,
                    approved_from: Some(grant.approved_from),
                    approved_by: grant.approved_by,
                    reads: grant.reads,
                    owner_generation: grant.owner_generation,
                    approval: Some(grant.approval),
                    password_of: None,
                    unproven: grant.unproven,
                    first_day: None,
                    remember: grant.remember,
                }
            },
            now,
        )
        .await
    }

    fn token(&self, token: &str) -> Option<&Token> {
        let hash = digest(token.trim());
        let mut found = None;
        for known in &self.tokens {
            if same_secret(&known.hash, &hash) {
                found = Some(known);
            }
        }
        found
    }

    /// Opens a session for the holder of `token`, on the device a
    /// `User-Agent` describes. Returns the holder and the cookie, or `None`
    /// for a token that is not configured.
    pub(crate) async fn open_session(
        &self,
        token: &str,
        user_agent: &str,
        remember: bool,
    ) -> Result<Option<(Principal, SessionCookie)>, OpenError> {
        let Some(token) = self.token(token) else {
            return Ok(None);
        };
        let Some(holder) = self.holder_of(token) else {
            return Ok(None);
        };
        let now = time::now_unix();
        let (record, secret) = self
            .open(
                |id, secret| {
                    NewSession::browser(
                        id,
                        secret,
                        holder.clone(),
                        self.token_origin(token),
                        device_label(user_agent),
                        remember,
                    )
                },
                now,
            )
            .await?;
        Ok(Some((
            holder,
            SessionCookie {
                value: format!("{}.{secret}", record.id),
                max_age: self.policy.kept_until(&record).saturating_sub(now),
                persistent: record.remember,
            },
        )))
    }

    /// Opens the session `make` describes, given a fresh id and the digest
    /// of a fresh secret. Returns the session and the secret. One that an
    /// approval opens is opened only once that approval is noted: it could
    /// not be undone later.
    async fn open(
        &self,
        make: impl FnOnce(String, SecretDigest) -> NewSession,
        now: u64,
    ) -> Result<(SessionRecord, String), OpenError> {
        let sessions = self.sessions.as_ref().ok_or(OpenError::Unavailable)?;
        let id = random_hex::<16>().map_err(|_| OpenError::NoRandomness)?;
        let secret = random_hex::<32>().map_err(|_| OpenError::NoRandomness)?;
        let mut new = make(id, SecretDigest(digest(&secret)));
        let let_in = new.approval.as_ref();
        let under = let_in.and_then(|given| given.came_of.as_ref());
        if let Some(id) = under.or(new.password_of.as_ref()) {
            new.first_day = self.first_day_under(id, now).await;
        }
        let given = self.approvals().zip(Given::opening(&new, now));
        if let Some((approvals, given)) = &given {
            approvals.note(given).await.map_err(|error| {
                let why = format!("a device was not let in, since it could not be noted: {error}");
                OpenError::Sessions(SessionError::Store(why))
            })?;
        }
        let record = match sessions.open(new, now).await {
            Ok(record) => record,
            Err(error) => {
                // Nobody was let in: there is nothing to undo.
                if let Some((approvals, given)) = &given {
                    if let Err(error) = approvals.forget(&given.approval.id).await {
                        eprintln!(
                            "paapeos-web: an approval that let nobody in is still noted: {error}"
                        );
                    }
                }
                return Err(OpenError::Sessions(error));
            }
        };
        if record.principal.role == Role::Operator {
            self.administrator_entered().await;
        }
        Ok((record, secret))
    }

    /// The first day of the device that the approval `id` let in, while it
    /// lasts at `now`: of what came of it, as of the device itself.
    async fn first_day_under(&self, id: &str, now: u64) -> Option<FirstDay> {
        let one = match self.approvals()?.given(id, now).await {
            Ok(given) => given?,
            Err(error) => {
                eprintln!("paapeos-web: whose device this is could not be read: {error}");
                return Some(FirstDay { since: now });
            }
        };
        match self.record_of(&one.session).await {
            Some(record) => FirstDay::of(&record, now),
            // Signed out for good since: nothing says that it had none.
            None => Some(FirstDay { since: one.at }),
        }
    }

    /// The live browser session a cookie value names, at `now`, with the
    /// principal the configuration gives it today. A session whose token is
    /// gone, was replaced or changed role is ended here, and recorded.
    pub(crate) async fn resume(&self, cookie: &str, now: u64) -> Option<Resumed> {
        let (id, secret) = split_cookie(cookie)?;
        self.resume_parts(id, secret, SessionKind::Browser, now)
            .await
    }

    /// The live session of a program's credential, sent as a bearer token,
    /// at `now`; `None` for anything else.
    pub(crate) async fn resume_credential(&self, token: &str, now: u64) -> Option<Resumed> {
        let (id, secret) = split_credential(token)?;
        self.resume_parts(id, secret, SessionKind::Device, now)
            .await
    }

    async fn resume_parts(
        &self,
        id: &str,
        secret: &str,
        kind: SessionKind,
        now: u64,
    ) -> Option<Resumed> {
        let sessions = self.sessions.as_ref()?;
        let presented = SecretDigest(digest(secret));
        let record = match sessions.check(id, &presented, now).await {
            Ok(Checked::Valid(record)) => *record,
            Ok(Checked::Invalid) => return None,
            Err(error) => {
                report(&error);
                return None;
            }
        };
        let principal = self.standing(&record, kind, now).await?;
        let csrf = self.csrf_for(&record.id)?;
        let cookie_alone = match kind {
            SessionKind::Browser => !self.just_proved(&record, now),
            _ => record.unproven,
        };
        let for_person = of_a_person(&record);
        let mut first_day = FirstDay::of(&record, now);
        // A password that was chosen on such a device does not end its day.
        // Whatever it opened is no older than the device: a day on, both are over.
        let young = now < record.created_at.saturating_add(FIRST_DAY);
        if let Some(id) = record.password_of.as_ref().filter(|_| young) {
            first_day = self.first_day_under(id, now).await;
        }
        let grant =
            (kind == SessionKind::Device && !for_person && !record.reads.is_empty()).then(|| {
                OwnGrant {
                    person: paapeos_core::credentials::holder(&record.principal.name).to_string(),
                    reads: record.reads,
                }
            });
        Some(Resumed {
            principal,
            id: record.id,
            csrf,
            kind,
            remember: record.remember,
            for_person,
            cookie_alone,
            grant,
            first_day,
            presented,
        })
    }

    /// Who the live session `record` is of at `now`, when what holds it is
    /// a `kind`. One whose token is gone, was replaced or changed role, or
    /// whose person left, is ended here, and recorded.
    async fn standing(
        &self,
        record: &SessionRecord,
        kind: SessionKind,
        now: u64,
    ) -> Option<Principal> {
        if record.kind != kind {
            // A browser's secret sent as a credential, or the reverse.
            return None;
        }
        match self.still_valid(record, now) {
            Ok(principal) => Some(principal),
            Err(reason) => {
                if let Err(error) = self.sessions.as_ref()?.refuse(record, &reason, now).await {
                    report(&error);
                }
                None
            }
        }
    }

    /// Who the session `id` is of, when it lives at `now`, for a pass to an
    /// application (ADR 85): the checks of [`resume`](Self::resume)
    /// without the secret, which is neither presented nor replaced. It
    /// counts as a use of the session. With them, whether the device is
    /// remembered: what it is given then outlives its closing. The session is
    /// a browser's or that of an application on the person's own device: a
    /// program that acts for somebody passes nowhere as them.
    pub(crate) async fn behind_a_pass(&self, id: &str, now: u64) -> Option<(Principal, bool)> {
        let sessions = self.sessions.as_ref()?;
        let record = match sessions.live(id, now).await {
            Ok(record) => record?,
            Err(error) => {
                report(&error);
                return None;
            }
        };
        if record.kind != SessionKind::Browser && !of_a_person(&record) {
            return None;
        }
        let principal = self.standing(&record, record.kind, now).await?;
        if let Err(error) = sessions.touch(&record, now).await {
            report(&error);
        }
        Some((principal, record.remember))
    }

    /// Whether the session `id`, which a request already proved it holds,
    /// is still live at `now` with its token still configured. Reads only:
    /// no secret is presented, so none is renewed or retired.
    pub(crate) async fn session_live(&self, id: &str, now: u64) -> bool {
        let Some(sessions) = self.sessions.as_ref() else {
            return false;
        };
        match sessions.live(id, now).await {
            Ok(Some(record)) => self.still_valid(&record, now).is_ok(),
            Ok(None) => false,
            Err(error) => {
                report(&error);
                false
            }
        }
    }

    /// The same for the session `id` that let a device in: one that signed
    /// out, and that its browser may open again, still stands for it.
    async fn session_kept(&self, id: &str, now: u64) -> bool {
        let Some(sessions) = self.sessions.as_ref() else {
            return false;
        };
        match sessions.kept(id, now).await {
            Ok(kept) => kept.is_some_and(|record| self.still_valid(&record, now).is_ok()),
            Err(error) => {
                report(&error);
                false
            }
        }
    }

    /// Whether the token `record` was opened with is still configured, with
    /// the same role (or the sign-in with the provider it came from is
    /// still trusted at `now`): the principal it gives now, or why not.
    fn still_valid(&self, record: &SessionRecord, now: u64) -> Result<Principal, String> {
        // What a program was granted to read ends with the access its
        // approver had then (ADR 52), however they signed in.
        if !record.reads.is_empty()
            && !self.still_the_same(&record.principal.name, record.owner_generation)
        {
            return Err(format!(
                "the access of who let \"{}\" read their things changed: its session is ended",
                record.principal.name
            ));
        }
        // By an account of a person of the roster (ADR 84): that person,
        // as if a device had been let in for them.
        if let Some(person) = self.account_holder(&record.origin) {
            let roster = self
                .roster
                .read()
                .map_err(|_| "the roster cannot be read".to_string())?;
            return as_person(record, &person, roster.get(&person));
        }
        if record.origin.starts_with(SSO_ORIGIN) {
            // Signed in with the provider: valid while single sign-on is on,
            // with the same provider, client id and role mapping, for a
            // while after that sign-in. The role was the one the provider's
            // groups gave then, and never grows.
            let trusted = match &self.sso {
                // A token given the same name later: the name now means
                // the token's holder, so the session cannot keep it.
                Some(_)
                    if self.is_token_name(paapeos_core::credentials::holder(
                        &record.principal.name,
                    )) =>
                {
                    Err("an API token now has the same name".to_string())
                }
                Some(sso) => sso.still_trusted(&record.origin, now),
                None => Err("single sign-on is off".to_string()),
            };
            return match trusted {
                Ok(()) => Ok(Principal {
                    name: record.principal.name.clone(),
                    role: record.principal.role.min(record.origin_role),
                }),
                Err(why) => Err(format!(
                    "{why}: the session of \"{}\" opened with the provider is ended",
                    record.principal.name
                )),
            };
        }
        // A device let in for a person (ADR 44): it lives while that person
        // is in the roster with the same role.
        if record.origin.starts_with(PERSON_ORIGIN) {
            let Some((person, generation)) = paapeos_core::roster::person_of_origin(&record.origin)
            else {
                return Err("a device let in for a person no origin names".to_string());
            };
            let roster = self
                .roster
                .read()
                .map_err(|_| "the roster cannot be read".to_string())?;
            // Someone added again under a freed name is another person.
            if roster
                .access_generation(person)
                .is_some_and(|now| now != generation)
            {
                return Err(format!(
                    "\"{person}\" was removed and added again: the devices of the one before are ended"
                ));
            }
            return as_person(record, person, roster.get(person));
        }
        // A program approved from another device acts as
        // `<approver>/<program>`: it lives as long as its approver's token.
        let name = paapeos_core::credentials::holder(&record.principal.name);
        let Some(token) = self
            .tokens
            .iter()
            .find(|token| token.principal.name == name)
        else {
            return Err(format!(
                "the token \"{name}\" is no longer in the configuration: its sessions are ended"
            ));
        };
        if self.token_origin(token) != record.origin {
            return Err(format!(
                "the token \"{name}\" was replaced in the configuration: the sessions opened with the old one are ended"
            ));
        }
        let Some(holder) = self.holder_of(token) else {
            return Err(format!(
                "\"{name}\" is no longer a user of this server: their sessions are ended"
            ));
        };
        if holder.role != record.origin_role {
            return Err(format!(
                "the token \"{name}\" is now {}, not {}: its sessions are ended",
                holder.role.slug(),
                record.origin_role.slug()
            ));
        }
        Ok(Principal {
            name: record.principal.name.clone(),
            role: record.principal.role.min(holder.role),
        })
    }

    /// Records that `session` was used by a request that arrived at `now`,
    /// and returns the cookie to send when its secret was replaced.
    pub(crate) async fn renew(&self, session: &Resumed, now: u64) -> Option<SessionCookie> {
        let sessions = self.sessions.as_ref()?;
        let fresh = random_hex::<32>().ok()?;
        let renewal = sessions
            .renew(
                &session.id,
                &session.presented,
                &SecretDigest(digest(&fresh)),
                now,
            )
            .await;
        match renewal {
            // Only a browser's secret is replaced, and only it has a cookie.
            Ok(Renewal::Issued { expires_at }) if session.kind == SessionKind::Browser => {
                Some(SessionCookie {
                    value: format!("{}.{fresh}", session.id),
                    max_age: expires_at.saturating_sub(now),
                    persistent: session.remember,
                })
            }
            Ok(Renewal::Issued { .. } | Renewal::Recorded | Renewal::Unchanged) => None,
            Err(error) => {
                report(&error);
                None
            }
        }
    }

    /// Ends the session `id`: its holder signed out.
    pub(crate) async fn end_session(&self, id: &str) {
        let Some(sessions) = &self.sessions else {
            return;
        };
        if let Some(devices) = &self.devices {
            devices.signed_out(id).await;
        }
        if let Err(error) = sessions.end(id, time::now_unix()).await {
            report(&error);
        }
    }

    /// Records that a token, session or credential sent from `place` was
    /// refused, within limits.
    pub(crate) async fn refused_sign_in(&self, place: &str) {
        if let Some(sessions) = &self.sessions {
            sessions.refused(place, time::now_unix()).await;
        }
    }

    /// The same of a name and a password (ADR 89).
    pub(crate) async fn refused_password(&self, place: &str) {
        if let Some(sessions) = &self.sessions {
            sessions.refused_password(place, time::now_unix()).await;
        }
    }

    /// The same of a code of a second factor (ADR 90).
    pub(crate) async fn refused_code(&self, place: &str) {
        if let Some(sessions) = &self.sessions {
            sessions.refused_code(place, time::now_unix()).await;
        }
    }

    /// For the browser session `id` opened with the provider: whether it is
    /// fresh at `now` (may grant operator), and whether it is remembered.
    /// `None` for any other session.
    pub(crate) async fn provider_session(&self, id: &str, now: u64) -> Option<ProviderSession> {
        let sso = self.sso.as_ref()?;
        let record = self.sso_session(id).await?;
        let person = self.account_holder(&record.origin);
        Some(ProviderSession {
            fresh: record.approved_from.is_none() && sso.fresh(&record.origin, now),
            remember: record.remember,
            proof: match sso.config().confirm {
                // While the provider does not answer, its button stays, and
                // says so.
                Confirm::Authentication if sso.says_when(now).await == Ok(false) => None,
                proof => Some(proof),
            },
            token: person
                .is_some_and(|name| self.roster().get(&name).is_some_and(|person| person.token)),
        })
    }

    /// The browser session `id`, when the provider opened it.
    async fn sso_session(&self, id: &str) -> Option<SessionRecord> {
        let record = self.sessions.as_ref()?.session(id).await.ok()??;
        (record.origin.starts_with(SSO_ORIGIN) && record.kind == SessionKind::Browser)
            .then_some(record)
    }

    /// The origin of the browser session `id`, when the provider opened it:
    /// what a confirmation there is held against.
    pub(crate) async fn sso_origin(&self, id: &str) -> Option<String> {
        self.sso_session(id).await.map(|record| record.origin)
    }

    /// The person of the roster whose session has `origin`, by an account
    /// of theirs at the provider.
    fn account_holder(&self, origin: &str) -> Option<String> {
        self.sso.as_ref()?.person_of(origin)
    }

    /// Adds single sign-on: people may then sign in with the provider, those
    /// of the roster with their accounts there. Call
    /// [`Sso::recall_accounts`] before, or none of them is known.
    #[must_use]
    pub fn with_sso(mut self, sso: Sso) -> Auth {
        self.sso = Some(Arc::new(sso.with_roster(self.roster.clone())));
        self
    }

    /// The button the provider prescribes, when it does.
    pub(crate) fn sso_button(&self) -> Option<paapeos_core::identity::ProviderButton> {
        self.sso.as_ref()?.button()
    }

    /// Who, of the operators of `roster`, can sign in with the provider: a
    /// person whose account was signed in with before (ADR 84).
    #[must_use]
    pub fn operators_linked(&self, roster: &Roster) -> Vec<String> {
        self.sso
            .as_ref()
            .map(|sso| sso.operators_linked(roster))
            .unwrap_or_default()
    }

    /// The single sign-on use case, when it is on.
    #[must_use]
    pub fn sso(&self) -> Option<&Sso> {
        self.sso.as_deref()
    }

    /// The provider's name for the sign-in button, when single sign-on is
    /// on.
    #[must_use]
    pub fn sso_name(&self) -> Option<&str> {
        self.sso.as_ref().and(self.sso_name.as_deref())
    }

    /// Whether `name` is the name of a configured API token or of a person
    /// of the roster (ADR 44): a person signed in with the provider, and a
    /// program's credential, may not take it.
    #[must_use]
    pub fn is_token_name(&self, name: &str) -> bool {
        self.tokens.iter().any(|token| token.principal.name == name)
            || self
                .roster
                .read()
                .is_ok_and(|roster| roster.get(name).is_some())
    }

    /// Opens a browser session for someone the provider signed in, on the
    /// device a `User-Agent` describes.
    pub(crate) async fn open_sso_session(
        &self,
        signed_in: &SignedIn,
        user_agent: &str,
    ) -> Result<SessionCookie, OpenError> {
        let now = time::now_unix();
        let (record, secret) = self
            .open(
                |id, secret| {
                    NewSession::browser(
                        id,
                        secret,
                        signed_in.principal.clone(),
                        signed_in.origin.clone(),
                        device_label(user_agent),
                        signed_in.remember,
                    )
                },
                now,
            )
            .await?;
        // Signing in shows they are still there: what rests on that is
        // extended. A failure leaves the ends as they were, and the next
        // sign-in tries again.
        if let (Some(credentials), Some(person)) = (
            &self.credentials,
            paapeos_app::sso::identity(&signed_in.origin),
        ) {
            if let Err(error) = credentials
                .renew_sso(&person, &signed_in.principal, now)
                .await
            {
                eprintln!("paapeos-web: extending credentials: {error}");
            }
        }
        Ok(SessionCookie {
            value: format!("{}.{secret}", record.id),
            max_age: self.policy.kept_until(&record).saturating_sub(now),
            persistent: record.remember,
        })
    }

    /// Ends the sessions a provider's back-channel logout names, recorded as
    /// ended by the provider. Returns how many.
    pub(crate) async fn end_by_provider(&self, target: &LogoutTarget) -> usize {
        let Some(sessions) = &self.sessions else {
            return 0;
        };
        match sessions
            .end_where(
                |record| target.matches(&record.origin),
                "identity provider",
                "signed out at the identity provider",
                time::now_unix(),
            )
            .await
        {
            Ok(count) => count,
            Err(error) => {
                report(&error);
                0
            }
        }
    }

    /// Signs the holder of the session `id` out of this browser. A remembered
    /// one is locked, and the cookie to send holds the only secret that opens
    /// it again: it is kept, and what it approved still ends with it when it
    /// is revoked. Any other ends, and there is none.
    pub(crate) async fn sign_out(&self, id: &str) -> Option<SessionCookie> {
        let sessions = self.sessions.as_ref()?;
        let now = time::now_unix();
        let Ok(fresh) = random_hex::<32>() else {
            // Nothing to lock it with: it ends.
            self.end_session(id).await;
            return None;
        };
        match sessions
            .sign_out(id, &SecretDigest(digest(&fresh)), now)
            .await
        {
            Ok(SignedOut::Locked { expires_at }) => Some(SessionCookie {
                value: format!("{id}.{fresh}"),
                max_age: expires_at.saturating_sub(now),
                persistent: true,
            }),
            Ok(SignedOut::Ended) => {
                if let Some(devices) = &self.devices {
                    devices.signed_out(id).await;
                }
                None
            }
            Err(error) => {
                report(&error);
                None
            }
        }
    }

    /// The signed-out session this browser's `cookie` names: who and which
    /// device, for the page that opens it again. It identifies nobody.
    pub(crate) async fn known(&self, cookie: &str) -> Known {
        let (Some(sessions), Some((id, secret))) = (&self.sessions, split_cookie(cookie)) else {
            return Known::Nobody;
        };
        let now = time::now_unix();
        let presented = SecretDigest(digest(secret));
        if let Ok(Some(record)) = sessions.undone(id, &presented, now, true).await {
            return Known::Undone {
                name: record.principal.name,
            };
        }
        // What is over is removed by the look itself: its name is read first.
        let over = match sessions.session(id).await {
            Ok(Some(record))
                if record.remember && paapeos_app::sessions::holds(&record, &presented, now) =>
            {
                Known::Over {
                    name: paapeos_core::credentials::holder(&record.principal.name).to_string(),
                }
            }
            _ => Known::Nobody,
        };
        let record = match sessions.locked(id, &presented, now).await {
            Ok(Some(record)) => record,
            Ok(None) => return over,
            Err(error) => {
                report(&error);
                return Known::Nobody;
            }
        };
        let name = paapeos_core::credentials::holder(&record.principal.name).to_string();
        match (self.still_valid(&record, now), self.csrf_for(&record.id)) {
            (Ok(principal), Some(csrf)) => Known::Locked(Box::new(Locked {
                name,
                role: principal.role,
                device: record.device,
                id: record.id,
                csrf,
            })),
            (Err(reason), _) => {
                if let Err(error) = sessions.refuse(&record, &reason, now).await {
                    report(&error);
                }
                over
            }
            (Ok(_), None) => Known::Nobody,
        }
    }

    /// Opens the signed-out session of `cookie` again, for the browser that
    /// holds it: the cookie to send, with a new secret. `Ok(None)` when it
    /// is open already.
    pub(crate) async fn unlock(&self, cookie: &str) -> Result<Option<SessionCookie>, OpenError> {
        let sessions = self.sessions.as_ref().ok_or(OpenError::Unavailable)?;
        let (id, secret) = split_cookie(cookie).ok_or(OpenError::Unavailable)?;
        let fresh = random_hex::<32>().map_err(|_| OpenError::NoRandomness)?;
        let now = time::now_unix();
        // Before it is open: a code typed before it was signed out lets
        // nobody into an application (ADR 85).
        if let Some(openid) = &self.openid {
            openid.forget(id);
        }
        if let Some(factors) = &self.second_factors {
            factors.forget_proved(id);
        }
        let unlocked = sessions
            .unlock(
                id,
                &SecretDigest(digest(secret)),
                &SecretDigest(digest(&fresh)),
                now,
            )
            .await
            .map_err(OpenError::Sessions)?;
        match unlocked {
            Unlocked::Open(record) => Ok(Some(SessionCookie {
                value: format!("{id}.{fresh}"),
                max_age: self.policy.kept_until(&record).saturating_sub(now),
                persistent: true,
            })),
            Unlocked::Already => Ok(None),
            Unlocked::Gone => Err(OpenError::Unavailable),
        }
    }

    /// Ends the session this browser had before another one was opened in it:
    /// left behind, a copy of its cookie would work on, and its owner would
    /// never present it again for the copy to be found out. Signed out and
    /// kept, or open.
    pub(crate) async fn replace_session(&self, caller: &Caller, cookie: Option<&str>) {
        if let (Via::Session, Some(old)) = (caller.via, &caller.session) {
            self.end_session(old).await;
        } else if let Some(cookie) = cookie {
            if let Known::Locked(known) = self.known(cookie).await {
                self.end_session(&known.id).await;
            }
        }
    }

    /// The live sessions `viewer` may see.
    pub(crate) async fn list(&self, viewer: &Principal) -> Result<Vec<SessionRecord>, String> {
        match &self.sessions {
            Some(sessions) => sessions
                .list(viewer, time::now_unix())
                .await
                .map(|records| {
                    records
                        .into_iter()
                        .filter(|record| self.still_valid(record, time::now_unix()).is_ok())
                        .collect()
                })
                .map_err(|error| error.to_string()),
            None => Ok(Vec::new()),
        }
    }

    /// Revokes the session `id` for `by`; `Ok(None)` when `by` sees no such
    /// session.
    pub(crate) async fn revoke(
        &self,
        by: &Principal,
        id: &str,
    ) -> Result<Option<AuditEvent>, SessionError> {
        let _alone = self.letting_in.write().await;
        match &self.sessions {
            Some(sessions) => sessions.revoke(by, id, time::now_unix()).await,
            None => Ok(None),
        }
    }

    /// Ends every session `by` may see except `keep`, the one that asks.
    pub(crate) async fn revoke_idle(
        &self,
        by: &Principal,
        keep: Option<&str>,
    ) -> Result<usize, SessionError> {
        let _alone = self.letting_in.write().await;
        match &self.sessions {
            Some(sessions) => sessions.revoke_idle(by, keep, time::now_unix()).await,
            None => Ok(0),
        }
    }

    /// Whether a device can sign in by being approved from another one.
    #[must_use]
    pub fn has_device_login(&self) -> bool {
        self.devices.is_some() && self.sessions.is_some()
    }

    /// Whether the browser that sends `headers` was let in by an approval
    /// undone since. It is told by its sign-in page, later.
    pub(crate) async fn was_undone(&self, headers: &axum::http::HeaderMap) -> bool {
        let (Some(sessions), Some((id, secret))) = (
            &self.sessions,
            crate::session_cookie(headers).and_then(split_cookie),
        ) else {
            return false;
        };
        let presented = SecretDigest(digest(secret));
        let undone = sessions
            .undone(id, &presented, time::now_unix(), false)
            .await;
        matches!(undone, Ok(Some(_)))
    }

    /// Whether the session `id` of a browser is remembered on its device, and
    /// so kept when its holder signs out; and whether an approval let it in
    /// within the last hour.
    pub(crate) async fn standing_of(&self, id: &str) -> (bool, bool) {
        let Some(sessions) = &self.sessions else {
            return (false, false);
        };
        match sessions.session(id).await {
            Ok(Some(record)) => (
                record.remember && sessions.persistent(),
                record.approval.is_some()
                    && time::now_unix().saturating_sub(record.created_at) < 3600,
            ),
            _ => (false, false),
        }
    }

    /// Shows an address for another device of `principal`, on their session:
    /// its marker (ADR 86).
    pub(crate) fn offer_device(
        &self,
        principal: &Principal,
        session: &str,
    ) -> Result<String, DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        if principal.role.may_read() {
            FirstDay::over()
                .map_err(|day| DeviceLoginError::Refused(DeviceError::FirstDay(day)))?;
        }
        let mut random = [0u8; 2];
        getrandom::fill(&mut random).map_err(|_| DeviceLoginError::NoRandomness)?;
        Ok(devices.offer(&principal.name, session, random, time::now_unix()))
    }

    /// Whose device opens the address with `marker`, while it lasts.
    pub(crate) fn offer_of(&self, marker: &str) -> Option<String> {
        self.devices.as_ref()?.offer_of(marker, time::now_unix())
    }

    /// Whether the address `session` shows was opened by two devices; `None`
    /// when it shows none.
    pub(crate) fn offer_contested(&self, session: &str) -> Option<bool> {
        let offered = self
            .devices
            .as_ref()?
            .offered_on(session, time::now_unix())?;
        Some(offered.contested)
    }

    /// Ends the address `session` shows.
    pub(crate) fn end_offer(&self, session: &str) {
        if let Some(devices) = &self.devices {
            devices.end_offer(session);
        }
    }

    /// The approvals of the last day `viewer` may undo, the newest first:
    /// collected by their device already, or not yet.
    pub(crate) async fn let_in(&self, viewer: &Principal) -> Vec<LetIn> {
        let now = time::now_unix();
        let mut all = Vec::new();
        if let Some(devices) = &self.devices {
            for grant in devices.approved(viewer, now).await {
                all.push(LetIn {
                    approval: grant.approval,
                    name: grant.principal.name,
                    role: grant.principal.role,
                    device: grant.device,
                    at: now,
                    session: None,
                });
            }
        }
        match self.given(now).await {
            Ok(mut given) => {
                given.sort_by_key(|one| std::cmp::Reverse(one.at));
                let theirs = given.iter().filter(|one| one.may_be_undone_by(viewer));
                all.extend(theirs.map(LetIn::given));
            }
            Err(error) => report(&error),
        }
        all
    }

    fn approvals(&self) -> Option<Approvals> {
        self.state.clone().map(Approvals::new)
    }

    /// The approvals that can be undone at `now`: those that were noted, and
    /// those that only their sessions tell of, from before they were.
    async fn given(&self, now: u64) -> Result<Vec<Given>, SessionError> {
        let failed =
            |error: paapeos_core::ports::ProviderError| SessionError::Store(error.to_string());
        let mut given = match self.approvals() {
            Some(approvals) => approvals.standing(now).await.map_err(failed)?,
            None => Vec::new(),
        };
        if let Some(sessions) = &self.sessions {
            for record in sessions.let_in(&everyone(), now).await? {
                let known = given.iter().any(|one| one.session == record.id);
                given.extend(Given::of(&record).filter(|_| !known));
            }
        }
        Ok(given)
    }

    /// Takes back one approval and what came of it, by the word of `by`: the
    /// password chosen under it, its session with those that the password
    /// opened, the credentials issued from one of those, and what was given
    /// from one and nobody used yet. What could not be recorded is put in
    /// `wrong`, and stops nothing; whose password or second factor was taken,
    /// in `lost`.
    /// Returns the users that these approvals and invitations created.
    async fn undo_one(
        &self,
        by: &str,
        one: &Given,
        now: u64,
        wrong: &mut Option<SessionError>,
        lost: &mut Vec<Lost>,
    ) -> Result<Vec<(String, Role)>, SessionError> {
        let sessions = self
            .sessions
            .as_ref()
            .ok_or_else(|| SessionError::Store("no sessions are kept".into()))?;
        // The word is theirs, and the server carries it out.
        let acting = Principal {
            name: by.to_string(),
            role: Role::Operator,
        };
        let id = one.approval.id.as_str();
        // Until a look finds nothing: what was on its way during one is found
        // by the next.
        let mut more = true;
        while more {
            // The password before what it opened: a sign-in looks at it again
            // once its session is open.
            let password = self.take_back_password(by, one, now, wrong).await?;
            let second = self.take_back_second_factor(by, one, now, wrong).await?;
            more = password || second;
            for (taken, what) in [
                (password, LostWhat::Password),
                (second, LostWhat::SecondFactor),
            ] {
                if taken {
                    lost.push(Lost {
                        what,
                        user: one.user().to_string(),
                        device: one.device.clone(),
                    });
                }
            }
            match sessions.undo(&acting, id, now).await {
                Ok(ended) => more |= ended.is_some(),
                Err(error) => note(wrong, error)?,
            }
            // Also those signed out, which their device may open again.
            for record in sessions.list(&everyone(), now).await? {
                if record.came_of() != Some(id) {
                    continue;
                }
                match sessions.revoke(&acting, &record.id, now).await {
                    Ok(Some(done)) => match done.outcome {
                        AuditOutcome::Failed(why) => return Err(SessionError::Store(why)),
                        _ => more = true,
                    },
                    Ok(None) => {}
                    Err(error) => note(wrong, error)?,
                }
            }
        }
        // One that is being issued looks again whether its session lives.
        if let Some(credentials) = &self.credentials {
            match credentials.take_back(by, id, now).await {
                Ok(_) => {}
                Err(CredentialError::NotAudited(error)) => {
                    note(wrong, SessionError::NotAudited(error))?;
                }
                Err(error) => return Err(SessionError::Store(error.to_string())),
            }
        }
        let mut made = Vec::new();
        if one.approval.made {
            made.push((one.name.clone(), one.role));
        }
        if let Some(devices) = &self.devices {
            let (taken, recorded) = devices.take_back(by, id, now).await;
            let created = taken.into_iter().filter(|grant| grant.approval.made);
            made.extend(created.map(|grant| (grant.principal.name, grant.principal.role)));
            if let Err(error) = recorded {
                note(wrong, SessionError::NotAudited(error.to_string()))?;
            }
        }
        Ok(made)
    }

    /// Takes back the password chosen under the approval `one`: whether there
    /// was one.
    async fn take_back_password(
        &self,
        by: &str,
        one: &Given,
        now: u64,
        wrong: &mut Option<SessionError>,
    ) -> Result<bool, SessionError> {
        let Some(passwords) = &self.passwords else {
            return Ok(false);
        };
        let (taken, recorded) = passwords
            .take_back(by, one.user(), &one.approval.id, now)
            .await
            .map_err(|error| SessionError::Store(error.to_string()))?;
        if let Err(error) = recorded {
            note(wrong, SessionError::NotAudited(error.to_string()))?;
        }
        Ok(taken)
    }

    /// Takes back the approval `id` for `by` (ADR 86), and what came of it:
    /// its device is out, with the password chosen on it and whatever that
    /// opened (ADR 89), and so is every device let in from one of those, with
    /// what came of it in turn, whoever it is of. Whatever else its user did
    /// stays. `None` when there is nothing to undo. An undoing that failed can
    /// be done again. Whose password or second factor was taken is put in
    /// `lost`, also when it failed after that: they are told.
    pub(crate) async fn undo(
        &self,
        by: &Principal,
        id: &str,
        lost: &mut Vec<Lost>,
    ) -> Result<Option<Undone>, SessionError> {
        let Some(devices) = &self.devices else {
            return Ok(None);
        };
        let _alone = self.letting_in.write().await;
        let now = time::now_unix();
        // Its device did not collect it yet: nothing came of it.
        if let Some(grant) = devices
            .undo(by, id, now)
            .await
            .map_err(|error| SessionError::NotAudited(error.to_string()))?
        {
            let one = LetIn {
                approval: grant.approval,
                name: grant.principal.name,
                role: grant.principal.role,
                device: grant.device,
                at: now,
                session: None,
            };
            let made = one.approval.made.then_some((one.name.clone(), one.role));
            let made = made.into_iter().collect();
            return Ok(Some(Undone { one, made }));
        }
        let given = self.given(now).await?;
        let theirs = |one: &&Given| one.approval.id == id && one.may_be_undone_by(by);
        let Some(first) = given.iter().find(theirs) else {
            return Ok(None);
        };
        // Refused before anything is taken.
        if let Some(day) = FirstDay::of_caller().filter(|day| first.at < day.since) {
            return Err(SessionError::FirstDay(day));
        }
        let mut wrong = None;
        let mut made = Vec::new();
        let mut undone = vec![first];
        let mut at = 0;
        while let Some(&one) = undone.get(at) {
            let created = self.undo_one(&by.name, one, now, &mut wrong, lost);
            made.extend(created.await?);
            let its = |next: &&Given| next.approval.came_of.as_ref() == Some(&one.approval.id);
            let new = |next: &&Given| !undone.contains(next);
            let more: Vec<&Given> = given.iter().filter(its).filter(new).collect();
            undone.extend(more);
            at += 1;
        }
        if let Some(error) = wrong {
            return Err(error);
        }
        if let Some(approvals) = self.approvals() {
            // The one that names them all last.
            for one in undone.iter().rev() {
                let forgotten = approvals.forget(&one.approval.id).await;
                forgotten.map_err(|error| SessionError::Store(error.to_string()))?;
            }
        }
        let one = LetIn::given(first);
        Ok(Some(Undone { one, made }))
    }

    /// Whether the person `name`, let in with `role`, has nothing here but
    /// that: no device, let in or about to be, no credential, invitation,
    /// account at the provider or section, and the same role.
    pub(crate) async fn has_nothing_else(&self, name: &str, role: Role) -> bool {
        let roster = self.roster();
        let Some(person) = roster.get(name) else {
            return false;
        };
        let everyone = Principal {
            name: String::new(),
            role: Role::Operator,
        };
        let theirs = |holder: &str| paapeos_core::credentials::holder(holder) == name;
        let device = match self.list(&everyone).await {
            Ok(records) => records.iter().any(|one| theirs(&one.principal.name)),
            Err(_) => true,
        };
        let credential = match &self.credentials {
            None => false,
            Some(_) => match self.credentials(&everyone, false).await {
                Ok(records) => records.iter().any(|one| theirs(&one.owner)),
                Err(_) => true,
            },
        };
        let coming = match &self.devices {
            Some(devices) => devices.approved(&everyone, time::now_unix()).await,
            None => Vec::new(),
        };
        let coming = coming.iter().any(|one| theirs(&one.principal.name));
        let invited = self
            .invitations()
            .await
            .iter()
            .any(|one| one.person == name);
        person.role == role
            && !person.token
            && person.sees.is_empty()
            && person.accounts.is_empty()
            && !device
            && !coming
            && !credential
            && !invited
    }

    /// The invitations for people that wait, for an operator's shell.
    pub(crate) async fn invitations(&self) -> Vec<InvitationWaiting> {
        match &self.devices {
            Some(devices) => devices.invitations(time::now_unix()).await,
            None => Vec::new(),
        }
    }

    /// Ends the invitation `id` before it is used.
    pub(crate) async fn cancel_invitation(
        &self,
        by: &Principal,
        id: &str,
    ) -> Result<Option<InvitationWaiting>, DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        devices
            .cancel_invitation(by, id, time::now_unix())
            .await
            .map_err(DeviceLoginError::Refused)
    }

    /// The name people read of whom the invitation `ticket` is for, asked
    /// from `place`: `Some(None)` for any ticket that is not live, and `None`
    /// when `place` asked too often. Nothing is spent or recorded.
    pub(crate) async fn invited_name(&self, ticket: &str, place: &str) -> Option<Option<String>> {
        let Some(devices) = &self.devices else {
            return Some(None);
        };
        if !devices.may_ask_for_application(place) {
            return None;
        }
        if !Self::ticket_shape(ticket) {
            return Some(None);
        }
        let roster = self.roster();
        let standing = |name: &str| {
            roster
                .get(name)
                .map(|person| (person.role, person.access_generation))
        };
        let secret = SecretDigest(digest(ticket));
        let name = devices
            .invited_name(&secret, &standing, time::now_unix())
            .await;
        Some(name.map(|name| paapeos_app::people::Directory::shown_name(self, &name)))
    }

    /// Whether the device of `session` never answers requests, as its holder
    /// wants.
    pub(crate) async fn never_approves(&self, session: &str) -> bool {
        match &self.sessions {
            Some(sessions) => match sessions.session(session).await {
                Ok(record) => record.is_none_or(|record| record.never_approves),
                Err(_) => true,
            },
            None => true,
        }
    }

    /// Keeps whether the device of `session` answers requests.
    pub(crate) async fn set_never_approves(
        &self,
        session: &str,
        never: bool,
    ) -> Result<(), SessionError> {
        match &self.sessions {
            Some(sessions) => sessions.set_never_approves(session, never).await,
            None => Ok(()),
        }
    }

    /// How many devices `principal` is signed in on, this one included.
    pub(crate) async fn devices_of(&self, principal: &Principal) -> usize {
        self.list(principal).await.map_or(0, |records| {
            records
                .iter()
                .filter(|record| record.principal.name == principal.name)
                .count()
        })
    }

    /// Records a device asking to sign in, at `now`.
    pub(crate) async fn request_device(
        &self,
        ask: NewAsk,
        now: u64,
    ) -> Result<DeviceCode, DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        if self.sessions.is_none() {
            return Err(DeviceLoginError::Unavailable);
        }
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(|_| DeviceLoginError::NoRandomness)?;
        let user_code = device_login::user_code(&random).ok_or(DeviceLoginError::NoRandomness)?;
        getrandom::fill(&mut random).map_err(|_| DeviceLoginError::NoRandomness)?;
        let id = random_hex::<16>().map_err(|_| DeviceLoginError::NoRandomness)?;
        let secret = random_hex::<32>().map_err(|_| DeviceLoginError::NoRandomness)?;
        let ticket = devices
            .request(
                DeviceRequest {
                    id: id.clone(),
                    secret: SecretDigest(digest(&secret)),
                    user_code: user_code.clone(),
                    kind: ask.kind,
                    device: ask.device,
                    from: ask.from,
                    place: ask.place,
                    name: ask.name,
                    inside: ask.inside,
                    setup: self.in_setup(),
                    by_server: ask.by_server,
                    random,
                    marker: ask.marker,
                },
                now,
            )
            .await
            .map_err(DeviceLoginError::Refused)?;
        Ok(DeviceCode {
            device_code: format!("{id}.{secret}"),
            user_code: device_login::format_user_code(&user_code),
            verification: ticket.verification,
            expires_in: ticket.expires_at.saturating_sub(now),
            interval: ticket.interval,
        })
    }

    /// How the request of the browser that holds `device_code` stands.
    pub(crate) async fn asking(&self, device_code: &str) -> Option<Asking> {
        let (id, secret) = split_cookie(device_code)?;
        self.devices
            .as_ref()?
            .asking(id, &SecretDigest(digest(secret)), time::now_unix())
            .await
    }

    /// The name typed for the request of the browser that holds
    /// `device_code`, and whether it asked for the server's own command, also
    /// once the request expired.
    pub(crate) async fn asked_as(&self, device_code: &str) -> Option<(String, bool)> {
        let (id, secret) = split_cookie(device_code)?;
        self.devices
            .as_ref()?
            .asked_as(id, &SecretDigest(digest(secret)))
            .await
    }

    /// The request of the browser that holds `device_code`, when its
    /// approvers may be told of it again now.
    pub(crate) async fn tell_again(&self, device_code: &str) -> Option<Waiting> {
        let (id, secret) = split_cookie(device_code)?;
        self.devices
            .as_ref()?
            .tell_again(id, &SecretDigest(digest(secret)), time::now_unix())
            .await
    }

    /// The ids of the requests `viewer` may still answer, for what their
    /// notices say.
    pub(crate) async fn waiting_for(&self, viewer: Option<&Principal>) -> Vec<String> {
        match viewer {
            Some(viewer) => {
                let waiting = self.requests_for(viewer).await;
                waiting.into_iter().map(|one| one.id).collect()
            }
            None => Vec::new(),
        }
    }

    /// The requests `viewer` may answer without having been given their
    /// code, the newest first: every one for an administrator, and for
    /// anybody else those that name them.
    pub(crate) async fn requests_for(&self, viewer: &Principal) -> Vec<Waiting> {
        let Some(devices) = &self.devices else {
            return Vec::new();
        };
        let mut waiting = devices.waiting_now(time::now_unix()).await;
        waiting.retain(|request| {
            viewer.role.may_act() || (viewer.role.for_people() && self.means(&request.name, viewer))
        });
        waiting
    }

    /// Whether the name typed on a device is `principal`'s own.
    pub(crate) fn means(&self, typed: &str, principal: &Principal) -> bool {
        match self.roster().called(typed) {
            Some(person) => person.name == principal.name,
            None => typed.trim().to_lowercase() == principal.name.to_lowercase(),
        }
    }

    /// The request `reference` names, for who answers it now: the answer is
    /// counted, so this is only when it names none.
    pub(crate) async fn answered_device(
        &self,
        viewer: &Principal,
        reference: &str,
    ) -> Result<Option<Waiting>, DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        match devices.found_again(reference, time::now_unix()).await {
            Some(waiting) => Ok(Some(waiting)),
            None => self.lookup_device(viewer, reference).await,
        }
    }

    /// Gives up the request of the browser that holds `device_code`.
    pub(crate) async fn withdraw_device(&self, device_code: &str) -> Result<(), DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        let Some((id, secret)) = split_cookie(device_code) else {
            return Ok(());
        };
        devices
            .withdraw(id, &SecretDigest(digest(secret)), time::now_unix())
            .await
            .map_err(DeviceLoginError::Refused)
    }

    /// The request waiting with the user code `code`, for `viewer` to
    /// decide on.
    pub(crate) async fn lookup_device(
        &self,
        viewer: &Principal,
        code: &str,
    ) -> Result<Option<Waiting>, DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        let now = time::now_unix();
        devices
            .lookup(viewer, code, now)
            .await
            .map_err(DeviceLoginError::Refused)
    }

    /// The holder of the browser session `session`, as an approver, while it
    /// lives: a request may be on its way when it ends.
    async fn approver(
        &self,
        principal: &Principal,
        session: &str,
    ) -> Result<Approver, DeviceLoginError> {
        let ended = || DeviceError::NotAllowed("the session that answers has ended".to_string());
        let now = time::now_unix();
        let record = self
            .sessions
            .as_ref()
            .ok_or(DeviceLoginError::Unavailable)?
            .live(session, now)
            .await
            .map_err(DeviceLoginError::Sessions)?
            .filter(|record| self.still_valid(record, now).is_ok())
            .ok_or_else(|| DeviceLoginError::Refused(ended()))?;
        let proved = self.just_proved(&record, now);
        Ok(Approver {
            came_of: record.came_of().map(str::to_string),
            session: Some(record.id),
            principal: principal.clone(),
            origin: record.origin,
            origin_role: record.origin_role,
            device: record.device,
            by_person: record.kind == SessionKind::Browser,
            owner_generation: self.roster().access_generation(&principal.name),
            proved,
        })
    }

    /// Takes the one answer of `principal`, on the browser session `session`,
    /// to the request `reference`: a wrong one ends it (ADR 86). After a right
    /// one it is [`decided`](Self::decide_device) or given back
    /// ([`undecided_device`](Self::undecided_device)).
    pub(crate) async fn answer_device(
        &self,
        principal: &Principal,
        session: &str,
        reference: &str,
        answer: &Answer,
        role: Role,
        whom: Whom,
    ) -> Result<(), DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        let by = self.approver(principal, session).await?;
        devices
            .answer(&by, reference, answer, role, whom, time::now_unix())
            .await
            .map_err(DeviceLoginError::Refused)
    }

    /// What followed a right answer of `principal` could not be done: the
    /// request may be answered again.
    pub(crate) async fn undecided_device(&self, principal: &Principal, reference: &str) {
        if let Some(devices) = &self.devices {
            devices
                .undecided(&principal.name, reference, time::now_unix())
                .await;
        }
    }

    /// Approves or denies the request `code` names, for the browser session
    /// `session` of `principal`. An approval comes after its verification
    /// code ([`answer_device`](Self::answer_device)), which stands in the
    /// place of the approver's own proof (ADR 86).
    pub(crate) async fn decide_device(
        &self,
        principal: &Principal,
        session: &str,
        code: &str,
        decision: Decision,
        named: Named<'_>,
    ) -> Result<Option<Admitted>, DeviceLoginError> {
        let Named {
            program: name,
            person,
            notice,
            made,
        } = named;
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        let _letting_in = self.letting_in.read().await;
        let approver = self.approver(principal, session).await?;
        let person = person.map(str::trim).filter(|name| !name.is_empty());
        if let (
            Some(name),
            Decision::Approve {
                role,
                remember,
                reads,
            },
        ) = (person, &decision)
        {
            if !reads.is_empty() {
                return Err(DeviceLoginError::Refused(DeviceError::NotAllowed(
                    NOT_ANOTHERS.to_string(),
                )));
            }
            let roster = self.roster();
            let target = roster.get(name).ok_or_else(|| {
                DeviceLoginError::Refused(DeviceError::NotAllowed(format!(
                    "\"{name}\" is not a user of this server"
                )))
            })?;
            let person = Principal {
                name: name.to_string(),
                // Never more than their own.
                role: target.role.min(*role),
            };
            return devices
                .admit(
                    &approver,
                    code,
                    DeviceAdmission {
                        person: &person,
                        generation: target.access_generation,
                        identity_generation: target.generation,
                        standing: target.role,
                        remember: *remember,
                        made,
                        notice: notice.ok_or(DeviceLoginError::Unavailable)?,
                    },
                    time::now_unix(),
                )
                .await
                .map(Some)
                .map_err(DeviceLoginError::Refused);
        }
        devices
            .decide_named(&approver, code, decision, name, time::now_unix())
            .await
            .map_err(DeviceLoginError::Refused)
    }

    /// The requests that wait, for the server's own command.
    pub(crate) async fn waiting_locally(&self) -> Vec<Waiting> {
        match &self.devices {
            Some(devices) => devices.waiting_locally(time::now_unix()).await,
            None => Vec::new(),
        }
    }

    /// Takes the one answer typed at the server's own command, to the
    /// requests it `listed`, or to every one.
    pub(crate) async fn answer_locally(
        &self,
        listed: Option<&[String]>,
        answer: &str,
    ) -> Result<Waiting, DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        devices
            .answer_locally(listed, answer, time::now_unix())
            .await
            .map_err(DeviceLoginError::Refused)
    }

    /// Lets in the request `id` that the server's own command answered, for
    /// the person `name` with their own role, or with `None` as the first
    /// administrator.
    pub(crate) async fn admit_locally(
        &self,
        id: &str,
        name: Option<&str>,
    ) -> Result<Admitted, DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        let roster = self.roster();
        let person = match name {
            None if !self.in_setup() => {
                return Err(DeviceLoginError::Refused(DeviceError::NotAllowed(
                    "this server has had its first administrator".to_string(),
                )))
            }
            None => None,
            Some(name) => {
                let person = roster.get(name).ok_or_else(|| {
                    DeviceLoginError::Refused(DeviceError::NotAllowed(format!(
                        "there is no user \"{name}\""
                    )))
                })?;
                Some((
                    Principal {
                        name: person.name.clone(),
                        role: person.role,
                    },
                    person.access_generation,
                ))
            }
        };
        let person = person
            .as_ref()
            .map(|(person, generation)| (person, *generation));
        devices
            .admit_locally(id, person, time::now_unix())
            .await
            .map_err(DeviceLoginError::Refused)
    }

    /// Whether the browser that holds `device_code` was let in as the first
    /// administrator and gives a name now.
    pub(crate) async fn founding(&self, device_code: &str) -> bool {
        match (&self.devices, split_cookie(device_code)) {
            (Some(devices), Some((id, secret))) if self.in_setup() => {
                devices
                    .founding(id, &SecretDigest(digest(secret)), time::now_unix())
                    .await
            }
            _ => false,
        }
    }

    /// The turn of whoever makes the first administrator: a button pressed
    /// twice finds, the second time, that there is one.
    pub(crate) async fn turn_to_found(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.founding.lock().await
    }

    /// The first administrator is the person `name` of the roster now: opens
    /// the session of the browser that holds `device_code`.
    pub(crate) async fn founded(
        &self,
        device_code: &str,
        name: &str,
    ) -> Result<Collected, DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        let gone = || DeviceLoginError::Refused(DeviceError::NotFound);
        let (id, secret) = split_cookie(device_code).ok_or_else(gone)?;
        let roster = self.roster();
        let person = roster.get(name).ok_or_else(gone)?;
        let now = time::now_unix();
        let principal = Principal {
            name: person.name.clone(),
            role: person.role,
        };
        devices
            .founded(
                id,
                &SecretDigest(digest(secret)),
                &principal,
                person.access_generation,
                now,
            )
            .await
            .map_err(DeviceLoginError::Refused)?;
        self.collect_device(device_code, SessionKind::Browser, now)
            .await
    }

    /// Records that `actor` was refused to let a device in for `person`. Not
    /// what is refused past a limit: the limiter recorded that once.
    pub(crate) async fn admit_refused(&self, actor: &str, person: &str, error: &DeviceLoginError) {
        if matches!(
            error,
            DeviceLoginError::Refused(DeviceError::TooMany { .. })
        ) {
            return;
        }
        if let Some(devices) = &self.devices {
            devices
                .admit_refused(actor, person, &error.to_string(), time::now_unix())
                .await;
        }
    }

    pub(crate) async fn refuse_catalog_admission(&self, actor: &Principal, person: &str) {
        let error = DeviceLoginError::Refused(DeviceError::NotAllowed(
            "device admission requires personal proof on the approval route".to_string(),
        ));
        self.admit_refused(&actor.name, person, &error).await;
    }

    /// Lets in the device waiting with `code` for the person `name`, for
    /// the operator whose personal API token is `bearer`, calling from
    /// `from` (ADR 44): the terminal's `paapeos people invite`. The token
    /// itself is the approver's proof; a session's cookie, a program's
    /// credential or an agent's never is, so neither lets a device in as
    /// someone else.
    pub(crate) async fn admit_with_token(
        &self,
        bearer: &str,
        from: &str,
        name: &str,
        code: &str,
        remember: bool,
        notice: Option<&AdmissionNotice<'_>>,
    ) -> Result<Admitted, DeviceLoginError> {
        let approver = self.token_approver(bearer, from)?;
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        if self.sessions.is_none() {
            return Err(DeviceLoginError::Unavailable);
        }
        let roster = self.roster();
        let target = roster.get(name).ok_or_else(|| {
            DeviceLoginError::Refused(DeviceError::NotAllowed(format!(
                "\"{name}\" is not a user of this server"
            )))
        })?;
        let person = Principal {
            name: name.to_string(),
            role: target.role,
        };
        let notice = notice.ok_or(DeviceLoginError::Unavailable)?;
        devices
            .admit(
                &approver,
                code,
                DeviceAdmission {
                    person: &person,
                    generation: target.access_generation,
                    identity_generation: target.generation,
                    standing: target.role,
                    remember,
                    made: false,
                    notice,
                },
                time::now_unix(),
            )
            .await
            .map_err(DeviceLoginError::Refused)
    }

    /// What the device that holds `device_code` collects at `now`, as a
    /// `kind` of holder: once approved, a new session of its own.
    pub(crate) async fn collect_device(
        &self,
        device_code: &str,
        kind: SessionKind,
        now: u64,
    ) -> Result<Collected, DeviceLoginError> {
        let devices = self.devices.as_ref().ok_or(DeviceLoginError::Unavailable)?;
        let Some((id, secret)) = split_cookie(device_code) else {
            return Ok(Collected::Invalid);
        };
        let _letting_in = self.letting_in.read().await;
        let polled = devices
            .poll(id, &SecretDigest(digest(secret)), kind, now)
            .await
            .map_err(DeviceLoginError::Refused)?;
        let collecting = id.to_string();
        let grant = match polled {
            Poll::Pending { .. } => return Ok(Collected::Waiting),
            Poll::SlowDown { interval, .. } => return Ok(Collected::SlowDown { interval }),
            Poll::Founding { .. } => return Ok(Collected::Founding),
            Poll::Denied => return Ok(Collected::Denied),
            Poll::Mismatch => return Ok(Collected::Mismatch),
            Poll::Undone => return Ok(Collected::Undone),
            Poll::Expired => return Ok(Collected::Expired),
            Poll::Invalid => return Ok(Collected::Invalid),
            Poll::Approved(grant) => grant,
        };
        // What a session approved ends with it when it is revoked, found
        // copied or ended by the provider, collected or not. One that signed
        // out for good is not named any more, and a token's origin is checked
        // when the session is used.
        if let Some(session) = grant.approved_by.as_deref().filter(|by| !by.contains(':')) {
            if !self.session_kept(session, now).await {
                devices.approver_gone(&collecting, now).await;
                return Ok(Collected::Denied);
            }
        }
        // Not `open_grant`: a device let in for a person (ADR 44) keeps the
        // person's own name, and what a code approves is already named.
        let opened = self
            .open(
                |id, secret| NewSession {
                    id,
                    secret,
                    principal: grant.principal.clone(),
                    origin: grant.origin.clone(),
                    origin_role: grant.origin_role,
                    kind: grant.kind,
                    device: grant.device.clone(),
                    approved_from: Some(grant.approved_from.clone()),
                    // A device let in from Settings, with no session behind
                    // it, ends with nobody's session.
                    approved_by: grant.approved_by.clone(),
                    reads: grant.reads.clone(),
                    owner_generation: grant.owner_generation,
                    approval: Some(grant.approval.clone()),
                    password_of: None,
                    unproven: grant.unproven,
                    first_day: None,
                    remember: grant.remember,
                },
                now,
            )
            .await;
        let (record, secret) = match opened {
            Ok(opened) => {
                devices.collected(&collecting).await;
                opened
            }
            Err(error) => {
                // The approval is kept: the device collects it at its next
                // poll, once the cause (a full table, a store or audit log
                // that failed) is gone, or the request expires.
                if let OpenError::Sessions(error) = &error {
                    report(error);
                }
                return Ok(match devices.give_back(&collecting, now).await {
                    Poll::SlowDown { interval, .. } => Collected::SlowDown { interval },
                    Poll::Expired => Collected::Expired,
                    _ => Collected::Invalid,
                });
            }
        };
        Ok(Self::collected(record, secret, now))
    }

    fn collected(record: SessionRecord, secret: String, now: u64) -> Collected {
        let max_age = record.expires_at.saturating_sub(now);
        match record.kind {
            SessionKind::Device => Collected::Credential(DeviceCredential {
                access_token: format!("{DEVICE_CREDENTIAL_PREFIX}{}_{secret}", record.id),
                token_type: "Bearer".to_string(),
                expires_in: max_age,
                session: record.id,
                name: record.principal.name,
                role: record.principal.role,
            }),
            _ => Collected::Cookie(SessionCookie {
                value: format!("{}.{secret}", record.id),
                max_age,
                persistent: record.remember,
            }),
        }
    }

    /// The CSRF token of the session `id`: a keyed digest of the id, with a
    /// key made up once per process.
    fn csrf_for(&self, id: &str) -> Option<String> {
        let key = self
            .csrf_key
            .get_or_init(|| {
                let mut key = [0u8; 32];
                getrandom::fill(&mut key).ok().map(|()| key)
            })
            .as_ref()?;
        let mut hasher = Sha256::new();
        hasher.update(key);
        hasher.update(b"paapeos csrf ");
        hasher.update(id.as_bytes());
        hasher.update(key);
        Some(hex(&hasher.finalize()))
    }
}

/// Whoever may see every session.
fn everyone() -> Principal {
    Principal {
        name: String::new(),
        role: Role::Operator,
    }
}

/// Keeps `error` in `wrong` when what it tells of was carried out, and only
/// not recorded; any other stops the work.
fn note(wrong: &mut Option<SessionError>, error: SessionError) -> Result<(), SessionError> {
    match error {
        SessionError::NotAudited(_) => {
            wrong.get_or_insert(error);
            Ok(())
        }
        other => Err(other),
    }
}

/// The user `name` of `roster`, as passwords know them.
fn holder_in<'a>(roster: &'a Roster, name: &str) -> Option<Holder<'a>> {
    roster.get(name).map(Holder::from)
}

/// Who the session `record`, of the person `name` of the roster, is now:
/// `person`, while they are there with the role they had when it was opened.
fn as_person(
    record: &SessionRecord,
    name: &str,
    person: Option<&Person>,
) -> Result<Principal, String> {
    match person.map(|person| person.role) {
        None => Err(format!(
            "\"{name}\" is no longer a user of this server: their devices are ended"
        )),
        Some(role) if role != record.origin_role => Err(format!(
            "\"{name}\" is now {}, not {}: their devices are ended",
            role.slug(),
            record.origin_role.slug()
        )),
        Some(role) => Ok(Principal {
            name: record.principal.name.clone(),
            role: record.principal.role.min(role),
        }),
    }
}

/// Whether `record` is of somebody's own device, and not of a program: one
/// that such a device approved (`ana/laptop`) has a person's origin too.
fn of_a_person(record: &SessionRecord) -> bool {
    record.origin.starts_with(PERSON_ORIGIN) && !record.principal.name.contains('/')
}

/// An error of the sessions use case met while serving a request is not the
/// caller's business: the request goes on as if it carried no session. It
/// goes to the standard error, which the service manager's log collects.
fn report(error: &SessionError) {
    eprintln!("paapeos-web: sessions: {error}");
}

/// The id and the secret of a cookie value `<id>.<secret>`.
fn split_cookie(value: &str) -> Option<(&str, &str)> {
    let (id, secret) = value.trim().split_once('.')?;
    let hex_of =
        |text: &str, len: usize| text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit());
    (hex_of(id, 32) && hex_of(secret, 64)).then_some((id, secret))
}

/// The id and the secret of a program's credential,
/// `paapeos_device_<id>_<secret>`.
fn split_credential(token: &str) -> Option<(&str, &str)> {
    let (id, secret) = token
        .trim()
        .strip_prefix(DEVICE_CREDENTIAL_PREFIX)?
        .split_once('_')?;
    let hex_of =
        |text: &str, len: usize| text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit());
    (hex_of(id, 32) && hex_of(secret, 64)).then_some((id, secret))
}

/// What sessions opened with the token whose hash is `hash` carry, to tell
/// later whether the same token is still configured: `token:` and the first
/// 16 hexadecimal digits of the SHA-256 of the hash. It reveals nothing a
/// configuration file does not.
fn origin_of(hash: &[u8; 32]) -> String {
    let fingerprint = Sha256::digest(hash);
    format!("{TOKEN_ORIGIN}{}", &hex(&fingerprint)[..16])
}

/// A device's own name for itself, as a program sends it when it asks to
/// sign in, kept to 40 plain characters: letters, digits, spaces and
/// `· - . _ ( ) /`. Empty when nothing is left.
#[must_use]
pub fn device_hint(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|c| {
            c.is_alphanumeric() || matches!(c, ' ' | '·' | '-' | '.' | '_' | '(' | ')' | '/')
        })
        .take(40)
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A rough, human name for the device a `User-Agent` header describes, such
/// as `Firefox · Android`: the browser and the system, nothing finer, so the
/// stored name says little about who uses it. Empty when neither is known.
#[must_use]
pub fn device_label(user_agent: &str) -> String {
    let ua = user_agent;
    if ua.starts_with("paapeos-client/") {
        return "paapeos".to_string();
    }
    let browser = if ua.contains("Edg/") || ua.contains("EdgA/") || ua.contains("EdgiOS/") {
        Some("Edge")
    } else if ua.contains("OPR/") || ua.contains("Opera") {
        Some("Opera")
    } else if ua.contains("SamsungBrowser/") {
        Some("Samsung Internet")
    } else if ua.contains("Firefox/") || ua.contains("FxiOS/") {
        Some("Firefox")
    } else if ua.contains("Chrome/") || ua.contains("CriOS/") || ua.contains("Chromium/") {
        Some("Chrome")
    } else if ua.contains("Safari/") && ua.contains("Version/") {
        Some("Safari")
    } else {
        None
    };
    let system = if ua.contains("Android") {
        Some("Android")
    } else if ua.contains("iPhone") {
        Some("iPhone")
    } else if ua.contains("iPad") {
        Some("iPad")
    } else if ua.contains("Windows") {
        Some("Windows")
    } else if ua.contains("CrOS") {
        Some("ChromeOS")
    } else if ua.contains("Mac OS X") || ua.contains("Macintosh") {
        Some("macOS")
    } else if ua.contains("Linux") || ua.contains("X11") {
        Some("Linux")
    } else {
        None
    };
    match (browser, system) {
        (Some(browser), Some(system)) => format!("{browser} · {system}"),
        (Some(one), None) | (None, Some(one)) => one.to_string(),
        (None, None) => String::new(),
    }
}

/// A new API token: the prefix and 256 random bits as hexadecimal.
///
/// # Errors
///
/// When the system has no randomness to give.
pub fn new_token() -> Result<String, getrandom::Error> {
    Ok(format!("{TOKEN_PREFIX}{}", random_hex::<32>()?))
}

/// The SHA-256 of a token as 64 lowercase hexadecimal digits: what goes in
/// `sha256` under `[[auth.tokens]]`.
///
/// ```
/// assert_eq!(
///     paapeos_web::auth::hash_token("test"),
///     "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
/// );
/// ```
#[must_use]
pub fn hash_token(token: &str) -> String {
    hex(&digest(token.trim()))
}

fn digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// A fresh random value of 256 bits as 64 hexadecimal digits, for the
/// `state`, `nonce` and PKCE verifier of a single sign-on; `None` when the
/// system has no randomness to give.
pub(crate) fn fresh_secret() -> Option<String> {
    random_hex::<32>().ok()
}

/// A new key for the server's own command (ADR 86), of 256 bits; `None` when
/// the system has no randomness to give.
#[must_use]
pub fn local_key() -> Option<String> {
    fresh_secret()
}

/// `N` random bytes as `2 * N` hexadecimal digits.
pub(crate) fn random_hex<const N: usize>() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)?;
    Ok(hex(&bytes))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn parse_hash(text: &str) -> Option<[u8; 32]> {
    let text = text.trim();
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut hash = [0u8; 32];
    for (index, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(hash)
}

/// The people who sign in, for the settings screens (ADR 30): the same
/// sessions and credentials the Devices and Programs pages show, ended and
/// revoked the same way.
#[paapeos_core::async_trait]
impl paapeos_app::people::Directory for Auth {
    fn ways_in(&self) -> paapeos_app::people::WaysIn {
        paapeos_app::people::WaysIn {
            tokens: self
                .tokens
                .iter()
                .filter_map(|token| self.holder_of(token))
                .map(|holder| paapeos_app::people::FileToken {
                    name: holder.name,
                    role: holder.role,
                })
                .collect(),
            provider: self.sso_name.clone().filter(|_| self.sso.is_some()),
            provider_operators: self.sso.as_ref().is_some_and(|sso| {
                !sso.config().roles.operator.is_empty()
                    || !sso.operators_linked(&self.roster()).is_empty()
            }),
            links: self.sso.as_ref().map(|sso| sso.links()).unwrap_or_default(),
        }
    }

    async fn sessions(&self, viewer: &Principal) -> Result<Vec<SessionRecord>, String> {
        self.list(viewer).await
    }

    async fn end_session(&self, by: &Principal, id: &str) -> Result<Option<AuditEvent>, String> {
        self.revoke(by, id).await.map_err(|error| error.to_string())
    }

    async fn televisions(&self) -> Result<Vec<SessionRecord>, String> {
        let Some(sessions) = &self.sessions else {
            return Ok(Vec::new());
        };
        let now = time::now_unix();
        let mut found = sessions
            .televisions(now)
            .await
            .map_err(|error| error.to_string())?;
        found.retain(|record| self.still_valid(record, now).is_ok());
        Ok(found)
    }

    async fn mark_television(&self, id: &str) -> Result<(), String> {
        match &self.sessions {
            Some(sessions) => sessions
                .mark_television(id)
                .await
                .map_err(|error| error.to_string()),
            None => Ok(()),
        }
    }

    fn shown_name(&self, name: &str) -> String {
        let holder = paapeos_core::credentials::holder(name);
        if let Some(display) = self
            .roster()
            .get(holder)
            .and_then(|person| person.display.clone())
        {
            return display;
        }
        // Who signs in with a provider may be known by an e-mail address.
        holder.split('@').next().unwrap_or(holder).to_string()
    }

    fn principals(&self) -> Vec<Principal> {
        self.roster()
            .people()
            .map(|person| Principal {
                name: person.name.clone(),
                role: person.role,
            })
            .collect()
    }

    async fn credentials(&self, by: &Principal) -> Result<Vec<CredentialRecord>, String> {
        if self.credentials.is_none() {
            return Ok(Vec::new());
        }
        // Settings are an operator's, who reaches every one.
        Auth::credentials(self, by, false)
            .await
            .map_err(|error| error.to_string())
    }

    async fn revoke_credential(
        &self,
        by: &Principal,
        id: &str,
    ) -> Result<Option<AuditEvent>, String> {
        Auth::revoke_credential(self, by, false, id)
            .await
            .map_err(|error| error.to_string())
    }

    async fn unlink_account(
        &self,
        by: &Principal,
        name: &str,
        address: &str,
    ) -> Result<Option<AuditEvent>, String> {
        let Some(sso) = &self.sso else {
            return Ok(None);
        };
        let unlinked = sso
            .unlink(by, name, address, time::now_unix())
            .await
            .map_err(|error| error.to_string())?;
        if unlinked.is_some() {
            // The sessions it opened, and what they approved, end now.
            self.reconcile_roster_access(&by.name).await;
        }
        Ok(unlinked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_store::MemoryStore;

    fn settings(raw: &str) -> AuthSettings {
        toml::from_str(raw).expect("valid [auth]")
    }

    fn entry(name: &str, role: &str, token: &str) -> String {
        format!(
            "[[tokens]]\nname = \"{name}\"\nrole = \"{role}\"\nsha256 = \"{}\"\n",
            hash_token(token)
        )
    }

    const PHONE: &str = "token-phone-0123456789abcdef";

    fn with_store(raw: &str, store: &Arc<MemoryStore>) -> Auth {
        Auth::from_settings(&settings(raw)).unwrap().with_sessions(
            store.clone(),
            store.clone(),
            true,
        )
    }

    #[test]
    fn a_new_token_is_random_prefixed_and_hashes_to_64_hex_digits() {
        let one = new_token().unwrap();
        let two = new_token().unwrap();
        assert_ne!(one, two);
        assert!(one.starts_with(TOKEN_PREFIX));
        assert_eq!(one.len(), TOKEN_PREFIX.len() + 64);
        let hash = hash_token(&one);
        assert_eq!(hash.len(), 64);
        assert!(hash.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(parse_hash(&hash), Some(digest(&one)));
        assert_eq!(hash_token(&format!(" {one}\n")), hash, "spaces are trimmed");
    }

    impl Auth {
        /// A program signed in on a device as `name`, who is of the roster:
        /// the id of its session, and its credential.
        pub(crate) async fn opened_on_a_device(&self, name: &str, role: Role) -> (String, String) {
            let person = paapeos_core::credentials::holder(name);
            let generation = self.roster().get(person).map(|one| one.access_generation);
            let new = |id, secret| NewSession {
                id,
                secret,
                principal: Principal {
                    name: name.to_string(),
                    role,
                },
                origin: paapeos_core::roster::person_origin(person, generation.unwrap_or(0)),
                origin_role: role,
                kind: SessionKind::Device,
                device: "paapeOS Android".to_string(),
                approved_from: None,
                approved_by: None,
                reads: Vec::new(),
                owner_generation: None,
                approval: None,
                password_of: None,
                unproven: false,
                first_day: None,
                remember: true,
            };
            let opened = self.open(new, time::now_unix()).await;
            let Ok((record, secret)) = opened else {
                panic!("a session of {name}");
            };
            let credential = format!("{DEVICE_CREDENTIAL_PREFIX}{}_{secret}", record.id);
            (record.id, credential)
        }
    }

    /// A pass stands for a browser or for the person's own device: the
    /// session of a program that acts for them is worth nothing there.
    #[tokio::test]
    async fn only_a_persons_own_session_is_behind_a_pass() {
        let store: Arc<MemoryStore> = Arc::default();
        let auth = with_store(&entry("phone", "operator", PHONE), &store);
        auth.set_roster(roster("[people.ana]\nrole = \"viewer\"\n"));
        let now = time::now_unix();
        for (name, passes) in [("ana", true), ("ana/laptop", false)] {
            let (id, credential) = auth.opened_on_a_device(name, Role::Viewer).await;
            assert!(auth.resume_credential(&credential, now).await.is_some());
            let behind = auth.behind_a_pass(&id, now).await;
            assert_eq!(
                behind.map(|(who, _)| who.name),
                passes.then(|| name.to_string())
            );
            auth.end_session(&id).await;
            assert!(auth.behind_a_pass(&id, now).await.is_none());
        }
    }

    #[tokio::test]
    async fn a_session_revoked_meanwhile_issues_nothing_that_acts() {
        let store: Arc<MemoryStore> = Arc::default();
        let auth = with_store(&entry("phone", "operator", PHONE), &store)
            .with_credentials(store.clone(), store.clone());
        let by = Principal {
            name: "phone".to_string(),
            role: Role::Operator,
        };
        let issue = |session: Option<&'static str>| {
            let request = NewCredential {
                name: "helper".to_string(),
                kind: paapeos_core::credentials::ActorKind::Agent,
                role: Role::Operator,
                expires_in_days: None,
                reads: Vec::new(),
            };
            auth.issue_credential(&by, true, session, "", request)
        };
        assert!(matches!(
            issue(Some("gone")).await,
            Err(CredentialError::NeedsProof)
        ));
        // A token that came with the request is its own proof.
        assert!(issue(None).await.is_ok());
    }

    #[test]
    fn what_was_granted_ends_when_the_approvers_access_changes() {
        let auth = with_store(&entry("phone", "operator", PHONE), &Arc::default());
        let person = |access: u64| {
            let raw = format!("[people.ana]\nrole = \"member\"\naccess_generation = {access}\n");
            Roster::from_table(&toml::from_str(&raw).unwrap()).unwrap()
        };
        // Signed in with a provider, whose origin names no generation.
        let mut record = SessionRecord {
            id: "s1".to_string(),
            principal: Principal {
                name: "ana/laptop".to_string(),
                role: Role::Member,
            },
            origin: format!("{SSO_ORIGIN}example"),
            origin_role: Role::Member,
            kind: SessionKind::Device,
            device: String::new(),
            approved_from: None,
            approved_by: None,
            reads: vec![Own::Messages],
            owner_generation: Some(1),
            television: false,
            remember: true,
            created_at: 0,
            last_used_at: 0,
            expires_at: u64::MAX,
            locked_at: None,
            reopened_at: None,
            approval: None,
            password_of: None,
            unproven: false,
            undone: false,
            never_approves: false,
            secrets: paapeos_core::session::SessionSecrets::new(SecretDigest([1; 32]), 0),
            version: 1,
        };
        auth.set_roster(person(2));
        let why = auth.still_valid(&record, 1).unwrap_err();
        assert!(why.contains("access of who let"), "{why}");
        // With the access it was granted under, only the sign-in is asked
        // about; without a grant, the generation is not.
        auth.set_roster(person(1));
        let why = auth.still_valid(&record, 1).unwrap_err();
        assert!(!why.contains("access of who let"), "{why}");
        auth.set_roster(person(2));
        record.reads.clear();
        let why = auth.still_valid(&record, 1).unwrap_err();
        assert!(!why.contains("access of who let"), "{why}");
    }

    #[test]
    fn tokens_verify_to_their_holder_and_nothing_else() {
        let raw =
            entry("phone", "operator", PHONE) + &entry("tv", "viewer", "token-tv-0123456789abcdef");
        let auth = Auth::from_settings(&settings(&raw)).unwrap();
        let phone = auth.verify(PHONE).unwrap();
        assert_eq!(phone.name, "phone");
        assert_eq!(phone.role, Role::Operator);
        assert_eq!(
            auth.verify("token-tv-0123456789abcdef").unwrap().role,
            Role::Viewer
        );
        assert!(auth.verify("token-phone-0123456789abcdeF").is_none());
        assert!(auth.verify("").is_none());
        assert!(auth
            .verify(&hash_token("token-tv-0123456789abcdef"))
            .is_none());
    }

    #[test]
    fn token_files_are_read_once() {
        let dir = tempfile::TempDir::with_prefix("paapeos-auth-").unwrap();
        let dir = dir.path().join("d");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("token");
        std::fs::write(&file, "paapeos_from-a-secret-0123456789\n").unwrap();
        let raw = format!(
            "mode = \"token\"\n[[tokens]]\nname = \"agent\"\nrole = \"viewer\"\ntoken_file = {}\n",
            toml::Value::String(file.to_str().unwrap().to_owned())
        );
        let auth = Auth::from_settings(&settings(&raw)).unwrap();
        assert_eq!(
            auth.verify("paapeos_from-a-secret-0123456789")
                .unwrap()
                .name,
            "agent"
        );
        std::fs::write(&file, "short").unwrap();
        assert!(Auth::from_settings(&settings(&raw))
            .err()
            .unwrap()
            .contains("shorter"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(Auth::from_settings(&settings(&raw))
            .err()
            .unwrap()
            .contains("cannot read"));
    }

    #[test]
    fn mistakes_in_auth_are_refused() {
        let refused = |raw: &str| Auth::from_settings(&settings(raw)).is_err();
        assert!(refused("session_hours = 0\n"));
        assert!(refused("session_hours = 9601\n"));
        assert!(refused(
            "[[tokens]]\nname = \"x\"\nrole = \"viewer\"\nsha256 = \"abc\"\n"
        ));
        assert!(refused("[[tokens]]\nname = \"x\"\nrole = \"viewer\"\n"));
        assert!(refused(
            &(entry("bad name", "viewer", "a-token-0123456789abcdef"))
        ));
        assert!(refused(
            &(entry("x", "viewer", "a-token-0123456789abcdef")
                + &entry("x", "viewer", "b-token-0123456789abcdef"))
        ));
        assert!(refused(
            &(entry("x", "viewer", "a-token-0123456789abcdef")
                + &entry("y", "operator", "a-token-0123456789abcdef"))
        ));
        assert!(toml::from_str::<AuthSettings>("mode = \"closed\"\n").is_err());
        assert!(refused(&entry("x", "admin", "a-token-0123456789abcdef")));
        assert!(refused(&entry("x", "unknown", "a-token-0123456789abcdef")));
        assert!(
            refused(&entry("x", "machine", "a-token-0123456789abcdef")),
            "machine credentials come from joining the pool only"
        );
        assert!(Auth::from_settings(&AuthSettings::default()).is_ok());
    }

    #[test]
    fn remembered_devices_have_sensible_limits() {
        let policy = |raw: &str| settings(raw).policy();
        let defaults = policy("").unwrap();
        assert_eq!(defaults.short, Duration::from_secs(12 * 3600));
        assert_eq!(defaults.idle, Duration::from_secs(30 * 86_400));
        assert_eq!(defaults.max, Duration::from_secs(90 * 86_400));
        let custom = policy("remember_idle_days = 7\nremember_max_days = 7\n").unwrap();
        assert_eq!(custom.idle, custom.max);
        for wrong in [
            "remember_idle_days = 0\n",
            "remember_max_days = 0\n",
            "remember_max_days = 401\n",
            "remember_idle_days = 91\n",
            "remember_idle_days = 10\nremember_max_days = 9\n",
        ] {
            let error = policy(wrong).expect_err(wrong);
            assert!(error.starts_with("auth.remember_"), "{error}");
        }
        assert!(policy("remember_max_days = 400\nremember_idle_days = 400\n").is_ok());
    }

    #[test]
    fn devices_are_named_roughly() {
        let cases = [
            ("Mozilla/5.0 (Android 14; Mobile; rv:133.0) Gecko/133.0 Firefox/133.0", "Firefox · Android"),
            ("Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36", "Chrome · Android"),
            ("Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1", "Safari · iPhone"),
            ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0", "Edge · Windows"),
            ("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15", "Safari · macOS"),
            ("Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0", "Firefox · Linux"),
            ("Mozilla/5.0 (Linux; Android 14; SM-S918B) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/26.0 Chrome/122.0.0.0 Mobile Safari/537.36", "Samsung Internet · Android"),
            ("curl/8.5.0", ""),
            ("", ""),
        ];
        for (agent, label) in cases {
            assert_eq!(device_label(agent), label, "{agent}");
        }
    }

    #[test]
    fn a_cookie_holds_a_32_digit_id_and_a_64_digit_secret() {
        let id = "0".repeat(32);
        let secret = "a".repeat(64);
        assert_eq!(
            split_cookie(&format!("{id}.{secret}")),
            Some((id.as_str(), secret.as_str()))
        );
        for wrong in [
            String::new(),
            id.clone(),
            format!("{id}.{}", "a".repeat(63)),
            format!("{}.{secret}", "0".repeat(31)),
            format!("{}.{secret}", "z".repeat(32)),
        ] {
            assert_eq!(split_cookie(&wrong), None, "{wrong}");
        }
        let cookie = SessionCookie {
            value: format!("{id}.{secret}"),
            max_age: 60,
            persistent: true,
        };
        let header = cookie.header();
        for attribute in [
            "HttpOnly",
            "Secure",
            "SameSite=Strict",
            "Path=/",
            "Max-Age=60",
        ] {
            assert!(header.contains(attribute), "{header}");
        }
        assert!(SessionCookie::clear().contains("Max-Age=0"));
    }

    #[tokio::test]
    async fn sessions_hold_a_principal_and_a_csrf_token_until_closed() {
        let store = Arc::new(MemoryStore::default());
        let auth = with_store(&entry("phone", "operator", PHONE), &store);
        assert!(auth.remembers());
        let (principal, cookie) = auth
            .open_session(PHONE, "Firefox/133.0 (Android 14)", true)
            .await
            .unwrap()
            .expect("a configured token");
        assert_eq!(principal.name, "phone");
        assert_eq!(
            cookie.max_age,
            90 * 86_400,
            "remembered: the total limit, since a session left unused waits there"
        );
        assert!(auth
            .open_session("wrong", "", false)
            .await
            .unwrap()
            .is_none());
        let now = time::now_unix();
        let session = auth.resume(&cookie.value, now).await.expect("open");
        assert_eq!(session.principal, principal);
        assert_eq!(session.csrf.len(), 64);
        assert_eq!(
            auth.resume(&cookie.value, now).await.unwrap().csrf,
            session.csrf,
            "the CSRF token is stable"
        );
        assert!(auth.resume("not-a-session", now).await.is_none());
        let stored = store.session(&session.id).await.unwrap().unwrap();
        assert_eq!(stored.device, "Firefox · Android");
        assert!(stored.origin.starts_with("token:"));
        assert!(
            !serde_json::to_string(&stored)
                .unwrap()
                .contains(cookie.value.split('.').nth(1).unwrap()),
            "the secret is not stored"
        );
        let caller = Caller {
            principal: Some(principal),
            via: Via::Session,
            csrf: Some(session.csrf.clone()),
            session: Some(session.id.clone()),
            mode: AuthMode::Token,
            machine: None,
            kind: None,
            owner: None,
            grant: None,
            generation: 0,
            first_day: None,
            cookie_alone: false,
        };
        assert!(caller.csrf_matches(&session.csrf));
        assert!(!caller.csrf_matches(""));
        assert!(!caller.csrf_matches(&cookie.value));
        auth.end_session(&session.id).await;
        assert!(auth.resume(&cookie.value, now).await.is_none());
    }

    #[tokio::test]
    async fn a_session_not_remembered_ends_when_the_browser_closes() {
        let store = Arc::new(MemoryStore::default());
        let auth = with_store(&entry("phone", "operator", PHONE), &store);
        let (_, cookie) = auth.open_session(PHONE, "", false).await.unwrap().unwrap();
        let header = cookie.header();
        assert!(!header.contains("Max-Age"), "{header}");
        assert!(!header.contains("Expires"), "{header}");
        // Its renewals are session cookies too.
        let start = time::now_unix();
        let session = auth.resume(&cookie.value, start).await.unwrap();
        let later = start + paapeos_app::sessions::ROTATE_EVERY;
        let renewed = auth.renew(&session, later).await.expect("a new secret");
        assert!(
            !renewed.header().contains("Max-Age"),
            "{}",
            renewed.header()
        );
        // The server still ends it after session_hours.
        assert!(auth
            .resume(&renewed.value, start + 12 * 3600)
            .await
            .is_none());
    }

    #[tokio::test]
    async fn without_a_store_no_browser_signs_in() {
        let auth = Auth::from_settings(&settings(&entry("phone", "operator", PHONE))).unwrap();
        assert!(!auth.has_sessions() && !auth.remembers());
        assert!(matches!(
            auth.open_session(PHONE, "", false).await,
            Err(OpenError::Unavailable)
        ));
        let in_memory = Auth::from_settings(&settings(&entry("phone", "operator", PHONE)))
            .unwrap()
            .with_sessions(
                Arc::new(MemoryStore::default()),
                Arc::new(MemoryStore::default()),
                false,
            );
        assert!(in_memory.has_sessions() && !in_memory.remembers());
        let (_, cookie) = in_memory
            .open_session(PHONE, "", true)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cookie.max_age, 12 * 3600, "nothing is remembered in memory");
        assert!(!cookie.persistent, "{}", cookie.header());
    }

    #[tokio::test]
    async fn a_session_ends_when_its_token_leaves_is_replaced_or_changes_role() {
        let store = Arc::new(MemoryStore::default());
        let raw = entry("phone", "operator", PHONE);
        let open = |auth: Auth| async move {
            let (_, cookie) = auth.open_session(PHONE, "", true).await.unwrap().unwrap();
            cookie.value
        };
        let now = time::now_unix();
        let changes = [
            // The token is gone.
            entry("tv", "viewer", "token-tv-0123456789abcdef"),
            // Same name and token, another role.
            entry("phone", "viewer", PHONE),
            // Same name and role, a new token.
            entry("phone", "operator", "token-new-0123456789abcdef"),
        ];
        for changed in changes {
            let cookie = open(with_store(&raw, &store)).await;
            assert!(with_store(&raw, &store)
                .resume(&cookie, now)
                .await
                .is_some());
            // The server restarts with the changed configuration.
            let after = with_store(&changed, &store);
            assert!(after.resume(&cookie, now).await.is_none(), "{changed}");
            // Ended for good, even if the old configuration came back.
            assert!(with_store(&raw, &store)
                .resume(&cookie, now)
                .await
                .is_none());
        }
        let log = AuditLog::recent(store.as_ref(), 100).await.unwrap();
        let refusals: Vec<String> = log
            .iter()
            .filter(|event| event.action == "session.use")
            .map(|event| match &event.outcome {
                paapeos_core::model::AuditOutcome::Refused(why) => why.clone(),
                other => other.slug().to_string(),
            })
            .collect();
        assert_eq!(refusals.len(), 3, "{refusals:?}");
        assert!(refusals
            .iter()
            .any(|why| why.contains("no longer in the configuration")));
        assert!(refusals.iter().any(|why| why.contains("is now viewer")));
        assert!(refusals.iter().any(|why| why.contains("was replaced")));
    }

    fn roster(raw: &str) -> Roster {
        Roster::from_table(&toml::from_str(raw).unwrap()).unwrap()
    }

    const PHONE_TOKEN: &str =
        "[[auth.tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"00\"\n";

    #[tokio::test]
    async fn the_roster_decides_a_token_s_role_and_a_removed_person_is_refused() {
        let store = Arc::new(MemoryStore::default());
        let auth = with_store(&entry("phone", "operator", PHONE), &store);
        let (_, cookie) = auth.open_session(PHONE, "", true).await.unwrap().unwrap();
        let now = time::now_unix();
        assert!(auth.resume(&cookie.value, now).await.is_some());
        // The role is changed here: the token acts with it, and the session
        // opened with the old one ends.
        auth.set_roster(roster(&format!(
            "{PHONE_TOKEN}[people.phone]\nrole = \"viewer\"\n"
        )));
        assert_eq!(auth.verify(PHONE).unwrap().role, Role::Viewer);
        assert!(auth.resume(&cookie.value, now).await.is_none());
        let (holder, cookie) = auth.open_session(PHONE, "", true).await.unwrap().unwrap();
        assert_eq!(holder.role, Role::Viewer);
        // Removed here: the token is refused, and its sessions end.
        auth.set_roster(roster(&format!(
            "{PHONE_TOKEN}[people.phone]\nremoved = true\n"
        )));
        assert!(auth.verify(PHONE).is_none());
        assert!(auth.open_session(PHONE, "", true).await.unwrap().is_none());
        assert!(auth.resume(&cookie.value, now).await.is_none());
        // Brought back from the history: the token works again; the
        // sessions ended stay ended.
        auth.set_roster(roster(PHONE_TOKEN));
        assert_eq!(auth.verify(PHONE).unwrap().role, Role::Operator);
        assert!(auth.resume(&cookie.value, now).await.is_none());
    }

    #[test]
    fn a_recycled_roster_name_inherits_neither_a_file_token_nor_a_legacy_credential() {
        let store = Arc::new(MemoryStore::default());
        let auth = with_store(&entry("phone", "operator", PHONE), &store);
        let record = CredentialRecord {
            id: "0".repeat(32),
            name: "helper".into(),
            kind: ActorKind::Agent,
            role: Role::Viewer,
            owner: "phone".into(),
            created_at: 0,
            expires_at: None,
            secret: SecretDigest([0; 32]),
            reads: Vec::new(),
            last_used_at: None,
            owner_generation: None,
            sso: None,
            came_of: None,
        };
        assert!(auth.still_owned(&record));
        auth.set_roster(roster(&format!(
            "{PHONE_TOKEN}[people.phone]\nrole = \"operator\"\ngeneration = 7\n"
        )));
        assert!(!auth.still_owned(&record));
        assert!(auth.verify(PHONE).is_none());
        assert!(!auth.roster().get("phone").unwrap().token);
        let mut new_record = record;
        new_record.owner_generation = Some(7);
        assert!(auth.still_owned(&new_record));
        new_record.owner = "phone/program".into();
        assert!(auth.still_owned(&new_record));
    }

    #[tokio::test]
    async fn a_renewal_hands_out_a_new_secret_in_a_new_cookie() {
        let store = Arc::new(MemoryStore::default());
        let auth = with_store(&entry("phone", "operator", PHONE), &store);
        let (_, cookie) = auth.open_session(PHONE, "", true).await.unwrap().unwrap();
        let start = time::now_unix();
        let session = auth.resume(&cookie.value, start).await.unwrap();
        let later = start + paapeos_app::sessions::ROTATE_EVERY;
        let renewed = auth.renew(&session, later).await.expect("a new secret");
        assert_ne!(renewed.value, cookie.value);
        assert!(renewed.value.starts_with(&format!("{}.", session.id)));
        let next = auth.resume(&renewed.value, later + 1).await.expect("valid");
        assert_eq!(next.csrf, session.csrf, "forms keep working");
        assert!(
            auth.renew(&next, later + 1).await.is_none(),
            "confirmed, nothing to send"
        );
    }
}
