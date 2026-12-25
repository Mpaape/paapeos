//! Credentials of programs (ADR 22): issued, listed and revoked by an
//! operator, and by anyone else for programs of their own (ADR 52), kept
//! in the internal database through the [`StateStore`] port, under
//! `credentials/<id>`.
//!
//! Only the digest of a token's secret is kept. A token is checked against
//! the store at every request, so a revoked credential is refused at the
//! program's next request, without a restart. Issuing and revoking are
//! recorded in the audit log before anything changes.

use paapeos_core::credentials::{
    holder, valid_name, ActorKind, CredentialRecord, NewCredential, SsoBound,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::people::{Own, OwnGrant};
use paapeos_core::ports::{AuditLog, StateStore};
use paapeos_core::session::SecretDigest;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Where the records live in the state store.
const KEY_PREFIX: &str = "credentials/";
/// Where each credential's name points to its id, so single sign-on can
/// tell a name is a program's without reading the records (ADR 22).
pub const NAME_PREFIX: &str = "credential-names/";
/// When each credential was last used (`credential-used/<id>`), kept
/// apart from the record so that noting a use never writes the record a
/// revocation removes.
const USED_PREFIX: &str = "credential-used/";
/// A use is noted at most once a minute per credential.
const USE_EVERY: u64 = 60;
/// Where single sign-on binds the names of people to their subject
/// (`sso/names/<provider>/<name>`): a credential never takes one.
const SSO_NAMES: &str = "sso/names/";
/// The most credentials one server keeps.
pub const MAX_CREDENTIALS: usize = 1000;
/// The most credentials a person who is no operator keeps.
pub const MAX_OWN_CREDENTIALS: usize = 8;
/// The kinds of program a person who is no operator may issue one to.
pub const OWN_KINDS: [ActorKind; 2] = [ActorKind::Agent, ActorKind::Client];
/// The longest a credential may be issued for, in days.
pub const MAX_DAYS: u64 = 3650;
/// The longest, in seconds, a credential of somebody known only through
/// single sign-on lasts after their last sign-in: 30 days.
pub const SSO_LASTS: u64 = 30 * 86_400;
/// The audit action of a sign-in extending one.
pub const RENEW_ACTION: &str = "credential.renew";
/// The audit action of issuing one.
pub const CREATE_ACTION: &str = "credential.create";
/// The audit action of revoking one.
pub const REVOKE_ACTION: &str = "credential.revoke";

/// When a credential of somebody from single sign-on ends, given what was
/// asked for and that they are known to be there at `now`.
fn sso_end(asked_until: Option<u64>, now: u64) -> u64 {
    let latest = now.saturating_add(SSO_LASTS);
    asked_until.map_or(latest, |asked| asked.min(latest))
}

/// Given only for a person signed in as themselves: whether a credential
/// they issued is still theirs (ADR 44). It is how one who is no operator
/// lists and revokes their own.
pub type StillTheirs<'a> = Option<&'a (dyn Fn(&CredentialRecord) -> bool + Send + Sync)>;

/// Why a credential was not issued or revoked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialError {
    /// Who asks may not do it: an operator issues, lists and revokes any
    /// credential, a person those of their own programs, both only up to
    /// their own role.
    NotAllowed(String),
    /// A browser session alone asked for a program that acts: whoever holds
    /// it has to prove who they are first, or a copied cookie would become a
    /// credential that outlives it (ADR 12).
    NeedsProof,
    /// Too many proofs failed in a short time: none is looked at until
    /// `retry_after`, the right one neither.
    TooMany {
        /// When to try again.
        retry_after: std::time::Duration,
    },
    /// What was asked is not valid: the name, the kind, the duration.
    Invalid(String),
    /// The name is already taken: by a credential, an API token or a
    /// person.
    Taken(String),
    /// [`MAX_CREDENTIALS`] are issued.
    Full,
    /// The person, no operator, already keeps [`MAX_OWN_CREDENTIALS`].
    OwnFull,
    /// The store could not be read or written.
    Store(String),
    /// The change could not be recorded; the message says whether it was
    /// made anyway.
    NotAudited(String),
}

impl std::fmt::Display for CredentialError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CredentialError::NotAllowed(why)
            | CredentialError::Invalid(why)
            | CredentialError::Taken(why)
            | CredentialError::Store(why)
            | CredentialError::NotAudited(why) => f.write_str(why),
            CredentialError::NeedsProof => f.write_str(
                "to give a program the role operator from a browser, type the token you signed in with, on the Programs page (/credentials)",
            ),
            CredentialError::TooMany { retry_after } => write!(
                f,
                "too many attempts in a short time: try again in {} s",
                retry_after.as_secs().max(1)
            ),
            CredentialError::Full => write!(
                f,
                "{MAX_CREDENTIALS} credentials are issued, the most this server keeps: revoke some first"
            ),
            CredentialError::OwnFull => write!(
                f,
                "you have {MAX_OWN_CREDENTIALS} credentials, the most one person keeps: revoke one first"
            ),
        }
    }
}

impl std::error::Error for CredentialError {}

/// A request to issue a credential, with what the front end made up for
/// it: the id and the digest of the secret it will hand out once.
#[derive(Debug, Clone)]
pub struct Issue {
    /// What was asked.
    pub request: NewCredential,
    /// 32 hexadecimal digits.
    pub id: String,
    /// The digest of the token's secret.
    pub secret: SecretDigest,
    /// Whether the issuer is a person signing in for themselves (ADR 31):
    /// only a person may grant what is their own (`reads`), never a
    /// program issuing for another.
    pub by_person: bool,
    /// The issuer's access generation in the roster, when they are one of its
    /// people (ADR 44).
    pub owner_generation: Option<u64>,
    /// Who the issuer is at the identity provider, when they signed in
    /// through single sign-on and are not a person of the roster (ADR 52):
    /// the credential then lasts [`SSO_LASTS`] at most.
    pub sso: Option<String>,
    /// When the session it is issued from was opened, when there is one.
    pub from: Option<u64>,
}

/// The credentials use case.
pub struct Credentials {
    store: Arc<dyn StateStore>,
    audit: Arc<dyn AuditLog>,
    /// Held while a name is checked and a credential written, so two
    /// requests cannot take the same name.
    issuing: tokio::sync::Mutex<()>,
    /// Verification holds a read lock through its last-use write; revocation
    /// holds the write lock through every delete, so no use can be recreated
    /// after its credential has gone.
    lifecycle: tokio::sync::RwLock<()>,
    /// The last use noted in this process, used to avoid reading the separate
    /// last-use key on every authentication.
    last_used: Mutex<HashMap<String, u64>>,
}

