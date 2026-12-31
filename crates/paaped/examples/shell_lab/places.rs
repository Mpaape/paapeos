//! What runs where (ADR 92), with `PAAPEOS_LAB_PLACES` set: a cluster of three
//! machines whose programs have a host in front of them or none, and links and
//! services at addresses that only the cluster reaches. Nothing answers at
//! them from here, so each is drawn as stopped.

use super::{list, Reply};
use serde_json::{json, Value};

/// Whether it is asked for.
pub fn asked() -> bool {
    std::env::var_os("PAAPEOS_LAB_PLACES").is_some()
}

/// A program: its name, the numbers of its machines, and its host.
type Place = (&'static str, &'static [u8], Option<&'static str>);

const PLACES: [Place; 4] = [
    ("wiki", &[1, 2], Some("wiki.homelab.example")),
    ("board", &[3], Some("board.homelab.example")),
    ("queue", &[2], None),
    ("charts", &[2], Some("charts.homelab.example")),
];

/// The services and the links of the configuration.
pub const CONFIG: &str = r#"
[[services]]
id = "wiki"
name = "Wiki"
adapter = "web"
url = "http://wiki.apps.svc:3000"
category = "work"
runs_on = "the cluster"

[[services]]
id = "board"
name = "Board"
adapter = "web"
url = "http://board.apps.svc:3000"
category = "work"
runs_on = "node-1"

[[services]]
id = "queue"
name = "Queue"
adapter = "web"
url = "http://queue.apps.svc:3000"
category = "work"

[[services]]
id = "scanner"
name = "Scanner"
adapter = "web"
url = "http://192.0.2.30:8081"
category = "work"

[[services]]
id = "copies"
name = "Copies"
adapter = "web"
url = "http://192.0.2.30:8080"
category = "work"

[[apps]]
name = "Charts"
url = "https://charts.homelab.example"
category = "work"
"#;

/// What the cluster answers about its programs; `None` for any other path, and
/// when they are not asked for.
pub fn cluster(path: &str) -> Option<Reply> {
    if !asked() {
        return None;
    }
    let each =
        |one: &dyn Fn(&Place) -> Vec<Value>| -> Value { PLACES.iter().flat_map(one).collect() };
    let named = |name: &str| json!({ "namespace": "apps", "name": name });
    Some(match path {
        "/api/v1/pods" => list(
            "PodList",
            &each(&|(name, nodes, _)| {
                let pod = |node: &u8| {
                    json!({
                        "metadata": { "namespace": "apps", "name": format!("{name}-5d9c-{node}"),
                            "labels": { "app": name },
                            "ownerReferences": [{ "kind": "ReplicaSet", "name": format!("{name}-5d9c"),
                                "uid": format!("uid-{name}"), "controller": true }] },
                        "spec": { "nodeName": format!("node-{node}"), "containers": [{ "name": name,
                            "image": format!("example.org/{name}:1"),
                            "ports": [{ "containerPort": 3000 }] }] },
                        "status": { "phase": "Running", "hostIP": format!("192.0.2.4{node}"),
                            "conditions": [{ "type": "Ready", "status": "True" }],
                            "containerStatuses": [{ "name": name, "ready": true, "restartCount": 0,
                                "state": { "running": {} } }] }
                    })
                };
                nodes.iter().map(pod).collect()
            }),
        ),
        "/api/v1/services" => list(
            "ServiceList",
            &each(&|(name, _, _)| {
                vec![
                    json!({ "metadata": named(name), "spec": { "type": "ClusterIP",
                    "selector": { "app": name }, "ports": [{ "port": 3000, "protocol": "TCP" }] },
                    "status": { "loadBalancer": {} } }),
                ]
            }),
        ),
        "/apis/networking.k8s.io/v1/ingresses" => list(
            "IngressList",
            &each(&|(name, _, host)| {
                let route = |host: &&str| {
                    json!({ "metadata": named(name), "spec": { "ingressClassName": "traefik",
                        "tls": [{ "hosts": [host] }],
                        "rules": [{ "host": host, "http": { "paths": [{ "path": "/", "pathType": "Prefix",
                            "backend": { "service": { "name": name, "port": { "number": 3000 } } } }] } }] },
                        "status": { "loadBalancer": { "ingress": [{ "ip": "192.0.2.50" }] } } })
                };
                host.iter().map(route).collect()
            }),
        ),
        _ => return None,
    })
}
