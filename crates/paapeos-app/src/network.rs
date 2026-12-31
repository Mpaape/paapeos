//! The use cases of the network services (ADR 28): reading each DNS filter
//! and carrying out the actions on them.
//!
//! Every action follows the same rule as a restart: the caller is
//! throttled, the action is refused (and the refusal audited) unless the
//! caller is an operator, or whom a rule of access grants the source's
//! actions (ADR 49), and confirmed it on a source that exists, the
//! request is audited before anything changes, then its result. What the
//! audit log records is the action and its target, never a secret and never
//! anything from a query log.
//!
//! Query logs are read only by [`Service::filter_queries`], for an
//! operator, when `[network] query_log` is on; the read is audited with the
//! source alone.

use crate::access::Decision;
use crate::actions::resource::capability_of;
use crate::{section, ActionError, Admission, Service, TARGET_LIMIT};
use futures::future::join_all;
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::network::access::{probe, valid_device, valid_peer};
use paapeos_core::network::action::{PAUSE_MAX_MINUTES, PAUSE_MIN_MINUTES};
use paapeos_core::network::address::{normal_name, valid_name};
use paapeos_core::network::firewall::exposure;
use paapeos_core::network::{
    find, AccessPath, AccessView, ActionAnswer, ActionRequest, DnsFilter, Enrolment, FilterDetail,
    FilterView, FirewallView, ListKind, LocalRecord, NetworkAction, QueryEntry, Source,
};
use paapeos_core::ports::ProviderResult;
use paapeos_core::service::Capability;
use paapeos_core::Section;
use std::time::{Duration, Instant};

/// How many blocked names the detail of a filter lists.
pub const TOP_BLOCKED: usize = 10;
/// The most queries one read of a query log returns.
pub const QUERIES_MAX: usize = 200;
/// The audit name of reading a query log.
pub const QUERIES_ACTION: &str = "network.queries.read";

/// Why a read of a query log was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryLogError {
    /// `[network] query_log` is off.
    Off,
    /// Only an operator may read it.
    Forbidden,
    /// No filter has that id.
    NotFound,
    /// The read could not be audited, so nothing was read.
    NotAudited(String),
    /// The filter could not be asked.
    Failed(String),
}

