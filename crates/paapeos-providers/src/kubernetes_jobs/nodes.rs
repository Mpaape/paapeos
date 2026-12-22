//! The cluster's nodes as machines of the pool: what each is and offers,
//! and how busy it is, from the node list, the pods on every node and,
//! when the cluster serves them, its metrics.
//!
//! - **Identity**: the SHA-256 the agent derives from the system's machine
//!   id, from the `machineID` the node reports (the same file), so a host
//!   that runs the agent and is a node is one machine of the pool.
//! - **Offered**: the node's allocatable resources, as the cluster admits
//!   pods against them.
//! - **Free**: allocatable, less what the other pods on the node request or
//!   use (the larger of the two), less what the runner's own pods use; the
//!   pool subtracts what its attempts reserved.
//! - A node that is not ready is not reported: its machine goes stale and
//!   then offline, and the leases of its attempts are no longer renewed. A
//!   node that is cordoned, or has a taint the settings do not tolerate,
//!   is reported with nothing free: it takes no new attempt, and the ones
//!   it runs keep their leases.

use super::manifest::{self, MANAGED_BY, MANAGER};
use super::text::cpu_millis;
use super::{JobRunnerSettings, Toleration};
use crate::kubernetes::parse_quantity;
use paapeos_core::pool::{
    limits, Allocatable, Arch, AttemptKey, Enforcement, Gpu, Os, Registration, Runner, RunnerKind,
    Sample, Usage,
};
use paapeos_core::ports::RunnerNode;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;

/// The label that carries the node's name, which the runner pins attempts
/// to. Under `self.`: the machine announces it, so it is never trusted for
/// policy.
pub const NODE_LABEL: &str = "self.cluster.node";

/// What the cluster runner enforces: requests are limits for processor and
/// memory, scratch space is limited and evicted, and the Job has a
/// deadline. The network is not cut.
pub(crate) fn enforcement() -> Enforcement {
    Enforcement {
        cpu: true,
        memory: true,
        disk: true,
        time: true,
        network: false,
    }
}

/// The agent's identity of a machine whose system id is `source`: the
/// one function both use, so the same host is the same machine.
pub(crate) fn identity(source: &str) -> String {
    paapeos_core::pool::physical_identity(source)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn text<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

fn label<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .pointer("/metadata/labels")
        .and_then(|labels| labels.get(key))
        .and_then(Value::as_str)
}

/// Processor, memory and scratch space, in the pool's units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Amounts {
    pub cpu_millis: u64,
    pub memory_bytes: u64,
    pub disk_bytes: u64,
}

impl Amounts {
    fn of(resources: Option<&Value>) -> Amounts {
        let read = |key: &str| resources.and_then(|r| r.get(key)).and_then(Value::as_str);
        Amounts {
            cpu_millis: read("cpu").and_then(cpu_millis).unwrap_or(0),
            memory_bytes: read("memory").and_then(parse_quantity).unwrap_or(0),
            disk_bytes: read("ephemeral-storage")
                .and_then(parse_quantity)
                .unwrap_or(0),
        }
    }

    fn plus(self, other: Amounts) -> Amounts {
        Amounts {
            cpu_millis: self.cpu_millis.saturating_add(other.cpu_millis),
            memory_bytes: self.memory_bytes.saturating_add(other.memory_bytes),
            disk_bytes: self.disk_bytes.saturating_add(other.disk_bytes),
        }
    }

    fn max(self, other: Amounts) -> Amounts {
        Amounts {
            cpu_millis: self.cpu_millis.max(other.cpu_millis),
            memory_bytes: self.memory_bytes.max(other.memory_bytes),
            disk_bytes: self.disk_bytes.max(other.disk_bytes),
        }
    }

    fn minus(self, other: Amounts) -> Amounts {
        Amounts {
            cpu_millis: self.cpu_millis.saturating_sub(other.cpu_millis),
            memory_bytes: self.memory_bytes.saturating_sub(other.memory_bytes),
            disk_bytes: self.disk_bytes.saturating_sub(other.disk_bytes),
        }
    }
}

