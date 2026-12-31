//! Signing in on a new device without typing a token: the device asks, a
//! person approves it from a device that is already signed in, and the new
//! device collects a session of its own (ADR 12).
//!
//! The steps are those of the device authorization grant of OAuth 2.0
//! (RFC 8628):
//!
//! 1. The new device asks ([`DeviceLogins::request`]). It gets a secret
//!    *device code*, which only it holds, and a short *user code* for
//!    people, such as `BCDF-GHJK`.
//! 2. A signed-in person types or scans the user code, sees what asks, from
//!    where and when ([`DeviceLogins::lookup`]), and approves it with a role
//!    no higher than their own, or denies it ([`DeviceLogins::decide`]).
//! 3. The new device polls with its device code ([`DeviceLogins::poll`]),
//!    no faster than the interval, and once approved collects the grant.
//!    The front end opens a session with it, then tells the use case that
//!    the grant was collected ([`DeviceLogins::collected`]), or gives it
//!    back when the session could not be opened
//!    ([`DeviceLogins::give_back`]), so the device gets it at its next
//!    poll. A grant opens one session.
//!
//! A person who approves compares a *verification code* (ADR 86): the asking
//! device shows it, and whoever approves chooses it among three or types it
//! ([`DeviceLogins::answer`]). It has two digits inside the local networks
//! and six anywhere else. One answer settles a request, right or wrong.
//!
//! The user code alone is never enough: whoever collects the grant must
//! hold the device code. Both codes are kept only as digests, and compared
//! in constant time; the verification code opens nothing and is kept as it
//! is shown. A request lasts [`REQUEST_TTL`] seconds; at most
//! [`MAX_PENDING`] wait at once, at most [`MAX_PENDING_PER_PLACE`] from one
//! place: one more takes the place of the oldest of the place that holds
//! most, so nobody waits for what somebody else gave up. Each place may ask
//! a few times a minute, and waits after a refusal. Requests live in
//! memory: a restart of the server cancels them, and the device asks again.
//! Every request, approval, denial and expiry is audited.

mod approvals;

pub use approvals::{InvitationWaiting, Offered, OFFER_TTL};

use crate::credentials::{granted_reads, reading};
use crate::sessions::FirstDay;
use crate::{ActionLimit, Admission, Throttle};
use paapeos_core::credentials::holder;
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::people::Own;
use paapeos_core::ports::AuditLog;
use paapeos_core::roster::{shows_whole, valid_display};
use paapeos_core::session::{Approval, SecretDigest, SessionKind, SessionRecord};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// The audit name of a device asking to sign in.
pub const REQUEST_ACTION: &str = "device.request";
/// The audit name of a person approving a device.
pub const APPROVE_ACTION: &str = "device.approve";
/// The audit name of a device approved by the server's own command (ADR 86).
pub const APPROVE_LOCAL_ACTION: &str = "device.approve_local";
/// The audit name of a person denying a device.
pub const DENY_ACTION: &str = "device.deny";
/// What the audit log calls letting a device in for a person (ADR 44).
pub const ADMIT_ACTION: &str = "device.admit";
/// The audit name of a request that expired before it was collected, or was
/// given up or replaced.
pub const EXPIRE_ACTION: &str = "device.expire";
/// The audit name of an operator inviting a device.
pub const INVITE_ACTION: &str = "device.invite";
/// The audit name of an invitation redeemed.
pub const ENROL_ACTION: &str = "device.enrol";
/// The audit name of a person looking up user codes too often.
pub const LOOKUP_ACTION: &str = "device.lookup";
/// Who the audit log names for a device that is not signed in yet.
pub const ANONYMOUS: &str = "anonymous";

/// Who the audit log names for what `paaped approve` did.
pub const SERVER: &str = "server";
/// What stands in the place of an approving session for what it did: such a
/// device waits for no first day.
pub const SERVER_ORIGIN: &str = "server:approve";

/// Who answered a request with that command, among the names of people: no
/// person may have a name with a parenthesis.
const BY_COMMAND: &str = "(server)";

/// Seconds a request waits for approval.
pub const REQUEST_TTL: u64 = 300;
/// Seconds an invitation waits to be used.
pub const INVITATION_TTL: u64 = 600;
/// Seconds an invitation for a member waits: it may be sent to them.
pub const MEMBER_INVITATION_TTL: u64 = 24 * 3600;
/// The audit name of an invitation taken back before it was used.
pub const CANCEL_ACTION: &str = "device.invite_cancel";
/// The audit name of an approval undone before its device collected it.
pub const UNDO_ACTION: &str = "device.undo";
/// Seconds without an answer until the approvers may be told again, and
/// between two times they are.
pub const QUIET_AFTER: u64 = 60;
/// The most requests that wait at once while no administrator ever signed
/// in: one from each place.
pub const MAX_PENDING_SETUP: usize = 3;
/// The longest name a person types for a request, in characters.
pub const NAME_MAX: usize = 40;
/// Seconds a place waits after a refusal or a wrong code.
const WAIT_AFTER_REFUSAL: u64 = 60;
/// Seconds it waits after [`REFUSALS`] of them within [`REFUSALS_WITHIN`].
const WAIT_AFTER_REFUSALS: u64 = 3600;
const REFUSALS: usize = 3;
const REFUSALS_WITHIN: u64 = 600;
/// Seconds a device waits between two polls at first.
pub const INTERVAL: u64 = 5;
/// Seconds added to the interval each time a device polls too soon.
pub const SLOW_DOWN: u64 = 5;
/// The most requests that wait at once.
pub const MAX_PENDING: usize = 16;
/// The most requests that wait at once from one place.
pub const MAX_PENDING_PER_PLACE: usize = 3;
/// The letters of a user code, as RFC 8628 suggests: consonants only, so
/// no word is spelled, and neither `I` nor `O` is mistaken for a digit.
pub const USER_CODE_ALPHABET: &[u8; 20] = b"BCDFGHJKLMNPQRSTVWXZ";
/// How many letters a user code has: 20⁸, about 2.6 × 10¹⁰ codes.
pub const USER_CODE_LEN: usize = 8;

/// A user code made from random bytes, or `None` when they are too few.
///
/// Bytes from 240 up are skipped, so every letter is equally likely.
///
/// # Examples
///
/// ```
/// use paapeos_app::device_login::{format_user_code, user_code};
///
/// let code = user_code(&[0, 1, 2, 3, 255, 4, 5, 6, 7]).unwrap();
/// assert_eq!(code, "BCDFGHJK");
/// assert_eq!(format_user_code(&code), "BCDF-GHJK");
/// assert_eq!(user_code(&[0; 7]), None);
/// ```
#[must_use]
pub fn user_code(random: &[u8]) -> Option<String> {
    let letters: String = random
        .iter()
        .filter(|byte| **byte < 240)
        .map(|byte| char::from(USER_CODE_ALPHABET[usize::from(*byte) % USER_CODE_ALPHABET.len()]))
        .take(USER_CODE_LEN)
        .collect();
    (letters.len() == USER_CODE_LEN).then_some(letters)
}

/// A user code as people type it, in either case, with or without the dash
/// and spaces, as its eight letters; `None` when it cannot be one.
///
/// # Examples
///
/// ```
/// use paapeos_app::device_login::normalize_user_code;
///
/// assert_eq!(normalize_user_code(" bcdf-ghjk ").as_deref(), Some("BCDFGHJK"));
/// assert_eq!(normalize_user_code("BCDF GHJ"), None);
/// assert_eq!(normalize_user_code("ABCD-EFGH"), None, "no vowels");
/// ```
#[must_use]
pub fn normalize_user_code(text: &str) -> Option<String> {
    let letters: String = text
        .chars()
        .filter(|c| !matches!(c, '-' | ' ' | '\t'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let valid = letters.len() == USER_CODE_LEN
        && letters
            .bytes()
            .all(|byte| USER_CODE_ALPHABET.contains(&byte));
    valid.then_some(letters)
}

/// A user code of eight letters in two groups of four, as screens show it.
#[must_use]
pub fn format_user_code(code: &str) -> String {
    if code.len() == USER_CODE_LEN && code.is_ascii() {
        format!("{}-{}", &code[..4], &code[4..])
    } else {
        code.to_string()
    }
}

/// The name a person types when a device asks for them, trimmed; `None` when
/// it is empty, longer than [`NAME_MAX`] or holds a character that cannot be
/// read.
///
/// ```
/// use paapeos_app::device_login::request_name;
///
/// assert_eq!(request_name(" Bo ").as_deref(), Some("Bo"));
/// assert_eq!(request_name("  "), None);
/// assert_eq!(request_name("a\nb"), None);
/// assert_eq!(request_name("Ana\u{ad} Lima"), None, "it shows as another's");
/// assert_eq!(request_name(&"a".repeat(41)), None);
/// ```
#[must_use]
pub fn request_name(text: &str) -> Option<String> {
    let name = text.trim();
    (name.chars().count() <= NAME_MAX && valid_display(name) && shows_whole(name))
        .then(|| name.to_string())
}

/// The code the asking device shows and whoever approves gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Verification {
    code: String,
    /// The code and two others, in the order every approver sees; only for
    /// a code of two digits, and a device that shows it ([`offers`]).
    choices: Option<[String; 3]>,
}

impl Verification {
    /// Made from `random`. No code or choice of `waiting`, the requests that
    /// wait, is used again, so a choice is never another request's code.
    fn new(random: &[u8; 32], inside: bool, waiting: &[&Verification]) -> Verification {
        let mut draws = random
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| u32::from_be_bytes(*bytes));
        let mut below = move |limit: usize| {
            let limit = u32::try_from(limit.max(1)).unwrap_or(u32::MAX);
            draws.next().unwrap_or_default() % limit
        };
        if !inside {
            let mut code = 100_000 + below(900_000);
            while waiting.iter().any(|other| other.code == code.to_string()) {
                code = 100_000 + (code + 1 - 100_000) % 900_000;
            }
            return Verification {
                code: code.to_string(),
                choices: None,
            };
        }
        let mut free: Vec<String> = (10..=99)
            .map(|number: u32| number.to_string())
            .filter(|code| {
                !waiting.iter().any(|other| {
                    other.code == *code
                        || other
                            .choices
                            .as_ref()
                            .is_some_and(|choices| choices.contains(code))
                })
            })
            .collect();
        let code = free.swap_remove(below(free.len()) as usize);
        let mut choices = [code.clone(), String::new(), String::new()];
        for at in 1..3 {
            let unlike = |other: &&String| {
                choices[..at]
                    .iter()
                    .all(|known| known.bytes().zip(other.bytes()).all(|(a, b)| a != b))
            };
            let apart: Vec<&String> = free.iter().filter(unlike).collect();
            let apart = if apart.is_empty() {
                free.iter().collect()
            } else {
                apart
            };
            let chosen = apart[below(apart.len()) as usize].clone();
            free.retain(|other| *other != chosen);
            choices[at] = chosen;
        }
        choices.swap(2, below(3) as usize);
        choices.swap(1, below(2) as usize);
        Verification {
            code,
            choices: Some(choices),
        }
    }
}

/// The digest of a normalised user code, as requests keep it.
fn code_digest(code: &str) -> SecretDigest {
    use sha2::{Digest, Sha256};
    SecretDigest(Sha256::digest(format!("paapeos user code {code}").as_bytes()).into())
}

/// A device asking to sign in. The front end makes up the id, the device
/// code and the user code, and keeps nothing; the use case keeps digests.
#[derive(Debug, Clone)]
pub struct DeviceRequest {
    /// A random id, the public half of the device code.
    pub id: String,
    /// The digest of the secret half of the device code.
    pub secret: SecretDigest,
    /// The user code, normalised ([`normalize_user_code`]).
    pub user_code: String,
    /// What will hold the session: a browser, or a program.
    pub kind: SessionKind,
    /// A rough name for the device; may be empty.
    pub device: String,
    /// Where the request came from, as the approval screen shows it; may
    /// be empty.
    pub from: String,
    /// Where the request came from, as the limits count it: the client's
    /// address as the front end can trust it, or a range of addresses one
    /// client holds. Empty when it cannot be told, which counts as one
    /// place.
    pub place: String,
    /// The name the person typed ([`request_name`]); empty for a program
    /// that asks for nobody and acts for whoever approves it.
    pub name: String,
    /// Whether it came from the local networks, as far as the front end can
    /// tell: the verification code then has two digits, and six otherwise.
    pub inside: bool,
    /// Whether no administrator ever signed in: fewer requests wait.
    pub setup: bool,
    /// Whether the device asks to be approved with the server's own command.
    pub by_server: bool,
    /// Random bytes the verification code is made from.
    pub random: [u8; 32],
    /// The marker of the "Add device" whose address was opened
    /// ([`DeviceLogins::offer`]). The request is then for its owner, whatever
    /// `name` says, and its code is always typed.
    pub marker: Option<String>,
}

/// What a request was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    /// The code to show, for whoever approves to compare. For the asking
    /// device only.
    pub verification: String,
    /// When it expires, in unix seconds.
    pub expires_at: u64,
    /// Seconds between two polls.
    pub interval: u64,
}

/// A request waiting for approval, as the approval screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// Its public id, by which an approver who was shown it answers.
    pub id: String,
    /// The name the person typed; empty for a program.
    pub name: String,
    /// Whether it came from the local networks.
    pub inside: bool,
    /// How many digits its verification code has.
    pub digits: usize,
    /// The three codes to choose among, one of them right, when it may be
    /// answered with a choice ([`may_choose`]). For approvers only.
    pub choices: Option<[String; 3]>,
    /// The session whose "Add device" this one opened, if it did.
    pub offered_by: Option<String>,
    /// What will hold the session.
    pub kind: SessionKind,
    /// A rough name for the device; empty when it could not be told.
    pub device: String,
    /// Where it came from; empty when it could not be told.
    pub from: String,
    /// When it was made, in unix seconds.
    pub requested_at: u64,
    /// When it expires, in unix seconds.
    pub expires_at: u64,
}

/// How a request of one's own stands, for the asking device to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asking {
    /// The code to show.
    pub verification: String,
    /// The name that was typed.
    pub name: String,
    /// Whether it came from the local networks.
    pub inside: bool,
    /// Whether it asks to be approved with the server's own command.
    pub by_server: bool,
    /// When it was made, in unix seconds.
    pub requested_at: u64,
    /// When it expires, in unix seconds.
    pub expires_at: u64,
    /// Whether nobody answered for a while: the approvers may be told again.
    pub quiet: bool,
    /// Whether it is still undecided.
    pub undecided: bool,
}

/// The verification code as whoever approves gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Chosen among the three.
    Chosen(String),
    /// Typed.
    Typed(String),
}

/// Whom a request is approved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whom {
    /// The approver themselves.
    Approver,
    /// A person who does not exist yet.
    New,
    /// Another person, who exists.
    Another,
}

/// Whether a request may be answered by choosing its code among three: one
/// that has them (`offered`, [`Waiting::choices`]), as a member, for a new
/// person or the approver. Everything else is typed: a tap in the wrong place
/// then lets in one time out of three, as a member and nothing more.
#[must_use]
pub fn may_choose(offered: bool, role: Role, whom: Whom) -> bool {
    offered && role == Role::Member && whom != Whom::Another
}

/// Whether three codes are offered for `new`: it comes from the local
/// networks, and shows its code. A browser does. So does a program that says
/// who asks, which no program older than the code can; of any other it is not
/// known, and whoever approves would be left to guess.
fn offers(new: &DeviceRequest) -> bool {
    new.inside && (new.kind == SessionKind::Browser || !new.name.is_empty())
}

/// An invitation an operator makes, before it is kept.
#[derive(Debug, Clone)]
pub struct NewInvitation {
    /// A short random id that names it in the audit log; never the ticket
    /// nor a part of it.
    pub id: String,
    /// The digest of its ticket.
    pub secret: SecretDigest,
    /// The label the device will have under Devices.
    pub device: String,
    /// The role it signs in with; for a person, theirs.
    pub role: Role,
    /// The person of the roster it is for (ADR 44), when it is not the
    /// operator's own device.
    pub person: Option<InvitedPerson>,
    /// Whether that person was created with it.
    pub made: bool,
}

/// Whom an invitation is for, when not the operator who makes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvitedPerson {
    /// Their name in the roster.
    pub name: String,
    /// Their access generation, which binds the new session.
    pub generation: u64,
    /// Their identity generation, which scopes the private notice.
    pub identity_generation: u64,
}

/// What an invitation made for a person is checked against, and told
/// with, when it is redeemed.
pub struct Redeeming<'a> {
    /// The role and access generation the person of this name has now;
    /// `None` when there is nobody by it.
    pub standing: &'a (dyn Fn(&str) -> Option<(Role, u64)> + Send + Sync),
    /// The mandatory private notice; without one no invitation for a
    /// person is redeemed.
    pub notice: Option<&'a AdmissionNotice<'a>>,
}

/// Who redeems an invitation, as the audit log records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redeemer {
    /// What will hold the session: a browser, or a program.
    pub kind: SessionKind,
    /// A rough name for the device, from its user agent; may be empty.
    pub device: String,
    /// Its address, as the trusted-proxy rule gives it; may be empty.
    pub from: String,
}

/// A person authorising a device through a session or their configured token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approver {
    /// The id of their session: what it approves ends with it when it is
    /// found copied or is revoked.
    pub session: Option<String>,
    /// The approval that session came of
    /// ([`paapeos_core::session::SessionRecord::came_of`]).
    pub came_of: Option<String>,
    /// Who, with the role their session acts with.
    pub principal: Principal,
    /// The credential their session was opened with.
    pub origin: String,
    /// That credential's role.
    pub origin_role: Role,
    /// A rough name for their device.
    pub device: String,
    /// Whether this is a person signed in as themselves: only a person may
    /// grant a program what is their own (ADR 31, ADR 52).
    pub by_person: bool,
    /// Their access generation in the roster, when they are one of its
    /// people (ADR 44).
    pub owner_generation: Option<u64>,
    /// Whether they proved just now who they are. A session alone may be a
    /// copy of its cookie: it lets in no program that may act (ADR 89).
    pub proved: bool,
}

