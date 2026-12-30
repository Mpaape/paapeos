//! Machines: enrolment, sessions, heartbeats, and what operators do to them.

use super::cluster::{agent_may_announce, keep_cluster_side, SERVER_INCARNATION};
use super::secret::new_secret;
use super::{
    actions, printable, provider, refused, store_error, Pool, PoolError, CREDENTIAL_PREFIX,
    ENROLMENT_PREFIX, RETRIES,
};
use super::{conflict, hash_secret};
use crate::detect::{Caller, Watcher};
use paapeos_core::api::pool::{
    CreateEnrolment, DrainRequest, EnrolmentCreated, HeartbeatRequest, HeartbeatResponse,
    JoinRequest, JoinResponse, LabelsRequest, MachineList, MachineRemoved, MachineView,
    PoolRefusalKind, SessionRequest, SessionResponse,
};
use paapeos_core::detect::report::{NetworkReport, Turn};
use paapeos_core::model::{time, AuditOutcome, Principal};
use paapeos_core::pool::lifecycle::{self, Contact};
use paapeos_core::pool::{
    availability, limits, AttemptKey, Changes, Enrolment, Holding, Join, Machine, MachineId,
    StoreError, TransitionError,
};

/// How often, at most, joins refused before a token was proven are
/// written to the audit log, counted together.
pub(super) const REFUSED_JOINS_EVERY_SECONDS: u64 = 60;

/// The actor of what a caller who proved nothing did.
const ANONYMOUS: &str = "anonymous";

/// How long a machine asked to upgrade holds one of the `at_once` places.
pub(super) const UPGRADE_SECONDS: u64 = 30 * 60;
/// When a machine that did not upgrade is asked again: the next night.
pub(super) const UPGRADE_AGAIN_SECONDS: u64 = 20 * 3600;

/// What the read API shows of a machine's physical identity: enough to
/// tell two apart, not the identity itself.
pub(super) fn identity_fingerprint(identity: &str) -> String {
    let digest = hash_secret(identity);
    let hex: String = digest.0[..6]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("sha256:{hex}")
}

/// Joins refused before a token was proven, not yet in the audit log.
#[derive(Debug, Default)]
pub(super) struct RefusedJoins {
    /// How many since the last record.
    count: u64,
    /// Why the last one was refused, in the server's words.
    last: String,
    /// When the last record was written.
    recorded_unix: Option<u64>,
}

impl RefusedJoins {
    /// Counts one more refusal, and gives what to record when one is due:
    /// how many, and the last reason.
    fn count(&mut self, reason: &str, now: u64) -> Option<(u64, String)> {
        self.count += 1;
        reason.clone_into(&mut self.last);
        self.due(now)
    }

    /// What to record at `now`, when refusals are counted and the last
    /// record is old enough.
    fn due(&mut self, now: u64) -> Option<(u64, String)> {
        let recent = self
            .recorded_unix
            .is_some_and(|at| now < at.saturating_add(REFUSED_JOINS_EVERY_SECONDS));
        if self.count == 0 || recent {
            return None;
        }
        self.recorded_unix = Some(now);
        Some((std::mem::take(&mut self.count), self.last.clone()))
    }
}

impl Pool {
    // ------------------------------------------------------------ operators