/// What a pod requests, as the cluster's scheduler counts it: the sum of
/// its containers, at least its largest init container, plus its overhead.
pub(crate) fn requests(pod: &Value) -> Amounts {
    let of = |pointer: &str| -> Vec<Amounts> {
        pod.pointer(pointer)
            .and_then(Value::as_array)
            .map(|containers| {
                containers
                    .iter()
                    .map(|container| Amounts::of(container.pointer("/resources/requests")))
                    .collect()
            })
            .unwrap_or_default()
    };
    let main = of("/spec/containers")
        .into_iter()
        .fold(Amounts::default(), Amounts::plus);
    let init = of("/spec/initContainers")
        .into_iter()
        .fold(Amounts::default(), Amounts::max);
    main.max(init)
        .plus(Amounts::of(pod.pointer("/spec/overhead")))
}

/// How many devices of `resource` a pod takes, as the cluster's scheduler
/// counts an extended resource: the sum of its containers, at least its
/// largest init container. A container that names only a limit requests
/// that much.
pub(crate) fn device_requests(pod: &Value, resource: &str) -> u64 {
    let of = |pointer: &str| -> Vec<u64> {
        pod.pointer(pointer)
            .and_then(Value::as_array)
            .map(|containers| {
                containers
                    .iter()
                    .map(|container| {
                        ["/resources/requests", "/resources/limits"]
                            .iter()
                            .find_map(|at| {
                                container
                                    .pointer(at)
                                    .and_then(|amounts| amounts.get(resource))
                                    .and_then(Value::as_str)
                                    .and_then(|count| count.parse::<u64>().ok())
                            })
                            .unwrap_or(0)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let main: u64 = of("/spec/containers").into_iter().sum();
    let init = of("/spec/initContainers").into_iter().max().unwrap_or(0);
    main.max(init)
}

/// What a metrics object says is in use.
fn usage(metrics: &Value) -> Amounts {
    if let Some(containers) = metrics.get("containers").and_then(Value::as_array) {
        return containers
            .iter()
            .map(|container| Amounts::of(container.get("usage")))
            .fold(Amounts::default(), Amounts::plus);
    }
    Amounts::of(metrics.get("usage"))
}

/// Whether a toleration of the settings tolerates `taint`.
fn tolerates(toleration: &Toleration, taint: &Value) -> bool {
    let key = taint.get("key").and_then(Value::as_str).unwrap_or("");
    let value = taint.get("value").and_then(Value::as_str).unwrap_or("");
    let effect = taint.get("effect").and_then(Value::as_str).unwrap_or("");
    let exists = toleration.operator.as_deref() == Some("Exists");
    let key_matches = match toleration.key.as_deref() {
        None | Some("") => exists,
        Some(wanted) => wanted == key,
    };
    let value_matches = exists || toleration.value.as_deref().unwrap_or("") == value;
    let effect_matches = match toleration.effect.as_deref() {
        None | Some("") => true,
        Some(wanted) => wanted == effect,
    };
    key_matches && value_matches && effect_matches
}

/// Whether the node takes new pods of the runner: schedulable, and every
/// taint that keeps pods away tolerated.
fn takes_new_pods(node: &Value, settings: &JobRunnerSettings) -> bool {
    if node.pointer("/spec/unschedulable").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    node.pointer("/spec/taints")
        .and_then(Value::as_array)
        .is_none_or(|taints| {
            taints.iter().all(|taint| {
                let effect = taint.get("effect").and_then(Value::as_str);
                !matches!(effect, Some("NoSchedule" | "NoExecute"))
                    || settings
                        .tolerations
                        .iter()
                        .any(|toleration| tolerates(toleration, taint))
            })
        })
}

fn ready(node: &Value) -> bool {
    node.pointer("/status/conditions")
        .and_then(Value::as_array)
        .is_some_and(|conditions| {
            conditions.iter().any(|condition| {
                condition.get("type").and_then(Value::as_str) == Some("Ready")
                    && condition.get("status").and_then(Value::as_str) == Some("True")
            })
        })
}

/// The GPUs of the node the pool may use: one per device of each resource
/// the settings name that pods outside the pool (`taken`, by resource) do
/// not request, with an id made of the resource and an index
/// (`nvidia.com:gpu-0`). The cluster picks the device; the pool counts
/// them.
fn gpus(node: &Value, settings: &JobRunnerSettings, taken: &BTreeMap<String, u64>) -> Vec<Gpu> {
    let mut found = Vec::new();
    for resource in &settings.gpu_resources {
        let allocatable = node
            .pointer("/status/allocatable")
            .and_then(|allocatable| allocatable.get(resource))
            .and_then(Value::as_str)
            .and_then(|count| count.parse::<u64>().ok())
            .unwrap_or(0);
        let others = taken.get(resource).copied().unwrap_or(0);
        let count = u32::try_from(allocatable.saturating_sub(others)).unwrap_or(u32::MAX);
        let Some((domain, name)) = resource.split_once('/') else {
            continue;
        };
        let vendor = domain
            .split('.')
            .find(|part| *part != "gpu")
            .unwrap_or(domain);
        let product = label(node, &format!("{domain}/{name}.product"))
            .filter(|product| !product.is_empty())
            .unwrap_or(resource);
        let memory = label(node, &format!("{domain}/{name}.memory"))
            .and_then(|mib| mib.parse::<u64>().ok())
            .map(|mib| mib << 20);
        for index in 0..count.min(limits::GPUS_MAX as u32) {
            found.push(Gpu {
                id: format!("{domain}:{name}-{index}"),
                name: truncate(product, limits::DESCRIPTION_MAX),
                vendor: Some(truncate(vendor, limits::NAME_MAX)),
                memory_bytes: memory,
            });
        }
    }
    found.truncate(limits::GPUS_MAX);
    found
}

fn truncate(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// The node's physical identity: the agent's identity of its machine id,
/// or, without one, a hash of its system UUID or its object id under
/// another prefix (so it can never pass for an agent's).
fn node_identity(node: &Value) -> Option<String> {
    if let Some(machine) =
        text(node, "/status/nodeInfo/machineID").filter(|id| !id.trim().is_empty())
    {
        return Some(identity(machine));
    }
    let other = text(node, "/status/nodeInfo/systemUUID")
        .or_else(|| text(node, "/metadata/uid"))
        .filter(|id| !id.trim().is_empty())?;
    Some(hex(&Sha256::digest(
        format!("paapeos cluster node\0{}", other.trim()).as_bytes(),
    )))
}

/// What the runner reads of the cluster for [`describe`].
#[derive(Debug, Default)]
pub(crate) struct Cluster<'a> {
    /// Every node.
    pub nodes: &'a [Value],
    /// Every pod not finished, in every namespace.
    pub pods: &'a [Value],
    /// What each node uses, by node name; empty without metrics.
    pub node_usage: BTreeMap<String, Amounts>,
    /// What each of the runner's pods uses, by pod name; empty without
    /// metrics.
    pub pod_usage: BTreeMap<String, Amounts>,
}

/// Reads what a metrics list says, by object name.
pub(crate) fn usage_by_name(items: &[Value]) -> BTreeMap<String, Amounts> {
    items
        .iter()
        .filter_map(|item| Some((text(item, "/metadata/name")?.to_string(), usage(item))))
        .collect()
}

/// The nodes of `cluster` the runner may run attempts on, as machines.
/// Nodes that are not ready, or that cannot be described as a valid
/// machine (a name too long, an unknown architecture), are left out.
pub(crate) fn describe(cluster: &Cluster<'_>, settings: &JobRunnerSettings) -> Vec<RunnerNode> {
    let mut others: BTreeMap<&str, Amounts> = BTreeMap::new();
    let mut other_devices: BTreeMap<&str, BTreeMap<String, u64>> = BTreeMap::new();
    let mut ours: BTreeMap<&str, Vec<(AttemptKey, Amounts)>> = BTreeMap::new();
    for pod in cluster.pods {
        let Some(node) = text(pod, "/spec/nodeName") else {
            continue;
        };
        let mine = text(pod, "/metadata/namespace") == Some(settings.namespace.as_str())
            && label(pod, MANAGED_BY) == Some(MANAGER);
        match manifest::reference(pod).filter(|_| mine) {
            Some(reference) => {
                let used = text(pod, "/metadata/name")
                    .and_then(|name| cluster.pod_usage.get(name))
                    .copied();
                if let Some(used) = used {
                    ours.entry(node).or_default().push((reference.key(), used));
                }
            }
            None => {
                let entry = others.entry(node).or_default();
                *entry = entry.plus(requests(pod));
                let devices = other_devices.entry(node).or_default();
                for resource in &settings.gpu_resources {
                    *devices.entry(resource.clone()).or_default() += device_requests(pod, resource);
                }
            }
        }
    }
    let mut described = Vec::new();
    for node in cluster.nodes {
        if !ready(node) {
            continue;
        }
        let Some(name) = text(node, "/metadata/name") else {
            continue;
        };
        let taken = other_devices.get(name).cloned().unwrap_or_default();
        let Some(described_node) =
            describe_node(node, name, settings, cluster, &others, &ours, &taken)
        else {
            continue;
        };
        if described_node.registration.validate().is_ok() {
            described.push(described_node);
        }
    }
    described
}

fn describe_node(
    node: &Value,
    name: &str,
    settings: &JobRunnerSettings,
    cluster: &Cluster<'_>,
    others: &BTreeMap<&str, Amounts>,
    ours: &BTreeMap<&str, Vec<(AttemptKey, Amounts)>>,
    taken: &BTreeMap<String, u64>,
) -> Option<RunnerNode> {
    let arch: Arch = label(node, "kubernetes.io/arch")
        .or_else(|| text(node, "/status/nodeInfo/architecture"))?
        .parse()
        .ok()?;
    let os: Os = label(node, "kubernetes.io/os")
        .or_else(|| text(node, "/status/nodeInfo/operatingSystem"))?
        .parse()
        .ok()?;
    let capacity = Amounts::of(node.pointer("/status/capacity"));
    let allocatable = Amounts::of(node.pointer("/status/allocatable"));
    let cores = u32::try_from(capacity.cpu_millis.div_ceil(1000))
        .unwrap_or(limits::CPU_CORES_MAX)
        .clamp(1, limits::CPU_CORES_MAX);
    let pods = node
        .pointer("/status/allocatable/pods")
        .and_then(Value::as_str)
        .and_then(|pods| pods.parse::<u32>().ok())
        .unwrap_or(u32::MAX);
    let offered = Allocatable {
        cpu_millis: allocatable.cpu_millis.min(u64::from(cores) * 1000).max(1),
        memory_bytes: allocatable.memory_bytes.min(capacity.memory_bytes).max(1),
        disk_bytes: allocatable.disk_bytes.min(capacity.disk_bytes),
        max_tasks: cores.min(pods).clamp(1, limits::TASKS_PER_MACHINE_MAX),
    };
    let mut labels = BTreeMap::new();
    if name.len() <= limits::LABEL_VALUE_MAX {
        labels.insert(NODE_LABEL.to_string(), name.to_string());
    }
    let registration = Registration {
        name: name.to_string(),
        identity: node_identity(node)?,
        arch,
        os,
        os_version: text(node, "/status/nodeInfo/osImage")
            .map(|image| truncate(image, limits::DESCRIPTION_MAX)),
        cpu_cores: cores,
        memory_bytes: capacity.memory_bytes.max(1),
        disk_bytes: capacity.disk_bytes,
        gpus: gpus(node, settings, taken),
        labels,
        runners: vec![Runner {
            kind: RunnerKind::Cluster,
            enforces: enforcement(),
            platform: None,
        }],
        allocatable: Some(offered),
        storage_group: None,
        agent_version: None,
        phone: false,
        packages: None,
    };
    let base = Amounts {
        cpu_millis: offered.cpu_millis,
        memory_bytes: offered.memory_bytes,
        disk_bytes: offered.disk_bytes,
    };
    let mine = ours.get(name).cloned().unwrap_or_default();
    let mine_used = mine
        .iter()
        .map(|(_, used)| *used)
        .fold(Amounts::default(), Amounts::plus);
    let requested = others.get(name).copied().unwrap_or_default();
    let busy = match cluster.node_usage.get(name) {
        Some(used) => requested.max(used.minus(mine_used)),
        None => requested,
    };
    let free = if takes_new_pods(node, settings) {
        base.minus(busy).minus(mine_used)
    } else {
        Amounts::default()
    };
    let sample = Sample {
        seq: 0,
        received_unix: 0,
        cpu_free_millis: free.cpu_millis,
        memory_free_bytes: free.memory_bytes,
        // Pods do not report scratch use: only requests count.
        disk_free_bytes: if takes_new_pods(node, settings) {
            base.disk_bytes.saturating_sub(requested.disk_bytes)
        } else {
            0
        },
        interfaces: Vec::new(),
        power: None,
        usage: mine
            .iter()
            .map(|(attempt, used)| Usage {
                attempt: *attempt,
                cpu_millis: used.cpu_millis,
                memory_bytes: used.memory_bytes,
                disk_bytes: 0,
            })
            .collect(),
    };
    Some(RunnerNode {
        registration,
        sample,
    })
}

/// What the tests of the runner share.
#[cfg(test)]
pub(crate) mod tests_support {
    use serde_json::{json, Value};

    /// A ready node of 8 processors and 16 GiB, of which 7.5 and 15 GiB
    /// are allocatable.
    pub(crate) fn node(name: &str) -> Value {
        json!({
            "metadata": {
                "name": name,
                "uid": "5f0b5c1e-0000-4000-8000-000000000001",
                "labels": { "kubernetes.io/arch": "arm64", "kubernetes.io/os": "linux" },
            },
            "spec": {},
            "status": {
                "capacity": { "cpu": "8", "memory": "16Gi", "ephemeral-storage": "100Gi", "pods": "110" },
                "allocatable": { "cpu": "7500m", "memory": "15Gi", "ephemeral-storage": "90Gi", "pods": "110" },
                "conditions": [{ "type": "Ready", "status": "True" }],
                "nodeInfo": {
                    "machineID": "0123456789abcdef0123456789abcdef",
                    "architecture": "arm64",
                    "operatingSystem": "linux",
                    "osImage": "Example Linux 1",
                },
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::node;
    use super::*;
    use serde_json::json;

    fn settings() -> JobRunnerSettings {
        JobRunnerSettings {
            enabled: true,
            ..JobRunnerSettings::default()
        }
    }

    fn pod(namespace: &str, name: &str, node: &str, cpu: &str, memory: &str) -> Value {
        json!({
            "metadata": { "namespace": namespace, "name": name, "labels": {} },
            "spec": {
                "nodeName": node,
                "containers": [{ "resources": { "requests": { "cpu": cpu, "memory": memory } } }],
            },
            "status": { "phase": "Running" },
        })
    }

    #[test]
    fn a_node_is_a_machine_with_the_agents_identity() {
        let nodes = [node("node-a")];
        let described = describe(
            &Cluster {
                nodes: &nodes,
                ..Cluster::default()
            },
            &settings(),
        );
        assert_eq!(described.len(), 1);
        let registration = &described[0].registration;
        assert_eq!(registration.name, "node-a");
        assert_eq!(
            registration.identity,
            identity("0123456789abcdef0123456789abcdef\n"),
            "what the agent on the same host derives"
        );
        assert_eq!(registration.arch, Arch::Arm64);
        assert_eq!(registration.os, Os::Linux);
        assert_eq!(registration.cpu_cores, 8);
        assert_eq!(registration.memory_bytes, 16 << 30);
        let offered = registration.allocatable.unwrap();
        assert_eq!(offered.cpu_millis, 7500);
        assert_eq!(offered.memory_bytes, 15 << 30);
        assert_eq!(offered.max_tasks, 8);
        assert_eq!(
            registration.labels.get(NODE_LABEL).map(String::as_str),
            Some("node-a")
        );
        assert_eq!(registration.runners[0].kind, RunnerKind::Cluster);
        assert!(!registration.runners[0].enforces.network);
        assert!(registration.validate().is_ok());
        assert_eq!(described[0].sample.cpu_free_millis, 7500);
    }

    #[test]
    fn other_pods_requests_and_use_leave_less_free() {
        let nodes = [node("node-a")];
        let pods = [
            pod("web", "web-1", "node-a", "2", "4Gi"),
            pod("web", "web-2", "node-b", "4", "1Gi"),
            json!({
                "metadata": { "namespace": "web", "name": "init", "labels": {} },
                "spec": {
                    "nodeName": "node-a",
                    "initContainers": [{ "resources": { "requests": { "cpu": "3" } } }],
                    "containers": [{ "resources": { "requests": { "cpu": "500m" } } }],
                },
            }),
        ];
        let described = describe(
            &Cluster {
                nodes: &nodes,
                pods: &pods,
                ..Cluster::default()
            },
            &settings(),
        );
        let sample = &described[0].sample;
        assert_eq!(
            sample.cpu_free_millis,
            7500 - 2000 - 3000,
            "the init container counts"
        );
        assert_eq!(sample.memory_free_bytes, (15u64 << 30) - (4 << 30));
        // Metrics: the others use more than they asked for, and the
        // runner's own pod uses some.
        let mut ours = pod("paapeos-tasks", "paapeos-3-1-abcde", "node-a", "1", "1Gi");
        ours["metadata"]["labels"] = json!({
            "app.kubernetes.io/managed-by": "paapeos", "paapeos/task": "3",
            "paapeos/generation": "1", "paapeos/machine": "9", "paapeos/incarnation": "0"
        });
        let pods = [pods[0].clone(), ours];
        let described = describe(
            &Cluster {
                nodes: &nodes,
                pods: &pods,
                node_usage: BTreeMap::from([(
                    "node-a".to_string(),
                    Amounts {
                        cpu_millis: 3500,
                        memory_bytes: 3 << 30,
                        disk_bytes: 0,
                    },
                )]),
                pod_usage: BTreeMap::from([(
                    "paapeos-3-1-abcde".to_string(),
                    Amounts {
                        cpu_millis: 500,
                        memory_bytes: 1 << 30,
                        disk_bytes: 0,
                    },
                )]),
            },
            &JobRunnerSettings {
                namespace: "paapeos-tasks".into(),
                ..settings()
            },
        );
        let sample = &described[0].sample;
        // Others: max(requested 2000, used 3500 - 500) = 3000; ours used 500.
        assert_eq!(sample.cpu_free_millis, 7500 - 3000 - 500);
        // Others: max(requested 4Gi, used 3Gi - 1Gi) = 4Gi; ours 1Gi.
        assert_eq!(
            sample.memory_free_bytes,
            (15u64 << 30) - (4 << 30) - (1 << 30)
        );
        assert_eq!(sample.usage.len(), 1);
        assert_eq!(sample.usage[0].cpu_millis, 500);
    }

    #[test]
    fn a_node_that_is_not_ready_is_left_out_and_a_cordoned_one_offers_nothing() {
        let mut down = node("node-a");
        down["status"]["conditions"] = json!([{ "type": "Ready", "status": "Unknown" }]);
        let mut cordoned = node("node-b");
        cordoned["spec"]["unschedulable"] = json!(true);
        let mut tainted = node("node-c");
        tainted["spec"]["taints"] =
            json!([{ "key": "dedicated", "value": "gpu", "effect": "NoSchedule" }]);
        let mut preferred = node("node-d");
        preferred["spec"]["taints"] = json!([{ "key": "busy", "effect": "PreferNoSchedule" }]);
        let nodes = [down, cordoned, tainted.clone(), preferred];
        let described = describe(
            &Cluster {
                nodes: &nodes,
                ..Cluster::default()
            },
            &settings(),
        );
        let free: Vec<(&str, u64)> = described
            .iter()
            .map(|node| (node.registration.name.as_str(), node.sample.cpu_free_millis))
            .collect();
        assert_eq!(free, vec![("node-b", 0), ("node-c", 0), ("node-d", 7500)]);
        let tolerant = JobRunnerSettings {
            tolerations: vec![Toleration {
                key: Some("dedicated".into()),
                operator: Some("Equal".into()),
                value: Some("gpu".into()),
                effect: Some("NoSchedule".into()),
                toleration_seconds: None,
            }],
            ..settings()
        };
        let nodes = [tainted];
        let described = describe(
            &Cluster {
                nodes: &nodes,
                ..Cluster::default()
            },
            &tolerant,
        );
        assert_eq!(described[0].sample.cpu_free_millis, 7500);
    }

    #[test]
    fn gpus_are_counted_per_device_of_the_named_resources() {
        let mut gpu = node("node-g");
        gpu["status"]["allocatable"]["nvidia.com/gpu"] = json!("2");
        gpu["metadata"]["labels"]["nvidia.com/gpu.product"] = json!("Example-GPU-24GB");
        gpu["metadata"]["labels"]["nvidia.com/gpu.memory"] = json!("24576");
        let nodes = [gpu];
        let described = describe(
            &Cluster {
                nodes: &nodes,
                ..Cluster::default()
            },
            &settings(),
        );
        let gpus = &described[0].registration.gpus;
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].id, "nvidia.com:gpu-0");
        assert_eq!(gpus[1].id, "nvidia.com:gpu-1");
        assert_eq!(gpus[0].name, "Example-GPU-24GB");
        assert_eq!(gpus[0].vendor.as_deref(), Some("nvidia"));
        assert_eq!(gpus[0].memory_bytes, Some(24 << 30));
        assert_eq!(
            manifest::gpu_resource(&gpus[1].id).as_deref(),
            Some("nvidia.com/gpu")
        );
    }

    /// GPUs that pods outside the pool request are not the pool's to
    /// offer: a reservation of one would leave its pod pending.
    #[test]
    fn gpus_other_pods_request_are_not_offered() {
        let mut gpu = node("node-g");
        gpu["status"]["allocatable"]["nvidia.com/gpu"] = json!("4");
        let mut training = pod("ml", "training", "node-g", "1", "1Gi");
        training["spec"]["containers"][0]["resources"]["limits"] = json!({"nvidia.com/gpu": "2"});
        let mut warmup = pod("ml", "warmup", "node-g", "1", "1Gi");
        warmup["spec"]["initContainers"] =
            json!([{ "resources": { "requests": { "nvidia.com/gpu": "1" } } }]);
        let elsewhere = {
            let mut elsewhere = pod("ml", "elsewhere", "node-h", "1", "1Gi");
            elsewhere["spec"]["containers"][0]["resources"]["requests"]["nvidia.com/gpu"] =
                json!("4");
            elsewhere
        };
        let nodes = [gpu];
        let pods = [training, warmup, elsewhere];
        let described = describe(
            &Cluster {
                nodes: &nodes,
                pods: &pods,
                ..Cluster::default()
            },
            &settings(),
        );
        let ids: Vec<&str> = described[0]
            .registration
            .gpus
            .iter()
            .map(|gpu| gpu.id.as_str())
            .collect();
        assert_eq!(ids, ["nvidia.com:gpu-0"]);

        let mut busy = pod("ml", "busy", "node-g", "1", "1Gi");
        busy["spec"]["containers"][0]["resources"]["requests"]["nvidia.com/gpu"] = json!("9");
        let pods = [busy];
        let described = describe(
            &Cluster {
                nodes: &nodes,
                pods: &pods,
                ..Cluster::default()
            },
            &settings(),
        );
        assert!(described[0].registration.gpus.is_empty());
    }

    #[test]
    fn without_a_machine_id_the_identity_cannot_pass_for_an_agents() {
        let mut other = node("node-x");
        other["status"]["nodeInfo"]["machineID"] = json!("");
        let nodes = [other];
        let described = describe(
            &Cluster {
                nodes: &nodes,
                ..Cluster::default()
            },
            &settings(),
        );
        let identity_of = &described[0].registration.identity;
        assert_eq!(identity_of.len(), 64);
        assert_ne!(
            identity_of,
            &identity("5f0b5c1e-0000-4000-8000-000000000001")
        );
        let mut nameless = node(&"n".repeat(70));
        nameless["metadata"]["labels"]["kubernetes.io/arch"] = json!("mips");
        let nodes = [nameless];
        assert!(describe(
            &Cluster {
                nodes: &nodes,
                ..Cluster::default()
            },
            &settings()
        )
        .is_empty());
    }
}
