//! Renewing the certificates paapeOS obtains itself (ADR 55).
//!
//! One worker in `paaped` calls [`Service::renew_tick`] every minute, and at
//! once when an operator asks. A certificate that is due is renewed through
//! its [`CertificateRenewer`].
//! Public authorities limit how often they may be asked, so each try is
//! written down in the store **before** it is made, with the moment before
//! which there is no other: an hour, then twice as long after each failure,
//! up to a day. A server that restarts in a loop still makes one try in each
//! wait. An operator who asks is not made to wait, and a failure of theirs
//! counts as any other.
//!
//! Every try is audited, before and after. The store holds counts, times and
//! the reason of a failure: never a key.

use super::{not_operated, refused, ExposureError};
use crate::network::clipped;
use crate::{ActionError, Service};
use paapeos_core::access::Level;
use paapeos_core::exposure::certs::{CertificateRenewer, Renewal, RenewalStatus};
use paapeos_core::model::{AuditOutcome, Principal, Role};
use paapeos_core::network::Source;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tokio::sync::Notify;

/// The audit action of a renewal.
pub const RENEW_ACTION: &str = "certificates.renew";
/// Where the state of each source's renewals is kept, by its id.
const KEY: &str = "certificates/renewals/";
/// The first wait, in seconds.
const FIRST_WAIT: u64 = 3_600;
/// The longest wait, in seconds.
const LONGEST_WAIT: u64 = 86_400;
/// Who renews when nobody asked, in the audit log.
const ITSELF: &str = "paapeos";

/// How long to wait after `failures` tries that failed in a row. After a
/// good one too: a certificate that is due again at once is a mistake
/// somewhere, not a reason to ask every minute.
fn wait(failures: u32) -> u64 {
    let doubled = failures.saturating_sub(1).min(16);
    (FIRST_WAIT << doubled).min(LONGEST_WAIT)
}

/// What is kept of one source between tries.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    #[serde(default)]
    failures: u32,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    next_try: u64,
}

/// Shared between those who ask for a renewal and the one worker that makes
/// them.
#[derive(Default)]
pub struct RenewalHandle {
    /// One tick at a time.
    gate: tokio::sync::Mutex<()>,
    asked: Mutex<BTreeMap<String, Principal>>,
    running: Mutex<Option<String>>,
    wake: Notify,
}

/// Nothing panics while these are held, and what they hold is always whole.
fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl RenewalHandle {
    /// Waits until somebody asks for a renewal.
    pub async fn notified(&self) {
        self.wake.notified().await;
    }

    fn is_running(&self, id: &str) -> bool {
        held(&self.running).as_deref() == Some(id) || held(&self.asked).contains_key(id)
    }

    /// Queues one for `actor`; `false` when one is queued or going on.
    fn ask(&self, id: &str, actor: &Principal) -> bool {
        if self.is_running(id) {
            return false;
        }
        held(&self.asked).insert(id.to_string(), actor.clone());
        self.wake.notify_one();
        true
    }
}

/// Says one is going on, until it is dropped.
struct Running<'a>(&'a RenewalHandle);

impl<'a> Running<'a> {
    fn new(handle: &'a RenewalHandle, id: &str) -> Running<'a> {
        *held(&handle.running) = Some(id.to_string());
        Running(handle)
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        *held(&self.0.running) = None;
    }
}

impl Service {
    async fn renewal_kept(&self, id: &str) -> Result<Kept, String> {
        let Some(store) = &self.security.store else {
            return Err("renewing certificates needs a state store".into());
        };
        match store.get(&format!("{KEY}{id}")).await {
            Ok(Some(bytes)) => serde_json::from_slice(&bytes)
                .map_err(|_| "what is kept of the last renewal cannot be read".into()),
            Ok(None) => Ok(Kept::default()),
            Err(error) => Err(format!("the state store: {error}")),
        }
    }

    async fn keep_renewal(&self, id: &str, kept: &Kept) -> Result<(), String> {
        let Some(store) = &self.security.store else {
            return Err("renewing certificates needs a state store".into());
        };
        let bytes = serde_json::to_vec(kept).map_err(|error| error.to_string())?;
        store
            .put(&format!("{KEY}{id}"), bytes)
            .await
            .map_err(|error| format!("the state store: {error}"))
    }

    /// How the renewals stand, for each certificate paapeOS renews itself.
    pub(super) async fn renewals(&self) -> Vec<RenewalStatus> {
        let mut all = Vec::new();
        for source in &self.providers.renewers {
            let kept = self
                .renewal_kept(&source.id)
                .await
                .unwrap_or_else(|error| Kept {
                    // Nothing is renewed by itself then: not in order.
                    failures: 1,
                    error: Some(error),
                    ..Kept::default()
                });
            all.push(RenewalStatus {
                id: source.id.clone(),
                name: source.name.clone(),
                running: self.security.renewals.is_running(&source.id),
                failures: kept.failures,
                error: kept.error,
                next_try: (kept.next_try > 0).then_some(kept.next_try),
            });
        }
        all
    }

