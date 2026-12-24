//! How a browser that signed in here is let through to an application
//! behind the reverse proxy (ADR 85).
//!
//! The session cookie of paapeOS never leaves paapeOS. What crosses to the
//! application's host is a **ticket**: random, kept only as a digest, good
//! for [`TICKET_FOR`] seconds, spent once, and only by the browser that
//! asked for it, which holds a secret (the *try*) whose digest came with
//! the question. For it the browser is given a **pass** to that one host:
//! the session's id and the time, under a keyed hash. A pass proves nothing
//! by itself; whoever reads one still asks whether its session lives and
//! its person is granted the application, at every request.
//!
//! What kind of question a request is, is decided in
//! [`paapeos_core::forward_auth`].

use crate::sso::{place_name, Recording, Refusals};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use paapeos_core::forward_auth::Entry;
use paapeos_core::model::{time, AuditEvent, AuditOutcome};
use paapeos_core::ports::{AuditLog, ProviderError, ProviderResult, StateStore};
use paapeos_core::session::SecretDigest;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

/// Seconds a ticket waits to be spent.
pub const TICKET_FOR: u64 = 60;
/// The most tickets that wait at once; one more takes the oldest's place.
pub const TICKETS: usize = 256;
/// The most of them one session has.
pub const TICKETS_PER_SESSION: usize = 16;
/// The audit name of a browser let through to an application.
pub const ENTER_ACTION: &str = "forward_auth_enter";
/// Where the key of the passes is kept.
const KEY: &str = "forward_auth/key";

/// 256 random bits as text, or `None` when the system gives none.
#[must_use]
pub fn random() -> Option<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).ok()?;
    Some(URL_SAFE_NO_PAD.encode(bytes))
}

/// Whether `text` has the shape of [`random`] and of [`challenge_of`].
#[must_use]
pub fn is_random(text: &str) -> bool {
    text.len() == 43
        && URL_SAFE_NO_PAD
            .decode(text)
            .is_ok_and(|bytes| bytes.len() == 32)
}

/// What a browser's try is known by: its SHA-256.
#[must_use]
pub fn challenge_of(attempt: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(attempt))
}

fn digest(text: &str) -> SecretDigest {
    SecretDigest(Sha256::digest(text).into())
}

/// What a ticket is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handover {
    /// The session of who signed in.
    pub session: String,
    /// The application's host.
    pub host: String,
    /// The path and query to go back to.
    pub back: String,
    /// The digest of the browser's try, as [`challenge_of`] gives it.
    pub challenge: String,
}

struct Ticket {
    secret: SecretDigest,
    made: u64,
    handover: Handover,
}

/// A pass that was read: whose session, and how old it is. It says nothing
/// about whether that session lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass {
    /// The session's id.
    pub session: String,
    /// Seconds since it was made.
    pub age: u64,
}

/// The tickets that wait, and the key of the passes.
pub struct Passes {
    state: Arc<dyn StateStore>,
    audit: Arc<dyn AuditLog>,
    key: tokio::sync::OnceCell<[u8; 32]>,
    tickets: Mutex<VecDeque<Ticket>>,
    entries: Mutex<Refusals>,
}

impl Passes {
    /// The key is kept in `state`, and who is let through is recorded in
    /// `audit`.
    #[must_use]
    pub fn new(state: Arc<dyn StateStore>, audit: Arc<dyn AuditLog>) -> Passes {
        Passes {
            state,
            audit,
            key: tokio::sync::OnceCell::new(),
            tickets: Mutex::default(),
            entries: Mutex::default(),
        }
    }

    /// Makes a ticket for `handover` at `now`; `None` when the system has
    /// no randomness to give.
    #[must_use]
    pub fn issue(&self, handover: Handover, now: u64) -> Option<String> {
        let ticket = random()?;
        let mut tickets = self.tickets.lock().unwrap_or_else(PoisonError::into_inner);
        tickets.retain(|one| fresh(one.made, now));
        let of_session = |one: &Ticket| one.handover.session == handover.session;
        if tickets.iter().filter(|one| of_session(one)).count() >= TICKETS_PER_SESSION {
            if let Some(oldest) = tickets.iter().position(of_session) {
                tickets.remove(oldest);
            }
        }
        if tickets.len() >= TICKETS {
            tickets.pop_front();
        }
        tickets.push_back(Ticket {
            secret: digest(&ticket),
            made: now,
            handover,
        });
        Some(ticket)
    }

