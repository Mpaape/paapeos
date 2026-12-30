//! The pool's methods against a fake server that speaks the contract of
//! `paapeos_core::api::pool`: every body the client sends must be read by
//! the contract's types (which refuse unknown fields), every answer must
//! decode, and refusals must keep their kind.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use paapeos_client::{Client, ClientConfig, ClientError, TaskQuery};
use paapeos_core::api::pool::{
    AgentTiming, CreateEnrolment, Dispatch, DrainRequest, EnrolmentCreated, HeartbeatRequest,
    HeartbeatResponse, JoinRequest, JoinResponse, LabelsRequest, LogPiece, LogsRequest,
    LogsResponse, MachineList, MachineRemoved, MachineView, PoolRefusal, PoolRefusalKind,
    ReportRequest, ReportResponse, SessionRequest, SessionResponse, StartRequest, StartResponse,
    TaskChanged, TaskDetail, TaskList, TaskLogs, TaskSubmitted, WorkRequest, WorkResponse,
};
use paapeos_core::pool::{
    Arch, AttemptRef, Availability, Connectivity, LogCursor, LogStream, Machine, MachineId, Origin,
    Os, Outcome, ProcessSpec, Registration, Requirements, RunnerKind, Sample, Task, TaskId,
    TaskRequest, TaskSpec, TaskState, Timing,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const MACHINE: &str = "pe_machine_credential-0123456789abcdef";
const ENROLMENT: &str = "pe_enrol_token-0123456789abcdef";

/// What the fake server saw: each call's route and bearer token.
#[derive(Default)]
struct Seen {
    calls: Mutex<Vec<(String, Option<String>)>>,
}

type Shared = Arc<Seen>;

fn note(seen: &Shared, route: &str, headers: &HeaderMap) {
    let token = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::to_string);
    seen.calls.lock().unwrap().push((route.to_string(), token));
}

/// A refusal as the server words it: the pool's `{kind, message}` and the
/// `error` every other refusal of the API carries.
fn refuse(status: StatusCode, kind: PoolRefusalKind, message: &str) -> Response {
    let mut body = serde_json::to_value(PoolRefusal {
        kind,
        message: message.into(),
    })
    .unwrap();
    body["error"] = message.into();
    (status, Json(body)).into_response()
}

fn timing() -> AgentTiming {
    AgentTiming::from(&Timing::default())
}

fn registration() -> Registration {
    Registration::new(
        "node-1",
        "identity-node-1-0000",
        Arch::Arm64,
        Os::Linux,
        4,
        4 << 30,
        vec![RunnerKind::Process],
    )
}

fn machine_view() -> MachineView {
    MachineView {
        machine: Machine::new(MachineId(1), registration(), Origin::Agent, 100),
        connectivity: Connectivity::Online,
        available: Availability::default(),
        attempts: 0,
        wanted_agent_version: None,
    }
}

fn task() -> Task {
    let request = TaskRequest::new(
        "build",
        "build",
        "builds",
        TaskSpec::Process(ProcessSpec::new("cargo")),
    );
    Task::new(TaskId(7), request.clone(), request.requirements, "op", 1)
}

fn reference(generation: u32) -> AttemptRef {
    AttemptRef {
        task: TaskId(7),
        generation,
        machine: MachineId(1),
        incarnation: 2,
    }
}

async fn join(
    State(seen): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<JoinRequest>,
) -> Response {
    note(&seen, "join", &headers);
    if body.token != ENROLMENT {
        return refuse(
            StatusCode::FORBIDDEN,
            PoolRefusalKind::Enrolment,
            "the enrolment token is not usable",
        );
    }
    Json(JoinResponse {
        machine: MachineId(1),
        name: body.registration.name,
        credential: MACHINE.into(),
        timing: timing(),
    })
    .into_response()
}

async fn session(
    State(seen): State<Shared>,
    headers: HeaderMap,
    Json(_): Json<SessionRequest>,
) -> Response {
    note(&seen, "session", &headers);
    Json(SessionResponse {
        machine: MachineId(1),
        incarnation: 2,
        timing: timing(),
    })
    .into_response()
}

