//! Running a workflow: only an operator, only typed parameters, audited
//! without the prompt.

use super::*;
use crate::studio::Studio;
use paapeos_core::model::Role;
use paapeos_core::ports::{AuditLog, ProviderResult, Providers};
use paapeos_core::studio::images::{ImageGenerator, JobState, Slots, WorkflowDeclaration};
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Generator {
    submitted: Mutex<Vec<(Value, JobTag)>>,
}

#[paapeos_core::async_trait]
impl ImageGenerator for Generator {
    async fn models(&self) -> ProviderResult<Vec<String>> {
        Ok(vec!["sdxl.safetensors".into()])
    }
    async fn submit(&self, document: Value, tag: &JobTag) -> ProviderResult<String> {
        self.submitted.lock().unwrap().push((document, tag.clone()));
        Ok("job-1".into())
    }
    async fn jobs(&self, _limit: usize) -> ProviderResult<Vec<ImageJob>> {
        Ok(vec![ImageJob {
            id: "job-1".into(),
            state: JobState::Running,
            position: None,
            tag: None,
            started_ms: None,
            finished_ms: None,
            images: 0,
            error: None,
        }])
    }
    async fn job(&self, id: &str) -> ProviderResult<ImageJob> {
        let mut jobs = self.jobs(1).await?;
        jobs.retain(|job| job.id == id);
        jobs.pop()
            .ok_or_else(|| ProviderError::NotFound("comfyui: no such job".into()))
    }
    async fn image(&self, _id: &str, _index: u32) -> ProviderResult<Image> {
        Err(ProviderError::NotFound("no".into()))
    }
}

fn lab() -> (Service, Arc<Generator>, Arc<MemoryStore>) {
    let generator = Arc::new(Generator::default());
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        images: vec![GeneratorEntry {
            service: "comfy".into(),
            name: "ComfyUI".into(),
            generator: generator.clone(),
        }],
        ..Providers::default()
    };
    let workflow = Workflow::load(
        WorkflowDeclaration {
            id: "portrait".into(),
            name: "Portrait".into(),
            service: None,
            file: "/w.json".into(),
            slots: Slots {
                prompt: "/6/inputs/text".into(),
                model: Some("/4/inputs/ckpt_name".into()),
                ..Slots::default()
            },
        },
        &json!({ "4": { "inputs": { "ckpt_name": "a" } }, "6": { "inputs": { "text": "" } } })
            .to_string(),
    )
    .unwrap();
    let service = Service::new(providers, Vec::new(), Duration::from_secs(2))
        .with_audit(store.clone())
        .with_studio(Studio {
            workflows: vec![workflow],
            ..Studio::default()
        });
    (service, generator, store)
}

fn who(role: Role) -> Principal {
    Principal {
        name: "alice".into(),
        role,
    }
}

fn request(prompt: &str) -> GenerateRequest {
    GenerateRequest {
        workflow: "portrait".into(),
        prompt: prompt.into(),
        ..GenerateRequest::default()
    }
}

#[tokio::test]
async fn an_operator_runs_a_workflow_and_the_prompt_stays_out_of_the_audit() {
    let (service, generator, store) = lab();
    let mut asked = request("a secret birthday cake");
    asked.model = Some("sdxl.safetensors".into());
    let generated = service
        .generate_image(&who(Role::Operator), &asked)
        .await
        .unwrap();
    assert_eq!(generated.job, "job-1");
    let (document, tag) = generator.submitted.lock().unwrap()[0].clone();
    assert_eq!(document["6"]["inputs"]["text"], "a secret birthday cake");
    assert_eq!(document["4"]["inputs"]["ckpt_name"], "sdxl.safetensors");
    assert_eq!(tag.by, "alice");
    let events = store.recent(10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|e| e.action == GENERATE_ACTION));
    assert!(events.iter().all(|e| !e.target.contains("secret")));
    assert!(events[0].target.contains("job job-1"));
    let view = service.images().await;
    assert_eq!(view.workflows[0].service, "comfy");
    assert_eq!(view.workflows[0].takes, vec!["prompt", "model"]);
}

