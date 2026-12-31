//! Gaming computers' use cases (ADR 50): read what each is doing, wake one
//! and wait for its streaming service, or stop waiting. paapeOS neither
//! streams nor pairs.
//!
//! Waking follows the home's rules: only an operator, or a person `[access]`
//! lets act on the computer, every attempt audited (`requested` before
//! anything is sent, then the outcome) and the same per-caller limit as
//! restarts. The wait goes on after the call returned, as a restart does:
//! the operation is `running` until the streaming service answers or the
//! computer's wait ends. One computer is waited for once at a time.

use crate::actions::Operations;
use crate::household::GAMES;
use crate::{ActionError, Admission, Service};
use paapeos_core::api::actions::{ErrorKind, OperationId, OperationState};
use paapeos_core::gaming::{ComputerStatus, ComputersView, GamingComputer};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::people::Asker;
use paapeos_core::ports::{AuditLog, Sourced};
use paapeos_core::service::Capability;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// The audit name of a wake-up.
pub const WAKE_AUDIT: &str = "gaming.wake";
/// The audit name of stopping a wait.
pub const CANCEL_AUDIT: &str = "gaming.wake_cancel";
/// The audit name of how a wait ended.
pub const WAITED_AUDIT: &str = "gaming.wake_ready";
/// How a stopped wait ends.
pub const CANCELLED: &str = "cancelled: the wait ended; a wake-up packet already sent cannot be withdrawn, so the computer may still start";

/// The wake-ups being waited for, by computer: one at a time each. Shared by
/// every view of the service.
#[derive(Default)]
pub(crate) struct Wakes(Mutex<HashMap<String, Arc<Wait>>>);

/// One wake-up being waited for.
struct Wait {
    /// The operation that asked for it, and who did.
    operation: Option<String>,
    actor: String,
    cancel: Notify,
    /// Other operations that wait for the same computer.
    joined: Mutex<Vec<String>>,
}

/// Whether an operation waits for a wake-up with whoever asked for it.
pub(crate) enum Joining {
    /// It ends when the wait does.
    Waits,
    /// Nothing is waited for any more.
    Over,
}

impl Wakes {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Arc<Wait>>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn waiting(&self, computer: &str) -> bool {
        self.lock().contains_key(computer)
    }

    /// Has the operation of the call that runs wait for `computer` too.
    pub(crate) fn join(&self, computer: &str) -> Joining {
        let waits = self.lock();
        let Some(wait) = waits.get(computer) else {
            return Joining::Over;
        };
        if let Some(operation) = crate::actions::operation_now() {
            if wait.operation.as_ref() != Some(&operation) {
                wait.joined
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(operation);
            }
        }
        Joining::Waits
    }

    /// Takes the computer's one place, unless it is taken.
    fn begin(&self, computer: &str, actor: &str) -> Option<Arc<Wait>> {
        match self.lock().entry(computer.to_string()) {
            std::collections::hash_map::Entry::Occupied(_) => None,
            std::collections::hash_map::Entry::Vacant(place) => Some(
                place
                    .insert(Arc::new(Wait {
                        operation: crate::actions::operation_now(),
                        actor: actor.to_string(),
                        cancel: Notify::new(),
                        joined: Mutex::default(),
                    }))
                    .clone(),
            ),
        }
    }

    fn take(&self, computer: &str) -> Option<Arc<Wait>> {
        self.lock().remove(computer)
    }

    /// Gives the place back, if `wait` still holds it: whoever does ends the
    /// wait, so it ends once.
    fn finish(&self, computer: &str, wait: &Arc<Wait>) -> bool {
        let mut waits = self.lock();
        let holds = waits
            .get(computer)
            .is_some_and(|held| Arc::ptr_eq(held, wait));
        if holds {
            waits.remove(computer);
        }
        holds
    }
}

/// A place in [`Wakes`] that is given back when dropped, unless the wait
/// began: a call that fails or is given up leaves none behind.
struct Place {
    wakes: Arc<Wakes>,
    computer: String,
    wait: Option<Arc<Wait>>,
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(wait) = &self.wait {
            self.wakes.finish(&self.computer, wait);
        }
    }
}