/// What a person decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Let the device in.
    Approve {
        /// The role it gets.
        role: Role,
        /// Whether a browser stays signed in (see
        /// `paapeos_app::sessions::NewSession::remember`). A program's
        /// credential always does.
        remember: bool,
        /// What a program reads of the approver's own things (ADR 52);
        /// nothing when empty. A browser takes none.
        reads: Vec<Own>,
    },
    /// Turn it away.
    Deny,
}

/// A device that was let in: what the person it signs in as, and every
/// administrator, are told of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admitted {
    /// Whom it signs in as.
    pub person: String,
    /// Who let it in.
    pub by: String,
    /// What it is: browser or program, its rough name and address.
    pub device: String,
    /// The approver's device, by its rough name.
    pub from: String,
    /// The approval, by the id that undoes it.
    pub approval: String,
}

/// The person and proof generation for a device admission, with its
/// mandatory private notice.
pub struct DeviceAdmission<'a> {
    /// The person whose device will be admitted.
    pub person: &'a Principal,
    /// Their current access generation, which binds the new session.
    pub generation: u64,
    /// Their identity generation, which scopes the private admission notice.
    pub identity_generation: u64,
    /// Their role in the roster, which `person` never has more than: the
    /// session ends when it changes.
    pub standing: Role,
    /// Whether their browser should stay signed in.
    pub remember: bool,
    /// Whether the person was created by this approval.
    pub made: bool,
    /// The mandatory private notice.
    pub notice: &'a AdmissionNotice<'a>,
}

/// The localized notice of an admission. Its placeholders are filled
/// with the actual device and approver before the device may collect it.
pub struct AdmissionNotice<'a> {
    /// The local notification centre.
    pub notifier: &'a crate::events::Notifier,
    /// A localized subject.
    pub subject: String,
    /// Localized text containing the device, approver, location and time placeholders.
    pub text: String,
}

/// What an approved device collects, to open its session with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    /// Who it signs in as, with the role it was granted.
    pub principal: Principal,
    /// The approver's credential: the new session lasts only while it does.
    pub origin: String,
    /// That credential's role.
    pub origin_role: Role,
    /// What will hold the session.
    pub kind: SessionKind,
    /// A rough name for the device.
    pub device: String,
    /// The approver's device, by its rough name.
    pub approved_from: String,
    /// The approver's session, or, when a token approved or invited
    /// without one, that token's origin (`token:…`): the session lasts only
    /// while what approved it does.
    pub approved_by: Option<String>,
    /// What a program reads of its approver's own things (ADR 52).
    pub reads: Vec<Own>,
    /// The approver's access generation, when they granted `reads`.
    pub owner_generation: Option<u64>,
    /// Whether the approver asked that a browser stay signed in.
    pub remember: bool,
    /// What the approval is undone by.
    pub approval: Approval,
    /// Whether whoever let it in had not proved who they are (see
    /// [`SessionRecord::unproven`]).
    pub unproven: bool,
}

/// What a poll finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    /// Nobody decided yet: ask again after the interval.
    Pending {
        /// When the request expires, in unix seconds.
        expires_at: u64,
    },
    /// Asked too soon: the interval is now `interval` seconds.
    SlowDown {
        /// The new interval.
        interval: u64,
        /// When the request expires, in unix seconds.
        expires_at: u64,
    },
    /// Approved: the grant. Until the front end reports it
    /// [`DeviceLogins::collected`] or gives it back, other polls read
    /// [`Poll::Pending`].
    Approved(Box<Grant>),
    /// The server's command approved it as the first administrator: it waits
    /// for their name ([`DeviceLogins::founded`]).
    Founding {
        /// When it expires, in unix seconds.
        expires_at: u64,
    },
    /// Denied.
    Denied,
    /// Ended by an answer with another verification code.
    Mismatch,
    /// Approved, and undone before it was collected.
    Undone,
    /// Expired before it was collected.
    Expired,
    /// No request with this device code: never made, already collected, or
    /// gone long ago.
    Invalid,
}

/// Why a device-login use case could not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeviceError {
    /// Too many requests from one place, or lookups by one person, in a
    /// short time.
    TooMany {
        /// When to try again.
        retry_after: Duration,
    },
    /// [`MAX_PENDING`] invitations wait already.
    Full,
    /// No request waits with that user code.
    NotFound,
    /// The verification code given is not the request's: it is ended.
    Mismatch,
    /// The approver's own device was let in today.
    FirstDay(FirstDay),
    /// A program that may act is let in only by who proved just now that it
    /// is them; nothing was done.
    NeedsProof,
    /// Another device already asks with this marker.
    Taken,
    /// The approver may not grant that role.
    NotAllowed(String),
    /// The audit log could not be written, so nothing was done.
    NotAudited(String),
    /// The private notice could not be saved, so the device was not admitted.
    NoticeUnavailable(String),
}

impl std::fmt::Display for DeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeviceError::TooMany { retry_after } => write!(
                f,
                "too many attempts in a short time: try again in {} s",
                retry_after.as_secs().max(1)
            ),
            DeviceError::Full => f.write_str(
                "too many invitations wait to be used: try again when one is used or expires",
            ),
            DeviceError::NotFound => {
                f.write_str("no device is waiting with this code: it may have expired")
            }
            DeviceError::FirstDay(day) => day.fmt(f),
            DeviceError::NeedsProof => f.write_str(
                "a program is let in as an operator only within five minutes of proving who you are (/login?why=prove), or with a token",
            ),
            DeviceError::Taken => f.write_str("another device read this code first"),
            DeviceError::Mismatch => f.write_str(
                "the verification code does not match: the request is ended and nothing was granted",
            ),
            DeviceError::NotAllowed(message)
            | DeviceError::NotAudited(message)
            | DeviceError::NoticeUnavailable(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for DeviceError {}

/// Where a request stands.
#[derive(Debug, Clone)]
enum State {
    Waiting,
    Approved(Box<Grant>),
    /// Handed to the front end, which is opening its session.
    Collecting(Box<Grant>),
    /// Approved as the first administrator, whose name it still gives.
    Founding,
    Denied,
    /// Answered with a wrong code.
    Mismatch,
    /// Approved, and taken back before it was collected.
    Undone,
}

/// Who an approved device acts as: the approver for a browser, and for a
/// program `<approver>/<name>`, its name given at the approval or made up
/// from its request.
fn program_name(approver: &str, pending: &Pending, name: Option<&str>) -> String {
    if pending.kind != SessionKind::Device {
        return approver.to_string();
    }
    // A program approving another acts for the same person.
    let approver = holder(approver);
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("{approver}/{name}"),
        None => format!(
            "{approver}/program-{}",
            &pending.id[..8.min(pending.id.len())]
        ),
    }
}

/// One request, as kept: of the device and user codes only digests.
#[derive(Debug, Clone)]
struct Pending {
    id: String,
    secret: SecretDigest,
    user_code: SecretDigest,
    /// The last four letters, for the audit log: not enough to approve.
    hint: String,
    kind: SessionKind,
    device: String,
    from: String,
    place: String,
    requested_at: u64,
    expires_at: u64,
    interval: u64,
    last_poll: Option<u64>,
    state: State,
    /// Whether its expiry was recorded.
    expiry_recorded: bool,
    name: String,
    inside: bool,
    by_server: bool,
    verification: Verification,
    /// The marker it came with, and the session that showed it.
    offered: Option<(String, String)>,
    /// Who gave the right code and is about to decide: nobody else may.
    answered_by: Option<String>,
    /// When the approvers were last told of it.
    told_at: u64,
}

impl Pending {
    fn waiting(&self, now: u64) -> bool {
        matches!(self.state, State::Waiting) && now < self.expires_at
    }

    /// Whether `by` may decide it: nobody else has given its code.
    fn free_for(&self, by: &str) -> bool {
        self.answered_by.as_deref().is_none_or(|who| who == by)
    }

    fn shown(&self) -> Waiting {
        Waiting {
            id: self.id.clone(),
            name: self.name.clone(),
            inside: self.inside,
            digits: self.verification.code.len(),
            // The device of somebody who is there: its code is typed.
            choices: self
                .verification
                .choices
                .clone()
                .filter(|_| self.offered.is_none()),
            offered_by: self.offered.as_ref().map(|(_, session)| session.clone()),
            kind: self.kind,
            device: self.device.clone(),
            from: self.from.clone(),
            requested_at: self.requested_at,
            expires_at: self.expires_at,
        }
    }

    /// Whether `answer` is its code. A program shows its user code too, and
    /// a program older than the verification code shows nothing else.
    fn answers(&self, answer: &str) -> bool {
        let digits: String = answer.chars().filter(|c| !c.is_whitespace()).collect();
        digits == self.verification.code
            || (self.kind == SessionKind::Device
                && normalize_user_code(answer)
                    .is_some_and(|code| self.user_code.matches(&code_digest(&code))))
    }

    fn describe(&self) -> String {
        let kind = match self.kind {
            SessionKind::Device => "program",
            _ => "browser",
        };
        let device: String = self.device.chars().take(60).collect();
        let from: String = self.from.chars().take(80).collect();
        let mut text = format!("device sign-in …{} ({kind}", self.hint);
        if !device.is_empty() {
            text.push_str(", ");
            text.push_str(&device);
        }
        if !from.is_empty() {
            text.push_str(", from ");
            text.push_str(&from);
        }
        text.push(')');
        text
    }
}

/// The device-login use case.
///
/// # Examples
///
/// ```
/// use paapeos_app::device_login::{Approver, Decision, DeviceLogins, DeviceRequest, Poll};
/// use paapeos_core::model::{Principal, Role};
/// use paapeos_core::session::{SecretDigest, SessionKind};
/// use paapeos_store::MemoryStore;
/// use std::sync::Arc;
///
/// # tokio::runtime::Builder::new_current_thread().enable_time().build()?.block_on(async {
/// let logins = DeviceLogins::new(Arc::new(MemoryStore::default()));
/// let secret = SecretDigest([7; 32]);
/// logins.request(DeviceRequest {
///     id: "r1".into(),
///     secret,
///     user_code: "BCDFGHJK".into(),
///     kind: SessionKind::Device,
///     device: "Command line · linux".into(),
///     from: "192.0.2.10".into(),
///     place: "192.0.2.10".into(),
///     name: String::new(),
///     inside: true,
///     setup: false,
///     by_server: false,
///     random: [9; 32],
///     marker: None,
/// }, 1_000).await.unwrap();
/// let phone = Approver {
///     session: Some("s1".into()),
///     came_of: None,
///     principal: Principal { name: "phone".into(), role: Role::Operator },
///     origin: "token:0011".into(),
///     origin_role: Role::Operator,
///     device: "Firefox · Android".into(),
///     by_person: true,
///     owner_generation: None,
///     proved: true,
/// };
/// let viewer = Decision::Approve { role: Role::Viewer, remember: false, reads: vec![] };
/// logins.decide(&phone, "bcdf-ghjk", viewer, 1_010).await.unwrap();
/// let kind = SessionKind::Device;
/// let Poll::Approved(grant) = logins.poll("r1", &secret, kind, 1_020).await.unwrap() else { panic!() };
/// assert_eq!(grant.principal.role, Role::Viewer);
/// // The front end opened its session.
/// logins.collected("r1").await;
/// assert_eq!(logins.poll("r1", &secret, kind, 1_030).await.unwrap(), Poll::Invalid, "once");
/// # });
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct DeviceLogins {
    audit: Arc<dyn AuditLog>,
    invitations: Mutex<Vec<Invitation>>,
    requests: Mutex<Vec<Pending>>,
    asks: Throttle,
    ask_limit: ActionLimit,
    lookups: Throttle,
    lookup_limit: ActionLimit,
    /// Refused admissions by actor: how many are recorded, no more.
    refusals: Throttle,
    downloads: Throttle,
    /// What "Add device" shows, by session.
    offers: std::sync::Mutex<Vec<approvals::Offer>>,
    /// When requests of each place were refused or answered wrongly.
    turned_away: std::sync::Mutex<HashMap<String, Vec<u64>>>,
}

/// How often one place may ask for the application with an invitation.
const DOWNLOAD_LIMIT: ActionLimit = ActionLimit {
    burst: 10,
    window: Duration::from_secs(60),
};

struct Invitation {
    id: String,
    secret: SecretDigest,
    expires_at: u64,
    grant: Grant,
    /// Who made it.
    by: String,
    /// Set when it is for a person: they are checked again, and told.
    person: Option<Invited>,
}

/// An invitation that was just redeemed, to give back when no session could
/// be opened for it.
pub struct Spent(Invitation);

struct Invited {
    person: InvitedPerson,
    /// The inviter's device, by its rough name.
    from: String,
}

impl Invitation {
    fn describe(&self) -> String {
        let device: String = self.grant.device.chars().take(60).collect();
        let mut text = format!(
            "invitation {}: device {device} as {}",
            self.id,
            self.grant.principal.role.slug()
        );
        if let Some(invited) = &self.person {
            text.push_str(&format!(
                " for {}, invited from {}",
                invited.person.name, invited.from
            ));
        }
        text
    }

    fn audit(&self, action: &str, outcome: AuditOutcome, now: u64) -> AuditEvent {
        event(&self.by, action, self.describe(), outcome, now)
    }
}

/// What the audit log says of who redeemed an invitation.
fn redeemed_by(by: &Redeemer) -> String {
    let kind = match by.kind {
        SessionKind::Device => "program",
        _ => "browser",
    };
    let device: String = by.device.chars().take(60).collect();
    let from: String = by.from.chars().take(80).collect();
    let mut text = format!(", redeemed by a {kind}");
    if !device.is_empty() {
        text.push_str(" (");
        text.push_str(&device);
        text.push(')');
    }
    if !from.is_empty() {
        text.push_str(" from ");
        text.push_str(&from);
    }
    text
}

impl DeviceLogins {
    /// Pre-authorise one device. Only the digest of the ticket is retained.
    /// Returns the lifetime in seconds.
    ///
    /// Without a person, the device is the operator's own, made with their
    /// own token, and its session is tied to that token (`approved_by` is
    /// its origin).
    ///
    /// With one (ADR 44), the device signs in as them: the grant's origin is
    /// their place in the roster, so it lasts while they keep that role, and
    /// not while the operator's session does. The front end asks for the
    /// operator's own proof first, as for [`DeviceLogins::admit`].
    ///
    /// # Errors
    ///
    /// Refuses delegated credentials for one's own device, anyone who is no
    /// operator, invalid roles, a full queue or an unavailable audit log.
    pub async fn invite(
        &self,
        by: &Approver,
        new: NewInvitation,
        now: u64,
    ) -> Result<u64, DeviceError> {
        let NewInvitation {
            id,
            secret,
            device,
            role,
            person,
            made,
        } = new;
        let delegated = by.session.is_some() || by.origin_role != Role::Operator;
        if person.is_none() && (delegated || by.principal.role != Role::Operator) {
            return Err(DeviceError::NotAllowed(
                "an operator's personal API token is required".into(),
            ));
        }
        if !by.principal.role.may_act() {
            return Err(DeviceError::NotAllowed(
                "only an operator invites a device for someone else".into(),
            ));
        }
        if !role.for_people() || role > by.principal.role || device.trim().is_empty() {
            return Err(DeviceError::NotAllowed(
                "choose a device name and a human role".into(),
            ));
        }
        if role.may_read() {
            FirstDay::over().map_err(DeviceError::FirstDay)?;
        }
        let approval = Approval {
            id: id.clone(),
            by: by.principal.name.clone(),
            made,
            came_of: by.came_of.clone(),
        };
        let lifetime = if person.is_some() && role == Role::Member {
            MEMBER_INVITATION_TTL
        } else {
            INVITATION_TTL
        };
        let mut invitations = self.invitations.lock().await;
        self.expire_invitations(&mut invitations, now).await?;
        if invitations.len() >= MAX_PENDING {
            return Err(DeviceError::Full);
        }
        let grant = match &person {
            None => Grant {
                principal: Principal {
                    name: by.principal.name.clone(),
                    role,
                },
                origin: by.origin.clone(),
                origin_role: by.origin_role,
                kind: SessionKind::Browser,
                device,
                approved_from: by.device.clone(),
                approved_by: Some(by.origin.clone()),
                reads: Vec::new(),
                owner_generation: None,
                remember: true,
                approval,
                unproven: !by.proved,
            },
            Some(person) => Grant {
                principal: Principal {
                    name: person.name.clone(),
                    role,
                },
                origin: paapeos_core::roster::person_origin(&person.name, person.generation),
                origin_role: role,
                kind: SessionKind::Browser,
                device,
                // Shown in the person's own list of devices: who let it in.
                approved_from: format!("{}, {}", by.principal.name, by.device),
                approved_by: ends_with(by, role),
                reads: Vec::new(),
                owner_generation: None,
                remember: true,
                approval,
                unproven: !by.proved,
            },
        };
        let invitation = Invitation {
            id,
            secret,
            expires_at: now.saturating_add(lifetime),
            grant,
            by: by.principal.name.clone(),
            person: person.map(|person| Invited {
                person,
                from: by.device.clone(),
            }),
        };
        self.record(
            invitation.audit(INVITE_ACTION, AuditOutcome::Succeeded, now),
            "invitation could not be recorded",
        )
        .await?;
        invitations.push(invitation);
        Ok(lifetime)
    }

