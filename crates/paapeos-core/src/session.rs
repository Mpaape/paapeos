//! Sessions: what paapeOS keeps about a device that signed in.
//!
//! A session is opened when someone proves who they are (today, with an API
//! token; later, through an identity provider), or when a device that is
//! already signed in approves a new one ([`DeviceAuthorization`]), and lasts
//! until it ends: sign-out, revocation, expiry, or the credential it was
//! opened with no longer being valid. The device holds a random secret;
//! paapeOS keeps only its digest ([`SecretDigest`]), so the stored sessions
//! cannot be used to sign in. A browser's secret is replaced from time to
//! time, and a secret that was replaced and comes back later means that
//! someone else holds a copy ([`SecretMatch::Retired`]). The model is
//! described in `docs/adr/0012-remembered-devices.md`.
//!
//! These types do no I/O and name no transport: how the secret travels is
//! the business of the front end that serves it.

use crate::model::{time, Principal, Role};
use crate::people::Own;
use crate::Section;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use subtle::ConstantTimeEq;

/// How many replaced secrets a session remembers, to recognise one that
/// comes back. Older ones are forgotten and read as unknown.
pub const RETIRED_KEPT: usize = 16;

/// Whether two secrets are the same. Every byte is compared, whatever
/// differs, so the time taken says nothing about where they differ. One of
/// another length is another one: a length is no secret.
///
/// # Examples
///
/// ```
/// use paapeos_core::session::same_secret;
///
/// assert!(same_secret(b"one", b"one"));
/// assert!(!same_secret(b"one", b"two"));
/// assert!(!same_secret(b"one", b"one more"));
/// ```
#[must_use]
pub fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.ct_eq(b).into()
}

/// The SHA-256 digest of a session secret, written as 64 lowercase
/// hexadecimal digits.
///
/// Its `Debug` form shows only the first eight digits.
///
/// # Examples
///
/// ```
/// use paapeos_core::session::SecretDigest;
///
/// let hex = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
/// let digest = SecretDigest::from_hex(hex).unwrap();
/// assert_eq!(digest.to_hex(), hex);
/// assert!(digest.matches(&digest));
/// assert!(SecretDigest::from_hex("abc").is_none());
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SecretDigest(pub [u8; 32]);

impl SecretDigest {
    /// Whether `other` is the same digest, compared as [`same_secret`] does.
    #[must_use]
    pub fn matches(&self, other: &SecretDigest) -> bool {
        same_secret(&self.0, &other.0)
    }

    /// The digest as 64 lowercase hexadecimal digits.
    #[must_use]
    pub fn to_hex(&self) -> String {
        use std::fmt::Write;
        self.0
            .iter()
            .fold(String::with_capacity(64), |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            })
    }

    /// Reads 64 hexadecimal digits; `None` for anything else.
    #[must_use]
    pub fn from_hex(text: &str) -> Option<SecretDigest> {
        if text.len() != 64 || !text.is_ascii() {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
        }
        Some(SecretDigest(bytes))
    }
}

impl std::fmt::Debug for SecretDigest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SecretDigest({}…)", &self.to_hex()[..8])
    }
}

impl Serialize for SecretDigest {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for SecretDigest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        SecretDigest::from_hex(&text)
            .ok_or_else(|| serde::de::Error::custom("expected 64 hexadecimal digits"))
    }
}

/// A secret handed to the device that has not come back yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuedSecret {
    /// Its digest.
    pub digest: SecretDigest,
    /// When it was handed out, in unix seconds.
    pub at: u64,
}

/// A secret that was just replaced, still accepted for a short while.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraceSecret {
    /// Its digest.
    pub digest: SecretDigest,
    /// Until when it is accepted, in unix seconds.
    pub until: u64,
}

/// The digests of a session's secrets.
///
/// A new secret is first *pending*: handed to the device, not yet seen
/// back. The first request that presents it makes it *current*; the secret
/// it replaces is accepted until [`GraceSecret::until`], for requests that
/// were already on their way (another tab, a slow network), and is then
/// *retired*. Until the pending secret comes back, the current one keeps
/// working, so an answer lost on the way never signs anyone out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSecrets {
    /// The secret the device is known to hold.
    pub current: SecretDigest,
    /// When the device first presented it (or the session was opened), in
    /// unix seconds.
    pub current_since: u64,
    /// A secret handed out and not seen back yet.
    #[serde(default)]
    pub pending: Option<IssuedSecret>,
    /// The secret `current` replaced, for requests already on their way.
    #[serde(default)]
    pub previous: Option<GraceSecret>,
    /// Older secrets, oldest first, at most [`RETIRED_KEPT`]. One of them
    /// coming back means that a copy of it is in other hands.
    #[serde(default)]
    pub retired: Vec<SecretDigest>,
}

/// How a presented secret relates to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretMatch {
    /// The current secret.
    Current,
    /// The secret handed out last, seen for the first time.
    Pending,
    /// The secret just replaced, within its grace period.
    Previous,
    /// A replaced secret, outside its grace period: someone else holds a
    /// copy of it, or held one.
    Retired,
    /// No secret this session knows.
    Unknown,
}