/// What a wake-up or a cancellation gave: the last audit event, and for a
/// refusal the kind of error and what is missing.
#[derive(Debug, Clone, PartialEq)]
pub struct GamingAnswer {
    /// The last event written; its outcome says what happened.
    pub event: AuditEvent,
    /// Why it was refused, when it was.
    pub refusal: Option<(ErrorKind, &'static str)>,
}

/// What the page that hands over to the streaming client says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Play {
    /// The computer's name.
    pub computer: String,
    /// The program to open on the device.
    pub program: String,
    /// The app to choose in it, when one was asked for.
    pub app: Option<String>,
}

/// How a wait ends: the operation and the audit log it is written to.
#[derive(Clone)]
struct Ending {
    computer: String,
    operations: Arc<Operations>,
    audit: Arc<dyn AuditLog>,
}

impl Ending {
    async fn end(&self, wait: &Wait, state: OperationState, detail: String) {
        let mut detail = detail;
        let outcome = match state {
            OperationState::Succeeded => AuditOutcome::Succeeded,
            _ => AuditOutcome::Failed(detail.clone()),
        };
        let mut event = event(&wait.actor, WAITED_AUDIT, &self.computer, outcome);
        event.operation.clone_from(&wait.operation);
        if let Err(error) = self.audit.record(event).await {
            detail = format!("{detail} (this end could not be audited: {error})");
        }
        let joined = wait
            .joined
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        for id in wait.operation.iter().chain(&joined) {
            if let Some(id) = OperationId::parse(id) {
                let detail = Some(detail.clone());
                self.operations
                    .set(&id, state, detail, None, time::now_unix());
            }
        }
    }
}

pub(crate) fn event(actor: &str, action: &str, target: &str, outcome: AuditOutcome) -> AuditEvent {
    AuditEvent {
        at: time::rfc3339(time::now_unix()),
        actor: actor.to_string(),
        action: action.to_string(),
        target: target.to_string(),
        outcome,
        id: String::new(),
        via: None,
        reason: None,
        operation: None,
    }
}

/// Looks at `computer` every `interval` until it answers, its wait passes or
/// the wait is stopped. A wait that passes says what the last look found
/// wrong, when one did: something else answers there, not nothing.
async fn follow(
    computer: Arc<dyn GamingComputer>,
    wakes: Arc<Wakes>,
    wait: Arc<Wait>,
    ending: Ending,
    interval: Duration,
    limit: Duration,
) {
    let deadline = computer.wake_wait();
    let started = tokio::time::Instant::now();
    let mut wrong = None;
    loop {
        let left = deadline.saturating_sub(started.elapsed());
        tokio::select! {
            () = wait.cancel.notified() => return,
            () = tokio::time::sleep(interval.min(left)) => {}
        }
        let answered = match tokio::time::timeout(limit, computer.state()).await {
            Ok(Ok(state)) if state.status != ComputerStatus::Off => Some(state.status),
            Ok(Err(error)) => {
                wrong = Some(error);
                None
            }
            _ => None,
        };
        let (state, detail) = match answered {
            Some(status) => (
                OperationState::Succeeded,
                format!("its streaming service answers: {}", status.slug()),
            ),
            None if started.elapsed() >= deadline => (
                OperationState::Failed,
                wrong.map_or_else(
                    || {
                        format!(
                            "no answer from its streaming service after {} s",
                            deadline.as_secs()
                        )
                    },
                    |error| error.message().to_string(),
                ),
            ),
            None => continue,
        };
        if wakes.finish(&ending.computer, &wait) {
            ending.end(&wait, state, detail).await;
        }
        return;
    }
}

impl Service {
    pub(crate) fn computer(&self, id: &str) -> Option<&Sourced<dyn GamingComputer>> {
        self.providers.gaming.iter().find(|one| one.source == id)
    }