    /// Consume once under the same lock for browser and native callers,
    /// for `by`, who is recorded with the invitation's id: what holds the
    /// session, its rough name and its address. If opening a session
    /// subsequently fails it is given back ([`unspend`](Self::unspend)).
    ///
    /// An invitation for a person is checked against `check`: it is spent,
    /// and refused, when they are gone or their role changed since; and
    /// they are told before the device is let in.
    ///
    /// # Errors
    ///
    /// Unknown, spent, expired and outdated tickets are indistinguishable
    /// ([`DeviceError::NotFound`]). A notice that cannot be saved
    /// ([`DeviceError::NoticeUnavailable`]) or a failed audit write leaves a
    /// valid ticket unspent.
    pub async fn redeem(
        &self,
        secret: &SecretDigest,
        by: &Redeemer,
        check: &Redeeming<'_>,
        now: u64,
    ) -> Result<(Grant, Spent), DeviceError> {
        let mut invitations = self.invitations.lock().await;
        self.expire_invitations(&mut invitations, now).await?;
        let index = invitations
            .iter()
            .position(|i| i.secret.matches(secret))
            .ok_or(DeviceError::NotFound)?;
        let invitation = &invitations[index];
        let who = &invitation.grant.principal.name;
        if let Some(invited) = &invitation.person {
            let standing = (check.standing)(who);
            if standing != Some((invitation.grant.origin_role, invited.person.generation)) {
                self.record(
                    event(
                        who,
                        ENROL_ACTION,
                        format!("{}{}", invitation.describe(), redeemed_by(by)),
                        AuditOutcome::Failed(
                            "the person was changed or removed since the invitation".into(),
                        ),
                        now,
                    ),
                    "ticket redemption could not be recorded",
                )
                .await?;
                invitations.swap_remove(index);
                return Err(DeviceError::NotFound);
            }
            self.tell(invitation, invited, by, check.notice, now)
                .await?;
        }
        self.record(
            event(
                who,
                ENROL_ACTION,
                format!("{}{}", invitation.describe(), redeemed_by(by)),
                AuditOutcome::Succeeded,
                now,
            ),
            "ticket redemption could not be recorded",
        )
        .await?;
        let invitation = invitations.swap_remove(index);
        let mut grant = invitation.grant.clone();
        grant.kind = by.kind;
        // Their own list names the device that redeemed it.
        if invitation.person.is_some() && !by.device.is_empty() {
            grant.device = by.device.chars().take(60).collect();
        }
        Ok((grant, Spent(invitation)))
    }

    /// Gives back an invitation that opened no session: whoever holds its
    /// ticket may try again while it lasts.
    pub async fn unspend(&self, spent: Spent) {
        self.invitations.lock().await.push(spent.0);
    }

    /// Whether `secret` is of an invitation [`DeviceLogins::redeem`] would
    /// take at `now`: known, unspent, not expired, and for a person whose
    /// `standing` (role and generation) is still the one invited. Nothing is
    /// written, spent or recorded.
    pub async fn invited(
        &self,
        secret: &SecretDigest,
        standing: &(dyn Fn(&str) -> Option<(Role, u64)> + Send + Sync),
        now: u64,
    ) -> bool {
        let invitations = self.invitations.lock().await;
        invitations
            .iter()
            .find(|invitation| invitation.secret.matches(secret))
            .is_some_and(|invitation| {
                let grant = &invitation.grant;
                now < invitation.expires_at
                    && invitation.person.as_ref().is_none_or(|invited| {
                        standing(&grant.principal.name)
                            == Some((grant.origin_role, invited.person.generation))
                    })
            })
    }

    /// Whether `place` may ask once more for the application with an
    /// invitation: ten times a minute, whatever it shows.
    pub fn may_ask_for_application(&self, place: &str) -> bool {
        self.downloads.admit(place, DOWNLOAD_LIMIT, Instant::now()) == Admission::Allowed
    }

    /// Saves the private notice of a person's invitation being redeemed.
    async fn tell(
        &self,
        invitation: &Invitation,
        invited: &Invited,
        by: &Redeemer,
        notice: Option<&AdmissionNotice<'_>>,
        now: u64,
    ) -> Result<(), DeviceError> {
        let unsaved = |error: &str| {
            DeviceError::NoticeUnavailable(format!(
                "the person could not be told of the admission, so nothing was done: {error}"
            ))
        };
        let notice = notice.ok_or_else(|| unsaved("there is no notification centre"))?;
        let device = by.device.clone();
        let text = notice
            .text
            .replace("{by}", &invitation.by)
            .replace("{device}", &device)
            .replace("{from}", &by.from)
            .replace("{when}", &time::rfc3339(now));
        notice
            .notifier
            .device_admitted(
                &invited.person.name,
                invited.person.identity_generation,
                paapeos_core::events::EventKind::DeviceAdmitted {
                    subject: notice.subject.clone(),
                    text,
                    by: invitation.by.clone(),
                    device,
                    from: by.from.clone(),
                    approval: Some(invitation.grant.approval.id.clone()),
                    person: None,
                },
                now,
            )
            .await
            .map_err(|error| unsaved(&error.to_string()))?;
        Ok(())
    }

    /// Whether a proof of `viewer`'s own may be looked at now. Past the
    /// limit none is, the right one neither: an answer to it would tell a
    /// guess from the token. Nothing is counted while there is room.
    ///
    /// # Errors
    ///
    /// [`DeviceError::TooMany`] until the window of
    /// [`count_failed_proof`](Self::count_failed_proof) ends.
    pub async fn may_prove(&self, viewer: &Principal, now: u64) -> Result<(), DeviceError> {
        let limit = self.lookup_limit;
        if self.lookups.over(&viewer.name, limit, Instant::now()) {
            // Refused, and recorded the first time.
            return self.admit_lookup(viewer, now).await;
        }
        Ok(())
    }

    /// Counts a failed proof of `viewer`'s own token like a looked-up code,
    /// so it cannot be guessed.
    ///
    /// # Errors
    ///
    /// [`DeviceError::TooMany`] past the lookups allowed.
    pub async fn count_failed_proof(
        &self,
        viewer: &Principal,
        now: u64,
    ) -> Result<(), DeviceError> {
        self.admit_lookup(viewer, now).await
    }

    async fn expire_invitations(
        &self,
        invitations: &mut Vec<Invitation>,
        now: u64,
    ) -> Result<(), DeviceError> {
        while let Some(index) = invitations.iter().position(|i| now >= i.expires_at) {
            self.record(
                invitations[index].audit(
                    EXPIRE_ACTION,
                    AuditOutcome::Failed("invitation expired".into()),
                    now,
                ),
                "invitation expiry could not be recorded",
            )
            .await?;
            invitations.swap_remove(index);
        }
        Ok(())
    }

    /// Requests recorded in `audit`. Each place may ask 5 times a minute,
    /// and each person look up 10 codes a minute.
    pub fn new(audit: Arc<dyn AuditLog>) -> DeviceLogins {
        DeviceLogins {
            audit,
            requests: Mutex::new(Vec::new()),
            invitations: Mutex::new(Vec::new()),
            asks: Throttle::default(),
            ask_limit: ActionLimit {
                burst: 5,
                window: Duration::from_secs(60),
            },
            lookups: Throttle::default(),
            lookup_limit: ActionLimit {
                burst: 10,
                window: Duration::from_secs(60),
            },
            refusals: Throttle::default(),
            downloads: Throttle::default(),
            offers: std::sync::Mutex::default(),
            turned_away: std::sync::Mutex::default(),
        }
    }

    /// How often one place may ask, and one person look up a code.
    #[must_use]
    pub fn with_limits(mut self, asks: ActionLimit, lookups: ActionLimit) -> DeviceLogins {
        self.ask_limit = asks;
        self.lookup_limit = lookups;
        self
    }

    /// Records a device asking to sign in at `now` (unix seconds).
    ///
    /// # Errors
    ///
    /// [`DeviceError::TooMany`] beyond the limit of requests from one place
    /// (the first one over is recorded); [`DeviceError::NotAudited`] when the
    /// request cannot be recorded, in which case it is dropped.
    pub async fn request(&self, new: DeviceRequest, now: u64) -> Result<Ticket, DeviceError> {
        let place = if new.place.is_empty() {
            "unknown place".to_string()
        } else {
            new.place.chars().take(80).collect()
        };
        if let Some(retry_after) = self.held_back(&place, now) {
            return Err(DeviceError::TooMany { retry_after });
        }
        match self.asks.admit(&place, self.ask_limit, Instant::now()) {
            Admission::Allowed => {}
            Admission::FirstOver(retry_after) => {
                let refused = event(
                    ANONYMOUS,
                    REQUEST_ACTION,
                    format!("device sign-in from {place}"),
                    AuditOutcome::Refused(format!(
                        "more than {} requests in {} s from one place: further ones in this window are refused without being recorded",
                        self.ask_limit.burst,
                        self.ask_limit.window.as_secs()
                    )),
                    now,
                );
                self.record(refused, "the refusal could not be recorded")
                    .await?;
                return Err(DeviceError::TooMany { retry_after });
            }
            Admission::Over(retry_after) => return Err(DeviceError::TooMany { retry_after }),
        }
        let mut requests = self.requests.lock().await;
        self.expire(&mut requests, now).await;
        while let Some(index) = one_too_many(&requests, &place, new.setup, now) {
            let replaced = event(
                ANONYMOUS,
                EXPIRE_ACTION,
                requests[index].describe(),
                AuditOutcome::Failed("replaced by a newer request".into()),
                now,
            );
            self.record(replaced, "the request could not be recorded")
                .await?;
            requests.remove(index);
        }
        let hint = new.user_code.chars().skip(4).collect();
        let offered = match &new.marker {
            None => None,
            Some(marker) => {
                let session = self.offered(marker, now).ok_or(DeviceError::NotFound)?;
                if requests.iter().any(|pending| {
                    now < pending.expires_at
                        && pending.offered.as_ref().is_some_and(|(m, _)| m == marker)
                }) {
                    self.contest(marker);
                    return Err(DeviceError::Taken);
                }
                Some((marker.clone(), session))
            }
        };
        let taken: Vec<&Verification> = requests
            .iter()
            .filter(|pending| pending.waiting(now))
            .map(|pending| &pending.verification)
            .collect();
        let mut verification = Verification::new(&new.random, new.inside, &taken);
        if !offers(&new) {
            verification.choices = None;
        }
        let pending = Pending {
            id: new.id,
            secret: new.secret,
            user_code: code_digest(&new.user_code),
            hint,
            kind: new.kind,
            device: new.device,
            from: new.from,
            place,
            requested_at: now,
            expires_at: now.saturating_add(REQUEST_TTL),
            interval: INTERVAL,
            last_poll: None,
            state: State::Waiting,
            expiry_recorded: false,
            name: new.name,
            inside: new.inside,
            by_server: new.by_server,
            verification,
            offered,
            answered_by: None,
            told_at: now,
        };
        let asked = event(
            ANONYMOUS,
            REQUEST_ACTION,
            pending.describe(),
            AuditOutcome::Requested,
            now,
        );
        self.record(
            asked,
            "the request could not be recorded, so it was dropped",
        )
        .await?;
        let ticket = Ticket {
            verification: pending.verification.code.clone(),
            expires_at: pending.expires_at,
            interval: pending.interval,
        };
        requests.push(pending);
        Ok(ticket)
    }

    /// The request waiting with the user code `code`, for `viewer` to
    /// decide on; `None` when no request waits with it.
    ///
    /// # Errors
    ///
    /// [`DeviceError::NotAllowed`] when `viewer` is not a person (a
    /// machine of the pool); [`DeviceError::TooMany`] beyond 10 lookups a
    /// minute by one person (the first one over is recorded), and
    /// [`DeviceError::NotAudited`] when that refusal cannot be recorded.
    pub async fn lookup(
        &self,
        viewer: &Principal,
        code: &str,
        now: u64,
    ) -> Result<Option<Waiting>, DeviceError> {
        if !viewer.role.for_people() {
            return Err(DeviceError::NotAllowed(format!(
                "a {} may not approve a device",
                viewer.role.slug()
            )));
        }
        self.admit_lookup(viewer, now).await?;
        Ok(self.found_again(code, now).await)
    }

    /// The request waiting with `code`, uncounted: for the front end to draw
    /// the approval again after a refusal, whose attempt was counted already.
    /// Never for a code nobody looked up: [`DeviceLogins::lookup`] is.
    pub async fn found_again(&self, code: &str, now: u64) -> Option<Waiting> {
        let mut requests = self.requests.lock().await;
        self.expire(&mut requests, now).await;
        find(&requests, code, now).map(|index| requests[index].shown())
    }

    /// Every request that waits and nobody is deciding, the newest first.
    /// The front end shows an approver only those they may answer.
    pub async fn waiting_now(&self, now: u64) -> Vec<Waiting> {
        self.waiting_that(now, |pending| pending.answered_by.is_none())
            .await
    }

    /// The same for the server's own command, with what it answered and did
    /// not finish, such as when nobody said whose the device is: it may be
    /// run again.
    pub async fn waiting_locally(&self, now: u64) -> Vec<Waiting> {
        self.waiting_that(now, |pending| pending.free_for(BY_COMMAND))
            .await
    }

    async fn waiting_that(&self, now: u64, may: impl Fn(&Pending) -> bool) -> Vec<Waiting> {
        let mut requests = self.requests.lock().await;
        self.expire(&mut requests, now).await;
        requests
            .iter()
            .rev()
            .filter(|pending| pending.waiting(now) && may(pending))
            .map(Pending::shown)
            .collect()
    }

    /// Takes `by`'s one answer to the request `reference` names, before it is
    /// approved with `role` for `whom`. The right code keeps the request for
    /// `by` to decide ([`DeviceLogins::decide_named`],
    /// [`DeviceLogins::admit`]) or give back ([`DeviceLogins::undecided`]).
    /// A wrong one, or a choice where [`may_choose`] asks for a typed code,
    /// ends the request and makes its place wait.
    ///
    /// # Errors
    ///
    /// [`DeviceError::Mismatch`] for a wrong answer;
    /// [`DeviceError::NotAllowed`] when `by` may not grant this, which leaves
    /// the request as it was; otherwise as [`DeviceLogins::decide`].
    pub async fn answer(
        &self,
        by: &Approver,
        reference: &str,
        answer: &Answer,
        role: Role,
        whom: Whom,
        now: u64,
    ) -> Result<(), DeviceError> {
        let who = &by.principal;
        if !who.role.for_people() || !role.for_people() || role > who.role {
            return Err(DeviceError::NotAllowed(format!(
                "a {} may grant at most the role {}",
                who.role.slug(),
                who.role.slug()
            )));
        }
        if whom != Whom::Approver && !who.role.may_act() {
            return Err(DeviceError::NotAllowed(
                "only an operator lets a device in for someone else".to_string(),
            ));
        }
        if role.may_read() {
            FirstDay::over().map_err(DeviceError::FirstDay)?;
        }
        self.admit_lookup(who, now).await?;
        let mut requests = self.requests.lock().await;
        self.expire(&mut requests, now).await;
        let index = find(&requests, reference, now).ok_or(DeviceError::NotFound)?;
        let pending = &mut requests[index];
        if pending.answered_by.is_some() {
            return Err(DeviceError::NotFound);
        }
        // Before the answer is looked at: it is still good after the proof.
        proved_enough(by, pending.kind, role)?;
        let right = match answer {
            Answer::Chosen(code) => {
                pending.offered.is_none()
                    && may_choose(pending.verification.choices.is_some(), role, whom)
                    && pending.answers(code)
            }
            Answer::Typed(code) => pending.answers(code),
        };
        if right {
            pending.answered_by = Some(who.name.clone());
            return Ok(());
        }
        self.mismatch(pending, &who.name, APPROVE_ACTION, now).await;
        Err(DeviceError::Mismatch)
    }

    /// Ends `pending`, answered with another code. It ends even when that
    /// cannot be recorded.
    async fn mismatch(&self, pending: &mut Pending, by: &str, action: &str, now: u64) {
        pending.state = State::Mismatch;
        self.turn_away(&pending.place, now);
        let refused = AuditOutcome::Refused("the verification code does not match".into());
        let _ = self
            .audit
            .record(event(by, action, pending.describe(), refused, now))
            .await;
    }

    /// Lets others answer the request `reference` names again: `by` gave the
    /// right code and what followed could not be done.
    pub async fn undecided(&self, by: &str, reference: &str, now: u64) {
        let mut requests = self.requests.lock().await;
        if let Some(index) = find(&requests, reference, now) {
            let pending = &mut requests[index];
            if pending.answered_by.as_deref() == Some(by) {
                pending.answered_by = None;
            }
        }
    }

    /// Takes the one answer typed at the server's own command to the requests
    /// it listed, or to every one that waits. The right code of one keeps it
    /// for [`DeviceLogins::admit_locally`]; any other ends all of them.
    ///
    /// # Errors
    ///
    /// [`DeviceError::NotFound`] when none of them waits any more, and
    /// [`DeviceError::Mismatch`].
    pub async fn answer_locally(
        &self,
        listed: Option<&[String]>,
        answer: &str,
        now: u64,
    ) -> Result<Waiting, DeviceError> {
        let mut requests = self.requests.lock().await;
        self.expire(&mut requests, now).await;
        let asked: Vec<usize> = requests
            .iter()
            .enumerate()
            .filter(|(_, pending)| {
                pending.waiting(now)
                    && pending.free_for(BY_COMMAND)
                    && listed.is_none_or(|ids| ids.contains(&pending.id))
            })
            .map(|(index, _)| index)
            .collect();
        if asked.is_empty() {
            return Err(DeviceError::NotFound);
        }
        if let Some(index) = asked
            .iter()
            .copied()
            .find(|index| requests[*index].answers(answer))
        {
            requests[index].answered_by = Some(BY_COMMAND.to_string());
            return Ok(requests[index].shown());
        }
        for index in asked {
            self.mismatch(&mut requests[index], SERVER, APPROVE_LOCAL_ACTION, now)
                .await;
        }
        Err(DeviceError::Mismatch)
    }

