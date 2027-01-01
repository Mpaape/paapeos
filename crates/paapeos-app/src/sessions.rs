//! Sessions of people who signed in: opening, checking, renewing, ending and
//! revoking them, with every change recorded in the audit log.
//!
//! The front end proves who someone is (today, with an API token), makes up
//! the session's id and secret, and hands this use case only the secret's
//! digest; it never sees a secret. The rules (ADR 12):
//!
//! - A session that is not remembered lasts [`Policy::short`] from sign-in.
//!   A remembered one ends after [`Policy::idle`] without use, and after
//!   [`Policy::max`] in any case. Remembering is only offered when the
//!   store survives a restart.
//! - A browser's secret is replaced every [`ROTATE_EVERY`] seconds of use.
//!   The new secret is *pending* until it comes back; until then the old
//!   one keeps working, so an answer lost on the way signs nobody out. Once
//!   the new one is used, the old one is accepted for [`GRACE`] seconds
//!   more, for requests already on their way (another tab, a slow network).
//!   A program's credential ([`SessionKind::Device`]) is not replaced, and
//!   lasts as a remembered session does.
//! - A replaced secret that comes back after that means a copy of it is in
//!   other hands: the session is ended and the event audited.
//! - Signing out of a remembered browser, or leaving it unused for
//!   [`Policy::idle`], locks its session (ADR 86): it identifies nobody,
//!   and that browser alone opens it again, with a new secret, until
//!   [`Policy::max`] after it was opened. A revocation, an identity
//!   provider's logout and "forget this device" remove it.
//! - Every write names the version it read, and the store refuses a stale
//!   one, so two requests renewing at once cannot both win; the loser reads
//!   again and finds the other's work.
//! - A session approved from another device ends with the session that
//!   approved it when that one is found copied or is revoked, so a copied
//!   cookie cannot leave a credential of its own behind.
//! - One holder (one token's name) keeps at most [`MAX_PER_HOLDER`]
//!   sessions; beyond it, its own least recently used one is ended and
//!   recorded. When [`MAX_SESSIONS`] are open, a new session is refused:
//!   nobody's session is ended to make room for another holder's.

use crate::sso::{place_name, Recording, Refusals};
use crate::{ActionLimit, Admission, Throttle};
use paapeos_core::credentials::holder;
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::people::Own;
use paapeos_core::ports::{AuditLog, SessionStore};
use paapeos_core::session::{
    Approval, GraceSecret, IssuedSecret, SecretDigest, SecretMatch, SessionKind, SessionRecord,
    SessionSecrets,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The audit name of a sign-in.
pub const OPEN_ACTION: &str = "session.open";
/// The audit name of a sign-out.
pub const END_ACTION: &str = "session.end";
/// The audit name of a remembered session its holder signed out of, or left
/// unused too long: it is kept, and identifies nobody.
pub const LOCK_ACTION: &str = "session.lock";
/// The audit name of a locked session opened again on its own device.
pub const UNLOCK_ACTION: &str = "session.unlock";
/// The audit name of a session revoked by someone.
pub const REVOKE_ACTION: &str = "session.revoke";
/// The audit name of a session paapeOS refused and ended on its own: a
/// replaced secret came back, or the credential it was opened with changed.
pub const USE_ACTION: &str = "session.use";

/// Seconds between two writes of a session's last use.
pub const TOUCH_EVERY: u64 = 60;
/// Seconds of use after which a session's secret is replaced.
pub const ROTATE_EVERY: u64 = 15 * 60;
/// Seconds a replaced secret is still accepted after the new one was first
/// used; also how long a new secret may take to come back before it is
/// taken as lost and handed out again.
pub const GRACE: u64 = 60;
/// The audit name of a session ended to make room for a newer one of the
/// same holder.
pub const EVICT_ACTION: &str = "session.evict";
/// The most sessions kept at once; beyond it no session is opened.
pub const MAX_SESSIONS: usize = 1024;
/// The most sessions one holder (one token's name) keeps at once; beyond
/// it, the holder's own least recently used session is ended.
pub const MAX_PER_HOLDER: usize = 32;
/// How many times a renewal reads again after losing a race.
const ATTEMPTS: usize = 3;

/// How long sessions last (`[auth]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// How long a session lasts when the device is not remembered,
    /// counted from sign-in.
    pub short: Duration,
    /// How long a remembered session lasts without being used.
    pub idle: Duration,
    /// The longest a remembered session lasts, used or not.
    pub max: Duration,
}

impl Default for Policy {
    /// 12 hours; remembered: 30 days without use, 90 days at most.
    fn default() -> Policy {
        Policy {
            short: Duration::from_secs(12 * 3600),
            idle: Duration::from_secs(30 * 86_400),
            max: Duration::from_secs(90 * 86_400),
        }
    }
}

impl Policy {
    /// The last moment `record` may be kept, used or not: a remembered one
    /// is over [`Policy::max`] after it was opened, locked or not.
    #[must_use]
    pub fn limit(&self, record: &SessionRecord) -> u64 {
        let lasts = if record.remember {
            self.max
        } else {
            self.short
        };
        record.created_at.saturating_add(lasts.as_secs())
    }

    /// When `record` ends unless it is used again, under this policy. A
    /// locked one waits for its device until [`Policy::limit`].
    #[must_use]
    pub fn expiry(&self, record: &SessionRecord) -> u64 {
        if record.remember && record.locked_at.is_none() {
            let max = self.limit(record);
            let idle = record.last_used_at.saturating_add(self.idle.as_secs());
            max.min(idle)
        } else {
            self.limit(record)
        }
    }

    /// Whether `record` can be locked instead of removed at `now`: only a
    /// remembered browser's, within its limit.
    fn locks(&self, record: &SessionRecord, now: u64) -> bool {
        record.remember && record.kind == SessionKind::Browser && now < self.limit(record)
    }

    /// Whether `record` is over for good at `now`. A remembered browser's
    /// left unused too long is not, whether or not somebody looked at it
    /// since and locked it: its device may still open it again.
    fn is_over(&self, record: &SessionRecord, now: u64) -> bool {
        now >= self.ends_at(record) && (record.locked_at.is_some() || !self.locks(record, now))
    }

    /// Until when the browser keeps the cookie of `record`: as long as the
    /// session can be opened again there.
    #[must_use]
    pub fn kept_until(&self, record: &SessionRecord) -> u64 {
        if self.locks(record, record.last_used_at) {
            self.limit(record)
        } else {
            record.expires_at
        }
    }

    /// When `record` ends: the earlier of what was stored and what this
    /// policy says, so a shorter limit in the configuration applies to the
    /// sessions already open.
    fn ends_at(&self, record: &SessionRecord) -> u64 {
        record.expires_at.min(self.expiry(record))
    }
}

/// A session to open. The front end makes up its id and secret, and gives
/// only the secret's digest.
#[derive(Debug, Clone)]
pub struct NewSession {
    /// A random id, unique among sessions.
    pub id: String,
    /// The digest of the secret the device will present.
    pub secret: SecretDigest,
    /// Who proved who they are, with the role the session acts with.
    pub principal: Principal,
    /// What they proved it with (see [`SessionRecord::origin`]).
    pub origin: String,
    /// The role of that credential now: the session ends when it changes.
    pub origin_role: Role,
    /// What will hold the secret.
    pub kind: SessionKind,
    /// A rough name for the device; may be empty.
    pub device: String,
    /// The device that approved this one, when another device did.
    pub approved_from: Option<String>,
    /// The id of the session that approved this one, when another device
    /// did, or the origin of the API token that approved or invited it
    /// (see [`SessionRecord::approved_by`]).
    pub approved_by: Option<String>,
    /// What a program reads of its approver's own things (see
    /// [`SessionRecord::reads`]).
    pub reads: Vec<Own>,
    /// The approver's access generation, when they granted `reads` (see
    /// [`SessionRecord::owner_generation`]).
    pub owner_generation: Option<u64>,
    /// How it was let in, when somebody approved or invited it.
    pub approval: Option<Approval>,
    /// The approval that the password it is opened with came of (see
    /// [`SessionRecord::password_of`]).
    pub password_of: Option<String>,
    /// Whether all that said whose it is was a cookie (see
    /// [`SessionRecord::unproven`]).
    pub unproven: bool,
    /// The first day of the device that let this one in, or on which its
    /// password was chosen: no session older than that one ends to make room.
    pub first_day: Option<FirstDay>,
    /// Whether they asked to stay signed in on this device; a program's
    /// credential always is. Ignored when sessions do not survive a
    /// restart.
    pub remember: bool,
}

impl NewSession {
    /// A browser session opened with a credential whose holder and role
    /// are `principal`.
    #[must_use]
    pub fn browser(
        id: String,
        secret: SecretDigest,
        principal: Principal,
        origin: String,
        device: String,
        remember: bool,
    ) -> NewSession {
        NewSession {
            id,
            secret,
            origin_role: principal.role,
            principal,
            origin,
            kind: SessionKind::Browser,
            device,
            approved_from: None,
            approved_by: None,
            reads: Vec::new(),
            owner_generation: None,
            approval: None,
            password_of: None,
            unproven: false,
            first_day: None,
            remember,
        }
    }
}

/// Why a session use case could not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SessionError {
    /// The session store could not be read or written.
    Store(String),
    /// The change could not be written to the audit log. The message says
    /// whether it was carried out anyway.
    NotAudited(String),
    /// Too many sign-ins with one token in a short time; nothing was done.
    TooMany {
        /// When the caller may try again.
        retry_after: Duration,
    },
    /// [`MAX_SESSIONS`] sessions are open; nothing was done.
    Full,
    /// The session would act with more than its credential's role.
    NotAllowed,
    /// The caller's device was let in today, and the session is older than
    /// it; nothing was done.
    FirstDay(FirstDay),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::Store(message) | SessionError::NotAudited(message) => {
                f.write_str(message)
            }
            SessionError::TooMany { retry_after } => write!(
                f,
                "too many sign-ins in a short time: try again in {} s",
                retry_after.as_secs().max(1)
            ),
            SessionError::Full => write!(
                f,
                "sessions: {MAX_SESSIONS} sessions are open, the most this server keeps: revoke some on the Devices page"
            ),
            SessionError::NotAllowed => {
                f.write_str("sessions: a session may not act with more than its credential's role")
            }
            SessionError::FirstDay(day) => day.fmt(f),
        }
    }
}

impl std::error::Error for SessionError {}

fn store_error(error: impl std::fmt::Display) -> SessionError {
    SessionError::Store(format!("sessions: {error}"))
}

/// What a presented secret is worth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checked {
    /// A live session: the secret is its current one, the one just handed
    /// out, or the one just replaced.
    Valid(Box<SessionRecord>),
    /// No live session: an unknown id or secret, an expired session, or one
    /// just ended because a replaced secret came back.
    Invalid,
}

/// What a renewal wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renewal {
    /// Nothing: the session is gone, or nothing was due.
    Unchanged,
    /// The last use, and the confirmation of a new secret when it was the
    /// one presented. Nothing to send back.
    Recorded,
    /// The fresh secret is now the session's pending one: send it to the
    /// device, to keep until `expires_at` (unix seconds).
    Issued {
        /// Until when the browser keeps it ([`Policy::kept_until`]).
        expires_at: u64,
    },
}

/// What signing out did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignedOut {
    /// The session is gone: it was not a remembered browser's.
    Ended,
    /// It is locked, and its device keeps the fresh secret until
    /// `expires_at` (unix seconds). The secret it had opens nothing.
    Locked {
        /// When the session is over for good.
        expires_at: u64,
    },
}

/// What opening a locked session again found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unlocked {
    /// It is open: its device now holds the fresh secret.
    Open(Box<SessionRecord>),
    /// It was open already (the button pressed twice): nothing changed.
    Already,
    /// There is no such session for this secret, or it is over.
    Gone,
}

/// How long an approval can be undone, in seconds.
pub const UNDO_WITHIN: u64 = 24 * 3600;