impl SessionSecrets {
    /// The secrets of a session just opened with `current`, at `now`.
    #[must_use]
    pub fn new(current: SecretDigest, now: u64) -> SessionSecrets {
        SessionSecrets {
            current,
            current_since: now,
            pending: None,
            previous: None,
            retired: Vec::new(),
        }
    }

    /// How `presented` relates to these secrets at `now`. Every known digest
    /// is compared, whatever matches.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::session::{SecretDigest, SecretMatch, SessionSecrets};
    ///
    /// let one = SecretDigest([1; 32]);
    /// let secrets = SessionSecrets::new(one, 100);
    /// assert_eq!(secrets.classify(&one, 100), SecretMatch::Current);
    /// assert_eq!(secrets.classify(&SecretDigest([2; 32]), 100), SecretMatch::Unknown);
    /// ```
    #[must_use]
    pub fn classify(&self, presented: &SecretDigest, now: u64) -> SecretMatch {
        let current = self.current.matches(presented);
        let pending = self
            .pending
            .is_some_and(|pending| pending.digest.matches(presented));
        let previous = self
            .previous
            .is_some_and(|previous| previous.digest.matches(presented));
        let in_grace = self.previous.is_some_and(|previous| now <= previous.until);
        let retired = self
            .retired
            .iter()
            .fold(false, |found, old| old.matches(presented) | found);
        if current {
            SecretMatch::Current
        } else if pending {
            SecretMatch::Pending
        } else if previous && in_grace {
            SecretMatch::Previous
        } else if previous || retired {
            SecretMatch::Retired
        } else {
            SecretMatch::Unknown
        }
    }

    /// Adds `digest` to the retired secrets, forgetting the oldest beyond
    /// [`RETIRED_KEPT`].
    pub fn retire(&mut self, digest: SecretDigest) {
        self.retired.push(digest);
        if self.retired.len() > RETIRED_KEPT {
            let excess = self.retired.len() - RETIRED_KEPT;
            self.retired.drain(..excess);
        }
    }
}

/// What holds a session's secret.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SessionKind {
    /// A browser. Its secret is replaced as the session is used.
    #[default]
    Browser,
    /// A program such as the command line, which keeps its secret as a
    /// credential of its own. Its secret is not replaced: the program could
    /// not always store a new one.
    Device,
}

impl SessionKind {
    /// The kind as one word: `browser` or `device`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            SessionKind::Browser => "browser",
            SessionKind::Device => "device",
        }
    }
}

/// How a device was let in, for whoever undoes it (ADR 86).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// What names it: random, and not a credential.
    pub id: String,
    /// Who approved or invited it.
    pub by: String,
    /// Whether it created the person who signed in.
    #[serde(default)]
    pub made: bool,
    /// The approval that the session it was given from came of
    /// ([`SessionRecord::came_of`]): undoing that one undoes this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub came_of: Option<String>,
}

/// What paapeOS keeps about one session.
///
/// It holds no secret: only digests ([`SessionSecrets`]) and what a person
/// needs to recognise the session in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRecord {
    /// Names the session in lists and when revoking it: random, and not a
    /// credential by itself.
    pub id: String,
    /// Who signed in, with the role the session acts with: the role of the
    /// credential, or less when another device approved this one.
    pub principal: Principal,
    /// What they proved it with, as the front end that opened the session
    /// names it (for an API token, a fingerprint of its hash; for an
    /// identity provider, the issuer and subject). When it is no longer
    /// valid, neither is the session.
    pub origin: String,
    /// The role the credential had when the session was opened. When the
    /// credential's role changes, the session ends.
    pub origin_role: Role,
    /// What holds the secret.
    #[serde(default)]
    pub kind: SessionKind,
    /// A rough name for the device, such as `Firefox · Android`; empty
    /// when it could not be told.
    pub device: String,
    /// The device that approved this one, by its rough name, when it was
    /// opened that way.
    #[serde(default)]
    pub approved_from: Option<String>,
    /// The id of the session that approved this one, when another device
    /// did. When that session is found copied or is revoked, this one ends
    /// with it. When an API token approved or invited it, the origin of
    /// that token (`token:…`, as [`SessionRecord::origin`]): the session
    /// ends when that token leaves the configuration or is replaced.
    #[serde(default)]
    pub approved_by: Option<String>,
    /// What a program approved from another device reads of its
    /// approver's own things (ADR 52): nothing when empty.
    #[serde(default)]
    pub reads: Vec<Own>,
    /// The approver's access generation in the roster when they granted
    /// `reads`: the session ends when it changes. `None` for someone who is
    /// not one of its people, and when nothing was granted.
    #[serde(default)]
    pub owner_generation: Option<u64>,
    /// Whether it is the application of a television, which asked for the
    /// games sent to it at least once (ADR 50).
    #[serde(default)]
    pub television: bool,
    /// Whether the person asked to stay signed in on this device: the
    /// session then renews itself as it is used, up to a limit.
    pub remember: bool,
    /// When it was opened, in unix seconds.
    pub created_at: u64,
    /// When it was last used, in unix seconds (written at most about once
    /// a minute).
    pub last_used_at: u64,
    /// When it ends unless it is used again, in unix seconds.
    pub expires_at: u64,
    /// When its holder signed out of a remembered browser, or left it unused
    /// too long, in unix seconds: the session then identifies nobody until
    /// it is opened again on that same device (ADR 86).
    #[serde(default)]
    pub locked_at: Option<u64>,
    /// When it was opened again on that device by its button, in unix
    /// seconds: reopening proves nothing, so what proved who holds it when
    /// the session was opened no longer counts (ADR 86, 89).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reopened_at: Option<u64>,
    /// How it was let in, when somebody approved or invited it (ADR 86).
    #[serde(default)]
    pub approval: Option<Approval>,
    /// The approval that the password it was opened with came of, when that
    /// one was chosen on a device that somebody let in (ADR 89).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_of: Option<String>,
    /// Whether all that ever said whose it is was a browser's cookie, which
    /// may be a copy: it was opened with a password that such a browser
    /// chose, or let in by one (ADR 89). It confirms who its holder is no
    /// more than that cookie does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unproven: bool,
    /// Whether its approval was undone: it is kept for a day, identifies
    /// nobody and is in no list, so that its device can be told.
    #[serde(default)]
    pub undone: bool,
    /// Whether this device never answers another one's request (ADR 86).
    #[serde(default)]
    pub never_approves: bool,
    /// The digests of its secrets.
    pub secrets: SessionSecrets,
    /// Set by the store on every write; a write based on an older version
    /// is refused, so two updates made at once cannot both win.
    #[serde(default)]
    pub version: u64,
}