    /// Lets in the request `id`, answered with the server's own command: for
    /// a person of the roster, of the access generation `generation`, with
    /// their own role, or, with `None`, as the first administrator, who gives
    /// their name next. Returns what was let in.
    ///
    /// # Errors
    ///
    /// [`DeviceError::NotFound`] when the command did not answer it, or it
    /// expired; [`DeviceError::NotAudited`], and nothing is done then.
    pub async fn admit_locally(
        &self,
        id: &str,
        person: Option<(&Principal, u64)>,
        now: u64,
    ) -> Result<Admitted, DeviceError> {
        let mut requests = self.requests.lock().await;
        self.expire(&mut requests, now).await;
        let index = find(&requests, id, now)
            .filter(|index| requests[*index].answered_by.as_deref() == Some(BY_COMMAND))
            .ok_or(DeviceError::NotFound)?;
        let pending = &mut requests[index];
        if person.is_none() && pending.kind != SessionKind::Browser {
            // It has no page to give a name on.
            pending.answered_by = None;
            return Err(DeviceError::NotAllowed(
                "a program does not become the first administrator: open the server in a browser"
                    .to_string(),
            ));
        }
        let described = pending.describe();
        let device = pending.device.clone();
        let from = pending.from.clone();
        let (target, state, name) = match person {
            Some((person, generation)) => (
                format!("{described} for {} as {}", person.name, person.role.slug()),
                State::Approved(Box::new(local_grant(pending, person, generation))),
                person.name.clone(),
            ),
            None => (
                format!("{described} as the first administrator"),
                State::Founding,
                String::new(),
            ),
        };
        self.record(
            event(
                SERVER,
                APPROVE_LOCAL_ACTION,
                target,
                AuditOutcome::Succeeded,
                now,
            ),
            "the approval could not be recorded, so nothing was done",
        )
        .await?;
        if matches!(state, State::Founding) {
            // Time to type a name.
            pending.expires_at = pending.expires_at.max(now.saturating_add(REQUEST_TTL));
        }
        pending.state = state;
        Ok(Admitted {
            person: name,
            by: SERVER.to_string(),
            device,
            from,
            approval: pending.id.clone(),
        })
    }

    /// Whether the request `id` of a device presenting `presented` was
    /// approved as the first administrator and waits for their name.
    pub async fn founding(&self, id: &str, presented: &SecretDigest, now: u64) -> bool {
        self.requests.lock().await.iter().any(|pending| {
            pending.id == id
                && pending.secret.matches(presented)
                && now < pending.expires_at
                && matches!(pending.state, State::Founding)
        })
    }

    /// The first administrator was made, as `person` of the access
    /// generation `generation`: the device `id` collects their session at its
    /// next poll.
    ///
    /// # Errors
    ///
    /// [`DeviceError::NotFound`] unless the device waits for that.
    pub async fn founded(
        &self,
        id: &str,
        presented: &SecretDigest,
        person: &Principal,
        generation: u64,
        now: u64,
    ) -> Result<(), DeviceError> {
        let mut requests = self.requests.lock().await;
        let pending = requests
            .iter_mut()
            .find(|pending| {
                pending.id == id
                    && pending.secret.matches(presented)
                    && now < pending.expires_at
                    && matches!(pending.state, State::Founding)
            })
            .ok_or(DeviceError::NotFound)?;
        pending.state = State::Approved(Box::new(local_grant(pending, person, generation)));
        Ok(())
    }

    /// How the request `id` of a device presenting the secret whose digest is
    /// `presented` stands, for its own page. Not a poll: nothing is counted
    /// or told only once.
    pub async fn asking(&self, id: &str, presented: &SecretDigest, now: u64) -> Option<Asking> {
        let requests = self.requests.lock().await;
        requests
            .iter()
            .find(|pending| {
                pending.id == id && pending.secret.matches(presented) && now < pending.expires_at
            })
            .map(|pending| Asking {
                verification: pending.verification.code.clone(),
                // Whose it is was not typed there, and is not told.
                name: match pending.offered {
                    Some(_) => String::new(),
                    None => pending.name.clone(),
                },
                inside: pending.inside,
                by_server: pending.by_server,
                requested_at: pending.requested_at,
                expires_at: pending.expires_at,
                quiet: now.saturating_sub(pending.told_at) >= QUIET_AFTER,
                undecided: matches!(pending.state, State::Waiting),
            })
    }

    /// The name typed for the request `id` of a device presenting the secret
    /// whose digest is `presented`, and whether it asked for the server's own
    /// command. Also once it expired, until it is forgotten: its page then
    /// asks again without the name typed twice.
    pub async fn asked_as(&self, id: &str, presented: &SecretDigest) -> Option<(String, bool)> {
        let requests = self.requests.lock().await;
        requests
            .iter()
            .find(|pending| pending.id == id && pending.secret.matches(presented))
            .map(|pending| {
                // Whose it is was not typed there, and is not told.
                let name = match pending.offered {
                    Some(_) => String::new(),
                    None => pending.name.clone(),
                };
                (name, pending.by_server)
            })
    }

    /// Whether the approvers may be told again now of the request `id`, whose
    /// device presents `presented`: at most once in [`QUIET_AFTER`] seconds.
    /// Its code stays.
    pub async fn tell_again(
        &self,
        id: &str,
        presented: &SecretDigest,
        now: u64,
    ) -> Option<Waiting> {
        let mut requests = self.requests.lock().await;
        let pending = requests.iter_mut().find(|pending| {
            pending.id == id
                && pending.secret.matches(presented)
                && pending.waiting(now)
                && now.saturating_sub(pending.told_at) >= QUIET_AFTER
        })?;
        pending.told_at = now;
        Some(pending.shown())
    }

    /// Notes that a request of `place` was turned away at `now`.
    fn turn_away(&self, place: &str, now: u64) {
        let mut places = self
            .turned_away
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        places.retain(|_, times| {
            times.retain(|at| now.saturating_sub(*at) < WAIT_AFTER_REFUSALS + REFUSALS_WITHIN);
            !times.is_empty()
        });
        places.entry(place.to_string()).or_default().push(now);
    }

    /// How long `place` still waits before it may ask again, after it was
    /// turned away: a minute, or an hour after three times in ten minutes.
    fn held_back(&self, place: &str, now: u64) -> Option<Duration> {
        let places = self
            .turned_away
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let times = places.get(place)?;
        let until = times
            .iter()
            .enumerate()
            .map(|(index, at)| {
                let often = (index + 1)
                    .checked_sub(REFUSALS)
                    .is_some_and(|first| at.saturating_sub(times[first]) <= REFUSALS_WITHIN);
                at + if often {
                    WAIT_AFTER_REFUSALS
                } else {
                    WAIT_AFTER_REFUSAL
                }
            })
            .max()?;
        (now < until).then(|| Duration::from_secs(until - now))
    }

    /// Approves or denies the request waiting with the user code `code`,
    /// for `by`, and records it. An approval grants at most `by`'s role.
    ///
    /// # Errors
    ///
    /// [`DeviceError::TooMany`] as [`DeviceLogins::lookup`];
    /// [`DeviceError::NotFound`] when no request waits with the code;
    /// [`DeviceError::NotAllowed`] when `by` is not a person (a machine of
    /// the pool), or for a role above `by`'s or one no person may hold (a
    /// machine's, or one this build does not know); [`DeviceError::NotAudited`] when the decision
    /// cannot be recorded, in which case nothing changes.
    ///
    /// Asking the approver to prove again who they are before granting a
    /// high role is the front end's business.
    pub async fn decide(
        &self,
        by: &Approver,
        code: &str,
        decision: Decision,
        now: u64,
    ) -> Result<(), DeviceError> {
        let decided = self.decide_named(by, code, decision, None, now).await;
        decided.map(|_| ())
    }

    /// As [`DeviceLogins::decide`], giving an approved program `name`: it
    /// then acts as `<approver>/<name>`, an actor of its own, so two
    /// programs approved by the same person are told apart in the audit
    /// log (ADR 22). Without a name, a program is called
    /// `<approver>/program-<8 hexadecimal digits of its request>`. A browser
    /// is the approver themselves and takes no name. Returns what was let in;
    /// `None` for a denial.
    ///
    /// # Errors
    ///
    /// As [`DeviceLogins::decide`], and [`DeviceError::NotAllowed`] for a
    /// name that is not valid
    /// ([`paapeos_core::credentials::valid_name`]).
    pub async fn decide_named(
        &self,
        by: &Approver,
        code: &str,
        decision: Decision,
        name: Option<&str>,
        now: u64,
    ) -> Result<Option<Admitted>, DeviceError> {
        if !by.principal.role.for_people() {
            return Err(DeviceError::NotAllowed(format!(
                "a {} may not approve or deny a device",
                by.principal.role.slug()
            )));
        }
        self.admit_decision(&by.principal, code, now).await?;
        if let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) {
            if !paapeos_core::credentials::valid_name(name) {
                return Err(DeviceError::NotAllowed(format!(
                    "\"{name}\" is not a valid name for a program: 1 to 64 letters, digits, - _ ."
                )));
            }
        }
        let mut reads = Vec::new();
        if let Decision::Approve {
            role, reads: asked, ..
        } = &decision
        {
            if !role.for_people() || *role > by.principal.role {
                return Err(DeviceError::NotAllowed(format!(
                    "a {} may grant at most the role {}",
                    by.principal.role.slug(),
                    by.principal.role.slug()
                )));
            }
            reads = granted_reads(asked, by.by_person)
                .map_err(|error| DeviceError::NotAllowed(error.to_string()))?;
        }
        let mut requests = self.requests.lock().await;
        self.expire(&mut requests, now).await;
        let index = find(&requests, code, now)
            .filter(|index| requests[*index].free_for(&by.principal.name))
            .or_else(|| match decision {
                // An approval nobody collected yet is taken back by whoever
                // gave it.
                Decision::Deny => approved_by(&requests, code, by, now),
                Decision::Approve { .. } => None,
            })
            .ok_or(DeviceError::NotFound)?;
        let pending = &mut requests[index];
        if !reads.is_empty() && pending.kind != SessionKind::Device {
            return Err(DeviceError::NotAllowed(
                "only a program is granted what to read: a browser signs in as yourself"
                    .to_string(),
            ));
        }
        if let Decision::Approve { role, .. } = &decision {
            proved_enough(by, pending.kind, *role)?;
        }
        let (action, target, state) = match decision {
            Decision::Approve { role, remember, .. } => (
                APPROVE_ACTION,
                format!(
                    "{} as {}{}{}",
                    pending.describe(),
                    role.slug(),
                    if remember && pending.kind == SessionKind::Browser {
                        ", remembered"
                    } else {
                        ""
                    },
                    reading(holder(&by.principal.name), &reads)
                ),
                State::Approved(Box::new(Grant {
                    principal: Principal {
                        name: program_name(&by.principal.name, pending, name),
                        role,
                    },
                    origin: by.origin.clone(),
                    origin_role: by.origin_role,
                    kind: pending.kind,
                    device: pending.device.clone(),
                    approved_from: by.device.clone(),
                    approved_by: by.session.clone().or_else(|| Some(by.origin.clone())),
                    owner_generation: by.owner_generation.filter(|_| !reads.is_empty()),
                    reads,
                    remember,
                    approval: Approval {
                        id: pending.id.clone(),
                        by: by.principal.name.clone(),
                        made: false,
                        came_of: by.came_of.clone(),
                    },
                    unproven: !by.proved,
                })),
            ),
            Decision::Deny => (DENY_ACTION, pending.describe(), State::Denied),
        };
        let decided = event(
            &by.principal.name,
            action,
            target,
            AuditOutcome::Succeeded,
            now,
        );
        self.record(
            decided,
            "the decision could not be recorded, so nothing was done",
        )
        .await?;
        if matches!((&pending.state, &state), (State::Waiting, State::Denied)) {
            self.turn_away(&pending.place, now);
        }
        let admitted = match &state {
            State::Approved(grant) => Some(Admitted {
                person: grant.principal.name.clone(),
                by: by.principal.name.clone(),
                device: pending.device.clone(),
                from: by.device.clone(),
                approval: pending.id.clone(),
            }),
            _ => None,
        };
        pending.state = state;
        Ok(admitted)
    }

    /// Lets in the device waiting with `code` for `person`, of the roster's
    /// `generation`, with the person's role, for `by`, an operator (ADR 44).
    /// The grant's origin is the person's place in the roster
    /// ([`paapeos_core::roster::person_origin`]), not `by`'s credential:
    /// the device lasts while the person is in the roster with that role,
    /// and not while `by`'s session does (a device let in for someone else
    /// does not fall when its approver signs out). A program let in this
    /// way acts as the person themselves. Whoever lets it in holds it and,
    /// for a moment, acts as the person: the front end asks for `by`'s own
    /// proof first, and the person is told ([`Admitted`]).
    ///
    /// [`DeviceLogins::invite`] with a person does the same for a device
    /// that does not ask first: the person, the role and the origin are the
    /// same; only how the device is found differs.
    ///
    /// # Errors
    ///
    /// [`DeviceError::NotAllowed`] when `by` is no operator or `person`'s
    /// role is above `by`'s or not a person's; [`DeviceError::NotFound`] for
    /// no such request; [`DeviceError::TooMany`] past the lookups allowed;
    /// [`DeviceError::NoticeUnavailable`] when the private notice cannot be
    /// saved; [`DeviceError::NotAudited`] when the audit record cannot be
    /// written. Neither failure lets the device collect a grant. A notice
    /// already saved before an audit failure remains in the centre.
    pub async fn admit(
        &self,
        by: &Approver,
        code: &str,
        admission: DeviceAdmission<'_>,
        now: u64,
    ) -> Result<Admitted, DeviceError> {
        let DeviceAdmission {
            person,
            generation,
            identity_generation,
            standing,
            remember,
            made,
            notice,
        } = admission;
        if !by.principal.role.may_act() {
            return Err(DeviceError::NotAllowed(
                "only an operator lets a device in for someone else".to_string(),
            ));
        }
        if !person.role.for_people() || person.role > by.principal.role {
            return Err(DeviceError::NotAllowed(format!(
                "a {} may let in a device for a role up to {}",
                by.principal.role.slug(),
                by.principal.role.slug()
            )));
        }
        self.admit_decision(&by.principal, code, now).await?;
        let mut requests = self.requests.lock().await;
        self.expire(&mut requests, now).await;
        let index = find(&requests, code, now)
            .filter(|index| requests[*index].free_for(&by.principal.name))
            .ok_or(DeviceError::NotFound)?;
        let pending = &mut requests[index];
        proved_enough(by, pending.kind, person.role)?;
        let remember = remember && pending.kind == SessionKind::Browser;
        let described = pending.describe();
        let device = pending.device.clone();
        let from = pending.from.clone();
        let target = format!(
            "{described} for {} as {}{}, from {}",
            person.name,
            person.role.slug(),
            if remember { ", remembered" } else { "" },
            by.device
        );
        let state = State::Approved(Box::new(Grant {
            principal: person.clone(),
            origin: paapeos_core::roster::person_origin(&person.name, generation),
            origin_role: standing,
            kind: pending.kind,
            device: pending.device.clone(),
            // Shown in the person's own list of devices: who let it in.
            approved_from: format!("{}, {}", by.principal.name, by.device),
            approved_by: ends_with(by, person.role),
            // Nobody grants what is another person's.
            reads: Vec::new(),
            owner_generation: None,
            remember,
            approval: Approval {
                id: pending.id.clone(),
                by: by.principal.name.clone(),
                made,
                came_of: by.came_of.clone(),
            },
            unproven: !by.proved,
        }));
        let admitted = Admitted {
            person: person.name.clone(),
            by: by.principal.name.clone(),
            device: device.clone(),
            from: by.device.clone(),
            approval: pending.id.clone(),
        };
        let text = notice
            .text
            .replace("{by}", &admitted.by)
            .replace("{device}", &admitted.device)
            .replace("{from}", &from)
            .replace("{when}", &time::rfc3339(now));
        notice
            .notifier
            .device_admitted(
                &admitted.person,
                identity_generation,
                paapeos_core::events::EventKind::DeviceAdmitted {
                    subject: notice.subject.clone(),
                    text,
                    by: admitted.by.clone(),
                    device: admitted.device.clone(),
                    from,
                    approval: Some(admitted.approval.clone()),
                    person: None,
                },
                now,
            )
            .await
            .map_err(|error| {
                DeviceError::NoticeUnavailable(format!(
                    "the person could not be told of the admission, so nothing was done: {error}"
                ))
            })?;
        let decided = event(
            &by.principal.name,
            ADMIT_ACTION,
            target,
            AuditOutcome::Succeeded,
            now,
        );
        self.record(
            decided,
            "the invitation could not be recorded, so nothing was done",
        )
        .await?;
        pending.state = state;
        Ok(admitted)
    }

    /// What the request `id` holds for a device presenting the secret
    /// whose digest is `presented`, at `now`. An approval is handed to one
    /// poll at a time, and kept until the front end reports it
    /// [`DeviceLogins::collected`] or gives it back
    /// ([`DeviceLogins::give_back`]); a denial or an expiry is told once,
    /// and the request is then forgotten. A request made for another
    /// `kind` of holder (a browser's, asked through the API) reads as
    /// [`Poll::Invalid`] and is left alone.
    ///
    /// # Errors
    ///
    /// [`DeviceError::NotAudited`] when an expiry cannot be recorded (the
    /// device is told all the same).
    pub async fn poll(
        &self,
        id: &str,
        presented: &SecretDigest,
        kind: SessionKind,
        now: u64,
    ) -> Result<Poll, DeviceError> {
        let mut requests = self.requests.lock().await;
        self.expire(&mut requests, now).await;
        let Some(index) = requests.iter().position(|pending| {
            pending.id == id && pending.secret.matches(presented) && pending.kind == kind
        }) else {
            return Ok(Poll::Invalid);
        };
        let pending = &mut requests[index];
        if now >= pending.expires_at {
            requests.remove(index);
            return Ok(Poll::Expired);
        }
        let too_soon = pending
            .last_poll
            .is_some_and(|last| now.saturating_sub(last) < pending.interval);
        pending.last_poll = Some(now);
        let decided = match pending.state {
            State::Waiting if too_soon => {
                pending.interval = pending.interval.saturating_add(SLOW_DOWN);
                return Ok(Poll::SlowDown {
                    interval: pending.interval,
                    expires_at: pending.expires_at,
                });
            }
            State::Waiting | State::Collecting(_) => {
                return Ok(Poll::Pending {
                    expires_at: pending.expires_at,
                })
            }
            State::Approved(ref grant) => {
                let grant = grant.clone();
                pending.state = State::Collecting(grant.clone());
                return Ok(Poll::Approved(grant));
            }
            State::Founding => {
                return Ok(Poll::Founding {
                    expires_at: pending.expires_at,
                })
            }
            State::Denied | State::Mismatch | State::Undone => requests.remove(index),
        };
        Ok(match decided.state {
            State::Denied => Poll::Denied,
            State::Mismatch => Poll::Mismatch,
            State::Undone => Poll::Undone,
            State::Founding | State::Waiting | State::Approved(_) | State::Collecting(_) => {
                Poll::Invalid
            }
        })
    }

    /// Forgets the request `id` once the session its grant was handed out
    /// for is open: the grant opens no other session.
    pub async fn collected(&self, id: &str) {
        let mut requests = self.requests.lock().await;
        requests
            .retain(|pending| !(pending.id == id && matches!(pending.state, State::Collecting(_))));
    }

    /// Gives back the grant of the request `id`, handed out but whose
    /// session could not be opened, so the device collects it at its next
    /// poll. Returns what to tell the device meanwhile: to slow down, or
    /// that the request expired.
    pub async fn give_back(&self, id: &str, now: u64) -> Poll {
        let mut requests = self.requests.lock().await;
        let Some(pending) = requests.iter_mut().find(|pending| pending.id == id) else {
            return Poll::Invalid;
        };
        let State::Collecting(grant) = &pending.state else {
            return Poll::Invalid;
        };
        pending.state = State::Approved(grant.clone());
        if now >= pending.expires_at {
            return Poll::Expired;
        }
        Poll::SlowDown {
            interval: pending.interval,
            expires_at: pending.expires_at,
        }
    }

    /// Whether the request `id` of a device presenting the secret whose
    /// digest is `presented` still waits at `now`: a browser that asks again
    /// is shown the code it already has. Not a poll: nothing is counted.
    pub async fn still_waiting(&self, id: &str, presented: &SecretDigest, now: u64) -> bool {
        let requests = self.requests.lock().await;
        requests.iter().any(|pending| {
            pending.id == id && pending.secret.matches(presented) && pending.waiting(now)
        })
    }

    /// Forgets the request `id`, given up by the device that made it, which
    /// presents the secret whose digest is `presented`.
    ///
    /// # Errors
    ///
    /// [`DeviceError::NotAudited`] when that cannot be recorded; the request
    /// then waits until it expires.
    pub async fn withdraw(
        &self,
        id: &str,
        presented: &SecretDigest,
        now: u64,
    ) -> Result<(), DeviceError> {
        let mut requests = self.requests.lock().await;
        let Some(index) = requests
            .iter()
            .position(|pending| pending.id == id && pending.secret.matches(presented))
        else {
            return Ok(());
        };
        let given_up = event(
            ANONYMOUS,
            EXPIRE_ACTION,
            requests[index].describe(),
            AuditOutcome::Failed("given up by the device that asked".into()),
            now,
        );
        self.record(given_up, "the request could not be recorded")
            .await?;
        requests.remove(index);
        Ok(())
    }

    /// The approver `session` signed out. Signing out is no revocation: what
    /// it approved, collected or not yet, no longer rests on it.
    pub async fn signed_out(&self, session: &str) {
        let mut requests = self.requests.lock().await;
        for pending in requests.iter_mut() {
            if let State::Approved(grant) | State::Collecting(grant) = &mut pending.state {
                if grant.approved_by.as_deref() == Some(session) {
                    grant.approved_by = None;
                }
            }
        }
    }

    /// Refuses the approval of the request `id`, handed out to be collected,
    /// because the session that gave it was revoked or ended meanwhile.
    pub async fn approver_gone(&self, id: &str, now: u64) {
        let mut requests = self.requests.lock().await;
        let Some(index) = requests.iter().position(|pending| pending.id == id) else {
            return;
        };
        let pending = requests.remove(index);
        let (State::Approved(grant) | State::Collecting(grant)) = &pending.state else {
            return;
        };
        let refused = event(
            &grant.principal.name,
            APPROVE_ACTION,
            pending.describe(),
            AuditOutcome::Refused(
                "the session that approved it ended before the device collected it".into(),
            ),
            now,
        );
        // Refused all the same when it cannot be recorded.
        let _ = self.audit.record(refused).await;
    }

    /// How many requests wait for approval at `now`.
    pub async fn waiting(&self, now: u64) -> usize {
        let requests = self.requests.lock().await;
        requests
            .iter()
            .filter(|pending| pending.waiting(now))
            .count()
    }

    /// Counts a decision about `reference` like a lookup, unless `viewer`
    /// just gave its verification code, which was counted.
    async fn admit_decision(
        &self,
        viewer: &Principal,
        reference: &str,
        now: u64,
    ) -> Result<(), DeviceError> {
        let answered = {
            let requests = self.requests.lock().await;
            find(&requests, reference, now)
                .is_some_and(|index| requests[index].answered_by.as_ref() == Some(&viewer.name))
        };
        if answered {
            return Ok(());
        }
        self.admit_lookup(viewer, now).await
    }

    /// Counts one lookup by `viewer` against the limit.
    async fn admit_lookup(&self, viewer: &Principal, now: u64) -> Result<(), DeviceError> {
        match self
            .lookups
            .admit(&viewer.name, self.lookup_limit, Instant::now())
        {
            Admission::Allowed => Ok(()),
            Admission::FirstOver(retry_after) => {
                let refused = event(
                    &viewer.name,
                    LOOKUP_ACTION,
                    "device sign-in codes".to_string(),
                    AuditOutcome::Refused(format!(
                        "more than {} codes looked up in {} s: further ones in this window are refused without being recorded",
                        self.lookup_limit.burst,
                        self.lookup_limit.window.as_secs()
                    )),
                    now,
                );
                self.record(refused, "the refusal could not be recorded")
                    .await?;
                Err(DeviceError::TooMany { retry_after })
            }
            Admission::Over(retry_after) => Err(DeviceError::TooMany { retry_after }),
        }
    }

    /// Records the expiry of every request past its time that was not
    /// collected, once, and forgets those past twice their time. An expiry
    /// that cannot be recorded is tried again next time.
    async fn expire(&self, requests: &mut Vec<Pending>, now: u64) {
        for pending in requests.iter_mut() {
            if now >= pending.expires_at && !pending.expiry_recorded {
                let what = match pending.state {
                    State::Approved(_) | State::Collecting(_) => "approved but never collected",
                    State::Founding => "approved as the first administrator, but no name was given",
                    State::Denied | State::Mismatch | State::Undone => {
                        "denied, and the device never asked again"
                    }
                    State::Waiting => "nobody approved it in time",
                };
                let expired = event(
                    ANONYMOUS,
                    EXPIRE_ACTION,
                    pending.describe(),
                    AuditOutcome::Failed(format!("expired: {what}")),
                    now,
                );
                pending.expiry_recorded = self.audit.record(expired).await.is_ok();
            }
        }
        requests.retain(|pending| now < pending.expires_at.saturating_add(REQUEST_TTL));
    }

    /// Records that `actor` was refused an admission, without its secret or
    /// code. As many of each actor as they may look up codes in a window;
    /// one row then says that the rest are not recorded. This holds back the
    /// log alone, never who asks.
    pub async fn admit_refused(&self, actor: &str, person: &str, reason: &str, now: u64) {
        let limit = self.lookup_limit;
        let (target, reason) = match self.refusals.admit(actor, limit, Instant::now()) {
            Admission::Allowed => (person.to_string(), reason.to_string()),
            Admission::FirstOver(_) => (
                "device admissions".to_string(),
                format!(
                    "more than {} admissions refused in {} s: further ones in this window are refused without being recorded",
                    limit.burst,
                    limit.window.as_secs()
                ),
            ),
            Admission::Over(_) => return,
        };
        let refused = AuditOutcome::Refused(reason);
        let _ = self
            .audit
            .record(event(actor, ADMIT_ACTION, target, refused, now))
            .await;
    }

    async fn record(&self, event: AuditEvent, failure: &str) -> Result<(), DeviceError> {
        self.audit
            .record(event)
            .await
            .map_err(|error| DeviceError::NotAudited(format!("{failure}: {error}")))
    }
}

