//! The catalog and its execution path, without network.

use super::*;
use crate::Service;
use async_trait::async_trait;
use paapeos_core::api::actions::{CallRequest, ErrorKind, OperationState};
use paapeos_core::config::Actions;
use paapeos_core::model::{App, ClusterNode, Role, Workload, WorkloadVerb};
use paapeos_core::people::Asker;
use paapeos_core::ports::{
    AuditLog, ClusterProvider, ProviderResult, Providers, Sourced, WorkloadControl,
};
use paapeos_core::presentation::ui::Command;
use paapeos_store::MemoryStore;
use std::sync::Mutex;

/// A cluster whose workload `web/site` goes through `steps` of
/// `(ready, desired)` and how far it rolled out, one per look, staying at
/// the last.
struct Rolling {
    steps: Mutex<Vec<(u64, u64, Option<paapeos_core::workload::Rollout>)>>,
}

impl Rolling {
    fn new(steps: &[(u64, u64)]) -> Arc<Rolling> {
        Arc::new(Rolling {
            steps: Mutex::new(steps.iter().map(|&(r, d)| (r, d, None)).collect()),
        })
    }

    /// Steps that also say how many replicas are updated and whether the
    /// new generation was observed.
    fn with_rollout(steps: &[(u64, u64, u64, bool)]) -> Arc<Rolling> {
        Arc::new(Rolling {
            steps: Mutex::new(
                steps
                    .iter()
                    .map(|&(ready, desired, updated, observed)| {
                        (
                            ready,
                            desired,
                            Some(paapeos_core::workload::Rollout { updated, observed }),
                        )
                    })
                    .collect(),
            ),
        })
    }
}

#[async_trait]
impl ClusterProvider for Rolling {
    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
        Ok(Vec::new())
    }
    async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
        let mut steps = self.steps.lock().unwrap();
        let (ready, desired, rollout) = steps[0];
        if steps.len() > 1 {
            steps.remove(0);
        }
        Ok(vec![Workload {
            source: "cluster".to_string(),
            scope: "web".into(),
            name: "site".into(),
            kind: WorkloadKind::Service,
            ready,
            desired,
            verbs: vec![
                WorkloadVerb::Restart,
                WorkloadVerb::Diagnose,
                WorkloadVerb::Logs,
            ],
            rollout,
        }])
    }
    async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
        Ok(Vec::new())
    }
}

#[derive(Default)]
struct Counting(Mutex<u32>);

#[async_trait]
impl WorkloadControl for Counting {
    async fn restart(&self, _kind: WorkloadKind, _workload: &WorkloadRef) -> ProviderResult<()> {
        *self.0.lock().unwrap() += 1;
        Ok(())
    }
}

struct Lab {
    service: Service,
    control: Arc<Counting>,
    store: Arc<MemoryStore>,
}

impl Lab {
    async fn audit(&self) -> Vec<AuditEvent> {
        self.store.recent(1000).await.unwrap()
    }
    fn restarts(&self) -> u32 {
        *self.control.0.lock().unwrap()
    }
}

fn lab(cluster: Option<Arc<Rolling>>, deadline_ms: u64) -> Lab {
    let control = Arc::new(Counting::default());
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        cluster: cluster
            .map(|c| Sourced::new("cluster", c as Arc<dyn ClusterProvider>))
            .into_iter()
            .collect(),
        control: vec![Sourced::new("cluster", control.clone())],
        ..Providers::default()
    };
    let service = Service::new(providers, Vec::new(), Duration::from_millis(500))
        .with_actions(Actions {
            restart_namespaces: vec!["web".into()],
            ..Actions::default()
        })
        .with_audit(crate::audit::stamped(store.clone()))
        .with_follow(Follow {
            interval: Duration::from_millis(10),
            deadline: Duration::from_millis(deadline_ms),
        });
    Lab {
        service,
        control,
        store,
    }
}

fn person(name: &str, role: Role) -> Principal {
    Principal {
        name: name.into(),
        role,
    }
}

