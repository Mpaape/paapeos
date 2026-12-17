//! Video jobs (ADR 29): presets the operator declared, applied to a source,
//! run as tasks of the pool.

use super::StudioError;
use crate::Service;
use paapeos_core::api::pool::TaskSubmitted;
use paapeos_core::model::Principal;
use paapeos_core::studio::videos::{job_request, VideoRequest, TASK_KIND};
use paapeos_core::studio::{PresetInfo, VideosView};

impl Service {
    /// The presets and the newest video jobs, with how far the running ones
    /// got and what the finished ones left.
    pub async fn videos(&self) -> VideosView {
        let settings = &self.studio.videos;
        VideosView {
            configured: settings.configured(),
            pool: self.pool.is_some(),
            presets: settings
                .presets
                .iter()
                .map(|preset| PresetInfo {
                    id: preset.id.clone(),
                    name: preset.name.clone(),
                    kind: preset.kind,
                })
                .collect(),
            jobs: self.pool_jobs(TASK_KIND, true).await,
        }
    }

    /// An operator applies a preset to a source: a task of the pool, under
    /// `[studio.videos] profile`, submitted and audited by the pool.
    ///
    /// # Errors
    ///
    /// A [`StudioError`]: `not_configured` without an image, a profile or
    /// the pool; `invalid` for a value the preset does not take; the pool's
    /// refusals (`forbidden` for a caller who is not an operator or a task
    /// the profile does not allow).
    pub async fn submit_video(
        &self,
        actor: &Principal,
        request: &VideoRequest,
    ) -> Result<TaskSubmitted, StudioError> {
        let settings = &self.studio.videos;
        if !settings.configured() {
            return Err(StudioError::new(
                super::StudioErrorKind::NotConfigured,
                "video jobs are not configured: set [studio.videos] image, profile and a preset",
            ));
        }
        let task = job_request(settings, request)
            .map_err(|why| StudioError::new(super::StudioErrorKind::Invalid, why))?;
        self.submit_job(actor, task).await
    }
}