impl SessionRecord {
    /// The approval it came of, by its id: the one that let its device in, or
    /// the one that its password was chosen under. Whatever is made from the
    /// session carries it too, so that undoing that approval finds it
    /// (ADR 86). `None` when its holder came in by a proof of their own.
    #[must_use]
    pub fn came_of(&self) -> Option<&str> {
        let let_in = self.approval.as_ref().map(|given| &given.id);
        let_in.or(self.password_of.as_ref()).map(String::as_str)
    }

    /// The session as the JSON API shows it. `current` says whether it is
    /// the caller's own.
    #[must_use]
    pub fn info(&self, current: bool) -> SessionInfo {
        SessionInfo {
            id: self.id.clone(),
            name: self.principal.name.clone(),
            role: self.principal.role,
            kind: self.kind,
            device: self.device.clone(),
            approved_from: self.approved_from.clone(),
            reads: self.reads.clone(),
            remember: self.remember,
            created_at: time::rfc3339(self.created_at),
            last_used_at: time::rfc3339(self.last_used_at),
            expires_at: time::rfc3339(self.expires_at),
            signed_out: self.locked_at.is_some(),
            never_approves: self.never_approves,
            current,
        }
    }
}

/// One session, as `GET /api/v1/sessions` lists it. Never a secret nor a
/// digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// What names the session when revoking it.
    pub id: String,
    /// Who signed in: the name of the token they used.
    pub name: String,
    /// What they may do.
    pub role: Role,
    /// What holds it: a browser, or a program such as the command line.
    #[serde(default)]
    pub kind: SessionKind,
    /// A rough name for the device; empty when it could not be told.
    pub device: String,
    /// The device that approved this one, when it was opened that way.
    #[serde(default)]
    pub approved_from: Option<String>,
    /// What a program reads of its approver's own things (ADR 52).
    #[serde(default)]
    pub reads: Vec<Own>,
    /// Whether the session renews itself as it is used.
    pub remember: bool,
    /// When it was opened, as an RFC 3339 timestamp in UTC.
    pub created_at: String,
    /// When it was last used, as an RFC 3339 timestamp in UTC.
    pub last_used_at: String,
    /// When it ends unless it is used again, as an RFC 3339 timestamp in UTC.
    pub expires_at: String,
    /// Whether that device is signed out and kept: it opens again there with
    /// one button, and nowhere else (ADR 86).
    #[serde(default)]
    pub signed_out: bool,
    /// Whether that device never answers another one's request (ADR 86).
    #[serde(default)]
    pub never_approves: bool,
    /// Whether it is the session of the caller who asked.
    pub current: bool,
}

impl SessionInfo {
    /// What stands for this device in a list: for a program, the name of the
    /// program rather than the rough name of the machine it runs on (or, when
    /// it gave none, the name of its credential); otherwise the device label.
    #[must_use]
    pub fn device_title(&self) -> String {
        if self.kind == SessionKind::Device {
            if let Some((program, _)) = self.device.split_once(" \u{b7} ") {
                let program = program.trim();
                if !program.is_empty() {
                    return program.to_string();
                }
            }
            let device = self.device.trim();
            if !device.is_empty() {
                return device.to_string();
            }
            if let Some((_, program)) = self.name.rsplit_once('/') {
                if !program.is_empty() {
                    return program.to_string();
                }
            }
            return String::new();
        }
        self.device.trim().to_string()
    }

    /// What makes two sessions look like the same device of the same person.
    fn group_key(&self) -> (String, SessionKind, String) {
        let device = if self.kind == SessionKind::Device && self.device.trim().is_empty() {
            self.name
                .rsplit_once('/')
                .map_or_else(String::new, |(_, program)| format!("/{program}"))
        } else {
            self.device.trim().to_lowercase()
        };
        (self.name.to_lowercase(), self.kind, device)
    }
}