    /// Whether `asker` may wake the computer `id` or stop waiting for it: an
    /// operator, or a person a rule of `[access]` lets act on it.
    pub(crate) fn may_wake(&self, asker: &Asker, id: &str) -> bool {
        let Some(actor) = asker.principal() else {
            return false;
        };
        let allowed = actor.role.may_act()
            || (asker.is_person()
                && self.granted_to_act(id, Capability::GamingComputers)
                && self.household_shows(asker, GAMES));
        allowed && self.operates(id, Capability::GamingComputers)
    }

    /// Every gaming computer, read now, with nothing anyone may do.
    pub async fn gaming_computers(&self) -> ComputersView {
        self.read_computers(None).await
    }

    /// The gaming computers, for `asker`; `None` when the games are not
    /// shown to them (ADR 31), and nothing is read then.
    pub async fn gaming_computers_for(&self, asker: &Asker) -> Option<ComputersView> {
        if !self.household_shows(asker, GAMES) {
            return None;
        }
        Some(self.read_computers(Some(asker)).await)
    }

    /// What to open to play `app` (its place in the declared list) of the
    /// computer `id`: `None` when the games are not shown to `asker` or
    /// there is no such computer or app. Nothing is read from it.
    #[must_use]
    pub fn gaming_play(&self, asker: &Asker, id: &str, app: Option<usize>) -> Option<Play> {
        if !self.household_shows(asker, GAMES) {
            return None;
        }
        let computer = &self.computer(id)?.provider;
        let app = match app {
            Some(place) => Some(computer.apps().into_iter().nth(place)?.name),
            None => None,
        };
        Some(Play {
            computer: computer.name(),
            program: computer.program(),
            app,
        })
    }

    /// Admits one attempt on the computer `id`, or says why not: the audit
    /// log, the caller's limit and the caller's role, in that order.
    pub(crate) async fn admit_gaming(
        &self,
        asker: &Asker,
        action: &'static str,
        id: &str,
    ) -> Result<Admitted, ActionError> {
        // Nobody in particular is refused below, by role, and audited.
        let actor = asker.principal().cloned().unwrap_or(Principal {
            name: "anonymous".to_string(),
            role: Role::Unknown,
        });
        let Some(audit) = self.audit_log.clone() else {
            return Err(ActionError::NotAudited(
                "no audit log is configured, so no action is carried out".to_string(),
            ));
        };
        let known =
            self.computer(id).is_some() || self.providers.games.iter().any(|one| one.source == id);
        let target = if known {
            id.to_string()
        } else {
            id.escape_default().take(80).collect()
        };
        let admitted = Admitted {
            actor,
            action,
            target,
            audit,
        };
        match self
            .throttle
            .admit(&admitted.actor.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => Ok(admitted),
            Admission::FirstOver(retry_after) => {
                let reason = format!(
                    "more than {} actions in {} s: further attempts in this window are refused without being recorded",
                    self.action_limit.burst,
                    self.action_limit.window.as_secs()
                );
                self.refuse_gaming(&admitted, ErrorKind::TooMany, "", reason)
                    .await?;
                Err(ActionError::TooMany { retry_after })
            }
            Admission::Over(retry_after) => Err(ActionError::TooMany { retry_after }),
        }
    }

    pub(crate) async fn record_gaming(
        &self,
        admitted: &Admitted,
        outcome: AuditOutcome,
        failure: &str,
    ) -> Result<AuditEvent, ActionError> {
        let event = event(
            &admitted.actor.name,
            admitted.action,
            &admitted.target,
            outcome,
        );
        admitted
            .audit
            .record(event.clone())
            .await
            .map_err(|error| ActionError::NotAudited(format!("{failure}: {error}")))?;
        Ok(event)
    }

    pub(crate) async fn refuse_gaming(
        &self,
        admitted: &Admitted,
        kind: ErrorKind,
        needs: &'static str,
        reason: String,
    ) -> Result<GamingAnswer, ActionError> {
        let event = self
            .record_gaming(
                admitted,
                AuditOutcome::Refused(reason),
                "the refusal could not be recorded",
            )
            .await?;
        self.ran(&event).await;
        Ok(GamingAnswer {
            event,
            refusal: Some((kind, needs)),
        })
    }

