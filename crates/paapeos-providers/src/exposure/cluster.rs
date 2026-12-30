//! What a Kubernetes cluster publishes, and applying a reach to it
//! (ADR 33).
//!
//! Reading: `Ingress` objects (hosts, the addresses their controller
//! reports, sign-in and allow-list annotations) and `Service` objects (node
//! ports and load balancers, and the `externalTrafficPolicy` of the
//! ingress controller's own service, which says whether the proxy sees the
//! client's address). An ingress whose class names a tunnel
//! (`cloudflare-tunnel`, `…-tunnel`) is a tunnel route.
//!
//! Writing, only through [`ClusterReach`] and only when the owner turned
//! applying on: a `NetworkPolicy` named `paapeos-reach-<service>` and the
//! allow-list annotation of each ingress that leads to the service. Every
//! write is shown first as a [`Plan`], and [`ClusterReach::undo`] puts each
//! object back as the plan found it.

use crate::http::text;
use crate::kubernetes::Kubernetes;
use paapeos_core::async_trait;
use paapeos_core::exposure::enforce::{
    allow_list_refusal, Change, Plan, ReachEnforcer, Refusal, Target,
};
use paapeos_core::exposure::reach::{
    host_of, Listener, Published, PublishedRoutes, Reach, Route, RouteKind,
};
use paapeos_core::exposure::within::ClusterService;
use paapeos_core::exposure::{normal, Network};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::net::IpAddr;

/// The allow-list annotation of ingress-nginx.
pub const ALLOW_LIST: &str = "nginx.ingress.kubernetes.io/whitelist-source-range";
/// Its newer spelling, read too.
const ALLOW_LIST_NEW: &str = "nginx.ingress.kubernetes.io/allowlist-source-range";
/// Annotations that put sign-in in front of a route.
const SIGN_IN: [&str; 4] = [
    "nginx.ingress.kubernetes.io/auth-url",
    "nginx.ingress.kubernetes.io/auth-type",
    "nginx.ingress.kubernetes.io/auth-signin",
    "paapeos.org/sign-in",
];
/// On the ingress controller's service: the proxy protocol carries the
/// client's address even through a load balancer that rewrites it.
pub const PROXY_PROTOCOL: &str = "paapeos.org/proxy-protocol";
/// Beside the allow-list paapeOS writes: says it is paapeOS's, so a list
/// the owner wrote is never changed or removed.
pub const OWNER: &str = "paapeos.org/allow-list";
/// The label of the network policies paapeOS writes.
const MANAGED_BY: &str = "app.kubernetes.io/managed-by";
/// The prefix of the network policies paapeOS writes.
pub const POLICY_PREFIX: &str = "paapeos-reach-";

fn annotation(item: &Value, key: &str) -> Option<String> {
    item.pointer("/metadata/annotations")
        .and_then(|a| a.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn lb_addresses(item: &Value) -> Vec<String> {
    item.pointer("/status/loadBalancer/ingress")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| text(e, "/ip").or_else(|| text(e, "/hostname")))
                .collect()
        })
        .unwrap_or_default()
}

fn hosts(ingress: &Value) -> Vec<String> {
    ingress
        .pointer("/spec/rules")
        .and_then(Value::as_array)
        .map(|rules| rules.iter().filter_map(|r| text(r, "/host")).collect())
        .unwrap_or_default()
}

/// Whether `/` of some host of `ingress` leads nowhere that it says.
fn some_paths(ingress: &Value) -> bool {
    let rules = ingress.pointer("/spec/rules").and_then(Value::as_array);
    rules.into_iter().flatten().any(|rule| {
        let paths = rule.pointer("/http/paths").and_then(Value::as_array);
        let whole = |path: &Value| text(path, "/path").is_none_or(|path| path == "/");
        paths.is_some_and(|all| !all.is_empty() && !all.iter().any(whole))
    })
}

fn full_name(item: &Value) -> Option<(String, String)> {
    Some((
        text(item, "/metadata/namespace")?,
        text(item, "/metadata/name")?,
    ))
}

/// The ingress controller's service: the load balancer that answers on the
/// ingress's addresses.
fn controller<'a>(ingress: &Value, services: &'a [Value]) -> Option<&'a Value> {
    let addresses = lb_addresses(ingress);
    if addresses.is_empty() {
        return None;
    }
    services.iter().find(|service| {
        text(service, "/spec/type").as_deref() == Some("LoadBalancer")
            && lb_addresses(service).iter().any(|a| addresses.contains(a))
    })
}