async fn heartbeat(
    State(seen): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<HeartbeatRequest>,
) -> Response {
    note(&seen, "heartbeat", &headers);
    if body.incarnation != 2 {
        return refuse(
            StatusCode::CONFLICT,
            PoolRefusalKind::OldIncarnation,
            "start a new session",
        );
    }
    Json(HeartbeatResponse {
        renewed: body.held.clone(),
        fence: Vec::new(),
        cancel: Vec::new(),
        sample_ignored: body.sample.seq < 5,
        timing: timing(),
        upgrade: None,
        wants_packages: false,
        maintenance: None,
        wants_network: false,
        measure: None,
    })
    .into_response()
}

async fn work(
    State(seen): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<WorkRequest>,
) -> Response {
    note(&seen, "work", &headers);
    // Holds the poll open past the client's own time limit (one second).
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let work = (body.wait_seconds > 0).then(|| Dispatch {
        attempt: reference(1),
        name: "build".into(),
        spec: TaskSpec::Process(ProcessSpec::new("cargo")),
        inputs: Vec::new(),
        requirements: Requirements::default(),
        runner: RunnerKind::Process,
        gpus: Vec::new(),
        artifacts: None,
    });
    Json(WorkResponse { work }).into_response()
}

async fn start(
    State(seen): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<StartRequest>,
) -> Response {
    note(&seen, "start", &headers);
    Json(StartResponse {
        run: body.attempt.generation == 1,
        lease_seconds: 45,
    })
    .into_response()
}

async fn logs(
    State(seen): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<LogsRequest>,
) -> Response {
    note(&seen, "logs", &headers);
    Json(LogsResponse {
        accepted: u32::try_from(body.pieces.len()).unwrap(),
    })
    .into_response()
}

async fn report(
    State(seen): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<ReportRequest>,
) -> Response {
    note(&seen, "report", &headers);
    if body.attempt.generation == 1 {
        return refuse(
            StatusCode::CONFLICT,
            PoolRefusalKind::NotCurrent,
            "attempt 7/1 is not current",
        );
    }
    Json(ReportResponse {
        task: TaskState::Succeeded,
    })
    .into_response()
}

async fn machines(State(seen): State<Shared>, headers: HeaderMap) -> Response {
    note(&seen, "machines", &headers);
    Json(MachineList {
        enabled: true,
        machines: vec![machine_view()],
    })
    .into_response()
}

async fn machine_one(
    State(seen): State<Shared>,
    Path(id): Path<u64>,
    headers: HeaderMap,
) -> Response {
    note(&seen, &format!("machine {id}"), &headers);
    if id != 1 {
        return refuse(
            StatusCode::NOT_FOUND,
            PoolRefusalKind::NotFound,
            "no such machine",
        );
    }
    Json(machine_view()).into_response()
}

async fn enrolments(
    State(seen): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<CreateEnrolment>,
) -> Response {
    note(&seen, "enrolments", &headers);
    assert_eq!(body.ttl_seconds, Some(600));
    Json(EnrolmentCreated {
        token: ENROLMENT.into(),
        expires_at: "2026-01-01T00:10:00Z".into(),
    })
    .into_response()
}

async fn drain(
    State(seen): State<Shared>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Json(body): Json<DrainRequest>,
) -> Response {
    note(&seen, &format!("drain {id} {}", body.drain), &headers);
    let mut view = machine_view();
    view.machine = view.machine.drained(body.drain);
    Json(view).into_response()
}

async fn labels(
    State(seen): State<Shared>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Json(body): Json<LabelsRequest>,
) -> Response {
    note(&seen, &format!("labels {id}"), &headers);
    let mut view = machine_view();
    view.machine.labels = body.labels;
    Json(view).into_response()
}

async fn remove(State(seen): State<Shared>, Path(id): Path<u64>, headers: HeaderMap) -> Response {
    note(&seen, &format!("remove {id}"), &headers);
    Json(MachineRemoved {
        machine: MachineId(id),
        attempts: Vec::new(),
    })
    .into_response()
}

