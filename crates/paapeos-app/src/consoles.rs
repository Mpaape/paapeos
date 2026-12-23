//! Consoles behind a video converter (ADR 61): read what each converter has
//! loaded, choose a console, change a setting, or go back to what the slot
//! was saved with.
//!
//! Acting follows the home's rules: only an operator, every attempt audited
//! (`requested` before anything is sent, then the outcome) and the same
//! per-caller limit as restarts. The state is read before a change and kept:
//! a change that fails is put back, and the failure says whether it could
//! be. One converter has one change at a time, and a change that began goes
//! on to its end when whoever asked is gone.

use crate::household::GAMES;
use crate::{section, ActionError, Admission, Cached, Service, DATA_TTL};
use paapeos_core::api::actions::ErrorKind;
use paapeos_core::consoles::{
    Console, ConverterCommand, ConverterEntry, ConverterState, ConvertersView, VideoConverter,
};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal, Role};
use paapeos_core::people::Asker;
use paapeos_core::ports::{AuditLog, Sourced};
use paapeos_core::service::Capability;
use paapeos_core::Section;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The audit name of choosing a console.
pub const SELECT_AUDIT: &str = "consoles.select";
/// The audit name of changing a setting.
pub const SET_AUDIT: &str = "consoles.set";
/// The audit name of going back to what the slot was saved with.
pub const RESTORE_AUDIT: &str = "consoles.restore";

/// How long one change may take, and then how long putting it back may: the
/// device is slow, and says what it did only once a second.
const CHANGE: Duration = Duration::from_secs(40);

/// The converters' part of the [`Service`]: which are being changed, and
/// what each last said. Shared by every view and kept across a rebuild.
#[derive(Default)]
pub(crate) struct Converters {
    changing: Mutex<HashSet<String>>,
    read: Mutex<HashMap<String, Arc<Cached<Section<ConverterState>>>>>,
}

fn locked<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Converters {
    fn last(&self, id: &str) -> Arc<Cached<Section<ConverterState>>> {
        locked(&self.read)
            .entry(id.to_string())
            .or_insert_with(|| Arc::new(Cached::new(DATA_TTL)))
            .clone()
    }

    fn begin(self: &Arc<Self>, id: &str) -> Option<Place> {
        locked(&self.changing)
            .insert(id.to_string())
            .then(|| Place {
                converters: self.clone(),
                id: id.to_string(),
            })
    }
}

/// The one change of a converter that runs; its place is free when dropped,
/// and what was read before is forgotten.
struct Place {
    converters: Arc<Converters>,
    id: String,
}

impl Drop for Place {
    fn drop(&mut self) {
        self.converters.last(&self.id).clear();
        locked(&self.converters.changing).remove(&self.id);
    }
}

/// What a change gave: the last audit event, for a refusal the kind of error
/// and what is missing, and the console chosen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ConsolesAnswer {
    /// The last event written; its outcome says what happened.
    pub event: AuditEvent,
    /// The console chosen, whose `input` is the one to choose on the
    /// television.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub console: Option<Console>,
    /// Why it was refused, when it was.
    #[serde(skip)]
    pub refusal: Option<(ErrorKind, &'static str)>,
}

/// What is asked of a converter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsolesChange<'a> {
    /// Choose the console with this id.
    Select(&'a str),
    /// Give a setting a value.
    Set(&'a str, &'a str),
    /// Go back to what the slot was saved with.
    Restore,
}

impl ConsolesChange<'_> {
    fn audit_action(self) -> &'static str {
        match self {
            ConsolesChange::Select(_) => SELECT_AUDIT,
            ConsolesChange::Set(..) => SET_AUDIT,
            ConsolesChange::Restore => RESTORE_AUDIT,
        }
    }

    fn target(self, converter: &str) -> String {
        let text = match self {
            ConsolesChange::Select(console) => format!("{converter}/{console}"),
            ConsolesChange::Set(setting, value) => format!("{converter}/{setting}={value}"),
            ConsolesChange::Restore => converter.to_string(),
        };
        // Until it is checked, it is whatever the caller wrote.
        text.escape_default().take(160).collect()
    }
}

