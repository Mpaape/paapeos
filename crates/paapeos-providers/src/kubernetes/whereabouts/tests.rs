//! Lists as the API server answers them, cut to the fields that are read.
use super::*;
use crate::kubernetes::KubernetesSettings;
use paapeos_core::ports::ClusterProvider;
use paapeos_core::whereabouts::{Clues, Found};
use serde_json::json;
use std::sync::{Arc, Mutex};

fn pod(name: &str, app: &str, node: usize, status: Value) -> Value {
    let mut status = status;
    status["hostIP"] = json!(format!("192.0.2.1{node}"));
    status["hostIPs"] = json!([{"ip": format!("192.0.2.1{node}")}]);
    json!({
        "metadata": {
            "name": name, "namespace": "media", "labels": {"app": app},
            "ownerReferences": [{"apiVersion": "apps/v1", "kind": "ReplicaSet",
                "name": format!("{app}-5d9c"), "uid": format!("set-{app}"), "controller": true}],
        },
        "spec": {"nodeName": format!("rack-{node}")},
        "status": status,
    })
}

fn running(ip: &str) -> Value {
    json!({"phase": "Running", "podIP": ip, "podIPs": [{"ip": ip}]})
}

fn set(app: &str) -> Value {
    json!({"metadata": {"name": format!("{app}-5d9c"), "namespace": "media",
        "uid": format!("set-{app}"),
        "ownerReferences": [{"kind": "Deployment", "name": app, "controller": true}]}})
}

fn wiki() -> Value {
    json!({
        "metadata": {"name": "wiki", "namespace": "media"},
        "spec": {"type": "ClusterIP", "clusterIP": "198.51.100.70",
            "clusterIPs": ["198.51.100.70"], "selector": {"app": "wiki"},
            "ports": [{"name": "http", "port": 3000, "protocol": "TCP", "targetPort": "http"}]},
        "status": {"loadBalancer": {}},
    })
}

/// A service whose endpoint somebody writes by hand.
fn nas() -> Value {
    json!({
        "metadata": {"name": "nas", "namespace": "media"},
        "spec": {"type": "ClusterIP", "clusterIP": "198.51.100.71",
            "clusterIPs": ["198.51.100.71"],
            "ports": [{"port": 8096, "protocol": "TCP", "targetPort": 8096}]},
        "status": {"loadBalancer": {}},
    })
}

fn slice() -> Value {
    json!({
        "metadata": {"name": "nas-1", "namespace": "media",
            "labels": {"kubernetes.io/service-name": "nas"}},
        "addressType": "IPv4",
        "endpoints": [{"addresses": ["192.0.2.30"], "conditions": {"ready": true}}],
        "ports": [{"name": "", "port": 8096, "protocol": "TCP"}],
    })
}

fn ingress() -> Value {
    json!({
        "metadata": {"name": "media", "namespace": "media"},
        "spec": {
            "ingressClassName": "traefik",
            "tls": [{"hosts": ["wiki.example.org"], "secretName": "wiki-tls"}],
            "rules": [
                {"host": "wiki.example.org", "http": {"paths": [
                    {"path": "/", "pathType": "Prefix",
                     "backend": {"service": {"name": "wiki", "port": {"name": "http"}}}}]}},
                {"host": "films.example.org", "http": {"paths": [
                    {"path": "/", "pathType": "Prefix",
                     "backend": {"service": {"name": "nas", "port": {"number": 8096}}}}]}},
            ],
        },
        "status": {"loadBalancer": {"ingress": [{"ip": "192.0.2.50"}]}},
    })
}

fn found(pods: &[Value], slices: &[Value], url: &str) -> Found {
    let services = [wiki(), nas()];
    let seen = seen(pods, &services, &[ingress()], &[set("wiki")], slices);
    let mut clues = Clues::default();
    clues.declared("store", Some("192.0.2.30".parse().unwrap()));
    clues.cluster("cluster", vec!["rack-1".into(), "rack-2".into()], seen);
    clues.at(Some(url), None)
}

const WIKI: &str = "http://wiki.media.svc:3000";

#[test]
fn a_pod_that_moves_is_followed_to_its_new_machine() {
    let before = [pod("wiki-5d9c-a", "wiki", 1, running("198.51.100.9"))];
    let at = found(&before, &[], WIKI);
    assert_eq!(at.machines, ["rack-1"]);
    assert_eq!(at.opens.as_deref(), Some("https://wiki.example.org"));
    // Evicted: the old one is still listed, with its machine, for a while.
    let mut leaving = before[0].clone();
    leaving["metadata"]["deletionTimestamp"] = json!("2026-12-30T10:00:00Z");
    let evicted = pod(
        "wiki-5d9c-b",
        "wiki",
        1,
        json!({"phase": "Failed", "reason": "Evicted"}),
    );
    let new = pod("wiki-5d9c-c", "wiki", 2, running("198.51.100.17"));
    for url in [
        WIKI,
        "https://wiki.example.org/start",
        "http://198.51.100.70:3000",
    ] {
        let after = [leaving.clone(), evicted.clone(), new.clone()];
        assert_eq!(found(&after, &[], url).machines, ["rack-2"], "{url}");
    }
    // Between the two it runs nowhere, and nobody says that it does.
    let mut waiting = pod("wiki-5d9c-c", "wiki", 2, json!({"phase": "Pending"}));
    waiting["spec"] = json!({});
    assert!(found(&[leaving, waiting], &[], WIKI).machines.is_empty());
}

