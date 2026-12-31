//! The passwords of users (ADR 89).
//!
//! A password is kept only as an Argon2id hash, in the state store, under
//! the name of its user and the generation of that user in the roster:
//! somebody added again under a freed name does not inherit it. Wrong
//! attempts are counted by where they come from and by whom they name, and
//! a name that nobody has, or that has no password, takes as long to refuse
//! as a wrong password does.

use crate::sso::place_name;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::Argon2;
use paapeos_core::model::{time, AuditEvent, AuditOutcome};
use paapeos_core::ports::{AuditLog, ProviderError, StateStore};
use paapeos_core::roster::Person;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;
use tokio::sync::{OnceCell, Semaphore};

/// The fewest characters of a password.
pub const SHORTEST: usize = 8;
/// The most of them.
pub const LONGEST: usize = 128;
/// The attempts of one address in [`WINDOW`] seconds.
pub const TRIES_PER_PLACE: u32 = 10;
/// The attempts for one user in that time, wherever they come from: more
/// than one address has, so that a neighbour cannot shut a user out alone.
pub const TRIES_PER_USER: u32 = 60;
/// Seconds.
pub const WINDOW: u64 = 600;
/// The audit name of a password that was set.
pub const SET_ACTION: &str = "password.set";
/// The audit name of a password taken back with the approval of the device
/// that chose it.
pub const TAKEN_BACK_ACTION: &str = "password.taken_back";
/// How many hashes are made at once: each takes 19 MiB and a tenth of a
/// second of a small server.
const AT_ONCE: usize = 2;
/// How long somebody waits for their turn.
const TURN: Duration = Duration::from_secs(10);
/// The most addresses and names counted at once; those of users are kept
/// however many they are.
const COUNTED: usize = 4096;
/// Where they are kept.
const PREFIX: &str = "password/";

/// Among the most used passwords, those that [`SHORTEST`] lets through.
const COMMON: [&str; 20] = [
    "12345678",
    "123456789",
    "1234567890",
    "87654321",
    "11111111",
    "00000000",
    "abcd1234",
    "abc12345",
    "password",
    "password1",
    "password123",
    "passw0rd",
    "qwertyui",
    "qwerty123",
    "iloveyou",
    "senha123",
    "senha1234",
    "contrasena",
    "contraseña",
    "administrator",
];

/// Why a password was not taken, or not looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordError {
    /// Fewer than [`SHORTEST`] characters.
    Short,
    /// More than [`LONGEST`].
    Long,
    /// Among the first that anybody tries.
    Common,
    /// Too many attempts.
    TooMany {
        /// Seconds until the next one is looked at.
        wait: u64,
    },
    /// Too many people at once, or the store or the audit log failed.
    Unavailable(String),
}

impl std::fmt::Display for PasswordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PasswordError::Short => write!(f, "a password has at least {SHORTEST} characters"),
            PasswordError::Long => write!(f, "a password has at most {LONGEST} characters"),
            PasswordError::Common => f.write_str("that password is among the first anybody tries"),
            PasswordError::TooMany { wait } => {
                write!(f, "too many attempts: try again in {wait} seconds")
            }
            PasswordError::Unavailable(why) => write!(f, "passwords are not available now: {why}"),
        }
    }
}

impl From<ProviderError> for PasswordError {
    fn from(error: ProviderError) -> PasswordError {
        PasswordError::Unavailable(error.to_string())
    }
}

/// A user, as passwords know them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holder<'a> {
    /// Their name in the roster.
    pub name: &'a str,
    /// Which user of that name they are.
    pub generation: u64,
}

impl<'a> From<&'a Person> for Holder<'a> {
    fn from(person: &'a Person) -> Holder<'a> {
        Holder {
            name: &person.name,
            generation: person.generation,
        }
    }
}

/// What is kept of one password.
#[derive(Serialize, Deserialize)]
struct Kept {
    /// The hash with its parameters and salt, as a PHC string.
    hash: String,
    #[serde(default)]
    generation: u64,
    set_at: u64,
    /// The approval that the session it was chosen from came of
    /// ([`paapeos_core::session::SessionRecord::came_of`]); none for the
    /// server's own command. Undoing that one takes it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    came_of: Option<String>,
    /// Whether all that said who chose it was a cookie ([`Chosen::unproven`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unproven: bool,
}