/// Whether the controller's service keeps the client's address.
fn keeps_client_address(service: &Value) -> bool {
    annotation(service, PROXY_PROTOCOL).as_deref() == Some("true")
        || text(service, "/spec/externalTrafficPolicy").as_deref() == Some("Local")
}

/// Whether an ingress class is ingress-nginx's.
fn nginx(class: &str) -> bool {
    class.contains("nginx")
}

fn class_of(ingress: &Value) -> String {
    text(ingress, "/spec/ingressClassName")
        .or_else(|| annotation(ingress, "kubernetes.io/ingress.class"))
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The ports a service sends to on its pods, as a network policy names
/// them: `targetPort` (a number or a name), else `port`, with the protocol.
fn target_ports(service: &Value) -> Vec<Value> {
    service
        .pointer("/spec/ports")
        .and_then(Value::as_array)
        .map(|ports| {
            ports
                .iter()
                .filter_map(|p| {
                    let port = p
                        .get("targetPort")
                        .filter(|t| t.is_u64() || t.is_string())
                        .or_else(|| p.get("port"))?
                        .clone();
                    let protocol = text(p, "/protocol").unwrap_or_else(|| "TCP".into());
                    Some(json!({ "port": port, "protocol": protocol }))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Routes and listeners from lists of ingresses and services.
#[must_use]
pub fn parse_published(ingresses: &[Value], services: &[Value]) -> Published {
    let mut controllers: Vec<(String, String)> = Vec::new();
    let mut routes: Vec<Route> = ingresses
        .iter()
        .filter_map(|ingress| {
            let (namespace, name) = full_name(ingress)?;
            let class = text(ingress, "/spec/ingressClassName")
                .or_else(|| annotation(ingress, "kubernetes.io/ingress.class"))
                .unwrap_or_default()
                .to_ascii_lowercase();
            let kind = if class.contains("tunnel") || class.contains("cloudflare") {
                RouteKind::Tunnel
            } else {
                RouteKind::Proxy
            };
            let front = controller(ingress, services);
            if let Some(found) = front.and_then(full_name) {
                controllers.push(found);
            }
            // The annotation means something to ingress-nginx only: on
            // any other proxy it narrows nothing, so it is not read.
            let allow_list: Vec<Network> = if nginx(&class) {
                annotation(ingress, ALLOW_LIST)
                    .or_else(|| annotation(ingress, ALLOW_LIST_NEW))
                    .map(|list| list.split(',').filter_map(Network::parse).collect())
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let sign_in = if SIGN_IN.iter().any(|key| annotation(ingress, key).is_some())
                || annotation(ingress, "traefik.ingress.kubernetes.io/router.middlewares")
                    .is_some_and(|m| m.to_ascii_lowercase().contains("auth"))
            {
                Some(true)
            } else if class.contains("nginx") || class.is_empty() {
                Some(false)
            } else {
                None
            };
            Some(Route {
                source: String::new(),
                kind,
                name: format!("{namespace}/{name}"),
                hosts: hosts(ingress),
                service: None,
                addresses: lb_addresses(ingress),
                backends: backend_addresses(ingress, services),
                public: None,
                sign_in,
                allow_list,
                client_address: front.map(keeps_client_address),
                // An Ingress does not say where its sign-in is asked.
                asks: Vec::new(),
                sign_in_by: None,
                tls: None,
                may_take: Vec::new(),
                partial: some_paths(ingress),
            })
        })
        .collect();
    routes.sort_by(|a, b| a.name.cmp(&b.name));
    let listeners = services
        .iter()
        .filter(|service| {
            matches!(
                text(service, "/spec/type").as_deref(),
                Some("LoadBalancer" | "NodePort")
            )
        })
        .filter_map(|service| {
            let (namespace, name) = full_name(service)?;
            if controllers.contains(&(namespace.clone(), name.clone())) {
                return None;
            }
            Some(Listener {
                source: String::new(),
                name: format!("{namespace}/{name}"),
                service: None,
                addresses: lb_addresses(service),
                ports: service
                    .pointer("/spec/ports")
                    .and_then(Value::as_array)
                    .map(|ports| {
                        ports
                            .iter()
                            .filter_map(|p| {
                                let port = p.get("port").and_then(Value::as_u64)?;
                                Some(format!(
                                    "{port}/{}",
                                    text(p, "/protocol").unwrap_or_else(|| "TCP".into())
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            })
        })
        .collect();
    Published {
        routes,
        listeners,
        cluster: services
            .iter()
            .filter_map(|service| own_service(service, services))
            .collect(),
    }
}

/// Whether the cluster gives `service` an address on the network: a load
/// balancer's, a port of every machine, or one that its owner wrote.
fn on_the_network(service: &Value) -> bool {
    let kind = text(service, "/spec/type");
    let written = service
        .pointer("/spec/externalIPs")
        .and_then(Value::as_array);
    matches!(kind.as_deref(), Some("LoadBalancer" | "NodePort"))
        || !lb_addresses(service).is_empty()
        || written.is_some_and(|all| !all.is_empty())
}

/// The labels that pick the pods of `service`; `None` when it picks none, and
/// then where it leads is written elsewhere: an address, or another name.
fn picks(service: &Value) -> Option<&serde_json::Map<String, Value>> {
    if text(service, "/spec/type").as_deref() == Some("ExternalName") {
        return None;
    }
    let labels = service.pointer("/spec/selector")?.as_object()?;
    (!labels.is_empty()).then_some(labels)
}

/// The TCP ports of `service`, each with the port of the pods it leads to: a
/// number or a name.
fn leads(service: &Value) -> Vec<(u16, Value)> {
    let ports = service.pointer("/spec/ports").and_then(Value::as_array);
    let ports = ports.into_iter().flatten();
    ports
        .filter(|port| text(port, "/protocol").is_none_or(|protocol| protocol == "TCP"))
        .filter_map(|port| {
            let own = port.get("port")?;
            let to = port
                .get("targetPort")
                .filter(|to| to.is_string() || to.as_u64().is_some_and(|to| to != 0));
            let number = u16::try_from(own.as_u64()?).ok()?;
            Some((number, to.unwrap_or(own).clone()))
        })
        .collect()
}

/// `service` as only the cluster reaches it, and what the network reaches of
/// the same pods: by an address of its own there, or by one of another service
/// of `all`.
fn own_service(service: &Value, all: &[Value]) -> Option<ClusterService> {
    let (namespace, name) = full_name(service)?;
    let own = service
        .pointer("/spec/clusterIPs")
        .and_then(Value::as_array);
    let own = own.into_iter().flatten().filter_map(Value::as_str);
    // "None" of a headless service is no address.
    let mut addresses: Vec<IpAddr> = own
        .chain(service.pointer("/spec/clusterIP").and_then(Value::as_str))
        .filter_map(|address| address.parse().ok())
        .collect();
    addresses.sort_unstable();
    addresses.dedup();
    let labels = picks(service);
    // Two services that pick by the same labels, or one by more of them, may
    // lead to the same pods.
    let same_pods = |other: &&Value| {
        let there = text(other, "/metadata/namespace").as_ref() == Some(&namespace);
        let within = |few: &serde_json::Map<String, Value>,
                      many: &serde_json::Map<String, Value>| {
            few.iter().all(|(key, value)| many.get(key) == Some(value))
        };
        let shared = labels.zip(picks(other));
        there && shared.is_some_and(|(own, other)| within(own, other) || within(other, own))
    };
    let siblings = all.iter().filter(|other| on_the_network(other));
    let outside: Vec<Value> = siblings
        .filter(same_pods)
        .flat_map(leads)
        .map(|(_, to)| to)
        .collect();
    let reached = |to: &Value| {
        if on_the_network(service) || outside.contains(to) {
            Some(true)
        } else if labels.is_none() || outside.iter().any(|o| o.is_string() != to.is_string()) {
            // Outside the cluster perhaps, or a port by its name there and by
            // its number here.
            None
        } else {
            Some(false)
        }
    };
    let ports: BTreeMap<u16, Option<bool>> = leads(service)
        .into_iter()
        .map(|(port, to)| (port, reached(&to)))
        .collect();
    Some(ClusterService {
        name: format!("{name}.{namespace}"),
        addresses,
        ports,
        ours: false,
    })
}

/// Whether the program that was told that its cluster answers at `told`
/// (`KUBERNETES_SERVICE_HOST`, which a cluster gives to what runs in it) runs
/// in the one of `services`.
pub(super) fn runs_in(services: &[ClusterService], told: Option<&str>) -> bool {
    let told = told.and_then(|address| address.trim().parse::<IpAddr>().ok());
    let mut own = services
        .iter()
        .filter(|one| one.name == "kubernetes.default");
    told.is_some_and(|told| own.any(|one| one.addresses.contains(&told)))
}

/// What a cluster publishes, and applying a reach to it.
pub struct ClusterReach {
    cluster: std::sync::Arc<Kubernetes>,
}

impl ClusterReach {
    /// Over `cluster`.
    #[must_use]
    pub fn new(cluster: std::sync::Arc<Kubernetes>) -> ClusterReach {
        ClusterReach { cluster }
    }
}

#[async_trait]
impl PublishedRoutes for ClusterReach {
    async fn published(&self) -> ProviderResult<Published> {
        let (ingresses, services) = tokio::join!(
            self.cluster.list("/apis/networking.k8s.io/v1/ingresses"),
            self.cluster.list("/api/v1/services"),
        );
        let mut published = parse_published(&ingresses?, &services?);
        let told = std::env::var("KUBERNETES_SERVICE_HOST").ok();
        let ours = runs_in(&published.cluster, told.as_deref());
        for service in &mut published.cluster {
            service.ours = ours;
        }
        Ok(published)
    }
}

fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'))
}

/// The `service` objects an ingress sends to.
fn backend_services(ingress: &Value) -> Vec<Value> {
    ingress
        .pointer("/spec/rules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|rule| {
            rule.pointer("/http/paths")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|path| path.pointer("/backend/service").cloned())
        .chain(ingress.pointer("/spec/defaultBackend/service").cloned())
        .collect()
}

/// Where an ingress sends, as `host:port`: each address and name the service
/// behind it has in the cluster, and its load balancer's.
fn backend_addresses(ingress: &Value, services: &[Value]) -> Vec<String> {
    let Some((namespace, _)) = full_name(ingress) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for backend in backend_services(ingress) {
        let Some(name) = text(&backend, "/name").filter(|name| plain(name)) else {
            continue;
        };
        let service = services
            .iter()
            .find(|s| full_name(s).is_some_and(|(ns, n)| ns == namespace && n == name));
        let port = backend
            .pointer("/port/number")
            .and_then(Value::as_u64)
            .or_else(|| {
                let named = text(&backend, "/port/name")?;
                service?
                    .pointer("/spec/ports")?
                    .as_array()?
                    .iter()
                    .find(|p| text(p, "/name").as_ref() == Some(&named))?
                    .get("port")?
                    .as_u64()
            });
        let Some(port) = port else {
            continue;
        };
        out.push(format!("{name}.{namespace}:{port}"));
        out.push(format!("{name}.{namespace}.svc:{port}"));
        out.push(format!("{name}.{namespace}.svc.cluster.local:{port}"));
        if let Some(service) = service {
            let own = text(service, "/spec/clusterIP").filter(|ip| ip != "None");
            for host in own.into_iter().chain(lb_addresses(service)) {
                out.push(if host.contains(':') {
                    format!("[{host}]:{port}")
                } else {
                    format!("{host}:{port}")
                });
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn backends(ingress: &Value) -> Vec<String> {
    let mut out: Vec<String> = backend_services(ingress)
        .iter()
        .filter_map(|service| text(service, "/name"))
        .filter(|name| plain(name))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The network policy that lets `allowed` and the ingress controller's
/// namespace reach the pods `selector` picks.
#[must_use]
pub fn policy(
    namespace: &str,
    service: &str,
    selector: &Value,
    ports: &[Value],
    allowed: &[Network],
    namespaces: &[String],
) -> Value {
    let mut from: Vec<Value> = allowed
        .iter()
        .map(|network| json!({ "ipBlock": { "cidr": network.to_string() } }))
        .collect();
    for each in namespaces {
        from.push(json!({
            "namespaceSelector": {
                "matchLabels": { "kubernetes.io/metadata.name": each }
            }
        }));
    }
    from.push(json!({ "podSelector": {} }));
    json!({
        "apiVersion": "networking.k8s.io/v1",
        "kind": "NetworkPolicy",
        "metadata": {
            "name": format!("{POLICY_PREFIX}{service}"),
            "namespace": namespace,
            "labels": { "app.kubernetes.io/managed-by": "paapeos" }
        },
        "spec": {
            "podSelector": { "matchLabels": selector },
            "policyTypes": ["Ingress"],
            "ingress": [if ports.is_empty() {
                json!({ "from": from })
            } else {
                json!({ "from": from, "ports": ports })
            }]
        }
    })
}

/// An object as written: without the fields the API server fills.
fn as_written(object: &Value) -> Value {
    let mut copy = object.clone();
    if let Some(metadata) = copy.get_mut("metadata").and_then(Value::as_object_mut) {
        for key in [
            "resourceVersion",
            "uid",
            "creationTimestamp",
            "generation",
            "managedFields",
            "selfLink",
        ] {
            metadata.remove(key);
        }
    }
    if let Some(object) = copy.as_object_mut() {
        object.remove("status");
    }
    copy
}

fn found<T>(result: ProviderResult<T>) -> ProviderResult<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(ProviderError::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether paapeOS wrote the network policy `object`.
fn ours(object: &Value) -> bool {
    object
        .pointer("/metadata/labels")
        .and_then(|l| l.get(MANAGED_BY))
        .and_then(Value::as_str)
        == Some("paapeos")
}

/// `Ingress <namespace>/<name>` or `NetworkPolicy <namespace>/<name>`.
fn parse_object(object: &str) -> Option<(&str, &str, &str)> {
    let (kind, rest) = object.split_once(' ')?;
    let (namespace, name) = rest.split_once('/')?;
    (plain(namespace) && plain(name)).then_some((kind, namespace, name))
}

impl ClusterReach {
    /// The first pod `selector` picks in `namespace` that uses the
    /// machine's network.
    async fn host_network(
        &self,
        namespace: &str,
        selector: &Value,
    ) -> ProviderResult<Option<String>> {
        let labels: Vec<String> = selector
            .as_object()
            .map(|map| {
                map.iter()
                    .filter_map(|(k, v)| Some(format!("{k}={}", v.as_str()?)))
                    .collect()
            })
            .unwrap_or_default();
        let pods = self
            .cluster
            .get(
                &format!("/api/v1/namespaces/{namespace}/pods"),
                &[("labelSelector", labels.join(","))],
            )
            .await?;
        Ok(pods
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|pod| pod.pointer("/spec/hostNetwork").and_then(Value::as_bool) == Some(true))
            .and_then(|pod| text(pod, "/metadata/name")))
    }

    async fn write(&self, object: &str, to: Option<&str>) -> ProviderResult<()> {
        let (kind, namespace, name) = parse_object(object)
            .ok_or_else(|| ProviderError::Invalid(format!("not an object: {object}")))?;
        match kind {
            "Ingress" => {
                let path =
                    format!("/apis/networking.k8s.io/v1/namespaces/{namespace}/ingresses/{name}");
                // Checked again at the moment of writing: a list the owner
                // wrote since the plan is never changed.
                let now = self.cluster.get(&path, &[]).await?;
                if annotation(&now, ALLOW_LIST).is_some() && annotation(&now, OWNER).is_none() {
                    return Err(ProviderError::Invalid(format!(
                        "{object} has an allow-list paapeOS did not write"
                    )));
                }
                let value = to
                    .map(serde_json::from_str::<Value>)
                    .transpose()
                    .map_err(|e| ProviderError::Invalid(e.to_string()))?
                    .and_then(|v| v.get(ALLOW_LIST).cloned())
                    .unwrap_or(Value::Null);
                let owner = if value.is_null() {
                    Value::Null
                } else {
                    json!("managed")
                };
                let patch =
                    json!({ "metadata": { "annotations": { ALLOW_LIST: value, OWNER: owner } } });
                self.cluster
                    .write(
                        Method::PATCH,
                        &path,
                        "application/merge-patch+json",
                        Some(&patch),
                    )
                    .await
            }
            "NetworkPolicy" => {
                if !name.starts_with(POLICY_PREFIX) {
                    return Err(ProviderError::Invalid(format!(
                        "{object} is not a policy paapeOS writes"
                    )));
                }
                let collection =
                    format!("/apis/networking.k8s.io/v1/namespaces/{namespace}/networkpolicies");
                let path = format!("{collection}/{name}");
                let now = found(self.cluster.get(&path, &[]).await)?;
                if now.as_ref().is_some_and(|p| !ours(p)) {
                    return Err(ProviderError::Invalid(format!(
                        "{object} was not written by paapeOS"
                    )));
                }
                match (to, now) {
                    (None, None) => Ok(()),
                    (None, Some(_)) => self.cluster.write(Method::DELETE, &path, "", None).await,
                    (Some(to), now) => {
                        let mut body: Value = serde_json::from_str(to)
                            .map_err(|e| ProviderError::Invalid(e.to_string()))?;
                        match now {
                            None => {
                                self.cluster
                                    .write(
                                        Method::POST,
                                        &collection,
                                        "application/json",
                                        Some(&body),
                                    )
                                    .await
                            }
                            Some(now) => {
                                if let (Some(version), Some(metadata)) = (
                                    now.pointer("/metadata/resourceVersion").cloned(),
                                    body.get_mut("metadata").and_then(Value::as_object_mut),
                                ) {
                                    metadata.insert("resourceVersion".into(), version);
                                }
                                self.cluster
                                    .write(Method::PUT, &path, "application/json", Some(&body))
                                    .await
                            }
                        }
                    }
                }
            }
            _ => Err(ProviderError::Invalid(format!("not an object: {object}"))),
        }
    }
}

#[async_trait]
impl ReachEnforcer for ClusterReach {
    async fn plan(&self, target: &Target) -> ProviderResult<Plan> {
        let mut plan = Plan {
            service: target.service.clone(),
            reach: target.reach,
            changes: Vec::new(),
            refusal: None,
            cut_off: Vec::new(),
            until_reload: false,
        };
        if target.reach != Reach::Internet && target.house.networks.is_empty() {
            plan.refusal = Some(Refusal::NoHouseNetworks);
            return Ok(plan);
        }
        if target.reach == Reach::Vpn && target.vpn.is_empty() {
            plan.refusal = Some(Refusal::NoVpnNetworks);
            return Ok(plan);
        }
        let Some(host) = target.url.as_deref().and_then(host_of) else {
            plan.refusal = Some(Refusal::NotFound);
            return Ok(plan);
        };
        let (ingresses, services) = tokio::join!(
            self.cluster.list("/apis/networking.k8s.io/v1/ingresses"),
            self.cluster.list("/api/v1/services"),
        );
        let (ingresses, services) = (ingresses?, services?);
        let leading: Vec<&Value> = ingresses
            .iter()
            .filter(|ingress| hosts(ingress).iter().any(|h| normal(h) == host))
            .collect();
        if leading.is_empty() {
            plan.refusal = Some(Refusal::NotFound);
            return Ok(plan);
        }
        if target.reach != Reach::Internet {
            if let Some(refusal) = allow_list_refusal(&target.routes) {
                plan.refusal = Some(refusal);
                return Ok(plan);
            }
        }
        let allowed = target.allowed();
        let wanted = (!allowed.is_empty()).then(|| {
            allowed
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        });
        let refuse = |mut plan: Plan, refusal: Refusal| {
            plan.refusal = Some(refusal);
            plan.changes.clear();
            Ok(plan)
        };
        let mut policies: Vec<(String, String, Option<String>)> = Vec::new();
        for ingress in &leading {
            let Some((namespace, name)) = full_name(ingress) else {
                continue;
            };
            let object = format!("Ingress {namespace}/{name}");
            let now = annotation(ingress, ALLOW_LIST);
            if !nginx(&class_of(ingress)) {
                if wanted.is_some() {
                    return refuse(
                        plan,
                        Refusal::ProxyNotSupported {
                            route: format!("{namespace}/{name}"),
                        },
                    );
                }
                continue;
            }
            if now.is_some() && annotation(ingress, OWNER).is_none() {
                return refuse(plan, Refusal::NotOurs { object });
            }
            let own = backends(ingress);
            if own.len() > 1 {
                return refuse(plan, Refusal::Shared { object });
            }
            for backend in &own {
                let shared = ingresses.iter().any(|other| {
                    full_name(other).is_some_and(|(ns, n)| ns == namespace && n != name)
                        && backends(other).contains(backend)
                        && !hosts(other).iter().any(|h| normal(h) == host)
                });
                if shared {
                    return refuse(
                        plan,
                        Refusal::Shared {
                            object: format!("Service {namespace}/{backend}"),
                        },
                    );
                }
            }
            if now != wanted {
                let fragment = |value: &Option<String>| {
                    value.as_ref().map(|v| json!({ ALLOW_LIST: v }).to_string())
                };
                plan.changes.push(Change {
                    object,
                    before: fragment(&now),
                    after: fragment(&wanted),
                });
            }
            let controller_namespace = controller(ingress, &services)
                .and_then(full_name)
                .map(|(ns, _)| ns);
            for backend in own {
                policies.push((namespace.clone(), backend, controller_namespace.clone()));
            }
        }
        policies.sort();
        policies.dedup();
        let mut let_in: Vec<String> = Vec::new();
        for (namespace, backend, controller_namespace) in policies {
            let object = format!("NetworkPolicy {namespace}/{POLICY_PREFIX}{backend}");
            let path = format!(
                "/apis/networking.k8s.io/v1/namespaces/{namespace}/networkpolicies/{POLICY_PREFIX}{backend}"
            );
            let before = found(self.cluster.get(&path, &[]).await)?;
            if before.as_ref().is_some_and(|p| !ours(p)) {
                return refuse(plan, Refusal::NotOurs { object });
            }
            let before = before.map(|p| as_written(&p));
            let after = match (&wanted, &controller_namespace) {
                (Some(_), Some(controller_namespace)) => {
                    let service = found(
                        self.cluster
                            .get(
                                &format!("/api/v1/namespaces/{namespace}/services/{backend}"),
                                &[],
                            )
                            .await,
                    )?;
                    let selector = service
                        .as_ref()
                        .and_then(|s| s.pointer("/spec/selector").cloned())
                        .filter(|s| s.as_object().is_some_and(|s| !s.is_empty()));
                    match (service, selector) {
                        (Some(service), Some(selector)) => {
                            if let Some(pod) = self.host_network(&namespace, &selector).await? {
                                return refuse(plan, Refusal::HostNetwork { pod });
                            }
                            let mut namespaces = vec![controller_namespace.clone()];
                            namespaces.extend(target.namespaces.iter().cloned());
                            namespaces.sort();
                            namespaces.dedup();
                            let_in.extend(namespaces.iter().cloned());
                            let_in.push(namespace.clone());
                            Some(policy(
                                &namespace,
                                &backend,
                                &selector,
                                &target_ports(&service),
                                &allowed,
                                &namespaces,
                            ))
                        }
                        _ => None,
                    }
                }
                // Without the controller's namespace a policy would cut
                // the proxy off: only the allow-list is written.
                _ => None,
            };
            if before != after {
                plan.changes.push(Change {
                    object,
                    before: before.map(|v| v.to_string()),
                    after: after.map(|v| v.to_string()),
                });
            }
        }
        if wanted.is_some() {
            plan.cut_off.push(format!(
                "addresses outside {}",
                wanted.clone().unwrap_or_default()
            ));
            if !let_in.is_empty() {
                let_in.sort();
                let_in.dedup();
                if let Ok(all) = self.cluster.list("/api/v1/namespaces").await {
                    for each in all.iter().filter_map(|n| text(n, "/metadata/name")) {
                        if !let_in.contains(&each) {
                            plan.cut_off.push(format!("namespace {each}"));
                        }
                    }
                } else {
                    plan.cut_off
                        .push(format!("every namespace but {}", let_in.join(", ")));
                }
            }
        }
        Ok(plan)
    }

    async fn apply(&self, plan: &Plan) -> ProviderResult<()> {
        if plan.refusal.is_some() {
            return Err(ProviderError::Invalid("the plan was refused".into()));
        }
        for change in &plan.changes {
            self.write(&change.object, change.after.as_deref()).await?;
        }
        Ok(())
    }

    async fn undo(&self, plan: &Plan) -> ProviderResult<()> {
        let mut first: Option<ProviderError> = None;
        for change in plan.changes.iter().rev() {
            if let Err(error) = self.write(&change.object, change.before.as_deref()).await {
                first.get_or_insert(error);
            }
        }
        first.map_or(Ok(()), Err)
    }
}
