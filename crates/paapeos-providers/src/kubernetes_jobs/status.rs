//! What the cluster says about an attempt: the state of its `Job` and pods
//! as the server's [`RunnerState`], and how far its deadline is pushed.
//!
//! An outcome is only reported once it is certain. While any pod of the
//! attempt is not finished (running, waiting, or being stopped on a node
//! that may not answer), the attempt is still running: the server then
//! decides with the lease, as for a machine it lost. A failure is reported
//! as a failure only when the node reported how the container ended; a pod
//! that never reached a node never ran.

use super::manifest::{CONTAINER, TIMEOUT};
use super::text::rfc3339_seconds;
use paapeos_core::pool::{Outcome, RefusalKind};
use paapeos_core::ports::RunnerState;
use serde_json::Value;

fn text<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

/// Whether a pod ended: it will not run again.
pub(crate) fn pod_ended(pod: &Value) -> bool {
    matches!(text(pod, "/status/phase"), Some("Succeeded" | "Failed"))
}

/// The condition of `job` of `kind` that is true, if any.
fn condition<'a>(job: &'a Value, kind: &str) -> Option<&'a Value> {
    job.pointer("/status/conditions")
        .and_then(Value::as_array)?
        .iter()
        .find(|condition| {
            condition.get("type").and_then(Value::as_str) == Some(kind)
                && condition.get("status").and_then(Value::as_str) == Some("True")
        })
}

/// How the task's container ended, as its node reported it.
fn terminated(pod: &Value) -> Option<&Value> {
    pod.pointer("/status/containerStatuses")
        .and_then(Value::as_array)?
        .iter()
        .find(|status| status.get("name").and_then(Value::as_str) == Some(CONTAINER))?
        .pointer("/state/terminated")
}

fn exit_code(terminated: &Value) -> Option<i32> {
    terminated
        .get("exitCode")
        .and_then(Value::as_i64)
        .and_then(|code| i32::try_from(code).ok())
}

/// The task's own time limit, from the Job's annotation.
pub(crate) fn timeout(job: &Value) -> Option<u64> {
    text(
        job,
        &format!("/metadata/annotations/{}", TIMEOUT.replace('/', "~1")),
    )?
    .parse()
    .ok()
}

/// The state of an attempt whose `Job` is `job` (when it still exists) and
/// whose pods are `pods`.
pub(crate) fn state(job: Option<&Value>, pods: &[&Value]) -> RunnerState {
    let live: Vec<&&Value> = pods.iter().filter(|pod| !pod_ended(pod)).collect();
    if !live.is_empty() {
        let running = live
            .iter()
            .any(|pod| text(pod, "/status/phase") == Some("Running"));
        return if running {
            RunnerState::Running
        } else {
            RunnerState::Pending
        };
    }
    let mut ended: Vec<&Value> = pods.to_vec();
    ended.sort_by_key(|pod| text(pod, "/metadata/creationTimestamp").and_then(rfc3339_seconds));
    let last = ended.last().copied();
    let Some(job) = job else {
        // Its Job is gone but a pod is left: the pod says how it ended.
        return match last {
            Some(pod) => RunnerState::Finished(from_pod(pod)),
            None => RunnerState::Pending,
        };
    };
    if condition(job, "Complete").is_some() {
        let exit_code = last.and_then(terminated).and_then(exit_code);
        return RunnerState::Finished(Outcome::Succeeded {
            exit_code: Some(exit_code.unwrap_or(0)),
        });
    }
    if let Some(failed) = condition(job, "Failed") {
        return RunnerState::Finished(failure(job, failed, last));
    }
    if job.pointer("/spec/suspend").and_then(Value::as_bool) == Some(true) || pods.is_empty() {
        return RunnerState::Pending;
    }
    // Every pod ended and the Job does not say so yet: it is about to.
    RunnerState::Running
}

/// How a pod whose Job is gone ended.
fn from_pod(pod: &Value) -> Outcome {
    match (text(pod, "/status/phase"), terminated(pod)) {
        (Some("Succeeded"), ended) => Outcome::Succeeded {
            exit_code: Some(ended.and_then(exit_code).unwrap_or(0)),
        },
        (_, Some(ended)) => Outcome::Failed {
            exit_code: exit_code(ended),
            reason: ended_reason(ended),
        },
        _ => unknown(pod, "its pod ended before it reported how"),
    }
}

/// Why a container ended, in words.
fn ended_reason(terminated: &Value) -> String {
    let code = exit_code(terminated);
    match (terminated.get("reason").and_then(Value::as_str), code) {
        (Some("OOMKilled"), _) => "killed: out of memory".to_string(),
        (Some(reason), Some(code)) if reason != "Error" && reason != "Completed" => {
            format!("exited with code {code} ({reason})")
        }
        (_, Some(code)) => format!("exited with code {code}"),
        (Some(reason), None) => format!("stopped: {reason}"),
        (None, None) => "stopped".to_string(),
    }
}