/// Where a password is chosen from.
#[derive(Debug, Clone, Copy, Default)]
pub struct Chosen<'a> {
    /// The approval that its session came of; none for the server's own
    /// command.
    pub came_of: Option<&'a str>,
    /// Whether whoever chose it had not proved who they are: such a password
    /// signs its user in, and confirms nothing. Else a copy of a cookie would
    /// choose the proof it is asked for.
    pub unproven: bool,
}

/// The password that was looked at and was right, or was just set. It says
/// nothing of itself.
#[derive(Clone, PartialEq, Eq)]
pub struct Checked {
    /// Which one it is: another one has another salt, even of the same word.
    hash: String,
    /// The approval it came of, and so does the session it opens.
    pub came_of: Option<String>,
    /// Whether it confirms nothing ([`Chosen::unproven`]), nor does the
    /// session it opens.
    pub unproven: bool,
}

impl std::fmt::Debug for Checked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Checked(<redacted>)")
    }
}

/// The attempts of one address, or for one name.
struct Tries {
    /// When the window began, in unix seconds.
    since: u64,
    count: u32,
    /// Whether they are for a user: these are never forgotten to make room.
    of_a_user: bool,
}

/// What a typed password may have been meant to be: a telephone's keyboard
/// leaves a space after a word it completed or a text that was pasted, and
/// writes the first letter in the other case. As typed first; how many there
/// are depends on the text alone, never on whose it is.
fn as_typed(password: &str) -> Vec<String> {
    let bare = password.trim();
    let mut rest = bare.chars();
    let turned = rest.next().map(|first| {
        let first: String = match first.is_uppercase() {
            true => first.to_lowercase().collect(),
            false => first.to_uppercase().collect(),
        };
        first + rest.as_str()
    });
    let mut forms = vec![password.to_string()];
    for form in [Some(bare.to_string()), turned].into_iter().flatten() {
        if !forms.contains(&form) {
            forms.push(form);
        }
    }
    forms
}

/// What an attempt from `place` for the user `name` is counted as.
fn counted_as(name: &str, place: &str) -> (String, String) {
    let user: String = name.trim().to_lowercase().chars().take(LONGEST).collect();
    let place = format!("place {}", place_name(place));
    (place, format!("user {user}"))
}

/// The passwords of the users of this server.
pub struct Passwords {
    state: Arc<dyn StateStore>,
    audit: Arc<dyn AuditLog>,
    /// Who has one, by name, with the generation it is of, and whether it
    /// confirms who they are.
    holders: RwLock<BTreeMap<String, (u64, bool)>>,
    /// Attempts by address and by name.
    tries: Mutex<HashMap<String, Tries>>,
    turns: Semaphore,
    /// What an attempt for nobody is compared with.
    nobody: OnceCell<String>,
}

impl Passwords {
    /// Passwords kept in `state`; whoever sets one is recorded in `audit`.
    #[must_use]
    pub fn new(state: Arc<dyn StateStore>, audit: Arc<dyn AuditLog>) -> Passwords {
        Passwords {
            state,
            audit,
            holders: RwLock::default(),
            tries: Mutex::default(),
            turns: Semaphore::new(AT_ONCE),
            nobody: OnceCell::new(),
        }
    }