/// Whether `record` is of a device let in with the server's own command: no
/// session and no person stands in its approver's place.
#[must_use]
pub fn let_in_by_the_server(record: &SessionRecord) -> bool {
    record.approved_by.as_deref() == Some(SERVER_ORIGIN)
}

/// What a device let in by the server's command, or as its first
/// administrator, collects: a session of `person` that rests on the roster.
fn local_grant(pending: &Pending, person: &Principal, generation: u64) -> Grant {
    Grant {
        principal: person.clone(),
        origin: paapeos_core::roster::person_origin(&person.name, generation),
        origin_role: person.role,
        kind: pending.kind,
        device: pending.device.clone(),
        approved_from: SERVER.to_string(),
        approved_by: Some(SERVER_ORIGIN.to_string()),
        reads: Vec::new(),
        owner_generation: None,
        remember: pending.kind == SessionKind::Browser,
        approval: Approval {
            id: pending.id.clone(),
            by: SERVER.to_string(),
            made: false,
            came_of: None,
        },
        unproven: false,
    }
}

/// Whether `by` may let in what asks as a `kind` with `role`: for a program
/// that may act, only when they proved just now who they are. After its first
/// day such a program makes administrators and gives accounts, and nobody asks
/// it for a proof; a copy of a cookie must not come to that.
///
/// # Errors
///
/// [`DeviceError::NeedsProof`].
fn proved_enough(by: &Approver, kind: SessionKind, role: Role) -> Result<(), DeviceError> {
    if kind == SessionKind::Device && role.may_act() && !by.proved {
        return Err(DeviceError::NeedsProof);
    }
    Ok(())
}

/// The session a device let in for another person ends with, when that one is
/// found copied or is revoked. The approver proves nothing again (ADR 86), so
/// a copy of their cookie must leave nobody behind who reads or changes
/// everything; a member's device stays when an administrator's goes.
fn ends_with(by: &Approver, role: Role) -> Option<String> {
    by.session.clone().filter(|_| role.may_read())
}

/// The index of the request waiting with the user code, or the id, that
/// `reference` is. Every request's user code is compared, in constant time,
/// whatever matches. The id is random and shown only to who may answer.
fn find(requests: &[Pending], reference: &str, now: u64) -> Option<usize> {
    let Some(code) = normalize_user_code(reference) else {
        return requests
            .iter()
            .position(|pending| pending.id == reference && pending.waiting(now));
    };
    let digest = code_digest(&code);
    let mut found = None;
    for (index, pending) in requests.iter().enumerate() {
        if pending.user_code.matches(&digest) && pending.waiting(now) {
            found = Some(index);
        }
    }
    found
}

/// The index of the request with the user code or id `reference` that `by`
/// approved and whose device has not collected it.
fn approved_by(requests: &[Pending], reference: &str, by: &Approver, now: u64) -> Option<usize> {
    let digest = normalize_user_code(reference).map(|code| code_digest(&code));
    requests.iter().position(|pending| {
        (pending.id == reference || digest.is_some_and(|digest| pending.user_code.matches(&digest)))
            && now < pending.expires_at
            && matches!(&pending.state, State::Approved(grant)
                if by.session.is_some() && grant.approved_by == by.session)
    })
}

/// The index of the request that has to go before `place` may ask: its own
/// oldest when it holds as many as one place may, or the oldest of the place
/// that holds most when no more may wait. `None` when there is room.
/// In `setup` fewer wait: one from a place, and three in all.
fn one_too_many(requests: &[Pending], place: &str, setup: bool, now: u64) -> Option<usize> {
    let (from_one, in_all) = if setup {
        (1, MAX_PENDING_SETUP)
    } else {
        (MAX_PENDING_PER_PLACE, MAX_PENDING)
    };
    let waiting = || {
        requests
            .iter()
            .enumerate()
            .filter(|(_, pending)| pending.waiting(now))
    };
    let held = |place: &str| {
        waiting()
            .filter(|(_, pending)| pending.place == place)
            .count()
    };
    // The oldest is the first: requests are kept as they come.
    if held(place) >= from_one {
        return waiting()
            .find(|(_, pending)| pending.place == place)
            .map(|(index, _)| index);
    }
    if waiting().count() < in_all {
        return None;
    }
    waiting()
        .rev()
        .max_by_key(|(_, pending)| held(&pending.place))
        .map(|(index, _)| index)
}