#[test]
fn two_replicas_are_on_two_machines() {
    let pods = [
        pod("wiki-5d9c-a", "wiki", 2, running("198.51.100.9")),
        pod("wiki-5d9c-b", "wiki", 1, running("198.51.100.17")),
        pod("other-1", "other", 3, running("198.51.100.18")),
    ];
    assert_eq!(found(&pods, &[], WIKI).machines, ["rack-1", "rack-2"]);
    let seen = seen(&pods, &[wiki()], &[], &[set("wiki")], &[]);
    let workloads: Vec<&String> = seen.programs[0].workloads.iter().collect();
    assert_eq!(workloads, ["Deployment/media/wiki"]);
}

#[test]
fn a_service_without_a_selector_is_where_it_sends() {
    let pods = [pod("wiki-5d9c-a", "wiki", 1, running("198.51.100.9"))];
    for url in ["http://nas.media.svc:8096", "http://films.example.org"] {
        assert_eq!(found(&pods, &[slice()], url).machines, ["store"], "{url}");
        // Without the slices nobody says where it leads.
        assert!(found(&pods, &[], url).machines.is_empty(), "{url}");
    }
    let named = json!({"metadata": {"name": "nas", "namespace": "media"},
        "spec": {"type": "ExternalName", "externalName": "store.example.org"}});
    let seen = seen(&[], &[named], &[], &[], &[]);
    assert_eq!(seen.programs[0].outside, ["store.example.org"]);
}

#[test]
fn a_host_without_paths_leads_to_the_default_service() {
    let route = json!({"metadata": {"name": "all", "namespace": "media"}, "spec": {
    "defaultBackend": {"service": {"name": "wiki", "port": {"number": 3000}}},
    "rules": [
        {"host": "Any.example.org"},
        {"host": "api.example.org", "http": {"paths": [{"path": "/v1", "pathType": "Exact",
            "backend": {"service": {"name": "nas", "port": {"number": 8096}}}}]}},
    ]}});
    let of = |name| -> Vec<String> {
        let all = fronts(&route, name, &Value::Null);
        all.map(|one| one.host + &one.path).collect()
    };
    assert_eq!(of("wiki"), ["any.example.org/"]);
    assert_eq!(of("nas"), ["api.example.org/v1"]);
}

type Asked = Arc<Mutex<Vec<String>>>;

/// The API server, whose role grants the slices or not.
async fn serve(files: &tempfile::TempDir, grants: bool, endpoints: bool) -> (Kubernetes, Asked) {
    use axum::http::{StatusCode, Uri};
    use axum::response::IntoResponse;
    let asked = Asked::default();
    let seen = asked.clone();
    let answer = move |uri: Uri| {
        let path = uri.path().to_string();
        seen.lock().unwrap().push(path.clone());
        async move {
            let items = match path.as_str() {
                "/api/v1/pods" => vec![pod("wiki-5d9c-a", "wiki", 1, running("198.51.100.9"))],
                "/api/v1/services" => vec![wiki(), nas()],
                "/apis/networking.k8s.io/v1/ingresses" => vec![ingress()],
                "/apis/apps/v1/replicasets" => vec![set("wiki")],
                "/apis/discovery.k8s.io/v1/endpointslices" if grants => vec![slice()],
                _ => return StatusCode::FORBIDDEN.into_response(),
            };
            axum::Json(json!({"metadata": {}, "items": items})).into_response()
        }
    };
    let app = axum::Router::new().fallback(answer);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let token = files.path().join("token");
    std::fs::write(&token, "test-token").unwrap();
    let settings = KubernetesSettings {
        url: Some(format!("http://{address}")),
        token_file: Some(token),
        endpoints,
        ..KubernetesSettings::default()
    };
    let http = crate::http::HttpSettings::default();
    (Kubernetes::from_config(&settings, &http).unwrap(), asked)
}

