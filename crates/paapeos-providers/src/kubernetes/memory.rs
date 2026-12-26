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

fn build(usage: &[Value], pods: &[Value], sets: &[Value]) -> Vec<WorkloadMemory> {
    let used: BTreeMap<_, u64> = usage
        .iter()
        .filter_map(|pod| {
            let bytes = topology::list(pod, "/containers")
                .filter_map(|one| parse_quantity(one.pointer("/usage/memory")?.as_str()?))
                .sum();
            Some((topology::identity(pod)?, bytes))
        })
        .collect();
    let owners = topology::owners(sets);
    let mut held: BTreeMap<(&str, &str, &str), u64> = BTreeMap::new();
    for pod in pods {
        let Some((scope, name)) = topology::identity(pod) else {
            continue;
        };
        let node = pod.pointer("/spec/nodeName").and_then(Value::as_str);
        let (Some(node), Some(bytes)) = (node, used.get(&(scope, name))) else {
            continue;
        };
        let workload = topology::owner_of(pod, &owners)
            .and_then(|owner| owner["name"].as_str())
            .unwrap_or(name);
        *held.entry((node, scope, workload)).or_default() += bytes;
    }
    held.into_iter()
        .map(|((node, scope, name), bytes)| WorkloadMemory {
            machine: node.to_string(),
            workload: WorkloadRef::new("", scope, name),
            bytes,
        })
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
            .map(|one| (one.machine, one.workload.name, one.bytes))
            .collect();
        let row = |machine: &str, name: &str, bytes| (machine.to_string(), name.to_string(), bytes);
        assert_eq!(
            read,
            [
                row("alfa", "indexer", 2 << 30),
                row("gama", "alone", 1 << 20),
                row("gama", "bank", 100 << 10),
                row("gama", "indexer", (2 << 30) + (512 << 20)),
            ]
        );
    }
}