/// Sessions of one person that look like the same device, shown together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionGroup {
    /// Its sessions: the one in use first, then the most recently used.
    pub sessions: Vec<SessionInfo>,
    /// The most recent use among them, as RFC 3339.
    pub last_used_at: String,
    /// When the session most recently used ends, as RFC 3339.
    pub expires_at: String,
    /// Whether one of them is the caller's own.
    pub current: bool,
}

impl SessionGroup {
    /// Who the sessions sign in as.
    #[must_use]
    pub fn name(&self) -> &str {
        self.sessions
            .first()
            .map_or("", |session| session.name.as_str())
    }

    /// What names the device, with the name of a program when it is one.
    #[must_use]
    pub fn device_title(&self) -> String {
        self.sessions
            .first()
            .map(SessionInfo::device_title)
            .unwrap_or_default()
    }

    /// What holds them: a browser, or a program.
    #[must_use]
    pub fn kind(&self) -> SessionKind {
        self.sessions
            .first()
            .map_or(SessionKind::Browser, |session| session.kind)
    }

    /// Whether every session in it has signed out and waits to reopen.
    #[must_use]
    pub fn signed_out(&self) -> bool {
        !self.sessions.is_empty() && self.sessions.iter().all(|session| session.signed_out)
    }

    /// Whether at least one renews itself.
    #[must_use]
    pub fn remembered(&self) -> bool {
        self.sessions.iter().any(|session| session.remember)
    }

    /// How many sessions it joins.
    #[must_use]
    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    /// Whether it joins no session.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }
}

fn used_unix(session: &SessionInfo) -> u64 {
    time::unix(&session.last_used_at).unwrap_or(0)
}

/// How long a session goes without use until it counts as one left behind,
/// in seconds.
pub const LEFT_BEHIND: u64 = 7 * 86_400;

/// Whether a session last used at `last_used_at` is one left behind at `now`
/// (both in seconds since 1970).
///
/// # Examples
///
/// ```
/// use paapeos_core::session::{left_behind, LEFT_BEHIND};
/// assert!(!left_behind(1_000, 1_000 + LEFT_BEHIND - 1));
/// assert!(left_behind(1_000, 1_000 + LEFT_BEHIND));
/// ```
#[must_use]
pub fn left_behind(last_used_at: u64, now: u64) -> bool {
    now >= last_used_at.saturating_add(LEFT_BEHIND)
}

/// Groups sessions of the same person and device that look the same (same
/// device label, or the same program name), keeping the latest use and the
/// caller's own device first. The returned groups are ordered with the
/// current one first, then by their latest use.
#[must_use]
pub fn group_sessions(sessions: &[SessionInfo]) -> Vec<SessionGroup> {
    let mut groups: Vec<SessionGroup> = Vec::new();
    let mut keys: Vec<(String, SessionKind, String)> = Vec::new();
    for session in sessions {
        let key = session.group_key();
        let at = keys.iter().position(|known| *known == key);
        let index = match at {
            Some(index) => index,
            None => {
                keys.push(key);
                groups.push(SessionGroup {
                    sessions: Vec::new(),
                    last_used_at: session.last_used_at.clone(),
                    expires_at: session.expires_at.clone(),
                    current: false,
                });
                groups.len() - 1
            }
        };
        let group = &mut groups[index];
        group.sessions.push(session.clone());
        group.current |= session.current;
        if time::unix(&session.last_used_at).unwrap_or(0)
            > time::unix(&group.last_used_at).unwrap_or(0)
        {
            group.last_used_at = session.last_used_at.clone();
            group.expires_at = session.expires_at.clone();
        }
    }
    for group in &mut groups {
        group.sessions.sort_by(|a, b| {
            b.current
                .cmp(&a.current)
                .then_with(|| used_unix(b).cmp(&used_unix(a)))
                .then_with(|| a.id.cmp(&b.id))
        });
    }
    groups.sort_by(|a, b| {
        b.current
            .cmp(&a.current)
            .then_with(|| {
                time::unix(&b.last_used_at)
                    .unwrap_or(0)
                    .cmp(&time::unix(&a.last_used_at).unwrap_or(0))
            })
            .then_with(|| a.name().cmp(b.name()))
            .then_with(|| a.device_title().cmp(&b.device_title()))
    });
    groups
}

/// The sessions a caller may see: all of them for an operator, their own
/// token's for anyone else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionList {
    /// Whether sessions survive a restart of the server (`[state] path` is
    /// set). When not, every session ends when the server stops.
    pub persistent: bool,
    /// The sessions, most recently used first.
    pub sessions: Section<Vec<SessionInfo>>,
    /// The sessions of one person and device together, as the Devices page
    /// and the shell show them. Absent from a server from before the groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<SessionGroup>,
}