/// Every list is asked once for the topology and this, and what the role does
/// not grant is asked only when the operator says that it does.
#[tokio::test]
async fn one_reading_asks_only_what_the_role_grants() {
    const SLICES: &str = "/apis/discovery.k8s.io/v1/endpointslices";
    let files = tempfile::TempDir::with_prefix("paapeos-k8s-whereabouts-").unwrap();
    for (grants, endpoints, told) in [(true, true, 1), (false, true, 0), (true, false, 0)] {
        let (cluster, asked) = serve(&files, grants, endpoints).await;
        let sight = cluster.sight().await.unwrap();
        assert!(!sight.relations.is_empty());
        let nas = sight
            .seen
            .programs
            .iter()
            .find(|one| one.name == "nas.media");
        assert_eq!(nas.unwrap().outside.len(), told);
        let mut paths = asked.lock().unwrap().clone();
        assert_eq!(paths.iter().any(|path| path == SLICES), endpoints);
        paths.retain(|path| path != SLICES);
        paths.sort();
        let lists = [
            "/api/v1/pods",
            "/api/v1/services",
            "/apis/apps/v1/replicasets",
            "/apis/networking.k8s.io/v1/ingresses",
        ];
        assert_eq!(paths, lists);
    }
}

#[test]
fn a_machine_of_the_cluster_tells_its_address() {
    let pods = [pod("wiki-5d9c-a", "wiki", 1, running("198.51.100.9"))];
    let at = found(&pods, &[], "http://192.0.2.11:9100");
    assert_eq!(at.machines, ["rack-1"]);
}

/// What tells two programs of one pod apart: the container that declares the
/// port, by its number or its name.
#[test]
fn a_port_says_which_container_answers_there() {
    let mut pod = pod("pair-5d9c-a", "pair", 1, running("198.51.100.9"));
    pod["spec"]["containers"] = json!([
        {"name": "torrents", "ports": [{"name": "web", "containerPort": 8080}]},
        {"name": "search", "ports": [{"containerPort": 9696}]},
        {"name": "guard"},
    ]);
    let service = json!({
        "metadata": {"name": "pair", "namespace": "media"},
        "spec": {"selector": {"app": "pair"}, "ports": [
            {"name": "http", "port": 80, "targetPort": "web", "nodePort": 30080},
            {"name": "search", "port": 9696},
            {"name": "other", "port": 7000, "targetPort": 7001},
        ]},
    });
    let told = |pod: &Value| -> Vec<(Option<u16>, Option<String>)> {
        let ports = ports(&service, &[pod]).into_iter();
        ports.map(|port| (port.to, port.answers)).collect()
    };
    let by = |name: &str| Some(name.to_string());
    assert_eq!(
        told(&pod),
        [
            (Some(8080), by("torrents")),
            (Some(9696), by("search")),
            (Some(7001), None),
        ]
    );
    assert_eq!(ports(&service, &[&pod])[0].node, Some(30080));
    // The only one there answers at all of them, declared or not.
    pod["spec"]["containers"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    assert_eq!(told(&pod)[2], (Some(7001), by("torrents")));
    let backend = |port: Value| json!({"service": {"name": "pair", "port": port}});
    let named = backend(json!({"name": "http"}));
    assert_eq!(port_of(&service, &named), Some(80));
    let numbered = backend(json!({"number": 9696}));
    assert_eq!(port_of(&service, &numbered), Some(9696));
}

#[test]
fn an_ingress_says_which_hosts_answer_over_tls() {
    let with = |tls: Value| json!({"spec": {"tls": tls}});
    for (tls, host, is) in [
        (
            json!([{"hosts": ["wiki.example.org"]}]),
            "wiki.example.org",
            true,
        ),
        (
            json!([{"hosts": ["*.example.org"]}]),
            "wiki.example.org",
            true,
        ),
        (
            json!([{"hosts": ["*.example.org"]}]),
            "a.wiki.example.org",
            false,
        ),
        (
            json!([{"hosts": ["other.example.org"]}]),
            "wiki.example.org",
            false,
        ),
        // An entry without hosts is of all of them.
        (json!([{"secretName": "all"}]), "wiki.example.org", true),
        (json!([]), "wiki.example.org", false),
    ] {
        assert_eq!(has_tls(&with(tls.clone()), host), is, "{tls} {host}");
    }
}

#[test]
fn a_cluster_is_ours_when_we_were_told_its_address() {
    let api = json!({"metadata": {"name": "kubernetes", "namespace": "default"},
        "spec": {"clusterIP": "198.51.100.1", "ports": [{"port": 443}]}});
    let seen = seen(&[], &[api, wiki()], &[], &[], &[]);
    assert!(runs_in(&seen, Some("198.51.100.1")));
    for other in [Some("198.51.100.70"), Some("no address"), None] {
        assert!(!runs_in(&seen, other), "{other:?}");
    }
}

/// A service that is off has no pods, and is not where it sends either: one
/// without a selector is told as not read until its slices are.
#[test]
fn a_service_that_is_off_is_nowhere() {
    let of = |slices: &[Value]| {
        let seen = seen(&[], &[wiki(), nas()], &[], &[], slices);
        let told = seen.programs.into_iter();
        told.map(|one| (one.machines.len(), one.untold))
            .collect::<Vec<_>>()
    };
    assert_eq!(of(&[]), [(0, false), (0, true)]);
    assert_eq!(of(&[slice()]), [(0, false), (0, false)]);
}
