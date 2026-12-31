//! The day the figures are drawn with (ADR 88), with `PAAPEOS_LAB_DAY` set:
//! five machines instead of the lab's own, the last one in the pool, gama past the limit of its memory,
//! and eight services on it, the largest the one that fills it. `calm` is the
//! ordinary day, `stopped` the one where delta does not answer, and `alike`
//! the busy one of machines that are called almost the same. On the `aged` one
//! an alert is of six hours ago and still says three minutes, and a disk has
//! sectors that wait to be read again on a pool without errors. Three programs
//! answer there with an administration page that asks nobody to sign in.

use super::{deployment, list, node, vector, Reply};
use serde_json::{json, Value};

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// A machine: its metrics address, name, and use of its processor, its
/// memory and its disk, in percent.
type Machine = (&'static str, &'static str, [f64; 3]);

const MACHINES: [Machine; 5] = [
    ("192.0.2.41:9100", "alfa", [38.0, 61.0, 44.0]),
    ("192.0.2.42:9100", "beta", [22.0, 47.0, 71.0]),
    ("192.0.2.43:9100", "gama", [57.0, 94.0, 63.0]),
    ("192.0.2.44:9100", "delta", [71.0, 52.0, 35.0]),
    ("192.0.2.45:9100", "eco", [12.0, 33.0, 58.0]),
];

/// The services on gama, by the memory each has in use.
const SERVICES: [(&str, f64); 8] = [
    ("indexador", 5.9),
    ("banco", 3.1),
    ("fotos", 2.2),
    ("cofre", 1.1),
    ("painel", 0.9),
    ("copias", 0.7),
    ("nomes", 0.6),
    ("agenda", 0.5),
];

/// The day that is asked for, if any.
pub fn asked() -> Option<String> {
    std::env::var("PAAPEOS_LAB_DAY").ok()
}

/// What `machine` is called on that day.
fn named(day: &str, machine: &Machine) -> &'static str {
    match (day, machine.1) {
        ("alike", "alfa") => "nas",
        ("alike", "beta") => "node-alder-00",
        ("alike", "gama") => "node-alder-01",
        ("alike", "delta") => "node-alder-02",
        ("alike", _) => "node-alder-03",
        (_, name) => name,
    }
}

/// What this computer is called in the pool on that day: one of the five, as
/// its metrics and its agent name it.
pub fn own_name() -> Option<&'static str> {
    let day = asked()?;
    MACHINES.last().map(|machine| named(&day, machine))
}

fn use_of(day: &str, machine: &Machine) -> [f64; 3] {
    match (day, machine.1) {
        ("calm", "gama") => [41.0, 62.0, 63.0],
        _ => machine.2,
    }
}

/// The moment `seconds` ago, as the products write one.
fn ago(seconds: u64) -> String {
    use paapeos_core::model::time;
    time::rfc3339(time::now_unix() - seconds)
}

/// The alerts of the `aged` day.
pub fn alerts(day: &str) -> Option<Reply> {
    (day == "aged").then(|| {
        Reply::json(&json!([
            { "labels": { "alertname": "EndpointFailing", "severity": "critical",
                          "name": "wiki", "group": "apps" },
              "annotations": { "summary": "wiki is failing the health check for 3 min" },
              "startsAt": ago(6 * 3600) },
            { "labels": { "alertname": "DiskFilling", "severity": "warning",
                          "instance": "192.0.2.42:9100", "mountpoint": "/srv" },
              "annotations": { "summary": "/srv is filling" },
              "startsAt": ago(3 * 86_400) }
        ]))
    })
}

/// The checks of the `aged` day: the one the alert is about, and one that has
/// not run for a day.
pub fn checks(day: &str) -> Option<Reply> {
    let runs = |success: bool, since: u64| {
        json!([{ "success": success, "duration": 8_000_000, "timestamp": ago(since + 60) },
               { "success": success, "duration": 8_000_000, "timestamp": ago(since) }])
    };
    (day == "aged").then(|| {
        Reply::json(&json!([
            { "name": "wiki", "group": "apps", "key": "apps_wiki", "results": runs(false, 5) },
            { "name": "agenda", "group": "apps", "key": "apps_agenda", "results": runs(true, 5) },
            { "name": "copies", "group": "apps", "key": "apps_copies", "results": runs(true, 86_400) }
        ]))
    })
}

/// The programs, by id and name, whose administration page asks nobody to
/// sign in.
pub fn open(day: &str) -> &'static [(&'static str, &'static str)] {
    match day {
        "aged" => &[
            ("bookshop", "Bookshop"),
            ("indexers", "Indexers"),
            ("subtitles", "Subtitles"),
        ],
        _ => &[],
    }
}

