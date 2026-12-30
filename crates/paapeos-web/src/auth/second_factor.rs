//! The second factor of the users of this server (ADR 90): who has one, how
//! it is turned on and off, and the sign-ins that wait for its code.

use super::{holder_in, note, Auth, Given};
use paapeos_app::passwords::{Holder, PasswordError};
use paapeos_app::second_factor::{
    Answer, Offer, SecondFactorError, SecondFactors, SignIn, Standing, TurnedOn, With,
};
use paapeos_app::sessions::SessionError;
use paapeos_core::apps::Version;
use paapeos_core::contract::SECOND_FACTOR_CLIENT;
use paapeos_core::model::{time, Role};
use paapeos_core::roster::Person;
use paapeos_core::session::{SessionKind, SessionRecord};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// The programs that say their version, by the product of their
/// `User-Agent`.
const PRODUCTS: [&str; 2] = ["paapeos-client/", "paapeos-desktop/"];
/// The most sessions whose version is known at once.
const PROGRAMS: usize = 4096;

/// The version of the program behind each session, as its last request said
/// it. In memory: it is only a word of advice.
#[derive(Default)]
pub(super) struct Programs(Mutex<HashMap<String, Version>>);

fn none_kept() -> SecondFactorError {
    SecondFactorError::Unavailable("none are kept here".into())
}

fn ended() -> SecondFactorError {
    SecondFactorError::Unavailable("the session has ended".into())
}

/// Why a code was not looked at.
#[derive(Debug)]
pub(crate) enum CodeError {
    /// Too many attempts: seconds to wait.
    TooMany(u64),
    /// The server cannot now.
    Unavailable,
}

impl From<PasswordError> for CodeError {
    fn from(error: PasswordError) -> CodeError {
        match error {
            PasswordError::TooMany { wait } => CodeError::TooMany(wait),
            _ => CodeError::Unavailable,
        }
    }
}

impl From<SecondFactorError> for CodeError {
    fn from(error: SecondFactorError) -> CodeError {
        eprintln!("paapeos-web: {error}");
        CodeError::Unavailable
    }
}

impl Auth {
    fn factors(&self) -> Result<&SecondFactors, SecondFactorError> {
        self.second_factors.as_deref().ok_or_else(none_kept)
    }

    /// How the second factor of the user `name` stands; `None` when they have
    /// none. An error is no answer: nobody is let in on it.
    pub(crate) async fn second_factor(
        &self,
        name: &str,
    ) -> Result<Option<Standing>, SecondFactorError> {
        let roster = self.roster();
        match holder_in(&roster, name) {
            Some(who) => self.factors()?.standing(who).await,
            None => Ok(None),
        }
    }

    /// Shows a key to the user `name` in `session`, whose password was just
    /// typed there ([`SecondFactors::begin`]).
    pub(crate) async fn begin_second_factor(
        &self,
        name: &str,
        session: &str,
    ) -> Result<(), SecondFactorError> {
        let roster = self.roster();
        let who = holder_in(&roster, name).ok_or_else(ended)?;
        let factors = self.factors()?;
        factors.begin(who, session, time::now_unix()).await
    }

    /// The key that `session` is shown, for the app of the user `name`;
    /// `None` before their password was typed there.
    pub(crate) fn second_factor_offer(
        &self,
        name: &str,
        session: &str,
    ) -> Result<Option<Offer>, SecondFactorError> {
        let roster = self.roster();
        let Some(who) = roster.get(name) else {
            return Ok(None);
        };
        let now = time::now_unix();
        self.factors()?
            .offer(Holder::from(who), session, who.shown(), now)
    }

    /// Turns the second factor of the user `name` on from `session`, with the
    /// first `code` of the key it was shown.
    pub(crate) async fn turn_on_second_factor(
        &self,
        name: &str,
        session: &str,
        code: &str,
    ) -> Result<TurnedOn, SecondFactorError> {
        let factors = self.factors()?;
        let roster = self.roster();
        let who = holder_in(&roster, name).ok_or_else(ended)?;
        let from = self.record_of(session).await.ok_or_else(ended)?;
        let now = time::now_unix();
        let came_of = SessionRecord::came_of(&from);
        let on = factors.turn_on(who, session, code, came_of, now).await?;
        // As with a password: the session may have been undone meanwhile, and
        // then so is what was done from it.
        if !self.session_live(session, now).await {
            factors.withdraw(name, &on, now).await?;
            return Err(ended());
        }
        Ok(on)
    }

    /// What the device of `session` is called; empty when it has ended.
    pub(crate) async fn device_of(&self, session: &str) -> String {
        let record = self.record_of(session).await;
        record.map_or_else(String::new, |record| record.device)
    }