async fn submit(
    State(seen): State<Shared>,
    headers: HeaderMap,
    Json(body): Json<TaskRequest>,
) -> Response {
    note(&seen, "submit", &headers);
    let task = Task::new(TaskId(7), body.clone(), body.requirements, "op", 1);
    Json(TaskSubmitted {
        task: task.redacted(),
        replayed: body.idempotency_key.is_some(),
    })
    .into_response()
}

async fn task_list(
    State(seen): State<Shared>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let mut keys: Vec<_> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
    keys.sort();
    note(&seen, &format!("tasks {}", keys.join("&")), &headers);
    Json(TaskList {
        enabled: true,
        tasks: vec![paapeos_core::api::pool::TaskSummary::of(&task(), None)],
        next: None,
    })
    .into_response()
}

async fn task_detail(
    State(seen): State<Shared>,
    Path(id): Path<u64>,
    headers: HeaderMap,
) -> Response {
    note(&seen, &format!("task {id}"), &headers);
    if id != 7 {
        return refuse(
            StatusCode::NOT_FOUND,
            PoolRefusalKind::NotFound,
            "no such task",
        );
    }
    Json(TaskDetail {
        task: task(),
        attempts: Vec::new(),
        why: Vec::new(),
    })
    .into_response()
}

async fn task_logs(
    State(seen): State<Shared>,
    Path(id): Path<u64>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    note(
        &seen,
        &format!(
            "logs {id} {}/{}",
            query.get("after_generation").map_or("-", String::as_str),
            query.get("after_seq").map_or("-", String::as_str)
        ),
        &headers,
    );
    Json(TaskLogs {
        chunks: Vec::new(),
        next: Some(LogCursor {
            generation: 1,
            seq: 3,
        }),
    })
    .into_response()
}

async fn change(
    State(seen): State<Shared>,
    Path((id, what)): Path<(u64, String)>,
    headers: HeaderMap,
) -> Response {
    note(&seen, &format!("{what} {id}"), &headers);
    if what == "retry" {
        return refuse(
            StatusCode::CONFLICT,
            PoolRefusalKind::State,
            "task 7 does not wait for an operator",
        );
    }
    let mut changed = task();
    changed.state = TaskState::Cancelled;
    Json(TaskChanged { task: changed }).into_response()
}

