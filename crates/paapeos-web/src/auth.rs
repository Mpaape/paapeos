//! Who is calling: API tokens, sign-in sessions and the access policy.
//!
//! - **API tokens** are random strings an owner creates with `paaped token
//!   new`. The configuration holds only their SHA-256 hash (or the path of a
//!   file with the token, for a Kubernetes Secret), each with a name and a
//!   [`Role`]. Clients send them as `Authorization: Bearer <token>`.
//! - **Sessions** are for people with a browser: the sign-in form exchanges
//!   a token for an `HttpOnly`, `Secure`, `SameSite=Strict` cookie, and
//!   every form that changes something carries the session's CSRF token.
//! - **The policy** (`[auth] mode`): in `open` mode anyone may read, as
//!   before; in `token` mode reading needs a token or a session too. Actions
//!   always need a signed-in caller, and an operator (see ADR 4).
//! - **Machines of the pool** (ADR 10) send their own credential as a bearer
//!   token. It is not configured here: it comes from joining the pool, and
//!   gives the role `machine`, which reaches only the pool's routes about
//!   that machine. It never opens a browser session, and no
//!   `[[auth.tokens]]` entry may have that role.
//!
//! Tokens, session cookies and CSRF tokens are compared in constant time.

use paapeos_core::model::{Principal, Role};
use paapeos_core::pool::MachineId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

/// The cookie that holds a sign-in session.
pub(crate) const SESSION_COOKIE: &str = "paapeos_session";
/// What every token `paaped token new` creates starts with, so secret
/// scanners can recognise one.
pub const TOKEN_PREFIX: &str = "paapeos_";
/// The shortest token accepted from a token file.
const MIN_TOKEN_LEN: usize = 24;
/// The most sessions kept at once; the oldest is dropped beyond it.
const MAX_SESSIONS: usize = 1024;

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
}

impl AuthMode {
    /// `open` or `token`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            AuthMode::Open => "open",
            AuthMode::Token => "token",
        }
    }
}

/// The `[auth]` section of the configuration file.
///
/// ```toml
/// [auth]
/// mode = "token"
/// session_hours = 12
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
    /// How long a browser session lasts, in hours.
    pub session_hours: u64,
    /// The API tokens.
    pub tokens: Vec<TokenEntry>,
}