/// Who a live credential is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    /// The program, with the role it was given.
    pub principal: Principal,
    /// What kind of program.
    pub kind: ActorKind,
    /// What it reads of its issuer's own things (ADR 31).
    pub grant: Option<OwnGrant>,
    /// The person it acts for (ADR 49): who issued it, or, when a program
    /// did, whose program that is.
    pub owner: String,
}

impl Credentials {
    /// Credentials kept in `store`, recorded in `audit`.
    #[must_use]
    pub fn new(store: Arc<dyn StateStore>, audit: Arc<dyn AuditLog>) -> Credentials {
        Credentials {
            store,
            audit,
            issuing: tokio::sync::Mutex::new(()),
            lifecycle: tokio::sync::RwLock::new(()),
            last_used: Mutex::new(HashMap::new()),
        }
    }

    /// Who the credential `id` is, when `presented` is the digest of its
    /// secret and it is live at `now`; with its kind. The digest is
    /// compared in constant time.
    ///
    /// # Errors
    ///
    /// [`CredentialError::Store`] when the store cannot be read.
    pub async fn verify(
        &self,
        id: &str,
        presented: &SecretDigest,
        now: u64,
    ) -> Result<Option<Verified>, CredentialError> {
        self.verify_owned(id, presented, now, |_| true).await
    }

    /// As [`Credentials::verify`], and refused unless `owned` says the
    /// credential still belongs to its issuer (ADR 44): not once they left
    /// the roster, nor when the person of that name is now another one.
    ///
    /// # Errors
    ///
    /// [`CredentialError::Store`] when the store fails.
    pub async fn verify_owned(
        &self,
        id: &str,
        presented: &SecretDigest,
        now: u64,
        owned: impl Fn(&CredentialRecord) -> bool,
    ) -> Result<Option<Verified>, CredentialError> {
        let _lifecycle = self.lifecycle.read().await;
        // Authentication reads only the credential record. Last use is
        // throttled in memory rather than read back on every request.
        let Some(record) = self.record(id).await? else {
            return Ok(None);
        };
        let valid = record.secret.matches(presented) && record.live(now) && owned(&record);
        let note = valid && {
            let mut noted = self.last_used.lock().unwrap_or_else(|e| e.into_inner());
            if noted
                .get(id)
                .is_some_and(|last| now.saturating_sub(*last) < USE_EVERY)
            {
                false
            } else {
                noted.insert(id.to_string(), now);
                true
            }
        };
        if note {
            // Best effort: a store that cannot note the use still lets the
            // program in; the list then shows an older use.
            let _ = self
                .store
                .put(&used_key(id), now.to_string().into_bytes())
                .await;
        }
        Ok(valid.then(|| Verified {
            principal: record.principal(),
            kind: record.kind,
            grant: record.grant(),
            owner: paapeos_core::credentials::holder(&record.owner).to_string(),
        }))
    }

    /// The credentials `by` reaches, live or expired, newest first: every
    /// one for an operator, their own for a person.
    ///
    /// # Errors
    ///
    /// [`CredentialError::NotAllowed`] for anyone who is neither, and
    /// [`CredentialError::Store`].
    pub async fn list(
        &self,
        by: &Principal,
        theirs: StillTheirs<'_>,
    ) -> Result<Vec<CredentialRecord>, CredentialError> {
        let own = reach(by, theirs)?;
        let mut all = self.all().await?;
        all.retain(|record| reaches(by, own, record));
        for record in &mut all {
            record.last_used_at = self.read_last_used(&record.id).await;
        }
        all.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(all)
    }

    /// Whether a credential has the name `name`.
    ///
    /// # Errors
    ///
    /// [`CredentialError::Store`].
    pub async fn name_taken(&self, name: &str) -> Result<bool, CredentialError> {
        Ok(self.all().await?.iter().any(|record| record.name == name))
    }