/// What a device that asks to sign in without a token is given: a secret
/// for itself, a short code a person approves it with on a device that is
/// already signed in, and where to do that.
///
/// The names are those of the device authorization grant of OAuth 2.0
/// (RFC 8628), so a client written for it understands the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceAuthorization {
    /// The secret only the asking device holds. It presents it to collect
    /// its credential once a person approved the request; the short code
    /// alone is never enough.
    pub device_code: String,
    /// The code a person compares and approves, such as `BCDF-GHJK`.
    pub user_code: String,
    /// The code whoever approves compares with what they are shown (ADR 86):
    /// two digits on the local networks, six from elsewhere. Show it large.
    /// Absent from a server older than it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_code: Option<String>,
    /// Where a signed-in person approves the request.
    pub verification_uri: String,
    /// The same address with the code in it, for a link or a QR code.
    pub verification_uri_complete: String,
    /// Seconds until the request expires.
    pub expires_in: u64,
    /// Seconds to wait between two polls.
    pub interval: u64,
    /// `verification_uri_complete` as a QR code, an SVG image; absent when
    /// the server did not draw one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qr_svg: Option<String>,
}

impl DeviceAuthorization {
    /// The verification code as a person reads it, six digits in two groups:
    /// `47`, `482 913`. `None` when the server sent none, or something that is
    /// no such code and must not be shown as one.
    #[must_use]
    pub fn verification(&self) -> Option<String> {
        verification(self.verification_code.as_deref()?)
    }
}

/// `code` as a person reads it, when it is a verification code.
fn verification(code: &str) -> Option<String> {
    if !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    match code.len() {
        2 => Some(code.to_owned()),
        6 => Some(format!("{} {}", &code[..3], &code[3..])),
        _ => None,
    }
}

/// A single-use sign-in URL. Display privately and never log it.
#[derive(Serialize, Deserialize)]
pub struct DeviceInvitation {
    /// The full link: the page `/device/enrol`, with the secret ticket in
    /// its fragment (`#<ticket>`), which a browser never sends to a server.
    pub url: String,
    /// A short id that names the invitation in the audit log; not secret,
    /// and no part of the ticket.
    #[serde(default)]
    pub id: String,
    /// Seconds until the grant expires.
    pub expires_in: u64,
}

impl std::fmt::Debug for DeviceInvitation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceInvitation")
            .field("url", &"<redacted>")
            .field("id", &self.id)
            .field("expires_in", &self.expires_in)
            .finish()
    }
}

/// A device waiting for approval, as `POST /api/v1/device/lookup` shows
/// it to a person before they approve it: what asks, from where and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceAsking {
    /// Its user code, in two groups of four.
    pub user_code: String,
    /// What will hold the session: a browser, or a program.
    pub kind: SessionKind,
    /// A rough name for the device; empty when it could not be told.
    pub device: String,
    /// Where it asked from; empty when it could not be told.
    pub from: String,
    /// When it asked, as an RFC 3339 timestamp in UTC.
    pub requested_at: String,
    /// When the request expires, as an RFC 3339 timestamp in UTC.
    pub expires_at: String,
}

/// `POST /api/v1/session/password`: a person signs in on a program with
/// their name and their password (ADR 89). The answer is the
/// [`DeviceCredential`] an approved device collects, or a
/// [`PasswordRefusalBody`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordSignIn {
    /// The name, as it was typed.
    pub name: String,
    /// The password, as it was typed.
    pub password: String,
    /// The program and its system, as the Devices page lists it, such as
    /// `paapeOS Android`.
    #[serde(default)]
    pub device: String,
}

impl std::fmt::Debug for PasswordSignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordSignIn")
            .field("name", &self.name)
            .field("password", &"<redacted>")
            .field("device", &self.device)
            .finish()
    }
}

/// `POST /api/v1/session/application`: an application of paapeOS on a
/// person's own device was sent to sign in, in the window of an application
/// behind the reverse proxy (ADR 85), and asks to be let in as that person.
/// The two values are those of the address the window was sent to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationSignIn {
    /// The page the window was opening: an `https` address of the application.
    pub to: String,
    /// What ties the answer to that window: the digest of a secret in one of
    /// its cookies.
    #[serde(rename = "try")]
    pub attempt: String,
}

/// The answer: where that window goes on to.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationEntrance {
    /// An address of the application's own host, with a ticket: good once, for
    /// a minute, and only in the window that asked.
    pub enter: String,
}

impl std::fmt::Debug for ApplicationEntrance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApplicationEntrance { enter: \"<redacted>\" }")
    }
}

/// Why a name and a password opened nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasswordRefusal {
    /// They are not those of a user. Which of the two is wrong, or whether
    /// that user has a password at all, is not said.
    WrongPassword,
    /// Too many attempts: [`PasswordRefusalBody::retry_after`] says when to
    /// try again.
    TooManyAttempts,
    /// They are right, and a code of the user's authenticator app is asked
    /// too (ADR 90): send it with [`PasswordRefusalBody::ticket`] to
    /// `POST /api/v1/session/code`.
    SecondFactor,
    /// The code is not right, or was used before; another one may be typed.
    WrongCode,
    /// The ticket is of no sign-in that waits: five wrong codes, five
    /// minutes, or none at all. The password is typed again.
    SignInOver,
    /// Nobody signs in to this server with a password.
    NotOffered,
    /// The server cannot answer now.
    Unavailable,
    /// A word of a newer server.
    #[serde(other)]
    Unknown,
}