impl Default for AuthSettings {
    fn default() -> Self {
        AuthSettings {
            mode: AuthMode::Open,
            session_hours: 12,
            tokens: Vec::new(),
        }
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

/// A signed-in browser session.
#[derive(Debug, Clone)]
pub(crate) struct Session {
    pub(crate) principal: Principal,
    pub(crate) csrf: String,
    expires: Instant,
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

/// The caller of one request, as the `identify` middleware found it.
#[derive(Debug, Clone)]
pub struct Caller {
    /// Who, when known.
    pub principal: Option<Principal>,
    /// How they proved it.
    pub via: Via,
    /// The session's CSRF token, for forms.
    pub csrf: Option<String>,
    /// The server's mode.
    pub mode: AuthMode,
    /// The machine of the pool the caller is, when it sent a machine
    /// credential; its principal then has the role `machine`.
    pub machine: Option<MachineId>,
}

impl Caller {
    /// Whether this caller may read the modules: a viewer or an operator,
    /// or anyone anonymous in open mode. A machine of the pool never.
    #[must_use]
    pub fn may_read(&self) -> bool {
        match &self.principal {
            Some(principal) => principal.role.may_read(),
            None => self.mode == AuthMode::Open,
        }
    }

    /// Whether a person signed in: a token or a session of a viewer or an
    /// operator, not a machine.
    #[must_use]
    pub fn is_person(&self) -> bool {
        self.principal
            .as_ref()
            .is_some_and(|principal| principal.role.for_people())
    }

    /// Whether `sent` is this session's CSRF token.
    #[must_use]
    pub fn csrf_matches(&self, sent: &str) -> bool {
        self.csrf
            .as_deref()
            .is_some_and(|csrf| equal(csrf.as_bytes(), sent.as_bytes()))
    }
}

/// The token holders and the open sessions.
pub struct Auth {
    mode: AuthMode,
    session_ttl: Duration,
    tokens: Vec<([u8; 32], Principal)>,
    sessions: Mutex<HashMap<[u8; 32], Session>>,
}

impl Default for Auth {
    /// Open mode with no token: what a configuration without `[auth]` gets.
    fn default() -> Self {
        Auth {
            mode: AuthMode::Open,
            session_ttl: Duration::from_secs(12 * 3600),
            tokens: Vec::new(),
            sessions: Mutex::new(HashMap::new()),
        }
    }
}

impl Auth {
    /// Checks `[auth]` and reads the token files.
    ///
    /// # Errors
    ///
    /// A name that is empty, repeated or has other characters; an entry with
    /// both or neither of `sha256` and `token_file`; a hash that is not 64
    /// hexadecimal digits; a token file that cannot be read or holds fewer
    /// than 24 characters; two entries with the same token; token mode with
    /// no token at all; a session of 0 hours.
    pub fn from_settings(settings: &AuthSettings) -> Result<Auth, String> {
        if settings.session_hours == 0 {
            return Err("auth.session_hours must be at least 1".to_string());
        }
        let mut tokens: Vec<([u8; 32], Principal)> = Vec::new();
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
            if tokens.iter().any(|(_, known)| known.name == entry.name) {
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
            if tokens.iter().any(|(known, _)| known == &hash) {
                return Err(format!(
                    "auth.tokens \"{}\": the same token is listed twice",
                    entry.name
                ));
            }
            tokens.push((
                hash,
                Principal {
                    name: entry.name.clone(),
                    role: entry.role,
                },
            ));
        }
        if settings.mode == AuthMode::Token && tokens.is_empty() {
            return Err(
                "auth.mode is \"token\" but no [[auth.tokens]] is configured: nobody could sign in"
                    .to_string(),
            );
        }
        Ok(Auth {
            mode: settings.mode,
            session_ttl: Duration::from_secs(settings.session_hours * 3600),
            tokens,
            sessions: Mutex::new(HashMap::new()),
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

    /// How long a session lasts.
    pub(crate) fn session_ttl(&self) -> Duration {
        self.session_ttl
    }

    /// The holder of `token`, if it is one of the configured tokens. Every
    /// configured hash is compared, in constant time, whatever matches.
    #[must_use]
    pub fn verify(&self, token: &str) -> Option<Principal> {
        let hash = digest(token.trim());
        let mut found = None;
        for (known, principal) in &self.tokens {
            if equal(known, &hash) {
                found = Some(principal.clone());
            }
        }
        found
    }

    /// Opens a session for `principal`. Returns the cookie value.
    ///
    /// # Errors
    ///
    /// When the system has no randomness to give.
    pub(crate) fn start_session(&self, principal: Principal) -> Result<String, getrandom::Error> {
        let cookie = random_hex()?;
        let session = Session {
            principal,
            csrf: random_hex()?,
            expires: Instant::now() + self.session_ttl,
        };
        let mut sessions = self.lock();
        let now = Instant::now();
        sessions.retain(|_, session| session.expires > now);
        if sessions.len() >= MAX_SESSIONS {
            if let Some(oldest) = sessions
                .iter()
                .min_by_key(|(_, session)| session.expires)
                .map(|(key, _)| *key)
            {
                sessions.remove(&oldest);
            }
        }
        sessions.insert(digest(&cookie), session);
        Ok(cookie)
    }

    /// The live session a cookie value names. Sessions are keyed by the
    /// hash of the cookie, so looking one up reveals nothing about others.
    pub(crate) fn session(&self, cookie: &str) -> Option<Session> {
        let key = digest(cookie);
        let mut sessions = self.lock();
        match sessions.get(&key) {
            Some(session) if session.expires > Instant::now() => Some(session.clone()),
            Some(_) => {
                sessions.remove(&key);
                None
            }
            None => None,
        }
    }

    /// Closes the session a cookie value names.
    pub(crate) fn end_session(&self, cookie: &str) {
        self.lock().remove(&digest(cookie));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; 32], Session>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// A new API token: the prefix and 256 random bits as hexadecimal.
///
/// # Errors
///
/// When the system has no randomness to give.
pub fn new_token() -> Result<String, getrandom::Error> {
    Ok(format!("{TOKEN_PREFIX}{}", random_hex()?))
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

/// 256 random bits as hexadecimal.
pub(crate) fn random_hex() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 32];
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

/// Constant-time equality for secrets of the same length; different
/// lengths are unequal (the length of a CSRF token is not a secret).
fn equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(raw: &str) -> AuthSettings {
        toml::from_str(raw).expect("valid [auth]")
    }

    fn entry(name: &str, role: &str, token: &str) -> String {
        format!(
            "[[tokens]]\nname = \"{name}\"\nrole = \"{role}\"\nsha256 = \"{}\"\n",
            hash_token(token)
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

    #[test]
    fn tokens_verify_to_their_holder_and_nothing_else() {
        let raw = entry("phone", "operator", "token-phone-0123456789abcdef")
            + &entry("tv", "viewer", "token-tv-0123456789abcdef");
        let auth = Auth::from_settings(&settings(&raw)).unwrap();
        let phone = auth.verify("token-phone-0123456789abcdef").unwrap();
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
        let dir = std::env::temp_dir().join(format!("paapeos-auth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("token");
        std::fs::write(&file, "paapeos_from-a-secret-0123456789\n").unwrap();
        let raw = format!(
            "mode = \"token\"\n[[tokens]]\nname = \"agent\"\nrole = \"viewer\"\ntoken_file = \"{}\"\n",
            file.display()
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
        assert!(refused("mode = \"token\"\n"), "nobody could sign in");
        assert!(refused("session_hours = 0\n"));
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
    fn sessions_hold_a_principal_and_a_csrf_token_until_closed() {
        let auth = Auth::default();
        let principal = Principal {
            name: "phone".to_string(),
            role: Role::Operator,
        };
        let cookie = auth.start_session(principal.clone()).unwrap();
        let session = auth.session(&cookie).expect("open");
        assert_eq!(session.principal, principal);
        assert_eq!(session.csrf.len(), 64);
        assert!(auth.session("not-a-session").is_none());
        let caller = Caller {
            principal: Some(principal),
            via: Via::Session,
            csrf: Some(session.csrf.clone()),
            mode: AuthMode::Token,
            machine: None,
        };
        assert!(caller.csrf_matches(&session.csrf));
        assert!(!caller.csrf_matches(""));
        assert!(!caller.csrf_matches(&cookie));
        auth.end_session(&cookie);
        assert!(auth.session(&cookie).is_none());
    }

    #[test]
    fn expired_sessions_are_gone() {
        let auth = Auth {
            session_ttl: Duration::ZERO,
            ..Auth::default()
        };
        let cookie = auth
            .start_session(Principal {
                name: "x".to_string(),
                role: Role::Viewer,
            })
            .unwrap();
        assert!(auth.session(&cookie).is_none());
    }
}
