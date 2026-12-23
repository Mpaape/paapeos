//! The three actions of the Security module (ADR 33, ADR 55), turned into its use
//! cases.

use super::catalog::{CERTIFICATES_RENEW, EXPOSURE_APPLY, EXPOSURE_DECLARE};
use super::{done, json_of, read, Ran, Refused};
use crate::security::ExposureError;
use crate::Service;
use paapeos_core::api::actions::{DryRun, ErrorBody, ErrorKind, OperationState};
use paapeos_core::exposure::enforce::{ApplyOutcome, ApplyRequest};
use paapeos_core::exposure::reach::{DeclareRequest, Reach};
use paapeos_core::model::{time, Principal};
use serde::Deserialize;
use serde_json::{json, Map, Value};

/// The arguments of `exposure_declare`: an end in days, as a form sends it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declare {
    service: String,
    reach: Reach,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    days: Option<Value>,
    #[serde(default)]
    until: Option<u64>,
    #[serde(default)]
    confirm: Option<Value>,
}

/// The arguments of `certificates_renew`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Renew {
    service: String,
}

/// `true`, `"true"`, `"on"` or `1`, as JSON and forms send it.
fn yes(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.as_str(), "true" | "on" | "1"),
        Some(Value::Number(n)) => n.as_u64() == Some(1),
        _ => false,
    }
}

fn days(value: Option<&Value>) -> Result<Option<u64>, ErrorBody> {
    let bad = || ErrorBody::new(ErrorKind::Invalid, "days is a number from 1 to 365").needs("days");
    let n = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => return Ok(None),
        Some(Value::String(s)) => s.trim().parse::<u64>().map_err(|_| bad())?,
        Some(Value::Number(n)) => n.as_u64().ok_or_else(bad)?,
        Some(_) => return Err(bad()),
    };
    if (1..=365).contains(&n) {
        Ok(Some(n))
    } else {
        Err(bad())
    }
}

/// The envelope of a refusal of the Security use cases.
pub(crate) fn exposure_error(error: ExposureError, service: &Service) -> ErrorBody {
    match error {
        ExposureError::Action(error) => service.not_carried_out(error),
        ExposureError::Refused {
            reason,
            field,
            forbidden: true,
        } => ErrorBody::new(ErrorKind::Forbidden, reason).needs(field),
        ExposureError::Refused {
            reason,
            field: "apply",
            ..
        } => ErrorBody::new(ErrorKind::Disabled, reason).needs("[exposure] apply"),
        ExposureError::Refused { reason, field, .. } => {
            ErrorBody::new(ErrorKind::Invalid, reason).needs(field)
        }
        ExposureError::Store(message) => ErrorBody::new(ErrorKind::Unavailable, message),
    }
}

impl Service {
    pub(super) async fn run_exposure(
        &self,
        actor: &Principal,
        id: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Ran, Refused> {
        match id {
            EXPOSURE_DECLARE => {
                let declare: Declare = read(arguments)?;
                let until = match days(declare.days.as_ref())? {
                    Some(days) => Some(time::now_unix() + days * 86_400),
                    None => declare.until,
                };
                let request = DeclareRequest {
                    service: declare.service,
                    reach: declare.reach,
                    reason: declare.reason,
                    until,
                    confirm: yes(declare.confirm.as_ref()),
                };
                let declared = self
                    .declare_reach(actor, &request)
                    .await
                    .map_err(|error| exposure_error(error, self))?;
                Ok(done(json_of(&declared)))
            }
            EXPOSURE_APPLY => {
                let request = apply_request(arguments)?;
                let answer = self
                    .apply_reach(actor, &request)
                    .await
                    .map_err(|error| exposure_error(error, self))?;
                let result = Some(json_of(&answer));
                match &answer.outcome {
                    ApplyOutcome::Applied | ApplyOutcome::Nothing | ApplyOutcome::Planned => {
                        Ok(Ran {
                            state: OperationState::Succeeded,
                            detail: None,
                            result,
                        })
                    }
                    ApplyOutcome::Refused { refusal } => Err(Refused {
                        body: ErrorBody::new(ErrorKind::Invalid, refusal.slug()).needs("service"),
                        result,
                    }),
                    ApplyOutcome::Undone { check, .. } => Ok(Ran {
                        state: OperationState::Failed,
                        detail: Some(format!(
                            "{check} stopped answering, so the change was undone"
                        )),
                        result,
                    }),
                    ApplyOutcome::Failed { detail } => Ok(Ran {
                        state: OperationState::Failed,
                        detail: Some(detail.clone()),
                        result,
                    }),
                    _ => Ok(Ran {
                        state: OperationState::Uncertain,
                        detail: None,
                        result,
                    }),
                }
            }
            CERTIFICATES_RENEW => {
                let renew: Renew = read(arguments)?;
                self.ask_renewal(actor, &renew.service)
                    .await
                    .map_err(|error| exposure_error(error, self))?;
                Ok(Ran {
                    state: OperationState::Succeeded,
                    detail: Some("renewal queued".to_string()),
                    result: Some(json!({ "queued": true })),
                })
            }
            _ => Err(ErrorBody::new(ErrorKind::UnknownAction, id.to_string()).into()),
        }
    }

    /// The change `exposure_apply` would write, writing nothing.
    pub(super) async fn exposure_dry_run(
        &self,
        actor: &Principal,
        arguments: &Map<String, Value>,
    ) -> Result<DryRun, ErrorBody> {
        let mut request = apply_request(arguments)?;
        request.confirm = false;
        let answer = self
            .apply_reach(actor, &request)
            .await
            .map_err(|error| exposure_error(error, self))?;
        let (would_run, reason) = match &answer.outcome {
            ApplyOutcome::Planned => (
                true,
                format!(
                    "it would write {} object(s){}",
                    answer.plan.changes.len(),
                    if answer.plan.until_reload {
                        "; the change is lost when the proxy loads its own configuration file again"
                    } else {
                        ""
                    }
                ),
            ),
            ApplyOutcome::Nothing => (false, "nothing would change".to_string()),
            ApplyOutcome::Refused { refusal } => (false, refusal.slug().to_string()),
            _ => (false, String::new()),
        };
        Ok(DryRun {
            action: EXPOSURE_APPLY.to_string(),
            dry_run: true,
            would_run,
            reason,
            plan: Some(json_of(&answer)),
        })
    }
}

fn apply_request(arguments: &Map<String, Value>) -> Result<ApplyRequest, ErrorBody> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Apply {
        service: String,
        #[serde(default)]
        reach: Option<Reach>,
        #[serde(default)]
        confirm: Option<Value>,
    }
    let apply: Apply = read(arguments)?;
    Ok(ApplyRequest {
        service: apply.service,
        reach: apply.reach,
        confirm: yes(apply.confirm.as_ref()),
    })
}