/// The outcome of a pod that ended without its node saying how its
/// container did: it never ran if it never reached a node or the node
/// refused it; otherwise it is not known.
fn unknown(pod: &Value, what: &str) -> Outcome {
    let node = text(pod, "/spec/nodeName").unwrap_or_default();
    let reason = text(pod, "/status/reason").unwrap_or_default();
    let refused_by_node = reason.starts_with("OutOf")
        || matches!(
            reason,
            "NodeAffinity"
                | "NodeSelectorMismatch"
                | "UnexpectedAdmissionError"
                | "InvalidNodeInfo"
        );
    if node.is_empty() {
        Outcome::Refused {
            kind: RefusalKind::RunnerUnavailable,
            reason: "the cluster never placed it on its node".to_string(),
        }
    } else if refused_by_node {
        Outcome::Refused {
            kind: RefusalKind::RunnerUnavailable,
            reason: format!("its node refused it: {reason}"),
        }
    } else {
        Outcome::Fenced {
            reason: what.to_string(),
        }
    }
}

/// How a failed Job ended.
fn failure(job: &Value, failed: &Value, pod: Option<&Value>) -> Outcome {
    let reason = failed.get("reason").and_then(Value::as_str).unwrap_or("");
    if reason == "DeadlineExceeded" {
        let deadline = job
            .pointer("/spec/activeDeadlineSeconds")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        return match timeout(job) {
            Some(limit) if deadline >= limit => Outcome::Failed {
                exit_code: None,
                reason: format!("ran out of time ({limit} s)"),
            },
            _ => Outcome::Fenced {
                reason: "its lease ran out: the server stopped renewing it".to_string(),
            },
        };
    }
    match pod {
        Some(pod) => match terminated(pod) {
            Some(ended) => Outcome::Failed {
                exit_code: exit_code(ended),
                reason: ended_reason(ended),
            },
            None if text(pod, "/status/reason") == Some("Evicted") => Outcome::Failed {
                exit_code: None,
                reason: format!(
                    "evicted by its node: {}",
                    text(pod, "/status/message").unwrap_or("no reason given")
                ),
            },
            None => unknown(pod, "its pod was stopped before it reported an outcome"),
        },
        None => Outcome::Refused {
            kind: RefusalKind::RunnerUnavailable,
            reason: format!(
                "its Job failed before it had a pod: {}",
                failed
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or(reason)
            ),
        },
    }
}