/// How long a device let in by another one waits before it may admit
/// administrators or readers, end older sessions, change people or change
/// the certificates (ADR 86), in seconds.
pub const FIRST_DAY: u64 = 24 * 3600;

/// The first day of a device another one let in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstDay {
    /// When it was let in, in unix seconds.
    pub since: u64,
}

impl FirstDay {
    /// The first day of the device that holds `record`, while it lasts at
    /// `now`. None for a session opened with a proof of its holder's own (a
    /// token, the identity provider), and none for a device let in with a
    /// configured token for its holder or with the server's own command: whoever
    /// holds the token, or the server, needs no device.
    #[must_use]
    pub fn of(record: &SessionRecord, now: u64) -> Option<FirstDay> {
        // The id of a session has no colon; an origin does.
        let by_origin = record
            .approved_by
            .as_deref()
            .is_some_and(|by| by.contains(':'));
        let day = FirstDay {
            since: record.created_at,
        };
        (record.approved_from.is_some() && !by_origin && now < day.until()).then_some(day)
    }

    /// When it is over, in unix seconds.
    #[must_use]
    pub fn until(self) -> u64 {
        self.since.saturating_add(FIRST_DAY)
    }

    /// The day of the caller of the request running now, as the front end
    /// found it ([`crate::audit::AuditContext::with_first_day`]).
    #[must_use]
    pub fn of_caller() -> Option<FirstDay> {
        crate::audit::current().and_then(|context| context.first_day)
    }

    /// Refuses what a device may not do on its first day.
    ///
    /// # Errors
    ///
    /// The day, when the caller of this request is in it.
    pub fn over() -> Result<(), FirstDay> {
        FirstDay::of_caller().map_or(Ok(()), Err)
    }
}

impl std::fmt::Display for FirstDay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "this device was added today: use another device, or wait until {}",
            time::rfc3339(self.until())
        )
    }
}

/// The sessions use case, over a [`SessionStore`] and the audit log.
///
/// # Examples
///
/// ```
/// use paapeos_app::sessions::{Checked, NewSession, Policy, Sessions};
/// use paapeos_core::model::{Principal, Role};
/// use paapeos_core::session::SecretDigest;
/// use paapeos_store::MemoryStore;
/// use std::sync::Arc;
///
/// # tokio::runtime::Builder::new_current_thread().build()?.block_on(async {
/// let store = Arc::new(MemoryStore::default());
/// let sessions = Sessions::new(store.clone(), store, Policy::default(), false);
/// let secret = SecretDigest([7; 32]);
/// let phone = Principal { name: "phone".into(), role: Role::Operator };
/// let new = NewSession::browser(
///     "s1".into(),
///     secret,
///     phone,
///     "token:0011".into(),
///     String::new(),
///     false,
/// );
/// sessions.open(new, 1_000).await.unwrap();
/// assert!(matches!(sessions.check("s1", &secret, 1_001).await, Ok(Checked::Valid(_))));
/// assert_eq!(sessions.check("s1", &SecretDigest([8; 32]), 1_001).await, Ok(Checked::Invalid));
/// # });
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct Sessions {
    store: Arc<dyn SessionStore>,
    audit: Arc<dyn AuditLog>,
    policy: Policy,
    persistent: bool,
    limit: ActionLimit,
    throttle: Throttle,
    refusals: Mutex<Refusals>,
}

impl Sessions {
    /// Sessions kept in `store`, recorded in `audit`, lasting as `policy`
    /// says. `persistent` says whether the store survives a restart; only
    /// then are devices remembered.
    pub fn new(
        store: Arc<dyn SessionStore>,
        audit: Arc<dyn AuditLog>,
        policy: Policy,
        persistent: bool,
    ) -> Sessions {
        Sessions {
            store,
            audit,
            policy,
            persistent,
            limit: ActionLimit::default(),
            throttle: Throttle::default(),
            refusals: Mutex::default(),
        }
    }

    /// Records that somebody at `place` was refused at `now`: what they sent
    /// is no token, session or credential. Never what they sent. Within the
    /// limits of single sign-on ([`crate::sso::REFUSALS_PER_PLACE`],
    /// [`crate::sso::REFUSALS_IN_ALL`]): anyone can be refused, so without
    /// them anyone could fill the audit log.
    pub async fn refused(&self, place: &str, now: u64) {
        self.refused_for("the token is not valid", place, now).await;
    }

    /// The same of a name and a password (ADR 89), so that whoever reads the
    /// log knows on which page somebody stands.
    pub async fn refused_password(&self, place: &str, now: u64) {
        self.refused_for("the name or the password is not right", place, now)
            .await;
    }

    /// The same of a code of a second factor, after a password that was right
    /// (ADR 90).
    pub async fn refused_code(&self, place: &str, now: u64) {
        self.refused_for(
            "the password is right, and the code after it is not",
            place,
            now,
        )
        .await;
    }

    async fn refused_for(&self, why: &str, place: &str, now: u64) {
        let place = place_name(place);
        let admitted = self
            .refusals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .admit(&place, now);
        let reason = match admitted {
            Recording::Refusal => why.to_string(),
            Recording::Limit(reason) => reason,
            Recording::Nothing => return,
        };
        let refused = self.event(
            crate::device_login::ANONYMOUS,
            OPEN_ACTION,
            format!("sign-in from {place}"),
            AuditOutcome::Refused(reason),
            now,
        );
        // A refusal changes nothing, so it goes ahead even unrecorded.
        let _ = self.audit.record(refused).await;
    }

    /// How many sign-ins one token may make in a window; the default is
    /// [`ActionLimit::default`].
    #[must_use]
    pub fn with_limit(mut self, limit: ActionLimit) -> Sessions {
        self.limit = limit;
        self
    }

    /// How long sessions last.
    #[must_use]
    pub fn policy(&self) -> Policy {
        self.policy
    }

    /// Whether sessions survive a restart, so a device can be remembered.
    #[must_use]
    pub fn persistent(&self) -> bool {
        self.persistent
    }