    /// An operator creates a single-use enrolment token, valid for the
    /// time asked or `[pool] enrolment_ttl_seconds`. The token is in the
    /// answer and nowhere else; the store keeps its hash.
    ///
    /// # Errors
    ///
    /// A [`PoolRefusalKind::Policy`] refusal for a caller who is not an
    /// operator, [`PoolRefusalKind::Invalid`] for a validity or note out of
    /// bounds, and [`PoolError::Unavailable`].
    pub async fn create_enrolment(
        &self,
        actor: &Principal,
        request: CreateEnrolment,
    ) -> Result<EnrolmentCreated, PoolError> {
        let note = request.note.clone().unwrap_or_default();
        let target = format!("enrolment token {}", printable(&note, 128));
        self.operator(
            actor,
            actions::ENROLMENT,
            &target,
            "create enrolment tokens",
        )
        .await?;
        if let Err(error) = request.validate() {
            let error = refused(PoolRefusalKind::Invalid, error.to_string());
            return Err(self
                .refuse(&actor.name, actions::ENROLMENT, &target, error)
                .await);
        }
        let target = match request.machine {
            Some(id) => {
                if let Err(error) = self.known_machine(id).await {
                    return Err(self
                        .refuse(&actor.name, actions::ENROLMENT, &target, error)
                        .await);
                }
                format!("{target}, for machine {id}")
            }
            None => target,
        };
        let now = self.now();
        let ttl = request
            .ttl_seconds
            .unwrap_or(self.settings.enrolment_ttl_seconds);
        let token = new_secret(ENROLMENT_PREFIX)?;
        let enrolment = Enrolment {
            hash: hash_secret(&token),
            created_by: actor.name.clone(),
            created_unix: now,
            expires_unix: now.saturating_add(ttl),
            note: request.note,
            used: None,
            machine: request.machine,
        };
        let expires_at = time::rfc3339(enrolment.expires_unix);
        let target = format!("{target}, expires {expires_at}");
        self.record(
            &actor.name,
            actions::ENROLMENT,
            &target,
            AuditOutcome::Requested,
        )
        .await?;
        // Tokens that expired or were used are of no more use: the audit
        // log keeps who created and used them.
        let pruned = self.store.prune_enrolments(now).await.map_err(provider);
        let created = match pruned {
            Ok(_) => self
                .store
                .create_enrolment(enrolment)
                .await
                .map_err(store_error),
            Err(error) => Err(error),
        };
        match created {
            Ok(()) => {
                self.record(
                    &actor.name,
                    actions::ENROLMENT,
                    &target,
                    AuditOutcome::Succeeded,
                )
                .await?;
                Ok(EnrolmentCreated { token, expires_at })
            }
            Err(error) => {
                self.record(
                    &actor.name,
                    actions::ENROLMENT,
                    &target,
                    AuditOutcome::Failed(error.to_string()),
                )
                .await?;
                Err(error)
            }
        }
    }

    /// An operator drains a machine (`drain: true`): it finishes what it
    /// runs and takes nothing new, until an operator lets it take work
    /// again (`drain: false`). Separate from whether it is online.
    ///
    /// # Errors
    ///
    /// A [`PoolRefusalKind::Policy`] refusal for a caller who is not an
    /// operator, [`PoolRefusalKind::NotFound`], and [`PoolError::Unavailable`].
    pub async fn drain(
        &self,
        actor: &Principal,
        id: MachineId,
        request: DrainRequest,
    ) -> Result<MachineView, PoolError> {
        let verb = if request.drain { "drain" } else { "resume" };
        let target = format!("machine {id}: {verb}");
        self.operator(actor, actions::DRAIN, &target, "drain machines")
            .await?;
        self.change_machine(actor, actions::DRAIN, &target, id, |machine| {
            Ok(machine.drained(request.drain))
        })
        .await
    }

    /// An operator replaces the labels of a machine that are not under
    /// `self.` (those come from the machine). Only operator labels are
    /// trusted for policy.
    ///
    /// # Errors
    ///
    /// A [`PoolRefusalKind::Policy`] refusal for a caller who is not an
    /// operator, [`PoolRefusalKind::Invalid`] for a label that breaks a
    /// rule, [`PoolRefusalKind::NotFound`], and [`PoolError::Unavailable`].
    pub async fn set_labels(
        &self,
        actor: &Principal,
        id: MachineId,
        request: LabelsRequest,
    ) -> Result<MachineView, PoolError> {
        let shown: Vec<String> = request
            .labels
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        let target = format!("machine {id}: labels {}", shown.join(","));
        self.operator(actor, actions::LABELS, &target, "label machines")
            .await?;
        self.change_machine(actor, actions::LABELS, &target, id, |machine| {
            machine
                .with_operator_labels(request.labels.clone())
                .map_err(|error| refused(PoolRefusalKind::Invalid, error.to_string()))
        })
        .await
    }