    /// Queues a renewal of the certificate of the service `id`, due or not,
    /// for the worker to make. Only for an operator; audited.
    ///
    /// # Errors
    ///
    /// An [`ExposureError`] that says why nothing was queued.
    pub async fn ask_renewal(&self, actor: &Principal, id: &str) -> Result<(), ExposureError> {
        if self.audit_log.is_none() {
            return Err(ActionError::NotAudited(
                "no audit log is configured, so no action is carried out".to_string(),
            )
            .into());
        }
        self.admit(actor, RENEW_ACTION, id).await?;
        if let Err(error) = self.check_renewal(actor, id) {
            return Err(self.refuse(actor, RENEW_ACTION, id, error).await?);
        }
        self.record(
            Self::event(actor, RENEW_ACTION, id, AuditOutcome::Requested),
            "the request",
        )
        .await?;
        if !self.security.renewals.ask(id, actor) {
            let error = refused(
                "a renewal of it is already asked for or going on",
                "service",
            );
            return Err(self.refuse(actor, RENEW_ACTION, id, error).await?);
        }
        self.security.cache.clear();
        Ok(())
    }

    fn check_renewal(&self, actor: &Principal, id: &str) -> Result<(), ExposureError> {
        if !actor.role.may_act() {
            return Err(ExposureError::Refused {
                reason: "only an operator may renew a certificate".into(),
                field: "role",
                forbidden: true,
            });
        }
        // A device let in today does not change what the others trust.
        if let Err(day) = crate::sessions::FirstDay::over() {
            return Err(ExposureError::Refused {
                reason: day.to_string(),
                field: "device",
                forbidden: true,
            });
        }
        if self.providers.renewers.iter().any(|one| one.id == id) {
            return Ok(());
        }
        // The renewers of a caller are those they may operate.
        if self.services.iter().any(|one| one.id == id) && !self.grants(id, None, Level::Operate) {
            return Err(not_operated());
        }
        Err(refused(
            format!("no service {id:?} renews a certificate"),
            "service",
        ))
    }

    /// One pass of the worker at `now` (Unix seconds): renews what an
    /// operator asked for, and what is due and not waiting after the last
    /// try. Answers how many certificates are new.
    ///
    /// A renewal that fails is no error of the pass: the reason is kept,
    /// shown and audited, and the next one waits longer.
    ///
    /// # Errors
    ///
    /// A sentence when a try could not be written down, so it was not made.
    pub async fn renew_tick(&self, now: u64) -> Result<usize, String> {
        if self.providers.renewers.is_empty() {
            return Ok(0);
        }
        let Ok(_gate) = self.security.renewals.gate.try_lock() else {
            return Ok(0);
        };
        let mut renewed = 0;
        let mut problem = None;
        for source in &self.providers.renewers {
            match self.renew_one(source, now).await {
                Ok(new) => renewed += usize::from(new),
                Err(error) => problem = Some(format!("{}: {error}", source.id)),
            }
        }
        problem.map_or(Ok(renewed), Err)
    }

    async fn renew_one(
        &self,
        source: &Source<dyn CertificateRenewer>,
        now: u64,
    ) -> Result<bool, String> {
        let id = source.id.as_str();
        let handle = &self.security.renewals;
        // From here on it reads as going on, so nobody asks for it twice.
        let asked = held(&handle.asked).get(id).cloned();
        let before = match self.renewal_kept(id).await {
            Ok(kept) => kept,
            // A person who asks gets past a record that cannot be read.
            Err(_) if asked.is_some() => Kept::default(),
            Err(error) => return Err(error),
        };
        if asked.is_none() {
            if before.next_try > now {
                return Ok(false);
            }
            // One that cannot tell is tried, so that its reason is shown.
            if matches!(source.port.due(now).await, Ok(false)) {
                return Ok(false);
            }
        }
        let _running = Running::new(handle, id);
        // Whoever asked while it was being looked at asked for this one.
        let asked = held(&handle.asked).remove(id).or(asked);

        let failures = before.failures.saturating_add(1);
        let mut kept = Kept {
            failures,
            error: Some("the server stopped before the last try ended".to_string()),
            next_try: now.saturating_add(wait(failures)),
        };
        let actor = asked.clone().unwrap_or_else(|| Principal {
            name: ITSELF.to_string(),
            role: Role::Operator,
        });
        let audit = |outcome| self.record(Self::event(&actor, RENEW_ACTION, id, outcome), "it");
        if let Err(error) = self.keep_renewal(id, &kept).await {
            if asked.is_some() {
                let _ = audit(AuditOutcome::Failed(error.clone())).await;
            }
            return Err(error);
        }
        if asked.is_none() {
            // Whoever asked was recorded when they did.
            if let Err(error) = audit(AuditOutcome::Requested).await {
                kept.error = Some(error.to_string());
                self.keep_renewal(id, &kept).await?;
                return Err(error.to_string());
            }
        }
        let (outcome, new) = match source.port.renew(now, asked.is_some()).await {
            Ok(Renewal::Renewed { left, .. }) => {
                tracing::info!(service = id, "a certificate was renewed");
                let left = (!left.is_empty()).then(|| clipped(left.join("; ")));
                kept = Kept {
                    failures: 0,
                    error: left,
                    next_try: now.saturating_add(wait(0)),
                };
                (AuditOutcome::Succeeded, true)
            }
            Ok(Renewal::NotDue) => {
                kept = before;
                (AuditOutcome::Refused("it is not due yet".into()), false)
            }
            Err(error) => {
                let reason = clipped(error.to_string().replace(char::is_control, " "));
                tracing::warn!(service = id, %reason, "a certificate was not renewed");
                kept.error = Some(reason.clone());
                (AuditOutcome::Failed(reason), false)
            }
        };
        let written = self.keep_renewal(id, &kept).await;
        self.security.cache.clear();
        self.security.issuers_cache.clear();
        audit(outcome).await.map_err(|error| error.to_string())?;
        written.map(|()| new)
    }
}

#[cfg(test)]
mod tests;