fn restart_args() -> CallRequest {
    CallRequest {
        arguments: json!({ "namespace": "web", "kind": "Deployment", "name": "site" })
            .as_object()
            .cloned()
            .unwrap(),
        dry_run: false,
    }
}

async fn settled(service: &Service, caller: &Principal, id: &OperationId) -> Operation {
    for _ in 0..500 {
        let operation = service.operation(caller, &id.0).unwrap();
        if operation.state.is_final() {
            return operation;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the operation never ended");
}

fn ran(called: Called) -> CallAnswer {
    match called {
        Called::Ran(answer) => answer,
        Called::DryRun(dry) => panic!("a dry run: {dry:?}"),
    }
}

#[test]
fn every_command_of_a_screen_is_an_action_of_the_catalog() {
    use paapeos_core::pool::{MachineId, TaskId};
    let specs = native();
    let commands = [
        Command::restart(
            WorkloadKind::Service,
            &WorkloadRef::new("cluster", "web", "site"),
        ),
        Command::CreateEnrolment,
        Command::SubmitTask,
        Command::CancelTask { task: TaskId(1) },
        Command::RetryTask { task: TaskId(1) },
        Command::DrainMachine {
            machine: MachineId(1),
            drain: true,
        },
        Command::Network {
            act: paapeos_core::network::NetworkAction::ResumeFiltering {
                source: "dns".into(),
            },
        },
        Command::NetworkForm {
            source: "dns".into(),
            form: paapeos_core::network::action::NetworkForm::AddRecord,
        },
        Command::call(RESTART, json!({})),
    ];
    for command in commands {
        let id = command
            .action_id()
            .unwrap_or_else(|| panic!("{command:?} names no action"));
        assert!(
            specs.iter().any(|spec| spec.id == id),
            "{command:?} runs {id}, which has no spec"
        );
    }
    assert_eq!(Command::Unknown.action_id(), None);
}

#[test]
fn a_button_is_a_danger_exactly_when_the_catalog_says_the_action_is() {
    for spec in native() {
        let Command::Call { danger, .. } = Command::call(spec.id.clone(), json!({})) else {
            panic!("a call");
        };
        assert_eq!(danger, spec.destructive, "{}", spec.id);
    }
}

#[test]
fn native_ids_are_unique_and_every_parameter_has_a_known_type() {
    let specs = native();
    let mut ids: Vec<&str> = specs.iter().map(|spec| spec.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), specs.len());
    for spec in &specs {
        assert!(
            !spec.description.is_empty(),
            "{} has no description",
            spec.id
        );
        for param in &spec.params {
            assert_ne!(param.kind, ParamKind::Unknown, "{}.{}", spec.id, param.name);
            if param.kind == ParamKind::Object {
                assert!(param.schema.is_some(), "{}.{}", spec.id, param.name);
            }
        }
    }
}

#[tokio::test]
async fn a_restart_runs_until_every_replica_is_ready_and_its_events_carry_the_operation() {
    let lab = lab(Some(Rolling::new(&[(1, 2), (1, 2), (2, 2)])), 5_000);
    let ops = person("ops", Role::Operator);
    let answer = ran(lab
        .service
        .call(
            &Asker::person(ops.clone()),
            RESTART,
            restart_args(),
            None,
            "en",
        )
        .await
        .unwrap());
    assert_eq!(answer.operation.state, OperationState::Running);
    assert!(!answer.replayed);
    // Running while a replica is being replaced; done once both are ready.
    let done = settled(&lab.service, &ops, &answer.operation.id).await;
    assert_eq!(done.state, OperationState::Succeeded, "{done:?}");
    assert!(done.detail.unwrap().contains("ready"));
    let audit = lab.audit().await;
    let id = Some(answer.operation.id.0.clone());
    let ours: Vec<&AuditEvent> = audit.iter().filter(|e| e.operation == id).collect();
    assert!(ours.iter().any(|e| e.outcome == AuditOutcome::Requested));
    assert!(ours
        .iter()
        .any(|e| e.action == crate::RESTART_READY_ACTION && e.outcome == AuditOutcome::Succeeded));
    // Someone else cannot read it.
    assert!(lab
        .service
        .operation(&person("other", Role::Operator), &answer.operation.id.0)
        .is_none());
}

#[tokio::test]
async fn old_replicas_still_ready_are_not_the_end_of_a_restart() {
    // Right after the cluster accepted it, every old replica is still ready,
    // none is updated and the new generation is not seen: not finished.
    let stuck = lab(Some(Rolling::with_rollout(&[(2, 2, 0, false)])), 60);
    let ops = person("ops", Role::Operator);
    let answer = ran(stuck
        .service
        .call(
            &Asker::person(ops.clone()),
            RESTART,
            restart_args(),
            None,
            "en",
        )
        .await
        .unwrap());
    let done = settled(&stuck.service, &ops, &answer.operation.id).await;
    assert_eq!(done.state, OperationState::Failed, "{done:?}");
    // Updated one by one, then every replica updated and seen: finished.
    let rolling = lab(
        Some(Rolling::with_rollout(&[
            (2, 2, 0, false),
            (2, 2, 1, true),
            (1, 2, 2, true),
            (2, 2, 2, true),
        ])),
        5_000,
    );
    let answer = ran(rolling
        .service
        .call(
            &Asker::person(ops.clone()),
            RESTART,
            restart_args(),
            None,
            "en",
        )
        .await
        .unwrap());
    let done = settled(&rolling.service, &ops, &answer.operation.id).await;
    assert_eq!(done.state, OperationState::Succeeded, "{done:?}");
}

#[tokio::test]
async fn a_restart_not_ready_in_time_fails_and_one_nobody_can_see_is_uncertain() {
    let lab_slow = lab(Some(Rolling::new(&[(1, 2)])), 50);
    let ops = person("ops", Role::Operator);
    let answer = ran(lab_slow
        .service
        .call(
            &Asker::person(ops.clone()),
            RESTART,
            restart_args(),
            None,
            "en",
        )
        .await
        .unwrap());
    let done = settled(&lab_slow.service, &ops, &answer.operation.id).await;
    assert_eq!(done.state, OperationState::Failed);
    assert!(done.detail.unwrap().contains("1 of 2"));

    let blind = lab(None, 50);
    let answer = ran(blind
        .service
        .call(
            &Asker::person(ops.clone()),
            RESTART,
            restart_args(),
            None,
            "en",
        )
        .await
        .unwrap());
    let done = settled(&blind.service, &ops, &answer.operation.id).await;
    assert_eq!(done.state, OperationState::Uncertain);
    assert_eq!(blind.restarts(), 1);
}

/// What a rule grants on one source of workloads is that source's: whom it
/// names acts there whatever their role, or does not whatever their role.
#[tokio::test]
async fn a_rule_says_who_restarts_the_workloads_of_a_source() {
    let (web, edge) = (Arc::new(Counting::default()), Arc::new(Counting::default()));
    let store = Arc::new(MemoryStore::default());
    let providers = Providers {
        cluster: ["cluster", "edge"]
            .map(|id| Sourced::new(id, Rolling::new(&[(1, 1)]) as Arc<dyn ClusterProvider>))
            .into(),
        control: vec![
            Sourced::new("cluster", web.clone()),
            Sourced::new("edge", edge.clone()),
        ],
        ..Providers::default()
    };
    let scopes = ["cluster", "edge"].map(|id| (id.to_string(), vec!["web".to_string()]));
    let rules = "[services.cluster.people]\n\
         ana = \"operate\"\nbo = \"read\"\nop = \"read\"\ncy = \"none\"\n\
         eva = { may = \"operate\", only = [\"media\"] }\n";
    let house = Arc::new(
        Service::new(providers, Vec::new(), Duration::from_millis(500))
            .with_actions(Actions {
                allowed_scopes: scopes.into(),
                ..Actions::default()
            })
            .with_audit(store.clone())
            .with_access(toml::from_str(rules).unwrap()),
    );
    let operator = Some("role operator");
    for (name, role, source, needs) in [
        ("ana", Role::Member, "cluster", None),
        ("ana", Role::Viewer, "cluster", None),
        ("ana", Role::Member, "edge", operator),
        ("ana", Role::Viewer, "edge", operator),
        ("ana", Role::Member, "never", operator),
        ("bo", Role::Member, "cluster", Some("[access]")),
        // Its media is not the workload behind it.
        ("eva", Role::Member, "cluster", operator),
        ("op", Role::Operator, "cluster", Some("[access]")),
        ("op", Role::Operator, "edge", None),
        // Hidden: the answer of one that was never there.
        ("cy", Role::Member, "cluster", operator),
        (
            "cy",
            Role::Operator,
            "cluster",
            Some("[actions.allowed_scopes]"),
        ),
        (
            "cy",
            Role::Operator,
            "never",
            Some("[actions.allowed_scopes]"),
        ),
    ] {
        let who = person(name, role);
        let asker = Asker::person(who.clone());
        let subject = paapeos_core::access::Subject::person(&who);
        let view = house.viewed(&house.visible_to(&subject));
        let what = format!("{name} {role:?} {source}");
        assert_eq!(
            view.may_restart(Some(&who), source, "web"),
            needs.is_none(),
            "the button of {what}"
        );
        for dry_run in [true, false] {
            let before = (*web.0.lock().unwrap(), *edge.0.lock().unwrap());
            let mut request = restart_args();
            request.arguments.insert("source".into(), json!(source));
            request.dry_run = dry_run;
            let called = view.call(&asker, RESTART, request, None, "en").await;
            let after = (*web.0.lock().unwrap(), *edge.0.lock().unwrap());
            match called {
                Ok(_) => assert_eq!(needs, None, "{what}"),
                Err(error) => {
                    assert!(needs.is_some(), "{what}: {error:?}");
                    assert_eq!(error.body.needs.as_deref(), needs, "{what}");
                }
            }
            let ran = u32::from(needs.is_none() && !dry_run);
            let expected = match source {
                "cluster" => (before.0 + ran, before.1),
                _ => (before.0, before.1 + ran),
            };
            assert_eq!(after, expected, "{what}, tried: {dry_run}");
        }
        if needs.is_some() {
            let last = store.recent(1).await.unwrap().remove(0);
            assert_eq!(last.actor, name);
            assert!(matches!(last.outcome, AuditOutcome::Refused(_)), "{last:?}");
        }
    }
}

#[tokio::test]
async fn the_same_idempotency_key_restarts_once() {
    let lab = lab(Some(Rolling::new(&[(1, 1)])), 5_000);
    let ops = person("ops", Role::Operator);
    let first = ran(lab
        .service
        .call(
            &Asker::person(ops.clone()),
            RESTART,
            restart_args(),
            Some("restart-site-1"),
            "en",
        )
        .await
        .unwrap());
    let again = ran(lab
        .service
        .call(
            &Asker::person(ops.clone()),
            RESTART,
            restart_args(),
            Some("restart-site-1"),
            "en",
        )
        .await
        .unwrap());
    assert!(again.replayed);
    assert_eq!(again.operation.id, first.operation.id);
    assert_eq!(lab.restarts(), 1);
    // The same key for other arguments is refused, and runs nothing.
    let mut other = restart_args();
    other.arguments.insert("name".into(), json!("blog"));
    let error = lab
        .service
        .call(
            &Asker::person(ops.clone()),
            RESTART,
            other,
            Some("restart-site-1"),
            "en",
        )
        .await
        .unwrap_err();
    assert_eq!(error.body.kind, ErrorKind::IdempotencyConflict);
    assert_eq!(lab.restarts(), 1);
}

#[tokio::test]
async fn concurrent_calls_with_one_key_restart_once() {
    let lab = Arc::new(lab(Some(Rolling::new(&[(1, 1)])), 5_000));
    let ops = person("ops", Role::Operator);
    let calls = (0..8).map(|_| {
        let lab = lab.clone();
        let ops = ops.clone();
        async move {
            lab.service
                .call(
                    &Asker::person(ops.clone()),
                    RESTART,
                    restart_args(),
                    Some("same"),
                    "en",
                )
                .await
        }
    });
    let answers = futures::future::join_all(calls).await;
    assert!(answers.iter().all(Result::is_ok));
    assert_eq!(lab.restarts(), 1);
}

#[tokio::test]
async fn a_refusal_is_audited_with_its_operation_and_frees_the_key() {
    let lab = lab(Some(Rolling::new(&[(1, 1)])), 5_000);
    let viewer = person("watcher", Role::Viewer);
    let error = lab
        .service
        .call(
            &Asker::person(viewer.clone()),
            RESTART,
            restart_args(),
            Some("k1"),
            "en",
        )
        .await
        .unwrap_err();
    assert_eq!(error.body.kind, ErrorKind::Forbidden);
    assert_eq!(error.body.needs.as_deref(), Some("role operator"));
    let operation = error.operation.unwrap();
    assert_eq!(operation.state, OperationState::Refused);
    let audit = lab.audit().await;
    assert!(audit
        .iter()
        .any(|e| e.operation.as_deref() == Some(&operation.id.0)
            && matches!(e.outcome, AuditOutcome::Refused(_))));
    assert_eq!(lab.restarts(), 0);
    // A namespace the owner did not allow names the setting.
    let ops = person("ops", Role::Operator);
    let mut elsewhere = restart_args();
    elsewhere.arguments.insert("namespace".into(), json!("db"));
    let error = lab
        .service
        .call(&Asker::person(ops.clone()), RESTART, elsewhere, None, "en")
        .await
        .unwrap_err();
    assert_eq!(
        error.body.needs.as_deref(),
        Some("[actions.allowed_scopes]")
    );
}

#[tokio::test]
async fn the_throttle_still_holds_through_the_catalog() {
    let lab = lab(Some(Rolling::new(&[(1, 1)])), 5_000);
    let ops = person("ops", Role::Operator);
    let mut last = None;
    for _ in 0..12 {
        last = Some(
            lab.service
                .call(
                    &Asker::person(ops.clone()),
                    RESTART,
                    restart_args(),
                    None,
                    "en",
                )
                .await,
        );
    }
    let error = last.unwrap().unwrap_err();
    assert_eq!(error.body.kind, ErrorKind::TooMany);
    assert!(error.body.retry_after.is_some());
    assert_eq!(lab.restarts(), crate::ActionLimit::default().burst);
}

#[tokio::test]
async fn a_dry_run_changes_and_records_nothing() {
    let lab = lab(Some(Rolling::new(&[(1, 2)])), 5_000);
    let ops = person("ops", Role::Operator);
    let mut request = restart_args();
    request.dry_run = true;
    let Called::DryRun(dry) = lab
        .service
        .call(
            &Asker::person(ops.clone()),
            RESTART,
            request.clone(),
            None,
            "en",
        )
        .await
        .unwrap()
    else {
        panic!("not a dry run")
    };
    assert!(dry.dry_run && dry.would_run);
    assert_eq!(dry.plan.unwrap()["ready"], 1);
    assert_eq!(lab.restarts(), 0);
    assert!(lab.audit().await.is_empty());
    // A viewer is refused a dry run too.
    let error = lab
        .service
        .call(
            &Asker::person(person("v", Role::Viewer)),
            RESTART,
            request,
            None,
            "en",
        )
        .await
        .unwrap_err();
    assert_eq!(error.body.kind, ErrorKind::Forbidden);
}

#[tokio::test]
async fn unknown_actions_bad_arguments_and_dry_runs_that_cannot_be_are_refused() {
    let lab = lab(None, 50);
    let ops = person("ops", Role::Operator);
    let error = lab
        .service
        .call(
            &Asker::person(ops.clone()),
            "format_disk",
            CallRequest::default(),
            None,
            "en",
        )
        .await
        .unwrap_err();
    assert_eq!(error.body.kind, ErrorKind::UnknownAction);
    let mut missing = restart_args();
    missing.arguments.remove("name");
    let error = lab
        .service
        .call(&Asker::person(ops.clone()), RESTART, missing, None, "en")
        .await
        .unwrap_err();
    assert_eq!(error.body.kind, ErrorKind::Invalid);
    assert_eq!(error.body.needs.as_deref(), Some("name"));
    let mut wrong = restart_args();
    wrong.arguments.insert("kind".into(), json!("CronJob"));
    let error = lab
        .service
        .call(&Asker::person(ops.clone()), RESTART, wrong, None, "en")
        .await
        .unwrap_err();
    assert_eq!(error.body.needs.as_deref(), Some("kind"));
    let error = lab
        .service
        .call(
            &Asker::person(ops.clone()),
            RESTART,
            restart_args(),
            Some("with space"),
            "en",
        )
        .await
        .unwrap_err();
    assert_eq!(error.body.needs.as_deref(), Some("Idempotency-Key"));
    assert_eq!(lab.restarts(), 0);
    // The pool is off: its actions are not listed, and say what turns it on.
    assert!(!lab
        .service
        .catalog()
        .await
        .iter()
        .any(|s| s.id == POOL_SUBMIT));
    let cancel = CallRequest {
        arguments: json!({ "task": 1 }).as_object().cloned().unwrap(),
        dry_run: false,
    };
    let error = lab
        .service
        .call(&Asker::person(ops.clone()), POOL_CANCEL, cancel, None, "en")
        .await
        .unwrap_err();
    assert_eq!(error.body.kind, ErrorKind::Disabled);
    assert_eq!(error.body.needs.as_deref(), Some("[pool] enabled"));
    assert!(lab.service.catalog().await.iter().any(|s| s.id == RESTART));
}

#[tokio::test]
async fn the_end_of_a_restart_is_audited_as_the_request_that_asked_for_it() {
    use crate::audit::{within, AuditContext};
    use paapeos_core::model::AuditVia;
    let lab = lab(Some(Rolling::new(&[(1, 2), (2, 2)])), 5_000);
    let ops = person("ops", Role::Operator);
    let Called::Ran(answer) = within(
        AuditContext::new(AuditVia::Cli, Some("new certificate")),
        lab.service.call(
            &Asker::person(ops.clone()),
            RESTART,
            restart_args(),
            None,
            "en",
        ),
    )
    .await
    .unwrap() else {
        panic!("a dry run")
    };
    settled(&lab.service, &ops, &answer.operation.id).await;
    let events = lab.audit().await;
    let end = events
        .iter()
        .find(|event| event.action == crate::RESTART_READY_ACTION)
        .expect("the end is audited");
    assert_eq!(end.via, Some(AuditVia::Cli));
    assert_eq!(end.reason.as_deref(), Some("new certificate"));
}

/// Asking for a title and for a subtitle.
mod media_asks {
    use super::*;
    use paapeos_core::access::Subject;
    use paapeos_core::media_requests::{Availability, Kind};
    use paapeos_core::media_subtitles::{Asked, Subtitled, Work};
    use paapeos_core::model::{Requests, Subtitles};
    use paapeos_core::ports::{ProviderError, RequestProvider, SubtitleProvider};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Semaphore;

    /// A request manager that takes what it is asked, and counts.
    #[derive(Default)]
    struct Manager(AtomicUsize);

    #[async_trait]
    impl RequestProvider for Manager {
        fn name(&self) -> String {
            "Requests".into()
        }
        fn request_id(&self) -> Option<&str> {
            Some("asks")
        }
        async fn requests(&self) -> ProviderResult<Requests> {
            Err(ProviderError::Unsupported("none".into()))
        }
        async fn request_title(&self, _: Kind, _: u64) -> ProviderResult<Availability> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Availability::Requested)
        }
        async fn title_name(&self, _: Kind, _: u64) -> ProviderResult<String> {
            Ok("A Film".into())
        }
    }

    /// A subtitle manager whose search ends when the test lets it.
    struct Finder {
        gate: Semaphore,
        end: Asked,
    }

    #[async_trait]
    impl SubtitleProvider for Finder {
        fn name(&self) -> String {
            "Subtitles".into()
        }
        async fn subtitles(&self) -> ProviderResult<Subtitles> {
            Err(ProviderError::Unsupported("none".into()))
        }
        fn subtitle_id(&self) -> Option<&str> {
            Some("subs")
        }
        async fn subtitles_of(&self, _: &Work) -> ProviderResult<Subtitled> {
            Ok(Subtitled::default())
        }
        async fn ask_subtitle(&self, _: &Work, _: &str) -> ProviderResult<Asked> {
            self.gate.acquire().await.unwrap().forget();
            Ok(self.end)
        }
    }

    fn house(
        end: Asked,
        audited: bool,
    ) -> (Arc<Service>, Arc<Manager>, Arc<Finder>, Arc<MemoryStore>) {
        let manager = Arc::new(Manager::default());
        let finder = Arc::new(Finder {
            gate: Semaphore::new(0),
            end,
        });
        let store = Arc::new(MemoryStore::default());
        let providers = Providers {
            requests: vec![Sourced::new(
                "asks",
                manager.clone() as Arc<dyn RequestProvider>,
            )],
            subtitles: vec![Sourced::new(
                "subs",
                finder.clone() as Arc<dyn SubtitleProvider>,
            )],
            ..Providers::default()
        };
        let mut service = Service::new(providers, Vec::new(), Duration::from_millis(500))
            .with_follow(Follow {
                interval: Duration::from_millis(5),
                deadline: Duration::from_secs(5),
            })
            .with_access(
                toml::from_str(
                    "[services.asks]\npeople = { sam = \"operate\", kim = \"read\" }\n\
                     [services.subs]\npeople = { sam = \"operate\", kim = \"read\" }\n",
                )
                .unwrap(),
            );
        if audited {
            service = service.with_audit(crate::audit::stamped(store.clone()));
        }
        (Arc::new(service), manager, finder, store)
    }

    fn view(service: &Arc<Service>, name: &str) -> (Arc<Service>, Asker) {
        let who = person(name, Role::Member);
        let view = service.viewed(&service.visible_to(&Subject::person(&who)));
        (Arc::new(view), Asker::person(who))
    }

    fn arguments(value: serde_json::Value) -> CallRequest {
        CallRequest {
            arguments: value.as_object().cloned().unwrap(),
            dry_run: false,
        }
    }

    fn film() -> serde_json::Value {
        json!({ "source": "asks", "kind": "movie", "id": 603, "confirm": true })
    }

    fn subtitle() -> serde_json::Value {
        json!({ "source": "subs", "kind": "film", "imdb": "tt0133093", "language": "es", "confirm": true })
    }

    async fn audit(store: &MemoryStore) -> Vec<AuditEvent> {
        let mut events = store.recent(100).await.unwrap();
        events.reverse();
        events
    }

    #[tokio::test]
    async fn a_member_with_the_grant_asks_and_is_told_in_their_language() {
        let (service, manager, _, store) = house(Asked::Found, true);
        let (view, sam) = view(&service, "sam");
        for (lang, sentence) in [
            ("en", "Asked for A Film."),
            ("pt-BR", "Pedido feito: A Film."),
        ] {
            let call = view.call(&sam, MEDIA_REQUEST, arguments(film()), None, lang);
            let answer = ran(call.await.unwrap());
            assert_eq!(answer.operation.state, OperationState::Succeeded);
            assert_eq!(answer.operation.detail.as_deref(), Some(sentence));
            assert_eq!(
                answer.operation.result,
                Some(json!({ "id": 603, "state": "requested" }))
            );
        }
        assert_eq!(manager.0.load(Ordering::SeqCst), 2);
        // The use case's audit, once per call, and none of the catalog's.
        let events = audit(&store).await;
        let told: Vec<_> = events
            .iter()
            .map(|event| (event.action.as_str(), event.outcome.slug()))
            .collect();
        assert_eq!(
            told,
            [
                ("media.request", "requested"),
                ("media.request", "succeeded"),
                ("media.request", "requested"),
                ("media.request", "succeeded"),
            ]
        );
        assert!(events.iter().all(|event| event.operation.is_some()));
    }

    #[tokio::test]
    async fn without_the_grant_or_the_confirmation_nothing_is_asked_and_one_refusal_is_audited() {
        for (name, request, kind, needs) in [
            ("kim", film(), ErrorKind::Forbidden, "[access]"),
            ("lee", film(), ErrorKind::Forbidden, "role operator"),
            (
                "sam",
                json!({ "source": "asks", "kind": "movie", "id": 603 }),
                ErrorKind::Invalid,
                "confirm",
            ),
            (
                "sam",
                json!({ "source": "asks", "kind": "tv", "id": 1, "confirm": true }),
                ErrorKind::Invalid,
                "all_seasons",
            ),
        ] {
            let (service, manager, _, store) = house(Asked::Found, true);
            let (view, asker) = view(&service, name);
            let call = view.call(&asker, MEDIA_REQUEST, arguments(request), None, "en");
            let error = call.await.unwrap_err();
            assert_eq!(error.body.kind, kind);
            assert_eq!(error.body.needs.as_deref(), Some(needs));
            assert_eq!(error.operation.unwrap().state, OperationState::Refused);
            assert_eq!(manager.0.load(Ordering::SeqCst), 0);
            let events = audit(&store).await;
            assert_eq!(events.len(), 1, "{events:?}");
            assert_eq!(events[0].outcome.slug(), "refused");
        }
    }

    #[tokio::test]
    async fn without_an_audit_log_nothing_is_asked_and_that_is_said() {
        let (service, manager, _, _) = house(Asked::Found, false);
        let (view, sam) = view(&service, "sam");
        for (action, request) in [(MEDIA_REQUEST, film()), (MEDIA_SUBTITLE, subtitle())] {
            let call = view.call(&sam, action, arguments(request), None, "en");
            let error = call.await.unwrap_err();
            assert_eq!(error.body.kind, ErrorKind::NotConfigured);
            assert_eq!(error.body.needs.as_deref(), Some("an audit log"));
            assert_eq!(
                error.body.message,
                "Nothing was asked: this server keeps no audit log."
            );
        }
        assert_eq!(manager.0.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn the_operation_of_a_subtitle_ends_when_the_search_does() {
        for (end, state, sentence) in [
            (
                Asked::Found,
                OperationState::Succeeded,
                "Found: it is there when you watch.",
            ),
            (
                Asked::NotFound,
                OperationState::Failed,
                "None was found for now.",
            ),
        ] {
            let (service, _, finder, store) = house(end, true);
            let (view, sam) = view(&service, "sam");
            let call = view.call(&sam, MEDIA_SUBTITLE, arguments(subtitle()), None, "en");
            let answer = ran(call.await.unwrap());
            assert_eq!(answer.operation.state, OperationState::Running);
            assert_eq!(
                answer.operation.detail.as_deref(),
                Some("Searching for a subtitle in Spanish…")
            );
            assert_eq!(
                answer.operation.result,
                Some(json!({ "state": "searching" }))
            );
            finder.gate.add_permits(1);
            let who = sam.principal().unwrap();
            let done = settled(&view, who, &answer.operation.id).await;
            assert_eq!(done.state, state);
            assert_eq!(done.detail.as_deref(), Some(sentence));
            assert_eq!(done.result, Some(json!({ "state": end })));
            assert_eq!(audit(&store).await.len(), 2);
        }
    }

    #[tokio::test]
    async fn a_subtitle_without_the_grant_or_the_confirmation_is_refused() {
        let mut unconfirmed = subtitle();
        unconfirmed["confirm"] = json!(false);
        for (name, request, needs) in [
            ("kim", subtitle(), "[access]"),
            ("lee", subtitle(), "role operator"),
            ("sam", unconfirmed, "confirm"),
        ] {
            let (service, _, _, store) = house(Asked::Found, true);
            let (view, asker) = view(&service, name);
            let call = view.call(&asker, MEDIA_SUBTITLE, arguments(request), None, "en");
            let error = call.await.unwrap_err();
            assert_eq!(error.body.needs.as_deref(), Some(needs));
            assert_eq!(audit(&store).await.len(), 1);
        }
    }
}