    /// Issues the credential `issue` describes, for `by`, at `now`.
    /// `reserved` says whether a name belongs to someone else already (an
    /// API token, a person with a session): such a name is refused, so an
    /// actor in the audit log is always one holder.
    ///
    /// # Errors
    ///
    /// [`CredentialError::NotAllowed`] when `by` is neither an operator nor
    /// a person signed in as themselves, asks for a role above their own or
    /// one no program may hold, or, being no operator, for a kind not in
    /// [`OWN_KINDS`];
    /// [`CredentialError::Invalid`] for a name, kind, id or duration that
    /// is not valid; [`CredentialError::Taken`]; [`CredentialError::Full`];
    /// [`CredentialError::OwnFull`];
    /// [`CredentialError::Store`]; [`CredentialError::NotAudited`] when the
    /// request cannot be recorded (nothing is issued then).
    pub async fn issue(
        &self,
        by: &Principal,
        issue: Issue,
        reserved: impl Fn(&str) -> bool,
        now: u64,
    ) -> Result<CredentialRecord, CredentialError> {
        let request = issue.request;
        let operator = by.role.may_act();
        if !operator && !(issue.by_person && by.role.for_people()) {
            return Err(CredentialError::NotAllowed(
                "only an operator, or a person signed in as themselves, may issue a credential"
                    .into(),
            ));
        }
        if !request.role.for_people() || request.role > by.role {
            return Err(CredentialError::NotAllowed(format!(
                "a {} may issue a credential with the role member, viewer or operator, up to their own",
                by.role.slug()
            )));
        }
        // It would do what its device may not do today, and outlive it.
        if request.role.may_read() {
            crate::sessions::FirstDay::over()
                .map_err(|day| CredentialError::NotAllowed(day.to_string()))?;
        }
        if !valid_name(&request.name) {
            return Err(CredentialError::Invalid(format!(
                "\"{}\" is not a valid name: 1 to 64 letters, digits, - _ ., not starting with sso-",
                request.name
            )));
        }
        if !request.kind.for_programs() {
            return Err(CredentialError::Invalid(
                "the kind must be agent, client or app".into(),
            ));
        }
        if !operator && !OWN_KINDS.contains(&request.kind) {
            return Err(CredentialError::NotAllowed(format!(
                "a {} may issue a credential of the kind agent or client",
                by.role.slug()
            )));
        }
        let mut expires_at = match request.expires_in_days {
            None => None,
            Some(days) if (1..=MAX_DAYS).contains(&days) => Some(now + days * 86_400),
            Some(_) => {
                return Err(CredentialError::Invalid(format!(
                    "expires_in_days must be from 1 to {MAX_DAYS}"
                )))
            }
        };
        let reads = granted_reads(&request.reads, issue.by_person)?;
        if !reads.is_empty() && request.kind == ActorKind::Machine {
            return Err(CredentialError::Invalid(
                "a machine's credential reads nobody's own things".into(),
            ));
        }
        let id_ok = issue.id.len() == 32 && issue.id.bytes().all(|b| b.is_ascii_hexdigit());
        if !id_ok {
            return Err(CredentialError::Invalid(
                "the id must be 32 hexadecimal digits".into(),
            ));
        }
        let _issuing = self.issuing.lock().await;
        let all = self.all().await?;
        let people = self
            .store
            .keys(SSO_NAMES)
            .await
            .map_err(|error| CredentialError::Store(error.to_string()))?;
        let a_person = people
            .iter()
            .any(|key| key.rsplit('/').next() == Some(request.name.as_str()));
        if reserved(&request.name)
            || a_person
            || all.iter().any(|record| record.name == request.name)
        {
            return Err(CredentialError::Taken(format!(
                "the name \"{}\" is already taken by a credential, an API token or a person",
                request.name
            )));
        }
        if all.len() >= MAX_CREDENTIALS {
            return Err(CredentialError::Full);
        }
        let own = all.iter().filter(|record| record.owner == by.name);
        if !operator && own.count() >= MAX_OWN_CREDENTIALS {
            return Err(CredentialError::OwnFull);
        }
        // One issued by a credential rests on whoever that one rests on, so
        // that it cannot outlast them.
        let sso = issue.sso.or_else(|| {
            let issuer = all.iter().find(|record| record.name == by.name)?;
            Some(issuer.sso.as_ref()?.person.clone())
        });
        let sso = sso.map(|person| {
            let asked_until = expires_at;
            expires_at = Some(sso_end(asked_until, now));
            SsoBound {
                person,
                asked_until,
            }
        });
        let record = CredentialRecord {
            id: issue.id,
            name: request.name,
            kind: request.kind,
            role: request.role,
            owner: by.name.clone(),
            created_at: now,
            expires_at,
            secret: issue.secret,
            reads,
            last_used_at: None,
            owner_generation: issue.owner_generation,
            sso,
            from: issue.from,
        };
        let target = describe(&record);
        self.audit
            .record(event(
                &by.name,
                CREATE_ACTION,
                &target,
                AuditOutcome::Requested,
                now,
            ))
            .await
            .map_err(|error| {
                CredentialError::NotAudited(format!(
                    "the request could not be recorded, so nothing was issued: {error}"
                ))
            })?;
        let bytes = serde_json::to_vec(&record)
            .map_err(|error| CredentialError::Store(error.to_string()))?;
        // Cleanup and revocation cannot mistake the index's earlier write
        // for an orphan while the record is being written.
        let _lifecycle = self.lifecycle.write().await;
        let mut written = self
            .store
            .put(&name_key(&record.name), record.id.clone().into_bytes())
            .await;
        if written.is_ok() {
            written = self.store.put(&key(&record.id), bytes).await;
        }
        let outcome = match &written {
            Ok(()) => AuditOutcome::Succeeded,
            Err(error) => AuditOutcome::Failed(error.to_string()),
        };
        let recorded = self
            .audit
            .record(event(&by.name, CREATE_ACTION, &target, outcome, now))
            .await;
        written.map_err(|error| CredentialError::Store(error.to_string()))?;
        if let Err(error) = recorded {
            return Err(CredentialError::NotAudited(format!(
                "the credential was issued but its result could not be recorded; revoke it if unsure: {error}"
            )));
        }
        Ok(record)
    }

    /// Revokes the credential `id` for `by`: its next request is refused.
    /// Returns the last event, or `None` when `by` reaches no such
    /// credential, as for [`Credentials::list`] (nothing is recorded then).
    ///
    /// # Errors
    ///
    /// [`CredentialError::NotAllowed`] when `by` is neither an operator nor
    /// a person signed in as themselves;
    /// [`CredentialError::Store`]; [`CredentialError::NotAudited`] when an
    /// event cannot be recorded (nothing is revoked when the request
    /// cannot be).
    pub async fn revoke(
        &self,
        by: &Principal,
        id: &str,
        theirs: StillTheirs<'_>,
        now: u64,
    ) -> Result<Option<AuditEvent>, CredentialError> {
        self.revoke_because(by, id, theirs, now, None).await
    }

    async fn revoke_because(
        &self,
        by: &Principal,
        id: &str,
        theirs: StillTheirs<'_>,
        now: u64,
        reason: Option<&str>,
    ) -> Result<Option<AuditEvent>, CredentialError> {
        let own = reach(by, theirs)?;
        let _lifecycle = self.lifecycle.write().await;
        let Some(record) = self.record(id).await? else {
            return Ok(None);
        };
        if !reaches(by, own, &record) {
            return Ok(None);
        }
        let target = match reason {
            Some(reason) => format!("{}: {reason}", describe(&record)),
            None => describe(&record),
        };
        self.audit
            .record(event(
                &by.name,
                REVOKE_ACTION,
                &target,
                AuditOutcome::Requested,
                now,
            ))
            .await
            .map_err(|error| {
                CredentialError::NotAudited(format!(
                    "the request could not be recorded, so nothing was revoked: {error}"
                ))
            })?;
        // Always try every key. The record decides whether the credential is
        // revoked; index and last-use failures are reported as leftovers.
        let record_deleted = self.store.delete(&key(id)).await;
        let name_deleted = self.store.delete(&name_key(&record.name)).await;
        let used_deleted = self.store.delete(&used_key(id)).await;
        self.last_used
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        let mut failures = Vec::new();
        if let Err(error) = &record_deleted {
            failures.push(format!("credential record: {error}"));
        }
        if let Err(error) = &name_deleted {
            failures.push(format!("name index: {error}"));
        }
        if let Err(error) = &used_deleted {
            failures.push(format!("last-use entry: {error}"));
        }
        let detail = if failures.is_empty() {
            String::new()
        } else if record_deleted.is_err() {
            format!("the credential was not revoked; {}", failures.join("; "))
        } else {
            format!(
                "the credential was revoked, but leftover state remains: {}",
                failures.join("; ")
            )
        };
        let outcome = if failures.is_empty() {
            AuditOutcome::Succeeded
        } else {
            AuditOutcome::Failed(detail.clone())
        };
        let done = event(&by.name, REVOKE_ACTION, &target, outcome, now);
        self.audit.record(done.clone()).await.map_err(|error| {
            CredentialError::NotAudited(format!(
                "the revocation was tried but its result could not be recorded: {error}"
            ))
        })?;
        if failures.is_empty() {
            Ok(Some(done))
        } else {
            Err(CredentialError::Store(detail))
        }
    }