    /// Why `asker` may not act on the computer `id`, if they may not.
    fn gaming_refusal(&self, asker: &Asker, id: &str) -> Option<(ErrorKind, &'static str, String)> {
        let actor_acts = asker.principal().is_some_and(|actor| actor.role.may_act());
        if !actor_acts && !self.may_wake(asker, id) {
            Some((
                ErrorKind::Forbidden,
                "role operator",
                "only an operator, or a person [access] lets act on it, may wake a computer"
                    .to_string(),
            ))
        } else if self.computer(id).is_none() {
            Some((
                ErrorKind::NotFound,
                "computer",
                "there is no such gaming computer".to_string(),
            ))
        } else if !self.operates(id, Capability::GamingComputers) {
            Some((
                ErrorKind::Forbidden,
                "[access]",
                "you are granted to see this computer, not to wake it".to_string(),
            ))
        } else {
            None
        }
    }

    /// Wakes the computer `id` for `asker` and begins waiting for its
    /// streaming service. A refusal is not an error: it comes back as an
    /// event whose outcome is [`AuditOutcome::Refused`].
    ///
    /// # Errors
    ///
    /// [`ActionError::TooMany`] over the caller's limit;
    /// [`ActionError::NotAudited`] without an audit log, or when an event
    /// cannot be written (if the `requested` one cannot, nothing was sent).
    pub async fn gaming_wake(&self, asker: &Asker, id: &str) -> Result<GamingAnswer, ActionError> {
        let admitted = self.admit_gaming(asker, WAKE_AUDIT, id).await?;
        self.wake_now(&admitted, asker, id).await
    }

    /// The wake-up of an attempt that passed the caller's limit.
    pub(crate) async fn wake_now(
        &self,
        admitted: &Admitted,
        asker: &Asker,
        id: &str,
    ) -> Result<GamingAnswer, ActionError> {
        if let Some((kind, needs, reason)) = self.gaming_refusal(asker, id) {
            return self.refuse_gaming(admitted, kind, needs, reason).await;
        }
        let Some(computer) = self.computer(id).map(|one| one.provider.clone()) else {
            let reason = "there is no such gaming computer".to_string();
            return self
                .refuse_gaming(admitted, ErrorKind::NotFound, "computer", reason)
                .await;
        };
        if !computer.can_wake() {
            let reason = format!("{id} has no hardware address configured: set options.mac");
            return self
                .refuse_gaming(admitted, ErrorKind::NotConfigured, "options.mac", reason)
                .await;
        }
        let Some(wait) = self.wakes.begin(id, &admitted.actor.name) else {
            let reason = format!("a wake-up of {id} is already being waited for");
            return self
                .refuse_gaming(admitted, ErrorKind::Conflict, "computer", reason)
                .await;
        };
        let mut place = Place {
            wakes: self.wakes.clone(),
            computer: id.to_string(),
            wait: Some(wait),
        };
        self.record_gaming(
            admitted,
            AuditOutcome::Requested,
            "the request could not be recorded, so nothing was sent",
        )
        .await?;
        let outcome = match tokio::time::timeout(self.limit, computer.wake()).await {
            Ok(Ok(())) => AuditOutcome::Succeeded,
            Ok(Err(error)) => AuditOutcome::Failed(error.to_string()),
            Err(_) => AuditOutcome::Failed("timed out".to_string()),
        };
        let done = self
            .record_gaming(
                admitted,
                outcome,
                "the packet was handled but its result could not be recorded",
            )
            .await?;
        self.ran(&done).await;
        if done.outcome == AuditOutcome::Succeeded {
            if let Some(wait) = place.wait.take() {
                let waiting = follow(
                    computer,
                    self.wakes.clone(),
                    wait,
                    Ending {
                        computer: id.to_string(),
                        operations: self.operations.clone(),
                        audit: admitted.audit.clone(),
                    },
                    self.follow.interval,
                    self.limit,
                );
                // The end is audited as the request that asked for it: the
                // same front end and the same reason (ADR 22).
                let context = crate::audit::current();
                tokio::spawn(async move {
                    match context {
                        Some(context) => crate::audit::within(context, waiting).await,
                        None => waiting.await,
                    }
                });
            }
        }
        Ok(GamingAnswer {
            event: done,
            refusal: None,
        })
    }