    /// Reads who has a password, and makes what an attempt for nobody is
    /// compared with: made at the first of them, that one would take twice as
    /// long. Called at start.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    pub async fn load(&self) -> Result<(), PasswordError> {
        let mut found = BTreeMap::new();
        for key in self.state.keys(PREFIX).await? {
            let Some(name) = key.strip_prefix(PREFIX) else {
                continue;
            };
            if let Some(kept) = self.kept(name).await? {
                found.insert(name.to_string(), (kept.generation, !kept.unproven));
            }
        }
        *self.holders.write().unwrap_or_else(PoisonError::into_inner) = found;
        self.nobody().await.map(drop)
    }

    /// Whether one of `users` has a password: nobody is asked for one before.
    /// One that is kept of somebody who left is nobody's.
    pub fn any<'a>(&self, users: impl IntoIterator<Item = Holder<'a>>) -> bool {
        users.into_iter().any(|who| self.has(who))
    }

    /// Whether `who` has one.
    #[must_use]
    pub fn has(&self, who: Holder<'_>) -> bool {
        self.confirms(who).is_some()
    }

    /// The approval that the one of `who` was chosen under; `None` when it is
    /// their own, or they have none.
    ///
    /// # Errors
    ///
    /// When the store cannot say.
    pub async fn chosen_under(&self, who: Holder<'_>) -> Result<Option<String>, PasswordError> {
        let kept = self.kept(who.name).await?;
        let theirs = kept.filter(|kept| kept.generation == who.generation);
        Ok(theirs.and_then(|kept| kept.came_of))
    }

    /// Whether the one of `who` confirms who they are; `None` when they have
    /// none.
    #[must_use]
    pub fn confirms(&self, who: Holder<'_>) -> Option<bool> {
        let holders = self.holders.read().unwrap_or_else(PoisonError::into_inner);
        let (generation, confirms) = holders.get(who.name)?;
        (*generation == who.generation).then_some(*confirms)
    }

    async fn kept(&self, name: &str) -> Result<Option<Kept>, PasswordError> {
        let Some(bytes) = self.state.get(&format!("{PREFIX}{name}")).await? else {
            return Ok(None);
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| PasswordError::Unavailable(format!("what is kept: {error}")))
    }

    /// [`Passwords::look`], when nothing else is asked of whoever has it: the
    /// right one forgets the attempts of its address.
    ///
    /// # Errors
    ///
    /// As [`Passwords::look`].
    pub async fn right(
        &self,
        who: Option<Holder<'_>>,
        typed: &str,
        password: &str,
        place: &str,
        now: u64,
    ) -> Result<Option<Checked>, PasswordError> {
        let right = self.look(who, typed, password, place, now).await?;
        if let (Some(_), Some(who)) = (&right, who) {
            self.came_in(who, place, 1);
        }
        Ok(right)
    }

    /// Whether `password` is the one of `who`, tried from `place` at `now`:
    /// which one it is, for [`Passwords::still`]. `None` for `who` is a name
    /// that nobody has: refused, no sooner than a wrong password, and `typed`
    /// is counted as the name of a user is, or the limit would tell. The
    /// attempt stays counted until [`Passwords::came_in`].
    ///
    /// # Errors
    ///
    /// [`PasswordError::TooMany`] before anything is looked at, and
    /// [`PasswordError::Unavailable`].
    pub async fn look(
        &self,
        who: Option<Holder<'_>>,
        typed: &str,
        password: &str,
        place: &str,
        now: u64,
    ) -> Result<Option<Checked>, PasswordError> {
        let (place, user) = counted_as(who.map_or(typed, |who| who.name), place);
        self.count(&place, &user, who.is_some(), now)?;
        let kept = match who {
            Some(who) if self.has(who) => self.kept(who.name).await?,
            _ => None,
        };
        let checked = kept.map(|kept| Checked {
            hash: kept.hash,
            came_of: kept.came_of,
            unproven: kept.unproven,
        });
        let hash = match &checked {
            Some(checked) => checked.hash.clone(),
            None => self.nobody().await?,
        };
        // Whoever sends a book is wrong without the work of it.
        let forms = match password.chars().count() > LONGEST {
            true => vec![String::new()],
            false => as_typed(password),
        };
        let matches = self
            .work(move || {
                forms.iter().any(|form| {
                    Argon2::default()
                        .verify_password(form.as_bytes(), hash.as_str())
                        .is_ok()
                })
            })
            .await?;
        Ok(checked.filter(|_| matches))
    }

    /// Counts a code of the second factor of `who` (ADR 90), before it is
    /// looked at, among the attempts at their password.
    ///
    /// # Errors
    ///
    /// [`PasswordError::TooMany`]: then it is not looked at.
    pub fn count_code(&self, who: Holder<'_>, place: &str, now: u64) -> Result<(), PasswordError> {
        let (place, user) = counted_as(who.name, place);
        self.count(&place, &user, true, now)
    }

    /// `who` came in from `place` with `right` attempts that were right: what
    /// was tried from there before is forgotten.
    pub fn came_in(&self, who: Holder<'_>, place: &str, right: u32) {
        let (place, user) = counted_as(who.name, place);
        self.forget(&place, &user, right);
    }

    /// Whether the password that was `checked` is still the one of `name`:
    /// asked again once a session was opened with it, since it may have been
    /// changed or taken back while it was looked at.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    pub async fn still(&self, name: &str, checked: &Checked) -> Result<bool, PasswordError> {
        let kept = self.kept(name).await?;
        Ok(kept.is_some_and(|kept| kept.hash == checked.hash))
    }

    /// The hash that an attempt for nobody is compared with.
    async fn nobody(&self) -> Result<String, PasswordError> {
        self.nobody
            .get_or_try_init(|| async {
                let random = crate::forward_auth::random()
                    .ok_or_else(|| PasswordError::Unavailable("no randomness".into()))?;
                self.hash(&random).await
            })
            .await
            .cloned()
    }

    async fn hash(&self, password: &str) -> Result<String, PasswordError> {
        let password = password.to_string();
        self.work(move || {
            Argon2::default()
                .hash_password(password.as_bytes())
                .map(|hash| hash.to_string())
        })
        .await?
        .map_err(|error| PasswordError::Unavailable(error.to_string()))
    }

    /// Runs one hash, in its turn and off the threads that answer requests.
    async fn work<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, PasswordError> {
        let turn = tokio::time::timeout(TURN, self.turns.acquire()).await;
        let Ok(Ok(_turn)) = turn else {
            return Err(PasswordError::Unavailable("too many at once".into()));
        };
        tokio::task::spawn_blocking(work)
            .await
            .map_err(|error| PasswordError::Unavailable(error.to_string()))
    }

    /// Counts an attempt before it is looked at, so that many at once are
    /// counted too. `of_a_user` says whether `user` is one. When no more are
    /// counted, the oldest gives way that is not of a user: names of nobody
    /// neither shut everybody out nor take the count of a user away.
    fn count(
        &self,
        place: &str,
        user: &str,
        of_a_user: bool,
        now: u64,
    ) -> Result<(), PasswordError> {
        let mut tries = self.tries.lock().unwrap_or_else(PoisonError::into_inner);
        tries.retain(|_, one| now.saturating_sub(one.since) < WINDOW);
        for (key, most) in [(place, TRIES_PER_PLACE), (user, TRIES_PER_USER)] {
            if let Some(one) = tries.get(key).filter(|one| one.count >= most) {
                return Err(PasswordError::TooMany {
                    wait: WINDOW.saturating_sub(now.saturating_sub(one.since)).max(1),
                });
            }
        }
        for (key, of_a_user) in [(place, false), (user, of_a_user)] {
            if !tries.contains_key(key) && tries.len() >= COUNTED {
                let its_own = |other: &str| other == place || other == user;
                let others = tries
                    .iter()
                    .filter(|(other, one)| !one.of_a_user && !its_own(other));
                let oldest = others.min_by_key(|(_, one)| one.since);
                if let Some(oldest) = oldest.map(|(other, _)| other.clone()) {
                    tries.remove(&oldest);
                }
            }
            let one = tries.entry(key.to_string()).or_insert(Tries {
                since: now,
                count: 0,
                of_a_user,
            });
            one.count = one.count.saturating_add(1);
            one.of_a_user |= of_a_user;
        }
        Ok(())
    }

    /// The attempts of `place` are forgotten, and `right` of those of `user`.
    fn forget(&self, place: &str, user: &str, right: u32) {
        let mut tries = self.tries.lock().unwrap_or_else(PoisonError::into_inner);
        tries.remove(place);
        if let Some(one) = tries.get_mut(user) {
            one.count = one.count.saturating_sub(right);
        }
    }

    /// Whether `password` may be the one of `who`, by its length and by what
    /// anybody would try first.
    ///
    /// # Errors
    ///
    /// Why it may not.
    pub fn may_be(who: Holder<'_>, password: &str) -> Result<(), PasswordError> {
        let length = password.chars().count();
        if length < SHORTEST {
            return Err(PasswordError::Short);
        }
        if length > LONGEST {
            return Err(PasswordError::Long);
        }
        let plain = password.to_lowercase();
        let mut letters = plain.chars();
        let first = letters.next();
        let one_letter = letters.all(|letter| Some(letter) == first);
        if one_letter || plain == who.name.to_lowercase() || COMMON.contains(&plain.as_str()) {
            return Err(PasswordError::Common);
        }
        Ok(())
    }

    /// Makes `password` the one of `who`, by the word of `by`, chosen `from`
    /// there, at `now`.
    ///
    /// # Errors
    ///
    /// As [`Passwords::may_be`]; [`PasswordError::Unavailable`] when it
    /// cannot be kept or recorded, and then the one before goes on.
    pub async fn set(
        &self,
        by: &str,
        who: Holder<'_>,
        password: &str,
        from: Chosen<'_>,
        now: u64,
    ) -> Result<Checked, PasswordError> {
        let Chosen { came_of, unproven } = from;
        // What a keyboard adds at the ends is not of the password.
        let password = password.trim();
        Self::may_be(who, password)?;
        let hash = self.hash(password).await?;
        let kept = Kept {
            hash: hash.clone(),
            generation: who.generation,
            set_at: now,
            came_of: came_of.map(str::to_string),
            unproven,
        };
        let bytes = serde_json::to_vec(&kept)
            .map_err(|error| PasswordError::Unavailable(error.to_string()))?;
        let key = format!("{PREFIX}{}", who.name);
        let before = self.state.get(&key).await?;
        self.state.put(&key, bytes).await?;
        let recorded = self.record(by, SET_ACTION, who.name, now).await;
        if let Err(error) = recorded {
            match before {
                Some(before) => self.state.put(&key, before).await?,
                None => self.state.delete(&key).await?,
            }
            return Err(error.into());
        }
        self.holders
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(who.name.to_string(), (who.generation, !unproven));
        Ok(Checked {
            hash,
            came_of: came_of.map(str::to_string),
            unproven,
        })
    }

    /// Takes the password of `name` back when it is still the one that was
    /// `checked`: the session it was chosen from ended meanwhile.
    ///
    /// # Errors
    ///
    /// When the store or the audit log fails.
    pub async fn withdraw(
        &self,
        name: &str,
        checked: &Checked,
        now: u64,
    ) -> Result<(), PasswordError> {
        if self.still(name, checked).await? {
            self.drop_one(name).await?;
            self.record("server", TAKEN_BACK_ACTION, name, now).await?;
        }
        Ok(())
    }

    /// Takes the password of `name` back, by the word of `by`, when it came of
    /// the `approval` that is undone: whoever holds that device keeps no way
    /// in. Whether there was one to take, and whether that could be recorded;
    /// it is gone in either case.
    ///
    /// # Errors
    ///
    /// When the store fails: nothing is taken then.
    pub async fn take_back(
        &self,
        by: &str,
        name: &str,
        approval: &str,
        now: u64,
    ) -> Result<(bool, Result<(), PasswordError>), PasswordError> {
        let came_of = self.kept(name).await?.and_then(|kept| kept.came_of);
        if came_of.as_deref() != Some(approval) {
            return Ok((false, Ok(())));
        }
        self.drop_one(name).await?;
        let recorded = self.record(by, TAKEN_BACK_ACTION, name, now).await;
        Ok((true, recorded.map_err(PasswordError::from)))
    }

    async fn drop_one(&self, name: &str) -> Result<(), PasswordError> {
        self.state.delete(&format!("{PREFIX}{name}")).await?;
        self.holders
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(name);
        Ok(())
    }

    async fn record(
        &self,
        by: &str,
        action: &str,
        name: &str,
        now: u64,
    ) -> Result<(), ProviderError> {
        self.audit
            .record(AuditEvent {
                id: String::new(),
                via: None,
                reason: None,
                at: time::rfc3339(now),
                actor: by.to_string(),
                action: action.to_string(),
                target: format!("password of \"{name}\""),
                outcome: AuditOutcome::Succeeded,
                operation: None,
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_store::MemoryStore;

    const ANA: Holder<'static> = Holder {
        name: "ana",
        generation: 0,
    };
    const GOOD: &str = "a long walk home";
    /// By somebody who proved who they are, under no approval.
    const CHOSEN: Chosen<'static> = Chosen {
        came_of: None,
        unproven: false,
    };

    fn of(approval: &str) -> Chosen<'_> {
        Chosen {
            came_of: Some(approval),
            ..CHOSEN
        }
    }

    fn passwords(store: &Arc<MemoryStore>) -> Passwords {
        Passwords::new(store.clone(), store.clone())
    }

    #[tokio::test]
    async fn the_password_that_was_set_is_the_one_that_is_right() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        assert!(!passwords.any([ANA]));
        assert!(passwords
            .right(Some(ANA), "ana", GOOD, "p", 1)
            .await
            .unwrap()
            .is_none());
        passwords.set("ana", ANA, GOOD, CHOSEN, 1).await.unwrap();
        assert!(passwords.any([ANA]) && passwords.has(ANA));
        assert!(passwords
            .right(Some(ANA), "ana", GOOD, "p", 1)
            .await
            .unwrap()
            .is_some());
        for wrong in [
            "",
            "a long walk",
            "a long Walk home",
            "A LONG WALK HOME",
            "a long  walk home",
        ] {
            assert!(passwords
                .right(Some(ANA), "ana", wrong, "p", 1)
                .await
                .unwrap()
                .is_none());
        }
        assert!(passwords
            .right(None, "ana", GOOD, "p", 1)
            .await
            .unwrap()
            .is_none());
        // Kept as a hash, and read again after a restart.
        let kept = store.get("password/ana").await.unwrap().unwrap();
        let kept = String::from_utf8(kept).unwrap();
        assert!(
            kept.contains("$argon2id$") && !kept.contains("walk"),
            "{kept}"
        );
        let after = super::Passwords::new(store.clone(), store.clone());
        assert!(!after.has(ANA));
        after.load().await.unwrap();
        assert!(after.has(ANA));
        assert!(after
            .right(Some(ANA), "ana", GOOD, "p", 2)
            .await
            .unwrap()
            .is_some());
        // Changed: the one before opens nothing.
        after
            .set("ana", ANA, "another long walk", CHOSEN, 3)
            .await
            .unwrap();
        assert!(after
            .right(Some(ANA), "ana", GOOD, "p", 3)
            .await
            .unwrap()
            .is_none());
    }

    /// The same work for all three: a hash that costs as much, in its turn.
    #[tokio::test]
    async fn who_has_none_and_nobody_take_the_work_of_a_wrong_password() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        passwords.set("ana", ANA, GOOD, CHOSEN, 1).await.unwrap();
        let kept = passwords.kept("ana").await.unwrap().unwrap().hash;
        let nobody = passwords.nobody().await.unwrap();
        // `$argon2id$v=19$m=19456,t=2,p=1$` is what it costs.
        let cost = |hash: &str| hash.splitn(5, '$').take(4).collect::<String>();
        assert_eq!(cost(&nobody), cost(&kept));
        let bo = Holder { name: "bo", ..ANA };
        let turns = u32::try_from(AT_ONCE).unwrap();
        let _all = passwords.turns.acquire_many(turns).await.unwrap();
        tokio::time::pause();
        for who in [Some(ANA), Some(bo), None] {
            let since = tokio::time::Instant::now();
            let refused = passwords.right(who, "ana", "not this one", "p", 1).await;
            assert!(
                matches!(refused, Err(PasswordError::Unavailable(_))),
                "{who:?} is answered without the work: {refused:?}"
            );
            assert_eq!(since.elapsed().as_secs(), TURN.as_secs());
        }
    }

    #[tokio::test]
    async fn another_user_of_a_freed_name_does_not_inherit_it() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        passwords.set("ana", ANA, GOOD, CHOSEN, 1).await.unwrap();
        let another = Holder {
            generation: 4,
            ..ANA
        };
        assert!(!passwords.has(another) && !passwords.any([another]));
        assert!(passwords
            .right(Some(another), "ana", GOOD, "p", 1)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn an_attempt_too_many_is_refused_before_it_is_looked_at() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        passwords.set("ana", ANA, GOOD, CHOSEN, 0).await.unwrap();
        for _ in 1..TRIES_PER_PLACE {
            passwords
                .count("place a", "user ana", true, 100)
                .expect("within the limit");
        }
        assert!(passwords
            .right(Some(ANA), "ana", "wrong", "a", 100)
            .await
            .unwrap()
            .is_none());
        // Not even the right one, and it is said for how long.
        let refused = passwords.right(Some(ANA), "ana", GOOD, "a", 160).await;
        assert_eq!(refused, Err(PasswordError::TooMany { wait: 540 }));
        // Somewhere else goes on, and so does this address later.
        assert!(passwords
            .right(Some(ANA), "ana", GOOD, "b", 160)
            .await
            .unwrap()
            .is_some());
        assert!(passwords
            .right(Some(ANA), "ana", GOOD, "a", 700)
            .await
            .unwrap()
            .is_some());
    }

    #[test]
    fn attempts_are_counted_by_address_and_by_name() {
        let passwords = passwords(&Arc::default());
        let count = |place: usize, user: &str| {
            passwords.count(&format!("place {place}"), user, user != "user nobody", 100)
        };
        // For one user from everywhere at once, the name is what ends.
        for place in 0..TRIES_PER_USER as usize {
            assert_eq!(count(place, "user ana"), Ok(()));
        }
        assert_eq!(
            count(100, "user ana"),
            Err(PasswordError::TooMany { wait: WINDOW })
        );
        assert_eq!(count(100, "user bo"), Ok(()));
        // A name that nobody has is counted as one that somebody has.
        for _ in 0..TRIES_PER_PLACE {
            assert_eq!(count(200, "user nobody"), Ok(()));
        }
        assert!(count(200, "user nobody").is_err());
        // The right password takes the address's attempts away, not those
        // of the name: whoever guesses goes on being counted.
        for _ in 0..TRIES_PER_PLACE {
            assert_eq!(count(300, "user bo"), Ok(()));
        }
        passwords.forget("place 300", "user bo", 1);
        assert_eq!(count(300, "user bo"), Ok(()));
        let tries = passwords.tries.lock().unwrap();
        assert_eq!(tries["user bo"].count, TRIES_PER_PLACE + 1);
    }

    /// Hundreds of addresses that try names of nobody fill what is counted:
    /// everybody else goes on, and the count of a user stays.
    #[tokio::test]
    async fn names_of_nobody_shut_nobody_out_and_take_no_count_away() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        let bo = Holder { name: "bo", ..ANA };
        passwords.set("ana", ANA, GOOD, CHOSEN, 0).await.unwrap();
        for place in 0..TRIES_PER_USER {
            let place = format!("place near {place}");
            passwords.count(&place, "user bo", true, 100).unwrap();
        }
        let counted = || passwords.tries.lock().unwrap().len();
        for attempt in 0..COUNTED * 2 {
            let place = format!("place far {}", attempt / TRIES_PER_PLACE as usize);
            let name = format!("user nobody {attempt}");
            passwords.count(&place, &name, false, 101).unwrap();
        }
        assert_eq!(counted(), COUNTED);
        let right = passwords.right(Some(ANA), "ana", GOOD, "home", 102).await;
        assert!(right.unwrap().is_some(), "ana comes in");
        // Whoever guesses the password of bo goes on being counted.
        let refused = passwords.right(Some(bo), "bo", GOOD, "home", 102).await;
        assert_eq!(refused, Err(PasswordError::TooMany { wait: 598 }));
        // An address keeps its own count, however old it is.
        for attempt in 0..TRIES_PER_PLACE {
            let name = format!("user other {attempt}");
            passwords.count("place b", &name, false, 90).unwrap();
        }
        let more = passwords.count("place b", "user another", false, 103);
        assert_eq!(more, Err(PasswordError::TooMany { wait: 587 }));
        assert!(counted() <= COUNTED);
        passwords.count("place b", "user b", false, 800).unwrap();
        assert_eq!(counted(), 2, "ten minutes later all of it is forgotten");
    }

    /// Made at the first attempt for nobody, that one would take twice as long
    /// as any other.
    #[tokio::test]
    async fn what_nobody_is_compared_with_is_made_at_start() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        passwords.load().await.unwrap();
        assert!(passwords.nobody.initialized());
    }

    /// The right password alone takes nothing away while a code is asked
    /// after it: whoever has the password and guesses the code is held by the
    /// limit of their address (ADR 90).
    #[tokio::test]
    async fn codes_are_counted_among_the_attempts_until_somebody_came_in() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        passwords.set("ana", ANA, GOOD, CHOSEN, 0).await.unwrap();
        let looked = passwords.look(Some(ANA), "ana", GOOD, "a", 100).await;
        assert!(looked.unwrap().is_some());
        for _ in 1..TRIES_PER_PLACE {
            passwords.count_code(ANA, "a", 100).unwrap();
        }
        let refused = Err(PasswordError::TooMany { wait: WINDOW });
        assert_eq!(passwords.count_code(ANA, "a", 100), refused);
        let again = passwords.look(Some(ANA), "ana", GOOD, "a", 100).await;
        assert!(matches!(again, Err(PasswordError::TooMany { .. })));
        passwords.came_in(ANA, "a", 2);
        assert_eq!(passwords.count_code(ANA, "a", 100), Ok(()));
        // The wrong ones go on being counted for the user.
        let tries = passwords.tries.lock().unwrap();
        assert_eq!(tries["user ana"].count, TRIES_PER_PLACE - 2 + 1);
    }

    #[test]
    fn what_anybody_would_try_first_is_not_taken() {
        let of = |password: &str| Passwords::may_be(ANA, password);
        assert_eq!(of("short"), Err(PasswordError::Short));
        assert_eq!(of(&"a b".repeat(60)), Err(PasswordError::Long));
        for common in ["12345678", "Password123", "senha123", "aaaaaaaaaa"] {
            assert_eq!(of(common), Err(PasswordError::Common), "{common}");
        }
        let long_name = Holder {
            name: "ana-beatriz",
            generation: 0,
        };
        assert_eq!(
            Passwords::may_be(long_name, "Ana-Beatriz"),
            Err(PasswordError::Common)
        );
        assert_eq!(of(GOOD), Ok(()));
        assert_eq!(of("çãoçãoçã"), Ok(()), "characters, not bytes");
    }

    #[tokio::test]
    async fn what_came_of_an_approval_is_taken_back_and_nothing_else() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        let take = || passwords.take_back("ops", "ana", "a1", 90);
        let set = passwords.set("ana", ANA, GOOD, of("a1"), 60).await;
        assert_eq!(set.unwrap().came_of.as_deref(), Some("a1"));
        // The session it opens is told of it, also after a restart.
        let after = Passwords::new(store.clone(), store.clone());
        after.load().await.unwrap();
        let right = after.right(Some(ANA), "ana", GOOD, "p", 61).await;
        assert_eq!(right.unwrap().unwrap().came_of.as_deref(), Some("a1"));
        assert_eq!(take().await.unwrap(), (true, Ok(())));
        assert!(!passwords.has(ANA));
        let right = passwords.right(Some(ANA), "ana", GOOD, "p", 91).await;
        assert!(right.unwrap().is_none() && store.get("password/ana").await.unwrap().is_none());
        assert_eq!(take().await.unwrap(), (false, Ok(())), "once");
        // One that came of another approval, or of none, stays.
        for from in [of("a2"), CHOSEN] {
            passwords.set("x", ANA, GOOD, from, 60).await.unwrap();
            assert_eq!(take().await.unwrap(), (false, Ok(())));
            assert!(passwords.has(ANA));
        }
        let events = AuditLog::recent(&*store, 10).await.unwrap();
        assert!(events
            .iter()
            .any(|event| event.action == TAKEN_BACK_ACTION && event.actor == "ops"));
    }

    /// It is remembered with the password, and across a restart; one kept
    /// before that was asked goes on confirming who its user is.
    #[tokio::test]
    async fn a_password_that_a_cookie_chose_confirms_nothing() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        assert_eq!(passwords.confirms(ANA), None);
        let by_cookie = Chosen {
            unproven: true,
            ..CHOSEN
        };
        for (from, confirms) in [(by_cookie, false), (CHOSEN, true)] {
            passwords.set("ana", ANA, GOOD, from, 1).await.unwrap();
            let after = Passwords::new(store.clone(), store.clone());
            after.load().await.unwrap();
            for passwords in [&passwords, &after] {
                assert_eq!(passwords.confirms(ANA), Some(confirms));
                let right = passwords.right(Some(ANA), "ana", GOOD, "p", 2).await;
                assert_eq!(right.unwrap().unwrap().unproven, !confirms);
            }
        }
        let kept = store.get("password/ana").await.unwrap().unwrap();
        assert!(!String::from_utf8(kept).unwrap().contains("unproven"));
    }

    #[tokio::test]
    async fn a_password_withdrawn_is_the_one_that_was_set_and_no_other() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        let first = passwords.set("ana", ANA, GOOD, CHOSEN, 1).await.unwrap();
        let second = passwords.set("ana", ANA, GOOD, CHOSEN, 2).await.unwrap();
        passwords.withdraw("ana", &first, 3).await.unwrap();
        assert!(passwords.has(ANA), "another was set meanwhile");
        passwords.withdraw("ana", &second, 3).await.unwrap();
        assert!(!passwords.has(ANA));
    }

    #[tokio::test]
    async fn who_set_it_is_recorded_and_never_what() {
        let store = Arc::<MemoryStore>::default();
        let passwords = passwords(&store);
        passwords.set("server", ANA, GOOD, CHOSEN, 1).await.unwrap();
        let events = AuditLog::recent(&*store, 10).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            (events[0].actor.as_str(), events[0].action.as_str()),
            ("server", SET_ACTION)
        );
        assert!(!format!("{events:?}").contains("walk"));
    }
}
