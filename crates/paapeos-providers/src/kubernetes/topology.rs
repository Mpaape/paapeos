//! Relationships from resource references and exact label selectors.
//! Never infer a deployment by trimming the last part of a pod name.
use super::{Kubernetes, ProviderError, ProviderResult, Value};
use paapeos_core::topology::{Entity, Layer, Relation};
use std::collections::BTreeMap;

pub(super) async fn read(cluster: &Kubernetes) -> ProviderResult<Vec<Relation>> {
    let (pods, services, routes, sets) = futures::try_join!(
        cluster.list("/api/v1/pods"),
        cluster.list("/api/v1/services"),
        cluster.list("/apis/networking.k8s.io/v1/ingresses"),
        sets(cluster),
    )?;
    Ok(build(&pods, &services, &routes, &sets))
}

pub(super) async fn sets(cluster: &Kubernetes) -> ProviderResult<Vec<Value>> {
    match cluster.list("/apis/apps/v1/replicasets").await {
        // Older read roles omit ReplicaSets. Show the immediate owner
        // instead of guessing the parent deployment.
        Err(ProviderError::Unauthorized(_)) => Ok(Vec::new()),
        result => result,
    }
}

pub(super) fn list<'a>(v: &'a Value, path: &str) -> impl Iterator<Item = &'a Value> {
    v.pointer(path)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

pub(super) fn identity(item: &Value) -> Option<(&str, &str)> {
    Some((
        item.pointer("/metadata/namespace")?.as_str()?,
        item.pointer("/metadata/name")?.as_str()?,
    ))
}

fn controller(item: &Value) -> Option<&Value> {
    list(item, "/metadata/ownerReferences").find(|o| o["controller"] == true)
}

/// Who owns each `ReplicaSet`, by its namespace and its uid.
pub(super) type Owners<'a> = BTreeMap<(&'a str, &'a str), &'a Value>;

pub(super) fn owners(sets: &[Value]) -> Owners<'_> {
    sets.iter()
        .filter_map(|set| {
            let (ns, _) = identity(set)?;
            Some((
                (ns, set.pointer("/metadata/uid")?.as_str()?),
                controller(set)?,
            ))
        })
        .collect()
}

/// What `pod` belongs to: its controller, or the owner of that one when it
/// is a `ReplicaSet` whose owner is known.
pub(super) fn owner_of<'a>(pod: &'a Value, owners: &Owners<'a>) -> Option<&'a Value> {
    let (ns, _) = identity(pod)?;
    let owner = controller(pod)?;
    let above = (owner["kind"] == "ReplicaSet")
        .then(|| owners.get(&(ns, owner["uid"].as_str()?)).copied())
        .flatten();
    Some(above.unwrap_or(owner))
}