    /// Revokes every credential selected by `matches`, as `by` with
    /// `reason`. Returns how many were revoked.
    ///
    /// # Errors
    ///
    /// The first [`CredentialError`]; the others are still tried.
    pub async fn revoke_where(
        &self,
        matches: impl Fn(&CredentialRecord) -> bool,
        by: &str,
        reason: &str,
        now: u64,
    ) -> Result<usize, CredentialError> {
        let actor = Principal {
            name: by.to_string(),
            role: Role::Operator,
        };
        let mut revoked = 0;
        let mut first = None;
        for record in self.all().await? {
            if !matches(&record) {
                continue;
            }
            match self
                .revoke_because(&actor, &record.id, None, now, Some(reason))
                .await
            {
                Ok(Some(_)) => revoked += 1,
                Ok(None) => {}
                Err(error) => {
                    first.get_or_insert(error);
                }
            }
        }
        match first {
            Some(error) => Err(error),
            None => Ok(revoked),
        }
    }

    /// Revokes, for `by`, what `owner` issued from a session opened at `since`
    /// or later, whose device's approval was undone (ADR 86), and whatever
    /// those credentials issued in turn. Returns how many. Whoever is
    /// signed in to issue one still is: end their sessions first.
    ///
    /// # Errors
    ///
    /// The first [`CredentialError`]; the others are still tried.
    pub async fn take_back(
        &self,
        by: &str,
        owner: &str,
        since: u64,
        now: u64,
    ) -> Result<usize, CredentialError> {
        let mut left = self.all().await?;
        let mut gone: Vec<String> = Vec::new();
        loop {
            let goes = |record: &CredentialRecord| {
                let theirs =
                    holder(&record.owner) == owner && record.from.is_some_and(|from| from >= since);
                theirs || gone.contains(&record.owner)
            };
            let (more, stay): (Vec<_>, Vec<_>) = left.into_iter().partition(goes);
            if more.is_empty() {
                break;
            }
            gone.extend(more.into_iter().map(|record| record.name));
            left = stay;
        }
        let why = "the approval of the device it was issued from was undone";
        self.revoke_where(|record| gone.contains(&record.name), by, why, now)
            .await
    }

    /// Extends the live credentials that rest on `person`, who just signed
    /// in through single sign-on as `signed_in`, to [`SSO_LASTS`] from
    /// `now`, and never past what was asked for each. One with a role above
    /// the one the provider gives them now is left to end, as is one that
    /// already ended. Returns how many were extended.
    ///
    /// # Errors
    ///
    /// [`CredentialError::Store`], and [`CredentialError::NotAudited`] when
    /// an extension cannot be recorded (that one is not made).
    pub async fn renew_sso(
        &self,
        person: &str,
        signed_in: &Principal,
        now: u64,
    ) -> Result<usize, CredentialError> {
        let _lifecycle = self.lifecycle.write().await;
        let mut renewed = 0;
        for mut record in self.all().await? {
            let Some(sso) = record.sso.as_ref().filter(|sso| sso.person == person) else {
                continue;
            };
            let end = sso_end(sso.asked_until, now);
            if !record.live(now)
                || record.role > signed_in.role
                || record.expires_at.is_none_or(|current| end <= current)
            {
                continue;
            }
            let target = describe(&record);
            let renew = |outcome| event(&signed_in.name, RENEW_ACTION, &target, outcome, now);
            self.audit
                .record(renew(AuditOutcome::Requested))
                .await
                .map_err(|error| CredentialError::NotAudited(error.to_string()))?;
            record.expires_at = Some(end);
            let bytes = serde_json::to_vec(&record)
                .map_err(|error| CredentialError::Store(error.to_string()))?;
            let written = self.store.put(&key(&record.id), bytes).await;
            let outcome = match &written {
                Ok(()) => AuditOutcome::Succeeded,
                Err(error) => AuditOutcome::Failed(error.to_string()),
            };
            let recorded = self.audit.record(renew(outcome)).await;
            written.map_err(|error| CredentialError::Store(error.to_string()))?;
            recorded.map_err(|error| CredentialError::NotAudited(error.to_string()))?;
            renewed += 1;
        }
        Ok(renewed)
    }

    /// Removes last-use entries with no credential and name indexes that
    /// point to no credential. Returns how many orphaned keys were removed.
    ///
    /// # Errors
    ///
    /// [`CredentialError::Store`] when a key cannot be inspected or removed;
    /// every other orphan is still tried.
    pub async fn cleanup_orphans(&self) -> Result<usize, CredentialError> {
        let _lifecycle = self.lifecycle.write().await;
        let mut removed = 0;
        let mut first = None;
        for prefix in [USED_PREFIX, NAME_PREFIX] {
            let keys = self
                .store
                .keys(prefix)
                .await
                .map_err(|error| CredentialError::Store(error.to_string()))?;
            for orphan in keys {
                let suffix = orphan.trim_start_matches(prefix);
                let id = if prefix == USED_PREFIX {
                    suffix.to_string()
                } else {
                    match self.store.get(&orphan).await {
                        Ok(Some(bytes)) => String::from_utf8(bytes).unwrap_or_default(),
                        Ok(None) => {
                            // A concurrent external removal needs no cleanup.
                            continue;
                        }
                        Err(error) => {
                            first.get_or_insert_with(|| {
                                CredentialError::Store(format!("{orphan}: {error}"))
                            });
                            continue;
                        }
                    }
                };
                let credential = match self.record(&id).await {
                    Ok(record) => record,
                    Err(error) => {
                        first.get_or_insert(error);
                        continue;
                    }
                };
                if credential.is_some() {
                    continue;
                }
                match self.store.delete(&orphan).await {
                    Ok(()) => {
                        removed += 1;
                        self.last_used
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&id);
                    }
                    Err(error) => {
                        first.get_or_insert_with(|| {
                            CredentialError::Store(format!("{orphan}: {error}"))
                        });
                    }
                }
            }
        }
        match first {
            Some(error) => Err(error),
            None => Ok(removed),
        }
    }

    async fn record(&self, id: &str) -> Result<Option<CredentialRecord>, CredentialError> {
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(None);
        }
        let Some(bytes) = self
            .store
            .get(&key(id))
            .await
            .map_err(|error| CredentialError::Store(error.to_string()))?
        else {
            return Ok(None);
        };
        let Ok(record) = serde_json::from_slice::<CredentialRecord>(&bytes) else {
            return Ok(None);
        };
        Ok(Some(record))
    }

    async fn read_last_used(&self, id: &str) -> Option<u64> {
        self.store
            .get(&used_key(id))
            .await
            .ok()
            .flatten()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .and_then(|text| text.parse().ok())
    }

    async fn all(&self) -> Result<Vec<CredentialRecord>, CredentialError> {
        let keys = self
            .store
            .keys(KEY_PREFIX)
            .await
            .map_err(|error| CredentialError::Store(error.to_string()))?;
        let mut all = Vec::with_capacity(keys.len());
        for key in keys {
            let id = key.trim_start_matches(KEY_PREFIX);
            if let Some(record) = self.record(id).await? {
                all.push(record);
            }
        }
        Ok(all)
    }
}

