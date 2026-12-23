//! The reports people send about failures (ADR 60): cleaned, kept on this
//! server, read by its operators and marked solved by them. Nothing here
//! sends anything anywhere: the address of an issue is only written, for an
//! operator's own browser to open.

use crate::screens::Texts;
use crate::{Admission, Service};
use paapeos_core::comms::{MessageKind, Priority};
use paapeos_core::events::EventKind;
use paapeos_core::failure::{Client, FailureKind, Report, NOTE_MAX, STEPS_MAX};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::ports::{ProviderError, StateStore};
use paapeos_core::presentation::i18n::Lang;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(test)]
mod tests;

/// How many reports are kept; the oldest go first.
pub const REPORTS_MAX: usize = 500;
/// For how many days a report is kept.
pub const REPORTS_DAYS: u64 = 30;
/// The audit name of marking a failure's reports solved.
pub const SOLVE_ACTION: &str = "reports.solve";

/// How many bytes one field of a report may hold; the note has its own
/// bound, [`NOTE_MAX`].
const FIELD_MAX: usize = 200;
/// How many notes a group shows: the newest.
const NOTES_SHOWN: usize = 5;
/// How many versions or systems the text of an issue names, so that its
/// address stays one a browser and the project's host take.
const NAMED_IN_AN_ISSUE: usize = 10;
/// Where the reports are kept: `reports/<key>/<id>`.
const REPORTS: &str = "reports/";
/// Where a solved failure is marked: `reports-solved/<key>`.
const SOLVED: &str = "reports-solved/";

/// A report taken: its id, and the failure it counts with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Received {
    /// The report's id.
    pub id: String,
    /// The code and the place: `W-SVC-502@media`.
    pub key: String,
}

/// The reports of one failure: the same code in the same place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportGroup {
    /// The code and the place.
    pub key: String,
    /// The failure's code.
    pub code: String,
    /// The application of the newest report.
    pub client: Client,
    /// The place of the application that failed.
    pub place: String,
    /// How many reports are kept.
    pub count: usize,
    /// When the oldest of them arrived, RFC 3339.
    pub first: String,
    /// When the newest arrived.
    pub last: String,
    /// The versions of the applications that reported it.
    pub versions: Vec<String>,
    /// The systems they run on.
    pub systems: Vec<String>,
    /// Where in their source the applications ended by themselves, when that
    /// is what happened: `paapeos-desktop/src/app.rs:120`.
    pub ended: Vec<String>,
    /// What people wrote, the newest first, at most five.
    pub notes: Vec<String>,
    /// Whether an operator marked it solved, with nothing newer since.
    pub solved: bool,
    /// The address of a new issue of the project with the facts written.
    /// The server never opens it.
    pub issue: String,
}

/// Why something about reports was not done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportError {
    /// Nobody signed in, or not an operator.
    Forbidden,
    /// The report is too large, or has no code or place.
    Invalid(&'static str),
    /// No report has this key.
    NotFound,
    /// Too many in a short time.
    TooMany {
        /// When to try again.
        retry_after: Duration,
    },
    /// The server keeps no reports, or its state or audit log failed.
    Unavailable(String),
}