fn event(actor: &str, action: &str, target: String, outcome: AuditOutcome, now: u64) -> AuditEvent {
    AuditEvent {
        id: String::new(),
        via: None,
        reason: None,
        at: time::rfc3339(now),
        actor: actor.to_string(),
        action: action.to_string(),
        target,
        outcome,
        operation: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::ports::ProviderResult;
    use paapeos_store::MemoryStore;

    fn digest(byte: u8) -> SecretDigest {
        SecretDigest([byte; 32])
    }

    fn ask(id: &str, secret: u8, code: &str, kind: SessionKind) -> DeviceRequest {
        DeviceRequest {
            id: id.to_string(),
            secret: digest(secret),
            user_code: code.to_string(),
            kind,
            device: "Command line · linux".to_string(),
            from: "192.0.2.10".to_string(),
            place: "192.0.2.10".to_string(),
            name: String::new(),
            inside: true,
            setup: false,
            by_server: false,
            random: [secret; 32],
            marker: None,
        }
    }

    fn approver(role: Role) -> Approver {
        Approver {
            session: Some("s1".to_string()),
            came_of: Some("first".to_string()),
            principal: Principal {
                name: "phone".to_string(),
                role,
            },
            origin: "token:0011".to_string(),
            origin_role: role,
            device: "Firefox · Android".to_string(),
            by_person: true,
            owner_generation: None,
            proved: true,
        }
    }

    struct Lab {
        audit: Arc<MemoryStore>,
        logins: DeviceLogins,
    }

    fn lab() -> Lab {
        let audit = Arc::new(MemoryStore::default());
        let logins = DeviceLogins::new(audit.clone());
        Lab { audit, logins }
    }

    async fn actions(store: &MemoryStore) -> Vec<(String, String, String)> {
        AuditLog::recent(store, 100)
            .await
            .unwrap()
            .into_iter()
            .rev()
            .map(|event| (event.actor, event.action, event.outcome.slug().to_string()))
            .collect()
    }

    fn invitation(id: &str, secret: u8) -> NewInvitation {
        NewInvitation {
            id: id.to_string(),
            secret: digest(secret),
            device: "Pocket".to_string(),
            role: Role::Viewer,
            person: None,
            made: false,
        }
    }

    /// No invitation for a person is checked in these.
    fn alone() -> Redeeming<'static> {
        Redeeming {
            standing: &|_| None,
            notice: None,
        }
    }

    fn browser() -> Redeemer {
        Redeemer {
            kind: SessionKind::Browser,
            device: "Firefox · Android".to_string(),
            from: "192.0.2.20".to_string(),
        }
    }

    /// The operator inviting with their own token: no session.
    fn issuer() -> Approver {
        Approver {
            session: None,
            came_of: None,
            device: "API (192.0.2.5)".to_string(),
            ..approver(Role::Operator)
        }
    }

    #[tokio::test]
    async fn device_invite_expires_on_the_deadline_and_cannot_be_delegated() {
        let Lab { logins, audit } = lab();
        let delegated = approver(Role::Operator);
        assert!(logins
            .invite(&delegated, invitation("i9", 9), 1)
            .await
            .is_err());
        let issuer = issuer();
        logins
            .invite(&issuer, invitation("i9", 9), 1)
            .await
            .unwrap();
        assert!(matches!(
            logins
                .redeem(&digest(9), &browser(), &alone(), 1 + INVITATION_TTL)
                .await,
            Err(DeviceError::NotFound)
        ));
        assert!(actions(&audit)
            .await
            .iter()
            .any(|(_, action, _)| action == EXPIRE_ACTION));
        logins
            .invite(&issuer, invitation("i10", 10), 3 + INVITATION_TTL)
            .await
            .unwrap();
        assert!(logins
            .redeem(&digest(11), &browser(), &alone(), 4 + INVITATION_TTL)
            .await
            .is_err());
        let (granted, spent) = logins
            .redeem(&digest(10), &browser(), &alone(), 4 + INVITATION_TTL)
            .await
            .unwrap();
        assert_eq!(granted.principal.role, Role::Viewer);
        let again = || async {
            logins
                .redeem(&digest(10), &browser(), &alone(), 4 + INVITATION_TTL)
                .await
                .is_ok()
        };
        assert!(!again().await);
        // No session could be opened: it is good for one more.
        logins.unspend(spent).await;
        assert!(again().await && !again().await);
    }

    #[tokio::test]
    async fn asking_whether_an_invitation_is_live_spends_and_records_nothing() {
        let Lab { logins, audit } = lab();
        let person = NewInvitation {
            role: Role::Member,
            person: Some(InvitedPerson {
                name: "ana".into(),
                generation: 3,
                identity_generation: 3,
            }),
            ..invitation("p1", 2)
        };
        logins
            .invite(&issuer(), invitation("i1", 1), 1)
            .await
            .unwrap();
        logins
            .invite(&approver(Role::Operator), person, 1)
            .await
            .unwrap();
        let before = actions(&audit).await;
        let ana = |name: &str| (name == "ana").then_some((Role::Member, 3));
        for _ in 0..2 {
            assert!(logins.invited(&digest(1), &|_| None, 2).await);
            assert!(logins.invited(&digest(2), &ana, INVITATION_TTL).await);
        }
        assert!(!logins.invited(&digest(9), &ana, 2).await, "unknown");
        assert!(
            !logins.invited(&digest(1), &ana, 1 + INVITATION_TTL).await,
            "expired"
        );
        for changed in [None, Some((Role::Viewer, 3)), Some((Role::Member, 4))] {
            assert!(!logins.invited(&digest(2), &move |_| changed, 2).await);
        }
        assert_eq!(actions(&audit).await, before);
        logins
            .redeem(&digest(1), &browser(), &alone(), 3)
            .await
            .unwrap();
        assert!(!logins.invited(&digest(1), &ana, 3).await, "spent");

        for _ in 0..10 {
            assert!(logins.may_ask_for_application("192.0.2.20"));
        }
        assert!(!logins.may_ask_for_application("192.0.2.20"));
        assert!(logins.may_ask_for_application("192.0.2.21"));
    }

    #[tokio::test]
    async fn an_invitation_records_which_it_was_and_who_redeemed_it() {
        let Lab { logins, audit } = lab();
        logins
            .invite(&issuer(), invitation("a1b2c3d4", 1), 10)
            .await
            .unwrap();
        let program = Redeemer {
            kind: SessionKind::Device,
            device: "paapeos 0.13 · linux".to_string(),
            from: "192.0.2.30 (via 192.0.2.1)".to_string(),
        };
        let (grant, _) = logins
            .redeem(&digest(1), &program, &alone(), 20)
            .await
            .unwrap();
        assert_eq!(grant.kind, SessionKind::Device);
        let events = AuditLog::recent(audit.as_ref(), 10).await.unwrap();
        let invited = events
            .iter()
            .find(|event| event.action == INVITE_ACTION)
            .unwrap();
        assert_eq!(invited.actor, "phone");
        assert_eq!(
            invited.target,
            "invitation a1b2c3d4: device Pocket as viewer"
        );
        let enrolled = events
            .iter()
            .find(|event| event.action == ENROL_ACTION)
            .unwrap();
        assert_eq!(
            enrolled.target,
            "invitation a1b2c3d4: device Pocket as viewer, redeemed by a program \
             (paapeos 0.13 · linux) from 192.0.2.30 (via 192.0.2.1)"
        );
    }

    #[tokio::test]
    async fn what_a_token_invites_or_approves_is_tied_to_that_token() {
        let Lab { logins, .. } = lab();
        let issuer = issuer();
        logins
            .invite(&issuer, invitation("i1", 1), 10)
            .await
            .unwrap();
        let (grant, _) = logins
            .redeem(&digest(1), &browser(), &alone(), 11)
            .await
            .unwrap();
        assert_eq!(grant.approved_by.as_deref(), Some("token:0011"));
        assert_eq!(grant.approved_from, "API (192.0.2.5)");
        logins
            .request(ask("r", 2, "BCDFGHJK", SessionKind::Device), 12)
            .await
            .unwrap();
        let viewer = Decision::Approve {
            role: Role::Viewer,
            remember: false,
            reads: Vec::new(),
        };
        logins
            .decide(&issuer, "BCDFGHJK", viewer, 13)
            .await
            .unwrap();
        let Poll::Approved(grant) = logins
            .poll("r", &digest(2), SessionKind::Device, 20)
            .await
            .unwrap()
        else {
            panic!("approved");
        };
        assert_eq!(grant.approved_by.as_deref(), Some("token:0011"));
    }

    #[tokio::test]
    async fn at_most_sixteen_invitations_wait_at_once() {
        let Lab { logins, .. } = lab();
        let issuer = issuer();
        for n in 0..MAX_PENDING {
            let secret = u8::try_from(n).unwrap();
            logins
                .invite(&issuer, invitation(&format!("i{n}"), secret), 10)
                .await
                .unwrap();
        }
        assert_eq!(
            logins.invite(&issuer, invitation("full", 99), 10).await,
            Err(DeviceError::Full)
        );
        // One redeemed makes room for one more.
        logins
            .redeem(&digest(0), &browser(), &alone(), 11)
            .await
            .unwrap();
        logins
            .invite(&issuer, invitation("again", 99), 12)
            .await
            .unwrap();
    }

    #[test]
    fn user_codes_are_eight_unambiguous_letters() {
        let all: Vec<u8> = (0..=255).collect();
        let code = user_code(&all).unwrap();
        assert_eq!(code.len(), USER_CODE_LEN);
        for letter in "AEIOUY01".chars() {
            assert!(!String::from_utf8_lossy(USER_CODE_ALPHABET).contains(letter));
        }
        assert_eq!(user_code(&[240; 64]), None, "skipped bytes are not letters");
        assert_eq!(normalize_user_code("bcdfghjk").as_deref(), Some("BCDFGHJK"));
        assert_eq!(normalize_user_code("BCDF-GHJKL"), None);
        assert_eq!(normalize_user_code(""), None);
        assert_eq!(format_user_code("BCDFGHJK"), "BCDF-GHJK");
        assert_eq!(format_user_code("short"), "short");
    }

    #[tokio::test]
    async fn a_device_is_approved_once_and_collects_its_grant_once() {
        let lab = lab();
        let ticket = lab
            .logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Device), 0)
            .await
            .unwrap();
        assert_eq!(ticket.expires_at, REQUEST_TTL);
        assert_eq!(ticket.interval, INTERVAL);
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, 1)
                .await
                .unwrap(),
            Poll::Pending {
                expires_at: REQUEST_TTL
            }
        );
        let phone = approver(Role::Operator);
        let waiting = lab
            .logins
            .lookup(&phone.principal, "bcdf ghjk", 2)
            .await
            .unwrap()
            .expect("waiting");
        assert_eq!(waiting.digits, 2);
        assert_eq!(waiting.kind, SessionKind::Device);
        assert_eq!(waiting.from, "192.0.2.10");
        assert_eq!(waiting.requested_at, 0);
        lab.logins
            .decide(
                &phone,
                "BCDF-GHJK",
                Decision::Approve {
                    role: Role::Operator,
                    remember: false,
                    reads: Vec::new(),
                },
                3,
            )
            .await
            .unwrap();
        assert_eq!(
            lab.logins
                .decide(
                    &phone,
                    "BCDF-GHJK",
                    Decision::Approve {
                        role: Role::Viewer,
                        remember: false,
                        reads: Vec::new(),
                    },
                    4
                )
                .await,
            Err(DeviceError::NotFound),
            "a code is used once"
        );
        assert_eq!(
            lab.logins.lookup(&phone.principal, "BCDF-GHJK", 4).await,
            Ok(None)
        );
        // Someone with the user code but not the device code gets nothing.
        assert_eq!(
            lab.logins
                .poll("r", &digest(2), SessionKind::Device, 10)
                .await
                .unwrap(),
            Poll::Invalid
        );
        let Poll::Approved(grant) = lab
            .logins
            .poll("r", &digest(1), SessionKind::Device, 10)
            .await
            .unwrap()
        else {
            panic!("approved");
        };
        // A program acts as an actor of its own, under its approver.
        assert_eq!(grant.principal.name, "phone/program-r");
        assert_eq!(grant.principal.role, Role::Operator);
        assert_eq!(grant.origin, "token:0011");
        assert_eq!(grant.kind, SessionKind::Device);
        assert_eq!(grant.approved_from, "Firefox · Android");
        assert_eq!(grant.approved_by.as_deref(), Some("s1"));
        lab.logins.collected("r").await;
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, 20)
                .await
                .unwrap(),
            Poll::Invalid
        );
        assert_eq!(
            actions(&lab.audit).await,
            vec![
                (ANONYMOUS.into(), REQUEST_ACTION.into(), "requested".into()),
                ("phone".into(), APPROVE_ACTION.into(), "succeeded".into()),
            ]
        );
        let log = AuditLog::recent(lab.audit.as_ref(), 10).await.unwrap();
        assert!(log[0].target.contains("as operator"), "{}", log[0].target);
        assert!(
            !log[0].target.contains("BCDF"),
            "the code is not recorded whole"
        );
    }

    #[tokio::test]
    async fn a_role_above_the_approvers_is_refused() {
        let lab = lab();
        lab.logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Browser), 0)
            .await
            .unwrap();
        let viewer = approver(Role::Viewer);
        assert!(matches!(
            lab.logins
                .decide(
                    &viewer,
                    "BCDFGHJK",
                    Decision::Approve {
                        role: Role::Operator,
                        remember: false,
                        reads: Vec::new(),
                    },
                    1
                )
                .await,
            Err(DeviceError::NotAllowed(_))
        ));
        assert!(matches!(
            lab.logins
                .decide(
                    &viewer,
                    "BCDFGHJK",
                    Decision::Approve {
                        role: Role::Unknown,
                        remember: false,
                        reads: Vec::new(),
                    },
                    1
                )
                .await,
            Err(DeviceError::NotAllowed(_))
        ));
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Browser, 2)
                .await
                .unwrap(),
            Poll::Pending {
                expires_at: REQUEST_TTL
            }
        );
        lab.logins
            .decide(
                &viewer,
                "BCDFGHJK",
                Decision::Approve {
                    role: Role::Viewer,
                    remember: false,
                    reads: Vec::new(),
                },
                3,
            )
            .await
            .unwrap();
        let Poll::Approved(grant) = lab
            .logins
            .poll("r", &digest(1), SessionKind::Browser, 9)
            .await
            .unwrap()
        else {
            panic!("approved");
        };
        assert_eq!(grant.principal.role, Role::Viewer);
    }

    /// The pool's role `machine` (ADR 10) is below viewer, so "no higher
    /// than the approver's" alone would let a viewer grant it: a person
    /// grants only a person's role, and a machine approves, denies and looks
    /// up nothing.
    #[tokio::test]
    async fn a_machine_neither_approves_nor_is_granted() {
        let lab = lab();
        lab.logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Device), 0)
            .await
            .unwrap();
        for by in [approver(Role::Viewer), approver(Role::Operator)] {
            assert!(matches!(
                lab.logins
                    .decide(
                        &by,
                        "BCDFGHJK",
                        Decision::Approve {
                            role: Role::Machine,
                            remember: false,
                            reads: Vec::new(),
                        },
                        1
                    )
                    .await,
                Err(DeviceError::NotAllowed(_))
            ));
        }
        let machine = approver(Role::Machine);
        assert!(matches!(
            lab.logins.lookup(&machine.principal, "BCDFGHJK", 1).await,
            Err(DeviceError::NotAllowed(_))
        ));
        for decision in [
            Decision::Approve {
                role: Role::Machine,
                remember: false,
                reads: Vec::new(),
            },
            Decision::Deny,
        ] {
            assert!(matches!(
                lab.logins.decide(&machine, "BCDFGHJK", decision, 1).await,
                Err(DeviceError::NotAllowed(_))
            ));
        }
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, 2)
                .await
                .unwrap(),
            Poll::Pending {
                expires_at: REQUEST_TTL
            },
            "the request still waits for a person"
        );
        let log = actions(&lab.audit).await;
        assert_eq!(
            log,
            [(
                "anonymous".to_string(),
                REQUEST_ACTION.to_string(),
                "requested".to_string()
            )],
            "only the request is recorded: no decision, by anyone"
        );
    }

    #[tokio::test]
    async fn a_denied_device_is_told_once() {
        let lab = lab();
        lab.logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Device), 0)
            .await
            .unwrap();
        lab.logins
            .decide(&approver(Role::Operator), "BCDFGHJK", Decision::Deny, 1)
            .await
            .unwrap();
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, 5)
                .await
                .unwrap(),
            Poll::Denied
        );
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, 10)
                .await
                .unwrap(),
            Poll::Invalid
        );
        assert_eq!(
            actions(&lab.audit).await[1],
            ("phone".into(), DENY_ACTION.into(), "succeeded".into())
        );
    }

    #[tokio::test]
    async fn polling_too_soon_slows_the_device_down() {
        let lab = lab();
        lab.logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Device), 0)
            .await
            .unwrap();
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, 0)
                .await
                .unwrap(),
            Poll::Pending {
                expires_at: REQUEST_TTL
            }
        );
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, 2)
                .await
                .unwrap(),
            Poll::SlowDown {
                interval: 10,
                expires_at: REQUEST_TTL
            }
        );
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, 7)
                .await
                .unwrap(),
            Poll::SlowDown {
                interval: 15,
                expires_at: REQUEST_TTL
            },
            "the new interval counts from the last poll"
        );
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, 22)
                .await
                .unwrap(),
            Poll::Pending {
                expires_at: REQUEST_TTL
            }
        );
    }

    #[tokio::test]
    async fn an_expired_request_cannot_be_approved_and_its_expiry_is_recorded() {
        let lab = lab();
        lab.logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Device), 0)
            .await
            .unwrap();
        let phone = approver(Role::Operator);
        assert_eq!(
            lab.logins
                .decide(
                    &phone,
                    "BCDFGHJK",
                    Decision::Approve {
                        role: Role::Viewer,
                        remember: false,
                        reads: Vec::new(),
                    },
                    REQUEST_TTL
                )
                .await,
            Err(DeviceError::NotFound)
        );
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, REQUEST_TTL + 1)
                .await
                .unwrap(),
            Poll::Expired
        );
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, REQUEST_TTL + 2)
                .await
                .unwrap(),
            Poll::Invalid
        );
        let log = actions(&lab.audit).await;
        assert_eq!(
            log.iter()
                .filter(|(_, action, _)| action == EXPIRE_ACTION)
                .count(),
            1,
            "{log:?}"
        );
        // An approved grant nobody collects expires as well.
        lab.logins
            .request(ask("s", 2, "CDFGHJKL", SessionKind::Device), 1_000)
            .await
            .unwrap();
        lab.logins
            .decide(
                &phone,
                "CDFGHJKL",
                Decision::Approve {
                    role: Role::Viewer,
                    remember: false,
                    reads: Vec::new(),
                },
                1_001,
            )
            .await
            .unwrap();
        assert_eq!(
            lab.logins
                .poll("s", &digest(2), SessionKind::Device, 1_000 + REQUEST_TTL)
                .await
                .unwrap(),
            Poll::Expired
        );
        let last = AuditLog::recent(lab.audit.as_ref(), 1).await.unwrap();
        assert_eq!(last[0].action, EXPIRE_ACTION);
        assert!(
            matches!(&last[0].outcome, AuditOutcome::Failed(why) if why.contains("never collected"))
        );
    }

    #[tokio::test]
    async fn requests_are_limited_per_place_and_in_all() {
        let lab = lab();
        // Each one expires before the next, so only the rate counts.
        let later = |index: u8| u64::from(index) * REQUEST_TTL;
        for index in 0..5u8 {
            lab.logins
                .request(
                    ask(&format!("r{index}"), index, "BCDFGHJK", SessionKind::Device),
                    later(index),
                )
                .await
                .unwrap();
        }
        assert!(matches!(
            lab.logins
                .request(ask("r5", 5, "BCDFGHJK", SessionKind::Device), later(5))
                .await,
            Err(DeviceError::TooMany { .. })
        ));
        assert!(matches!(
            lab.logins
                .request(ask("r6", 6, "BCDFGHJK", SessionKind::Device), later(6))
                .await,
            Err(DeviceError::TooMany { .. })
        ));
        let refusals = actions(&lab.audit)
            .await
            .into_iter()
            .filter(|(_, _, outcome)| outcome == "refused")
            .count();
        assert_eq!(refusals, 1, "the first one over is recorded");
        // Many places at once: no more than MAX_PENDING wait.
        let lab = self::lab();
        for index in 0..MAX_PENDING {
            let mut new = ask(&format!("p{index}"), 1, "BCDFGHJK", SessionKind::Device);
            new.from = format!("192.0.2.{index}");
            new.place = new.from.clone();
            lab.logins.request(new, 0).await.unwrap();
        }
        let mut one_more = ask("last", 1, "BCDFGHJK", SessionKind::Device);
        one_more.from = "198.51.100.1".to_string();
        one_more.place = one_more.from.clone();
        // The oldest gives its place: the one more is not refused for it.
        lab.logins.request(one_more.clone(), 0).await.unwrap();
        assert_eq!(lab.logins.waiting(0).await, MAX_PENDING);
        assert!(!lab.logins.still_waiting("p0", &digest(1), 0).await);
        assert!(lab.logins.still_waiting("p1", &digest(1), 0).await);
        assert!(lab.logins.still_waiting("last", &digest(1), 0).await);
        // Once they expire, there is room again.
        lab.logins.request(one_more, REQUEST_TTL).await.unwrap();
        assert_eq!(lab.logins.waiting(REQUEST_TTL).await, 1);
    }

    #[tokio::test]
    async fn one_place_cannot_hold_every_waiting_request() {
        let lab = lab();
        let from = |id: &str, place: &str| {
            let mut request = ask(id, 1, "BCDFGHJK", SessionKind::Device);
            request.from = place.to_string();
            request.place = place.to_string();
            request
        };
        // Somebody who asks from many places holds every one that waits.
        for index in 0..MAX_PENDING {
            let place = format!("198.51.100.{}", index / MAX_PENDING_PER_PLACE);
            let request = from(&format!("r{index}"), &place);
            lab.logins.request(request, 0).await.unwrap();
        }
        // One place holds no more than its own.
        let again = from("again", "198.51.100.0");
        lab.logins.request(again, 1).await.unwrap();
        assert!(!lab.logins.still_waiting("r0", &digest(1), 1).await);
        assert_eq!(lab.logins.waiting(1).await, MAX_PENDING);
        // Whoever asks from elsewhere waits too, and stays when those who
        // hold most ask on.
        lab.logins
            .request(from("elsewhere", "192.0.2.77"), 1)
            .await
            .unwrap();
        for index in 0..MAX_PENDING_PER_PLACE {
            let request = from(&format!("more{index}"), "203.0.113.5");
            lab.logins.request(request, 2).await.unwrap();
        }
        assert!(lab.logins.still_waiting("elsewhere", &digest(1), 2).await);
        assert_eq!(lab.logins.waiting(2).await, MAX_PENDING);
        assert!(actions(&lab.audit)
            .await
            .iter()
            .any(|(_, action, _)| action == EXPIRE_ACTION));
    }

    #[tokio::test]
    async fn a_request_is_given_up_by_the_device_that_made_it_only() {
        let lab = lab();
        let request = ask("r", 1, "BCDFGHJK", SessionKind::Browser);
        lab.logins.request(request, 0).await.unwrap();
        lab.logins.withdraw("r", &digest(2), 1).await.unwrap();
        assert!(lab.logins.still_waiting("r", &digest(1), 1).await);
        lab.logins.withdraw("r", &digest(1), 1).await.unwrap();
        assert!(!lab.logins.still_waiting("r", &digest(1), 1).await);
        assert_eq!(
            lab.logins
                .lookup(&approver(Role::Viewer).principal, "BCDFGHJK", 1)
                .await,
            Ok(None)
        );
    }

    #[tokio::test]
    async fn an_approval_not_collected_yet_is_taken_back_by_who_gave_it() {
        let lab = lab();
        let request = ask("r", 1, "BCDFGHJK", SessionKind::Device);
        lab.logins.request(request, 0).await.unwrap();
        let viewer = Decision::Approve {
            role: Role::Viewer,
            remember: false,
            reads: Vec::new(),
        };
        let phone = approver(Role::Operator);
        lab.logins
            .decide(&phone, "BCDFGHJK", viewer, 1)
            .await
            .unwrap();
        let mut other = approver(Role::Operator);
        other.session = Some("s2".to_string());
        assert_eq!(
            lab.logins
                .decide(&other, "BCDFGHJK", Decision::Deny, 2)
                .await,
            Err(DeviceError::NotFound)
        );
        lab.logins
            .decide(&phone, "BCDFGHJK", Decision::Deny, 2)
            .await
            .unwrap();
        let polled = lab
            .logins
            .poll("r", &digest(1), SessionKind::Device, 3)
            .await;
        assert_eq!(polled.unwrap(), Poll::Denied);
    }

    #[tokio::test]
    async fn looking_up_codes_is_limited_per_person() {
        let lab = lab();
        let lab = Lab {
            logins: lab.logins.with_limits(
                ActionLimit::default(),
                ActionLimit {
                    burst: 3,
                    window: Duration::from_secs(60),
                },
            ),
            audit: lab.audit,
        };
        lab.logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Device), 0)
            .await
            .unwrap();
        let phone = approver(Role::Operator);
        for wrong in ["CCCCCCCC", "DDDDDDDD", "not a code"] {
            assert_eq!(
                lab.logins.lookup(&phone.principal, wrong, 1).await,
                Ok(None)
            );
        }
        assert!(matches!(
            lab.logins.lookup(&phone.principal, "BCDFGHJK", 1).await,
            Err(DeviceError::TooMany { .. })
        ));
        assert!(matches!(
            lab.logins
                .decide(
                    &phone,
                    "BCDFGHJK",
                    Decision::Approve {
                        role: Role::Viewer,
                        remember: false,
                        reads: Vec::new(),
                    },
                    1
                )
                .await,
            Err(DeviceError::TooMany { .. })
        ));
        let log = actions(&lab.audit).await;
        assert_eq!(
            log.last().unwrap(),
            &("phone".into(), LOOKUP_ACTION.into(), "refused".into())
        );
        // Another person is not held back.
        let other = Principal {
            name: "laptop".to_string(),
            role: Role::Viewer,
        };
        assert!(lab
            .logins
            .lookup(&other, "BCDFGHJK", 1)
            .await
            .unwrap()
            .is_some());
    }

    /// An audit log that cannot be written.
    struct Broken;

    #[paapeos_core::async_trait]
    impl AuditLog for Broken {
        async fn record(&self, _event: AuditEvent) -> ProviderResult<()> {
            Err(paapeos_core::ports::ProviderError::Unreachable(
                "disk full".into(),
            ))
        }
        async fn recent(&self, _limit: usize) -> ProviderResult<Vec<AuditEvent>> {
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn without_a_working_audit_log_nothing_is_requested_or_approved() {
        let logins = DeviceLogins::new(Arc::new(Broken));
        assert!(matches!(
            logins
                .request(ask("r", 1, "BCDFGHJK", SessionKind::Device), 0)
                .await,
            Err(DeviceError::NotAudited(_))
        ));
        assert_eq!(logins.waiting(0).await, 0);
        assert_eq!(
            logins
                .poll("r", &digest(1), SessionKind::Device, 1)
                .await
                .unwrap(),
            Poll::Invalid
        );
    }

    #[tokio::test]
    async fn a_browsers_request_is_not_collected_as_a_programs() {
        let lab = lab();
        lab.logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Browser), 0)
            .await
            .unwrap();
        lab.logins
            .decide(
                &approver(Role::Viewer),
                "BCDFGHJK",
                Decision::Approve {
                    role: Role::Viewer,
                    remember: false,
                    reads: Vec::new(),
                },
                1,
            )
            .await
            .unwrap();
        assert_eq!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Device, 2)
                .await
                .unwrap(),
            Poll::Invalid
        );
        assert!(matches!(
            lab.logins
                .poll("r", &digest(1), SessionKind::Browser, 3)
                .await
                .unwrap(),
            Poll::Approved(_)
        ));
    }

    #[tokio::test]
    async fn a_grant_given_back_is_collected_at_the_next_poll() {
        let lab = lab();
        lab.logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Device), 0)
            .await
            .unwrap();
        lab.logins
            .decide(
                &approver(Role::Operator),
                "BCDFGHJK",
                Decision::Approve {
                    role: Role::Viewer,
                    remember: false,
                    reads: Vec::new(),
                },
                1,
            )
            .await
            .unwrap();
        let secret = digest(1);
        let poll = |now| lab.logins.poll("r", &secret, SessionKind::Device, now);
        assert!(matches!(poll(2).await.unwrap(), Poll::Approved(_)));
        // While its session is being opened, another poll waits.
        assert_eq!(
            poll(8).await.unwrap(),
            Poll::Pending {
                expires_at: REQUEST_TTL
            }
        );
        // The session could not be opened: the grant is not lost.
        assert_eq!(
            lab.logins.give_back("r", 9).await,
            Poll::SlowDown {
                interval: INTERVAL,
                expires_at: REQUEST_TTL
            }
        );
        let Poll::Approved(grant) = poll(15).await.unwrap() else {
            panic!("approved again");
        };
        assert_eq!(grant.principal.role, Role::Viewer);
        lab.logins.collected("r").await;
        assert_eq!(poll(20).await.unwrap(), Poll::Invalid, "one session");
        assert_eq!(lab.logins.give_back("r", 21).await, Poll::Invalid);
    }

    #[tokio::test]
    async fn the_limits_count_the_place_not_what_the_screen_shows() {
        let lab = lab();
        for (index, shown) in ["198.51.100.1", "198.51.100.2", "198.51.100.3"]
            .iter()
            .enumerate()
        {
            let mut request = ask(&format!("r{index}"), 1, "BCDFGHJK", SessionKind::Device);
            request.from = (*shown).to_string();
            lab.logins.request(request, 0).await.unwrap();
        }
        let mut fourth = ask("r3", 1, "BCDFGHJK", SessionKind::Device);
        fourth.from = "198.51.100.4".to_string();
        lab.logins.request(fourth, 0).await.unwrap();
        assert_eq!(lab.logins.waiting(0).await, MAX_PENDING_PER_PLACE);
    }

    #[tokio::test]
    async fn a_device_is_let_in_for_a_person_with_their_role_by_an_operator_only() {
        use paapeos_core::ports::{EventLog, NotificationStore, SystemClock};
        let lab = lab();
        let bus = Arc::new(
            crate::events::Bus::new(lab.audit.clone(), Arc::new(SystemClock), 100, 8)
                .await
                .unwrap(),
        );
        let notifier = crate::events::Notifier::new(bus, lab.audit.clone(), None);
        let notice = AdmissionNotice {
            notifier: &notifier,
            subject: "A device was let in as you".into(),
            text: "{by} let in {device} from {from} at {when}".into(),
        };
        lab.logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Browser), 0)
            .await
            .unwrap();
        let ana = Principal {
            name: "ana".to_string(),
            role: Role::Member,
        };
        // A viewer lets nobody in for someone else.
        assert!(matches!(
            lab.logins
                .admit(
                    &approver(Role::Viewer),
                    "BCDF-GHJK",
                    DeviceAdmission {
                        person: &ana,
                        standing: ana.role,
                        generation: 0,
                        identity_generation: 0,
                        remember: false,
                        notice: &notice,
                        made: false,
                    },
                    1
                )
                .await,
            Err(DeviceError::NotAllowed(_))
        ));
        // Nor is a role no person holds granted.
        let machine = Principal {
            name: "ana".to_string(),
            role: Role::Machine,
        };
        assert!(matches!(
            lab.logins
                .admit(
                    &approver(Role::Operator),
                    "BCDF-GHJK",
                    DeviceAdmission {
                        person: &machine,
                        standing: machine.role,
                        generation: 0,
                        identity_generation: 0,
                        remember: false,
                        notice: &notice,
                        made: false,
                    },
                    1
                )
                .await,
            Err(DeviceError::NotAllowed(_))
        ));
        assert_eq!(
            lab.logins
                .admit(
                    &approver(Role::Operator),
                    "ZZZZ-ZZZZ",
                    DeviceAdmission {
                        person: &ana,
                        standing: ana.role,
                        generation: 0,
                        identity_generation: 0,
                        remember: true,
                        notice: &notice,
                        made: false,
                    },
                    1
                )
                .await,
            Err(DeviceError::NotFound)
        );
        let admitted = lab
            .logins
            .admit(
                &approver(Role::Operator),
                "bcdf ghjk",
                DeviceAdmission {
                    person: &ana,
                    standing: ana.role,
                    generation: 3,
                    identity_generation: 3,
                    remember: true,
                    notice: &notice,
                    made: false,
                },
                2,
            )
            .await
            .unwrap();
        // What the person is told: who let in what.
        assert_eq!(admitted.person, "ana");
        assert_eq!(admitted.by, "phone");
        assert_eq!(admitted.device, "Command line \u{b7} linux");
        let notes = NotificationStore::notifications(lab.audit.as_ref(), "ana#3", false, 10)
            .await
            .unwrap();
        assert_eq!(notes.len(), 1);
        assert!(
            NotificationStore::notifications(lab.audit.as_ref(), "ana", false, 10)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(!notes[0].read);
        assert!(
            matches!(&notes[0].event.kind, paapeos_core::events::EventKind::DeviceAdmitted { by, device, from, .. } if by == "phone" && device == "Command line \u{b7} linux" && !from.contains("Firefox")),
            "{:?}",
            notes[0]
        );
        assert!(
            NotificationStore::notifications(lab.audit.as_ref(), "phone", false, 10)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(EventLog::read(lab.audit.as_ref(), 0, 10)
            .await
            .unwrap()
            .events
            .is_empty());
        let Poll::Approved(grant) = lab
            .logins
            .poll("r", &digest(1), SessionKind::Browser, 10)
            .await
            .unwrap()
        else {
            panic!("approved");
        };
        assert_eq!(grant.principal, ana);
        assert_eq!(grant.origin, "person:ana#3");
        assert_eq!(grant.origin_role, Role::Member);
        assert!(grant.remember);
        // It does not end with the approver's session, and its own list
        // of devices names who let it in.
        assert_eq!(grant.approved_by, None);
        assert!(grant.approved_from.starts_with("phone, "), "{grant:?}");
        let audited = actions(&lab.audit).await;
        assert!(audited
            .iter()
            .any(|(actor, action, _)| actor == "phone" && action == ADMIT_ACTION));
    }

    #[tokio::test]
    async fn an_invitation_for_a_person_is_checked_and_told_when_redeemed() {
        use paapeos_core::ports::{NotificationStore, SystemClock};
        let lab = lab();
        let bus = Arc::new(
            crate::events::Bus::new(lab.audit.clone(), Arc::new(SystemClock), 100, 8)
                .await
                .unwrap(),
        );
        let notifier = crate::events::Notifier::new(bus, lab.audit.clone(), None);
        let notice = AdmissionNotice {
            notifier: &notifier,
            subject: "A device was let in as you".into(),
            text: "{by} let in {device} from {from} at {when}".into(),
        };
        // An operator's session, its proof asked by the front end.
        let by = approver(Role::Operator);
        let for_ana = |id: &str, secret: u8| NewInvitation {
            role: Role::Member,
            person: Some(InvitedPerson {
                name: "ana".into(),
                generation: 3,
                identity_generation: 3,
            }),
            ..invitation(id, secret)
        };
        assert!(matches!(
            lab.logins
                .invite(&approver(Role::Viewer), for_ana("p0", 1), 1)
                .await,
            Err(DeviceError::NotAllowed(_))
        ));
        lab.logins.invite(&by, for_ana("p1", 1), 1).await.unwrap();
        let unchanged = |name: &str| (name == "ana").then_some((Role::Member, 3));
        // Nobody to tell: nothing is let in, and the invitation is kept.
        let mute = Redeeming {
            standing: &unchanged,
            notice: None,
        };
        assert!(matches!(
            lab.logins.redeem(&digest(1), &browser(), &mute, 2).await,
            Err(DeviceError::NoticeUnavailable(_))
        ));
        let told = Redeeming {
            standing: &unchanged,
            notice: Some(&notice),
        };
        let (grant, _) = lab
            .logins
            .redeem(&digest(1), &browser(), &told, 3)
            .await
            .unwrap();
        assert_eq!(grant.principal.name, "ana");
        assert_eq!(grant.principal.role, Role::Member);
        assert_eq!(grant.origin, "person:ana#3");
        assert_eq!(grant.origin_role, Role::Member);
        assert_eq!(grant.approved_by, None, "outlives the operator's session");
        assert_eq!(grant.approved_from, "phone, Firefox · Android");
        assert_eq!(grant.device, "Firefox · Android", "the redeemer's");
        let notes = NotificationStore::notifications(lab.audit.as_ref(), "ana#3", false, 10)
            .await
            .unwrap();
        assert_eq!(notes.len(), 1);
        assert!(
            matches!(&notes[0].event.kind, paapeos_core::events::EventKind::DeviceAdmitted { by, device, .. } if by == "phone" && device == "Firefox \u{b7} Android"),
            "{:?}",
            notes[0]
        );
        // A role that changed, or a person gone, spends it unused.
        for (secret, standing) in [
            (2, Some((Role::Viewer, 3))),
            (3, Some((Role::Member, 4))),
            (4, None),
        ] {
            lab.logins
                .invite(&by, for_ana("p2", secret), 10)
                .await
                .unwrap();
            let now = move |_: &str| standing;
            let changed = Redeeming {
                standing: &now,
                notice: Some(&notice),
            };
            assert!(matches!(
                lab.logins
                    .redeem(&digest(secret), &browser(), &changed, 11)
                    .await,
                Err(DeviceError::NotFound)
            ));
            assert!(matches!(
                lab.logins
                    .redeem(&digest(secret), &browser(), &told, 12)
                    .await,
                Err(DeviceError::NotFound)
            ));
        }
        let audited = actions(&lab.audit).await;
        assert!(audited
            .iter()
            .any(|(actor, action, _)| actor == "phone" && action == INVITE_ACTION));
        assert!(audited.iter().any(|(actor, action, outcome)| actor == "ana"
            && action == ENROL_ACTION
            && outcome == "failed"));
    }

    fn reading_(reads: Vec<Own>) -> Decision {
        Decision::Approve {
            role: Role::Viewer,
            remember: false,
            reads,
        }
    }

    /// A session may be a copy of its cookie: a program that may act takes
    /// more. A browser does not, nor a program that may not.
    #[tokio::test]
    async fn a_program_that_may_act_waits_for_the_proof_of_who_approves_it() {
        let Lab { logins, audit } = lab();
        let alone = Approver {
            proved: false,
            ..approver(Role::Operator)
        };
        let program = ask("program", 1, "BCDFGHJK", SessionKind::Device);
        let browser = ask("browser", 2, "CDFGHJKL", SessionKind::Browser);
        let its = Answer::Typed(program.user_code.clone());
        logins.request(program, 0).await.unwrap();
        logins.request(browser, 0).await.unwrap();
        let theirs = logins.asking("browser", &digest(2), 0).await.unwrap();
        let theirs = Answer::Typed(theirs.verification);
        let answer = |by: &Approver, id: &'static str, with: &Answer, role| {
            let (by, with) = (by.clone(), with.clone());
            let logins = &logins;
            async move { logins.answer(&by, id, &with, role, Whom::Approver, 1).await }
        };
        let operator = Role::Operator;
        assert_eq!(
            answer(&alone, "program", &its, operator).await,
            Err(DeviceError::NeedsProof)
        );
        let act = Decision::Approve {
            role: operator,
            remember: false,
            reads: Vec::new(),
        };
        assert_eq!(
            logins.decide(&alone, "BCDFGHJK", act.clone(), 1).await,
            Err(DeviceError::NeedsProof)
        );
        assert!(!actions(&audit)
            .await
            .iter()
            .any(|(_, action, _)| action == APPROVE_ACTION));
        // It was no answer: the right one is good after the proof.
        assert_eq!(answer(&alone, "browser", &theirs, operator).await, Ok(()));
        let proved = approver(operator);
        assert_eq!(answer(&proved, "program", &its, operator).await, Ok(()));
        logins
            .decide(&proved, "BCDFGHJK", act.clone(), 1)
            .await
            .unwrap();
        logins.decide(&alone, "CDFGHJKL", act, 1).await.unwrap();
        // What was let in says whose word it was.
        for (id, secret, kind, unproven) in [
            ("program", 1, SessionKind::Device, false),
            ("browser", 2, SessionKind::Browser, true),
        ] {
            let polled = logins.poll(id, &digest(secret), kind, 2).await.unwrap();
            let Poll::Approved(grant) = polled else {
                panic!("approved");
            };
            assert_eq!(grant.unproven, unproven, "{id}");
        }
    }

    #[tokio::test]
    async fn a_person_grants_their_own_program_what_it_reads_of_theirs() {
        let Lab { logins, audit } = lab();
        logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Device), 0)
            .await
            .unwrap();
        let phone = Approver {
            owner_generation: Some(3),
            ..approver(Role::Operator)
        };
        let reads = vec![Own::Study, Own::Messages, Own::Study];
        logins
            .decide_named(&phone, "BCDFGHJK", reading_(reads), Some("laptop"), 1)
            .await
            .unwrap();
        let Poll::Approved(grant) = logins
            .poll("r", &digest(1), SessionKind::Device, 9)
            .await
            .unwrap()
        else {
            panic!("approved");
        };
        assert_eq!(grant.principal.name, "phone/laptop");
        assert_eq!(grant.reads, [Own::Messages, Own::Study]);
        assert_eq!(grant.owner_generation, Some(3));
        let events = AuditLog::recent(audit.as_ref(), 10).await.unwrap();
        let approved = events
            .iter()
            .find(|event| event.action == APPROVE_ACTION)
            .unwrap();
        assert!(
            approved
                .target
                .ends_with(" as viewer, reading phone's messages and study"),
            "{}",
            approved.target
        );
    }

    #[tokio::test]
    async fn what_is_not_the_approvers_to_grant_is_refused_and_nothing_is_decided() {
        let Lab { logins, audit } = lab();
        logins
            .request(ask("program", 1, "BCDFGHJK", SessionKind::Device), 0)
            .await
            .unwrap();
        logins
            .request(ask("browser", 2, "CDFGHJKL", SessionKind::Browser), 0)
            .await
            .unwrap();
        // A program acting for someone grants nothing of theirs.
        let program = Approver {
            by_person: false,
            ..approver(Role::Operator)
        };
        for (by, code, reads) in [
            (&program, "BCDFGHJK", vec![Own::Messages]),
            // A kind this build does not know.
            (&approver(Role::Operator), "BCDFGHJK", vec![Own::Unknown]),
            // A browser is the approver themselves.
            (&approver(Role::Operator), "CDFGHJKL", vec![Own::Messages]),
        ] {
            assert!(matches!(
                logins.decide(by, code, reading_(reads), 1).await,
                Err(DeviceError::NotAllowed(_))
            ));
        }
        assert!(!actions(&audit)
            .await
            .iter()
            .any(|(_, action, _)| action == APPROVE_ACTION));
        // Without reads there is no grant, and nobody's generation.
        let by = Approver {
            owner_generation: Some(3),
            ..program
        };
        logins
            .decide(&by, "BCDFGHJK", reading_(Vec::new()), 2)
            .await
            .unwrap();
        let Poll::Approved(grant) = logins
            .poll("program", &digest(1), SessionKind::Device, 9)
            .await
            .unwrap()
        else {
            panic!("approved");
        };
        assert!(grant.reads.is_empty());
        assert_eq!(grant.owner_generation, None);
    }

    #[test]
    fn a_verification_code_and_its_choices_are_nobody_elses() {
        let mut waiting: Vec<Verification> = Vec::new();
        for turn in 0..16u8 {
            let mut random = [0u8; 32];
            for (at, byte) in random.iter_mut().enumerate() {
                *byte = turn
                    .wrapping_mul(37)
                    .wrapping_add((at as u8).wrapping_mul(91));
            }
            let known: Vec<&Verification> = waiting.iter().collect();
            let made = Verification::new(&random, true, &known);
            assert_eq!(
                made,
                Verification::new(&random, true, &known),
                "the same for every approver"
            );
            let choices = made.choices.clone().unwrap();
            assert!(choices.contains(&made.code), "{made:?}");
            for choice in &choices {
                let number: u32 = choice.parse().unwrap();
                assert!((10..=99).contains(&number));
                assert!(!waiting.iter().any(|other| other
                    .choices
                    .as_ref()
                    .unwrap()
                    .contains(choice)));
                if *choice != made.code {
                    assert!(
                        choice.bytes().zip(made.code.bytes()).all(|(a, b)| a != b),
                        "{made:?}"
                    );
                }
            }
            waiting.push(made);
        }
        // The right one is not always in the same place.
        let places: std::collections::HashSet<_> = waiting
            .iter()
            .map(|one| {
                let choices = one.choices.as_ref().unwrap();
                choices.iter().position(|code| *code == one.code)
            })
            .collect();
        assert!(places.len() > 1, "{waiting:?}");
        let one = Verification::new(&[255; 32], false, &[]);
        assert_eq!((one.code.len(), &one.choices), (6, &None));
        let next = Verification::new(&[255; 32], false, &[&one]);
        assert_eq!(next.code.len(), 6);
        assert_ne!(one.code, next.code);
    }

    /// Bo's browser asks from the local network, or from outside.
    async fn bo_asks(logins: &DeviceLogins, id: &str, place: &str, inside: bool, now: u64) {
        logins
            .request(
                DeviceRequest {
                    name: "Bo".to_string(),
                    place: place.to_string(),
                    inside,
                    ..ask(id, 1, "BCDFGHJK", SessionKind::Browser)
                },
                now,
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn one_answer_settles_a_request() {
        use Role::{Member, Operator, Viewer};
        use Whom::{Another, Approver as Me, New};
        // Inside, role, whom, chosen rather than typed: taken or not.
        for (inside, role, whom, chosen, taken) in [
            (true, Member, New, true, true),
            (true, Member, Me, true, true),
            (true, Member, New, false, true),
            (true, Member, Another, true, false),
            (true, Member, Another, false, true),
            (true, Viewer, New, true, false),
            (true, Viewer, New, false, true),
            (true, Operator, Me, true, false),
            (true, Operator, Me, false, true),
            (false, Member, New, true, false),
            (false, Member, New, false, true),
        ] {
            let Lab { logins, audit } = lab();
            bo_asks(&logins, "r", "192.0.2.10", inside, 0).await;
            let shown = logins.asking("r", &digest(1), 0).await.unwrap();
            assert_eq!(shown.verification.len(), if inside { 2 } else { 6 });
            let answer = if chosen {
                Answer::Chosen(shown.verification)
            } else {
                Answer::Typed(shown.verification)
            };
            let by = approver(Operator);
            let told = logins.answer(&by, "r", &answer, role, whom, 1).await;
            let case = format!("{inside} {role:?} {whom:?} {chosen}");
            if taken {
                told.unwrap();
                // Nobody else answers it meanwhile, not even rightly.
                assert_eq!(
                    logins.answer(&by, "r", &answer, role, whom, 1).await,
                    Err(DeviceError::NotFound),
                    "{case}"
                );
                assert!(logins.waiting_now(1).await.is_empty());
                logins.undecided("phone", "r", 1).await;
                assert_eq!(logins.waiting_now(1).await.len(), 1);
            } else {
                assert_eq!(told, Err(DeviceError::Mismatch), "{case}");
                assert_eq!(
                    logins
                        .poll("r", &digest(1), SessionKind::Browser, 2)
                        .await
                        .unwrap(),
                    Poll::Mismatch,
                    "{case}"
                );
                assert!(actions(&audit)
                    .await
                    .iter()
                    .any(|(_, action, outcome)| action == APPROVE_ACTION && outcome == "refused"));
            }
        }
    }

    #[tokio::test]
    async fn a_wrong_code_ends_the_request_and_only_an_operator_answers_for_others() {
        let Lab { logins, .. } = lab();
        bo_asks(&logins, "r", "192.0.2.10", true, 0).await;
        let right = logins
            .asking("r", &digest(1), 0)
            .await
            .unwrap()
            .verification;
        let viewer = approver(Role::Viewer);
        for (role, whom) in [
            (Role::Member, Whom::New),
            (Role::Member, Whom::Another),
            (Role::Operator, Whom::Approver),
        ] {
            assert!(matches!(
                logins
                    .answer(&viewer, "r", &Answer::Typed(right.clone()), role, whom, 1)
                    .await,
                Err(DeviceError::NotAllowed(_))
            ));
        }
        assert_eq!(logins.waiting_now(1).await.len(), 1, "left as it was");
        let wrong = Answer::Typed("9".to_string());
        assert_eq!(
            logins
                .answer(&viewer, "r", &wrong, Role::Member, Whom::Approver, 1)
                .await,
            Err(DeviceError::Mismatch)
        );
        let right = Answer::Typed(right);
        assert_eq!(
            logins
                .answer(&viewer, "r", &right, Role::Member, Whom::Approver, 1)
                .await,
            Err(DeviceError::NotFound),
            "one answer, and it was wrong"
        );
        // Nor is it guessed by asking again and again.
        let again = |id: &str| DeviceRequest {
            name: "Bo".to_string(),
            ..ask(id, 1, "BCDFGHJK", SessionKind::Browser)
        };
        assert_eq!(
            logins.request(again("no"), 60).await.unwrap_err(),
            DeviceError::TooMany {
                retry_after: Duration::from_secs(1)
            }
        );
        logins.request(again("after"), 61).await.unwrap();
    }

    /// A program older than the verification code shows none: three codes to
    /// choose among would be a guess. One that says who asks shows it.
    #[tokio::test]
    async fn a_program_offers_three_codes_only_when_it_says_who_asks() {
        for (name, inside, offered) in [
            ("Bo", true, true),
            ("", true, false),
            ("Bo", false, false),
            ("", false, false),
        ] {
            let Lab { logins, .. } = lab();
            let request = DeviceRequest {
                name: name.to_string(),
                inside,
                ..ask("r", 1, "BCDFGHJK", SessionKind::Device)
            };
            logins.request(request, 0).await.unwrap();
            let case = format!("{name:?} {inside}");
            let shown = logins.waiting_now(0).await.remove(0);
            assert_eq!(shown.choices.is_some(), offered, "{case}");
            let code = logins.asking("r", &digest(1), 0).await.unwrap();
            let chosen = Answer::Chosen(code.verification);
            let by = approver(Role::Operator);
            let told = logins
                .answer(&by, "r", &chosen, Role::Member, Whom::Approver, 1)
                .await;
            let expected = if offered {
                Ok(())
            } else {
                Err(DeviceError::Mismatch)
            };
            assert_eq!(told, expected, "{case}");
        }
    }

    #[tokio::test]
    async fn a_program_may_be_answered_with_the_user_code_it_shows() {
        let Lab { logins, .. } = lab();
        logins
            .request(ask("r", 1, "BCDFGHJK", SessionKind::Device), 0)
            .await
            .unwrap();
        let typed = Answer::Typed("bcdf-ghjk".to_string());
        logins
            .answer(
                &approver(Role::Viewer),
                "BCDF-GHJK",
                &typed,
                Role::Viewer,
                Whom::Approver,
                1,
            )
            .await
            .unwrap();
        bo_asks(&logins, "s", "192.0.2.11", true, 0).await;
        assert_eq!(
            logins
                .answer(
                    &approver(Role::Viewer),
                    "s",
                    &typed,
                    Role::Member,
                    Whom::Approver,
                    1
                )
                .await,
            Err(DeviceError::Mismatch),
            "a browser is recognised by its verification code"
        );
    }

    #[tokio::test]
    async fn a_place_turned_away_waits_before_it_asks_again() {
        let Lab { logins, .. } = lab();
        let by = approver(Role::Operator);
        let mut now = 0;
        let again = |id: &str| DeviceRequest {
            name: "Bo".to_string(),
            ..ask(id, 1, "BCDFGHJK", SessionKind::Browser)
        };
        for (turn, wait) in [60, 60, 3600].into_iter().enumerate() {
            bo_asks(&logins, &format!("r{turn}"), "192.0.2.10", true, now).await;
            logins
                .decide(&by, "BCDFGHJK", Decision::Deny, now)
                .await
                .unwrap();
            let refused = logins.request(again("no"), now + wait - 1).await;
            assert_eq!(
                refused.unwrap_err(),
                DeviceError::TooMany {
                    retry_after: Duration::from_secs(1)
                }
            );
            // Another place does not wait for it.
            now += wait;
        }
        bo_asks(&logins, "elsewhere", "192.0.2.11", true, now - 1).await;
        logins.request(again("after"), now).await.unwrap();
    }

    #[tokio::test]
    async fn on_a_new_server_three_wait_and_one_from_a_place() {
        let Lab { logins, .. } = lab();
        let new = |id: &str, place: &str| DeviceRequest {
            place: place.to_string(),
            setup: true,
            ..ask(id, 1, "BCDFGHJK", SessionKind::Browser)
        };
        for (id, place) in [("a", "p1"), ("b", "p1"), ("c", "p2"), ("d", "p3")] {
            logins.request(new(id, place), 0).await.unwrap();
        }
        let ids = |waiting: Vec<Waiting>| waiting.into_iter().map(|w| w.id).collect::<Vec<_>>();
        assert_eq!(ids(logins.waiting_now(0).await), ["d", "c", "b"]);
        logins.request(new("e", "p4"), 0).await.unwrap();
        assert_eq!(logins.waiting_now(0).await.len(), 3);
    }

    #[tokio::test]
    async fn the_approvers_are_told_again_at_most_once_a_minute() {
        let Lab { logins, .. } = lab();
        bo_asks(&logins, "r", "192.0.2.10", true, 0).await;
        let quiet = |now| {
            let logins = &logins;
            async move { logins.asking("r", &digest(1), now).await.unwrap().quiet }
        };
        assert!(!quiet(59).await && quiet(60).await);
        assert!(logins.tell_again("r", &digest(1), 59).await.is_none());
        assert!(logins.tell_again("r", &digest(2), 60).await.is_none());
        let before = logins.asking("r", &digest(1), 60).await.unwrap();
        assert!(logins.tell_again("r", &digest(1), 60).await.is_some());
        assert!(logins.tell_again("r", &digest(1), 61).await.is_none());
        let after = logins.asking("r", &digest(1), 61).await.unwrap();
        assert_eq!(before.verification, after.verification);
        assert!(!after.quiet);
    }

    #[tokio::test]
    async fn the_servers_command_answers_once_for_what_it_listed() {
        let Lab { logins, audit } = lab();
        bo_asks(&logins, "r", "192.0.2.10", true, 0).await;
        bo_asks(&logins, "unlisted", "192.0.2.12", true, 0).await;
        let code = |id: &'static str| {
            let logins = &logins;
            async move { logins.asking(id, &digest(1), 0).await.unwrap().verification }
        };
        // The right code of a request that was not listed is a wrong one.
        let listed = ["r".to_string()];
        assert_eq!(
            logins
                .answer_locally(Some(&listed), &code("unlisted").await, 1)
                .await
                .unwrap_err(),
            DeviceError::Mismatch
        );
        assert_eq!(logins.waiting_now(1).await.len(), 1);
        assert!(
            logins.admit_locally("unlisted", None, 1).await.is_err(),
            "nothing is let in without its code"
        );
        let answered_code = code("unlisted").await;
        let answered = logins
            .answer_locally(None, &answered_code, 1)
            .await
            .unwrap();
        // The command decides what it answered, and no person called as the
        // audit log calls it.
        let mut namesake = approver(Role::Operator);
        namesake.principal.name = SERVER.to_string();
        let approve = Decision::Approve {
            role: Role::Member,
            remember: false,
            reads: Vec::new(),
        };
        assert_eq!(
            logins.decide(&namesake, "unlisted", approve, 1).await,
            Err(DeviceError::NotFound)
        );
        // Run again, as when nobody said whose the device is: the request is
        // still the command's, and nobody else's.
        assert!(logins.waiting_now(1).await.is_empty());
        assert_eq!(logins.waiting_locally(1).await.len(), 1);
        logins
            .answer_locally(None, &answered_code, 1)
            .await
            .unwrap();
        logins.admit_locally(&answered.id, None, 1).await.unwrap();
        // It gives a name before it collects anything.
        assert_eq!(
            logins
                .poll("unlisted", &digest(1), SessionKind::Browser, 2)
                .await
                .unwrap(),
            Poll::Founding {
                expires_at: 1 + REQUEST_TTL
            }
        );
        let ana = Principal {
            name: "ana".to_string(),
            role: Role::Operator,
        };
        assert!(logins
            .founded("unlisted", &digest(2), &ana, 4, 3)
            .await
            .is_err());
        logins
            .founded("unlisted", &digest(1), &ana, 4, 3)
            .await
            .unwrap();
        let Poll::Approved(grant) = logins
            .poll("unlisted", &digest(1), SessionKind::Browser, 9)
            .await
            .unwrap()
        else {
            panic!("approved");
        };
        assert_eq!((&grant.principal, grant.remember), (&ana, true));
        assert_eq!(grant.origin, "person:ana#4");
        let log = actions(&audit).await;
        let local: Vec<_> = log
            .iter()
            .filter(|(who, action, _)| who == SERVER && action == APPROVE_LOCAL_ACTION)
            .map(|(_, _, outcome)| outcome.as_str())
            .collect();
        assert_eq!(local, ["refused", "succeeded"]);
    }
}