/// How far `by` reaches: every credential (`None`) for an operator, else
/// only their own, which takes a person signed in as themselves.
fn reach<'a>(by: &Principal, theirs: StillTheirs<'a>) -> Result<StillTheirs<'a>, CredentialError> {
    if by.role.may_act() {
        return Ok(None);
    }
    match theirs {
        Some(still) if by.role.for_people() => Ok(Some(still)),
        _ => Err(CredentialError::NotAllowed(
            "only an operator, or a person signed in as themselves, may see or revoke credentials"
                .into(),
        )),
    }
}

/// Whether `record` is within the reach `own` gives `by`.
fn reaches(by: &Principal, own: StillTheirs<'_>, record: &CredentialRecord) -> bool {
    own.is_none_or(|still| record.owner == by.name && still(record))
}

fn key(id: &str) -> String {
    format!("{KEY_PREFIX}{id}")
}

fn used_key(id: &str) -> String {
    format!("{USED_PREFIX}{id}")
}

fn name_key(name: &str) -> String {
    format!("{NAME_PREFIX}{name}")
}

/// What a grant of `reads` holds, each kind once: a kind this build knows,
/// granted by a person signed in as themselves (ADR 31).
pub(crate) fn granted_reads(reads: &[Own], by_person: bool) -> Result<Vec<Own>, CredentialError> {
    let mut reads = reads.to_vec();
    reads.sort_unstable();
    reads.dedup();
    if reads.contains(&Own::Unknown) {
        return Err(CredentialError::Invalid(
            "reads names messages, photos, study, files or apps".into(),
        ));
    }
    if !reads.is_empty() && !by_person {
        return Err(CredentialError::NotAllowed(
            "only a person may grant a program what is their own, signed in as themselves".into(),
        ));
    }
    Ok(reads)
}

/// What a grant adds to an audit target, such as `, reading ana's
/// messages`; nothing when nothing is read.
pub(crate) fn reading(person: &str, reads: &[Own]) -> String {
    if reads.is_empty() {
        return String::new();
    }
    let what: Vec<&str> = reads.iter().map(|own| own.slug()).collect();
    format!(", reading {person}'s {}", what.join(" and "))
}

/// The credential as the audit log names it.
fn describe(record: &CredentialRecord) -> String {
    let reads = reading(&record.owner, &record.reads);
    format!(
        "{} credential {} ({}, {}{reads})",
        record.kind.slug(),
        record.name,
        record.role.slug(),
        &record.id[..8.min(record.id.len())]
    )
}