    /// Takes the ticket `ticket` away, whatever comes of it: what it was
    /// for, when it was still good. Whether it is for this host and this
    /// browser is [`fits`].
    #[must_use]
    pub fn spend(&self, ticket: &str, now: u64) -> Option<Handover> {
        let presented = digest(ticket);
        let mut tickets = self.tickets.lock().unwrap_or_else(PoisonError::into_inner);
        let found = tickets
            .iter()
            .position(|one| one.secret.matches(&presented))?;
        let ticket = tickets.remove(found)?;
        fresh(ticket.made, now).then_some(ticket.handover)
    }

    /// A pass to `host` for the session `session`, made at `now`.
    ///
    /// # Errors
    ///
    /// When the key can neither be read nor made.
    pub async fn pass(&self, session: &str, host: &str, now: u64) -> ProviderResult<String> {
        let code = self.code(session, host, now).await?.finalize().into_bytes();
        Ok(format!("{session}.{now}.{}", URL_SAFE_NO_PAD.encode(code)))
    }

    /// Reads a pass that a browser presents to `host` at `now`; `None` for
    /// one this server did not make for that host.
    ///
    /// # Errors
    ///
    /// When the key can neither be read nor made.
    pub async fn read(&self, pass: &str, host: &str, now: u64) -> ProviderResult<Option<Pass>> {
        let mut parts = pass.split('.');
        let (Some(session), Some(made), Some(code), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Ok(None);
        };
        let (Ok(made), Ok(code)) = (made.parse::<u64>(), URL_SAFE_NO_PAD.decode(code)) else {
            return Ok(None);
        };
        // Compared in constant time.
        let ours = self.code(session, host, made).await?.verify_slice(&code);
        Ok(ours.is_ok().then(|| Pass {
            session: session.to_string(),
            age: now.saturating_sub(made),
        }))
    }

    async fn code(&self, session: &str, host: &str, made: u64) -> ProviderResult<Hmac<Sha256>> {
        let mut code = Hmac::<Sha256>::new_from_slice(self.key().await?)
            .map_err(|error| ProviderError::Invalid(format!("the key of the passes: {error}")))?;
        // No part holds a line break: a host is checked when it is
        // configured, and an id is made here.
        code.update(format!("paapeos pass\n{host}\n{session}\n{made}").as_bytes());
        Ok(code)
    }

    async fn key(&self) -> ProviderResult<&[u8; 32]> {
        self.key
            .get_or_try_init(|| async {
                if let Some(kept) = self.state.get(KEY).await? {
                    return kept.try_into().map_err(|_| {
                        ProviderError::Invalid(format!("{KEY} in the state store is not a key"))
                    });
                }
                let mut key = [0u8; 32];
                getrandom::fill(&mut key)
                    .map_err(|_| ProviderError::Invalid("no randomness to make a key".into()))?;
                self.state.put(KEY, key.to_vec()).await?;
                Ok(key)
            })
            .await
    }

    /// Records that `who` was let through to the application `entry` from
    /// `place`, within the limits of refusals ([`crate::sso`]): whoever has
    /// a session could otherwise fill the audit log.
    ///
    /// # Errors
    ///
    /// When it cannot be recorded; they are then not let through.
    pub async fn entered(
        &self,
        who: &str,
        entry: &Entry,
        place: &str,
        now: u64,
    ) -> ProviderResult<()> {
        let place = place_name(place);
        let admitted = self
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .admit(&place, now);
        let more = match admitted {
            Recording::Refusal => "",
            Recording::Limit(_) => "; further ones in this minute are not recorded",
            Recording::Nothing => return Ok(()),
        };
        self.audit
            .record(AuditEvent {
                id: String::new(),
                via: None,
                reason: None,
                at: time::rfc3339(now),
                actor: who.to_string(),
                action: ENTER_ACTION.to_string(),
                target: format!("{} ({}) from {place}{more}", entry.shown(), entry.host),
                outcome: AuditOutcome::Succeeded,
                operation: None,
            })
            .await
    }
}

fn fresh(made: u64, now: u64) -> bool {
    now.saturating_sub(made) <= TICKET_FOR
}