    /// Stops waiting for the computer `id`: the wake-up's operation ends as
    /// failed, cancelled. A packet already sent cannot be withdrawn.
    ///
    /// # Errors
    ///
    /// As [`Service::gaming_wake`].
    pub async fn gaming_wake_cancel(
        &self,
        asker: &Asker,
        id: &str,
    ) -> Result<GamingAnswer, ActionError> {
        let admitted = self.admit_gaming(asker, CANCEL_AUDIT, id).await?;
        if let Some((kind, needs, reason)) = self.gaming_refusal(asker, id) {
            return self.refuse_gaming(&admitted, kind, needs, reason).await;
        }
        let Some(wait) = self.wakes.take(id) else {
            let reason = format!("no wake-up of {id} is being waited for");
            return self
                .refuse_gaming(&admitted, ErrorKind::State, "computer", reason)
                .await;
        };
        wait.cancel.notify_one();
        Ending {
            computer: id.to_string(),
            operations: self.operations.clone(),
            audit: admitted.audit.clone(),
        }
        .end(&wait, OperationState::Failed, CANCELLED.to_string())
        .await;
        let done = self
            .record_gaming(
                &admitted,
                AuditOutcome::Succeeded,
                "the wait was stopped but that could not be recorded",
            )
            .await?;
        self.ran(&done).await;
        Ok(GamingAnswer {
            event: done,
            refusal: None,
        })
    }
}

/// An attempt that passed the caller's limit, and where its events go.
pub(crate) struct Admitted {
    pub(crate) actor: Principal,
    action: &'static str,
    pub(crate) target: String,
    pub(crate) audit: Arc<dyn AuditLog>,
}

