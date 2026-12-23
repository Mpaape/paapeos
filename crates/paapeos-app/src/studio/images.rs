//! Generating images (ADR 29): every reader sees the generators, their
//! workflows and jobs; an operator runs a workflow, audited and throttled
//! like every action. paapeOS adds no content filter.

use super::{StudioError, StudioErrorKind};
use crate::access::Decision;
use crate::{section, Admission, Service};
use paapeos_core::model::{time, AuditEvent, AuditOutcome, Principal};
use paapeos_core::ports::ProviderError;
use paapeos_core::service::Capability;
use paapeos_core::studio::images::{
    GenerateRequest, Generated, GeneratorEntry, GeneratorView, Image, ImageJob, ImagesView, JobTag,
    Workflow, WorkflowInfo, HISTORY,
};
use std::time::Instant;

/// What the audit log records for a job asked for.
pub const GENERATE_ACTION: &str = "studio.images.generate";

impl Service {
    /// The generator a workflow runs on: the one its service names, or the
    /// only one.
    fn generator_for(&self, workflow: &Workflow) -> Option<&GeneratorEntry> {
        let generators = &self.providers.images;
        match &workflow.declaration.service {
            Some(service) => generators.iter().find(|entry| &entry.service == service),
            None if generators.len() == 1 => generators.first(),
            None => None,
        }
    }

    /// The generator the workflow `id` runs on, by its service's id.
    pub(crate) fn workflow_service(&self, id: &str) -> Option<&str> {
        let workflow = self
            .studio
            .workflows
            .iter()
            .find(|workflow| workflow.declaration.id == id)?;
        Some(&self.generator_for(workflow)?.service)
    }

    fn generator(&self, service: &str) -> Result<&GeneratorEntry, StudioError> {
        self.providers
            .images
            .iter()
            .find(|entry| entry.service == service)
            .ok_or_else(|| StudioError::new(StudioErrorKind::NotFound, "no such image generator"))
    }

    /// The workflows, and every generator with its models and jobs.
    pub async fn images(&self) -> ImagesView {
        let workflows = self
            .studio
            .workflows
            .iter()
            .filter_map(|workflow| {
                Some(WorkflowInfo {
                    id: workflow.declaration.id.clone(),
                    name: workflow.declaration.name.clone(),
                    service: self.generator_for(workflow)?.service.clone(),
                    takes: workflow.declaration.slots.names(),
                })
            })
            .collect();
        let reads = self.providers.images.iter().map(|entry| async move {
            let (models, jobs) = tokio::join!(
                section(Some(entry.generator.models()), self.limit),
                section(Some(entry.generator.jobs(HISTORY)), self.limit),
            );
            GeneratorView {
                service: entry.service.clone(),
                name: entry.name.clone(),
                models,
                jobs,
            }
        });
        ImagesView {
            workflows,
            generators: futures::future::join_all(reads).await,
        }
    }

    /// One job of generator `service`.
    ///
    /// # Errors
    ///
    /// [`StudioErrorKind::NotFound`], or [`StudioErrorKind::Failed`] when
    /// the generator cannot be asked.
    pub async fn image_job(&self, service: &str, id: &str) -> Result<ImageJob, StudioError> {
        let entry = self.generator(service)?;
        self.ask(entry.generator.job(id)).await
    }

    /// Image `index` of job `id` of generator `service`, as the job's own
    /// result names it.
    ///
    /// # Errors
    ///
    /// As [`Service::image_job`].
    pub async fn image_result(
        &self,
        service: &str,
        id: &str,
        index: u32,
    ) -> Result<Image, StudioError> {
        let entry = self.generator(service)?;
        self.ask(entry.generator.image(id, index)).await
    }