impl std::fmt::Display for QueryLogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            QueryLogError::Off => f.write_str(
                "query logs show what people browse and are off: set [network] query_log = true to read them",
            ),
            QueryLogError::Forbidden => f.write_str("only an operator may read a query log"),
            QueryLogError::NotFound => f.write_str("no DNS filter has that id"),
            QueryLogError::NotAudited(message) | QueryLogError::Failed(message) => {
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for QueryLogError {}

pub(crate) fn clipped(mut text: String) -> String {
    if text.len() > TARGET_LIMIT {
        let mut end = TARGET_LIMIT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

impl Service {
    /// Every DNS filter and whether it blocks, for the network module.
    pub(crate) async fn filter_views(&self) -> Vec<FilterView> {
        join_all(self.providers.filters.iter().map(|source| async move {
            FilterView {
                id: source.id.clone(),
                name: source.name.clone(),
                status: section(Some(source.port.status()), self.limit).await,
            }
        }))
        .await
    }

    /// Every way into the lab from outside, with its devices and whether
    /// it can work from outside.
    pub(crate) async fn access_views(&self) -> Vec<AccessView> {
        join_all(self.providers.access.iter().map(|source| async move {
            let port = &source.port;
            let (peers, endpoint, keys) = tokio::join!(
                section(Some(port.peers()), self.limit),
                section(Some(port.endpoint()), self.limit),
                section(Some(port.keys()), self.limit),
            );
            let probe = match endpoint {
                Section::Ready(endpoint) => Section::Ready(probe(endpoint.as_ref())),
                Section::NotConfigured => Section::Ready(probe(None)),
                Section::Failed(error) => Section::Failed(error),
            };
            AccessView {
                id: source.id.clone(),
                name: source.name.clone(),
                kind: port.kind(),
                peers,
                probe,
                keys,
                read_only: port.read_only(),
            }
        }))
        .await
    }

    /// One way in; `None` when none has the id `id`.
    pub async fn network_access(&self, id: &str) -> Option<AccessView> {
        let wanted = find(&self.providers.access, id)?.id.clone();
        self.access_views()
            .await
            .into_iter()
            .find(|view| view.id == wanted)
    }

    /// Every firewall: what it leaves open to the outside, its zones,
    /// rules, port forwards, leases and certificates. Read only.
    pub(crate) async fn firewall_views(&self) -> Vec<FirewallView> {
        join_all(self.providers.firewalls.iter().map(|source| async move {
            let port = &source.port;
            let (zones, rules, forwards, leases, certificates) = tokio::join!(
                section(Some(port.zones()), self.limit),
                section(Some(port.rules()), self.limit),
                section(Some(port.forwards()), self.limit),
                section(Some(port.leases()), self.limit),
                section(Some(port.certificates()), self.limit),
            );
            let exposure = match (&zones, &rules) {
                (Section::Ready(zones), Section::Ready(rules)) => {
                    let none = Vec::new();
                    let forwards = forwards.ready().unwrap_or(&none);
                    Section::Ready(exposure(zones, rules, forwards))
                }
                (Section::Failed(error), _) | (_, Section::Failed(error)) => {
                    Section::Failed(error.clone())
                }
                _ => Section::NotConfigured,
            };
            let certificates = match certificates {
                Section::Ready(mut list) => {
                    list.retain(|one| {
                        !self.withholds_host(&one.subject) && !self.withholds_host(&one.name)
                    });
                    list.sort_by_key(|certificate| certificate.expires);
                    Section::Ready(list)
                }
                other => other,
            };
            FirewallView {
                id: source.id.clone(),
                name: source.name.clone(),
                exposure,
                zones,
                rules,
                forwards,
                leases,
                certificates,
            }
        }))
        .await
    }

    /// One firewall; `None` when none has the id `id`.
    pub async fn network_firewall(&self, id: &str) -> Option<FirewallView> {
        let wanted = find(&self.providers.firewalls, id)?.id.clone();
        self.network()
            .await
            .firewalls
            .into_iter()
            .find(|view| view.id == wanted)
    }

    /// The place of one firewall, as a screen; `None` when none has the id
    /// `id`.
    pub async fn network_firewall_screen(
        &self,
        id: &str,
        tx: &crate::screens::Texts<'_>,
    ) -> Option<paapeos_core::presentation::ui::Screen> {
        let view = self.network_firewall(id).await?;
        Some(crate::screens::network::firewall::place(
            tx,
            &view,
            time::now_unix(),
        ))
    }

    /// Whether the owner lets operators enrol devices.
    #[must_use]
    pub fn remote_access_on(&self) -> bool {
        self.network.remote_access
    }

    /// One DNS filter in detail; `None` when no filter has the id `id`.
    pub async fn network_filter(&self, id: &str) -> Option<FilterDetail> {
        let source = find(&self.providers.filters, id)?;
        let port = &source.port;
        let (status, top_blocked, mut records, rules, leases) = tokio::join!(
            section(Some(port.status()), self.limit),
            section(Some(port.top_blocked(TOP_BLOCKED)), self.limit),
            section(Some(port.records()), self.limit),
            section(Some(port.rules()), self.limit),
            section(Some(port.leases()), self.limit),
        );
        if let Section::Ready(records) = &mut records {
            records.retain(|record| !self.withholds_host(&record.name));
        }
        Some(FilterDetail {
            id: source.id.clone(),
            name: source.name.clone(),
            status,
            top_blocked,
            records,
            rules,
            leases,
        })
    }

    /// The place of one DNS filter, as a screen; `None` when no filter has
    /// the id `id`. Buttons and forms only for a caller who may act.
    pub async fn network_filter_screen(
        &self,
        id: &str,
        tx: &crate::screens::Texts<'_>,
    ) -> Option<paapeos_core::presentation::ui::Screen> {
        let detail = self.network_filter(id).await?;
        Some(crate::screens::network::filter(
            tx,
            &detail,
            self.may_act_on_network(tx.caller, &detail.id, Capability::DnsFilter),
        ))
    }

    /// The place of one way in, as a screen; `None` when none has the id
    /// `id`.
    pub async fn network_access_screen(
        &self,
        id: &str,
        tx: &crate::screens::Texts<'_>,
    ) -> Option<paapeos_core::presentation::ui::Screen> {
        let view = self.network_access(id).await?;
        Some(crate::screens::network::access::place(
            tx,
            &view,
            self.may_act_on_network(tx.caller, &view.id, Capability::Access),
            self.network.remote_access,
        ))
    }

    /// Whether `caller` may carry out the actions of `capability` on the
    /// network service `id`: an operator, or whom a rule grants them, with
    /// an audit log to record it.
    #[must_use]
    pub fn may_act_on_network(
        &self,
        caller: Option<&Principal>,
        id: &str,
        capability: Capability,
    ) -> bool {
        self.audit_log.is_some()
            && caller.is_some_and(|caller| {
                self.may_act_on(caller, id, Some(capability)) == Decision::Allowed
            })
    }

    /// What decides whether `actor` may ask for `action`.
    pub(crate) fn network_decision(&self, actor: &Principal, action: &NetworkAction) -> Decision {
        self.may_act_on(actor, action.source(), Some(capability_of(action)))
    }

    /// The newest queries of the filter `id`: what each device asked for.
    /// Only for an operator, only when `[network] query_log` is on, and
    /// audited with the source alone. Never part of a module, the context
    /// for agents or an MCP tool.
    ///
    /// # Errors
    ///
    /// A [`QueryLogError`] that says why nothing was read.
    pub async fn filter_queries(
        &self,
        caller: &Principal,
        id: &str,
        limit: usize,
    ) -> Result<Vec<QueryEntry>, QueryLogError> {
        if !self.network.query_log {
            return Err(QueryLogError::Off);
        }
        if !caller.role.may_act() {
            return Err(QueryLogError::Forbidden);
        }
        let source = find(&self.providers.filters, id).ok_or(QueryLogError::NotFound)?;
        let Some(audit) = &self.audit_log else {
            return Err(QueryLogError::NotAudited(
                "no audit log is configured, so no query log is read".to_string(),
            ));
        };
        let event = AuditEvent {
            at: time::rfc3339(time::now_unix()),
            actor: caller.name.clone(),
            action: QUERIES_ACTION.to_string(),
            target: clipped(source.id.escape_default().to_string()),
            outcome: AuditOutcome::Succeeded,
            id: String::new(),
            via: None,
            reason: None,
            operation: None,
        };
        audit.record(event).await.map_err(|error| {
            QueryLogError::NotAudited(format!(
                "the read could not be recorded, so nothing was read: {error}"
            ))
        })?;
        match tokio::time::timeout(self.limit, source.port.queries(limit.clamp(1, QUERIES_MAX)))
            .await
        {
            Ok(Ok(queries)) => Ok(queries),
            Ok(Err(error)) => Err(QueryLogError::Failed(error.to_string())),
            Err(_) => Err(QueryLogError::Failed("timed out".to_string())),
        }
    }

    /// Carries out a network action for `actor`.
    ///
    /// Audited as a restart is: a refusal as one event; an attempt as a
    /// `requested` event before anything changes, then its result. A
    /// refusal is not an error: it comes back as the event.
    ///
    /// # Errors
    ///
    /// [`ActionError::TooMany`] when the caller is over its limit;
    /// [`ActionError::NotAudited`] when no audit log is configured or an
    /// event cannot be written.
    pub async fn network_act(
        &self,
        actor: &Principal,
        request: ActionRequest,
    ) -> Result<ActionAnswer, ActionError> {
        let Some(audit) = &self.audit_log else {
            return Err(ActionError::NotAudited(
                "no audit log is configured, so no action is carried out".to_string(),
            ));
        };
        let action = request.action;
        let target = clipped(action.audit_target());
        let event = |outcome| AuditEvent {
            at: time::rfc3339(time::now_unix()),
            actor: actor.name.clone(),
            action: action.audit_name().to_string(),
            target: target.clone(),
            outcome,
            id: String::new(),
            via: None,
            reason: None,
            operation: None,
        };
        let record = |event: AuditEvent, what: &'static str| async move {
            audit.record(event.clone()).await.map_err(|error| {
                ActionError::NotAudited(format!("{what} could not be recorded: {error}"))
            })?;
            self.ran(&event).await;
            Ok::<AuditEvent, ActionError>(event)
        };
        match self
            .throttle
            .admit(&actor.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => {}
            Admission::FirstOver(retry_after) => {
                record(
                    event(AuditOutcome::Refused(format!(
                        "more than {} actions in {} s: further attempts in this window are refused without being recorded",
                        self.action_limit.burst,
                        self.action_limit.window.as_secs()
                    ))),
                    "the refusal",
                )
                .await?;
                return Err(ActionError::TooMany { retry_after });
            }
            Admission::Over(retry_after) => return Err(ActionError::TooMany { retry_after }),
        }
        let checked = if self.network_decision(actor, &action) == Decision::ByRole {
            Err("only an operator may change a network service".to_string())
        } else if !request.confirm {
            Err("not confirmed: send \"confirm\": true once the person agreed".to_string())
        } else {
            self.check(&action)
        };
        let run = match checked {
            Ok(run) => run,
            Err(reason) => {
                let refused = record(event(AuditOutcome::Refused(reason)), "the refusal").await?;
                return Ok(ActionAnswer {
                    event: refused,
                    enrolment: None,
                });
            }
        };
        audit
            .record(event(AuditOutcome::Requested))
            .await
            .map_err(|error| {
                ActionError::NotAudited(format!(
                    "the request could not be recorded, so nothing was done: {error}"
                ))
            })?;
        // The enrolment's secret stays in this variable: never in an event,
        // a log line or a cache.
        let mut enrolment = None;
        let outcome = match tokio::time::timeout(self.limit, run.go()).await {
            Ok(Ok(given)) => {
                enrolment = given;
                AuditOutcome::Succeeded
            }
            Ok(Err(error)) => AuditOutcome::Failed(error.to_string()),
            Err(_) => AuditOutcome::Failed("timed out".to_string()),
        };
        if outcome == AuditOutcome::Succeeded {
            self.caches.network.clear();
        }
        let done = record(event(outcome), "the result").await?;
        Ok(ActionAnswer {
            event: done,
            enrolment,
        })
    }

    /// What `action` will do, or why it is refused.
    fn check(&self, action: &NetworkAction) -> Result<Run, String> {
        let granted = |id: &str, capability| {
            if self.operates(id, capability) {
                Ok(())
            } else {
                Err(format!(
                    "you are granted to see \"{}\", not to change it",
                    id.escape_default()
                ))
            }
        };
        let filter = |id: &str| {
            let source = find(&self.providers.filters, id)
                .cloned()
                .ok_or_else(|| format!("no DNS filter has the id \"{}\"", id.escape_default()))?;
            granted(&source.id, Capability::DnsFilter).map(|()| source)
        };
        let access = |id: &str| {
            let source = find(&self.providers.access, id).cloned().ok_or_else(|| {
                format!("no way into the lab has the id \"{}\"", id.escape_default())
            })?;
            granted(&source.id, Capability::Access)?;
            if source.port.read_only() {
                return Err(format!(
                    "paapeOS only reads \"{}\": devices are let in and taken out at the service itself",
                    source.id.escape_default()
                ));
            }
            Ok(source)
        };
        let name = |name: &str| {
            let name = normal_name(name);
            if valid_name(&name) {
                Ok(name)
            } else {
                Err(format!(
                    "\"{}\" is not a plain DNS name",
                    name.escape_default()
                ))
            }
        };
        Ok(match action {
            NetworkAction::PauseFiltering { source, minutes } => {
                if !(PAUSE_MIN_MINUTES..=PAUSE_MAX_MINUTES).contains(minutes) {
                    return Err(format!(
                        "a pause lasts from {PAUSE_MIN_MINUTES} to {PAUSE_MAX_MINUTES} minutes"
                    ));
                }
                Run::Pause(
                    filter(source)?,
                    Duration::from_secs(u64::from(*minutes) * 60),
                )
            }
            NetworkAction::ResumeFiltering { source } => Run::Resume(filter(source)?),
            NetworkAction::AddRecord {
                source,
                name,
                answer,
            } => {
                let record = LocalRecord {
                    name: name.clone(),
                    answer: answer.clone(),
                }
                .checked()?;
                Run::AddRecord(filter(source)?, record)
            }
            NetworkAction::RemoveRecord {
                source,
                name,
                answer,
            } => {
                let record = LocalRecord {
                    name: name.clone(),
                    answer: answer.clone(),
                }
                .checked()?;
                Run::RemoveRecord(filter(source)?, record)
            }
            NetworkAction::ListName {
                source,
                name: named,
                list,
            } => {
                if !matches!(list, ListKind::Allow | ListKind::Block) {
                    return Err("a name is put on the allow or the block list".to_string());
                }
                Run::Rule(filter(source)?, name(named)?, Some(*list))
            }
            NetworkAction::UnlistName {
                source,
                name: named,
            } => Run::Rule(filter(source)?, name(named)?, None),
            NetworkAction::EnrolDevice { source, device } => {
                if !self.network.remote_access {
                    return Err("a new device could reach the lab from outside, and enrolling is off: the owner turns it on with [network] remote_access = true".to_string());
                }
                if !valid_device(device) {
                    return Err("a device's name is 1 to 63 letters, digits, - and _".to_string());
                }
                Run::Enrol(access(source)?, device.clone())
            }
            NetworkAction::RevokePeer { source, peer } => {
                if !valid_peer(peer) {
                    return Err("a peer's id is 1 to 64 letters, digits, - and _".to_string());
                }
                Run::Revoke(access(source)?, peer.clone())
            }
            _ => return Err("this build does not know that action".to_string()),
        })
    }
}

/// An action that passed every check, ready to be carried out.
enum Run {
    Pause(Source<dyn DnsFilter>, Duration),
    Resume(Source<dyn DnsFilter>),
    AddRecord(Source<dyn DnsFilter>, LocalRecord),
    RemoveRecord(Source<dyn DnsFilter>, LocalRecord),
    Rule(Source<dyn DnsFilter>, String, Option<ListKind>),
    Enrol(Source<dyn AccessPath>, String),
    Revoke(Source<dyn AccessPath>, String),
}

impl Run {
    /// Carries the action out; an enrolment gives back its configuration.
    async fn go(self) -> ProviderResult<Option<Enrolment>> {
        match self {
            Run::Pause(source, duration) => source.port.pause(duration).await.map(|()| None),
            Run::Resume(source) => source.port.resume().await.map(|()| None),
            Run::AddRecord(source, record) => source.port.add_record(&record).await.map(|()| None),
            Run::RemoveRecord(source, record) => {
                source.port.remove_record(&record).await.map(|()| None)
            }
            Run::Rule(source, name, list) => source.port.set_rule(&name, list).await.map(|()| None),
            Run::Enrol(source, device) => source.port.enrol(&device).await.map(Some),
            Run::Revoke(source, peer) => source.port.revoke(&peer).await.map(|()| None),
        }
    }
}

#[cfg(test)]
mod tests;