    /// Writes what `change` makes of machine `id`, audited as `action` by
    /// `actor`, reading again on a conflict.
    pub(super) async fn change_machine<F>(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
        id: MachineId,
        change: F,
    ) -> Result<MachineView, PoolError>
    where
        F: Fn(&Machine) -> Result<Machine, PoolError>,
    {
        let machine = match self.known_machine(id).await {
            Ok(machine) => machine,
            Err(error) => return Err(self.refuse(&actor.name, action, target, error).await),
        };
        if let Err(error) = change(&machine) {
            return Err(self.refuse(&actor.name, action, target, error).await);
        }
        self.record(&actor.name, action, target, AuditOutcome::Requested)
            .await?;
        let mut outcome = Err(conflict());
        for _ in 0..RETRIES {
            let machine = match self.known_machine(id).await {
                Ok(machine) => machine,
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            };
            let next = match change(&machine) {
                Ok(next) => next,
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            };
            match self
                .store
                .update_machine(next.clone(), machine.version)
                .await
            {
                Ok(()) => {
                    outcome = Ok(next);
                    break;
                }
                Err(StoreError::Conflict(_)) => continue,
                Err(error) => {
                    outcome = Err(store_error(error));
                    break;
                }
            }
        }
        match outcome {
            Ok(machine) => {
                self.record(&actor.name, action, target, AuditOutcome::Succeeded)
                    .await?;
                self.wants_schedule();
                self.view_of(machine).await
            }
            Err(error) => {
                self.record(
                    &actor.name,
                    action,
                    target,
                    AuditOutcome::Failed(error.to_string()),
                )
                .await?;
                Err(error)
            }
        }
    }

