//! Game projects (ADR 29): every reader sees the projects and their
//! builds; an operator starts a build, a task of the pool.

use super::{StudioError, StudioErrorKind};
use crate::Service;
use paapeos_core::api::pool::TaskSubmitted;
use paapeos_core::model::Principal;
use paapeos_core::studio::games::{
    build_request, task_name, BuildRequest, GamesView, ProjectView, TASK_KIND,
};
use paapeos_core::Section;

impl Service {
    /// The projects, each with its newest builds: who started them, how
    /// they stand and what they left.
    pub async fn games(&self) -> GamesView {
        let settings = &self.studio.games;
        let jobs = self.pool_jobs(TASK_KIND, false).await;
        let (builds, all) = match jobs {
            Section::Ready(jobs) => (Section::Ready(()), jobs),
            Section::NotConfigured => (Section::NotConfigured, Vec::new()),
            Section::Failed(failure) => (Section::Failed(failure), Vec::new()),
        };
        let projects = settings
            .projects
            .iter()
            .map(|project| ProjectView {
                id: project.id.clone(),
                name: project.name.clone(),
                engine: settings
                    .engines
                    .iter()
                    .find(|engine| engine.id == project.engine)
                    .map_or_else(|| project.engine.clone(), |engine| engine.name.clone()),
                repository: project.repository.clone(),
                exports: project
                    .exports
                    .iter()
                    .map(|export| export.preset.clone())
                    .collect(),
                builds: all
                    .iter()
                    .filter(|job| job.name == task_name(&project.id))
                    .cloned()
                    .collect(),
            })
            .collect();
        GamesView {
            configured: settings.configured(),
            pool: self.pool.is_some(),
            projects,
            builds,
        }
    }

    /// An operator builds `project` at a commit with one of its exports: a
    /// task of the pool under `[studio.games] profile`, submitted, checked
    /// and audited by the pool.
    ///
    /// # Errors
    ///
    /// A [`StudioError`]: `not_configured`, `not_found` for an unknown
    /// project, `invalid` for an export it does not list or a commit that
    /// is not a full id, and the pool's refusals.
    pub async fn build_game(
        &self,
        actor: &Principal,
        project: &str,
        request: &BuildRequest,
    ) -> Result<TaskSubmitted, StudioError> {
        let settings = &self.studio.games;
        if !settings.configured() {
            return Err(StudioError::new(
                StudioErrorKind::NotConfigured,
                "builds are not configured: set [studio.games] profile, an engine and a project",
            ));
        }
        if !settings.projects.iter().any(|known| known.id == project) {
            return Err(StudioError::new(
                StudioErrorKind::NotFound,
                "no such project",
            ));
        }
        let task = build_request(settings, project, request)
            .map_err(|why| StudioError::new(StudioErrorKind::Invalid, why))?;
        self.submit_job(actor, task).await
    }
}
