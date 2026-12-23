//! The machine pool over HTTP: a fake agent in memory calls the routes the
//! way the real one does, with its own credential; operators and viewers
//! use theirs. The scheduler's pass is run by hand, on a manual clock.

use super::*;
use axum::body::Body;
use axum::http::Request;
use paapeos_app::pool::Pool;
use paapeos_app::Providers;
use paapeos_core::api::pool::{
    BundleAnswer, BundleList, BundleRemoved, Dispatch, EnrolmentCreated, JoinResponse,
    SessionResponse, TaskDetail, TaskLogs, TaskSubmitted, WorkResponse,
};
use paapeos_core::pool::{
    Arch, AttemptRef, EnvVar, Input, Os, Outcome, PoolSettings, ProcessSpec, Profile, Registration,
    RunnerKind, Sample, TaskRequest, TaskSpec, TaskState,
};
use paapeos_core::ports::ManualClock;
use paapeos_store::{MemoryBundles, MemoryStore};
use serde_json::{json, Value};
use std::time::Duration;
use tower::ServiceExt;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const SECRET: &str = "s3cr3t-value-of-the-http-test";

struct Lab {
    router: Router,
    pool: Arc<Pool>,
    store: Arc<MemoryStore>,
}

fn settings() -> PoolSettings {
    let mut settings = PoolSettings {
        enabled: true,
        ..PoolSettings::default()
    };
    settings.profiles.insert(
        "build".into(),
        Profile {
            commands: vec!["make".into()],
            ..Profile::default()
        },
    );
    settings
}

fn lab(mode: &str) -> Lab {
    let raw = format!(
        "mode = \"{mode}\"\n\
         [[tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        auth::hash_token(OPERATOR),
        auth::hash_token(VIEWER)
    );
    let auth_settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let clock = Arc::new(ManualClock::new(1_000_000));
    let pool = Arc::new(
        Pool::new(store.clone(), store.clone(), clock, settings())
            .with_bundles(Arc::new(MemoryBundles::default())),
    );
    let service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone())
        .with_pool(pool.clone());
    let router = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&auth_settings).unwrap().with_sessions(
            store.clone(),
            store.clone(),
            false,
        ),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    Lab {
        router,
        pool,
        store,
    }
}

struct Answer {
    status: StatusCode,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }

    fn read<T: serde::de::DeserializeOwned>(&self) -> T {
        assert_eq!(self.status, StatusCode::OK, "{}", self.body);
        serde_json::from_str(&self.body).unwrap()
    }

    /// The refusal's kind, as a client reads it.
    fn kind(&self) -> String {
        self.json()["kind"].as_str().unwrap_or_default().to_string()
    }
}