/// The pool and the disks of the `aged` day.
fn stored(query: &str) -> Option<Reply> {
    let one = |name: &str, more: Value| {
        let mut labels = json!({ "__name__": name, "instance": "192.0.2.41:9100" });
        let more = more.as_object().cloned().unwrap_or_default();
        labels.as_object_mut()?.extend(more);
        Some(labels)
    };
    let samples = if query.contains("node_zfs_zpool_state") {
        vec![
            (
                one(
                    "node_zfs_zpool_state",
                    json!({ "zpool": "tank", "state": "online" }),
                ),
                1.0,
            ),
            (
                one("zfs_pool_size_bytes", json!({ "pool": "tank" })),
                24_000.0 * GB,
            ),
            (
                one("zfs_pool_free_bytes", json!({ "pool": "tank" })),
                15_000.0 * GB,
            ),
        ]
    } else if query.contains("smartctl_device") {
        let disks = ["sda", "sdb", "sdc"].map(|disk| {
            let is = json!({ "device": disk });
            let sectors = json!({ "device": disk, "attribute_name": "Current_Pending_Sector" });
            let pending = if disk == "sdb" { 16.0 } else { 0.0 };
            [
                (one("smartctl_device_smart_status", is.clone()), 1.0),
                (
                    one("smartctl_device_capacity_bytes", is.clone()),
                    8000.0 * GB,
                ),
                (one("smartctl_device_temperature", is), 37.0),
                (one("smartctl_device_attribute", sectors), pending),
            ]
        });
        disks.into_iter().flatten().collect()
    } else {
        return None;
    };
    let samples = samples.into_iter();
    Some(vector(
        samples
            .filter_map(|(labels, value)| Some((labels?, value)))
            .collect(),
    ))
}

/// What the metrics system answers to a question about the machines; `None`
/// for any other.
pub fn metrics(day: &str, query: &str) -> Option<Reply> {
    if let Some(reply) = Some(day)
        .filter(|day| *day == "aged")
        .and_then(|_| stored(query))
    {
        return Some(reply);
    }
    let each = |value: &dyn Fn([f64; 3]) -> f64| {
        let samples = MACHINES.iter().map(|machine| {
            let labels =
                json!({ "instance": machine.0, "job": "node", "nodename": named(day, machine) });
            (labels, value(use_of(day, machine)))
        });
        vector(samples.collect())
    };
    Some(if query.starts_with("last_over_time(node_uname_info") {
        each(&|_| 1.0)
    } else if query == "up" {
        let samples = MACHINES.iter().map(|machine| {
            let up = !(day == "stopped" && machine.1 == "delta");
            let labels = json!({ "instance": machine.0, "job": "node" });
            (labels, f64::from(u8::from(up)))
        });
        vector(samples.collect())
    } else if query.contains("node_cpu_seconds_total") {
        each(&|[processor, _, _]| processor)
    } else if query.starts_with("100 * (1 - node_memory") {
        each(&|[_, memory, _]| memory)
    } else if query == "node_memory_MemTotal_bytes" {
        each(&|_| 16.0 * GB)
    } else if query.starts_with("max by (instance) (node_filesystem_avail_bytes") {
        each(&|[_, _, disk]| (100.0 - disk) * 19.0 * GB)
    } else if query.starts_with("max by (instance) (node_filesystem_size_bytes") {
        each(&|_| 1900.0 * GB)
    } else {
        return None;
    })
}

/// What the cluster answers about its nodes and what runs on them; `None`
/// for any other path.
pub fn cluster(day: &str, path: &str) -> Option<Reply> {
    let services = |one: &dyn Fn(&str, f64) -> Value| {
        SERVICES
            .iter()
            .map(|(name, size)| one(name, *size))
            .collect::<Value>()
    };
    let fullest = if day == "alike" {
        "node-alder-01"
    } else {
        "gama"
    };
    let owner = |kind: &str, name: &str| json!([{ "kind": kind, "name": name, "uid": format!("uid-{name}"), "controller": true }]);
    Some(match path {
        "/api/v1/nodes" => {
            // A machine that stopped answers its cluster no more than its
            // monitor.
            let nodes = MACHINES.iter().map(|machine| {
                let ready = !(day == "stopped" && machine.1 == "delta");
                node(named(day, machine), "worker", ready)
            });
            list("NodeList", &nodes.collect())
        }
        "/apis/apps/v1/deployments" => list(
            "DeploymentList",
            &services(&|name, _| deployment("apps", name, 1, 1)),
        ),
        "/apis/apps/v1/replicasets" => list(
            "ReplicaSetList",
            &services(&|name, _| {
                let set = format!("{name}-5d9c");
                json!({ "metadata": { "namespace": "apps", "name": set, "uid": format!("uid-{set}"),
                                      "ownerReferences": owner("Deployment", name) } })
            }),
        ),
        "/api/v1/pods" => list(
            "PodList",
            &services(&|name, _| {
                json!({ "metadata": { "namespace": "apps", "name": format!("{name}-5d9c-0"),
                                      "ownerReferences": owner("ReplicaSet", &format!("{name}-5d9c")) },
                        "spec": { "nodeName": fullest }, "status": { "phase": "Running" } })
            }),
        ),
        "/apis/metrics.k8s.io/v1beta1/pods" => list(
            "PodMetricsList",
            &services(&|name, size| {
                // On an ordinary day the largest is as the others.
                let size = if day == "calm" && name == "indexador" {
                    1.4
                } else {
                    size
                };
                json!({ "metadata": { "namespace": "apps", "name": format!("{name}-5d9c-0") },
                        "containers": [{ "name": name,
                            "usage": { "cpu": "1213n", "memory": format!("{:.0}Ki", size * 1024.0 * 1024.0) } }] })
            }),
        ),
        _ => return None,
    })
}