    /// The session `id` as it is stored, live or not.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn session(&self, id: &str) -> Result<Option<SessionRecord>, SessionError> {
        self.store.session(id).await.map_err(store_error)
    }

    /// The session `id` if it is still live at `now`, without a secret:
    /// for something that already proved it holds the session and asks
    /// again while it lasts (an event stream). Reads only.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn live(&self, id: &str, now: u64) -> Result<Option<SessionRecord>, SessionError> {
        Ok(self
            .session(id)
            .await?
            .filter(|record| record.locked_at.is_none() && now < self.policy.ends_at(record)))
    }

    /// The session `id` unless it is over at `now`: one that is signed out,
    /// and waits for its device, is still there.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn kept(&self, id: &str, now: u64) -> Result<Option<SessionRecord>, SessionError> {
        Ok(self
            .session(id)
            .await?
            .filter(|record| !record.undone && !self.policy.is_over(record, now)))
    }

    /// Records that `record`, a live session just read, was used at `now`
    /// by something that does not present its secret (a pass to an
    /// application, ADR 85): its last use, at most every [`TOUCH_EVERY`]
    /// seconds. Its secret stays as it is.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn touch(&self, record: &SessionRecord, now: u64) -> Result<(), SessionError> {
        if now.saturating_sub(record.last_used_at) < TOUCH_EVERY {
            return Ok(());
        }
        let mut next = record.clone();
        next.last_used_at = now;
        next.expires_at = self.policy.expiry(&next);
        // Another write that came first recorded a use too, or ended it.
        self.store
            .save(&next, Some(record.version))
            .await
            .map(|_| ())
            .map_err(store_error)
    }

    /// Opens a session at `now` (unix seconds) and records the sign-in.
    ///
    /// Expired sessions are dropped first. When the holder already has
    /// [`MAX_PER_HOLDER`] sessions, its own least recently used one is ended,
    /// and recorded as [`EVICT_ACTION`].
    ///
    /// # Errors
    ///
    /// [`SessionError::NotAllowed`] for a role above the credential's, or
    /// one no person may hold (a machine of the pool never has a session);
    /// [`SessionError::TooMany`] beyond [`ActionLimit::burst`] sign-ins a
    /// window with one token (the first one over is recorded);
    /// [`SessionError::Full`] when [`MAX_SESSIONS`] sessions are open, or
    /// when the holder has too many and none is as young as the first day
    /// that this one came of ([`NewSession::first_day`]);
    /// [`SessionError::Store`] when the store fails; and
    /// [`SessionError::NotAudited`] when the sign-in, or a session ended
    /// to make room, cannot be recorded; the new session is then closed
    /// again.
    pub async fn open(&self, new: NewSession, now: u64) -> Result<SessionRecord, SessionError> {
        if new.principal.role > new.origin_role
            || !new.principal.role.for_people()
            || !new.origin_role.for_people()
        {
            return Err(SessionError::NotAllowed);
        }
        match self
            .throttle
            .admit(&new.principal.name, self.limit, Instant::now())
        {
            Admission::Allowed => {}
            Admission::FirstOver(retry_after) => {
                let refused = self.event(
                    &new.principal.name,
                    OPEN_ACTION,
                    "sign-in".to_string(),
                    AuditOutcome::Refused(format!(
                        "more than {} sign-ins in {} s: further attempts in this window are refused without being recorded",
                        self.limit.burst,
                        self.limit.window.as_secs()
                    )),
                    now,
                );
                self.audit.record(refused).await.map_err(|error| {
                    SessionError::NotAudited(format!("the refusal could not be recorded: {error}"))
                })?;
                return Err(SessionError::TooMany { retry_after });
            }
            Admission::Over(retry_after) => return Err(SessionError::TooMany { retry_after }),
        }
        self.lock_unused(now).await?;
        self.store.prune(now).await.map_err(store_error)?;
        let all = self.store.sessions().await.map_err(store_error)?;
        let mut own: Vec<&SessionRecord> = all
            .iter()
            .filter(|record| holder(&record.principal.name) == holder(&new.principal.name))
            .collect();
        let mut open = all.len();
        if own.len() >= MAX_PER_HOLDER {
            let too_many = own.len() + 1 - MAX_PER_HOLDER;
            if let Some(day) = new.first_day {
                own.retain(|record| record.created_at >= day.since);
            }
            if own.len() < too_many {
                return Err(SessionError::Full);
            }
            own.sort_by(|a, b| {
                a.last_used_at
                    .cmp(&b.last_used_at)
                    .then_with(|| a.id.cmp(&b.id))
            });
            for record in own.iter().take(too_many) {
                if self.store.remove(&record.id).await.map_err(store_error)? {
                    open -= 1;
                    let evicted = self.event(
                        &record.principal.name,
                        EVICT_ACTION,
                        describe(record),
                        AuditOutcome::Succeeded,
                        now,
                    );
                    self.audit.record(evicted).await.map_err(|error| {
                        SessionError::NotAudited(format!(
                            "a session was ended to make room for a new one, but this could not be recorded, so no session was opened: {error}"
                        ))
                    })?;
                }
            }
        }
        if open >= MAX_SESSIONS {
            return Err(SessionError::Full);
        }
        let mut record = SessionRecord {
            id: new.id,
            principal: new.principal,
            origin: new.origin,
            origin_role: new.origin_role,
            kind: new.kind,
            device: new.device,
            approved_from: new.approved_from,
            approved_by: new.approved_by,
            reads: new.reads,
            owner_generation: new.owner_generation,
            television: false,
            remember: (new.remember || new.kind == SessionKind::Device) && self.persistent,
            created_at: now,
            last_used_at: now,
            expires_at: 0,
            locked_at: None,
            reopened_at: None,
            approval: new.approval,
            password_of: new.password_of,
            unproven: new.unproven,
            undone: false,
            never_approves: false,
            secrets: SessionSecrets::new(new.secret, now),
            version: 0,
        };
        record.expires_at = self.policy.expiry(&record);
        if !self.store.save(&record, None).await.map_err(store_error)? {
            return Err(SessionError::Store(
                "sessions: a session with this id already exists".to_string(),
            ));
        }
        record.version = 1;
        let opened = self.event(
            &record.principal.name,
            OPEN_ACTION,
            describe(&record),
            AuditOutcome::Succeeded,
            now,
        );
        if let Err(error) = self.audit.record(opened).await {
            let _ = self.store.remove(&record.id).await;
            return Err(SessionError::NotAudited(format!(
                "the sign-in could not be recorded, so no session was opened: {error}"
            )));
        }
        Ok(record)
    }

    /// What the secret with digest `presented` is worth for the session
    /// `id` at `now`. Reads only, except that an expired session is
    /// removed, a remembered browser's left unused too long is locked, and a session whose replaced secret came back is ended and
    /// the event audited.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails, and
    /// [`SessionError::NotAudited`] when an ended session cannot be
    /// recorded (it is ended all the same).
    pub async fn check(
        &self,
        id: &str,
        presented: &SecretDigest,
        now: u64,
    ) -> Result<Checked, SessionError> {
        let Some(record) = self.store.session(id).await.map_err(store_error)? else {
            return Ok(Checked::Invalid);
        };
        if now >= self.policy.ends_at(&record) && !self.lock_if_unused(&record, now).await? {
            self.store.remove(id).await.map_err(store_error)?;
            return Ok(Checked::Invalid);
        }
        match record.secrets.classify(presented, now) {
            SecretMatch::Current | SecretMatch::Pending | SecretMatch::Previous
                if record.locked_at.is_some() || now >= self.policy.ends_at(&record) =>
            {
                Ok(Checked::Invalid)
            }
            SecretMatch::Current | SecretMatch::Pending | SecretMatch::Previous => {
                Ok(Checked::Valid(Box::new(record)))
            }
            SecretMatch::Retired => {
                self.refuse(
                    &record,
                    "a secret that had been replaced was presented again, so a copy of it is in other hands: the session is ended",
                    now,
                )
                .await?;
                Ok(Checked::Invalid)
            }
            SecretMatch::Unknown => Ok(Checked::Invalid),
        }
    }

    /// Records that the session `id` was used at `now` with the secret
    /// whose digest is `presented`: its last use, at most every
    /// [`TOUCH_EVERY`] seconds; the confirmation of a new secret; and,
    /// every [`ROTATE_EVERY`] seconds, a new pending secret, `fresh`, which
    /// the caller then sends to the device ([`Renewal::Issued`]).
    ///
    /// Call it only when the answer can carry the fresh secret to the
    /// device, and with `now` taken when the request arrived.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn renew(
        &self,
        id: &str,
        presented: &SecretDigest,
        fresh: &SecretDigest,
        now: u64,
    ) -> Result<Renewal, SessionError> {
        for _ in 0..ATTEMPTS {
            let Some(record) = self.store.session(id).await.map_err(store_error)? else {
                return Ok(Renewal::Unchanged);
            };
            if record.locked_at.is_some() || now >= self.policy.ends_at(&record) {
                return Ok(Renewal::Unchanged);
            }
            let Some((next, issued)) = advance(&record, presented, fresh, now, &self.policy) else {
                return Ok(Renewal::Unchanged);
            };
            if self
                .store
                .save(&next, Some(record.version))
                .await
                .map_err(store_error)?
            {
                return Ok(if issued {
                    Renewal::Issued {
                        expires_at: self.policy.kept_until(&next),
                    }
                } else {
                    Renewal::Recorded
                });
            }
            // Another request wrote first: read what it did and decide again.
        }
        Ok(Renewal::Unchanged)
    }

    /// Ends the session `id` because its holder signed out, and records it.
    /// Returns whether there was such a session.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails, and
    /// [`SessionError::NotAudited`] when the sign-out cannot be recorded
    /// (the session is ended all the same).
    pub async fn end(&self, id: &str, now: u64) -> Result<bool, SessionError> {
        let Some(record) = self.store.session(id).await.map_err(store_error)? else {
            return Ok(false);
        };
        self.store.remove(id).await.map_err(store_error)?;
        let ended = self.event(
            &record.principal.name,
            END_ACTION,
            describe(&record),
            AuditOutcome::Succeeded,
            now,
        );
        self.audit.record(ended).await.map_err(|error| {
            SessionError::NotAudited(format!(
                "signed out, but the sign-out could not be recorded: {error}"
            ))
        })?;
        Ok(true)
    }

    /// Signs the holder of the session `id` out of its device: a remembered
    /// browser's session is locked, and `fresh` becomes its only secret, so
    /// that a copy of the one it had opens nothing; any other is ended.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails (the session is then as
    /// it was), and [`SessionError::NotAudited`] when it cannot be recorded
    /// (it is locked or ended all the same).
    pub async fn sign_out(
        &self,
        id: &str,
        fresh: &SecretDigest,
        now: u64,
    ) -> Result<SignedOut, SessionError> {
        for _ in 0..ATTEMPTS {
            let Some(record) = self.store.session(id).await.map_err(store_error)? else {
                return Ok(SignedOut::Ended);
            };
            if !self.policy.locks(&record, now) {
                break;
            }
            let mut next = replaced(&record, fresh, now);
            next.locked_at = Some(now);
            next.expires_at = self.policy.expiry(&next);
            if self.save_over(&next, &record).await? {
                self.told(LOCK_ACTION, &next, now).await?;
                return Ok(SignedOut::Locked {
                    expires_at: next.expires_at,
                });
            }
        }
        self.end(id, now).await?;
        Ok(SignedOut::Ended)
    }

    /// The locked session `id`, for the device that presents the secret whose
    /// digest is `presented`: what its sign-in page says. It identifies
    /// nobody. A replaced secret that comes back ends it, as everywhere.
    ///
    /// # Errors
    ///
    /// As [`Sessions::check`].
    pub async fn locked(
        &self,
        id: &str,
        presented: &SecretDigest,
        now: u64,
    ) -> Result<Option<SessionRecord>, SessionError> {
        // It locks one left unused, and ends one whose old secret came back.
        self.check(id, presented, now).await?;
        Ok(self.session(id).await?.filter(|record| {
            record.locked_at.is_some()
                && !record.undone
                && now < self.policy.ends_at(record)
                && holds(record, presented, now)
        }))
    }

    /// Opens the locked session `id` again on the device that presents the
    /// secret whose digest is `presented`; `fresh` replaces it. Never past
    /// [`Policy::limit`]. The front end asks first whether the credential it
    /// was opened with still holds.
    ///
    /// # Errors
    ///
    /// [`SessionError::TooMany`] beyond the sign-ins allowed;
    /// [`SessionError::Store`] when the store fails; and
    /// [`SessionError::NotAudited`] when it cannot be recorded: the session
    /// is then locked again.
    pub async fn unlock(
        &self,
        id: &str,
        presented: &SecretDigest,
        fresh: &SecretDigest,
        now: u64,
    ) -> Result<Unlocked, SessionError> {
        for _ in 0..ATTEMPTS {
            if let Checked::Valid(_) = self.check(id, presented, now).await? {
                return Ok(Unlocked::Already);
            }
            let Some(record) = self.locked(id, presented, now).await? else {
                return Ok(Unlocked::Gone);
            };
            match self
                .throttle
                .admit(&record.principal.name, self.limit, Instant::now())
            {
                Admission::Allowed => {}
                Admission::FirstOver(retry_after) | Admission::Over(retry_after) => {
                    return Err(SessionError::TooMany { retry_after })
                }
            }
            let mut next = record.clone();
            if next.secrets.classify(presented, now) == SecretMatch::Pending {
                // Its device was given this one in the last answer it had.
                let old = next.secrets.current;
                next.secrets.retire(old);
                next.secrets.current = *presented;
                next.secrets.pending = None;
            }
            let mut next = replaced(&next, fresh, now);
            next.locked_at = None;
            next.reopened_at = Some(now);
            next.last_used_at = now.max(record.last_used_at);
            next.expires_at = self.policy.expiry(&next);
            if !self.save_over(&next, &record).await? {
                continue;
            }
            next.version = record.version + 1;
            if let Err(error) = self.told(UNLOCK_ACTION, &next, now).await {
                let mut back = next.clone();
                back.locked_at = record.locked_at;
                back.reopened_at = record.reopened_at;
                back.expires_at = record.expires_at;
                let _ = self.save_over(&back, &next).await;
                return Err(error);
            }
            return Ok(Unlocked::Open(Box::new(next)));
        }
        Ok(Unlocked::Gone)
    }

    /// The devices let in within the last day that `viewer` may see at `now`,
    /// the newest first, each with who let it in: what can still be undone.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn let_in(
        &self,
        viewer: &Principal,
        now: u64,
    ) -> Result<Vec<SessionRecord>, SessionError> {
        let mut found = self.list(viewer, now).await?;
        found.retain(|record| {
            record.approval.is_some() && now.saturating_sub(record.created_at) < UNDO_WITHIN
        });
        found.sort_by_key(|record| std::cmp::Reverse(record.created_at));
        Ok(found)
    }

    /// Takes back the approval `approval`, given within the last day, for
    /// `by`, who must be allowed to see the device ([`Sessions::list`]): its
    /// session ends, and what it approved in turn. A browser's is kept for a
    /// day, identifying nobody, so that its own page can say so
    /// ([`Sessions::undone`]). Returns what ended, or `None` when there is
    /// nothing to undo.
    ///
    /// # Errors
    ///
    /// As [`Sessions::revoke`].
    pub async fn undo(
        &self,
        by: &Principal,
        approval: &str,
        now: u64,
    ) -> Result<Option<SessionRecord>, SessionError> {
        let named = |record: &SessionRecord| {
            record
                .approval
                .as_ref()
                .is_some_and(|given| given.id == approval)
        };
        let Some(record) = self.let_in(by, now).await?.into_iter().find(named) else {
            return Ok(None);
        };
        // Ended as a revocation is, with its audit and what it approved.
        match self
            .revoke(by, &record.id, now)
            .await?
            .map(|done| done.outcome)
        {
            None => return Ok(None),
            Some(AuditOutcome::Failed(why)) => return Err(SessionError::Store(why)),
            Some(_) => {}
        }
        if record.kind == SessionKind::Browser {
            let mut kept = record.clone();
            kept.undone = true;
            kept.locked_at = Some(now);
            kept.expires_at = now.saturating_add(UNDO_WITHIN);
            self.store.save(&kept, None).await.map_err(store_error)?;
        }
        Ok(Some(record))
    }

    /// The session `id` whose approval was undone, for the browser that
    /// presents its secret. `told` forgets it: it is said once.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn undone(
        &self,
        id: &str,
        presented: &SecretDigest,
        now: u64,
        told: bool,
    ) -> Result<Option<SessionRecord>, SessionError> {
        let Some(record) = self.session(id).await? else {
            return Ok(None);
        };
        let its = matches!(
            record.secrets.classify(presented, now),
            SecretMatch::Current | SecretMatch::Pending | SecretMatch::Previous
        );
        if !record.undone || !its {
            return Ok(None);
        }
        if told {
            self.store.remove(id).await.map_err(store_error)?;
        }
        Ok(Some(record))
    }

    /// Whether the device that holds the session `id` answers requests, as
    /// its holder wants.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn set_never_approves(&self, id: &str, never: bool) -> Result<(), SessionError> {
        for _ in 0..ATTEMPTS {
            let Some(record) = self.session(id).await? else {
                return Ok(());
            };
            let mut next = record.clone();
            next.never_approves = never;
            if record.never_approves == never || self.save_over(&next, &record).await? {
                return Ok(());
            }
        }
        Err(SessionError::Store(
            "sessions: it was written by others at once: try again".to_string(),
        ))
    }

    /// Locks `record` when it is a remembered browser's left unused too long.
    /// Its secret stays: no answer can carry another one to the device.
    /// Returns whether it is locked now.
    async fn lock_if_unused(&self, record: &SessionRecord, now: u64) -> Result<bool, SessionError> {
        if record.locked_at.is_some() || !self.policy.locks(record, now) {
            return Ok(false);
        }
        let mut next = record.clone();
        next.locked_at = Some(now);
        next.expires_at = self.policy.expiry(&next);
        // Whoever wrote first decided: the next request reads it.
        if self.save_over(&next, record).await? {
            self.told(LOCK_ACTION, &next, now).await?;
        }
        Ok(true)
    }

    /// Locks every remembered browser's session left unused too long, before
    /// what is over is removed.
    async fn lock_unused(&self, now: u64) -> Result<(), SessionError> {
        for record in self.store.sessions().await.map_err(store_error)? {
            if now >= self.policy.ends_at(&record) {
                self.lock_if_unused(&record, now).await?;
            }
        }
        Ok(())
    }

    /// Writes `next` over `record`; `false` when somebody wrote meanwhile.
    async fn save_over(
        &self,
        next: &SessionRecord,
        record: &SessionRecord,
    ) -> Result<bool, SessionError> {
        self.store
            .save(next, Some(record.version))
            .await
            .map_err(store_error)
    }

    /// Records that the holder of `record` did `action` on their own device.
    async fn told(
        &self,
        action: &str,
        record: &SessionRecord,
        now: u64,
    ) -> Result<(), SessionError> {
        let event = self.event(
            &record.principal.name,
            action,
            describe(record),
            AuditOutcome::Succeeded,
            now,
        );
        self.audit.record(event).await.map_err(|error| {
            SessionError::NotAudited(format!("{action} could not be recorded: {error}"))
        })
    }

    /// Ends `record` because it may no longer be used, with the `reason`,
    /// and records it as a refusal of the session's holder. The front end
    /// calls it when the credential the session was opened with is gone or
    /// changed.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails, and
    /// [`SessionError::NotAudited`] when the refusal cannot be recorded
    /// (the session is ended all the same).
    pub async fn refuse(
        &self,
        record: &SessionRecord,
        reason: &str,
        now: u64,
    ) -> Result<(), SessionError> {
        if !self.store.remove(&record.id).await.map_err(store_error)? {
            // Another request ended it first, and recorded why.
            return Ok(());
        }
        let refused = self.event(
            &record.principal.name,
            USE_ACTION,
            describe(record),
            AuditOutcome::Refused(reason.to_string()),
            now,
        );
        let recorded = self.audit.record(refused).await.map_err(|error| {
            SessionError::NotAudited(format!(
                "the session was ended, but this could not be recorded: {error}"
            ))
        });
        // Recorded or not, what it approved does not outlive it.
        let approved = self.end_approved_by(&record.id, now).await;
        recorded.and(approved)
    }

    /// Ends every session that `id` approved, and those they approved in
    /// turn, each recorded as a refusal of its holder.
    async fn end_approved_by(&self, id: &str, now: u64) -> Result<(), SessionError> {
        let mut ended = vec![id.to_string()];
        let mut unrecorded = None;
        while let Some(approver) = ended.pop() {
            let approved: Vec<SessionRecord> = self
                .store
                .sessions()
                .await
                .map_err(store_error)?
                .into_iter()
                .filter(|record| record.approved_by.as_deref() == Some(approver.as_str()))
                .collect();
            for record in approved {
                if !self.store.remove(&record.id).await.map_err(store_error)? {
                    continue;
                }
                let refused = self.event(
                    &record.principal.name,
                    USE_ACTION,
                    describe(&record),
                    AuditOutcome::Refused(format!(
                        "the session that approved it ({approver}) was ended because it was copied or revoked: the sessions it approved end with it"
                    )),
                    now,
                );
                if let Err(error) = self.audit.record(refused).await {
                    unrecorded = Some(error);
                }
                ended.push(record.id);
            }
        }
        match unrecorded {
            None => Ok(()),
            Some(error) => Err(SessionError::NotAudited(format!(
                "the sessions it approved were ended, but this could not be recorded: {error}"
            ))),
        }
    }

    /// Ends every session `matches` selects, because `by` said so (an
    /// identity provider that signed the person out, for example), and
    /// records each one as ended by `by` with the `reason`. What each of them
    /// had approved ends with it, as when it is revoked. Returns how many
    /// were selected and ended.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails, and
    /// [`SessionError::NotAudited`] when an ending cannot be recorded (the
    /// sessions are ended all the same).
    pub async fn end_where(
        &self,
        matches: impl Fn(&SessionRecord) -> bool,
        by: &str,
        reason: &str,
        now: u64,
    ) -> Result<usize, SessionError> {
        let chosen: Vec<SessionRecord> = self
            .store
            .sessions()
            .await
            .map_err(store_error)?
            .into_iter()
            // One undone is over already, and waits only to say so.
            .filter(|record| !record.undone && matches(record))
            .collect();
        let mut ended = Vec::new();
        let mut unrecorded = None;
        for record in chosen {
            if !self.store.remove(&record.id).await.map_err(store_error)? {
                continue;
            }
            let target = format!(
                "{} of {}: {reason}",
                describe(&record),
                record.principal.name
            );
            let event = self.event(by, END_ACTION, target, AuditOutcome::Succeeded, now);
            if let Err(error) = self.audit.record(event).await {
                unrecorded = Some(error.to_string());
            }
            ended.push(record.id);
        }
        // Once they are all gone: some had approved others of them.
        for id in &ended {
            match self.end_approved_by(id, now).await {
                Err(SessionError::NotAudited(error)) => unrecorded = Some(error),
                done => done?,
            }
        }
        let ended = ended.len();
        match unrecorded {
            Some(error) => Err(SessionError::NotAudited(format!(
                "{ended} sessions were ended, but not every ending could be recorded: {error}"
            ))),
            None => Ok(ended),
        }
    }

    /// The sessions `viewer` may see at `now`, most recently used first, those
    /// that are signed out and may be opened again on their device included:
    /// every session for an operator; for anyone else, the sessions
    /// opened with the viewer's own token that act with no more than the
    /// viewer's role.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn list(
        &self,
        viewer: &Principal,
        now: u64,
    ) -> Result<Vec<SessionRecord>, SessionError> {
        let mut visible: Vec<SessionRecord> = self
            .store
            .sessions()
            .await
            .map_err(store_error)?
            .into_iter()
            .filter(|record| {
                !record.undone && !self.policy.is_over(record, now) && may_see(viewer, record)
            })
            .map(|mut record| {
                // Left unused too long, and nobody has locked it yet.
                let ended = self.policy.ends_at(&record);
                if record.locked_at.is_none() && now >= ended {
                    record.locked_at = Some(ended);
                    record.expires_at = self.policy.expiry(&record);
                }
                record
            })
            .collect();
        visible.sort_by(|a, b| {
            b.last_used_at
                .cmp(&a.last_used_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(visible)
    }

    /// Ends every session `by` may see that is left behind at `now` (see
    /// [`paapeos_core::session::left_behind`]), except `keep`, the one that
    /// asks. Each is revoked and audited as [`Sessions::revoke`] does; returns
    /// how many were ended.
    ///
    /// # Errors
    ///
    /// As [`Sessions::revoke`], and [`SessionError::Store`] when the list
    /// cannot be read.
    pub async fn revoke_idle(
        &self,
        by: &Principal,
        keep: Option<&str>,
        now: u64,
    ) -> Result<usize, SessionError> {
        let ids: Vec<String> = self
            .list(by, now)
            .await?
            .into_iter()
            .filter(|record| keep != Some(record.id.as_str()))
            .filter(|record| paapeos_core::session::left_behind(record.last_used_at, now))
            .map(|record| record.id)
            .collect();
        let mut ended = 0;
        for id in ids {
            if self.revoke(by, &id, now).await?.is_some() {
                ended += 1;
            }
        }
        Ok(ended)
    }

    /// The live sessions of televisions at `now`, most recently used first,
    /// whoever signed in there: who may send something to one is for the use
    /// case that asks.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn televisions(&self, now: u64) -> Result<Vec<SessionRecord>, SessionError> {
        let mut found: Vec<SessionRecord> = self
            .store
            .sessions()
            .await
            .map_err(store_error)?
            .into_iter()
            .filter(|record| {
                record.television && record.locked_at.is_none() && now < self.policy.ends_at(record)
            })
            .collect();
        found.sort_by(|a, b| {
            b.last_used_at
                .cmp(&a.last_used_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(found)
    }

    /// Remembers that the session `id` is a television's application. Writes
    /// once: a session that is one stays one.
    ///
    /// # Errors
    ///
    /// [`SessionError::Store`] when the store fails.
    pub async fn mark_television(&self, id: &str) -> Result<(), SessionError> {
        for _ in 0..ATTEMPTS {
            let Some(mut record) = self.store.session(id).await.map_err(store_error)? else {
                return Ok(());
            };
            if record.television {
                return Ok(());
            }
            record.television = true;
            let version = record.version;
            if self
                .store
                .save(&record, Some(version))
                .await
                .map_err(store_error)?
            {
                return Ok(());
            }
        }
        // Whoever wrote each time is this same device: it asks again soon.
        Ok(())
    }

    /// Revokes the session `id` for `by`, who must be allowed to see it
    /// ([`Sessions::list`]), and the sessions it approved. The request is
    /// recorded before the session is removed, then the result. Returns the
    /// last event, or `None` when `by` sees no live session with that id
    /// (nothing is recorded then).
    ///
    /// # Errors
    ///
    /// [`SessionError::FirstDay`] when the caller's own device was let in
    /// today and the session is older; [`SessionError::Store`] when the store fails, and
    /// [`SessionError::NotAudited`] when an event cannot be recorded. If
    /// the request cannot be recorded, nothing is done.
    pub async fn revoke(
        &self,
        by: &Principal,
        id: &str,
        now: u64,
    ) -> Result<Option<AuditEvent>, SessionError> {
        let Some(record) = self.store.session(id).await.map_err(store_error)? else {
            return Ok(None);
        };
        if record.undone || self.policy.is_over(&record, now) || !may_see(by, &record) {
            return Ok(None);
        }
        let target = format!("{} of {}", describe(&record), record.principal.name);
        let event = |outcome| self.event(&by.name, REVOKE_ACTION, target.clone(), outcome, now);
        if let Some(day) = FirstDay::of_caller().filter(|day| record.created_at < day.since) {
            let refused = event(AuditOutcome::Refused(day.to_string()));
            // A refusal changes nothing, so it goes ahead even unrecorded.
            let _ = self.audit.record(refused).await;
            return Err(SessionError::FirstDay(day));
        }
        self.audit
            .record(event(AuditOutcome::Requested))
            .await
            .map_err(|error| {
                SessionError::NotAudited(format!(
                    "the request could not be recorded, so nothing was done: {error}"
                ))
            })?;
        let outcome = match self.store.remove(id).await {
            Ok(_) => AuditOutcome::Succeeded,
            Err(error) => AuditOutcome::Failed(error.to_string()),
        };
        let removed = outcome == AuditOutcome::Succeeded;
        let done = event(outcome);
        let recorded = self.audit.record(done.clone()).await.map_err(|error| {
            SessionError::NotAudited(format!(
                "the revocation {} but its result could not be recorded: {error}",
                done.outcome.slug()
            ))
        });
        if removed {
            // Recorded or not, what it approved does not outlive it.
            self.end_approved_by(id, now).await?;
        }
        recorded.map(|()| Some(done))
    }

    fn event(
        &self,
        actor: &str,
        action: &str,
        target: String,
        outcome: AuditOutcome,
        now: u64,
    ) -> AuditEvent {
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
}

/// Whether `viewer` may see and revoke `record`: an operator any session,
/// a viewer or a member the sessions of their own token (theirs, and the
/// programs they approved, `<name>/<program>`) that act with no more than
/// their role (a device approved as a viewer does not reach the operator
/// sessions of the token that approved it), and nobody else: a machine of
/// the pool sees no session, not even one that bears its name.
fn may_see(viewer: &Principal, record: &SessionRecord) -> bool {
    viewer.role.may_act()
        || (viewer.role.for_people()
            && holder(&viewer.name) == holder(&record.principal.name)
            && record.principal.role.for_people()
            && record.principal.role <= viewer.role)
}

/// The session as the audit log names it: its kind, id and device.
pub(crate) fn describe(record: &SessionRecord) -> String {
    let what = match record.kind {
        SessionKind::Device => "device credential",
        _ => "session",
    };
    let device: String = record.device.chars().take(60).collect();
    let reads = crate::credentials::reading(holder(&record.principal.name), &record.reads);
    if device.is_empty() {
        format!("{what} {}{reads}", record.id)
    } else {
        format!("{what} {} ({device}){reads}", record.id)
    }
}

/// Whether `presented` is what the device of the locked `record` holds: its
/// secret, or the one the last answer before it was left unused gave it.
#[must_use]
pub fn holds(record: &SessionRecord, presented: &SecretDigest, now: u64) -> bool {
    matches!(
        record.secrets.classify(presented, now),
        SecretMatch::Current | SecretMatch::Pending
    )
}

/// `record` with `fresh` in place of its secret at `now`. The old one is
/// accepted no more than the time of requests already on their way, and
/// ends the session when it comes back later.
fn replaced(record: &SessionRecord, fresh: &SecretDigest, now: u64) -> SessionRecord {
    let mut next = record.clone();
    let secrets = &mut next.secrets;
    if let Some(pending) = secrets.pending.take() {
        secrets.retire(pending.digest);
    }
    let old = secrets.current;
    secrets.retire(old);
    secrets.previous = Some(GraceSecret {
        digest: old,
        until: now.saturating_add(GRACE),
    });
    secrets.current = *fresh;
    secrets.current_since = now;
    next
}

/// The session after a request that presented `presented` at `now`, and
/// whether `fresh` was handed out; `None` when nothing is to be written.
fn advance(
    record: &SessionRecord,
    presented: &SecretDigest,
    fresh: &SecretDigest,
    now: u64,
    policy: &Policy,
) -> Option<(SessionRecord, bool)> {
    let mut next = record.clone();
    let touch_due = now.saturating_sub(record.last_used_at) >= TOUCH_EVERY;
    let issued = match record.secrets.classify(presented, now) {
        SecretMatch::Pending => {
            // The new secret came back: it is current now, and the old one
            // is accepted a little longer, for requests on their way.
            let secrets = &mut next.secrets;
            let old = secrets.current;
            secrets.retire(old);
            secrets.previous = Some(GraceSecret {
                digest: old,
                until: now.saturating_add(GRACE),
            });
            secrets.current = *presented;
            secrets.current_since = now;
            secrets.pending = None;
            false
        }
        SecretMatch::Current => {
            let pending = record.secrets.pending;
            // A secret handed out and not back after the grace period was
            // lost on the way (or reached someone else, who is found out if
            // they use it).
            let lost = pending.is_some_and(|pending| now.saturating_sub(pending.at) >= GRACE);
            // A program keeps its credential: only a browser's is replaced.
            let due = record.kind == SessionKind::Browser
                && pending.is_none()
                && now.saturating_sub(record.secrets.current_since) >= ROTATE_EVERY;
            if lost || due {
                if let Some(lost) = next.secrets.pending.take() {
                    next.secrets.retire(lost.digest);
                }
                next.secrets.pending = Some(IssuedSecret {
                    digest: *fresh,
                    at: now,
                });
                true
            } else if touch_due {
                false
            } else {
                return None;
            }
        }
        SecretMatch::Previous if touch_due => false,
        SecretMatch::Previous | SecretMatch::Retired | SecretMatch::Unknown => return None,
    };
    next.last_used_at = now.max(record.last_used_at);
    next.expires_at = policy.expiry(&next);
    Some((next, issued))
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::async_trait;
    use paapeos_core::ports::ProviderResult;
    use paapeos_store::MemoryStore;

    const DAY: u64 = 86_400;

    fn digest(byte: u8) -> SecretDigest {
        SecretDigest([byte; 32])
    }

    fn phone() -> Principal {
        Principal {
            name: "phone".to_string(),
            role: Role::Operator,
        }
    }

    fn tv() -> Principal {
        Principal {
            name: "tv".to_string(),
            role: Role::Viewer,
        }
    }

    fn new(id: &str, secret: u8, principal: Principal, remember: bool) -> NewSession {
        NewSession::browser(
            id.to_string(),
            digest(secret),
            principal,
            "token:0011".to_string(),
            "Firefox · Android".to_string(),
            remember,
        )
    }

    fn record(id: &str, last_used_at: u64, expires_at: u64) -> SessionRecord {
        SessionRecord {
            id: id.to_string(),
            principal: phone(),
            origin: String::new(),
            origin_role: Role::Operator,
            kind: SessionKind::Browser,
            device: String::new(),
            approved_from: None,
            approved_by: None,
            reads: Vec::new(),
            owner_generation: None,
            television: false,
            remember: false,
            created_at: 0,
            last_used_at,
            expires_at,
            locked_at: None,
            reopened_at: None,
            approval: None,
            password_of: None,
            unproven: false,
            undone: false,
            never_approves: false,
            secrets: SessionSecrets::new(digest(1), 0),
            version: 0,
        }
    }

    struct Lab {
        store: Arc<MemoryStore>,
        sessions: Sessions,
    }

    fn lab(persistent: bool) -> Lab {
        let store = Arc::new(MemoryStore::default());
        let sessions = Sessions::new(store.clone(), store.clone(), Policy::default(), persistent);
        Lab { store, sessions }
    }

    async fn actions(store: &MemoryStore) -> Vec<(String, String)> {
        AuditLog::recent(store, 100)
            .await
            .unwrap()
            .into_iter()
            .rev()
            .map(|event| (event.action, event.outcome.slug().to_string()))
            .collect()
    }

    fn valid(checked: &Checked) -> bool {
        matches!(checked, Checked::Valid(_))
    }

    #[tokio::test]
    async fn a_short_session_ends_after_its_hours_whatever_its_use() {
        let lab = lab(true);
        let record = lab
            .sessions
            .open(new("s", 1, phone(), false), 0)
            .await
            .unwrap();
        assert!(!record.remember);
        assert_eq!(record.expires_at, 12 * 3600);
        assert!(valid(
            &lab.sessions.check("s", &digest(1), 3600).await.unwrap()
        ));
        lab.sessions
            .renew("s", &digest(1), &digest(2), 3600)
            .await
            .unwrap();
        let later = lab.store.session("s").await.unwrap().unwrap();
        assert_eq!(later.expires_at, 12 * 3600, "use does not extend it");
        assert_eq!(
            lab.sessions
                .check("s", &digest(1), 12 * 3600)
                .await
                .unwrap(),
            Checked::Invalid
        );
        assert!(lab.store.session("s").await.unwrap().is_none(), "removed");
    }

    #[tokio::test]
    async fn a_remembered_session_slides_with_use_up_to_its_limit() {
        let lab = lab(true);
        let record = lab
            .sessions
            .open(new("s", 1, phone(), true), 0)
            .await
            .unwrap();
        assert!(record.remember);
        assert_eq!(record.expires_at, 30 * DAY);
        // Used every 20 days, with the secret it was last given.
        let mut secret = digest(1);
        let mut fresh = 10u8;
        let mut day = 0;
        while day + 20 < 90 {
            day += 20;
            let now = day * DAY;
            assert!(
                valid(&lab.sessions.check("s", &secret, now).await.unwrap()),
                "day {day}"
            );
            let renewal = lab
                .sessions
                .renew("s", &secret, &digest(fresh), now)
                .await
                .unwrap();
            assert!(matches!(renewal, Renewal::Issued { .. }), "day {day}");
            // The device presents the new secret on its next request.
            lab.sessions
                .renew("s", &digest(fresh), &digest(0), now + 1)
                .await
                .unwrap();
            secret = digest(fresh);
            fresh += 1;
        }
        let stored = lab.store.session("s").await.unwrap().unwrap();
        assert_eq!(stored.expires_at, 90 * DAY, "the absolute limit caps it");
        assert_eq!(
            lab.sessions.check("s", &secret, 90 * DAY).await.unwrap(),
            Checked::Invalid
        );
    }

    #[tokio::test]
    async fn a_remembered_session_ends_after_its_idle_time() {
        let lab = lab(true);
        lab.sessions
            .open(new("s", 1, phone(), true), 0)
            .await
            .unwrap();
        assert!(valid(
            &lab.sessions
                .check("s", &digest(1), 30 * DAY - 1)
                .await
                .unwrap()
        ));
        assert_eq!(
            lab.sessions.check("s", &digest(1), 30 * DAY).await.unwrap(),
            Checked::Invalid
        );
    }

    /// The television somebody watched yesterday is not left behind.
    #[tokio::test]
    async fn ending_what_was_left_behind_keeps_what_is_used() {
        let lab = lab(true);
        for (id, secret, at) in [("asks", 1, 0), ("old", 2, 0), ("used", 3, 6 * DAY)] {
            let opened = lab.sessions.open(new(id, secret, phone(), true), at).await;
            opened.unwrap();
        }
        let by = phone();
        let ended = lab.sessions.revoke_idle(&by, Some("asks"), 8 * DAY).await;
        assert_eq!(ended.unwrap(), 1);
        let left = lab.sessions.list(&phone(), 8 * DAY).await.unwrap();
        let left: Vec<&str> = left.iter().map(|record| record.id.as_str()).collect();
        assert_eq!(left, ["used", "asks"]);
    }

    #[tokio::test]
    async fn signing_out_of_a_remembered_browser_locks_it_and_it_opens_again_there() {
        let lab = lab(true);
        let remembered = new("s", 1, phone(), true);
        lab.sessions.open(remembered, 0).await.unwrap();
        // A copy of its cookie was taken: secret 1.
        let out = lab.sessions.sign_out("s", &digest(2), DAY).await.unwrap();
        assert_eq!(
            out,
            SignedOut::Locked {
                expires_at: 90 * DAY
            }
        );
        // It identifies nobody, with either secret, and is renewed by none.
        for secret in [1, 2] {
            let checked = lab.sessions.check("s", &digest(secret), DAY + 1).await;
            assert_eq!(checked, Ok(Checked::Invalid), "{secret}");
        }
        assert_eq!(lab.sessions.live("s", DAY + 1).await.unwrap(), None);
        let renewed = lab
            .sessions
            .renew("s", &digest(2), &digest(9), DAY + 1)
            .await;
        assert_eq!(renewed, Ok(Renewal::Unchanged));
        // Its holder and the operators still see it, as signed out.
        let listed = lab.sessions.list(&phone(), DAY + 1).await.unwrap();
        assert!(listed[0].info(false).signed_out);

        // The device comes back, days after the idle time.
        let back = 60 * DAY;
        let seen = lab.sessions.locked("s", &digest(2), back).await.unwrap();
        assert_eq!(seen.unwrap().device, "Firefox · Android");
        let opened = lab.sessions.unlock("s", &digest(2), &digest(3), back).await;
        assert!(matches!(opened, Ok(Unlocked::Open(_))), "{opened:?}");
        assert!(valid(
            &lab.sessions.check("s", &digest(3), back + 1).await.unwrap()
        ));
        // Pressed twice: the first answer holds.
        let twice = lab
            .sessions
            .unlock("s", &digest(2), &digest(4), back + 1)
            .await;
        assert_eq!(twice, Ok(Unlocked::Already));
        // The total is counted from the day it was let in.
        let stored = lab.store.session("s").await.unwrap().unwrap();
        assert_eq!((stored.created_at, stored.expires_at), (0, 90 * DAY));
        assert_eq!(
            actions(&lab.store).await,
            [OPEN_ACTION, LOCK_ACTION, UNLOCK_ACTION].map(|a| (a.into(), "succeeded".into()))
        );
    }

    #[tokio::test]
    async fn a_copy_of_the_cookie_from_before_signing_out_opens_nothing_and_ends_it() {
        let lab = lab(true);
        lab.sessions
            .open(new("s", 1, phone(), true), 0)
            .await
            .unwrap();
        lab.sessions.sign_out("s", &digest(2), 100).await.unwrap();
        // At once, as a request already on its way; later, as a copy.
        let soon = lab.sessions.unlock("s", &digest(1), &digest(9), 101).await;
        assert_eq!(soon, Ok(Unlocked::Gone));
        assert!(lab.store.session("s").await.unwrap().is_some());
        let late = 100 + GRACE + 1;
        let copy = lab.sessions.unlock("s", &digest(1), &digest(9), late).await;
        assert_eq!(copy, Ok(Unlocked::Gone));
        assert!(lab.store.session("s").await.unwrap().is_none(), "ended");
        assert_eq!(
            actions(&lab.store).await.last().unwrap(),
            &(USE_ACTION.to_string(), "refused".to_string())
        );
    }

    #[tokio::test]
    async fn a_locked_session_is_over_at_its_total_limit_and_when_revoked() {
        let lab = lab(true);
        for id in ["old", "gone"] {
            lab.sessions
                .open(new(id, 1, phone(), true), 0)
                .await
                .unwrap();
            lab.sessions
                .sign_out(id, &digest(2), 5 * DAY)
                .await
                .unwrap();
        }
        let revoked = lab.sessions.revoke(&phone(), "gone", 6 * DAY).await;
        assert!(revoked.unwrap().is_some());
        for (id, now) in [("gone", 7 * DAY), ("old", 90 * DAY)] {
            let back = lab.sessions.unlock(id, &digest(2), &digest(9), now).await;
            assert_eq!(back, Ok(Unlocked::Gone), "{id}");
        }
        assert!(lab.store.session("old").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn what_is_not_a_remembered_browser_ends_when_it_signs_out() {
        let lab = lab(true);
        let today = new("today", 1, phone(), false);
        let mut program = new("program", 1, phone(), true);
        program.kind = SessionKind::Device;
        for new in [today, program] {
            let id = new.id.clone();
            lab.sessions.open(new, 0).await.unwrap();
            let out = lab.sessions.sign_out(&id, &digest(2), 10).await.unwrap();
            assert_eq!(out, SignedOut::Ended, "{id}");
            assert!(lab.store.session(&id).await.unwrap().is_none(), "{id}");
        }
    }

    #[tokio::test]
    async fn a_remembered_browser_left_unused_is_locked_and_kept() {
        let lab = lab(true);
        for id in ["asked", "swept"] {
            lab.sessions
                .open(new(id, 1, phone(), true), 0)
                .await
                .unwrap();
        }
        let checked = lab.sessions.check("asked", &digest(1), 30 * DAY).await;
        assert_eq!(checked, Ok(Checked::Invalid));
        // Somebody else signs in: what is over is removed, not what waits.
        lab.sessions
            .open(new("other", 5, tv(), true), 31 * DAY)
            .await
            .unwrap();
        for id in ["asked", "swept"] {
            let kept = lab.store.session(id).await.unwrap().expect(id);
            assert!(kept.locked_at.is_some(), "{id}");
            let back = lab
                .sessions
                .unlock(id, &digest(1), &digest(2), 40 * DAY)
                .await;
            assert!(matches!(back, Ok(Unlocked::Open(_))), "{id}: {back:?}");
        }
    }

    /// Its device can still open it, so whoever lost that device must see it
    /// and end it, though nobody has asked for it since.
    #[tokio::test]
    async fn a_browser_left_unused_is_listed_as_signed_out_and_revoked() {
        let lab = lab(true);
        for (id, remember) in [("lost", true), ("today", false)] {
            let opened = lab.sessions.open(new(id, 1, phone(), remember), 0).await;
            opened.unwrap();
        }
        let later = 40 * DAY;
        let listed = lab.sessions.list(&phone(), later).await.unwrap();
        assert_eq!(listed.len(), 1, "{listed:?}");
        let info = listed[0].info(false);
        assert!(info.signed_out, "{info:?}");
        assert_eq!(info.expires_at, time::rfc3339(90 * DAY));
        assert_eq!(lab.sessions.live("lost", later).await.unwrap(), None);
        assert!(lab.sessions.kept("lost", later).await.unwrap().is_some());
        let revoked = lab.sessions.revoke(&phone(), "lost", later).await;
        assert!(revoked.unwrap().is_some());
        let back = lab
            .sessions
            .unlock("lost", &digest(1), &digest(2), later)
            .await;
        assert_eq!(back, Ok(Unlocked::Gone));
        // At its total limit it is over, seen or not.
        lab.sessions
            .open(new("old", 1, phone(), true), 0)
            .await
            .unwrap();
        assert!(lab
            .sessions
            .list(&phone(), 90 * DAY)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(lab.sessions.kept("old", 90 * DAY).await.unwrap(), None);
    }

    /// The last answer before it was left unused may have carried a new secret.
    #[tokio::test]
    async fn a_browser_left_unused_comes_back_with_the_secret_it_was_given_last() {
        for held in [1, 2] {
            let lab = lab(true);
            lab.sessions
                .open(new("s", 1, phone(), true), 0)
                .await
                .unwrap();
            let given = lab
                .sessions
                .renew("s", &digest(1), &digest(2), ROTATE_EVERY)
                .await;
            assert!(matches!(given, Ok(Renewal::Issued { .. })), "{given:?}");
            let later = 40 * DAY;
            let seen = lab.sessions.locked("s", &digest(held), later).await;
            assert!(seen.unwrap().is_some(), "{held}");
            let back = lab
                .sessions
                .unlock("s", &digest(held), &digest(3), later)
                .await;
            assert!(matches!(back, Ok(Unlocked::Open(_))), "{held}: {back:?}");
            // Pressed twice, and then only the new one is good.
            let twice = lab
                .sessions
                .unlock("s", &digest(held), &digest(4), later + 1)
                .await;
            assert_eq!(twice, Ok(Unlocked::Already), "{held}");
            let after = lab.sessions.check("s", &digest(3), later + GRACE + 2).await;
            assert!(valid(&after.unwrap()), "{held}");
            let copy = lab
                .sessions
                .check("s", &digest(held), later + GRACE + 3)
                .await;
            assert_eq!(copy, Ok(Checked::Invalid), "{held}");
            assert!(lab.store.session("s").await.unwrap().is_none(), "ended");
        }
    }

    #[tokio::test]
    async fn a_device_let_in_today_ends_no_session_older_than_itself() {
        let lab = lab(true);
        lab.sessions
            .open(new("old", 1, phone(), true), 0)
            .await
            .unwrap();
        let mut let_in = new("today", 2, phone(), true);
        let_in.approved_from = Some("Firefox · Android".to_string());
        let today = lab.sessions.open(let_in, 5 * DAY).await.unwrap();
        lab.sessions
            .open(new("newer", 3, phone(), true), 5 * DAY + 60)
            .await
            .unwrap();
        let day = FirstDay::of(&today, 5 * DAY + 100);
        assert_eq!(day.map(FirstDay::until), Some(6 * DAY));
        assert_eq!(FirstDay::of(&today, 6 * DAY), None, "a day later");
        let mut by_token = today.clone();
        by_token.approved_by = Some("token:0011".to_string());
        assert_eq!(FirstDay::of(&by_token, 5 * DAY), None);
        by_token.approved_from = None;
        by_token.approved_by = None;
        assert_eq!(FirstDay::of(&by_token, 5 * DAY), None, "signed in itself");

        let context = crate::audit::AuditContext::new(paapeos_core::model::AuditVia::Web, None)
            .with_first_day(day);
        let revoke = |id| {
            let context = context.clone();
            let sessions = &lab.sessions;
            async move {
                let work = async { sessions.revoke(&phone(), id, 5 * DAY + 100).await };
                crate::audit::within(context, work).await
            }
        };
        assert_eq!(
            revoke("old").await,
            Err(SessionError::FirstDay(FirstDay { since: 5 * DAY }))
        );
        assert!(lab.store.session("old").await.unwrap().is_some());
        assert_eq!(
            actions(&lab.store).await.last().unwrap(),
            &(REVOKE_ACTION.to_string(), "refused".to_string())
        );
        assert!(revoke("newer").await.unwrap().is_some());
        assert!(revoke("today").await.unwrap().is_some(), "its own");
    }

    #[tokio::test]
    async fn without_a_persistent_store_nothing_is_remembered() {
        let lab = lab(false);
        let record = lab
            .sessions
            .open(new("s", 1, phone(), true), 0)
            .await
            .unwrap();
        assert!(!record.remember);
        assert_eq!(record.expires_at, 12 * 3600);
    }

    #[tokio::test]
    async fn a_shorter_limit_in_the_configuration_applies_to_open_sessions() {
        let lab = lab(true);
        lab.sessions
            .open(new("s", 1, phone(), true), 0)
            .await
            .unwrap();
        let stricter = Sessions::new(
            lab.store.clone(),
            lab.store.clone(),
            Policy {
                idle: Duration::from_secs(DAY),
                ..Policy::default()
            },
            true,
        );
        assert_eq!(
            stricter.check("s", &digest(1), DAY).await.unwrap(),
            Checked::Invalid
        );
    }

    #[tokio::test]
    async fn the_secret_is_replaced_and_the_old_one_lasts_a_minute_more() {
        let lab = lab(true);
        lab.sessions
            .open(new("s", 1, phone(), true), 0)
            .await
            .unwrap();
        let t = ROTATE_EVERY;
        // Not due yet: only the last use is written.
        assert_eq!(
            lab.sessions
                .renew("s", &digest(1), &digest(2), TOUCH_EVERY)
                .await
                .unwrap(),
            Renewal::Recorded
        );
        assert_eq!(
            lab.sessions
                .renew("s", &digest(1), &digest(2), TOUCH_EVERY + 1)
                .await
                .unwrap(),
            Renewal::Unchanged,
            "at most one write a minute"
        );
        // Due: a new secret is handed out.
        assert!(matches!(
            lab.sessions
                .renew("s", &digest(1), &digest(2), t)
                .await
                .unwrap(),
            Renewal::Issued { .. }
        ));
        // A second tab, with the old secret, at the same moment: still in.
        assert!(valid(
            &lab.sessions.check("s", &digest(1), t + 5).await.unwrap()
        ));
        assert_eq!(
            lab.sessions
                .renew("s", &digest(1), &digest(3), t + 5)
                .await
                .unwrap(),
            Renewal::Unchanged,
            "no second secret while the first is on its way"
        );
        // The new secret comes back: it becomes current.
        assert!(valid(
            &lab.sessions.check("s", &digest(2), t + 6).await.unwrap()
        ));
        assert_eq!(
            lab.sessions
                .renew("s", &digest(2), &digest(4), t + 6)
                .await
                .unwrap(),
            Renewal::Recorded
        );
        // A request sent before that, arriving now, is let in.
        assert!(valid(
            &lab.sessions
                .check("s", &digest(1), t + 6 + GRACE)
                .await
                .unwrap()
        ));
        assert_eq!(actions(&lab.store).await.len(), 1, "only the sign-in");
        // After the grace period, the old secret means someone else has it.
        assert_eq!(
            lab.sessions
                .check("s", &digest(1), t + 7 + GRACE)
                .await
                .unwrap(),
            Checked::Invalid
        );
        assert!(lab.store.session("s").await.unwrap().is_none(), "ended");
        assert_eq!(
            actions(&lab.store).await,
            vec![
                (OPEN_ACTION.to_string(), "succeeded".to_string()),
                (USE_ACTION.to_string(), "refused".to_string()),
            ]
        );
        // The legitimate device is signed out too, and must sign in again.
        assert_eq!(
            lab.sessions
                .check("s", &digest(2), t + 8 + GRACE)
                .await
                .unwrap(),
            Checked::Invalid
        );
    }

    #[tokio::test]
    async fn a_new_secret_lost_on_the_way_signs_nobody_out() {
        let lab = lab(true);
        lab.sessions
            .open(new("s", 1, phone(), true), 0)
            .await
            .unwrap();
        let t = ROTATE_EVERY;
        assert!(matches!(
            lab.sessions
                .renew("s", &digest(1), &digest(2), t)
                .await
                .unwrap(),
            Renewal::Issued { .. }
        ));
        // The answer never arrived: the next day the device still has 1.
        let next_day = t + DAY;
        assert!(valid(
            &lab.sessions.check("s", &digest(1), next_day).await.unwrap()
        ));
        assert!(matches!(
            lab.sessions
                .renew("s", &digest(1), &digest(3), next_day)
                .await
                .unwrap(),
            Renewal::Issued { .. }
        ));
        assert!(valid(
            &lab.sessions
                .check("s", &digest(3), next_day + 1)
                .await
                .unwrap()
        ));
        // The lost secret is retired: if it ever shows up, it was copied.
        let stored = lab.store.session("s").await.unwrap().unwrap();
        assert!(stored.secrets.retired.contains(&digest(2)));
    }

    #[tokio::test]
    async fn a_thief_who_renews_first_is_found_out_when_the_owner_comes_back() {
        let lab = lab(true);
        lab.sessions
            .open(new("s", 1, phone(), true), 0)
            .await
            .unwrap();
        let t = ROTATE_EVERY;
        // Someone with a copy of secret 1 renews and uses their new secret.
        lab.sessions
            .renew("s", &digest(1), &digest(66), t)
            .await
            .unwrap();
        lab.sessions
            .renew("s", &digest(66), &digest(0), t + 1)
            .await
            .unwrap();
        // The owner comes back later with secret 1.
        assert_eq!(
            lab.sessions.check("s", &digest(1), t + DAY).await.unwrap(),
            Checked::Invalid
        );
        assert_eq!(
            lab.sessions.check("s", &digest(66), t + DAY).await.unwrap(),
            Checked::Invalid,
            "the thief is out too"
        );
    }

    #[tokio::test]
    async fn a_use_without_the_secret_is_written_once_a_minute_and_keeps_the_secret() {
        let lab = lab(true);
        let opened = lab
            .sessions
            .open(new("s", 1, phone(), true), 0)
            .await
            .unwrap();
        lab.sessions.touch(&opened, TOUCH_EVERY - 1).await.unwrap();
        let read = || async { lab.sessions.session("s").await.unwrap().unwrap() };
        assert_eq!(read().await.version, opened.version, "nothing written");
        lab.sessions.touch(&opened, DAY).await.unwrap();
        let used = read().await;
        assert_eq!(used.last_used_at, DAY);
        assert!(used.expires_at > opened.expires_at);
        assert_eq!(used.secrets, opened.secrets);
        // One that was ended meanwhile stays ended.
        lab.sessions.end("s", DAY).await.unwrap();
        lab.sessions.touch(&used, 2 * DAY).await.unwrap();
        assert!(lab.sessions.session("s").await.unwrap().is_none());
    }

    /// A store whose writes all lose the race once, as when another tab
    /// renews the same session at the same moment.
    struct Racing {
        inner: MemoryStore,
        lost: std::sync::Mutex<bool>,
    }

    #[async_trait]
    impl SessionStore for Racing {
        async fn session(&self, id: &str) -> ProviderResult<Option<SessionRecord>> {
            self.inner.session(id).await
        }
        async fn sessions(&self) -> ProviderResult<Vec<SessionRecord>> {
            self.inner.sessions().await
        }
        async fn save(
            &self,
            record: &SessionRecord,
            expected: Option<u64>,
        ) -> ProviderResult<bool> {
            let race = expected.is_some() && {
                let mut lost = self.lost.lock().unwrap();
                !std::mem::replace(&mut *lost, true)
            };
            if race {
                // The other tab confirms the pending secret first.
                let mut other = self.inner.session(&record.id).await?.unwrap();
                let pending = other.secrets.pending.take().unwrap();
                let old = other.secrets.current;
                other.secrets.retire(old);
                other.secrets.previous = Some(GraceSecret {
                    digest: old,
                    until: record.last_used_at + GRACE,
                });
                other.secrets.current = pending.digest;
                other.secrets.current_since = record.last_used_at;
                other.last_used_at = record.last_used_at;
                self.inner.save(&other, expected).await?;
                return Ok(false);
            }
            self.inner.save(record, expected).await
        }
        async fn remove(&self, id: &str) -> ProviderResult<bool> {
            self.inner.remove(id).await
        }
        async fn prune(&self, now: u64) -> ProviderResult<usize> {
            SessionStore::prune(&self.inner, now).await
        }
    }

    #[tokio::test]
    async fn two_tabs_renewing_at_once_both_stay_in() {
        let store = Arc::new(Racing {
            inner: MemoryStore::default(),
            lost: std::sync::Mutex::new(true),
        });
        let audit = Arc::new(MemoryStore::default());
        let sessions = Sessions::new(store.clone(), audit, Policy::default(), true);
        sessions.open(new("s", 1, phone(), true), 0).await.unwrap();
        let t = ROTATE_EVERY;
        sessions
            .renew("s", &digest(1), &digest(2), t)
            .await
            .unwrap();
        *store.lost.lock().unwrap() = false;
        // Tab A presents the new secret; tab B's write lands first.
        let renewal = sessions
            .renew("s", &digest(2), &digest(3), t + 2)
            .await
            .unwrap();
        assert_eq!(
            renewal,
            Renewal::Unchanged,
            "read again: the other tab already did the work"
        );
        let stored = store.session("s").await.unwrap().unwrap();
        assert_eq!(stored.secrets.current, digest(2));
        assert!(stored.secrets.pending.is_none());
        // Tab B, still on the old secret, is let in.
        assert!(valid(
            &sessions.check("s", &digest(1), t + 3).await.unwrap()
        ));
    }

    #[tokio::test]
    async fn sign_in_and_out_are_audited_and_a_flood_is_turned_away() {
        let lab = lab(true);
        let sessions = lab.sessions.with_limit(ActionLimit {
            burst: 2,
            window: Duration::from_secs(60),
        });
        sessions.open(new("a", 1, phone(), false), 0).await.unwrap();
        sessions.open(new("b", 2, phone(), false), 0).await.unwrap();
        assert!(matches!(
            sessions.open(new("c", 3, phone(), false), 0).await,
            Err(SessionError::TooMany { .. })
        ));
        assert!(matches!(
            sessions.open(new("d", 4, phone(), false), 0).await,
            Err(SessionError::TooMany { .. })
        ));
        sessions.open(new("e", 5, tv(), false), 0).await.unwrap();
        assert!(sessions.end("a", 10).await.unwrap());
        assert!(!sessions.end("a", 10).await.unwrap());
        assert_eq!(
            actions(&lab.store).await,
            vec![
                (OPEN_ACTION.to_string(), "succeeded".to_string()),
                (OPEN_ACTION.to_string(), "succeeded".to_string()),
                (OPEN_ACTION.to_string(), "refused".to_string()),
                (OPEN_ACTION.to_string(), "succeeded".to_string()),
                (END_ACTION.to_string(), "succeeded".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn operators_see_and_revoke_every_session_others_only_their_own() {
        let lab = lab(true);
        lab.sessions
            .open(new("p1", 1, phone(), true), 0)
            .await
            .unwrap();
        lab.sessions
            .open(new("p2", 2, phone(), false), 10)
            .await
            .unwrap();
        lab.sessions
            .open(new("t1", 3, tv(), false), 20)
            .await
            .unwrap();
        let ids = |records: Vec<SessionRecord>| -> Vec<String> {
            records.into_iter().map(|record| record.id).collect()
        };
        assert_eq!(
            ids(lab.sessions.list(&phone(), 30).await.unwrap()),
            vec!["t1", "p2", "p1"],
            "most recently used first"
        );
        assert_eq!(ids(lab.sessions.list(&tv(), 30).await.unwrap()), vec!["t1"]);
        // A viewer cannot reach another token's session; nothing recorded.
        assert_eq!(lab.sessions.revoke(&tv(), "p1", 30).await.unwrap(), None);
        assert_eq!(
            lab.sessions.revoke(&phone(), "nothing", 30).await.unwrap(),
            None
        );
        let before = actions(&lab.store).await.len();
        assert_eq!(before, 3);
        let event = lab
            .sessions
            .revoke(&phone(), "t1", 30)
            .await
            .unwrap()
            .expect("revoked");
        assert_eq!(event.outcome, AuditOutcome::Succeeded);
        assert_eq!(event.actor, "phone");
        assert!(event.target.contains("t1") && event.target.contains("of tv"));
        // Revoking one leaves the others.
        assert_eq!(
            ids(lab.sessions.list(&phone(), 31).await.unwrap()),
            vec!["p2", "p1"]
        );
        assert!(valid(
            &lab.sessions.check("p1", &digest(1), 31).await.unwrap()
        ));
        assert_eq!(
            lab.sessions.check("t1", &digest(3), 31).await.unwrap(),
            Checked::Invalid
        );
        let log = actions(&lab.store).await;
        assert_eq!(
            &log[before..],
            &[
                (REVOKE_ACTION.to_string(), "requested".to_string()),
                (REVOKE_ACTION.to_string(), "succeeded".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn a_device_approved_as_viewer_cannot_reach_its_approvers_operator_sessions() {
        let lab = lab(true);
        lab.sessions
            .open(new("op", 1, phone(), true), 0)
            .await
            .unwrap();
        // A television approved from the phone, as a viewer only.
        let delegated = Principal {
            name: "phone".to_string(),
            role: Role::Viewer,
        };
        let mut tv = new("tv", 2, delegated.clone(), true);
        tv.origin_role = Role::Operator;
        lab.sessions.open(tv, 0).await.unwrap();
        let ids: Vec<String> = lab
            .sessions
            .list(&delegated, 1)
            .await
            .unwrap()
            .into_iter()
            .map(|record| record.id)
            .collect();
        assert_eq!(ids, vec!["tv"], "only sessions with no more than its role");
        assert_eq!(
            lab.sessions.revoke(&delegated, "op", 1).await.unwrap(),
            None
        );
        assert!(valid(
            &lab.sessions.check("op", &digest(1), 2).await.unwrap()
        ));
        // It may still sign itself out of its own session.
        assert!(lab
            .sessions
            .revoke(&delegated, "tv", 2)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn a_copied_session_takes_down_the_devices_it_approved() {
        let lab = lab(true);
        lab.sessions
            .open(new("phone", 1, phone(), true), 0)
            .await
            .unwrap();
        // Someone with a copy of the phone's cookie approves a laptop, which
        // approves a program in turn; a television signed in on its own.
        let approved = |id: &str, secret: u8, by: &str| {
            let mut session = new(id, secret, tv(), true);
            session.origin_role = Role::Operator;
            session.principal.name = "phone".to_string();
            session.approved_by = Some(by.to_string());
            session
        };
        lab.sessions
            .open(approved("laptop", 2, "phone"), 0)
            .await
            .unwrap();
        lab.sessions
            .open(approved("program", 3, "laptop"), 0)
            .await
            .unwrap();
        lab.sessions
            .open(new("tv", 4, tv(), true), 0)
            .await
            .unwrap();
        // The phone's secret is replaced, and the old one comes back.
        let t = ROTATE_EVERY;
        lab.sessions
            .renew("phone", &digest(1), &digest(9), t)
            .await
            .unwrap();
        lab.sessions
            .renew("phone", &digest(9), &digest(10), t + 1)
            .await
            .unwrap();
        assert_eq!(
            lab.sessions
                .check("phone", &digest(1), t + 2 + GRACE)
                .await
                .unwrap(),
            Checked::Invalid
        );
        for gone in ["phone", "laptop", "program"] {
            assert!(
                lab.store.session(gone).await.unwrap().is_none(),
                "{gone} ended"
            );
        }
        assert!(lab.store.session("tv").await.unwrap().is_some());
        let refused = actions(&lab.store)
            .await
            .into_iter()
            .filter(|(action, outcome)| action == USE_ACTION && outcome == "refused")
            .count();
        assert_eq!(refused, 3, "each one is recorded");
    }

    #[tokio::test]
    async fn revoking_a_session_revokes_what_it_approved() {
        let lab = lab(true);
        lab.sessions
            .open(new("phone", 1, phone(), true), 0)
            .await
            .unwrap();
        let mut program = new("program", 2, tv(), true);
        program.approved_by = Some("phone".to_string());
        lab.sessions.open(program, 0).await.unwrap();
        assert!(lab
            .sessions
            .revoke(&phone(), "phone", 1)
            .await
            .unwrap()
            .is_some());
        assert!(lab.store.session("program").await.unwrap().is_none());
        // Signing out is not a revocation: what it approved stays.
        lab.sessions
            .open(new("phone2", 3, phone(), true), 2)
            .await
            .unwrap();
        let mut kept = new("kept", 4, tv(), true);
        kept.approved_by = Some("phone2".to_string());
        lab.sessions.open(kept, 2).await.unwrap();
        assert!(lab.sessions.end("phone2", 3).await.unwrap());
        assert!(lab.store.session("kept").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_session_whose_credential_changed_is_ended_and_audited() {
        let lab = lab(true);
        let record = lab
            .sessions
            .open(new("s", 1, phone(), true), 0)
            .await
            .unwrap();
        lab.sessions
            .refuse(&record, "the token is no longer configured", 5)
            .await
            .unwrap();
        lab.sessions
            .refuse(&record, "the token is no longer configured", 6)
            .await
            .unwrap();
        assert_eq!(
            lab.sessions.check("s", &digest(1), 7).await.unwrap(),
            Checked::Invalid
        );
        assert_eq!(
            actions(&lab.store).await,
            vec![
                (OPEN_ACTION.to_string(), "succeeded".to_string()),
                (USE_ACTION.to_string(), "refused".to_string()),
            ],
            "recorded once"
        );
    }

    #[tokio::test]
    async fn one_token_opening_many_sessions_ends_only_its_own() {
        let lab = lab(true);
        let sessions = lab.sessions.with_limit(ActionLimit {
            burst: u32::MAX,
            window: Duration::from_secs(60),
        });
        // The owner's phone, remembered, used yesterday.
        sessions
            .open(new("phone", 1, phone(), true), 0)
            .await
            .unwrap();
        // A viewer token signs in again and again.
        let total = MAX_PER_HOLDER + 5;
        for index in 0..total {
            sessions
                .open(
                    new(&format!("tv{index}"), 2, tv(), false),
                    10 + index as u64,
                )
                .await
                .unwrap();
        }
        let all = lab.store.sessions().await.unwrap();
        let tvs: Vec<&SessionRecord> = all
            .iter()
            .filter(|record| record.principal.name == "tv")
            .collect();
        assert_eq!(tvs.len(), MAX_PER_HOLDER);
        assert!(
            !tvs.iter().any(|record| record.id == "tv0"),
            "its own least recently used went"
        );
        assert!(
            all.iter().any(|record| record.id == "phone"),
            "another token's session stays"
        );
        let evicted = actions(&lab.store)
            .await
            .into_iter()
            .filter(|(action, _)| action == EVICT_ACTION)
            .count();
        assert_eq!(evicted, 5, "every eviction is recorded");
    }

    #[tokio::test]
    async fn a_full_server_refuses_a_new_session_instead_of_ending_anothers() {
        let lab = lab(true);
        let sessions = lab.sessions.with_limit(ActionLimit {
            burst: u32::MAX,
            window: Duration::from_secs(60),
        });
        for index in 0..MAX_SESSIONS {
            let record = record(&format!("old{index}"), index as u64, u64::MAX);
            assert!(lab.store.save(&record, None).await.unwrap());
        }
        assert!(sessions
            .open(new("new", 2, tv(), false), 5_000)
            .await
            .is_err());
        let all = lab.store.sessions().await.unwrap();
        assert_eq!(all.len(), MAX_SESSIONS);
        assert!(
            all.iter().any(|record| record.id == "old0"),
            "nobody evicted"
        );
        assert!(!all.iter().any(|record| record.id == "new"));
    }

    #[tokio::test]
    async fn a_session_refused_for_its_role_ends_nobody() {
        let lab = lab(true);
        let sessions = lab.sessions.with_limit(ActionLimit {
            burst: u32::MAX,
            window: Duration::from_secs(60),
        });
        for index in 0..MAX_SESSIONS {
            let record = record(&format!("old{index}"), index as u64, u64::MAX);
            assert!(lab.store.save(&record, None).await.unwrap());
        }
        let mut above = new("above", 2, phone(), false);
        above.origin_role = Role::Viewer;
        assert!(sessions.open(above, 5_000).await.is_err());
        assert_eq!(lab.store.sessions().await.unwrap().len(), MAX_SESSIONS);
    }

    /// The pool's role `machine` ranks below viewer, so "no more than the
    /// credential's role" alone would let a session hold it: no session is
    /// opened for a machine, whatever its credential says.
    #[tokio::test]
    async fn a_machine_never_holds_a_session() {
        let lab = lab(true);
        let machine = Principal {
            name: "machine:builder".to_string(),
            role: Role::Machine,
        };
        let mut granted = new("m1", 1, machine.clone(), true);
        granted.origin_role = Role::Operator;
        let mut own = new("m2", 2, machine.clone(), true);
        own.origin_role = Role::Machine;
        let mut from_a_machine = new("m3", 3, tv(), true);
        from_a_machine.origin_role = Role::Machine;
        for attempt in [granted, own, from_a_machine] {
            assert!(matches!(
                lab.sessions.open(attempt, 0).await,
                Err(SessionError::NotAllowed)
            ));
        }
        assert!(lab.store.sessions().await.unwrap().is_empty());
    }

    /// Who sees which session with the extra role: an operator every one, a
    /// viewer its own token's of no more than its role, a machine none, not
    /// even one that bears its name.
    #[tokio::test]
    async fn a_machine_sees_and_revokes_no_session() {
        let lab = lab(true);
        lab.sessions
            .open(new("op", 1, phone(), true), 0)
            .await
            .unwrap();
        lab.sessions
            .open(new("tv", 2, tv(), true), 0)
            .await
            .unwrap();
        let ids = |list: Vec<SessionRecord>| -> Vec<String> {
            let mut ids: Vec<String> = list.into_iter().map(|record| record.id).collect();
            ids.sort();
            ids
        };
        assert_eq!(
            ids(lab.sessions.list(&phone(), 1).await.unwrap()),
            ["op", "tv"]
        );
        assert_eq!(ids(lab.sessions.list(&tv(), 1).await.unwrap()), ["tv"]);
        for name in ["phone", "tv"] {
            let machine = Principal {
                name: name.to_string(),
                role: Role::Machine,
            };
            assert!(lab.sessions.list(&machine, 1).await.unwrap().is_empty());
            for id in ["op", "tv"] {
                assert_eq!(lab.sessions.revoke(&machine, id, 1).await.unwrap(), None);
            }
        }
        assert_eq!(lab.store.sessions().await.unwrap().len(), 2);
    }

    /// An audit log that cannot be written.
    struct Broken;

    #[async_trait]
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
    async fn without_a_working_audit_log_no_session_is_opened_or_revoked() {
        let store = Arc::new(MemoryStore::default());
        let sessions = Sessions::new(store.clone(), Arc::new(Broken), Policy::default(), true);
        assert!(matches!(
            sessions.open(new("s", 1, phone(), true), 0).await,
            Err(SessionError::NotAudited(_))
        ));
        assert!(store.sessions().await.unwrap().is_empty());
        let record = record("s", 0, DAY);
        assert!(store.save(&record, None).await.unwrap());
        assert!(matches!(
            sessions.revoke(&phone(), "s", 1).await,
            Err(SessionError::NotAudited(_))
        ));
        assert!(store.session("s").await.unwrap().is_some(), "not revoked");
    }

    /// An audit log that takes so many events more, and then no other.
    struct Fills {
        inner: MemoryStore,
        left: std::sync::atomic::AtomicUsize,
    }

    #[async_trait]
    impl AuditLog for Fills {
        async fn record(&self, event: AuditEvent) -> ProviderResult<()> {
            let order = std::sync::atomic::Ordering::SeqCst;
            let left = self.left.load(order);
            if left == 0 {
                return Broken.record(event).await;
            }
            self.left.store(left - 1, order);
            self.inner.record(event).await
        }
        async fn recent(&self, limit: usize) -> ProviderResult<Vec<AuditEvent>> {
            self.inner.recent(limit).await
        }
    }

    #[tokio::test]
    async fn what_a_session_approved_ends_with_it_though_it_cannot_be_recorded() {
        // Copied: nothing is recorded. Revoked: only that it was asked.
        for (how, more) in [("copied", 0), ("revoked", 1)] {
            let store = Arc::new(MemoryStore::default());
            let audit = Arc::new(Fills {
                inner: MemoryStore::default(),
                left: usize::MAX.into(),
            });
            let sessions = Sessions::new(store.clone(), audit.clone(), Policy::default(), true);
            let opened = sessions.open(new("phone", 1, phone(), true), 0).await;
            let mut laptop = new("laptop", 2, tv(), true);
            laptop.approved_by = Some("phone".to_string());
            sessions.open(laptop, 0).await.unwrap();
            audit.left.store(more, std::sync::atomic::Ordering::SeqCst);
            let ended = if how == "copied" {
                sessions.refuse(&opened.unwrap(), "copied", 1).await
            } else {
                sessions.revoke(&phone(), "phone", 1).await.map(|_| ())
            };
            assert!(matches!(ended, Err(SessionError::NotAudited(_))), "{how}");
            for id in ["phone", "laptop"] {
                assert!(store.session(id).await.unwrap().is_none(), "{how}: {id}");
            }
        }
    }

    #[tokio::test]
    async fn a_program_keeps_its_credential_and_lasts_as_a_remembered_device() {
        let lab = lab(true);
        let mut new = new("d", 1, tv(), false);
        new.kind = SessionKind::Device;
        let record = lab.sessions.open(new, 0).await.unwrap();
        assert!(record.remember, "a credential is always remembered");
        assert_eq!(record.expires_at, 30 * DAY);
        let t = ROTATE_EVERY;
        assert_eq!(
            lab.sessions
                .renew("d", &digest(1), &digest(2), t)
                .await
                .unwrap(),
            Renewal::Recorded,
            "used, never replaced"
        );
        assert!(valid(
            &lab.sessions.check("d", &digest(1), t + DAY).await.unwrap()
        ));
        let stored = lab.store.session("d").await.unwrap().unwrap();
        assert!(stored.secrets.pending.is_none());
        assert_eq!(stored.expires_at, t + 30 * DAY);
        // In memory, it lasts as any other session.
        let memory = self::lab(false);
        let mut new = self::new("m", 1, tv(), false);
        new.kind = SessionKind::Device;
        assert!(!memory.sessions.open(new, 0).await.unwrap().remember);
    }

    #[tokio::test]
    async fn a_session_never_acts_with_more_than_its_credential() {
        let lab = lab(true);
        let mut new = new("s", 1, phone(), false);
        new.origin_role = Role::Viewer;
        assert_eq!(
            lab.sessions.open(new, 0).await,
            Err(SessionError::NotAllowed)
        );
        let mut lesser = self::new("v", 2, tv(), false);
        lesser.origin_role = Role::Operator;
        lesser.approved_from = Some("Firefox · Android".to_string());
        let record = lab.sessions.open(lesser, 0).await.unwrap();
        assert_eq!(record.principal.role, Role::Viewer);
        assert_eq!(record.origin_role, Role::Operator);
        assert_eq!(
            record.info(false).approved_from.as_deref(),
            Some("Firefox · Android")
        );
    }
}