async fn serve() -> (String, Shared) {
    let seen = Shared::default();
    let app = Router::new()
        .route("/api/v1/pool/join", post(join))
        .route("/api/v1/pool/session", post(session))
        .route("/api/v1/pool/heartbeat", post(heartbeat))
        .route("/api/v1/pool/work", post(work))
        .route("/api/v1/pool/attempts/start", post(start))
        .route("/api/v1/pool/attempts/logs", post(logs))
        .route("/api/v1/pool/attempts/report", post(report))
        .route("/api/v1/pool/machines", get(machines))
        .route("/api/v1/pool/enrolments", post(enrolments))
        .route("/api/v1/pool/machines/{id}/drain", post(drain))
        .route(
            "/api/v1/pool/machines/{id}/labels",
            axum::routing::put(labels),
        )
        .route(
            "/api/v1/pool/machines/{id}",
            get(machine_one).delete(remove),
        )
        .route("/api/v1/tasks", post(submit).get(task_list))
        .route("/api/v1/tasks/{id}", get(task_detail))
        .route("/api/v1/tasks/{id}/logs", get(task_logs))
        .route("/api/v1/tasks/{id}/{what}", post(change))
        .with_state(seen.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{address}"), seen)
}

fn client(url: &str, token: Option<&str>) -> Client {
    let mut config = ClientConfig::new(url)
        .unwrap()
        .system_proxy(false)
        .with_timeout(Duration::from_secs(1));
    if let Some(token) = token {
        config = config.with_token(token);
    }
    Client::new(config).unwrap()
}

/// The last piece of a bundle is answered after the server hashed all of
/// it: that takes longer than an ordinary answer may.
#[tokio::test]
async fn the_last_piece_of_a_bundle_may_take_longer() {
    use paapeos_core::api::pool::BundlePiece;
    let app = Router::new().route(
        "/api/v1/pool/bundles/{digest}",
        axum::routing::put(|| async {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            r#"{"bytes": 1}"#
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = client(&url, Some("operator"));
    let digest = format!("sha256:{}", "a".repeat(64)).parse().unwrap();
    let send = |last| {
        let piece = BundlePiece { offset: 0, last };
        let (client, digest) = (&client, &digest);
        async move { client.pool_put_bundle(digest, &piece, vec![7]).await }
    };
    assert!(send(false).await.is_err());
    assert_eq!(send(true).await.unwrap().bytes, 1);
}

fn calls(seen: &Shared) -> Vec<(String, Option<String>)> {
    std::mem::take(&mut *seen.calls.lock().unwrap())
}

#[tokio::test]
async fn an_agent_joins_and_speaks_for_its_machine() {
    let (url, seen) = serve().await;

    let anonymous = client(&url, None);
    let refused = anonymous
        .pool_join(&JoinRequest {
            token: "pe_enrol_wrong".into(),
            registration: registration(),
            credential: None,
        })
        .await
        .unwrap_err();
    assert_eq!(refused.refusal(), Some(PoolRefusalKind::Enrolment));
    assert!(matches!(refused, ClientError::Refused { status: 403, .. }));
    let joined = anonymous
        .pool_join(&JoinRequest {
            token: ENROLMENT.into(),
            registration: registration(),
            credential: None,
        })
        .await
        .unwrap();
    assert_eq!(
        (joined.machine, joined.name.as_str()),
        (MachineId(1), "node-1")
    );
    assert!(!format!("{joined:?}").contains(MACHINE));

    let agent = client(&url, Some(&joined.credential));
    let session = agent
        .pool_session(&SessionRequest {
            registration: registration(),
        })
        .await
        .unwrap();
    assert_eq!(session.incarnation, 2);

    let beat = agent
        .pool_heartbeat(&HeartbeatRequest {
            incarnation: 2,
            sample: Sample {
                seq: 9,
                ..Sample::default()
            },
            held: vec![reference(1)],
            packages: None,
            maintenance: None,
            network: None,
        })
        .await
        .unwrap();
    assert_eq!(beat.renewed, vec![reference(1)]);
    assert!(!beat.sample_ignored);
    let old = agent
        .pool_heartbeat(&HeartbeatRequest {
            incarnation: 1,
            sample: Sample::default(),
            held: Vec::new(),
            packages: None,
            maintenance: None,
            network: None,
        })
        .await
        .unwrap_err();
    assert_eq!(old.refusal(), Some(PoolRefusalKind::OldIncarnation));

    // The long poll outlives the client's one-second limit.
    let work = agent
        .pool_work(&WorkRequest {
            incarnation: 2,
            wait_seconds: 2,
        })
        .await
        .unwrap();
    let dispatch = work.work.unwrap();
    assert_eq!(dispatch.attempt, reference(1));

    let started = agent
        .pool_start(&StartRequest {
            attempt: dispatch.attempt,
        })
        .await
        .unwrap();
    assert!(started.run);
    let accepted = agent
        .pool_logs(&LogsRequest {
            attempt: dispatch.attempt,
            pieces: vec![LogPiece {
                seq: 1,
                stream: LogStream::Stdout,
                text: "compiling".into(),
            }],
        })
        .await
        .unwrap();
    assert_eq!(accepted.accepted, 1);

    let late = agent
        .pool_report(&ReportRequest {
            attempt: reference(1),
            outcome: Outcome::Succeeded { exit_code: Some(0) },
        })
        .await
        .unwrap_err();
    assert_eq!(late.refusal(), Some(PoolRefusalKind::NotCurrent));
    let done = agent
        .pool_report(&ReportRequest {
            attempt: reference(2),
            outcome: Outcome::Succeeded { exit_code: Some(0) },
        })
        .await
        .unwrap();
    assert_eq!(done.task, TaskState::Succeeded);

    let calls = calls(&seen);
    let routes: Vec<_> = calls.iter().map(|(route, _)| route.as_str()).collect();
    assert_eq!(
        routes,
        [
            "join",
            "join",
            "session",
            "heartbeat",
            "heartbeat",
            "work",
            "start",
            "logs",
            "report",
            "report"
        ]
    );
    // Joining sends no credential; every later call sends the machine's.
    assert!(calls[..2].iter().all(|(_, token)| token.is_none()));
    assert!(calls[2..]
        .iter()
        .all(|(_, token)| token.as_deref() == Some(MACHINE)));
}

#[tokio::test]
async fn an_operator_manages_machines_and_tasks() {
    let (url, seen) = serve().await;
    let operator = client(&url, Some(OPERATOR));

    let created = operator
        .create_enrolment(&CreateEnrolment {
            ttl_seconds: Some(600),
            note: Some("the attic desktop".into()),
            machine: None,
        })
        .await
        .unwrap();
    assert_eq!(created.token, ENROLMENT);

    let list = operator.pool_machines().await.unwrap();
    assert!(list.enabled);
    assert_eq!(list.machines[0].machine.name, "node-1");
    let one = operator.pool_machine(MachineId(1)).await.unwrap();
    assert_eq!(one.machine.name, "node-1");
    let missing = operator.pool_machine(MachineId(9)).await.unwrap_err();
    assert_eq!(missing.refusal(), Some(PoolRefusalKind::NotFound));
    let drained = operator.drain_machine(MachineId(1), true).await.unwrap();
    assert!(drained.machine.drain);
    let labels = BTreeMap::from([("zone".to_string(), "attic".to_string())]);
    let labelled = operator
        .set_machine_labels(MachineId(1), labels.clone())
        .await
        .unwrap();
    assert_eq!(labelled.machine.labels, labels);
    let removed = operator.remove_machine(MachineId(1)).await.unwrap();
    assert_eq!(removed.machine, MachineId(1));

    let mut request = TaskRequest::new(
        "build",
        "build",
        "builds",
        TaskSpec::Process(ProcessSpec::new("cargo")),
    );
    request.idempotency_key = Some("nightly-2026-12-15".into());
    let submitted = operator.submit_task(&request).await.unwrap();
    assert!(submitted.replayed);
    assert_eq!(submitted.task.id, TaskId(7));

    let all = operator.tasks(TaskQuery::default()).await.unwrap();
    assert_eq!(all.tasks[0].id, TaskId(7));
    operator
        .tasks(TaskQuery {
            active: true,
            before: Some(TaskId(9)),
            limit: Some(5),
        })
        .await
        .unwrap();
    let detail = operator.task(TaskId(7)).await.unwrap();
    assert_eq!(detail.task.name, "build");
    let missing = operator.task(TaskId(8)).await.unwrap_err();
    assert_eq!(missing.refusal(), Some(PoolRefusalKind::NotFound));

    let logs = operator.task_logs(TaskId(7), None).await.unwrap();
    let next = logs.next.unwrap();
    operator.task_logs(TaskId(7), Some(next)).await.unwrap();

    let cancelled = operator.cancel_task(TaskId(7)).await.unwrap();
    assert_eq!(cancelled.task.state, TaskState::Cancelled);
    let retry = operator.retry_task(TaskId(7)).await.unwrap_err();
    assert_eq!(retry.refusal(), Some(PoolRefusalKind::State));
    assert_eq!(retry.kind(), "refused");

    let routes: Vec<_> = calls(&seen).into_iter().map(|(route, _)| route).collect();
    assert_eq!(
        routes,
        [
            "enrolments",
            "machines",
            "machine 1",
            "machine 9",
            "drain 1 true",
            "labels 1",
            "remove 1",
            "submit",
            "tasks ",
            "tasks active=true&before=9&limit=5",
            "task 7",
            "task 8",
            "logs 7 -/-",
            "logs 7 1/3",
            "cancel 7",
            "retry 7",
        ]
    );
}