impl Admitted {
    /// The same attempt, for the part of it that `action` names.
    pub(crate) fn to(&self, action: &'static str) -> Admitted {
        Admitted {
            actor: self.actor.clone(),
            action,
            target: self.target.clone(),
            audit: self.audit.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::{catalog, Called, Follow};
    use crate::Providers;
    use async_trait::async_trait;
    use paapeos_core::api::actions::{CallRequest, Operation};
    use paapeos_core::gaming::{ComputerApp, ComputerState};
    use paapeos_core::ports::{ProviderError, ProviderResult};
    use paapeos_store::MemoryStore;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A computer that starts answering after `after` looks.
    struct FakeComputer {
        after: usize,
        /// What another program on its port makes of every look.
        other: Option<&'static str>,
        looks: AtomicUsize,
        woken: AtomicUsize,
    }

    #[async_trait]
    impl GamingComputer for FakeComputer {
        fn name(&self) -> String {
            "Tower".into()
        }
        fn address(&self) -> String {
            "192.0.2.40:47989".into()
        }
        fn apps(&self) -> Vec<ComputerApp> {
            let app = |name: &str, game: Option<&str>| ComputerApp {
                name: name.into(),
                game: game.map(str::to_string),
            };
            vec![app("Desktop", None), app("Steam", Some("Steam"))]
        }
        fn program(&self) -> String {
            "Client".into()
        }
        fn can_wake(&self) -> bool {
            true
        }
        fn wake_wait(&self) -> Duration {
            Duration::from_secs(60)
        }
        async fn state(&self) -> ProviderResult<ComputerState> {
            let looks = self.looks.fetch_add(1, Ordering::SeqCst);
            if let Some(said) = self.other {
                return Err(ProviderError::Invalid(said.into()));
            }
            let mut state = ComputerState::off();
            if looks >= self.after {
                state.status = ComputerStatus::Free;
            }
            Ok(state)
        }
        async fn wake(&self) -> ProviderResult<()> {
            self.woken.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    fn service(after: usize) -> (Service, Arc<FakeComputer>, Arc<MemoryStore>) {
        service_of(after, None)
    }

    fn service_of(
        after: usize,
        other: Option<&'static str>,
    ) -> (Service, Arc<FakeComputer>, Arc<MemoryStore>) {
        let computer = Arc::new(FakeComputer {
            after,
            other,
            looks: AtomicUsize::new(0),
            woken: AtomicUsize::new(0),
        });
        let store = Arc::new(MemoryStore::default());
        let providers = Providers {
            gaming: vec![Sourced::new("tower", computer.clone())],
            ..Providers::default()
        };
        let service = Service::new(providers, Vec::new(), Duration::from_secs(2))
            .with_audit(store.clone())
            .with_follow(Follow {
                interval: Duration::from_secs(3),
                deadline: Duration::from_secs(600),
            });
        (service, computer, store)
    }

    fn asker(role: Role) -> Asker {
        Asker::person(Principal {
            name: "phone".into(),
            role,
        })
    }

    async fn call(service: &Service, role: Role, action: &str) -> Result<Operation, ErrorKind> {
        let request = CallRequest {
            arguments: serde_json::json!({ "computer": "tower" })
                .as_object()
                .cloned()
                .unwrap(),
            ..CallRequest::default()
        };
        match service
            .call(&asker(role), action, request, None, "en")
            .await
        {
            Ok(Called::Ran(answer)) => Ok(answer.operation),
            Ok(other) => panic!("{other:?}"),
            Err(error) => Err(error.body.kind),
        }
    }

    async fn ended(service: &Service, operation: &Operation) -> Operation {
        for _ in 0..200 {
            let now = service
                .operation(
                    &asker(Role::Operator).principal().unwrap().clone(),
                    &operation.id.0,
                )
                .unwrap();
            if now.state.is_final() {
                return now;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        panic!("it never ended");
    }

    #[tokio::test(start_paused = true)]
    async fn a_wake_runs_until_the_computer_answers() {
        let (service, computer, store) = service(3);
        let operation = call(&service, Role::Operator, catalog::GAMING_WAKE)
            .await
            .unwrap();
        assert_eq!(operation.state, OperationState::Running);
        // Only one wait at a time.
        let again = call(&service, Role::Operator, catalog::GAMING_WAKE).await;
        assert_eq!(again.unwrap_err(), ErrorKind::Conflict);
        assert!(service.gaming_computers().await.computers[0].waking);
        let done = ended(&service, &operation).await;
        assert_eq!(done.state, OperationState::Succeeded, "{done:?}");
        assert_eq!(computer.woken.load(Ordering::SeqCst), 1);
        let events = store.recent(10).await.unwrap();
        assert_eq!(events[0].action, WAITED_AUDIT);
        assert_eq!(events[0].outcome, AuditOutcome::Succeeded);
        assert_eq!(
            events[0].operation.as_deref(),
            Some(operation.id.0.as_str())
        );
        assert!(!service.gaming_computers().await.computers[0].waking);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wake_fails_at_the_computers_wait() {
        let (service, _computer, _store) = service(usize::MAX);
        let operation = call(&service, Role::Operator, catalog::GAMING_WAKE)
            .await
            .unwrap();
        let done = ended(&service, &operation).await;
        assert_eq!(done.state, OperationState::Failed);
        assert_eq!(
            done.detail.as_deref(),
            Some("no answer from its streaming service after 60 s")
        );
        // The place is free again.
        let again = call(&service, Role::Operator, catalog::GAMING_WAKE).await;
        assert_eq!(again.unwrap().state, OperationState::Running);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wake_that_something_else_answered_says_so_at_the_end() {
        let said = "streaming: unexpected response";
        let (service, _computer, _store) = service_of(0, Some(said));
        let operation = call(&service, Role::Operator, catalog::GAMING_WAKE)
            .await
            .unwrap();
        let done = ended(&service, &operation).await;
        assert_eq!(done.state, OperationState::Failed);
        assert_eq!(done.detail.as_deref(), Some(said));
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_wait_ends_failed_and_says_the_packet_stays_sent() {
        let (service, computer, _store) = service(usize::MAX);
        let none = call(&service, Role::Operator, catalog::GAMING_WAKE_CANCEL).await;
        assert_eq!(none.unwrap_err(), ErrorKind::State);
        let operation = call(&service, Role::Operator, catalog::GAMING_WAKE)
            .await
            .unwrap();
        let cancel = call(&service, Role::Operator, catalog::GAMING_WAKE_CANCEL)
            .await
            .unwrap();
        assert_eq!(cancel.state, OperationState::Succeeded);
        assert!(cancel.detail.unwrap().contains("cannot be withdrawn"));
        let done = ended(&service, &operation).await;
        assert_eq!(done.state, OperationState::Failed);
        assert!(done.detail.unwrap().starts_with("cancelled"));
        let looks = computer.looks.load(Ordering::SeqCst);
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(computer.looks.load(Ordering::SeqCst), looks);
    }

    #[tokio::test]
    async fn a_viewer_and_a_member_without_a_rule_wake_nothing() {
        let (service, computer, store) = service(0);
        for role in [Role::Viewer, Role::Member] {
            let refused = call(&service, role, catalog::GAMING_WAKE).await;
            assert_eq!(refused.unwrap_err(), ErrorKind::Forbidden);
        }
        assert_eq!(computer.woken.load(Ordering::SeqCst), 0);
        let events = store.recent(10).await.unwrap();
        assert_eq!(events.len(), 2);
        assert!(events
            .iter()
            .all(|event| matches!(event.outcome, AuditOutcome::Refused(_))));
        // Nor are they offered it; an operator is.
        for (role, may) in [(Role::Viewer, false), (Role::Operator, true)] {
            let view = service.gaming_computers_for(&asker(role)).await.unwrap();
            assert_eq!(view.computers[0].may_wake, may, "{role:?}");
        }
        assert!(service
            .gaming_computers_for(&asker(Role::Member))
            .await
            .is_none());
    }

    #[tokio::test]
    async fn a_rule_lets_a_person_wake_and_keeps_an_operator_from_it() {
        let (service, computer, store) = service(0);
        let tower = paapeos_core::service::ServiceInfo {
            place: None,
            id: "tower".into(),
            name: "Tower".into(),
            adapter: "streaming".into(),
            capabilities: vec![Capability::GamingComputers],
            modules: Vec::new(),
            url: None,
            runs_on: None,
            health_url: None,
            url_is_page: true,
        };
        let rules = "[services.tower]\npeople = { ana = \"operate\", bob = \"read\" }\n";
        let service = Arc::new(
            service
                .with_services(vec![tower])
                .with_access(toml::from_str(rules).unwrap()),
        );
        let woken = |name: &str, role| {
            let who = Principal {
                name: name.into(),
                role,
            };
            let subject = paapeos_core::access::Subject::person(&who);
            let view = service.viewed(&service.visible_to(&subject));
            let asker = Asker::person(who);
            async move {
                let may = view.gaming_computers_for(&asker).await.unwrap().computers[0].may_wake;
                let answer = view.gaming_wake(&asker, "tower").await.unwrap();
                (may, answer.refusal)
            }
        };
        let refused = woken("bob", Role::Operator).await;
        assert_eq!(refused, (false, Some((ErrorKind::Forbidden, "[access]"))));
        assert_eq!(computer.woken.load(Ordering::SeqCst), 0);
        assert_eq!(woken("ana", Role::Viewer).await, (true, None));
        assert_eq!(computer.woken.load(Ordering::SeqCst), 1);
        let events = store.recent(10).await.unwrap();
        assert!(events
            .iter()
            .any(|event| event.actor == "ana" && event.outcome == AuditOutcome::Succeeded));
    }

    #[test]
    fn play_names_the_program_and_the_app_declared() {
        let (service, _computer, _store) = service(0);
        let play = service
            .gaming_play(&asker(Role::Viewer), "tower", Some(1))
            .unwrap();
        assert_eq!(play.program, "Client");
        assert_eq!(play.app.as_deref(), Some("Steam"));
        for (id, app) in [("tower", Some(2)), ("other", None)] {
            assert!(service.gaming_play(&asker(Role::Viewer), id, app).is_none());
        }
    }
}