impl std::fmt::Display for ReportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReportError::Forbidden => f.write_str("reports are read and solved by operators"),
            ReportError::Invalid(why) => f.write_str(why),
            ReportError::NotFound => f.write_str("no report has this key"),
            ReportError::TooMany { .. } => f.write_str("too many in a short time"),
            ReportError::Unavailable(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for ReportError {}

fn unavailable(error: ProviderError) -> ReportError {
    ReportError::Unavailable(error.to_string())
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// A key is a code, `@` and a place's name: nothing else becomes part of a
/// key of the store or of a route.
fn valid_key(key: &str) -> bool {
    key.split_once('@').is_some_and(|(code, place)| {
        !code.is_empty()
            && code
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
            && !place.is_empty()
            && place.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
    })
}

fn within_bounds(report: &Report) -> Result<(), ReportError> {
    let fields = [
        &report.version,
        &report.system,
        &report.place,
        &report.code,
        &report.at,
    ];
    if report.steps.len() > STEPS_MAX {
        return Err(ReportError::Invalid("a report holds at most ten steps"));
    }
    if fields
        .into_iter()
        .chain(&report.steps)
        .chain(&report.ended)
        .any(|field| field.len() > FIELD_MAX)
    {
        return Err(ReportError::Invalid(
            "a field of a report holds at most 200 bytes",
        ));
    }
    if report
        .note
        .as_ref()
        .is_some_and(|note| note.chars().count() > NOTE_MAX)
    {
        return Err(ReportError::Invalid(
            "the note of a report holds at most 500 characters",
        ));
    }
    Ok(())
}

/// An id that sorts by when it was made: `r_`, the time in milliseconds and
/// a random end.
fn new_id(at: u64) -> Result<String, ReportError> {
    let mut end = [0_u8; 4];
    getrandom::fill(&mut end).map_err(|error| ReportError::Unavailable(error.to_string()))?;
    Ok(format!("r_{at:012x}{:08x}", u32::from_be_bytes(end)))
}

/// The key, the id and the time of the report kept under `stored`.
fn parts(stored: &str) -> Option<(&str, &str, u64)> {
    let (key, id) = stored.strip_prefix(REPORTS)?.split_once('/')?;
    let at = u64::from_str_radix(id.get(2..14)?, 16).ok()?;
    Some((key, id, at))
}

fn expired(at: u64, now: u64) -> bool {
    now.saturating_sub(at) > REPORTS_DAYS * 24 * 60 * 60 * 1000
}

/// Takes out what is older than [`REPORTS_DAYS`] and, past [`REPORTS_MAX`],
/// the oldest; and the mark of a failure with no report left.
async fn prune(store: &dyn StateStore, now: u64) -> Result<(), ProviderError> {
    let stored = store.keys(REPORTS).await?;
    let mut kept: Vec<(u64, &str, &String)> = stored
        .iter()
        .filter_map(|one| parts(one).map(|(_, id, at)| (at, id, one)))
        .collect();
    kept.sort_unstable();
    let old = kept.iter().take_while(|(at, ..)| expired(*at, now)).count();
    let drop = old.max(kept.len().saturating_sub(REPORTS_MAX));
    for (.., one) in &kept[..drop] {
        store.delete(one).await?;
    }
    let left: BTreeSet<&str> = kept[drop..]
        .iter()
        .filter_map(|(.., one)| parts(one).map(|(key, ..)| key))
        .collect();
    for mark in store.keys(SOLVED).await? {
        if mark
            .strip_prefix(SOLVED)
            .is_some_and(|key| !left.contains(key))
        {
            store.delete(&mark).await?;
        }
    }
    Ok(())
}

/// The address of a new issue of the project's repository, with the facts of
/// a failure written in English. No note goes in it: a title typed without
/// quotes cannot be recognised.
fn issue(tx: &Texts<'_>, group: &ReportGroup) -> String {
    let letters = group.code.split('-').nth(1).unwrap_or_default();
    let title = FailureKind::ALL
        .into_iter()
        .find(|kind| kind.letters() == letters)
        .map(|kind| {
            tx.i18n
                .t(Lang::En, &format!("failure.{}.title", kind.slug()))
                .replace("{service}", "A service")
        })
        .unwrap_or_default();
    let named = |all: &[String]| {
        let mut named = all[..all.len().min(NAMED_IN_AN_ISSUE)].join("; ");
        if all.len() > NAMED_IN_AN_ISSUE {
            named.push_str("; and others");
        }
        named
    };
    let mut body = format!(
        "- Code: {}\n- Application: {}\n- Place: {}\n- Versions: {}\n- Systems: {}\n- Reports: {}\n",
        group.code,
        serde_json::to_value(group.client)
            .ok()
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default(),
        group.place,
        named(&group.versions),
        named(&group.systems),
        group.count,
    );
    if !group.ended.is_empty() {
        body.push_str(&format!("- Ended by itself at: {}\n", named(&group.ended)));
    }
    format!(
        "{}/issues/new?title={}&body={}",
        env!("CARGO_PKG_REPOSITORY"),
        utf8_percent_encode(&format!("{}: {title}", group.code), NON_ALPHANUMERIC),
        utf8_percent_encode(&body, NON_ALPHANUMERIC),
    )
}

fn event(actor: &str, target: &str, outcome: AuditOutcome) -> AuditEvent {
    AuditEvent {
        at: time::rfc3339(time::now_unix()),
        actor: actor.to_string(),
        action: SOLVE_ACTION.to_string(),
        target: target.to_string(),
        outcome,
        id: String::new(),
        via: None,
        reason: None,
        operation: None,
    }
}

impl Service {
    fn report_store(&self) -> Result<&dyn StateStore, ReportError> {
        self.state_store
            .as_deref()
            .ok_or_else(|| ReportError::Unavailable("this server keeps no reports".to_string()))
    }

    /// Keeps the report of whoever signed in (`tx.asker`): cleaned again,
    /// whatever the client did, and counted with those of the same code and
    /// place. The first of a code and place tells the operators, in `tx`'s
    /// language; a solved one is open again.
    ///
    /// # Errors
    ///
    /// [`ReportError`]: nobody signed in, the report is too large or has no
    /// code or place, too many were sent, or the state could not be written.
    pub async fn report(&self, tx: &Texts<'_>, report: Report) -> Result<Received, ReportError> {
        self.report_at(tx, report, now_millis()).await
    }

    async fn report_at(
        &self,
        tx: &Texts<'_>,
        report: Report,
        now: u64,
    ) -> Result<Received, ReportError> {
        let who = tx.asker.principal().ok_or(ReportError::Forbidden)?;
        let store = self.report_store()?;
        // A window of its own: reporting does not use up a person's actions.
        match self.throttle.admit(
            &format!("report {}", who.name),
            self.action_limit,
            Instant::now(),
        ) {
            Admission::Allowed => {}
            Admission::FirstOver(retry_after) | Admission::Over(retry_after) => {
                return Err(ReportError::TooMany { retry_after })
            }
        }
        within_bounds(&report)?;
        let report = report.cleaned();
        let key = report.key();
        if !valid_key(&key) {
            return Err(ReportError::Invalid(
                "a report needs a failure's code and the name of a place",
            ));
        }
        let id = new_id(now)?;
        let value = serde_json::to_vec(&report)
            .map_err(|error| ReportError::Unavailable(error.to_string()))?;
        let first = {
            let _one_at_a_time = self.report_writes.lock().await;
            let of_key = format!("{REPORTS}{key}/");
            let first = !store
                .keys(&of_key)
                .await
                .map_err(unavailable)?
                .iter()
                .any(|one| parts(one).is_some_and(|(.., at)| !expired(at, now)));
            store
                .put(&format!("{of_key}{id}"), value)
                .await
                .map_err(unavailable)?;
            store
                .delete(&format!("{SOLVED}{key}"))
                .await
                .map_err(unavailable)?;
            prune(store, now).await.map_err(unavailable)?;
            first
        };
        if first {
            self.tell_operators_of(tx, &report).await;
        }
        Ok(Received { id, key })
    }

    /// The notice of a failure seen for the first time. The report is kept
    /// whether or not it can be told.
    async fn tell_operators_of(&self, tx: &Texts<'_>, report: &Report) {
        let Some(notifier) = self.notifier() else {
            return;
        };
        let said = |key: &str| {
            tx.t(key)
                .replace("{code}", &report.code)
                .replace("{place}", &report.place)
        };
        let notice = EventKind::Message {
            message_kind: MessageKind::Notice,
            priority: Priority::Normal,
            subject: said("reports.notice"),
            text: said("reports.notice_text"),
            source: "paapeOS".to_string(),
            delivery: 0,
            place: None,
        };
        if let Err(error) = notifier.tell_operators(notice, time::now_unix()).await {
            tracing::warn!(%error, "the operators could not be told of a new report");
        }
    }

    /// The reports grouped by code and place, the newest first, for an
    /// operator.
    ///
    /// # Errors
    ///
    /// [`ReportError`]: not an operator, or the state could not be read.
    pub async fn reports(&self, tx: &Texts<'_>) -> Result<Vec<ReportGroup>, ReportError> {
        self.reports_at(tx, now_millis()).await
    }

    async fn reports_at(&self, tx: &Texts<'_>, now: u64) -> Result<Vec<ReportGroup>, ReportError> {
        if !tx.asker.principal().is_some_and(|who| who.role.may_act()) {
            return Err(ReportError::Forbidden);
        }
        let store = self.report_store()?;
        let stored = store.keys(REPORTS).await.map_err(unavailable)?;
        let mut groups: BTreeMap<&str, Vec<(u64, &str, Report)>> = BTreeMap::new();
        for one in &stored {
            let Some((key, id, at)) = parts(one) else {
                continue;
            };
            if expired(at, now) {
                continue;
            }
            let Some(report) = store
                .get(one)
                .await
                .map_err(unavailable)?
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            else {
                continue;
            };
            groups.entry(key).or_default().push((at, id, report));
        }
        let solved: BTreeSet<String> = store
            .keys(SOLVED)
            .await
            .map_err(unavailable)?
            .into_iter()
            .collect();
        let mut listed: Vec<(u64, ReportGroup)> = groups
            .into_iter()
            .filter_map(|(key, mut reports)| {
                reports.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
                let (last, _, newest) = reports.first()?;
                let (first, ..) = reports.last()?;
                let unique = |of: fn(&Report) -> &String| {
                    reports
                        .iter()
                        .map(|(.., report)| of(report).clone())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect::<Vec<_>>()
                };
                let mut group = ReportGroup {
                    key: key.to_string(),
                    code: newest.code.clone(),
                    client: newest.client,
                    place: newest.place.clone(),
                    count: reports.len(),
                    first: time::rfc3339(first / 1000),
                    last: time::rfc3339(last / 1000),
                    versions: unique(|report| &report.version),
                    systems: unique(|report| &report.system),
                    ended: reports
                        .iter()
                        .filter_map(|(.., report)| report.ended.clone())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect(),
                    notes: reports
                        .iter()
                        .filter_map(|(.., report)| report.note.clone())
                        .take(NOTES_SHOWN)
                        .collect(),
                    solved: solved.contains(&format!("{SOLVED}{key}")),
                    issue: String::new(),
                };
                group.issue = issue(tx, &group);
                Some((*last, group))
            })
            .collect();
        listed.sort_by(|a, b| (b.0, &a.1.key).cmp(&(a.0, &b.1.key)));
        Ok(listed.into_iter().map(|(_, group)| group).collect())
    }

    /// Marks the failure `key` solved, for an operator, and audits it. A
    /// report of the same key that arrives later opens it again.
    ///
    /// # Errors
    ///
    /// [`ReportError`]: not an operator, no report has the key, too many
    /// attempts, or the audit log or the state could not be written.
    pub async fn solve_report(&self, who: &Principal, key: &str) -> Result<(), ReportError> {
        let store = self.report_store()?;
        let Some(audit) = self.audit_log.clone() else {
            return Err(ReportError::Unavailable(
                "no audit log is configured, so no action is carried out".to_string(),
            ));
        };
        let target: String = key.escape_default().take(80).collect();
        let record = |outcome: AuditOutcome| {
            let event = event(&who.name, &target, outcome);
            let audit = audit.clone();
            async move {
                audit.record(event.clone()).await.map_err(|error| {
                    ReportError::Unavailable(format!("the audit log could not be written: {error}"))
                })?;
                Ok::<_, ReportError>(event)
            }
        };
        let refused = match self
            .throttle
            .admit(&who.name, self.action_limit, Instant::now())
        {
            Admission::Allowed if !who.role.may_act() => {
                Some(("only an operator marks a report solved", ReportError::Forbidden))
            }
            Admission::Allowed => None,
            Admission::FirstOver(retry_after) => Some((
                "too many actions in a short time: further attempts are refused without being recorded",
                ReportError::TooMany { retry_after },
            )),
            Admission::Over(retry_after) => return Err(ReportError::TooMany { retry_after }),
        };
        if let Some((why, error)) = refused {
            let event = record(AuditOutcome::Refused(why.to_string())).await?;
            self.ran(&event).await;
            return Err(error);
        }
        let _one_at_a_time = self.report_writes.lock().await;
        if !valid_key(key)
            || store
                .keys(&format!("{REPORTS}{key}/"))
                .await
                .map_err(unavailable)?
                .is_empty()
        {
            return Err(ReportError::NotFound);
        }
        record(AuditOutcome::Requested).await?;
        store
            .put(
                &format!("{SOLVED}{key}"),
                time::rfc3339(time::now_unix()).into_bytes(),
            )
            .await
            .map_err(unavailable)?;
        let event = record(AuditOutcome::Succeeded).await?;
        self.ran(&event).await;
        Ok(())
    }
}