fn event(actor: &str, action: &str, target: &str, outcome: AuditOutcome, now: u64) -> AuditEvent {
    AuditEvent {
        id: String::new(),
        via: None,
        reason: None,
        at: time::rfc3339(now),
        actor: actor.to_string(),
        action: action.to_string(),
        target: target.to_string(),
        outcome,
        operation: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::async_trait;
    use paapeos_core::ports::{ProviderError, ProviderResult};
    use paapeos_store::MemoryStore;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn operator() -> Principal {
        Principal {
            name: "phone".into(),
            role: Role::Operator,
        }
    }

    fn issue(name: &str, id: u8) -> Issue {
        Issue {
            request: NewCredential {
                name: name.into(),
                kind: ActorKind::Agent,
                role: Role::Viewer,
                expires_in_days: None,
                reads: Vec::new(),
            },
            id: format!("{id:032x}"),
            secret: SecretDigest([id; 32]),
            by_person: true,
            owner_generation: None,
            sso: None,
            from: None,
        }
    }

    #[tokio::test]
    async fn what_was_issued_from_a_device_is_taken_back_with_all_that_came_of_it() {
        let (credentials, _) = use_case();
        let who = |name: &str| Principal {
            name: name.into(),
            role: Role::Operator,
        };
        let (phone, ana) = (who("phone"), who("ana"));
        for (at, (by, name, from)) in [
            (&ana, "old", Some(99)),
            (&ana, "with-a-token", None),
            (&ana, "helper", Some(100)),
            // Of a program that she let in, and of the credential itself.
            (&who("ana/laptop"), "of-a-program", Some(150)),
            (&who("helper"), "in-turn", None),
            (&phone, "of-another", Some(120)),
        ]
        .into_iter()
        .enumerate()
        {
            let id = u8::try_from(at).unwrap();
            let mut asked = issue(name, id);
            asked.from = from;
            let made = credentials.issue(by, asked, |_| false, 200 + at as u64);
            assert_eq!(made.await.unwrap().from, from);
        }
        let taken = credentials.take_back("phone", "ana", 100, 300).await;
        assert_eq!(taken, Ok(3));
        let mut left: Vec<String> = credentials
            .list(&phone, None)
            .await
            .unwrap()
            .into_iter()
            .map(|record| record.name)
            .collect();
        left.sort();
        assert_eq!(left, ["of-another", "old", "with-a-token"]);
    }

    #[tokio::test]
    async fn a_credential_of_somebody_from_single_sign_on_lasts_thirty_days() {
        const DAY: u64 = 86_400;
        let (credentials, _) = use_case();
        let alex = operator();
        let from_sso = |name: &str, id: u8, days: Option<u64>| {
            let mut asked = issue(name, id);
            asked.sso = Some("provider:alex".into());
            asked.request.expires_in_days = days;
            asked.request.role = Role::Operator;
            asked
        };
        let ends = |record: &CredentialRecord| record.expires_at.map(|end| end / DAY);
        let new = |asked: Issue| credentials.issue(&alex, asked, |_| false, 0);
        let endless = new(from_sso("endless", 1, None)).await.unwrap();
        let long = new(from_sso("long", 2, Some(365))).await.unwrap();
        let short = new(from_sso("short", 3, Some(20))).await.unwrap();
        assert_eq!(
            [ends(&endless), ends(&long), ends(&short)],
            [Some(30), Some(30), Some(20)]
        );
        // Anyone else's is as asked.
        let house = new(issue("house", 4)).await.unwrap();
        assert_eq!(house.expires_at, None);
        // What one of those issues rests on the same person.
        let program = Principal {
            name: "endless".into(),
            role: Role::Operator,
        };
        let mut asked = issue("child", 5);
        asked.by_person = false;
        let child = credentials
            .issue(&program, asked, |_| false, 0)
            .await
            .unwrap();
        assert_eq!(ends(&child), Some(30));

        // Somebody else signing in changes nothing; their own sign-in on the
        // tenth day moves the end to the fortieth, never past what was asked.
        let now = 10 * DAY;
        let other = credentials.renew_sso("provider:sam", &alex, now).await;
        assert_eq!(other.unwrap(), 0);
        assert_eq!(
            credentials
                .renew_sso("provider:alex", &alex, now)
                .await
                .unwrap(),
            3
        );
        let after = credentials.list(&alex, None).await.unwrap();
        let end_of = |name: &str| ends(after.iter().find(|r| r.name == name).unwrap());
        for name in ["endless", "long", "child"] {
            assert_eq!(end_of(name), Some(40), "{name}");
        }
        assert_eq!(end_of("short"), Some(20));
        assert_eq!(end_of("house"), None);
        // A lower role at the provider extends nothing above it, and what
        // has ended stays ended.
        let viewer = Principal {
            name: "phone".into(),
            role: Role::Viewer,
        };
        let renewed = credentials.renew_sso("provider:alex", &viewer, 20 * DAY);
        assert_eq!(renewed.await.unwrap(), 1, "only the viewer's child");
        let renewed = credentials.renew_sso("provider:alex", &alex, 41 * DAY);
        assert_eq!(renewed.await.unwrap(), 1, "the child only: it was live");
    }

    fn use_case() -> (Credentials, Arc<MemoryStore>) {
        let store = Arc::new(MemoryStore::default());
        (Credentials::new(store.clone(), store.clone()), store)
    }

    #[derive(Default)]
    struct InstrumentedStore {
        inner: MemoryStore,
        fail_delete: Mutex<Option<String>>,
        gets: AtomicUsize,
    }

    impl InstrumentedStore {
        fn fail_delete(&self, key: String) {
            *self.fail_delete.lock().unwrap() = Some(key);
        }

        fn clear_failure(&self) {
            *self.fail_delete.lock().unwrap() = None;
        }
    }

    #[async_trait]
    impl StateStore for InstrumentedStore {
        async fn get(&self, key: &str) -> ProviderResult<Option<Vec<u8>>> {
            self.gets.fetch_add(1, Ordering::SeqCst);
            self.inner.get(key).await
        }

        async fn put(&self, key: &str, value: Vec<u8>) -> ProviderResult<()> {
            self.inner.put(key, value).await
        }

        async fn delete(&self, key: &str) -> ProviderResult<()> {
            if self.fail_delete.lock().unwrap().as_deref() == Some(key) {
                return Err(ProviderError::Unreachable("injected delete failure".into()));
            }
            self.inner.delete(key).await
        }

        async fn keys(&self, prefix: &str) -> ProviderResult<Vec<String>> {
            self.inner.keys(prefix).await
        }
    }

    fn instrumented() -> (Credentials, Arc<InstrumentedStore>, Arc<MemoryStore>) {
        let store = Arc::new(InstrumentedStore::default());
        let audit = Arc::new(MemoryStore::default());
        (Credentials::new(store.clone(), audit.clone()), store, audit)
    }

    #[tokio::test]
    async fn a_use_is_noted_at_most_once_a_minute_and_listed() {
        let (credentials, _store) = use_case();
        let record = credentials
            .issue(&operator(), issue("hermes", 1), |_| false, 100)
            .await
            .unwrap();
        async fn listed(credentials: &Credentials) -> Option<u64> {
            credentials.list(&operator(), None).await.unwrap()[0].last_used_at
        }
        assert_eq!(listed(&credentials).await, None, "never used yet");
        let secret = SecretDigest([1; 32]);
        credentials.verify(&record.id, &secret, 200).await.unwrap();
        assert_eq!(listed(&credentials).await, Some(200));
        credentials.verify(&record.id, &secret, 230).await.unwrap();
        assert_eq!(listed(&credentials).await, Some(200), "within the minute");
        credentials.verify(&record.id, &secret, 261).await.unwrap();
        assert_eq!(listed(&credentials).await, Some(261));
        // A wrong secret is no use.
        credentials
            .verify(&record.id, &SecretDigest([2; 32]), 400)
            .await
            .unwrap();
        assert_eq!(listed(&credentials).await, Some(261));
        let info = credentials.list(&operator(), None).await.unwrap()[0].info();
        assert!(info.last_used_at.unwrap().starts_with("1970-01-01T00:04"));
    }

    #[tokio::test]
    async fn issued_verified_listed_and_revoked() {
        let (credentials, store) = use_case();
        let record = credentials
            .issue(&operator(), issue("hermes", 1), |_| false, 100)
            .await
            .unwrap();
        assert_eq!(record.owner, "phone");
        let verified = credentials
            .verify(&record.id, &SecretDigest([1; 32]), 101)
            .await
            .unwrap()
            .expect("valid");
        assert_eq!(verified.principal.name, "hermes");
        assert_eq!(verified.kind, ActorKind::Agent);
        assert_eq!(verified.owner, "phone");
        assert!(credentials
            .verify(&record.id, &SecretDigest([2; 32]), 101)
            .await
            .unwrap()
            .is_none());
        assert_eq!(credentials.list(&operator(), None).await.unwrap().len(), 1);
        let done = credentials
            .revoke(&operator(), &record.id, None, 102)
            .await
            .unwrap()
            .expect("there");
        assert_eq!(done.outcome, AuditOutcome::Succeeded);
        assert!(credentials
            .verify(&record.id, &SecretDigest([1; 32]), 103)
            .await
            .unwrap()
            .is_none());
        let log = AuditLog::recent(store.as_ref(), 10).await.unwrap();
        assert!(log.iter().any(|event| event.action == CREATE_ACTION));
        assert!(log.iter().any(|event| event.action == REVOKE_ACTION));
    }

    #[tokio::test]
    async fn names_are_one_holder_and_a_viewers_program_issues_nothing() {
        let (credentials, _) = use_case();
        credentials
            .issue(&operator(), issue("hermes", 1), |_| false, 100)
            .await
            .unwrap();
        assert!(matches!(
            credentials
                .issue(&operator(), issue("hermes", 2), |_| false, 100)
                .await,
            Err(CredentialError::Taken(_))
        ));
        assert!(matches!(
            credentials
                .issue(&operator(), issue("tv", 3), |name| name == "tv", 100)
                .await,
            Err(CredentialError::Taken(_))
        ));
        let viewer = Principal {
            name: "tv".into(),
            role: Role::Viewer,
        };
        // A viewer's program, not the viewer signed in as themselves.
        let mut by_program = issue("x", 4);
        by_program.by_person = false;
        assert!(matches!(
            credentials.issue(&viewer, by_program, |_| false, 100).await,
            Err(CredentialError::NotAllowed(_))
        ));
        assert!(matches!(
            credentials.list(&viewer, None).await,
            Err(CredentialError::NotAllowed(_))
        ));
        let mut machine = issue("m", 5);
        machine.request.role = Role::Machine;
        assert!(matches!(
            credentials
                .issue(&operator(), machine, |_| false, 100)
                .await,
            Err(CredentialError::NotAllowed(_))
        ));
        let mut person = issue("p", 6);
        person.request.kind = ActorKind::Person;
        assert!(matches!(
            credentials.issue(&operator(), person, |_| false, 100).await,
            Err(CredentialError::Invalid(_))
        ));
    }

    #[tokio::test]
    async fn a_person_manages_only_the_programs_of_their_own() {
        let (credentials, store) = use_case();
        let ana = Principal {
            name: "ana".into(),
            role: Role::Member,
        };
        let still = |record: &CredentialRecord| record.owner_generation.is_none();
        let still: StillTheirs<'_> = Some(&still);
        let mine = |name: &str, id: u8| {
            let mut mine = issue(name, id);
            mine.request.role = Role::Member;
            mine
        };
        let theirs = credentials
            .issue(&operator(), issue("lab", 1), |_| false, 100)
            .await
            .unwrap();

        // Above their role, another kind of program, or not in person.
        let mut machine = mine("m", 2);
        machine.request.kind = ActorKind::Machine;
        let mut app = mine("a", 3);
        app.request.kind = ActorKind::App;
        let mut by_program = mine("p", 4);
        by_program.by_person = false;
        for refused in [issue("v", 5), machine, app, by_program] {
            assert!(matches!(
                credentials.issue(&ana, refused, |_| false, 100).await,
                Err(CredentialError::NotAllowed(_))
            ));
        }

        let mut granted = mine("ana-1", 10);
        granted.request.reads = vec![Own::Messages];
        let own = credentials
            .issue(&ana, granted, |_| false, 100)
            .await
            .unwrap();
        assert_eq!(own.grant().unwrap().person, "ana");
        let listed = credentials.list(&ana, still).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, own.id);

        // Another's is as if it were not there, and nothing is recorded.
        let before = store.recent(100).await.unwrap().len();
        assert_eq!(
            credentials
                .revoke(&ana, &theirs.id, still, 101)
                .await
                .unwrap(),
            None
        );
        assert_eq!(store.recent(100).await.unwrap().len(), before);
        // Without saying who asks in person, nothing is shown or revoked.
        assert!(matches!(
            credentials.list(&ana, None).await,
            Err(CredentialError::NotAllowed(_))
        ));
        assert!(matches!(
            credentials.revoke(&ana, &own.id, None, 101).await,
            Err(CredentialError::NotAllowed(_))
        ));
        // Another person of the same name reaches none of the first one's.
        let not_the_same = |_: &CredentialRecord| false;
        assert!(credentials
            .list(&ana, Some(&not_the_same))
            .await
            .unwrap()
            .is_empty());

        for n in 11..(10 + u8::try_from(MAX_OWN_CREDENTIALS).unwrap()) {
            credentials
                .issue(&ana, mine(&format!("ana-{n}"), n), |_| false, 100)
                .await
                .unwrap();
        }
        assert_eq!(
            credentials
                .issue(&ana, mine("one-more", 30), |_| false, 100)
                .await,
            Err(CredentialError::OwnFull)
        );
        assert!(credentials
            .revoke(&ana, &own.id, still, 102)
            .await
            .unwrap()
            .is_some());
        credentials
            .issue(&ana, mine("one-more", 30), |_| false, 103)
            .await
            .unwrap();
        // An operator sees them all and is bound by no such limit.
        assert_eq!(
            credentials.list(&operator(), None).await.unwrap().len(),
            MAX_OWN_CREDENTIALS + 1
        );
    }

    #[tokio::test]
    async fn an_expired_credential_is_refused() {
        let (credentials, _) = use_case();
        let mut short = issue("short", 1);
        short.request.expires_in_days = Some(1);
        let record = credentials
            .issue(&operator(), short, |_| false, 0)
            .await
            .unwrap();
        let digest = SecretDigest([1; 32]);
        assert!(credentials
            .verify(&record.id, &digest, 86_399)
            .await
            .unwrap()
            .is_some());
        assert!(credentials
            .verify(&record.id, &digest, 86_400)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn a_name_a_person_signed_in_with_is_never_a_programs() {
        let (credentials, store) = use_case();
        StateStore::put(
            store.as_ref(),
            "sso/names/0123abcd/alex",
            b"fingerprint".to_vec(),
        )
        .await
        .unwrap();
        assert!(matches!(
            credentials
                .issue(&operator(), issue("alex", 1), |_| false, 100)
                .await,
            Err(CredentialError::Taken(_))
        ));
        // A credential's name is indexed for single sign-on, and freed when
        // it is revoked.
        let record = credentials
            .issue(&operator(), issue("hermes", 2), |_| false, 100)
            .await
            .unwrap();
        let indexed = StateStore::get(store.as_ref(), "credential-names/hermes")
            .await
            .unwrap();
        assert_eq!(indexed, Some(record.id.clone().into_bytes()));
        credentials
            .revoke(&operator(), &record.id, None, 101)
            .await
            .unwrap();
        assert!(StateStore::get(store.as_ref(), "credential-names/hermes")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn only_a_person_grants_what_is_their_own_and_only_theirs() {
        let (credentials, store) = use_case();
        let mut granted = issue("ana-helper", 7);
        granted.request.reads = vec![Own::Study, Own::Messages, Own::Study];
        let record = credentials
            .issue(&operator(), granted, |_| false, 1_000)
            .await
            .unwrap();
        assert_eq!(record.reads, vec![Own::Messages, Own::Study]);
        let grant = record.grant().unwrap();
        // The grant is for its issuer, never a person named in the request.
        assert_eq!(grant.person, "phone");
        let verified = credentials
            .verify(&record.id, &SecretDigest([7; 32]), 1_001)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(verified.kind, ActorKind::Agent);
        assert_eq!(verified.grant, Some(grant));
        let events = store.recent(10).await.unwrap();
        assert!(events[0]
            .target
            .contains("reading phone's messages and study"));

        // A program cannot pass on its issuer's things.
        let mut laundered = issue("second-hand", 8);
        laundered.request.reads = vec![Own::Photos];
        laundered.by_person = false;
        assert!(matches!(
            credentials
                .issue(&operator(), laundered, |_| false, 1_000)
                .await,
            Err(CredentialError::NotAllowed(_))
        ));
        // A machine's credential reads nobody's things.
        let mut machine = issue("backup", 9);
        machine.request.kind = ActorKind::Machine;
        machine.request.reads = vec![Own::Photos];
        assert!(matches!(
            credentials
                .issue(&operator(), machine, |_| false, 1_000)
                .await,
            Err(CredentialError::Invalid(_))
        ));
        // Without reads there is no grant.
        let plain = credentials
            .issue(&operator(), issue("plain", 10), |_| false, 1_000)
            .await
            .unwrap();
        assert_eq!(plain.grant(), None);
    }

    #[tokio::test]
    async fn verification_reads_only_the_credential_record() {
        let (credentials, store, _audit) = instrumented();
        let record = credentials
            .issue(&operator(), issue("hermes", 1), |_| false, 100)
            .await
            .unwrap();
        store.gets.store(0, Ordering::SeqCst);
        assert!(credentials
            .verify(&record.id, &SecretDigest([1; 32]), 200)
            .await
            .unwrap()
            .is_some());
        assert_eq!(store.gets.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn verify_and_revoke_never_leave_a_recreated_last_use_entry() {
        let (credentials, store) = use_case();
        let credentials = Arc::new(credentials);
        for n in 1..=4_u8 {
            let record = credentials
                .issue(
                    &operator(),
                    issue(&format!("hermes-{n}"), n),
                    |_| false,
                    100,
                )
                .await
                .unwrap();
            credentials
                .verify(&record.id, &SecretDigest([n; 32]), 200)
                .await
                .unwrap();
            let verifying = {
                let credentials = credentials.clone();
                let id = record.id.clone();
                tokio::spawn(
                    async move { credentials.verify(&id, &SecretDigest([n; 32]), 261).await },
                )
            };
            let revoking = {
                let credentials = credentials.clone();
                let id = record.id.clone();
                tokio::spawn(async move { credentials.revoke(&operator(), &id, None, 262).await })
            };
            verifying.await.unwrap().unwrap();
            revoking.await.unwrap().unwrap();
            assert_eq!(store.get(&used_key(&record.id)).await.unwrap(), None);
        }
    }

    #[tokio::test]
    async fn orphaned_last_use_and_name_entries_are_reconciled() {
        let (credentials, store) = use_case();
        let live = credentials
            .issue(&operator(), issue("hermes", 1), |_| false, 100)
            .await
            .unwrap();
        credentials
            .verify(&live.id, &SecretDigest([1; 32]), 200)
            .await
            .unwrap();
        let missing = "f".repeat(32);
        store
            .put(&used_key(&missing), b"200".to_vec())
            .await
            .unwrap();
        store
            .put(&name_key("orphan"), missing.clone().into_bytes())
            .await
            .unwrap();
        assert_eq!(credentials.cleanup_orphans().await.unwrap(), 2);
        assert_eq!(store.get(&used_key(&missing)).await.unwrap(), None);
        assert_eq!(store.get(&name_key("orphan")).await.unwrap(), None);
        assert!(store.get(&used_key(&live.id)).await.unwrap().is_some());
        assert!(store.get(&name_key(&live.name)).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_partial_revocation_reports_leftovers_and_cleans_them_later() {
        let (credentials, store, audit) = instrumented();
        let record = credentials
            .issue(&operator(), issue("hermes", 1), |_| false, 100)
            .await
            .unwrap();
        credentials
            .verify(&record.id, &SecretDigest([1; 32]), 200)
            .await
            .unwrap();
        store.fail_delete(used_key(&record.id));
        let error = credentials
            .revoke(&operator(), &record.id, None, 300)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("revoked, but leftover"),
            "{error}"
        );
        assert_eq!(store.get(&key(&record.id)).await.unwrap(), None);
        assert_eq!(store.get(&name_key(&record.name)).await.unwrap(), None);
        assert!(store.get(&used_key(&record.id)).await.unwrap().is_some());
        let latest = audit.recent(1).await.unwrap().remove(0);
        assert!(
            matches!(latest.outcome, AuditOutcome::Failed(ref why) if why.contains("leftover"))
        );
        store.clear_failure();
        assert_eq!(credentials.cleanup_orphans().await.unwrap(), 1);
        assert_eq!(store.get(&used_key(&record.id)).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_failed_record_delete_means_the_credential_was_not_revoked() {
        let (credentials, store, audit) = instrumented();
        let record = credentials
            .issue(&operator(), issue("hermes", 1), |_| false, 100)
            .await
            .unwrap();
        credentials
            .verify(&record.id, &SecretDigest([1; 32]), 200)
            .await
            .unwrap();
        store.fail_delete(key(&record.id));
        let error = credentials
            .revoke(&operator(), &record.id, None, 300)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("not revoked"), "{error}");
        assert!(store.get(&key(&record.id)).await.unwrap().is_some());
        assert_eq!(store.get(&name_key(&record.name)).await.unwrap(), None);
        assert_eq!(store.get(&used_key(&record.id)).await.unwrap(), None);
        let latest = audit.recent(1).await.unwrap().remove(0);
        assert!(
            matches!(latest.outcome, AuditOutcome::Failed(ref why) if why.contains("not revoked"))
        );
    }
}
