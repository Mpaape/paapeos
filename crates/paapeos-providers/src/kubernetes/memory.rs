//! The memory each workload has in use on each machine: what the metrics API
//! says of every pod, given to the workload its owner references name.

use super::{parse_quantity, topology, Kubernetes, ProviderError, ProviderResult, Value};
use paapeos_core::model::{WorkloadMemory, WorkloadRef};
use std::collections::BTreeMap;

pub(super) async fn read(cluster: &Kubernetes) -> ProviderResult<Vec<WorkloadMemory>> {
    let usage = match cluster.list("/apis/metrics.k8s.io/v1beta1/pods").await {
        // A cluster without a metrics server does not know this address.
        Err(ProviderError::NotFound(_)) => {
            return Err(ProviderError::Unsupported(
                "kubernetes: the cluster serves no metrics.k8s.io".to_string(),
            ))
        }
        result => result?,
    };
    let (pods, sets) = futures::try_join!(cluster.list("/api/v1/pods"), topology::sets(cluster))?;
    Ok(build(&usage, &pods, &sets))
}

/// Milliseconds of a processor from a Kubernetes CPU quantity (`1213n`,
/// `250m`, `1.5`), as the metrics API writes it.
fn parse_cpu_millis(text: &str) -> Option<u64> {
    let text = text.trim();
    let (number, factor) = if let Some(n) = text.strip_suffix('n') {
        (n, 1e-6)
    } else if let Some(u) = text.strip_suffix('u') {
        (u, 1e-3)
    } else if let Some(m) = text.strip_suffix('m') {
        (m, 1.0)
    } else if let Some(k) = text.strip_suffix('k') {
        (k, 1e6)
    } else {
        (text, 1000.0)
    };
    let value: f64 = number.parse().ok()?;
    let millis = value * factor;
    (millis.is_finite() && millis >= 0.0).then(|| {
        if millis > 0.0 && millis < 1.0 {
            1
        } else {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            {
                millis.round() as u64
            }
        }
    })
}

fn build(usage: &[Value], pods: &[Value], sets: &[Value]) -> Vec<WorkloadMemory> {
    let used: BTreeMap<_, (u64, Option<u64>)> = usage
        .iter()
        .filter_map(|pod| {
            let mut bytes = 0;
            let mut cpu: Option<u64> = None;
            for one in topology::list(pod, "/containers") {
                bytes += one
                    .pointer("/usage/memory")
                    .and_then(Value::as_str)
                    .and_then(parse_quantity)
                    .unwrap_or(0);
                if let Some(millis) = one
                    .pointer("/usage/cpu")
                    .and_then(Value::as_str)
                    .and_then(parse_cpu_millis)
                {
                    cpu = Some(cpu.unwrap_or(0).saturating_add(millis));
                }
            }
            Some((topology::identity(pod)?, (bytes, cpu)))
        })
        .collect();
    let owners = topology::owners(sets);
    let mut held: BTreeMap<(&str, &str, &str), (u64, Option<u64>)> = BTreeMap::new();
    for pod in pods {
        let Some((scope, name)) = topology::identity(pod) else {
            continue;
        };
        let node = pod.pointer("/spec/nodeName").and_then(Value::as_str);
        let (Some(node), Some((bytes, cpu))) = (node, used.get(&(scope, name))) else {
            continue;
        };
        let workload = topology::owner_of(pod, &owners)
            .and_then(|owner| owner["name"].as_str())
            .unwrap_or(name);
        let entry = held.entry((node, scope, workload)).or_insert((0, None));
        entry.0 = entry.0.saturating_add(*bytes);
        if let Some(cpu) = cpu {
            entry.1 = Some(entry.1.unwrap_or(0).saturating_add(*cpu));
        }
    }
    held.into_iter()
        .map(
            |((node, scope, name), (bytes, cpu_millis))| WorkloadMemory {
                machine: node.to_string(),
                workload: WorkloadRef::new("", scope, name),
                bytes,
                cpu_millis,
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_memory_of_a_workload_is_that_of_its_pods_on_a_machine() {
        let pod = |name: &str, node: &str, owner: Value| {
            json!({"metadata": {"namespace": "web", "name": name, "ownerReferences": [owner]},
                "spec": {"nodeName": node}})
        };
        let set =
            json!({"controller": true, "kind": "ReplicaSet", "name": "indexer-6f", "uid": "a"});
        let pods = [
            pod("indexer-6f-1", "gama", set.clone()),
            pod("indexer-6f-2", "gama", set.clone()),
            pod("indexer-6f-3", "alfa", set),
            pod(
                "bank-0",
                "gama",
                json!({"controller": true, "kind": "StatefulSet", "name": "bank"}),
            ),
            json!({"metadata": {"namespace": "web", "name": "alone"}, "spec": {"nodeName": "gama"}}),
            // Waits for a machine, and one nobody measured.
            json!({"metadata": {"namespace": "web", "name": "waits"}, "spec": {}}),
            json!({"metadata": {"namespace": "web", "name": "new"}, "spec": {"nodeName": "gama"}}),
        ];
        let sets = [
            json!({"metadata": {"namespace": "web", "name": "indexer-6f", "uid": "a",
            "ownerReferences": [{"controller": true, "kind": "Deployment", "name": "indexer"}]}}),
        ];
        // As the metrics server answers: one entry a container.
        let used = |name: &str, held: &[&str]| {
            let held: Vec<_> = held
                .iter()
                .map(|held| json!({"name": "c", "usage": {"cpu": "1213n", "memory": held}}))
                .collect();
            json!({"metadata": {"namespace": "web", "name": name}, "containers": held})
        };
        let usage = [
            used("indexer-6f-1", &["1Gi", "512Mi"]),
            used("indexer-6f-2", &["1Gi"]),
            used("indexer-6f-3", &["2Gi"]),
            used("bank-0", &["100Ki"]),
            used("alone", &["1Mi"]),
            used("waits", &["1Mi"]),
        ];
        let read: Vec<_> = build(&usage, &pods, &sets)
            .into_iter()
            .map(|one| (one.machine, one.workload.name, one.bytes, one.cpu_millis))
            .collect();
        let row = |machine: &str, name: &str, bytes, cpu| {
            (machine.to_string(), name.to_string(), bytes, cpu)
        };
        assert_eq!(
            read,
            [
                row("alfa", "indexer", 2 << 30, Some(1)),
                row("gama", "alone", 1 << 20, Some(1)),
                row("gama", "bank", 100 << 10, Some(1)),
                row("gama", "indexer", (2 << 30) + (512 << 20), Some(3)),
            ]
        );
        assert_eq!(parse_cpu_millis("250m"), Some(250));
        assert_eq!(parse_cpu_millis("1.5"), Some(1500));
    }
}