/// The deadline to give `job` at `now` (the cluster's clock, seconds since
/// 1970) so it may run one more lease, never past the task's time limit;
/// `None` when it does not need one: it is not running yet (suspended, so
/// its clock has not started), it is being deleted, or it still has more
/// than half a lease.
pub(crate) fn extended_deadline(job: &Value, now: u64, lease_seconds: u64) -> Option<u64> {
    if job.pointer("/spec/suspend").and_then(Value::as_bool) == Some(true)
        || job.pointer("/metadata/deletionTimestamp").is_some()
        || condition(job, "Complete").is_some()
        || condition(job, "Failed").is_some()
    {
        return None;
    }
    let started = text(job, "/status/startTime").and_then(rfc3339_seconds)?;
    let current = job
        .pointer("/spec/activeDeadlineSeconds")
        .and_then(Value::as_u64)?;
    let limit = timeout(job)?;
    let elapsed = now.saturating_sub(started);
    let wanted = (elapsed + lease_seconds).min(limit);
    let left = current.saturating_sub(elapsed);
    (wanted > current && left < lease_seconds.div_ceil(2).max(1)).then_some(wanted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn job(conditions: Value) -> Value {
        json!({
            "metadata": { "annotations": { "paapeos/timeout-seconds": "600" } },
            "spec": { "suspend": false, "activeDeadlineSeconds": 45 },
            "status": { "startTime": "2027-01-01T00:00:00Z", "conditions": conditions },
        })
    }

    fn pod(phase: &str, terminated: Option<Value>) -> Value {
        let mut pod = json!({
            "metadata": { "creationTimestamp": "2027-01-01T00:00:00Z" },
            "spec": { "nodeName": "node-a" },
            "status": { "phase": phase, "containerStatuses": [{ "name": "task", "state": {} }] },
        });
        if let Some(ended) = terminated {
            pod["status"]["containerStatuses"][0]["state"]["terminated"] = ended;
        }
        pod
    }

    fn failed(reason: &str) -> Value {
        json!([{ "type": "Failed", "status": "True", "reason": reason, "message": "it failed" }])
    }

    #[test]
    fn a_job_is_pending_until_its_pod_runs() {
        let suspended = json!({ "spec": { "suspend": true } });
        assert_eq!(state(Some(&suspended), &[]), RunnerState::Pending);
        assert_eq!(state(Some(&job(json!([]))), &[]), RunnerState::Pending);
        let waiting = pod("Pending", None);
        assert_eq!(
            state(Some(&job(json!([]))), &[&waiting]),
            RunnerState::Pending
        );
        let running = pod("Running", None);
        assert_eq!(
            state(Some(&job(json!([]))), &[&running]),
            RunnerState::Running
        );
    }

    #[test]
    fn an_outcome_is_reported_only_once_every_pod_ended() {
        let done = json!([{ "type": "Complete", "status": "True" }]);
        let stopping = pod("Running", None);
        assert_eq!(
            state(Some(&job(done.clone())), &[&stopping]),
            RunnerState::Running,
            "a pod still on its node may still run"
        );
        let ended = pod(
            "Succeeded",
            Some(json!({ "exitCode": 0, "reason": "Completed" })),
        );
        assert_eq!(
            state(Some(&job(done)), &[&ended]),
            RunnerState::Finished(Outcome::Succeeded { exit_code: Some(0) })
        );
    }

    #[test]
    fn failures_say_how_the_container_ended() {
        let crashed = pod("Failed", Some(json!({ "exitCode": 3, "reason": "Error" })));
        assert_eq!(
            state(Some(&job(failed("BackoffLimitExceeded"))), &[&crashed]),
            RunnerState::Finished(Outcome::Failed {
                exit_code: Some(3),
                reason: "exited with code 3".into()
            })
        );
        let oom = pod(
            "Failed",
            Some(json!({ "exitCode": 137, "reason": "OOMKilled" })),
        );
        assert_eq!(
            state(Some(&job(failed("BackoffLimitExceeded"))), &[&oom]),
            RunnerState::Finished(Outcome::Failed {
                exit_code: Some(137),
                reason: "killed: out of memory".into()
            })
        );
        let mut evicted = pod("Failed", None);
        evicted["status"]["reason"] = json!("Evicted");
        evicted["status"]["message"] = json!("low on ephemeral storage");
        assert!(matches!(
            state(Some(&job(failed("BackoffLimitExceeded"))), &[&evicted]),
            RunnerState::Finished(Outcome::Failed {
                exit_code: None,
                ..
            })
        ));
    }

    #[test]
    fn a_deadline_is_the_tasks_time_limit_or_the_lease() {
        let mut timed_out = job(failed("DeadlineExceeded"));
        timed_out["spec"]["activeDeadlineSeconds"] = json!(600);
        let ended = pod("Failed", None);
        assert_eq!(
            state(Some(&timed_out), &[&ended]),
            RunnerState::Finished(Outcome::Failed {
                exit_code: None,
                reason: "ran out of time (600 s)".into()
            })
        );
        let fenced = job(failed("DeadlineExceeded"));
        assert!(matches!(
            state(Some(&fenced), &[&ended]),
            RunnerState::Finished(Outcome::Fenced { .. })
        ));
    }

    #[test]
    fn what_is_not_known_is_never_called_a_failure() {
        let mut lost = pod("Failed", None);
        lost["status"]["reason"] = json!("NodeLost");
        assert!(matches!(
            state(Some(&job(failed("BackoffLimitExceeded"))), &[&lost]),
            RunnerState::Finished(Outcome::Fenced { .. })
        ));
        let mut rejected = pod("Failed", None);
        rejected["status"]["reason"] = json!("OutOfcpu");
        assert!(matches!(
            state(Some(&job(failed("BackoffLimitExceeded"))), &[&rejected]),
            RunnerState::Finished(Outcome::Refused { .. })
        ));
        let mut unplaced = pod("Failed", None);
        unplaced["spec"] = json!({});
        assert!(matches!(
            state(Some(&job(failed("BackoffLimitExceeded"))), &[&unplaced]),
            RunnerState::Finished(Outcome::Refused { .. })
        ));
        assert!(matches!(
            state(Some(&job(failed("BackoffLimitExceeded"))), &[]),
            RunnerState::Finished(Outcome::Refused { .. })
        ));
    }

    #[test]
    fn a_pod_whose_job_is_gone_says_how_it_ended() {
        let ended = pod("Succeeded", Some(json!({ "exitCode": 0 })));
        assert_eq!(
            state(None, &[&ended]),
            RunnerState::Finished(Outcome::Succeeded { exit_code: Some(0) })
        );
        let running = pod("Running", None);
        assert_eq!(state(None, &[&running]), RunnerState::Running);
    }

    #[test]
    fn the_deadline_moves_one_lease_ahead_and_never_past_the_time_limit() {
        let start = 1_798_761_600;
        let running = job(json!([]));
        assert_eq!(
            extended_deadline(&running, start + 10, 45),
            None,
            "plenty left"
        );
        assert_eq!(extended_deadline(&running, start + 30, 45), Some(75));
        assert_eq!(extended_deadline(&running, start + 590, 45), Some(600));
        let mut capped = running.clone();
        capped["spec"]["activeDeadlineSeconds"] = json!(600);
        assert_eq!(extended_deadline(&capped, start + 599, 45), None);
        let mut suspended = running.clone();
        suspended["spec"]["suspend"] = json!(true);
        assert_eq!(extended_deadline(&suspended, start + 30, 45), None);
        let mut deleting = running.clone();
        deleting["metadata"]["deletionTimestamp"] = json!("2027-01-01T00:00:20Z");
        assert_eq!(extended_deadline(&deleting, start + 30, 45), None);
        assert_eq!(
            extended_deadline(&job(failed("DeadlineExceeded")), start + 30, 45),
            None
        );
    }
}