    /// Whether `typed` is a code of `person`, typed from `place`: counted
    /// among the attempts at their password before it is looked at.
    pub(crate) async fn check_code(
        &self,
        person: &Person,
        typed: &str,
        place: &str,
    ) -> Result<Option<With>, CodeError> {
        let now = time::now_unix();
        self.count_code(Holder::from(person), place, now)?;
        let factors = self.factors()?;
        Ok(factors.check(Holder::from(person), typed, now).await?)
    }

    fn count_code(&self, who: Holder<'_>, place: &str, now: u64) -> Result<(), CodeError> {
        let passwords = self.passwords.as_ref().ok_or(CodeError::Unavailable)?;
        Ok(passwords.count_code(who, place, now)?)
    }

    /// Turns the second factor of the user `name` off, by the word of `by`:
    /// whether they had one. `None` when nobody has that name.
    pub(crate) async fn turn_off_second_factor(
        &self,
        by: &str,
        name: &str,
    ) -> Result<Option<bool>, SecondFactorError> {
        let roster = self.roster();
        let Some(who) = holder_in(&roster, name) else {
            return Ok(None);
        };
        let off = self.factors()?.turn_off(by, who, time::now_unix());
        Ok(Some(off.await?))
    }

    /// Has a sign-in whose password was right wait for its code: the ticket
    /// that names it.
    pub(crate) fn wait_for_code(&self, sign_in: SignIn) -> Result<String, SecondFactorError> {
        self.factors()?.wait(sign_in, time::now_unix())
    }

    /// The sign-in that `ticket` names, and whether it still waits.
    pub(crate) fn waits_for_code(&self, ticket: &str, kind: SessionKind) -> Option<(SignIn, bool)> {
        let factors = self.factors().ok()?;
        factors.waiting(ticket, kind, time::now_unix())
    }

    /// What becomes of the sign-in that `ticket` names with the code `typed`
    /// from `place`, and whose it is while they are a user.
    pub(crate) async fn answer_code(
        &self,
        ticket: &str,
        kind: SessionKind,
        typed: &str,
        place: &str,
    ) -> Result<(Answer, Option<Person>), CodeError> {
        let now = time::now_unix();
        let factors = self.factors()?;
        let Some((waits, open)) = factors.waiting(ticket, kind, now) else {
            return Ok((Answer::Over(None), None));
        };
        // Somebody taken out meanwhile, also when added again, has no sign-in.
        let person = self.roster().get(&waits.name).cloned();
        let person = person.filter(|person| person.generation == waits.generation);
        let Some(person) = person.filter(|_| open) else {
            return Ok((Answer::Over(Some(Box::new(waits))), None));
        };
        self.count_code(Holder::from(&person), place, now)?;
        let answer = factors.answer(ticket, kind, typed, now).await?;
        Ok((answer, Some(person)))
    }

    /// Takes back the second factor turned on under the approval `one`:
    /// whether there was one.
    pub(super) async fn take_back_second_factor(
        &self,
        by: &str,
        one: &Given,
        now: u64,
        wrong: &mut Option<SessionError>,
    ) -> Result<bool, SessionError> {
        let Some(factors) = &self.second_factors else {
            return Ok(false);
        };
        let (taken, recorded) = factors
            .take_back(by, one.user(), &one.approval.id, now)
            .await
            .map_err(|error| SessionError::Store(error.to_string()))?;
        if let Err(error) = recorded {
            note(wrong, SessionError::NotAudited(error.to_string()))?;
        }
        Ok(taken)
    }

    /// Notes the version of the program behind `session`, when its
    /// `User-Agent` says one.
    pub(crate) fn note_program(&self, session: &str, user_agent: &str) {
        let said = PRODUCTS
            .iter()
            .find_map(|product| user_agent.strip_prefix(product))
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|version| version.parse::<Version>().ok());
        let Some(version) = said else {
            return;
        };
        let mut programs = self
            .programs
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = programs.get_mut(session) {
            *known = version;
        } else if programs.len() < PROGRAMS {
            programs.insert(session.to_string(), version);
        }
    }

    /// The applications of the user `name` that do not know how to ask for a
    /// code, each with its version: they came by since the server started.
    pub(crate) async fn applications_without_codes(&self, name: &str) -> Vec<String> {
        let (Some(sessions), Ok(first)) = (&self.sessions, SECOND_FACTOR_CLIENT.parse::<Version>())
        else {
            return Vec::new();
        };
        let everybody = super::everyone();
        let listed = sessions.list(&everybody, time::now_unix()).await;
        let listed = listed.unwrap_or_default();
        let mut programs = self
            .programs
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        programs.retain(|id, _| listed.iter().any(|record| record.id == *id));
        let mut older: Vec<String> = listed
            .iter()
            .filter(|record| record.kind == SessionKind::Device)
            .filter(|record| {
                record.principal.name == name && record.principal.role != Role::Machine
            })
            .filter_map(|record| {
                let version = programs
                    .get(&record.id)
                    .filter(|version| **version < first)?;
                Some(format!("{} ({version})", record.device))
            })
            .collect();
        older.sort();
        older.dedup();
        older
    }
}
