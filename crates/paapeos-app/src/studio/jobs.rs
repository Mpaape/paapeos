//! The Studio's jobs that run on the machine pool (ADR 29): video jobs and
//! builds. They are submitted through the pool's own use case, so the pool's
//! permissions, profiles, audit and scheduler apply unchanged.

use super::{StudioError, StudioErrorKind};
use crate::pool::{Pool, PoolError, LOGS_PAGE_MAX};
use crate::Service;
use paapeos_core::api::pool::{PoolRefusalKind, TaskSubmitted};
use paapeos_core::model::Principal;
use paapeos_core::pool::{TaskRequest, TaskSpec, TaskState};
use paapeos_core::studio::videos::{last_progress, Progress};
use paapeos_core::studio::PoolJob;
use paapeos_core::Section;
use std::sync::Arc;

/// How many of the newest tasks are looked through for a part's jobs.
const LOOKED_AT: usize = 200;
/// How many jobs a part lists.
pub const JOBS_LISTED: usize = 20;

/// A refusal of the pool as one of the Studio.
pub(crate) fn from_pool(error: PoolError) -> StudioError {
    match error {
        PoolError::Refused(refusal) => {
            let kind = match refusal.kind {
                PoolRefusalKind::Policy => StudioErrorKind::Forbidden,
                PoolRefusalKind::NotFound => StudioErrorKind::NotFound,
                PoolRefusalKind::Disabled => StudioErrorKind::NotConfigured,
                PoolRefusalKind::Invalid => StudioErrorKind::Invalid,
                _ => StudioErrorKind::Failed,
            };
            StudioError::new(kind, refusal.message)
        }
        PoolError::Unavailable(message) => StudioError::new(StudioErrorKind::Failed, message),
    }
}

/// How long a cut lasts, from the arguments the Studio built (`-ss` and
/// `-to` before the input).
fn cut_length(spec: &TaskSpec) -> Option<u64> {
    let TaskSpec::Container(container) = spec else {
        return None;
    };
    let value = |flag: &str| {
        let at = container.args.iter().position(|arg| arg == flag)?;
        let text = container.args.get(at + 1)?;
        let (whole, part) = text.split_once('.')?;
        Some(whole.parse::<u64>().ok()? * 1000 + part.parse::<u64>().ok()?)
    };
    Some(value("-to")?.saturating_sub(value("-ss")?))
}

impl Service {
    /// The pool, or why a part that needs it cannot run.
    pub(crate) fn studio_pool(&self) -> Result<&Arc<Pool>, StudioError> {
        self.pool.as_ref().ok_or_else(|| {
            StudioError::new(
                StudioErrorKind::NotConfigured,
                "the machine pool is off: it needs [pool] enabled = true",
            )
        })
    }

    /// The newest tasks of `kind`, with their progress (when `progress`)
    /// and artifacts.
    pub(crate) async fn pool_jobs(&self, kind: &str, progress: bool) -> Section<Vec<PoolJob>> {
        let Some(pool) = &self.pool else {
            return Section::NotConfigured;
        };
        let list = match pool.tasks(false, None, LOOKED_AT).await {
            Ok(list) => list,
            Err(error) => {
                return Section::Failed(paapeos_core::section::Failure::new(
                    paapeos_core::section::FailureKind::Unreachable,
                    error.to_string(),
                ))
            }
        };
        let mut jobs = Vec::new();
        for summary in list
            .tasks
            .into_iter()
            .filter(|task| task.kind == kind)
            .take(JOBS_LISTED)
        {
            let mut job = PoolJob {
                task: summary.id,
                name: summary.name,
                state: summary.state,
                submitted_by: summary.submitted_by,
                submitted_at: summary.submitted_at,
                reason: summary.reason,
                waiting: summary.waiting,
                progress: None,
                artifacts: Vec::new(),
            };
            if progress && job.state == TaskState::Running {
                if let Ok(logs) = pool.task_logs(job.task, None, LOGS_PAGE_MAX).await {
                    let output: String = logs
                        .chunks
                        .iter()
                        .map(|chunk| chunk.chunk.text.as_str())
                        .collect();
                    if let Some(done_ms) = last_progress(&output) {
                        let total_ms = match pool.task(job.task).await {
                            Ok(detail) => cut_length(&detail.task.spec),
                            Err(_) => None,
                        };
                        job.progress = Some(Progress { done_ms, total_ms });
                    }
                }
            }
            if job.state.is_final() {
                job.artifacts = pool.artifacts(job.task).await.unwrap_or_default();
            }
            jobs.push(job);
        }
        Section::Ready(jobs)
    }

    /// Submits `request` to the pool for `actor`: the pool checks the role
    /// and the profile and audits it, as for any task.
    pub(crate) async fn submit_job(
        &self,
        actor: &Principal,
        request: TaskRequest,
    ) -> Result<TaskSubmitted, StudioError> {
        self.studio_pool()?
            .submit(actor, request)
            .await
            .map_err(from_pool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paapeos_core::pool::ContainerSpec;

    #[test]
    fn a_cut_says_how_long_it_is() {
        let mut container = ContainerSpec::new("ffmpeg");
        container.args = ["-ss", "61.500", "-to", "90.000", "-i", "/work/in/a"]
            .map(String::from)
            .to_vec();
        assert_eq!(cut_length(&TaskSpec::Container(container)), Some(28_500));
        assert_eq!(
            cut_length(&TaskSpec::Container(ContainerSpec::new("x"))),
            None
        );
    }
}