    /// An operator removes a machine: it is drained first, so nothing new
    /// is placed on it, then what it had reserved or fetched goes back to
    /// the queue (it never ran), what it ran becomes uncertain and follows
    /// its lease, and its credential stops working. It may join again with
    /// a new token.
    ///
    /// # Errors
    ///
    /// A [`PoolRefusalKind::Policy`] refusal for a caller who is not an
    /// operator, [`PoolRefusalKind::NotFound`], and [`PoolError::Unavailable`].
    pub async fn remove_machine(
        &self,
        actor: &Principal,
        id: MachineId,
    ) -> Result<MachineRemoved, PoolError> {
        let target = format!("machine {id}");
        self.operator(actor, actions::REMOVE, &target, "remove machines")
            .await?;
        let machine = match self.known_machine(id).await {
            Ok(machine) => machine,
            Err(error) => {
                return Err(self
                    .refuse(&actor.name, actions::REMOVE, &target, error)
                    .await)
            }
        };
        let target = format!("machine {id} {}", machine.name);
        self.record(
            &actor.name,
            actions::REMOVE,
            &target,
            AuditOutcome::Requested,
        )
        .await?;
        // Drained first, so that no pass places on it between the settling
        // and the removal; a pass that decided before loses its commit on
        // the machine's version, and what it committed before is settled.
        let removed = match self.drain_for_removal(id).await {
            Ok(()) => match self.settle(id, Contact::Removed, true).await {
                Ok(attempts) => self
                    .store
                    .remove_machine(id)
                    .await
                    .map(|_| attempts)
                    .map_err(store_error),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        match removed {
            Ok(attempts) => {
                // Its place among the upgrades is free at once.
                self.upgrades
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&id);
                self.record(
                    &actor.name,
                    actions::REMOVE,
                    &target,
                    AuditOutcome::Succeeded,
                )
                .await?;
                self.wants_schedule();
                Ok(MachineRemoved {
                    machine: id,
                    attempts,
                })
            }
            Err(error) => {
                self.record(
                    &actor.name,
                    actions::REMOVE,
                    &target,
                    AuditOutcome::Failed(error.to_string()),
                )
                .await?;
                Err(error)
            }
        }
    }

    /// Drains machine `id` before it is removed, reading again on a
    /// conflict. A machine that stays after a failed removal stays drained.
    async fn drain_for_removal(&self, id: MachineId) -> Result<(), PoolError> {
        for _ in 0..RETRIES {
            let machine = self.known_machine(id).await?;
            if machine.drain {
                return Ok(());
            }
            match self
                .store
                .update_machine(machine.drained(true), machine.version)
                .await
            {
                Ok(()) => return Ok(()),
                Err(StoreError::Conflict(_)) => continue,
                Err(error) => return Err(store_error(error)),
            }
        }
        Err(conflict())
    }

    /// Settles every attempt of `machine` that is not final after the
    /// server lost its agent (`contact`), and returns the ones it changed.
    /// The attempts the server runs itself on the machine's cluster node
    /// are settled too only with `server_run`: they do not depend on the
    /// agent.
    async fn settle(
        &self,
        machine: MachineId,
        contact: Contact,
        server_run: bool,
    ) -> Result<Vec<AttemptKey>, PoolError> {
        let mut settled = Vec::new();
        for (_, attempt) in self.attempts_on(machine).await? {
            if attempt.incarnation == SERVER_INCARNATION && !server_run {
                continue;
            }
            let now = self.now();
            let changed = self
                .change_attempt(attempt.key(), |task, attempt| {
                    lifecycle::lose_contact(task, attempt, contact, now)
                })
                .await?;
            if changed.is_some() {
                settled.push(attempt.key());
            }
        }
        Ok(settled)
    }

    // ------------------------------------------------------------- viewers

    /// Every machine of the pool, by id, with whether the server hears from
    /// it and what is free on it.
    ///
    /// # Errors
    ///
    /// [`PoolError::Unavailable`] when the store cannot be read.
    pub async fn machines(&self) -> Result<MachineList, PoolError> {
        let machines = self.store.machines().await.map_err(provider)?;
        let holdings = Holding::all(&self.store.active_attempts().await.map_err(provider)?);
        let now = self.now();
        let mut views: Vec<MachineView> = machines
            .iter()
            .map(|machine| self.view(machine, &machines, &holdings, now))
            .collect();
        views.sort_by_key(|view| view.machine.id);
        Ok(MachineList {
            enabled: true,
            machines: views,
        })
    }

    /// One machine, as [`Pool::machines`] shows it.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::NotFound`], and [`PoolError::Unavailable`].
    pub async fn machine(&self, id: MachineId) -> Result<MachineView, PoolError> {
        let machine = self.known_machine(id).await?;
        self.view_of(machine).await
    }

    async fn view_of(&self, machine: Machine) -> Result<MachineView, PoolError> {
        let machines = self.store.machines().await.map_err(provider)?;
        let holdings = Holding::all(&self.store.active_attempts().await.map_err(provider)?);
        Ok(self.view(&machine, &machines, &holdings, self.now()))
    }

    fn view(
        &self,
        machine: &Machine,
        machines: &[Machine],
        holdings: &[Holding],
        now: u64,
    ) -> MachineView {
        let attempts = holdings
            .iter()
            .filter(|holding| holding.machine == machine.id)
            .count();
        let mut shown = machine.clone();
        // The identity is the machine's to prove, not a reader's to copy.
        shown.identity = identity_fingerprint(&machine.identity);
        MachineView {
            machine: shown,
            connectivity: machine.connectivity(now, &self.settings.timing),
            available: availability(machine, machines, holdings),
            attempts: u32::try_from(attempts).unwrap_or(u32::MAX),
            wanted_agent_version: self.wanted_version(machine),
        }
    }

    // ------------------------------------------------------------- machines

    /// A machine joins with a single-use enrolment token. In one store
    /// transaction the token is spent, the machine is created (or, for a
    /// physical identity already in the pool, enrolled again: the same id,
    /// a new incarnation, the operator's labels dropped) and its new
    /// credential is stored by hash. The credential is in the answer only.
    ///
    /// A machine already in the pool (the same physical identity) is
    /// enrolled again only when the join proves it: the machine's current
    /// credential, or a token an operator made for that machine. Knowing
    /// the identity is not enough.
    ///
    /// A refusal does not say whether the token was unknown, used or
    /// expired; the audit log does. Refusals before a token was proven are
    /// counted, and written to the audit log at most once a minute.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Invalid`] for a registration that breaks a rule
    /// or a name another machine has, [`PoolRefusalKind::Enrolment`] for a
    /// token that cannot be used or an identity the join does not prove,
    /// and [`PoolError::Unavailable`].
    pub async fn join(&self, request: JoinRequest) -> Result<JoinResponse, PoolError> {
        let JoinRequest {
            token,
            registration,
            credential: previous,
        } = request;
        // Nothing the caller says is written in the log until its token is
        // proven: refusals before that are counted (`refused_join`).
        let target = format!(
            "{} ({}/{}, identity {})",
            printable(&registration.name, 64),
            registration.arch,
            registration.os,
            printable(&registration.identity, 24)
        );
        let rules = registration
            .validate()
            .map_err(|error| error.to_string())
            .and_then(|()| agent_may_announce(&registration));
        if let Err(error) = rules {
            self.refused_join("the registration breaks a rule").await?;
            return Err(refused(PoolRefusalKind::Invalid, error));
        }
        let credential = new_secret(CREDENTIAL_PREFIX)?;
        let packages = registration.packages.clone();
        let join = Join {
            token: hash_secret(&token),
            registration,
            credential: hash_secret(&credential),
            previous: previous.as_deref().map(hash_secret),
            now: self.now(),
        };
        let joined = match self.store.join(join).await {
            Ok(joined) => joined,
            Err(StoreError::Enrolment(reason)) => {
                // The machine learns nothing about the token; the log does.
                self.refused_join(&reason.to_string()).await?;
                return Err(store_error(StoreError::Enrolment(reason)));
            }
            Err(StoreError::IdentityTaken(id)) => {
                // The token was good: its holder is told, and the log says.
                let error = store_error(StoreError::IdentityTaken(id));
                return Err(self.refuse(ANONYMOUS, actions::JOIN, &target, error).await);
            }
            Err(error) => {
                let error = store_error(error);
                self.record(
                    ANONYMOUS,
                    actions::JOIN,
                    &target,
                    AuditOutcome::Failed(error.to_string()),
                )
                .await?;
                return Err(error);
            }
        };
        let machine = joined.machine;
        let mut done = format!("machine {} {}", machine.id, machine.name);
        if joined.replaced.is_some() {
            // The same identity joined again: whatever the machine had is
            // settled as for a removed machine. A reservation is not carried
            // over, because the operator's labels it was placed for are gone.
            let settled = self.settle(machine.id, Contact::Removed, false).await?;
            done.push_str(&format!(
                ": enrolled again, incarnation {}, {} attempt(s) settled",
                machine.incarnation,
                settled.len()
            ));
        }
        self.record(
            &machine.actor(),
            actions::JOIN,
            &done,
            AuditOutcome::Succeeded,
        )
        .await?;
        self.keep_registered(machine.id, packages).await;
        self.wants_schedule();
        Ok(JoinResponse {
            machine: machine.id,
            name: machine.name,
            credential,
            timing: self.agent_timing(),
        })
    }

    /// Counts a join refused before its token was proven (`reason`, in the
    /// server's words, never the caller's) and writes the count to the
    /// audit log, as [`ANONYMOUS`], at most once a minute: a client that
    /// sends joins can neither fill the log nor write in a machine's name.
    async fn refused_join(&self, reason: &str) -> Result<(), PoolError> {
        let due = self
            .refused_joins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .count(reason, self.now());
        self.record_refused_joins(due).await
    }

    /// Writes the refused joins counted since the last record, when one is
    /// due; the scheduler's passes call it, so a count is never held long.
    pub(super) async fn flush_refused_joins(&self) -> Result<(), PoolError> {
        let due = self
            .refused_joins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .due(self.now());
        self.record_refused_joins(due).await
    }

    async fn record_refused_joins(&self, due: Option<(u64, String)>) -> Result<(), PoolError> {
        let Some((count, last)) = due else {
            return Ok(());
        };
        let target = format!("{count} join(s) refused before a token was proven");
        self.record(
            ANONYMOUS,
            actions::JOIN,
            &target,
            AuditOutcome::Refused(last),
        )
        .await
    }

    /// The agent of machine `caller` started: the machine is described
    /// again and gets a new incarnation, and whatever the previous start
    /// held is settled. A reservation follows the new start (nothing was
    /// handed out); a fetched attempt is abandoned (it never ran); a running
    /// one becomes uncertain and follows its lease.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::Invalid`] for a registration that breaks a rule
    /// or names another physical identity than the machine's,
    /// [`PoolRefusalKind::NotFound`] for a machine that was removed, and
    /// [`PoolError::Unavailable`].
    pub async fn open_session(
        &self,
        caller: MachineId,
        request: SessionRequest,
    ) -> Result<SessionResponse, PoolError> {
        let registration = request.registration;
        registration
            .validate()
            .map_err(|error| error.to_string())
            .and_then(|()| agent_may_announce(&registration))
            .map_err(|error| refused(PoolRefusalKind::Invalid, error))?;
        for _ in 0..RETRIES {
            let now = self.now();
            let machine = self.known_machine(caller).await?;
            if registration.identity != machine.identity {
                let error = refused(
                    PoolRefusalKind::Invalid,
                    "this credential belongs to a machine with another identity: join with a new enrolment token",
                );
                let target = format!("machine {} {}", machine.id, machine.name);
                return Err(self
                    .refuse(&machine.actor(), actions::SESSION, &target, error)
                    .await);
            }
            // A host that is a node of the server's runner too stays one
            // machine with both runners.
            let next = keep_cluster_side(&machine, machine.restarted(registration.clone(), now));
            let mut changes = Changes::new().machine(next.clone(), machine.version);
            for (task, attempt) in self.attempts_on(caller).await? {
                if attempt.incarnation == SERVER_INCARNATION {
                    // The server runs it on the machine's cluster node, not
                    // the agent: the agent's start changes nothing for it.
                    continue;
                }
                let contact = Contact::Restarted(next.incarnation);
                if let Some((next_task, next_attempt)) =
                    lifecycle::lose_contact(&task, &attempt, contact, now)
                {
                    if next_task.version != task.version {
                        changes = changes.task(next_task, task.version);
                    }
                    changes = changes.attempt(next_attempt);
                }
            }
            match self.store.commit(changes).await {
                Ok(()) => {
                    let target = format!(
                        "machine {} {}: incarnation {}",
                        next.id, next.name, next.incarnation
                    );
                    self.record(
                        &next.actor(),
                        actions::SESSION,
                        &target,
                        AuditOutcome::Succeeded,
                    )
                    .await?;
                    self.keep_registered(next.id, registration.packages.clone())
                        .await;
                    self.wants_schedule();
                    return Ok(SessionResponse {
                        machine: next.id,
                        incarnation: next.incarnation,
                        timing: self.agent_timing(),
                    });
                }
                Err(StoreError::Conflict(_)) => continue,
                Err(error) => return Err(store_error(error)),
            }
        }
        Err(conflict())
    }

    /// A heartbeat of machine `caller`: a sample of its load (ignored when
    /// it is not newer than the one kept) and the attempts its agent holds.
    /// The leases of its current running attempts are renewed, and so is
    /// the time its dispatched attempts may take to start while it prepares
    /// them; the answer names the attempts to kill and forget (not current,
    /// or unknown) and those to stop because they were cancelled.
    ///
    /// # Errors
    ///
    /// [`PoolRefusalKind::OldIncarnation`] for a heartbeat from an older
    /// start of the agent (nothing is renewed: that agent fences itself and
    /// opens a new session), [`PoolRefusalKind::Invalid`] for lists too
    /// long, [`PoolRefusalKind::NotFound`] for a removed machine, and
    /// [`PoolError::Unavailable`].
    pub async fn heartbeat(
        &self,
        caller: MachineId,
        mut request: HeartbeatRequest,
    ) -> Result<HeartbeatResponse, PoolError> {
        if let Some(report) = &request.packages {
            paapeos_core::pool::validate_packages(report)
                .map_err(|error| refused(PoolRefusalKind::Invalid, error.to_string()))?;
        }
        if let Some(report) = &request.maintenance {
            report
                .validate()
                .map_err(|error| refused(PoolRefusalKind::Invalid, error.to_string()))?;
        }
        if let Some(report) = &request.network {
            report
                .validate()
                .map_err(|error| refused(PoolRefusalKind::Invalid, error))?;
        }
        let most = limits::TASKS_PER_MACHINE_MAX as usize;
        let interfaces = &request.sample.interfaces;
        if interfaces.len() > paapeos_core::pool::InterfaceAddress::LIMIT
            || interfaces.iter().any(|i| !i.valid())
        {
            return Err(refused(
                PoolRefusalKind::Invalid,
                "invalid interface addresses".to_string(),
            ));
        }
        if request.sample.power.is_some_and(|power| !power.valid()) {
            return Err(refused(
                PoolRefusalKind::Invalid,
                "invalid power report".to_string(),
            ));
        }
        if request.held.len() > most || request.sample.usage.len() > most {
            return Err(refused(
                PoolRefusalKind::Invalid,
                format!("a heartbeat names at most {most} attempts"),
            ));
        }
        let timing = self.settings.timing;
        for _ in 0..RETRIES {
            let now = self.now();
            let machine = self.known_machine(caller).await?;
            let attempts = self.attempts_on(caller).await?;
            let beat = match lifecycle::heartbeat(
                &machine,
                request.incarnation,
                Some(request.sample.clone()),
                &request.held,
                &attempts,
                now,
                &timing,
            ) {
                Ok(beat) => beat,
                Err(TransitionError::OldIncarnation { sent, current }) => {
                    let error = refused(
                        PoolRefusalKind::OldIncarnation,
                        format!(
                            "this heartbeat comes from incarnation {sent}, the machine is at {current}: open a new session"
                        ),
                    );
                    let target = format!("heartbeat of machine {} {}", machine.id, machine.name);
                    return Err(self
                        .refuse(&machine.actor(), actions::FENCE, &target, error)
                        .await);
                }
                Err(error) => return Err(refused(PoolRefusalKind::State, error.to_string())),
            };
            let was_ready = self.ready(&machine, now);
            let power = self.settings.power;
            let mut heard = beat.machine.clone();
            heard.resting = power.resting(heard.resting, heard.power().as_ref());
            // Cooled down or plugged in again: the queue may fit now.
            let rested = !power.reasons(&machine).is_empty() && power.reasons(&heard).is_empty();
            let mut changes = Changes::new().machine(heard, machine.version);
            for renewed in &beat.renewed {
                changes = changes.attempt(renewed.clone());
            }
            match self.store.commit(changes).await {
                Ok(()) => {}
                Err(StoreError::Conflict(_)) => continue,
                Err(error) => return Err(store_error(error)),
            }
            if !beat.fence.is_empty() {
                let shown: Vec<String> = beat.fence.iter().map(ToString::to_string).collect();
                let target = format!("fence {}", shown.join(", "));
                self.record(
                    &machine.actor(),
                    actions::FENCE,
                    &target,
                    AuditOutcome::Refused(
                        "the agent holds attempts that are not current: it kills and forgets them"
                            .to_string(),
                    ),
                )
                .await?;
            }
            if rested || (!was_ready && self.ready(&beat.machine, now)) {
                // Back online, or reconciled after a restart: the queue may
                // fit now. An identical heartbeat does not run the scheduler.
                self.wants_schedule();
            }
            let packages = request.packages.take();
            let reported = packages.is_some();
            self.keep_packages(caller, packages).await;
            let maintenance = self
                .hear_maintenance(caller, request.maintenance.take(), reported)
                .await;
            let measure = self.measure(&beat.machine, request.network.take()).await;
            return Ok(HeartbeatResponse {
                renewed: beat
                    .renewed
                    .iter()
                    .map(|attempt| attempt.reference())
                    .collect(),
                fence: beat.fence,
                cancel: beat.cancel,
                sample_ignored: beat.ignored_sample.is_some(),
                timing: self.agent_timing(),
                upgrade: self.ask_upgrade(&beat.machine, now),
                wants_packages: self.packages.is_some(),
                maintenance,
                wants_network: self.detector.as_ref().is_some_and(|one| one.on()),
                measure,
            });
        }
        Err(conflict())
    }

    /// Hands what `machine` sees of its network to the detector, and answers
    /// the turn it has. A phone is not asked, nor a machine on its battery.
    async fn measure(&self, machine: &Machine, seen: Option<NetworkReport>) -> Option<Turn> {
        let caller = Caller {
            watcher: Watcher::Machine(machine.id.0),
            name: Some(&machine.name),
            able: !machine.is_phone()
                && machine
                    .power()
                    .is_none_or(|power| power.charging != Some(false)),
        };
        self.detector.as_ref()?.hear(&caller, seen).await
    }

    /// The version `[pool.upgrade]` wants `machine` to run: newer than its
    /// own, as far as the mode goes, from a release that passed the
    /// signature check.
    fn wanted_version(&self, machine: &Machine) -> Option<String> {
        let installers = self.installers.as_ref()?;
        self.settings
            .upgrade
            .allows(machine.agent_version.as_deref(), installers.version())
            .then(|| installers.checked_version().map(str::to_string))
            .flatten()
    }

    /// The version to name in the answer to `machine`'s heartbeat at `now`:
    /// the wanted one, inside the night, at most `at_once` machines at a
    /// time. A machine that did not upgrade in [`UPGRADE_SECONDS`] gives up
    /// its place, and is asked again after [`UPGRADE_AGAIN_SECONDS`].
    fn ask_upgrade(&self, machine: &Machine, now: u64) -> Option<String> {
        let wanted = self.wanted_version(machine);
        let mut asked = self
            .upgrades
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(wanted) = wanted else {
            // Upgraded, or nothing to upgrade to.
            asked.remove(&machine.id);
            return None;
        };
        let mine = asked
            .get(&machine.id)
            .map(|&since| now.saturating_sub(since));
        if mine.is_some_and(|age| (UPGRADE_SECONDS..UPGRADE_AGAIN_SECONDS).contains(&age)) {
            return None;
        }
        let others = asked
            .iter()
            .filter(|&(&id, &since)| {
                id != machine.id && now.saturating_sub(since) < UPGRADE_SECONDS
            })
            .count();
        let current = machine.agent_version.as_deref();
        if !self.settings.upgrade.asks(current, &wanted, now, others) {
            return None;
        }
        if mine.is_none_or(|age| age >= UPGRADE_AGAIN_SECONDS) {
            asked.insert(machine.id, now);
        }
        Some(wanted)
    }

    /// Whether the scheduler would place work on `machine` at `now`, as far
    /// as the machine itself goes: online, not draining, reported since the
    /// server started.
    fn ready(&self, machine: &Machine, now: u64) -> bool {
        machine.takes_work(now, &self.settings.timing)
            && machine
                .sample
                .as_ref()
                .is_some_and(|sample| sample.received_unix >= self.reconciled_since)
    }
}
