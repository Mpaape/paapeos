//! Certificates and reach end to end (ADR 33): the real `paaped` binary
//! reads a fake Kubernetes API (ingresses, services, network policies) and
//! a fake cert-manager through the real adapters, compares what each
//! service is declared to reach with what is published, serves the
//! house's authority to devices, and applies a reach: shown first, written,
//! checked, and undone by itself when the service stops answering.

mod support;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{Method, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use paapeos_client::{Called, Client, ClientConfig, ClientError};
use paapeos_core::api::actions::{CallRequest, OperationState};
use paapeos_core::exposure::certs::{fingerprint, Constraint};
use paapeos_core::exposure::reach::{Finding, Reach, Unknown};
use paapeos_core::model::AuditOutcome;
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex};
use support::{toml_string, Lab, LabOptions, TempDir};

/// The fake cluster: its network policies and the allow-list annotation of
/// the one ingress, and whether a policy breaks the service.
struct Cluster {
    authority: String,
    policies: Mutex<Map<String, Value>>,
    allow_list: Mutex<Option<String>>,
    /// Whether the allow-list carries paapeOS's marker.
    owned: Mutex<bool>,
    /// The ingress class.
    class: &'static str,
    breaks: bool,
    broken: Arc<Mutex<bool>>,
    writes: Mutex<Vec<String>>,
}

impl Cluster {
    fn ingress(&self) -> Value {
        let mut annotations = Map::new();
        if let Some(list) = self.allow_list.lock().unwrap().clone() {
            annotations.insert(
                "nginx.ingress.kubernetes.io/whitelist-source-range".into(),
                json!(list),
            );
        }
        if *self.owned.lock().unwrap() {
            annotations.insert("paapeos.org/allow-list".into(), json!("managed"));
        }
        json!({
            "metadata": {"namespace": "media", "name": "player", "annotations": annotations},
            "spec": {"ingressClassName": self.class, "rules": [{"host": "127.0.0.1",
                "http": {"paths": [{"backend": {"service": {"name": "player"}}}]}}]},
            "status": {"loadBalancer": {"ingress": [{"ip": "127.0.0.1"}]}}
        })
    }
}

fn list(items: Value) -> Json<Value> {
    Json(json!({ "items": items, "metadata": {} }))
}