    async fn ask<T>(
        &self,
        call: impl std::future::Future<Output = Result<T, ProviderError>>,
    ) -> Result<T, StudioError> {
        match tokio::time::timeout(self.limit, call).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(ProviderError::NotFound(_))) => Err(StudioError::new(
                StudioErrorKind::NotFound,
                "no such job or image",
            )),
            Ok(Err(error)) => Err(StudioError::new(StudioErrorKind::Failed, error.to_string())),
            Err(_) => Err(StudioError::new(
                StudioErrorKind::Failed,
                "the generator did not answer in time",
            )),
        }
    }

    /// Runs a workflow with `request`'s parameters, for an operator or whom
    /// a rule grants its generator's actions (ADR 49). Recorded as
    /// [`GENERATE_ACTION`] with the workflow and the job, never the prompt:
    /// requested before the generator is asked, then the outcome; a refusal
    /// as one event.
    ///
    /// # Errors
    ///
    /// A [`StudioError`]: `forbidden` for a caller who may not,
    /// `not_found` for an unknown workflow, `invalid` for a parameter that
    /// breaks a rule, `too_many` over the action limit, `failed` when the
    /// generator refused or could not be asked, `not_audited` when nothing
    /// could be recorded (then nothing was done).
    pub async fn generate_image(
        &self,
        actor: &Principal,
        request: &GenerateRequest,
    ) -> Result<Generated, StudioError> {
        let workflow = self
            .studio
            .workflows
            .iter()
            .find(|workflow| workflow.declaration.id == request.workflow);
        let target = format!(
            "workflow {}",
            workflow.map_or_else(|| "(unknown)".to_string(), |w| w.declaration.id.clone())
        );
        let record = |outcome| self.studio_record(actor, GENERATE_ACTION, &target, outcome);
        match self
            .throttle
            .admit(&actor.name, self.action_limit, Instant::now())
        {
            Admission::Allowed => {}
            Admission::FirstOver(_) => {
                record(AuditOutcome::Refused("over the action limit".into())).await?;
                return Err(StudioError::new(
                    StudioErrorKind::TooMany,
                    "too many actions; wait a minute",
                ));
            }
            Admission::Over(_) => {
                return Err(StudioError::new(
                    StudioErrorKind::TooMany,
                    "too many actions; wait a minute",
                ))
            }
        }
        let refuse = |kind, why: String| async move {
            record(AuditOutcome::Refused(why.clone())).await?;
            Err(StudioError::new(kind, why))
        };
        let generator = workflow.and_then(|workflow| self.generator_for(workflow));
        let decision = self.may_act_on(
            actor,
            generator.map_or("", |entry| &entry.service),
            Some(Capability::Images),
        );
        if decision == Decision::ByRole {
            return refuse(
                StudioErrorKind::Forbidden,
                "only an operator may generate images".into(),
            )
            .await;
        }
        let Some(workflow) = workflow else {
            return refuse(StudioErrorKind::NotFound, "no such workflow".into()).await;
        };
        let Some(entry) = generator else {
            return refuse(
                StudioErrorKind::NotConfigured,
                "the workflow's generator is not configured".into(),
            )
            .await;
        };
        if decision != Decision::Allowed {
            return refuse(
                StudioErrorKind::Forbidden,
                "you are granted to see this generator, not to use it".into(),
            )
            .await;
        }
        let models = if request.model.is_some() {
            match self.ask(entry.generator.models()).await {
                Ok(models) => models,
                Err(error) => return refuse(error.kind, error.message).await,
            }
        } else {
            Vec::new()
        };
        let document = match workflow.fill(request, &models) {
            Ok(document) => document,
            Err(why) => return refuse(StudioErrorKind::Invalid, why).await,
        };
        record(AuditOutcome::Requested).await?;
        let tag = JobTag {
            by: actor.name.clone(),
            workflow: workflow.declaration.id.clone(),
        };
        match self.ask(entry.generator.submit(document, &tag)).await {
            Ok(job) => {
                let done = format!("{target}: job {job}");
                self.studio_record(actor, GENERATE_ACTION, &done, AuditOutcome::Succeeded)
                    .await?;
                Ok(Generated {
                    service: entry.service.clone(),
                    job,
                })
            }
            Err(error) => {
                record(AuditOutcome::Failed(error.message.clone())).await?;
                Err(error)
            }
        }
    }

    /// Records one event of the Studio's actions.
    pub(crate) async fn studio_record(
        &self,
        actor: &Principal,
        action: &str,
        target: &str,
        outcome: AuditOutcome,
    ) -> Result<(), StudioError> {
        let Some(audit) = &self.audit_log else {
            return Err(StudioError::new(
                StudioErrorKind::NotAudited,
                "no audit log is configured, so no action is carried out",
            ));
        };
        let event = AuditEvent {
            at: time::rfc3339(time::now_unix()),
            actor: actor.name.clone(),
            action: action.to_string(),
            target: target
                .chars()
                .filter(|c| !c.is_control())
                .take(300)
                .collect(),
            outcome,
            id: String::new(),
            via: None,
            reason: None,
            operation: None,
        };
        audit.record(event.clone()).await.map_err(|error| {
            StudioError::new(
                StudioErrorKind::NotAudited,
                format!("the action could not be recorded, so nothing more was done: {error}"),
            )
        })?;
        self.ran(&event).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