/// Whether `handover` is for `host` and for the browser whose try is
/// `attempt`.
#[must_use]
pub fn fits(handover: &Handover, host: &str, attempt: Option<&str>) -> bool {
    let theirs = attempt.map(|attempt| digest(&challenge_of(attempt)));
    handover.host == host
        && theirs.is_some_and(|theirs| theirs.matches(&digest(&handover.challenge)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_store::MemoryStore;

    const WIKI: &str = "wiki.home.example.org";

    fn passes(store: &Arc<MemoryStore>) -> Passes {
        Passes::new(store.clone(), store.clone())
    }

    fn handover(session: &str) -> Handover {
        Handover {
            session: session.into(),
            host: WIKI.into(),
            back: "/page".into(),
            challenge: challenge_of("try"),
        }
    }

    #[test]
    fn a_ticket_is_spent_once_and_not_after_a_minute() {
        let passes = passes(&Arc::default());
        let ticket = passes.issue(handover("a"), 1_000).unwrap();
        assert!(is_random(&ticket));
        assert_eq!(passes.spend("another", 1_000), None);
        assert_eq!(passes.spend(&ticket, 1_060), Some(handover("a")));
        assert_eq!(passes.spend(&ticket, 1_060), None, "spent");
        let late = passes.issue(handover("a"), 1_000).unwrap();
        assert_eq!(passes.spend(&late, 1_061), None);
        assert_eq!(passes.spend(&late, 1_000), None, "gone with the attempt");
    }

    #[test]
    fn a_ticket_is_of_one_host_and_one_browser() {
        assert!(fits(&handover("a"), WIKI, Some("try")));
        assert!(!fits(&handover("a"), "notes.home.example.org", Some("try")));
        assert!(!fits(&handover("a"), WIKI, Some("another")));
        assert!(!fits(&handover("a"), WIKI, None));
    }

    #[test]
    fn the_oldest_ticket_gives_way() {
        let passes = passes(&Arc::default());
        let of = |session: &str| passes.issue(handover(session), 1_000).unwrap();
        let another = of("another");
        let first = of("a");
        let rest: Vec<String> = (0..TICKETS_PER_SESSION).map(|_| of("a")).collect();
        assert_eq!(passes.spend(&first, 1_000), None);
        assert!(passes.spend(&rest[0], 1_000).is_some());
        // One session does not push out another's.
        assert!(passes.spend(&another, 1_000).is_some());
        for number in 0..TICKETS {
            of(&format!("s{number}"));
        }
        assert_eq!(passes.tickets.lock().unwrap().len(), TICKETS);
        assert_eq!(passes.spend(&rest[1], 1_000), None);
    }

    #[tokio::test]
    async fn a_pass_is_of_one_host_and_cannot_be_altered() {
        let store = Arc::new(MemoryStore::default());
        let made = passes(&store);
        let pass = made.pass("0011", WIKI, 1_000).await.unwrap();
        let read = |pass: String, host: &'static str| {
            let made = &made;
            async move { made.read(&pass, host, 1_030).await.unwrap() }
        };
        let good = Pass {
            session: "0011".into(),
            age: 30,
        };
        assert_eq!(read(pass.clone(), WIKI).await, Some(good.clone()));
        assert_eq!(read(pass.clone(), "notes.home.example.org").await, None);
        for altered in [
            pass.replace("0011.", "0012."),
            pass.replace(".1000.", ".1001."),
            pass[..pass.len() - 1].to_string(),
            format!("{pass}."),
            "0011.1000.".into(),
            "0011".into(),
            String::new(),
        ] {
            assert_eq!(read(altered.clone(), WIKI).await, None, "{altered}");
        }
        // The key outlives a restart; another server has another.
        let again = passes(&store).read(&pass, WIKI, 1_030).await.unwrap();
        assert_eq!(again, Some(good));
        let elsewhere = passes(&Arc::default());
        assert_eq!(elsewhere.read(&pass, WIKI, 1_030).await.unwrap(), None);
    }

    #[tokio::test]
    async fn entries_are_recorded_within_limits() {
        let store = Arc::new(MemoryStore::default());
        let passes = passes(&store);
        let entry: Entry = toml::from_str(&format!(
            "host = \"{WIKI}\"\nname = \"Wiki\"\nlink = \"wiki\""
        ))
        .unwrap();
        for _ in 0..100 {
            passes
                .entered("ana", &entry, "192.0.2.7", 1_000)
                .await
                .unwrap();
        }
        let events = AuditLog::recent(store.as_ref(), 1_000).await.unwrap();
        assert_eq!(events.len(), 11);
        let first = events.last().unwrap();
        assert_eq!(first.action, ENTER_ACTION);
        assert_eq!(first.actor, "ana");
        assert_eq!(first.target, "Wiki (wiki.home.example.org) from 192.0.2.7");
        assert!(events[0].target.contains("not recorded"));
    }
}