fn build(pods: &[Value], services: &[Value], routes: &[Value], sets: &[Value]) -> Vec<Relation> {
    let mut edges = Vec::new();
    let owners = owners(sets);
    let mut instances = BTreeMap::<_, Vec<_>>::new();
    for pod in pods {
        let Some((ns, name)) = identity(pod) else {
            continue;
        };
        let instance = Entity::new("instance", ns, name);
        instances
            .entry(ns)
            .or_default()
            .push((pod, instance.clone()));
        if let Some(node) = pod.pointer("/spec/nodeName").and_then(Value::as_str) {
            edges.push(Relation::new(
                Layer::Compute,
                Entity::host(node),
                instance.clone(),
                "runs",
            ));
        }
        if let Some(owner) = owner_of(pod, &owners) {
            let kind = match owner["kind"].as_str() {
                Some("Deployment") => "service",
                Some("DaemonSet") => "per_machine",
                Some("StatefulSet") => "replicated",
                Some("ReplicaSet") => "replica_set",
                Some("Job") => "job",
                _ => "controller",
            };
            if let Some(n) = owner["name"].as_str() {
                edges.push(Relation::new(
                    Layer::Compute,
                    Entity::new(kind, ns, n),
                    instance.clone(),
                    "instance",
                ));
            }
        }
        for claim in list(pod, "/spec/volumes")
            .filter_map(|v| v.pointer("/persistentVolumeClaim/claimName")?.as_str())
        {
            edges.push(Relation::new(
                Layer::Storage,
                instance.clone(),
                Entity::new("claim", ns, claim),
                "mount",
            ));
        }
    }
    for service in services {
        let Some((ns, name)) = identity(service) else {
            continue;
        };
        let backend = Entity::new("backend", ns, name);
        for addr in list(service, "/status/loadBalancer/ingress") {
            for key in ["ip", "hostname"] {
                if let Some(value) = addr[key].as_str() {
                    let kind = if key == "ip" { "address" } else { "dns" };
                    edges.push(Relation::new(
                        Layer::Logical,
                        Entity::new(kind, "", value),
                        backend.clone(),
                        "load balancer",
                    ));
                }
            }
        }
        let Some(selector) = service
            .pointer("/spec/selector")
            .and_then(Value::as_object)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        for (pod, instance) in instances.get(ns).into_iter().flatten() {
            if selector
                .iter()
                .all(|(k, v)| v.is_string() && pod["metadata"]["labels"].get(k) == Some(v))
            {
                edges.push(Relation::new(
                    Layer::Applications,
                    backend.clone(),
                    instance.clone(),
                    "selector",
                ));
            }
        }
    }
    for route in routes {
        let Some((ns, name)) = identity(route) else {
            continue;
        };
        let entry = Entity::new("ingress", ns, name);
        let backend = |edges: &mut Vec<Relation>, target: &Value| {
            if let Some(service) = target.pointer("/service/name").and_then(Value::as_str) {
                let mut edge = Relation::new(
                    Layer::Applications,
                    entry.clone(),
                    Entity::new("backend", ns, service),
                    "route",
                );
                edge.ports[1] = target
                    .pointer("/service/port/name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| {
                        target
                            .pointer("/service/port/number")?
                            .as_u64()
                            .map(|p| p.to_string())
                    });
                edges.push(edge);
            }
        };
        backend(&mut edges, &route["spec"]["defaultBackend"]);
        for rule in list(route, "/spec/rules") {
            if let Some(host) = rule["host"].as_str() {
                edges.push(Relation::new(
                    Layer::Applications,
                    Entity::new("dns", "", host),
                    entry.clone(),
                    "ingress",
                ));
            }
            for path in list(rule, "/http/paths") {
                backend(&mut edges, &path["backend"]);
            }
        }
    }
    edges
}

#[cfg(test)]
#[test]
fn graph_resolves_real_owners_scoped_selectors_and_mounts() {
    use serde_json::json;
    let pod = json!({"metadata":{"name":"web-0","namespace":"site","labels":{"app":"web"},
        "ownerReferences":[{"controller":true,"kind":"ReplicaSet","uid":"abc","name":"set"}]},
        "spec":{"nodeName":"host","volumes":[{"persistentVolumeClaim":{"claimName":"data"}}]}});
    let set = json!({"metadata":{"namespace":"site","name":"set","uid":"abc","ownerReferences":[
        {"controller":true,"kind":"Deployment","name":"parent"}]}});
    let service = |ns: &str| json!({"metadata":{"namespace":ns,"name":"web"},"spec":{"selector":{"app":"web"}}});
    let route = json!({"metadata":{"namespace":"site","name":"gateway"},"spec":{"rules":[
        {"host":"www.example.org","http":{"paths":[{"backend":{"service":{"name":"web","port":{"number":80}}}}]}}]}});
    let edges = build(
        &[pod],
        &[service("site"), service("other")],
        &[route],
        &[set],
    );
    assert_eq!(edges.len(), 6);
    for (from, to) in [
        ("host", "web-0"),
        ("parent", "web-0"),
        ("web-0", "data"),
        ("web", "web-0"),
        ("www.example.org", "gateway"),
        ("gateway", "web"),
    ] {
        assert!(edges
            .iter()
            .any(|e| e.from.name == from && e.to.name == to && e.from.scope != "other"));
    }
}
