//! The machine pool's pages, as a browser uses them: a person signs in with
//! a token, reads the pages, and sends their forms and buttons to
//! `POST /actions/command` with the session's CSRF token.

use super::*;
use axum::body::Body;
use paapeos_app::Providers;
use paapeos_core::api::pool::{CreateEnrolment, HeartbeatRequest, JoinRequest, SessionRequest};
use paapeos_core::model::Principal;
use paapeos_core::pool::{
    Arch, MachineId, Os, PoolSettings, Profile, Registration, RunnerKind, Sample, TaskId, TaskState,
};
use paapeos_core::ports::ManualClock;
use paapeos_core::presentation::forms;
use paapeos_store::MemoryStore;
use std::time::Duration;
use tower::ServiceExt;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const FORM: &str = "application/x-www-form-urlencoded";

/// The version whose release cannot be read.
const UNCHECKED: &str = "9.9.9";

/// A release taken as checked, as the providers' adapter answers once the
/// signature holds.
struct Signed;

#[paapeos_core::async_trait]
impl paapeos_core::pool::Releases for Signed {
    async fn checked(
        &self,
        version: &str,
    ) -> Result<paapeos_core::pool::CheckedRelease, paapeos_core::pool::ReleaseError> {
        if version == UNCHECKED {
            // What a mirror behind a password, on an internal host, answers.
            return Err(paapeos_core::pool::ReleaseError::Unreachable(
                "https://user:secret@files.internal.example/v9.9.9/SHA256SUMS: connection refused"
                    .into(),
            ));
        }
        Ok(paapeos_core::pool::CheckedRelease {
            version: version.into(),
            source: "https://mirror.example.org/paapeos".into(),
            signer: "https://example.org/workflow".into(),
            sums: vec![
                paapeos_core::pool::FileSum {
                    name: format!("paapeos-agent-{version}-x86_64-unknown-linux-musl.tar.gz"),
                    sha256: "a".repeat(64),
                },
                paapeos_core::pool::FileSum {
                    name: format!("paapeos-agent-{version}-x86_64-pc-windows-msvc.zip"),
                    sha256: "c".repeat(64),
                },
            ],
        })
    }
}

struct Lab {
    router: Router,
    pool: Option<Arc<Pool>>,
}

/// A server in token mode, with the pool on (a `build` profile that may run
/// `make`) or off.
fn lab(pool_on: bool) -> Lab {
    lab_with(pool_on, "1.2.3")
}

/// As [`lab`], installing `version`.
fn lab_with(pool_on: bool, version: &str) -> Lab {
    lab_with_public(pool_on, version, None)
}

/// As [`lab_with`], with a configured public address when given.
fn lab_with_public(pool_on: bool, version: &str, public_url: Option<&str>) -> Lab {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n",
        auth::hash_token(OPERATOR),
        auth::hash_token(VIEWER)
    );
    let auth_settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let mut service = Service::new(Providers::default(), Vec::new(), Duration::from_millis(200))
        .with_audit(store.clone());
    let pool = pool_on.then(|| {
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
        let clock = Arc::new(ManualClock::new(1_000_000));
        let installers = paapeos_app::pool::install::Installers::new(Arc::new(Signed), version);
        Arc::new(
            Pool::new(store.clone(), store.clone(), clock, settings)
                .with_installers(Arc::new(installers)),
        )
    });
    if let Some(pool) = &pool {
        service = service.with_pool(pool.clone());
    }
    let router = router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings {
            public_url: public_url.map(str::to_string),
            ..ServerSettings::default()
        },
        auth: Auth::from_settings(&auth_settings).unwrap().with_sessions(
            store.clone(),
            store.clone(),
            false,
        ),
        i18n: I18n::load().unwrap(),
        sections: paapeos_core::sections::SectionCatalog::default(),
        version: "test",
    });
    Lab { router, pool }
}

impl Lab {
    fn pool(&self) -> &Pool {
        self.pool.as_deref().expect("the pool is on")
    }
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Answer {
    fn location(&self) -> &str {
        self.headers
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }
}

async fn call(lab: &Lab, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    let mut request = axum::http::Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = lab
        .router
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    Answer {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).to_string(),
    }
}