#[tokio::test]
async fn a_viewer_a_bad_parameter_and_an_unknown_workflow_are_refused_and_recorded() {
    let (service, generator, store) = lab();
    let error = service
        .generate_image(&who(Role::Viewer), &request("x"))
        .await
        .unwrap_err();
    assert_eq!(error.kind, StudioErrorKind::Forbidden);
    let error = service
        .generate_image(&who(Role::Operator), &request(""))
        .await
        .unwrap_err();
    assert_eq!(error.kind, StudioErrorKind::Invalid);
    let mut other = request("x");
    other.model = Some("../../evil".into());
    let error = service
        .generate_image(&who(Role::Operator), &other)
        .await
        .unwrap_err();
    assert_eq!(error.kind, StudioErrorKind::Invalid);
    other = request("x");
    other.workflow = "nope".into();
    let error = service
        .generate_image(&who(Role::Operator), &other)
        .await
        .unwrap_err();
    assert_eq!(error.kind, StudioErrorKind::NotFound);
    assert!(generator.submitted.lock().unwrap().is_empty());
    let events = store.recent(10).await.unwrap();
    assert_eq!(events.len(), 4);
    assert!(events
        .iter()
        .all(|e| matches!(e.outcome, AuditOutcome::Refused(_))));
}

#[tokio::test]
async fn without_an_audit_log_nothing_is_generated() {
    let (service, generator, _) = lab();
    let service = Service {
        audit_log: None,
        ..service
    };
    let error = service
        .generate_image(&who(Role::Operator), &request("x"))
        .await
        .unwrap_err();
    assert_eq!(error.kind, StudioErrorKind::NotAudited);
    assert!(generator.submitted.lock().unwrap().is_empty());
    assert_eq!(
        service.image_job("comfy", "nope").await.unwrap_err().kind,
        StudioErrorKind::NotFound
    );
    assert_eq!(
        service.image_job("other", "job-1").await.unwrap_err().kind,
        StudioErrorKind::NotFound
    );
}

#[tokio::test]
async fn the_catalog_runs_a_workflow_in_an_operation_that_never_holds_the_prompt() {
    use crate::actions::{catalog, Called};
    use paapeos_core::api::actions::{CallRequest, ErrorKind, OperationState};
    let (service, _, store) = lab();
    let offered = service.catalog().await;
    assert!(offered.iter().any(|spec| spec.id == catalog::STUDIO_IMAGE));
    assert!(
        !offered.iter().any(|spec| spec.id == catalog::STUDIO_BUILD),
        "a part that is not configured offers nothing"
    );
    let call = |role| {
        let service = &service;
        async move {
            let arguments = json!({ "workflow": "portrait", "prompt": "a secret birthday cake" });
            let request = CallRequest {
                arguments: arguments.as_object().unwrap().clone(),
                ..CallRequest::default()
            };
            service
                .call(
                    &paapeos_core::people::Asker::person(who(role)),
                    catalog::STUDIO_IMAGE,
                    request,
                    Some("cake-1"),
                    "en",
                )
                .await
        }
    };
    let refused = call(Role::Viewer).await.unwrap_err();
    assert_eq!(refused.body.kind, ErrorKind::Forbidden);
    let Called::Ran(answer) = call(Role::Operator).await.unwrap() else {
        panic!("it ran");
    };
    assert_eq!(answer.operation.state, OperationState::Succeeded);
    assert_eq!(answer.operation.result.as_ref().unwrap()["job"], "job-1");
    assert!(!serde_json::to_string(&answer.operation)
        .unwrap()
        .contains("secret birthday"));
    let events = store.recent(10).await.unwrap();
    assert!(events.iter().all(|event| event.operation.is_some()));
    assert!(!serde_json::to_string(&events)
        .unwrap()
        .contains("secret birthday"));
    // The same key again asks the generator nothing.
    let Called::Ran(again) = call(Role::Operator).await.unwrap() else {
        panic!("it was answered");
    };
    assert!(again.replayed);
}