/// For how many seconds a sign-in whose password was right waits for its code
/// (ADR 90).
pub const CODE_WAITS_FOR: u64 = 5 * 60;

/// `POST /api/v1/session/code`: the second step of a [`PasswordSignIn`] whose
/// user has a second factor (ADR 90). The answer is as for the first.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeSignIn {
    /// What names the sign-in: [`PasswordRefusalBody::ticket`].
    pub ticket: String,
    /// The code the authenticator app shows, or a recovery code, as it was
    /// typed.
    pub code: String,
}

impl std::fmt::Debug for CodeSignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CodeSignIn(<redacted>)")
    }
}

/// The body of a refused [`PasswordSignIn`] or [`CodeSignIn`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordRefusalBody {
    /// Why.
    pub error: PasswordRefusal,
    /// The same in a sentence, for whoever writes a program.
    #[serde(default)]
    pub error_description: String,
    /// Seconds to wait before the next attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after: Option<u64>,
    /// With [`PasswordRefusal::SecondFactor`]: what names this sign-in, for
    /// five minutes. It opens nothing without a code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
}

impl std::fmt::Debug for PasswordRefusalBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordRefusalBody")
            .field("error", &self.error)
            .field("error_description", &self.error_description)
            .field("retry_after", &self.retry_after)
            .field("ticket", &self.ticket.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// What an approved device collects: a credential of its own, sent as a
/// bearer token like an API token, and revocable like any session.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCredential {
    /// The credential. Shown once; the server keeps only its digest.
    pub access_token: String,
    /// How to send it: `Bearer`.
    pub token_type: String,
    /// Seconds until it ends unless it is used again.
    pub expires_in: u64,
    /// The session it opened, as `GET /api/v1/sessions` lists it.
    pub session: String,
    /// Who it signs in as: the name of the approver's token.
    pub name: String,
    /// What it may do: at most what the approver may do.
    pub role: Role,
}

impl std::fmt::Debug for DeviceCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceCredential")
            .field("access_token", &"<redacted>")
            .field("token_type", &self.token_type)
            .field("expires_in", &self.expires_in)
            .field("session", &self.session)
            .field("name", &self.name)
            .field("role", &self.role)
            .finish()
    }
}

/// Why a device that asked to sign in got no credential (yet).
///
/// # Examples
///
/// ```
/// use paapeos_core::session::DeviceRefusal;
///
/// let pending: DeviceRefusal = serde_json::from_str("\"authorization_pending\"").unwrap();
/// assert!(pending.keep_polling());
/// assert_eq!(DeviceRefusal::AccessDenied.slug(), "access_denied");
/// let newer: DeviceRefusal = serde_json::from_str("\"something_new\"").unwrap();
/// assert_eq!(newer, DeviceRefusal::Unknown);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DeviceRefusal {
    /// Nobody approved or denied it yet: ask again after the interval.
    AuthorizationPending,
    /// Asked too soon: wait five seconds more between polls from now on.
    SlowDown,
    /// A person denied it.
    AccessDenied,
    /// It expired before it was approved, or was already collected.
    ExpiredToken,
    /// The device code is not one this server handed out.
    InvalidGrant,
    /// Something the request needs is missing or malformed.
    InvalidRequest,
    /// The request names a grant this endpoint does not serve.
    UnsupportedGrantType,
    /// Too many requests wait already, or came from one place lately.
    TooManyRequests,
    /// Signing in from another device is not available on this server now.
    TemporarilyUnavailable,
    /// An answer this build does not know.
    #[serde(other)]
    Unknown,
}

impl DeviceRefusal {
    /// The refusal as the API writes it, such as `authorization_pending`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            DeviceRefusal::AuthorizationPending => "authorization_pending",
            DeviceRefusal::SlowDown => "slow_down",
            DeviceRefusal::AccessDenied => "access_denied",
            DeviceRefusal::ExpiredToken => "expired_token",
            DeviceRefusal::InvalidGrant => "invalid_grant",
            DeviceRefusal::InvalidRequest => "invalid_request",
            DeviceRefusal::UnsupportedGrantType => "unsupported_grant_type",
            DeviceRefusal::TooManyRequests => "too_many_requests",
            DeviceRefusal::TemporarilyUnavailable => "temporarily_unavailable",
            DeviceRefusal::Unknown => "unknown",
        }
    }

    /// Whether the device should ask again: the request is still waiting.
    #[must_use]
    pub fn keep_polling(self) -> bool {
        matches!(
            self,
            DeviceRefusal::AuthorizationPending | DeviceRefusal::SlowDown
        )
    }
}

/// The body of a refusal: the reason and a sentence for people.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRefusalBody {
    /// The reason.
    pub error: DeviceRefusal,
    /// What happened, in English.
    #[serde(default)]
    pub error_description: String,
    /// With [`DeviceRefusal::AccessDenied`]: nobody refused the device, the
    /// verification code given was another one (ADR 86).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mismatch: bool,
}