/// `text` as a value of an HTML form.
fn escape(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn encode(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(name, value)| format!("{}={}", escape(name), escape(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// A signed-in browser: its session cookie and its CSRF token.
struct Browser {
    cookie: String,
    csrf: String,
}

impl Browser {
    async fn sign_in(lab: &Lab, token: &str) -> Browser {
        let answer = call(
            lab,
            "POST",
            "/login",
            &[("content-type", FORM)],
            &format!("token={token}&next=%2Fpool"),
        )
        .await;
        assert_eq!(answer.status, StatusCode::SEE_OTHER);
        let cookie = answer.headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        // Every page of a session carries its token, in the sign-out form.
        let page = call(lab, "GET", "/pool", &[("cookie", &cookie)], "").await;
        let csrf = csrf_in(&page.body);
        Browser { cookie, csrf }
    }

    async fn get(&self, lab: &Lab, path: &str) -> Answer {
        let headers = [("cookie", self.cookie.as_str()), ("accept-language", "en")];
        call(lab, "GET", path, &headers, "").await
    }

    /// Posts `command` and `fields` to `/actions/command`, as a form does.
    async fn send(&self, lab: &Lab, command: &str, fields: &[(&str, &str)]) -> Answer {
        self.send_with(lab, command, fields, &[]).await
    }

    async fn send_with(
        &self,
        lab: &Lab,
        command: &str,
        fields: &[(&str, &str)],
        extra: &[(&str, &str)],
    ) -> Answer {
        let mut pairs = vec![("csrf", self.csrf.as_str()), ("command", command)];
        pairs.extend_from_slice(fields);
        let mut headers = vec![
            ("cookie", self.cookie.as_str()),
            ("content-type", FORM),
            ("accept-language", "en"),
        ];
        headers.extend_from_slice(extra);
        call(lab, "POST", "/actions/command", &headers, &encode(&pairs)).await
    }
}

fn csrf_in(page: &str) -> String {
    let start = page
        .find("name=\"csrf\" value=\"")
        .expect("a form with a CSRF token")
        + "name=\"csrf\" value=\"".len();
    page[start..start + 64].to_string()
}

fn operator() -> Principal {
    Principal {
        name: "phone".into(),
        role: Role::Operator,
    }
}

/// A Linux amd64 machine joins the pool and reports its load.
async fn join(pool: &Pool, name: &str) -> MachineId {
    let token = pool
        .create_enrolment(&operator(), CreateEnrolment::default())
        .await
        .unwrap()
        .token;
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
    let joined = pool
        .join(JoinRequest {
            token,
            registration: registration.clone(),
            credential: None,
        })
        .await
        .unwrap();
    let session = pool
        .open_session(joined.machine, SessionRequest { registration })
        .await
        .unwrap();
    pool.heartbeat(
        joined.machine,
        HeartbeatRequest {
            incarnation: session.incarnation,
            sample: Sample {
                seq: 1,
                received_unix: 0,
                cpu_free_millis: 3000,
                memory_free_bytes: 6 << 30,
                disk_free_bytes: 100 << 30,
                usage: Vec::new(),
                interfaces: Vec::new(),
                power: None,
            },
            held: Vec::new(),
            packages: None,
            maintenance: None,
            network: None,
        },
    )
    .await
    .unwrap();
    joined.machine
}

/// The fields of a task form that runs `make` under the `build` profile.
fn task_fields(key: &str) -> Vec<(String, String)> {
    let mut values = forms::task::defaults();
    for (name, value) in [
        (forms::task::NAME, "compile"),
        (forms::task::KIND, "build"),
        (forms::task::PROFILE, "build"),
        (forms::task::COMMAND, "make"),
        (forms::task::KEY, key),
    ] {
        values.insert(name.to_string(), value.to_string());
    }
    values.into_iter().collect()
}

fn borrowed(fields: &[(String, String)]) -> Vec<(&str, &str)> {
    fields
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect()
}

/// A command as it travels in a form: JSON, escaped by the page.
fn in_page(command: &str) -> String {
    format!(
        "name=\"command\" value=\"{}\"",
        command.replace('"', "&quot;")
    )
}

const ENROL: &str = r#"{"action":"create_enrolment"}"#;
const SUBMIT: &str = r#"{"action":"submit_task"}"#;

#[tokio::test]
async fn a_viewer_reads_the_pool_and_an_operator_also_gets_its_forms_and_buttons() {
    let lab = lab(true);
    let machine = join(lab.pool(), "builder").await;

    let viewer = Browser::sign_in(&lab, VIEWER).await;
    let page = viewer.get(&lab, "/pool").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("builder"), "{}", page.body);
    assert!(page.body.contains("aria-current=\"page\""));
    assert!(!page.body.contains("href=\"/pool/enrol\""));
    assert!(!page.body.contains("action=\"/actions/command\""));
    for form in ["/pool/enrol", "/pool/tasks/new"] {
        let page = viewer.get(&lab, form).await;
        assert_eq!(page.status, StatusCode::FORBIDDEN, "{form}");
        assert!(!page.body.contains("action=\"/actions/command\""), "{form}");
    }

    let operator = Browser::sign_in(&lab, OPERATOR).await;
    let page = operator.get(&lab, "/pool").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("href=\"/pool/enrol\""));
    assert!(page.body.contains("href=\"/pool/tasks/new\""));
    let drain = format!(r#"{{"action":"drain_machine","machine":{machine},"drain":true}}"#);
    assert!(page.body.contains(&in_page(&drain)), "{}", page.body);
    assert!(page.body.contains("Drain builder?"));
    // Nothing inline: the content security policy allows neither.
    assert!(!page.body.contains(" style="));
    assert!(!page.body.contains("<script>"));
}

#[tokio::test]
async fn an_operator_creates_an_enrolment_token_and_gets_the_command_to_copy() {
    let lab = lab(true);
    let operator = Browser::sign_in(&lab, OPERATOR).await;
    let form = operator.get(&lab, "/pool/enrol").await;
    assert_eq!(form.status, StatusCode::OK);
    assert!(form.body.contains(&in_page(ENROL)));
    assert!(form.body.contains("name=\"ttl\""));
    assert!(form.body.contains("name=\"note\""));

    // A value the form never offers is sent back with its error.
    let wrong = operator
        .send(&lab, ENROL, &[("ttl", "5"), ("note", "for the new box")])
        .await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(wrong.body.contains("aria-invalid=\"true\""));
    assert!(
        wrong.body.contains("for the new box"),
        "what was sent stays"
    );

    let created = operator
        .send_with(
            &lab,
            ENROL,
            &[("ttl", "3600"), ("note", "for the new box")],
            &[
                ("host", "lab.example.org:8080"),
                ("x-forwarded-proto", "https"),
            ],
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    assert!(created
        .body
        .contains(" paapeos-agent join --url https://lab.example.org:8080<"));
    let start = "PAAPEOS_ENROLMENT_TOKEN=";
    let at = created.body.find(start).expect("the command") + start.len();
    let token: String = created.body[at..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '<')
        .collect();
    assert!(!token.is_empty());
    // The copy button waits, hidden, for the page's script.
    assert!(created.body.contains("class=\"chip copy\" data-copy"));
    assert!(created.body.contains("data-done=\"Copied\" hidden>"));
    // The token on the page is the one the pool made: a machine joins with it.
    let registration = Registration::new(
        "laptop",
        "identity-of-laptop-000000",
        Arch::Arm64,
        Os::Macos,
        8,
        16 << 30,
        vec![RunnerKind::Process],
    );
    lab.pool()
        .join(JoinRequest {
            token,
            registration,
            credential: None,
        })
        .await
        .expect("the token works");
}

#[tokio::test]
async fn enrolment_uses_the_public_address_and_warns_when_it_is_plain_http() {
    let configured = lab_with_public(true, "1.2.3", Some("https://paapeos.example.org/lab/"));
    let operator = Browser::sign_in(&configured, OPERATOR).await;
    let created = operator
        .send_with(
            &configured,
            ENROL,
            &[("ttl", "900")],
            &[("host", "ignored.example.org")],
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    assert!(created
        .body
        .contains(" paapeos-agent join --url https://paapeos.example.org/lab<"));
    assert!(!created.body.contains("This line uses plain HTTP"));

    let lab = lab(true);
    let operator = Browser::sign_in(&lab, OPERATOR).await;
    let created = operator
        .send_with(
            &lab,
            ENROL,
            &[("ttl", "900")],
            &[("host", "lab.example.org:8080")],
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    assert!(created.body.contains("This line uses plain HTTP"));
    assert!(created.body.contains("without TLS"));
    assert!(created.body.contains("HISTCONTROL=ignorespace"));
    assert!(created.body.contains("HIST_IGNORE_SPACE"));
    assert!(created.body.contains("history -d"));
}

#[tokio::test]
async fn a_host_that_is_not_a_plain_address_is_never_put_in_the_command() {
    let lab = lab(true);
    let operator = Browser::sign_in(&lab, OPERATOR).await;
    let created = operator
        .send_with(
            &lab,
            ENROL,
            &[("ttl", "3600")],
            &[("host", "lab.example.org;reboot")],
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    assert!(created
        .body
        .contains("paapeos-agent join --url SERVER_URL<"));
    assert!(!created.body.contains("reboot"));
}

#[tokio::test]
async fn the_install_scripts_are_served_and_the_page_gives_their_lines() {
    let lab = lab(true);
    let get = |path: &'static str| {
        let router = lab.router.clone();
        async move {
            let response = router
                .oneshot(Request::get(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let kind = response.headers()[header::CONTENT_TYPE].clone();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, kind, String::from_utf8(bytes.to_vec()).unwrap())
        }
    };
    // Public: a machine fetches them before it has any credential.
    let (status, kind, unix) = get("/install").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(kind, "text/plain; charset=utf-8");
    assert!(unix.starts_with("#!/bin/sh\n"));
    assert!(unix.contains("release_version='1.2.3'"));
    assert!(unix.contains(&"a".repeat(64)));
    let (status, _, windows) = get("/install.ps1").await;
    assert_eq!(status, StatusCode::OK);
    assert!(windows.contains("$ReleaseVersion = '1.2.3'"));
    assert!(windows.contains(&"c".repeat(64)));

    let operator = Browser::sign_in(&lab, OPERATOR).await;
    let created = operator
        .send_with(
            &lab,
            ENROL,
            &[("ttl", "3600")],
            &[("host", "lab.example.org"), ("x-forwarded-proto", "https")],
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    let sha = |text: &str| -> String {
        use sha2::Digest;
        sha2::Sha256::digest(text.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    // Each line names the checksum of the script the server serves.
    assert!(created.body.contains(&sha(&unix)));
    assert!(created.body.contains(&sha(&windows)));
    assert!(created.body.contains("https://lab.example.org/install"));
    assert!(created.body.contains("https://lab.example.org/install.ps1"));
    assert!(created.body.contains("sha256sum -c"));
    assert!(created.body.contains("shasum -a 256 -c"));
    // The lines are text in the page, escaped: copied, they are the lines.
    assert!(created.body.contains(" f=$(mktemp) &amp;&amp; curl"));
    assert!(created.body.contains("-o &quot;$f&quot;"));
    assert!(!created.body.contains(" && ") && !created.body.contains("-o \"$f\""));

    // With the pool off, nothing is served.
    let off = lab_off_router();
    let response = off
        .oneshot(Request::get("/install").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_release_that_cannot_be_checked_is_said_plainly_and_privately() {
    let lab = lab_with(true, UNCHECKED);
    for path in ["/install", "/install.ps1"] {
        let response = lab
            .router
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("no script for 9.9.9"), "{body}");
        // Public: neither the mirror, nor its password, nor what it said.
        assert!(!body.contains("internal.example"), "{body}");
        assert!(!body.contains("secret"), "{body}");
        assert!(!body.contains("refused"), "{body}");
    }
    // The operator's page says why.
    let operator = Browser::sign_in(&lab, OPERATOR).await;
    let created = operator
        .send_with(
            &lab,
            ENROL,
            &[("ttl", "3600")],
            &[("host", "lab.example.org")],
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    assert!(created.body.contains("connection refused"));
}

fn lab_off_router() -> Router {
    lab(false).router
}

#[tokio::test]
async fn a_command_without_the_sessions_token_or_from_another_site_is_refused() {
    let lab = lab(true);
    let operator = Browser::sign_in(&lab, OPERATOR).await;
    let forged = Browser {
        cookie: operator.cookie.clone(),
        csrf: "0".repeat(64),
    };
    let answer = forged.send(&lab, ENROL, &[("ttl", "3600")]).await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    assert!(!answer.body.contains("paapeos-agent join"));
    let answer = operator
        .send_with(
            &lab,
            ENROL,
            &[("ttl", "3600")],
            &[
                ("host", "lab.example.org"),
                ("origin", "https://evil.example.org"),
            ],
        )
        .await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    assert!(!answer.body.contains("paapeos-agent join"));
    // A token alone is not a browser session: it uses the JSON routes.
    let pairs = encode(&[("command", ENROL), ("ttl", "3600")]);
    let bearer = format!("Bearer {OPERATOR}");
    let answer = call(
        &lab,
        "POST",
        "/actions/command",
        &[("authorization", &bearer), ("content-type", FORM)],
        &pairs,
    )
    .await;
    assert_eq!(answer.status, StatusCode::FORBIDDEN);
    // Something that is not a command is refused as such.
    let answer = operator.send(&lab, "{\"action\":", &[]).await;
    assert_eq!(answer.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_operator_submits_and_cancels_a_task_and_a_viewer_cannot() {
    let lab = lab(true);
    let operator = Browser::sign_in(&lab, OPERATOR).await;
    let form = operator.get(&lab, "/pool/tasks/new").await;
    assert_eq!(form.status, StatusCode::OK);
    assert!(form.body.contains(&in_page(SUBMIT)));
    assert!(form.body.contains("type=\"hidden\" name=\"key\""));
    assert!(form.body.contains("value=\"build\""));

    // Without a name, the form comes back with the error on that field.
    let mut fields = task_fields("key-of-the-test-0001");
    fields.retain(|(name, _)| name != forms::task::NAME);
    let wrong = operator.send(&lab, SUBMIT, &borrowed(&fields)).await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        wrong.body.contains("id=\"field-name-error\""),
        "{}",
        wrong.body
    );

    let fields = task_fields("key-of-the-test-0001");
    let sent = operator.send(&lab, SUBMIT, &borrowed(&fields)).await;
    assert_eq!(sent.status, StatusCode::SEE_OTHER, "{}", sent.body);
    let path = sent.location().to_string();
    assert!(path.starts_with("/pool/tasks/"), "{path}");
    let id = TaskId(path["/pool/tasks/".len()..].parse().unwrap());
    // The same form sent twice (the same key) is the same task.
    let again = operator.send(&lab, SUBMIT, &borrowed(&fields)).await;
    assert_eq!(again.location(), path);

    let page = operator.get(&lab, &path).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("compile"));
    let cancel = format!(r#"{{"action":"cancel_task","task":{id}}}"#);
    assert!(page.body.contains(&in_page(&cancel)), "{}", page.body);
    assert!(page.body.contains(&format!("Cancel task #{id}?")));

    let viewer = Browser::sign_in(&lab, VIEWER).await;
    let refused = viewer.send(&lab, &cancel, &[]).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let refused = viewer.send(&lab, SUBMIT, &borrowed(&fields)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(
        lab.pool().tasks(false, None, 10).await.unwrap().tasks.len(),
        1
    );

    let cancelled = operator.send(&lab, &cancel, &[]).await;
    assert_eq!(cancelled.status, StatusCode::SEE_OTHER);
    assert_eq!(cancelled.location(), path);
    let detail = lab.pool().task(id).await.unwrap();
    assert_eq!(detail.task.state, TaskState::Cancelled);
    // Cancelling it again is refused, and the page says so.
    let twice = operator.send(&lab, &cancel, &[]).await;
    assert_eq!(twice.status, StatusCode::CONFLICT, "{}", twice.body);
    assert!(twice.body.contains("href=\"/pool\""));
}

#[tokio::test]
async fn an_operator_drains_a_machine_and_lets_it_work_again() {
    let lab = lab(true);
    let machine = join(lab.pool(), "builder").await;
    let operator = Browser::sign_in(&lab, OPERATOR).await;
    let drain = format!(r#"{{"action":"drain_machine","machine":{machine},"drain":true}}"#);
    let answer = operator.send(&lab, &drain, &[]).await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER);
    assert_eq!(answer.location(), "/pool");
    let draining = |list: paapeos_core::api::pool::MachineList| {
        list.machines
            .iter()
            .find(|view| view.machine.id == machine)
            .map(|view| view.machine.drain)
    };
    assert_eq!(draining(lab.pool().machines().await.unwrap()), Some(true));
    let page = operator.get(&lab, "/pool").await;
    let resume = format!(r#"{{"action":"drain_machine","machine":{machine},"drain":false}}"#);
    assert!(page.body.contains(&in_page(&resume)), "{}", page.body);
    let answer = operator.send(&lab, &resume, &[]).await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER);
    assert_eq!(draining(lab.pool().machines().await.unwrap()), Some(false));
}

#[tokio::test]
async fn a_task_page_of_a_task_that_does_not_exist_is_not_found() {
    let lab = lab(true);
    let viewer = Browser::sign_in(&lab, VIEWER).await;
    for path in ["/pool/tasks/999", "/pool/tasks/not-a-number"] {
        let page = viewer.get(&lab, path).await;
        assert_eq!(page.status, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn with_the_pool_off_every_pool_page_says_it_is_not_configured() {
    let lab = lab(false);
    let operator = Browser::sign_in(&lab, OPERATOR).await;
    let page = operator.get(&lab, "/pool").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("Not configured"), "{}", page.body);
    assert!(page.body.contains("[pool]"));
    // The forms say what is missing, as a module's page does; a task does
    // not exist.
    for (path, status) in [
        ("/pool/enrol", StatusCode::OK),
        ("/pool/tasks/new", StatusCode::OK),
        ("/pool/tasks/1", StatusCode::NOT_FOUND),
    ] {
        let page = operator.get(&lab, path).await;
        assert_eq!(page.status, status, "{path}");
        assert!(page.body.contains("Not configured"), "{path}");
        assert!(!page.body.contains("action=\"/actions/command\""), "{path}");
    }
    let answer = operator.send(&lab, ENROL, &[("ttl", "3600")]).await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
    assert!(!answer.body.contains("paapeos-agent join"));
}

#[test]
fn the_server_address_prefers_the_configuration_then_the_request() {
    use crate::controllers::actions::server_url;
    let headers = |pairs: &[(&'static str, &'static str)]| {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, HeaderValue::from_static(value));
        }
        map
    };
    assert_eq!(
        server_url(&headers(&[("host", "192.0.2.10:8080")]), None).as_deref(),
        Some("http://192.0.2.10:8080")
    );
    assert_eq!(
        server_url(
            &headers(&[("host", "lab.example.org"), ("x-forwarded-proto", "https")]),
            None
        )
        .as_deref(),
        Some("https://lab.example.org")
    );
    assert_eq!(
        server_url(&headers(&[("host", "[2001:db8::1]:8080")]), None).as_deref(),
        Some("http://[2001:db8::1]:8080")
    );
    // A scheme a proxy should never send falls back to http.
    assert_eq!(
        server_url(
            &headers(&[
                ("host", "lab.example.org"),
                ("x-forwarded-proto", "javascript")
            ]),
            None
        )
        .as_deref(),
        Some("http://lab.example.org")
    );
    for host in ["", "-lab", ".lab", "lab example", "lab$(id)", "lab/../x"] {
        let mut map = HeaderMap::new();
        map.insert("host", HeaderValue::from_str(host).unwrap());
        assert_eq!(server_url(&map, None), None, "{host:?}");
    }
    assert_eq!(server_url(&HeaderMap::new(), None), None);
    // The configured public address needs no request headers and cannot be
    // replaced by a forged Host or proxy scheme.
    assert_eq!(
        server_url(
            &headers(&[("host", "lab$(id)"), ("x-forwarded-proto", "http")]),
            Some("https://paapeos.example.org/lab/")
        )
        .as_deref(),
        Some("https://paapeos.example.org/lab")
    );
}

#[tokio::test]
async fn the_phone_page_works_signed_out_and_holds_no_token() {
    let lab = lab_with_public(true, "1.2.3", Some("https://paapeos.example.org"));
    let page = call(
        &lab,
        "GET",
        "/pool/phone?token=paapeos_enrol_0123456789abcdef",
        &[],
        "",
    )
    .await;
    assert_eq!(page.status, StatusCode::OK);
    assert_eq!(page.headers[header::REFERRER_POLICY], "no-referrer");
    assert!(!page.body.contains("paapeos_enrol_"));
    assert!(page.body.contains("PAAPEOS_ENROLMENT_TOKEN="));
    assert!(page.body.contains("&lt;token&gt;"));
    assert!(page.body.contains("https://paapeos.example.org/install"));
    assert!(page.body.contains("data-phone=\"\""));
    assert!(page.body.contains("disabled"));
    // Choosing a language or a theme comes back here all the same.
    assert_eq!(
        page.body.matches("referrerpolicy=\"same-origin\"").count(),
        6
    );
    // The apps open beside the page, which holds the token only in its tab.
    assert_eq!(page.body.matches("https://f-droid.org/").count(), 3);
    assert_eq!(page.body.matches("target=\"_blank\"").count(), 3);

    // Without a release to install from, the line is the one by hand.
    let lab = lab_with_public(false, "1.2.3", Some("https://paapeos.example.org"));
    let page = call(&lab, "GET", "/pool/phone", &[], "").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("./paapeos-agent install --url"));
    assert!(!page.body.contains("/install&#39;"));

    let script = call(&lab, "GET", "/assets/pwa.js", &[], "").await.body;
    for part in [
        "[data-phone]",
        "window.location.hash",
        "history.replaceState",
        "paapeos_enrol_",
        ".replace(\"<token>\", token)",
    ] {
        assert!(script.contains(part), "{part}");
    }
}