type Refusal = (ErrorKind, &'static str, String);

/// The command of `change`, checked against what `converter` declares and
/// what it said of itself, and the console it chooses.
fn command_of(
    change: ConsolesChange<'_>,
    converter: &dyn VideoConverter,
    now: &ConverterState,
) -> Result<(ConverterCommand, Option<Console>), Refusal> {
    match change {
        ConsolesChange::Restore => Ok((ConverterCommand::Restore, None)),
        ConsolesChange::Select(id) => {
            let console = converter
                .consoles()
                .into_iter()
                .find(|console| console.id == id)
                .ok_or((
                    ErrorKind::NotFound,
                    "console",
                    "the converter has no such console".to_string(),
                ))?;
            Ok((ConverterCommand::Slot(console.slot.clone()), Some(console)))
        }
        ConsolesChange::Set(setting, value) => {
            let command = ConverterCommand::from_setting(setting, value)
                .map_err(|why| (ErrorKind::Invalid, "value", why))?;
            match &command {
                ConverterCommand::Resolution(resolution)
                    if !converter.resolutions().contains(resolution) =>
                {
                    Err((
                        ErrorKind::Invalid,
                        "value",
                        format!(
                            "the converter draws at {}",
                            converter.resolutions().join(", ")
                        ),
                    ))
                }
                ConverterCommand::Filter(id, _)
                    if !now.filters.iter().any(|filter| filter.id == *id) =>
                {
                    Err((
                        ErrorKind::Invalid,
                        "setting",
                        "the converter has no such setting".to_string(),
                    ))
                }
                _ => Ok((command, None)),
            }
        }
    }
}

/// Makes the change; when it fails, makes the converter again as `kept`, and
/// the reason says both.
async fn change_or_put_back(
    converter: &dyn VideoConverter,
    command: &ConverterCommand,
    kept: &ConverterState,
) -> AuditOutcome {
    let failed = match tokio::time::timeout(CHANGE, converter.apply(command)).await {
        Ok(Ok(())) => return AuditOutcome::Succeeded,
        Ok(Err(error)) => error.to_string(),
        Err(_) => "timed out".to_string(),
    };
    let back = match tokio::time::timeout(CHANGE, converter.put_back(kept)).await {
        Ok(Ok(())) => "the converter is as it was before".to_string(),
        Ok(Err(error)) => format!("and it could not be put back as it was: {error}"),
        Err(_) => "and it could not be put back as it was: timed out".to_string(),
    };
    AuditOutcome::Failed(format!("{failed}; {back}"))
}

/// An attempt, and where its events go.
#[derive(Clone)]
struct Attempt {
    actor: String,
    action: &'static str,
    target: String,
    audit: Arc<dyn AuditLog>,
}

impl Attempt {
    async fn record(
        &self,
        outcome: AuditOutcome,
        failure: &str,
    ) -> Result<AuditEvent, ActionError> {
        let event = AuditEvent {
            at: time::rfc3339(time::now_unix()),
            actor: self.actor.clone(),
            action: self.action.to_string(),
            target: self.target.clone(),
            outcome,
            id: String::new(),
            via: None,
            reason: None,
            operation: None,
        };
        self.audit
            .record(event.clone())
            .await
            .map_err(|error| ActionError::NotAudited(format!("{failure}: {error}")))?;
        Ok(event)
    }
}

impl Service {
    /// Whether `asker` may change the converter `id`: only an operator.
    fn may_change(&self, asker: &Asker, id: &str) -> bool {
        self.audit_log.is_some()
            && asker.principal().is_some_and(|actor| actor.role.may_act())
            && self.operates(id, Capability::Consoles)
    }

    async fn read_converter(&self, one: &Sourced<dyn VideoConverter>) -> Section<ConverterState> {
        let last = self.converters.last(&one.source);
        // While it is being changed it is not asked: it does one thing at a
        // time.
        if locked(&self.converters.changing).contains(&one.source) {
            if let Some((_, state)) = last.peek_at(None) {
                return state;
            }
        }
        last.get(|| section(Some(one.provider.state()), self.limit))
            .await
    }

    async fn read_converters(&self, asker: Option<&Asker>) -> ConvertersView {
        let reads = self.providers.converters.iter().map(|one| async move {
            ConverterEntry::new(
                one.source.clone(),
                one.provider.as_ref(),
                self.read_converter(one).await,
                asker.is_some_and(|asker| self.may_change(asker, &one.source)),
            )
        });
        ConvertersView {
            converters: futures::future::join_all(reads).await,
        }
    }

    /// Every converter and its consoles, with nothing anyone may do.
    pub async fn converters(&self) -> ConvertersView {
        self.read_converters(None).await
    }

    /// The converters and their consoles, for `asker`; `None` when the games
    /// are not shown to them (ADR 31), and nothing is read then.
    pub async fn converters_for(&self, asker: &Asker) -> Option<ConvertersView> {
        if !self.household_shows(asker, GAMES) {
            return None;
        }
        Some(self.read_converters(Some(asker)).await)
    }

    async fn refuse_consoles(
        &self,
        attempt: &Attempt,
        (kind, needs, reason): Refusal,
    ) -> Result<ConsolesAnswer, ActionError> {
        let event = attempt
            .record(
                AuditOutcome::Refused(reason),
                "the refusal could not be recorded",
            )
            .await?;
        self.ran(&event).await;
        Ok(ConsolesAnswer {
            event,
            console: None,
            refusal: Some((kind, needs)),
        })
    }

    /// Makes `change` on the converter `id` for `asker`. A refusal is not an
    /// error: it comes back as an event whose outcome is
    /// [`AuditOutcome::Refused`].
    ///
    /// # Errors
    ///
    /// [`ActionError::TooMany`] over the caller's limit;
    /// [`ActionError::NotAudited`] without an audit log, or when an event
    /// cannot be written (if the `requested` one cannot, nothing was sent).
    pub async fn consoles_change(
        &self,
        asker: &Asker,
        id: &str,
        change: ConsolesChange<'_>,
    ) -> Result<ConsolesAnswer, ActionError> {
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
        let attempt = Attempt {
            actor: actor.name.clone(),
            action: change.audit_action(),
            target: change.target(id),
            audit,
        };
        match self
            .throttle
            .admit(&actor.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => {}
            Admission::FirstOver(retry_after) => {
                let reason = format!(
                    "more than {} actions in {} s: further attempts in this window are refused without being recorded",
                    self.action_limit.burst,
                    self.action_limit.window.as_secs()
                );
                self.refuse_consoles(&attempt, (ErrorKind::TooMany, "", reason))
                    .await?;
                return Err(ActionError::TooMany { retry_after });
            }
            Admission::Over(retry_after) => return Err(ActionError::TooMany { retry_after }),
        }
        if !actor.role.may_act() {
            let reason = "only an operator may change a video converter".to_string();
            return self
                .refuse_consoles(&attempt, (ErrorKind::Forbidden, "role operator", reason))
                .await;
        }
        let Some(converter) = self
            .providers
            .converters
            .iter()
            .find(|one| one.source == id)
            .map(|one| one.provider.clone())
        else {
            let reason = "there is no such video converter".to_string();
            return self
                .refuse_consoles(&attempt, (ErrorKind::NotFound, "converter", reason))
                .await;
        };
        if !self.operates(id, Capability::Consoles) {
            let reason = "you are granted to see this converter, not to change it".to_string();
            return self
                .refuse_consoles(&attempt, (ErrorKind::Forbidden, "[access]", reason))
                .await;
        }
        let Some(place) = self.converters.begin(id) else {
            let reason = format!("{id} is being changed: try again once that ends");
            return self
                .refuse_consoles(&attempt, (ErrorKind::Conflict, "converter", reason))
                .await;
        };
        // As it is now, not as it was when a screen was drawn.
        let read = match tokio::time::timeout(self.limit, converter.state()).await {
            Ok(Ok(state)) => Ok(state),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Err("timed out".to_string()),
        };
        let kept = match read {
            Ok(state) => state,
            Err(why) => {
                let reason = format!("its state could not be read, so nothing was sent: {why}");
                return self
                    .refuse_consoles(&attempt, (ErrorKind::Failed, "converter", reason))
                    .await;
            }
        };
        let (command, console) = match command_of(change, converter.as_ref(), &kept) {
            Ok(checked) => checked,
            Err(refusal) => return self.refuse_consoles(&attempt, refusal).await,
        };
        attempt
            .record(
                AuditOutcome::Requested,
                "the request could not be recorded, so nothing was sent",
            )
            .await?;
        // On a task of its own: a caller that leaves does not leave the
        // converter half changed. It is audited as the request that asked.
        let context = crate::audit::current();
        let making = async move {
            let _place = place;
            let outcome = change_or_put_back(converter.as_ref(), &command, &kept).await;
            attempt
                .record(
                    outcome,
                    "the change ended but its result could not be recorded",
                )
                .await
        };
        let done = tokio::spawn(async move {
            match context {
                Some(context) => crate::audit::within(context, making).await,
                None => making.await,
            }
        })
        .await
        .map_err(|error| ActionError::NotAudited(format!("the change was cut short: {error}")))??;
        self.ran(&done).await;
        Ok(ConsolesAnswer {
            event: done,
            console,
            refusal: None,
        })
    }
}

#[cfg(test)]
mod tests;