/// How the client for phones names itself when it asks to be let in: whoever
/// approves is offered the way back to it.
pub const PHONE_CLIENT: &str = "paapeOS Android";

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(byte: u8) -> SecretDigest {
        SecretDigest([byte; 32])
    }

    #[test]
    fn digests_compare_and_travel_as_hex() {
        let one = digest(0xab);
        assert!(one.matches(&digest(0xab)));
        assert!(!one.matches(&digest(0xac)));
        let json = serde_json::to_string(&one).unwrap();
        assert_eq!(json, format!("\"{}\"", "ab".repeat(32)));
        assert_eq!(serde_json::from_str::<SecretDigest>(&json).unwrap(), one);
        assert!(serde_json::from_str::<SecretDigest>("\"zz\"").is_err());
        assert_eq!(format!("{one:?}"), "SecretDigest(abababab…)");
        assert!(SecretDigest::from_hex(&"g".repeat(64)).is_none());
        assert!(SecretDigest::from_hex(&"é".repeat(32)).is_none());
    }

    #[test]
    fn each_secret_is_classified() {
        let mut secrets = SessionSecrets::new(digest(1), 0);
        secrets.pending = Some(IssuedSecret {
            digest: digest(2),
            at: 10,
        });
        secrets.previous = Some(GraceSecret {
            digest: digest(3),
            until: 50,
        });
        secrets.retire(digest(4));
        assert_eq!(secrets.classify(&digest(1), 40), SecretMatch::Current);
        assert_eq!(secrets.classify(&digest(2), 40), SecretMatch::Pending);
        assert_eq!(secrets.classify(&digest(3), 50), SecretMatch::Previous);
        assert_eq!(secrets.classify(&digest(3), 51), SecretMatch::Retired);
        assert_eq!(secrets.classify(&digest(4), 0), SecretMatch::Retired);
        assert_eq!(secrets.classify(&digest(5), 0), SecretMatch::Unknown);
    }

    #[test]
    fn only_the_latest_retired_secrets_are_kept() {
        let mut secrets = SessionSecrets::new(digest(0), 0);
        for byte in 1..=(RETIRED_KEPT as u8 + 3) {
            secrets.retire(digest(byte));
        }
        assert_eq!(secrets.retired.len(), RETIRED_KEPT);
        assert_eq!(secrets.retired[0], digest(4), "the oldest are forgotten");
        assert_eq!(secrets.classify(&digest(1), 0), SecretMatch::Unknown);
        assert_eq!(
            secrets.classify(&digest(RETIRED_KEPT as u8 + 3), 0),
            SecretMatch::Retired
        );
    }

    #[test]
    fn a_record_is_listed_without_its_secrets() {
        let record = SessionRecord {
            id: "s1".to_string(),
            principal: Principal {
                name: "phone".to_string(),
                role: Role::Operator,
            },
            origin: "token:0011".to_string(),
            origin_role: Role::Operator,
            kind: SessionKind::Browser,
            device: "Firefox · Android".to_string(),
            approved_from: None,
            approved_by: None,
            reads: Vec::new(),
            owner_generation: None,
            television: false,
            remember: true,
            created_at: 0,
            last_used_at: 60,
            expires_at: 86_400,
            locked_at: None,
            reopened_at: None,
            approval: None,
            password_of: None,
            unproven: false,
            undone: false,
            never_approves: false,
            secrets: SessionSecrets::new(digest(9), 0),
            version: 3,
        };
        let info = record.info(true);
        assert_eq!(info.last_used_at, "1970-01-01T00:01:00Z");
        assert_eq!(info.expires_at, "1970-01-02T00:00:00Z");
        let json = serde_json::to_string(&info).unwrap();
        assert!(!json.contains(&digest(9).to_hex()), "{json}");
        assert!(!json.contains("token:"), "{json}");
        let stored = serde_json::to_string(&record).unwrap();
        let back: SessionRecord = serde_json::from_str(&stored).unwrap();
        assert_eq!(back, record);
        // A record kept before a program could be granted anything still
        // loads, and reads nothing.
        let mut old: serde_json::Value = serde_json::from_str(&stored).unwrap();
        let fields = old.as_object_mut().unwrap();
        assert!(fields.remove("reads").is_some());
        assert!(fields.remove("owner_generation").is_some());
        let old: SessionRecord = serde_json::from_value(old).unwrap();
        assert!(old.reads.is_empty());
        assert_eq!(old, record);
    }

    #[test]
    fn a_device_credential_never_shows_in_debug_output() {
        let credential = DeviceCredential {
            access_token: "paapeos_device_secret".to_string(),
            token_type: "Bearer".to_string(),
            expires_in: 60,
            session: "s1".to_string(),
            name: "phone".to_string(),
            role: Role::Viewer,
        };
        let shown = format!("{credential:?}");
        assert!(!shown.contains("secret"), "{shown}");
        let json = serde_json::to_value(&credential).unwrap();
        assert_eq!(json["token_type"], "Bearer");
        assert_eq!(json["role"], "viewer");
    }

    #[test]
    fn refusals_read_as_the_standard_writes_them() {
        for refusal in [
            DeviceRefusal::AuthorizationPending,
            DeviceRefusal::SlowDown,
            DeviceRefusal::AccessDenied,
            DeviceRefusal::ExpiredToken,
            DeviceRefusal::InvalidGrant,
            DeviceRefusal::InvalidRequest,
            DeviceRefusal::UnsupportedGrantType,
            DeviceRefusal::TooManyRequests,
            DeviceRefusal::TemporarilyUnavailable,
        ] {
            let json = serde_json::to_string(&refusal).unwrap();
            assert_eq!(json, format!("\"{}\"", refusal.slug()));
            assert_eq!(
                serde_json::from_str::<DeviceRefusal>(&json).unwrap(),
                refusal
            );
        }
        let body: DeviceRefusalBody = serde_json::from_str(r#"{"error":"expired_token"}"#).unwrap();
        assert_eq!(body.error, DeviceRefusal::ExpiredToken);
        assert!(!body.mismatch);
        assert!(!serde_json::to_string(&body).unwrap().contains("mismatch"));
        assert!(!body.error.keep_polling());
        let authorization: DeviceAuthorization = serde_json::from_value(serde_json::json!({
            "device_code": "d", "user_code": "BCDF-GHJK",
            "verification_uri": "https://paapeos.example.org/device",
            "verification_uri_complete": "https://paapeos.example.org/device?code=BCDF-GHJK",
            "expires_in": 600, "interval": 5
        }))
        .unwrap();
        assert_eq!(authorization.qr_svg, None);
        // A server older than the verification code sends none.
        assert_eq!(authorization.verification(), None);
    }

    fn info(
        id: &str,
        name: &str,
        kind: SessionKind,
        device: &str,
        used: &str,
        current: bool,
    ) -> SessionInfo {
        SessionInfo {
            id: id.to_string(),
            name: name.to_string(),
            role: Role::Member,
            kind,
            device: device.to_string(),
            approved_from: None,
            reads: Vec::new(),
            remember: true,
            created_at: used.to_string(),
            last_used_at: used.to_string(),
            expires_at: "2027-12-01T00:00:00Z".to_string(),
            signed_out: false,
            never_approves: false,
            current,
        }
    }

    #[test]
    fn sessions_of_one_device_and_person_are_one_item_with_the_latest_use() {
        let sessions = vec![
            info(
                "a",
                "ana",
                SessionKind::Browser,
                "Chrome \u{b7} Linux",
                "2026-12-31T10:00:00Z",
                true,
            ),
            info(
                "b",
                "ana",
                SessionKind::Browser,
                "Chrome \u{b7} Linux",
                "2026-12-30T10:00:00Z",
                false,
            ),
            info(
                "c",
                "ana",
                SessionKind::Browser,
                "Firefox \u{b7} Linux",
                "2026-12-29T10:00:00Z",
                false,
            ),
            info(
                "d",
                "bo",
                SessionKind::Browser,
                "Chrome \u{b7} Linux",
                "2026-12-28T10:00:00Z",
                false,
            ),
        ];
        let groups = group_sessions(&sessions);
        assert_eq!(groups.len(), 3);
        assert!(groups[0].current, "the device in use comes first");
        assert_eq!(groups[0].sessions.len(), 2, "same person and device");
        assert_eq!(groups[0].name(), "ana");
        assert_eq!(groups[0].device_title(), "Chrome \u{b7} Linux");
        assert_eq!(groups[0].last_used_at, "2026-12-31T10:00:00Z");
        assert_eq!(
            groups[0]
                .sessions
                .iter()
                .map(|one| one.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(
            groups[1].device_title(),
            "Firefox \u{b7} Linux",
            "by the latest use"
        );
        assert_eq!(groups[2].name(), "bo", "another person is another item");
    }

    #[test]
    fn a_program_shows_the_name_of_the_program() {
        let with_device = info(
            "p1",
            "ana/laptop",
            SessionKind::Device,
            "paapeos \u{b7} machine (windows)",
            "2026-12-31T10:00:00Z",
            false,
        );
        assert_eq!(with_device.device_title(), "paapeos");
        let without_device = info(
            "p2",
            "ana/laptop",
            SessionKind::Device,
            "",
            "2026-12-31T10:00:00Z",
            false,
        );
        assert_eq!(without_device.device_title(), "laptop");
        assert_eq!(
            info(
                "b",
                "ana",
                SessionKind::Browser,
                "Chrome \u{b7} Linux",
                "2026-12-31T10:00:00Z",
                false,
            )
            .device_title(),
            "Chrome \u{b7} Linux"
        );
    }

    #[test]
    fn a_verification_code_is_two_or_six_digits_and_nothing_else() {
        let shown = |code: &str| {
            serde_json::from_value::<DeviceAuthorization>(serde_json::json!({
                "device_code": "d", "user_code": "BCDF-GHJK",
                "verification_uri": "https://paapeos.example.org/device",
                "verification_uri_complete": "https://paapeos.example.org/device?code=BCDF-GHJK",
                "expires_in": 300, "interval": 5, "verification_code": code
            }))
            .unwrap()
            .verification()
        };
        assert_eq!(shown("47").as_deref(), Some("47"));
        assert_eq!(shown("482913").as_deref(), Some("482 913"));
        for other in [
            "",
            "4",
            "471",
            "BCDF-GHJK",
            "4 7",
            "<b>",
            "\u{1b}[2J",
            "٤٧",
            "4829130",
        ] {
            assert_eq!(shown(other), None, "{other}");
        }
    }
}