async fn call(lab: &Lab, method: &str, path: &str, token: Option<&str>, body: &Value) -> Answer {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        Body::from(body.to_string())
    };
    let response = lab
        .router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Answer {
        status,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

fn registration(name: &str) -> Registration {
    let mut registration = Registration::new(
        name,
        &format!("identity-of-{name}-000000"),
        Arch::Amd64,
        Os::Linux,
        4,
        8 << 30,
        vec![RunnerKind::Process],
    );
    registration.disk_bytes = 100 << 30;
    registration
}

fn task_request(name: &str) -> TaskRequest {
    let mut spec = ProcessSpec::new("make");
    spec.env = vec![EnvVar::sensitive("API_TOKEN", SECRET)];
    let mut request = TaskRequest::new(name, "build", "build", TaskSpec::Process(spec));
    request.requirements.cpu_millis = 1000;
    request.requirements.memory_bytes = 1 << 30;
    request
}

/// The fake agent: its credential and its current start.
struct Agent {
    credential: String,
    incarnation: u64,
    seq: u64,
}

impl Agent {
    async fn join(lab: &Lab, name: &str) -> Agent {
        let created: EnrolmentCreated = call(
            lab,
            "POST",
            "/api/v1/pool/enrolments",
            Some(OPERATOR),
            &json!({ "note": "test" }),
        )
        .await
        .read();
        let joined: JoinResponse = call(
            lab,
            "POST",
            "/api/v1/pool/join",
            None,
            &json!({ "token": created.token, "registration": registration(name) }),
        )
        .await
        .read();
        let session: SessionResponse = call(
            lab,
            "POST",
            "/api/v1/pool/session",
            Some(&joined.credential),
            &json!({ "registration": registration(name) }),
        )
        .await
        .read();
        Agent {
            credential: joined.credential,
            incarnation: session.incarnation,
            seq: 0,
        }
    }

    async fn post(&self, lab: &Lab, path: &str, body: &Value) -> Answer {
        call(lab, "POST", path, Some(&self.credential), body).await
    }

    async fn beat(&mut self, lab: &Lab, held: &[AttemptRef]) -> Answer {
        self.seq += 1;
        let sample = Sample {
            seq: self.seq,
            received_unix: 0,
            cpu_free_millis: 4000,
            memory_free_bytes: 8 << 30,
            disk_free_bytes: 100 << 30,
            usage: Vec::new(),
            interfaces: Vec::new(),
            power: None,
        };
        let body = json!({ "incarnation": self.incarnation, "sample": sample, "held": held });
        self.post(lab, "/api/v1/pool/heartbeat", &body).await
    }

    async fn fetch(&self, lab: &Lab) -> Option<Dispatch> {
        let body = json!({ "incarnation": self.incarnation, "wait_seconds": 0 });
        let work: WorkResponse = self.post(lab, "/api/v1/pool/work", &body).await.read();
        work.work
    }
}

/// An operator submits a task and the scheduler places it on `agent`.
async fn placed(lab: &Lab, agent: &mut Agent) -> (u64, AttemptRef) {
    assert_eq!(agent.beat(lab, &[]).await.status, StatusCode::OK);
    let submitted: TaskSubmitted = call(
        lab,
        "POST",
        "/api/v1/tasks",
        Some(OPERATOR),
        &json!(task_request("compile")),
    )
    .await
    .read();
    assert_eq!(lab.pool.tick().await.unwrap().placed, 1);
    let work = agent.fetch(lab).await.expect("an attempt");
    (submitted.task.id.0, work.attempt)
}

#[tokio::test]
async fn a_task_runs_over_http_from_enrolment_to_success() {
    let lab = lab("token");
    let mut agent = Agent::join(&lab, "builder").await;
    let (id, attempt) = placed(&lab, &mut agent).await;

    let started = agent
        .post(
            &lab,
            "/api/v1/pool/attempts/start",
            &json!({ "attempt": attempt }),
        )
        .await;
    assert_eq!(started.json()["run"], true, "{}", started.body);
    let logs = json!({
        "attempt": attempt,
        "pieces": [{ "seq": 1, "stream": "stdout", "text": format!("using {SECRET}") }],
    });
    let sent = agent.post(&lab, "/api/v1/pool/attempts/logs", &logs).await;
    assert_eq!(sent.json()["accepted"], 1, "{}", sent.body);
    let report =
        json!({ "attempt": attempt, "outcome": Outcome::Succeeded { exit_code: Some(0) } });
    let reported = agent
        .post(&lab, "/api/v1/pool/attempts/report", &report)
        .await;
    assert_eq!(reported.json()["task"], "succeeded", "{}", reported.body);

    // A viewer reads it all, with nothing sensitive.
    let answer = call(
        &lab,
        "GET",
        &format!("/api/v1/tasks/{id}"),
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    let detail: TaskDetail = answer.read();
    assert_eq!(detail.task.state, TaskState::Succeeded);
    assert!(!answer.body.contains(SECRET));
    let answer = call(
        &lab,
        "GET",
        &format!("/api/v1/tasks/{id}/logs"),
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    let output: TaskLogs = answer.read();
    assert_eq!(output.chunks.len(), 1);
    assert!(!answer.body.contains(SECRET));
    let next = output.next.unwrap();
    let path = format!(
        "/api/v1/tasks/{id}/logs?after_generation={}&after_seq={}",
        next.generation, next.seq
    );
    let more: TaskLogs = call(&lab, "GET", &path, Some(VIEWER), &Value::Null)
        .await
        .read();
    assert!(more.chunks.is_empty());
    let list = call(
        &lab,
        "GET",
        "/api/v1/tasks?limit=5",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(list.json()["tasks"][0]["state"], "succeeded");
    let machines = call(
        &lab,
        "GET",
        "/api/v1/pool/machines",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(machines.json()["enabled"], true);
    assert_eq!(machines.json()["machines"][0]["name"], "builder");
    assert_eq!(machines.json()["machines"][0]["connectivity"], "online");

    // The audit log names the operator and the machine.
    let audit = paapeos_core::ports::AuditLog::recent(&*lab.store, 1000)
        .await
        .unwrap();
    assert!(audit
        .iter()
        .any(|event| event.actor == "phone" && event.action == "pool.task.submit"));
    assert!(audit
        .iter()
        .any(|event| event.actor == "machine:builder" && event.action == "pool.attempt.report"));
    assert!(audit
        .iter()
        .all(|event| !event.target.contains(SECRET) && !event.target.contains(&agent.credential)));
}

#[tokio::test]
async fn a_machine_reaches_only_its_own_routes() {
    let lab = lab("token");
    let mut owner = Agent::join(&lab, "owner").await;
    let mut other = Agent::join(&lab, "other").await;
    let (id, attempt) = placed(&lab, &mut owner).await;
    other.beat(&lab, &[]).await;

    // Not the modules, not the reads of people, not the MCP tools, not the
    // operators' routes.
    for (method, path) in [
        ("GET", "/api/v1/infra"),
        ("GET", "/api/v1/context"),
        ("GET", "/api/v1/tasks"),
        ("GET", "/api/v1/pool/machines"),
        ("GET", "/api/v1/audit"),
        ("POST", "/mcp"),
        ("POST", "/api/v1/tasks"),
        ("POST", "/api/v1/pool/enrolments"),
        ("POST", "/api/v1/actions/restart"),
    ] {
        let answer = call(&lab, method, path, Some(&other.credential), &json!({})).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    let path = format!("/api/v1/tasks/{id}");
    let answer = call(&lab, "GET", &path, Some(&other.credential), &Value::Null).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    let path = format!("/api/v1/tasks/{id}/logs");
    let answer = call(&lab, "GET", &path, Some(&other.credential), &Value::Null).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);

    // Not another machine's attempt either.
    let body = json!({ "attempt": attempt });
    let answer = other.post(&lab, "/api/v1/pool/attempts/start", &body).await;
    assert_eq!(answer.status, StatusCode::CONFLICT);
    assert_eq!(answer.kind(), "not_current");
    let report =
        json!({ "attempt": attempt, "outcome": Outcome::Succeeded { exit_code: Some(0) } });
    let answer = other
        .post(&lab, "/api/v1/pool/attempts/report", &report)
        .await;
    assert_eq!(answer.kind(), "not_current");
    let logs = json!({
        "attempt": attempt,
        "pieces": [{ "seq": 1, "stream": "stdout", "text": "forged" }],
    });
    let answer = other.post(&lab, "/api/v1/pool/attempts/logs", &logs).await;
    assert_eq!(answer.kind(), "not_current");
    // The owner still runs it.
    let answer = owner.post(&lab, "/api/v1/pool/attempts/start", &body).await;
    assert_eq!(answer.json()["run"], true);

    // People and strangers do not reach the machines' routes.
    let beat = json!({ "incarnation": 1, "sample": {}, "held": [] });
    let answer = call(
        &lab,
        "POST",
        "/api/v1/pool/heartbeat",
        Some(OPERATOR),
        &beat,
    )
    .await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    let answer = call(&lab, "POST", "/api/v1/pool/heartbeat", None, &beat).await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    let forged = "paapeos_machine_0000000000000000000000000000000000000000000000000000000000000000";
    let answer = call(&lab, "POST", "/api/v1/pool/heartbeat", Some(forged), &beat).await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn only_an_operator_changes_the_pool_over_http() {
    let lab = lab("token");
    let task = json!(task_request("compile"));
    let answer = call(&lab, "POST", "/api/v1/tasks", Some(VIEWER), &task).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    assert_eq!(answer.kind(), "policy");
    let answer = call(&lab, "POST", "/api/v1/tasks", None, &task).await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    let answer = call(
        &lab,
        "POST",
        "/api/v1/pool/enrolments",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(answer.kind(), "policy");
    let answer = call(
        &lab,
        "POST",
        "/api/v1/tasks/1/cancel",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(answer.kind(), "policy");
    let answer = call(
        &lab,
        "DELETE",
        "/api/v1/pool/machines/1",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(answer.kind(), "policy");
    // A body that is not a task, and a task its profile does not allow.
    let answer = call(
        &lab,
        "POST",
        "/api/v1/tasks",
        Some(OPERATOR),
        &json!({ "x": 1 }),
    )
    .await;
    assert_eq!(answer.status, StatusCode::BAD_REQUEST);
    assert_eq!(answer.kind(), "invalid");
    let mut other = task_request("x");
    other.spec = TaskSpec::Process(ProcessSpec::new("rm"));
    let answer = call(&lab, "POST", "/api/v1/tasks", Some(OPERATOR), &json!(other)).await;
    assert_eq!(answer.kind(), "policy");
    let answer = call(&lab, "GET", "/api/v1/tasks/99", Some(VIEWER), &Value::Null).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    assert_eq!(answer.kind(), "not_found");
    let answer = call(&lab, "GET", "/api/v1/tasks/abc", Some(VIEWER), &Value::Null).await;
    assert_eq!(answer.kind(), "invalid");
    let answer = call(
        &lab,
        "GET",
        "/api/v1/tasks/1/logs?after_seq=3",
        Some(VIEWER),
        &Value::Null,
    )
    .await;
    assert_eq!(answer.kind(), "invalid");
}

#[tokio::test]
async fn a_browser_session_must_send_its_csrf_token() {
    let lab = lab("token");
    let sign_in = |token: &str| {
        Request::builder()
            .method("POST")
            .uri("/login")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(format!("token={token}&next=/")))
            .unwrap()
    };
    let session_cookie = |response: &Response| {
        response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .find(|value| value.starts_with("__Host-paapeos_session="))
            .map(|value| value.split(';').next().unwrap_or_default().to_string())
    };
    // A machine's credential never opens a browser session.
    let agent = Agent::join(&lab, "builder").await;
    let response = lab
        .router
        .clone()
        .oneshot(sign_in(&agent.credential))
        .await
        .unwrap();
    assert!(session_cookie(&response).is_none());
    // An operator's does; its calls then need the CSRF token.
    let response = lab.router.clone().oneshot(sign_in(OPERATOR)).await.unwrap();
    let cookie = session_cookie(&response).expect("a session cookie");
    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/pool/enrolments")
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    let response = lab.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_older_start_of_the_agent_is_told_so() {
    let lab = lab("token");
    let mut agent = Agent::join(&lab, "builder").await;
    let (_, attempt) = placed(&lab, &mut agent).await;
    let body = json!({ "attempt": attempt });
    agent.post(&lab, "/api/v1/pool/attempts/start", &body).await;
    // The agent restarts.
    let old = agent.incarnation;
    let session: SessionResponse = agent
        .post(
            &lab,
            "/api/v1/pool/session",
            &json!({ "registration": registration("builder") }),
        )
        .await
        .read();
    assert!(session.incarnation > old);
    let report =
        json!({ "attempt": attempt, "outcome": Outcome::Succeeded { exit_code: Some(0) } });
    let answer = agent
        .post(&lab, "/api/v1/pool/attempts/report", &report)
        .await;
    assert_eq!(answer.status, StatusCode::CONFLICT);
    assert_eq!(answer.kind(), "old_incarnation");
    let answer = agent.beat(&lab, &[]).await;
    assert_eq!(answer.kind(), "old_incarnation");
}

#[tokio::test]
async fn a_used_enrolment_token_is_refused_without_saying_why() {
    let lab = lab("token");
    let created: EnrolmentCreated = call(
        &lab,
        "POST",
        "/api/v1/pool/enrolments",
        Some(OPERATOR),
        &Value::Null,
    )
    .await
    .read();
    let join = json!({ "token": created.token, "registration": registration("a") });
    assert_eq!(
        call(&lab, "POST", "/api/v1/pool/join", None, &join)
            .await
            .status,
        StatusCode::OK
    );
    let again = json!({ "token": created.token, "registration": registration("b") });
    let answer = call(&lab, "POST", "/api/v1/pool/join", None, &again).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    assert_eq!(answer.kind(), "enrolment");
    // The same words whether the token was unknown, used or expired.
    assert_eq!(
        answer.json()["message"],
        "the enrolment token is unknown, used or expired"
    );
    let unknown = json!({ "token": "paapeos_enrol_nope", "registration": registration("c") });
    let answer = call(&lab, "POST", "/api/v1/pool/join", None, &unknown).await;
    assert_eq!(answer.kind(), "enrolment");
    assert_eq!(
        answer.json()["message"],
        "the enrolment token is unknown, used or expired"
    );
}

#[tokio::test]
async fn open_mode_keeps_the_pool_off() {
    let lab = lab("open");
    let answer = call(&lab, "GET", "/api/v1/pool/machines", None, &Value::Null).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.json(), json!({ "enabled": false, "machines": [] }));
    let answer = call(&lab, "GET", "/api/v1/tasks", None, &Value::Null).await;
    assert_eq!(answer.json()["enabled"], false);
    let answer = call(
        &lab,
        "POST",
        "/api/v1/pool/enrolments",
        Some(OPERATOR),
        &Value::Null,
    )
    .await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    assert_eq!(answer.kind(), "disabled");
    let task = json!(task_request("compile"));
    let answer = call(&lab, "POST", "/api/v1/tasks", Some(OPERATOR), &task).await;
    assert_eq!(answer.kind(), "disabled");
    let join = json!({ "token": "paapeos_enrol_x", "registration": registration("a") });
    let answer = call(&lab, "POST", "/api/v1/pool/join", None, &join).await;
    assert_eq!(answer.kind(), "disabled");
    let context = call(&lab, "GET", "/api/v1/context", None, &Value::Null).await;
    assert!(context.body.contains("## Machine pool\n\nOff"));
}

#[tokio::test]
async fn the_context_and_the_tools_show_the_pool() {
    let lab = lab("token");
    let mut agent = Agent::join(&lab, "builder").await;
    placed(&lab, &mut agent).await;
    let context = call(&lab, "GET", "/api/v1/context", Some(VIEWER), &Value::Null).await;
    assert!(context.body.contains("## Machine pool"));
    assert!(context.body.contains("**builder**"));
    assert!(context.body.contains("compile (build) · dispatched"));
    for tool in ["pool_machines", "tasks"] {
        let message = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": tool, "arguments": {} },
        });
        let answer = call(&lab, "POST", "/mcp", Some(VIEWER), &message).await;
        let result = &answer.json()["result"];
        assert_eq!(result["isError"], false, "{tool}");
        assert_eq!(result["structuredContent"]["enabled"], true, "{tool}");
        assert!(!answer.body.contains(SECRET), "{tool}");
    }
}

/// `POST /api/v1/commands`: what a phone or desktop app sends when a person
/// presses a screen's button or submits its form.
#[tokio::test]
async fn any_front_end_runs_a_screens_commands_as_json() {
    let lab = lab("token");
    let run = |command: Value, fields: Value| json!({ "command": command, "fields": fields });

    // A form filled in wrong comes back as the form, with what is wrong.
    let wrong = call(
        &lab,
        "POST",
        "/api/v1/commands",
        Some(OPERATOR),
        &run(
            json!({ "action": "create_enrolment" }),
            json!({ "ttl": "soon" }),
        ),
    )
    .await;
    assert_eq!(
        wrong.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        wrong.body
    );
    let answer = wrong.json();
    assert_eq!(answer["outcome"], "screen");
    assert!(
        answer["screen"]["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|block| block["type"] == "form"),
        "{answer}"
    );

    // Filled in right: a screen to read once, with the new token.
    let created = call(
        &lab,
        "POST",
        "/api/v1/commands",
        Some(OPERATOR),
        &run(json!({ "action": "create_enrolment" }), json!({})),
    )
    .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    assert_eq!(created.json()["outcome"], "screen");

    // A viewer is refused by the use case, which audits it; the answer is
    // still a screen to draw.
    let viewer = call(
        &lab,
        "POST",
        "/api/v1/commands",
        Some(VIEWER),
        &run(json!({ "action": "create_enrolment" }), json!({})),
    )
    .await;
    assert_eq!(viewer.status, StatusCode::FORBIDDEN, "{}", viewer.body);
    assert_eq!(viewer.json()["outcome"], "screen");

    // A button on something that is not there.
    let missing = call(
        &lab,
        "POST",
        "/api/v1/commands",
        Some(OPERATOR),
        &run(
            json!({ "action": "drain_machine", "machine": 999, "drain": true }),
            json!({}),
        ),
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{}", missing.body);
    assert_eq!(missing.json()["outcome"], "screen");

    // A command from a newer server, a body that is not one, nobody signed in.
    let newer = call(
        &lab,
        "POST",
        "/api/v1/commands",
        Some(OPERATOR),
        &run(json!({ "action": "launch_rocket" }), json!({})),
    )
    .await;
    assert_eq!(newer.status, StatusCode::BAD_REQUEST);
    assert_eq!(newer.json()["outcome"], "screen");
    let garbage = call(
        &lab,
        "POST",
        "/api/v1/commands",
        Some(OPERATOR),
        &json!({ "csrf": "x" }),
    )
    .await;
    assert_eq!(garbage.status, StatusCode::BAD_REQUEST);
    let nobody = call(
        &lab,
        "POST",
        "/api/v1/commands",
        None,
        &run(json!({ "action": "create_enrolment" }), json!({})),
    )
    .await;
    assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);
}

/// `POST /api/v1/ui/open`: a front end opens the place a card or cell
/// leads to without knowing any address.
#[tokio::test]
async fn any_front_end_opens_the_places_screens_lead_to() {
    let lab = lab("token");
    let form = call(
        &lab,
        "POST",
        "/api/v1/ui/open",
        Some(OPERATOR),
        &json!({ "kind": "task_form" }),
    )
    .await;
    assert_eq!(form.status, StatusCode::OK, "{}", form.body);
    assert!(form.json()["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["type"] == "form"));
    // The form carries the command a front end sends back to run it.
    let viewer = call(
        &lab,
        "POST",
        "/api/v1/ui/open",
        Some(VIEWER),
        &json!({ "kind": "enrolment_form" }),
    )
    .await;
    assert_eq!(
        viewer.status,
        StatusCode::FORBIDDEN,
        "a viewer may not use it, and gets the screen"
    );
    assert_eq!(viewer.json()["module"], "pool");
    let missing = call(
        &lab,
        "POST",
        "/api/v1/ui/open",
        Some(VIEWER),
        &json!({ "kind": "task", "task": 404 }),
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert!(missing.json()["blocks"].is_array());
    let module = call(
        &lab,
        "POST",
        "/api/v1/ui/open",
        Some(VIEWER),
        &json!({ "kind": "module", "module": "pool" }),
    )
    .await;
    assert_eq!(module.status, StatusCode::OK);
    let newer = call(
        &lab,
        "POST",
        "/api/v1/ui/open",
        Some(VIEWER),
        &json!({ "kind": "spaceship" }),
    )
    .await;
    assert_eq!(newer.status, StatusCode::NOT_FOUND);
    assert!(newer.json()["error"].is_string());
    let garbage = call(&lab, "POST", "/api/v1/ui/open", Some(VIEWER), &json!([1])).await;
    assert_eq!(garbage.status, StatusCode::BAD_REQUEST);
    let nobody = call(
        &lab,
        "POST",
        "/api/v1/ui/open",
        None,
        &json!({ "kind": "task_form" }),
    )
    .await;
    assert_eq!(nobody.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_catalog_dry_runs_a_task_through_the_scheduler_and_keeps_machines_out() {
    let lab = lab("token");
    let mut agent = Agent::join(&lab, "builder").await;
    assert_eq!(agent.beat(&lab, &[]).await.status, StatusCode::OK);
    let dry = json!({ "arguments": task_request("compile"), "dry_run": true });
    let answer = call(
        &lab,
        "POST",
        "/api/v1/actions/pool_submit",
        Some(OPERATOR),
        &dry,
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let body: Value = answer.read();
    assert_eq!(body["dry_run"], true);
    assert!(body["plan"]["machine"].is_u64(), "{body}");
    assert!(body["plan"]["verdicts"].is_array());
    assert!(!answer.body.contains(SECRET));
    let tasks: Value = call(&lab, "GET", "/api/v1/tasks", Some(VIEWER), &Value::Null)
        .await
        .read();
    assert_eq!(tasks["tasks"], json!([]), "a dry run stores nothing");
    // A viewer may not, even to look.
    let refused = call(
        &lab,
        "POST",
        "/api/v1/actions/pool_submit",
        Some(VIEWER),
        &dry,
    )
    .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    // A machine reaches nothing of the catalog.
    for (method, path) in [
        ("GET", "/api/v1/actions"),
        ("POST", "/api/v1/actions/pool_cancel"),
        ("GET", "/api/v1/operations/op-0000000000000000"),
    ] {
        let answer = call(&lab, method, path, Some(&agent.credential), &json!({})).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    // The submission itself, through the catalog, answers its operation.
    let run = json!({ "arguments": task_request("compile") });
    let answer = call(
        &lab,
        "POST",
        "/api/v1/actions/pool_submit",
        Some(OPERATOR),
        &run,
    )
    .await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let body: Value = answer.read();
    assert_eq!(body["operation"]["state"], "succeeded");
    assert!(body["operation"]["result"]["task"]["id"].is_u64());
    assert!(!answer.body.contains(SECRET));
}

// ------------------------------------------------------------ bundles

/// The SHA-256 of `the sources`.
fn bundle_digest() -> String {
    use sha2::Digest as _;
    let hex: String = sha2::Sha256::digest(b"the sources")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("sha256:{hex}")
}

/// Sends `body` as the raw bytes of a piece.
async fn put_bytes(lab: &Lab, path: &str, token: &str, body: &'static str) -> Answer {
    let request = Request::builder()
        .method("PUT")
        .uri(path)
        .header("content-type", "application/octet-stream")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body))
        .unwrap();
    let response = lab.router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Answer {
        status,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

#[tokio::test]
async fn a_bundle_goes_from_an_operator_to_the_machine_that_needs_it() {
    let lab = lab("token");
    let digest = bundle_digest();
    let path = format!("/api/v1/pool/bundles/{digest}?offset=0&last=true");
    let mut agent = Agent::join(&lab, "builder").await;
    let mut other = Agent::join(&lab, "other").await;

    // Only an operator uploads.
    let answer = put_bytes(&lab, &path, VIEWER, "the sources").await;
    assert_eq!(answer.kind(), "policy", "{}", answer.body);
    let answer = put_bytes(&lab, &path, &agent.credential, "the sources").await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    let bad = "/api/v1/pool/bundles/sha256:abc?offset=0";
    let answer = put_bytes(&lab, bad, OPERATOR, "x").await;
    assert_eq!(answer.kind(), "invalid", "{}", answer.body);
    let answer: BundleAnswer = put_bytes(&lab, &path, OPERATOR, "the sources").await.read();
    assert!(answer.bundle.is_some_and(|bundle| bundle.complete));
    let list: BundleList = call(
        &lab,
        "GET",
        "/api/v1/pool/bundles",
        Some(VIEWER),
        &Value::Null,
    )
    .await
    .read();
    assert_eq!(list.bundles.len(), 1);

    // The machine whose attempt names it downloads it, and nobody else.
    let mut request = task_request("compile");
    request.inputs = vec![Input::Bundle {
        digest: digest.parse().unwrap(),
        path: None,
    }];
    assert_eq!(agent.beat(&lab, &[]).await.status, StatusCode::OK);
    let _: TaskSubmitted = call(
        &lab,
        "POST",
        "/api/v1/tasks",
        Some(OPERATOR),
        &json!(request),
    )
    .await
    .read();
    assert_eq!(lab.pool.tick().await.unwrap().placed, 1);
    let attempt = agent.fetch(&lab).await.expect("an attempt").attempt;
    let download = format!("/api/v1/pool/attempts/bundles/{digest}");
    let answer = call(
        &lab,
        "GET",
        &download,
        Some(&agent.credential),
        &Value::Null,
    )
    .await;
    assert_eq!(
        (answer.status, answer.body.as_str()),
        (StatusCode::OK, "the sources")
    );
    other.beat(&lab, &[]).await;
    let answer = call(
        &lab,
        "GET",
        &download,
        Some(&other.credential),
        &Value::Null,
    )
    .await;
    assert_eq!(answer.kind(), "policy");
    let answer = call(&lab, "GET", &download, Some(OPERATOR), &Value::Null).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    let answer = call(&lab, "GET", &download, None, &Value::Null).await;
    assert_eq!(answer.status, StatusCode::UNAUTHORIZED);

    // Removing it: an operator, once no task needs it.
    let one = format!("/api/v1/pool/bundles/{digest}");
    let answer = call(&lab, "DELETE", &one, Some(VIEWER), &Value::Null).await;
    assert_eq!(answer.kind(), "policy");
    let answer = call(&lab, "DELETE", &one, Some(OPERATOR), &Value::Null).await;
    assert_eq!(answer.kind(), "state", "{}", answer.body);
    let ended = json!({ "attempt": attempt, "outcome": Outcome::Succeeded { exit_code: Some(0) } });
    agent
        .post(
            &lab,
            "/api/v1/pool/attempts/start",
            &json!({ "attempt": attempt }),
        )
        .await;
    agent
        .post(&lab, "/api/v1/pool/attempts/report", &ended)
        .await;
    let removed: BundleRemoved = call(&lab, "DELETE", &one, Some(OPERATOR), &Value::Null)
        .await
        .read();
    assert_eq!(removed.digest.to_string(), digest);
}