async fn kube(
    State(cluster): State<Arc<Cluster>>,
    method: Method,
    uri: Uri,
    body: Bytes,
) -> impl IntoResponse {
    let path = uri.path().to_string();
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if method != Method::GET {
        cluster
            .writes
            .lock()
            .unwrap()
            .push(format!("{method} {path}"));
    }
    let policy_prefix = "/apis/networking.k8s.io/v1/namespaces/media/networkpolicies";
    match (method.as_str(), path.as_str()) {
        ("GET", "/apis/networking.k8s.io/v1/ingresses") => {
            list(json!([cluster.ingress()])).into_response()
        }
        ("GET", "/apis/networking.k8s.io/v1/namespaces/media/ingresses/player") => {
            Json(cluster.ingress()).into_response()
        }
        ("GET", "/api/v1/services") => list(json!([{
            "metadata": {"namespace": "ingress", "name": "controller"},
            "spec": {"type": "LoadBalancer", "externalTrafficPolicy": "Local",
                "ports": [{"port": 443}]},
            "status": {"loadBalancer": {"ingress": [{"ip": "127.0.0.1"}]}}
        }]))
        .into_response(),
        ("GET", "/api/v1/namespaces/media/services/player") => Json(json!({
            "metadata": {"namespace": "media", "name": "player"},
            "spec": {"type": "ClusterIP", "selector": {"app": "player"},
                "ports": [{"port": 80, "targetPort": 8080, "protocol": "TCP"}]}
        }))
        .into_response(),
        ("PATCH", "/apis/networking.k8s.io/v1/namespaces/media/ingresses/player") => {
            let value = body
                .pointer(
                    "/metadata/annotations/nginx.ingress.kubernetes.io~1whitelist-source-range",
                )
                .and_then(Value::as_str)
                .map(str::to_string);
            *cluster.owned.lock().unwrap() = body
                .pointer("/metadata/annotations/paapeos.org~1allow-list")
                .is_some_and(|v| !v.is_null());
            *cluster.allow_list.lock().unwrap() = value;
            Json(json!({})).into_response()
        }
        ("POST", p) if p == policy_prefix => {
            let name = body
                .pointer("/metadata/name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            cluster.policies.lock().unwrap().insert(name, body.clone());
            if cluster.breaks {
                *cluster.broken.lock().unwrap() = true;
            }
            (StatusCode::CREATED, Json(body)).into_response()
        }
        (verb, p) if p.starts_with(&format!("{policy_prefix}/")) => {
            let name = p.rsplit('/').next().unwrap_or_default().to_string();
            let mut policies = cluster.policies.lock().unwrap();
            match verb {
                "GET" => match policies.get(&name) {
                    Some(policy) => Json(policy.clone()).into_response(),
                    None => {
                        (StatusCode::NOT_FOUND, Json(json!({"kind": "Status"}))).into_response()
                    }
                },
                "DELETE" => {
                    policies.remove(&name);
                    *cluster.broken.lock().unwrap() = false;
                    Json(json!({"kind": "Status"})).into_response()
                }
                _ => {
                    policies.insert(name, body.clone());
                    Json(body).into_response()
                }
            }
        }
        ("GET", "/apis/cert-manager.io/v1/clusterissuers") => list(json!([{
            "metadata": {"name": "house"},
            "spec": {"ca": {"secretName": "house-ca"}},
            "status": {"conditions": [{"type": "Ready", "status": "True"}]}
        }]))
        .into_response(),
        ("GET", "/apis/cert-manager.io/v1/issuers") => list(json!([])).into_response(),
        ("GET", "/apis/cert-manager.io/v1/certificates") => list(json!([{
            "metadata": {"namespace": "media", "name": "player"},
            "spec": {"dnsNames": ["player.home.example.org"], "issuerRef": {"name": "house"}},
            "status": {"notAfter": "2020-01-01T00:00:00Z",
                "conditions": [{"type": "Ready", "status": "True"}]}
        }]))
        .into_response(),
        ("GET", "/api/v1/namespaces/trust/configmaps/house") => {
            Json(json!({ "data": { "ca.crt": cluster.authority } })).into_response()
        }
        // Secrets are never asked for: a request for one fails the test.
        (_, p) if p.contains("/secrets") => {
            cluster.writes.lock().unwrap().push(format!("SECRET {p}"));
            StatusCode::FORBIDDEN.into_response()
        }
        ("GET", _) => list(json!([])).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn page(State(broken): State<Arc<Mutex<bool>>>) -> impl IntoResponse {
    if *broken.lock().unwrap() {
        // What a network policy that cut the proxy off looks like.
        return StatusCode::BAD_GATEWAY.into_response();
    }
    (
        [("content-type", "text/html")],
        "<title>Player</title><form><input type=\"password\"></form>",
    )
        .into_response()
}

async fn serve(router: Router) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    port
}

fn authority() -> (String, Vec<u8>) {
    use rcgen::{
        BasicConstraints, CertificateParams, CidrSubnet, DnType, GeneralSubtree, IsCa, KeyPair,
        NameConstraints,
    };
    let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
    params
        .distinguished_name
        .push(DnType::CommonName, "House authority");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.name_constraints = Some(NameConstraints {
        permitted_subtrees: vec![
            GeneralSubtree::DnsName("home.example.org".into()),
            GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix([127, 0, 0, 0], 8)),
        ],
        excluded_subtrees: vec![GeneralSubtree::IpAddress(CidrSubnet::from_v6_prefix(
            [0; 16], 0,
        ))],
    });
    let certificate = params.self_signed(&KeyPair::generate().unwrap()).unwrap();
    (certificate.pem(), certificate.der().to_vec())
}

struct House {
    lab: Lab,
    cluster: Arc<Cluster>,
    der: Vec<u8>,
    _secrets: TempDir,
}

async fn house(tag: &str, breaks: bool) -> House {
    house_with(tag, breaks, "nginx", None).await
}

async fn house_with(
    tag: &str,
    breaks: bool,
    class: &'static str,
    foreign_list: Option<&str>,
) -> House {
    house_beside(tag, breaks, class, foreign_list, "").await
}

/// The same with more services: `beside`, in TOML.
async fn house_beside(
    tag: &str,
    breaks: bool,
    class: &'static str,
    foreign_list: Option<&str>,
    beside: &str,
) -> House {
    let (pem, der) = authority();
    let broken = Arc::new(Mutex::new(false));
    let cluster = Arc::new(Cluster {
        authority: pem,
        policies: Mutex::default(),
        allow_list: Mutex::new(foreign_list.map(str::to_string)),
        owned: Mutex::new(false),
        class,
        breaks,
        broken: broken.clone(),
        writes: Mutex::default(),
    });
    let kube_port = serve(Router::new().fallback(kube).with_state(cluster.clone())).await;
    let player_port = serve(Router::new().route("/", get(page)).with_state(broken)).await;
    let secrets = TempDir::new("security-secrets");
    let token = secrets.path().join("kube-token");
    std::fs::write(&token, "a-service-account-token\n").unwrap();
    let token = toml_string(&token.display().to_string());
    let extra = format!(
        r#"
[[services]]
id = "cluster"
adapter = "kubernetes"
url = "http://127.0.0.1:{kube_port}"
token_file = {token}

[[services]]
id = "certificates"
adapter = "cert-manager"
url = "http://127.0.0.1:{kube_port}"
token_file = {token}
[services.options]
authority_config_map = "trust/house/ca.crt"

[[services]]
id = "player"
adapter = "web"
url = "http://127.0.0.1:{player_port}/"
{beside}
[exposure]
house_domains = ["home.example.org"]
house_networks = ["127.0.0.0/8"]
apply = true
"#
    );
    let lab = Lab::start_with(
        tag,
        LabOptions {
            extra,
            public_url: true,
            ..LabOptions::default()
        },
    )
    .await;
    House {
        lab,
        cluster,
        der,
        _secrets: secrets,
    }
}

fn args(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

async fn call(
    client: &Client,
    id: &str,
    value: Value,
    dry_run: bool,
) -> Result<Called, ClientError> {
    client
        .call_action(
            id,
            &CallRequest {
                arguments: args(value),
                dry_run,
            },
            None,
        )
        .await
}

/// A `cloudflared` and a frp client, as their sources write their answers.
async fn tunnel(uri: Uri) -> impl IntoResponse {
    let rule = |hostname: &str, service: &str| json!({"hostname": hostname, "path": null, "service": service, "originRequest": {}});
    match uri.path() {
        "/config" => Json(json!({"version": 1, "config": {"ingress": [
            rule("wiki.example.org", "http://192.0.2.10:3000"),
            rule("photos.example.org", "http://localhost:9000"),
            rule("", "http_status:404"),
        ]}}))
        .into_response(),
        "/api/status" => Json(json!({"http": [{
            "name": "notes", "type": "http", "status": "running", "err": "",
            "local_addr": "192.0.2.11:8080", "plugin": "", "remote_addr": "notes.example.org"
        }]}))
        .into_response(),
        // A metrics server that answers something else.
        "/other/config" => Json(json!({"status": "ok"})).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tunnel_to_a_service_of_the_house_is_published_beyond() {
    let port = serve(Router::new().fallback(tunnel)).await;
    let web = |id: &str, address: &str| {
        format!("[[services]]\nid = \"{id}\"\nadapter = \"web\"\nurl = \"http://{address}/\"\n")
    };
    let extra = format!(
        r#"
[[services]]
id = "cloudflare"
adapter = "cloudflared"
url = "http://127.0.0.1:{port}"
[services.options]
machine = "192.0.2.12"

[[services]]
id = "frp"
adapter = "frp"
url = "http://127.0.0.1:{port}"

[[services]]
id = "other"
adapter = "cloudflared"
url = "http://127.0.0.1:{port}/other"

{}{}{}{}
[exposure]
house_networks = ["192.0.2.0/24"]
probe = false
"#,
        web("wiki", "192.0.2.10:3000"),
        web("photos", "192.0.2.12:9000"),
        web("notes", "192.0.2.11:8080"),
        web("printer", "192.0.2.13:631"),
    );
    let lab = Lab::start_with(
        "security-tunnels",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;

    let view = lab.viewer.security().await.unwrap();
    for (id, route) in [
        ("wiki", "wiki.example.org"),
        // By the daemon's machine, which calls it `localhost`.
        ("photos", "photos.example.org"),
        ("notes", "notes"),
    ] {
        let service = view.reach.service(id).unwrap();
        assert_eq!(service.declared, Reach::House);
        assert_eq!(service.observed, Some(Reach::Internet), "{service:?}");
        let beyond = Finding::PublishedBeyond {
            via: "tunnel".into(),
            name: route.into(),
            reach: Reach::Internet,
        };
        assert!(service.findings.contains(&beyond), "{service:?}");
    }
    // No tunnel leads to it, and the daemon that answered something else is
    // not read as publishing nothing.
    let printer = view.reach.service("printer").unwrap();
    assert!(printer.routes.is_empty(), "{printer:?}");
    assert!(
        printer
            .unknown
            .iter()
            .any(|u| matches!(u, Unknown::RoutesUnreadable { source, .. } if source == "other")),
        "{printer:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_house_is_compared_its_authority_served_and_a_reach_applied() {
    let house = house("security", false).await;
    let lab = &house.lab;

    // What is published is compared with what is declared.
    let view = lab.viewer.security().await.unwrap();
    let player = view.reach.service("player").unwrap();
    assert_eq!(player.declared, Reach::House);
    assert_eq!(player.observed, Some(Reach::House), "{player:?}");
    assert_eq!(player.routes.len(), 1);
    assert_eq!(player.routes[0].client_address, Some(true));
    // The house's authority is limited to the house, and the expired
    // certificate is something to look at.
    let authority = view.certificates.authority.clone().unwrap();
    assert_eq!(authority.fingerprint, fingerprint(&house.der));
    assert_eq!(view.certificates.constraint, Some(Constraint::Limited));
    assert!(view
        .concerns
        .iter()
        .any(|c| serde_json::to_string(c).unwrap().contains("\"expired\"")));
    // The screen says it in one sentence.
    let screen = lab
        .viewer
        .screen(paapeos_core::model::Module::Security)
        .await
        .unwrap();
    assert!(serde_json::to_string(&screen)
        .unwrap()
        .contains("to look at"));

    // A device that is not signed in fetches the authority, and its
    // fingerprint matches what the signed-in session gives.
    let anonymous = Client::new(ClientConfig::new(&lab.url()).unwrap()).unwrap();
    let given = anonymous.trust().await.unwrap();
    assert_eq!(given.fingerprint, authority.fingerprint);
    assert!(!given.pem.contains("PRIVATE"));
    let web = reqwest::Client::new();
    let profile = web
        .get(format!("{}/trust/house.mobileconfig", lab.url()))
        .send()
        .await
        .unwrap();
    assert_eq!(profile.status(), 200);
    assert!(profile
        .text()
        .await
        .unwrap()
        .contains("com.apple.security.root"));
    let page = web
        .get(format!("{}/trust", lab.url()))
        .header("user-agent", "Mozilla/5.0 (Linux; Android 15)")
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), 200);
    let page = page.text().await.unwrap();
    assert!(page.contains(&authority.fingerprint));
    // A visitor who is not signed in sees one card, not the lab's sections.
    assert!(!page.contains("Infrastructure"), "the navigation is drawn");

    // A viewer declares nothing.
    let refused = call(
        &lab.viewer,
        "exposure_declare",
        json!({"service": "player", "reach": "internet", "reason": "x", "confirm": true}),
        false,
    )
    .await;
    assert!(refused.is_err());
    // Opening without confirm is refused; with it, a reason and the page's
    // own sign-in, it is recorded.
    assert!(call(
        &lab.operator,
        "exposure_declare",
        json!({"service": "player", "reach": "internet", "reason": "family"}),
        false,
    )
    .await
    .is_err());
    let Called::Ran(opened) = call(
        &lab.operator,
        "exposure_declare",
        json!({"service": "player", "reach": "vpn", "reason": "phones on the VPN", "days": 7, "confirm": true}),
        false,
    )
    .await
    .unwrap() else {
        panic!("ran");
    };
    assert_eq!(opened.operation.state, OperationState::Succeeded);
    let view = lab.viewer.security().await.unwrap();
    let declared = view.reach.service("player").unwrap();
    assert_eq!(declared.declared, Reach::Vpn);
    assert!(declared.declaration.as_ref().unwrap().until.is_some());
    // Back to the house.
    call(
        &lab.operator,
        "exposure_declare",
        json!({"service": "player", "reach": "house"}),
        false,
    )
    .await
    .unwrap();

    // Applying: the exact change first, and nothing is written.
    let Called::DryRun(dry) = call(
        &lab.operator,
        "exposure_apply",
        json!({"service": "player"}),
        true,
    )
    .await
    .unwrap() else {
        panic!("a dry run");
    };
    assert!(dry.would_run, "{dry:?}");
    let shown = serde_json::to_string(&dry.plan).unwrap();
    assert!(
        shown.contains("NetworkPolicy media/paapeos-reach-player"),
        "{shown}"
    );
    assert!(shown.contains("Ingress media/player"));
    assert!(house.cluster.writes.lock().unwrap().is_empty());
    // Then written, and the service still answers.
    let Called::Ran(applied) = call(
        &lab.operator,
        "exposure_apply",
        json!({"service": "player", "confirm": true}),
        false,
    )
    .await
    .unwrap() else {
        panic!("ran");
    };
    assert_eq!(
        applied.operation.state,
        OperationState::Succeeded,
        "{applied:?}"
    );
    assert_eq!(
        house.cluster.allow_list.lock().unwrap().as_deref(),
        Some("127.0.0.0/8")
    );
    let policy = house.cluster.policies.lock().unwrap()["paapeos-reach-player"].clone();
    assert_eq!(
        policy.pointer("/spec/ingress/0/ports/0/port"),
        Some(&json!(8080)),
        "only the service's own port: {policy}"
    );
    assert!(*house.cluster.owned.lock().unwrap());
    // Applied twice, nothing changes: the list is paapeOS's own now.
    let Called::DryRun(again) = call(
        &lab.operator,
        "exposure_apply",
        json!({"service": "player"}),
        true,
    )
    .await
    .unwrap() else {
        panic!("a dry run");
    };
    assert!(!again.would_run, "{again:?}");
    let writes = house.cluster.writes.lock().unwrap().clone();
    assert!(
        writes.iter().all(|w| !w.starts_with("SECRET")),
        "{writes:?}"
    );
    let audit = lab.audit().await;
    assert!(audit
        .iter()
        .any(|e| e.action == "exposure.apply" && e.outcome == AuditOutcome::Succeeded));
    assert!(audit.iter().any(|e| e.action == "exposure.declare"
        && e.actor != "viewer"
        && e.outcome == AuditOutcome::Succeeded));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_apply_that_breaks_the_service_is_undone_by_itself() {
    let house = house("security-undo", true).await;
    let lab = &house.lab;
    let Called::Ran(answer) = call(
        &lab.operator,
        "exposure_apply",
        json!({"service": "player", "confirm": true}),
        false,
    )
    .await
    .unwrap() else {
        panic!("ran");
    };
    assert_eq!(answer.operation.state, OperationState::Failed, "{answer:?}");
    assert!(answer
        .operation
        .detail
        .as_deref()
        .unwrap()
        .contains("undone"));
    // Everything is as it was: no policy, no allow-list, the page answers.
    assert!(house.cluster.policies.lock().unwrap().is_empty());
    assert_eq!(*house.cluster.allow_list.lock().unwrap(), None);
    assert!(!*house.cluster.broken.lock().unwrap());
    let audit = lab.audit().await;
    assert!(audit
        .iter()
        .any(|e| e.action == "exposure.undo" && e.outcome == AuditOutcome::Succeeded));
    assert!(audit
        .iter()
        .any(|e| e.action == "exposure.apply" && matches!(e.outcome, AuditOutcome::Failed(_))));
}

/// The name of the refusal, for programs; the reason beside it is a
/// sentence for people.
async fn refused_with(house: &House) -> String {
    let Called::DryRun(dry) = call(
        &house.lab.operator,
        "exposure_apply",
        json!({"service": "player"}),
        true,
    )
    .await
    .unwrap() else {
        panic!("a dry run");
    };
    assert!(!dry.would_run, "{dry:?}");
    let plan = dry.plan.unwrap();
    let slug = plan["refusal"]["refusal"].as_str().unwrap().to_string();
    assert!(!dry.reason.contains(&slug), "{}", dry.reason);
    assert!(dry.reason.ends_with('.'), "{}", dry.reason);
    slug
}

/// The proxy that answers is not closed while the service may stay open
/// through a tunnel that does not, and the person reads that in their
/// language.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tunnel_that_does_not_answer_refuses_an_apply() {
    // A port nobody listens on: bound, then let go.
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let beside = format!(
        "\n[[services]]\nid = \"tunnel\"\nadapter = \"cloudflared\"\n\
         url = \"http://127.0.0.1:{port}\"\n"
    );
    let house = house_beside("security-silent", false, "nginx", None, &beside).await;
    assert_eq!(refused_with(&house).await, "routes_not_known");
    let spanish = Client::new(
        ClientConfig::new(&house.lab.url())
            .unwrap()
            .with_token(support::OPERATOR_TOKEN)
            .with_lang(paapeos_core::presentation::i18n::Lang::Es),
    )
    .unwrap();
    let refused = call(
        &spanish,
        "exposure_apply",
        json!({"service": "player", "confirm": true}),
        false,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        refused.contains("No se conocen todas las entradas a este servicio"),
        "{refused}"
    );
    assert!(house.cluster.writes.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_allow_list_the_owner_wrote_is_never_changed() {
    let house = house_with("security-foreign", false, "nginx", Some("10.0.0.0/8")).await;
    assert_eq!(refused_with(&house).await, "not_ours");
    let refused = call(
        &house.lab.operator,
        "exposure_apply",
        json!({"service": "player", "confirm": true}),
        false,
    )
    .await;
    assert!(refused.is_err());
    assert!(house.cluster.writes.lock().unwrap().is_empty());
    assert_eq!(
        house.cluster.allow_list.lock().unwrap().as_deref(),
        Some("10.0.0.0/8")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_proxy_whose_allow_list_paapeos_cannot_write_is_refused() {
    let house = house_with("security-traefik", false, "traefik", Some("127.0.0.0/8")).await;
    // The annotation means nothing to this proxy: it narrows nothing.
    let view = house.lab.viewer.security().await.unwrap();
    assert!(view.reach.service("player").unwrap().routes[0]
        .allow_list
        .is_empty());
    assert_eq!(refused_with(&house).await, "proxy_not_supported");
    assert!(house.cluster.writes.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_profile_is_served_signed_and_unsigned_when_it_cannot_be() {
    let (house, der) = authority();
    let files = TempDir::new("security-profile");
    let path = |name: &str| files.path().join(name);
    // A certificate for the signature, from an authority of its own.
    let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let key = rcgen::KeyPair::generate().unwrap();
    let issuer = rcgen::CertifiedIssuer::self_signed(params, key).unwrap();
    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(vec!["home.example.org".into()]).unwrap();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "Who signs");
    let signer = params.signed_by(&key, &issuer).unwrap();
    let secret = key.serialize_pem();
    std::fs::write(path("house.pem"), house).unwrap();
    std::fs::write(path("signer.pem"), signer.pem()).unwrap();
    std::fs::write(path("signer.key"), &secret).unwrap();
    let file = |name: &str| toml_string(&path(name).display().to_string());
    let mut lab = Lab::start_with(
        "security-profile",
        LabOptions {
            extra: format!(
                r#"
[[services]]
id = "house-ca"
adapter = "certificate-files"
[services.options]
authority_file = {}

[exposure]
profile_certificate = {}
profile_key = {}
"#,
                file("house.pem"),
                file("signer.pem"),
                file("signer.key")
            ),
            ..LabOptions::default()
        },
    )
    .await;

    let web = reqwest::Client::new();
    let url = lab.url();
    let get = async |path: &str| {
        let answer = web.get(format!("{url}{path}")).send().await.unwrap();
        assert_eq!(answer.status(), 200);
        assert!(
            path != "/trust/house.mobileconfig"
                || answer.headers()["content-type"] == "application/x-apple-aspen-config"
        );
        answer.bytes().await.unwrap().to_vec()
    };
    let holds = |bytes: &[u8], part: &[u8]| bytes.windows(part.len()).any(|w| w == part);

    // Signed: DER with the whole profile inside and the signer's
    // certificate beside it.
    let signed = get("/trust/house.mobileconfig").await;
    assert_eq!(signed[0], 0x30);
    let print = fingerprint(&der);
    assert!(holds(&signed, b"com.apple.security.root"));
    assert!(holds(&signed, print.as_bytes()));
    assert!(holds(&signed, signer.der()));
    let page = String::from_utf8(get("/trust").await).unwrap();
    assert!(page.contains("Who signs") && page.contains(&print));
    let view = lab.viewer.security().await.unwrap();
    let by = view.certificates.profile.ready().unwrap();
    assert!(by.subject.contains("Who signs"));
    let said = serde_json::to_string(&view).unwrap();

    // The key is another one's from now on. What was signed is served for an
    // hour; made again, it is the profile alone, which is what was inside,
    // and the key nowhere.
    let other = rcgen::KeyPair::generate().unwrap().serialize_pem();
    std::fs::write(path("signer.key"), &other).unwrap();
    assert_eq!(get("/trust/house.mobileconfig").await, signed);
    lab.restart().await;
    let plain = get("/trust/house.mobileconfig").await;
    assert!(plain.starts_with(b"<?xml"));
    assert!(holds(&signed, &plain));
    for key in [&secret, &other] {
        let line = key.lines().nth(1).unwrap();
        assert!(!page.contains(line) && !said.contains(line));
    }
}

/// What a browser on another device sees when it opens `path` of `lab` over
/// http, through a proxy that says so.
async fn opened_over_http(lab: &Lab, path: &str) -> reqwest::Response {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(format!("{}{path}", lab.url()))
        .header("x-forwarded-proto", "http")
        .header("accept", "text/html")
        .header("user-agent", "Mozilla/5.0 (Linux; Android 15) Chrome/143.0")
        .send()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_opened_over_http_goes_to_https_or_to_the_certificate_first() {
    const AT: &str = "https://paapeos.home.example.org";
    let at = format!("public_url = \"{AT}\"");
    let server = |extra: String| LabOptions {
        extra,
        server: at.clone(),
        ..LabOptions::default()
    };
    let public = Lab::start_with("http-to-https", server(String::new())).await;
    let sent = opened_over_http(&public, "/login?next=/apps").await;
    assert_eq!(sent.status(), 308);
    assert_eq!(sent.headers()["location"], format!("{AT}/login?next=/apps"));
    // What a program sends is refused, and never sent on.
    let refused = reqwest::Client::new()
        .get(format!("{}/api/v1/whoami", public.url()))
        .header("x-forwarded-proto", "http")
        .bearer_auth(support::OPERATOR_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
    let refused: Value = refused.json().await.unwrap();
    assert_eq!(refused["kind"], "https_required");
    drop(public);

    let (pem, der) = authority();
    let files = TempDir::new("http-certificate");
    let file = files.path().join("authority.pem");
    std::fs::write(&file, &pem).unwrap();
    let own = Lab::start_with(
        "http-certificate",
        server(format!(
            "[[services]]\nid = \"authority\"\nadapter = \"certificate-files\"\n\
             [services.options]\nauthority_file = {}\n",
            toml_string(&file.display().to_string())
        )),
    )
    .await;
    let page = opened_over_http(&own, "/login?next=/apps").await;
    assert_eq!(page.status(), 200);
    assert!(!page.headers().contains_key("set-cookie"));
    let page = page.text().await.unwrap();
    assert!(page.contains("Certificate not recognised"), "{page}");
    assert!(!page.contains("<form") && !page.contains(&fingerprint(&der)));
    // The certificate itself, and the profile, are taken from there.
    let certificate = opened_over_http(&own, "/trust/house.crt").await;
    // The PEM writer uses CRLF on Windows. The downloaded certificate uses LF.
    let received = certificate.text().await.unwrap();
    assert_eq!(received.trim(), pem.replace("\r\n", "\n").trim());
    let profile = opened_over_http(&own, "/trust/house.mobileconfig").await;
    assert_eq!(
        profile.headers()["content-type"],
        "application/x-apple-aspen-config"
    );
}
