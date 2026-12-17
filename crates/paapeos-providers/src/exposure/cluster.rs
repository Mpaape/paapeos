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
use paapeos_core::exposure::{normal, Network};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Method;
use serde_json::{json, Value};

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
            let allow_list: Vec<Network> = annotation(ingress, ALLOW_LIST)
                .or_else(|| annotation(ingress, ALLOW_LIST_NEW))
                .map(|list| list.split(',').filter_map(Network::parse).collect())
                .unwrap_or_default();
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
                public: None,
                sign_in,
                allow_list,
                client_address: front.map(keeps_client_address),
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
    Published { routes, listeners }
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
        Ok(parse_published(&ingresses?, &services?))
    }
}

fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'))
}

fn backends(ingress: &Value) -> Vec<String> {
    let mut out: Vec<String> = ingress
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
        .filter_map(|path| text(&path, "/backend/service/name"))
        .chain(text(ingress, "/spec/defaultBackend/service/name"))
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
    allowed: &[Network],
    controller_namespace: &str,
) -> Value {
    let mut from: Vec<Value> = allowed
        .iter()
        .map(|network| json!({ "ipBlock": { "cidr": network.to_string() } }))
        .collect();
    from.push(json!({
        "namespaceSelector": {
            "matchLabels": { "kubernetes.io/metadata.name": controller_namespace }
        }
    }));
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
            "ingress": [{ "from": from }]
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

/// `Ingress <namespace>/<name>` or `NetworkPolicy <namespace>/<name>`.
fn parse_object(object: &str) -> Option<(&str, &str, &str)> {
    let (kind, rest) = object.split_once(' ')?;
    let (namespace, name) = rest.split_once('/')?;
    (plain(namespace) && plain(name)).then_some((kind, namespace, name))
}

impl ClusterReach {
    async fn write(&self, object: &str, to: Option<&str>) -> ProviderResult<()> {
        let (kind, namespace, name) = parse_object(object)
            .ok_or_else(|| ProviderError::Invalid(format!("not an object: {object}")))?;
        match kind {
            "Ingress" => {
                let value = to
                    .map(serde_json::from_str::<Value>)
                    .transpose()
                    .map_err(|e| ProviderError::Invalid(e.to_string()))?
                    .and_then(|v| v.get(ALLOW_LIST).cloned())
                    .unwrap_or(Value::Null);
                let patch = json!({ "metadata": { "annotations": { ALLOW_LIST: value } } });
                self.cluster
                    .write(
                        Method::PATCH,
                        &format!(
                            "/apis/networking.k8s.io/v1/namespaces/{namespace}/ingresses/{name}"
                        ),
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
        let mut policies: Vec<(String, String, Option<String>)> = Vec::new();
        for ingress in leading {
            let Some((namespace, name)) = full_name(ingress) else {
                continue;
            };
            let now = annotation(ingress, ALLOW_LIST);
            if now != wanted {
                let fragment = |value: &Option<String>| {
                    value.as_ref().map(|v| json!({ ALLOW_LIST: v }).to_string())
                };
                plan.changes.push(Change {
                    object: format!("Ingress {namespace}/{name}"),
                    before: fragment(&now),
                    after: fragment(&wanted),
                });
            }
            let controller_namespace = controller(ingress, &services)
                .and_then(full_name)
                .map(|(ns, _)| ns);
            for backend in backends(ingress) {
                policies.push((namespace.clone(), backend, controller_namespace.clone()));
            }
        }
        policies.sort();
        policies.dedup();
        for (namespace, backend, controller_namespace) in policies {
            let path = format!(
                "/apis/networking.k8s.io/v1/namespaces/{namespace}/networkpolicies/{POLICY_PREFIX}{backend}"
            );
            let before = found(self.cluster.get(&path, &[]).await)?.map(|p| as_written(&p));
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
                    match service.and_then(|s| s.pointer("/spec/selector").cloned()) {
                        Some(selector) if selector.as_object().is_some_and(|s| !s.is_empty()) => {
                            Some(policy(
                                &namespace,
                                &backend,
                                &selector,
                                &allowed,
                                controller_namespace,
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
                    object: format!("NetworkPolicy {namespace}/{POLICY_PREFIX}{backend}"),
                    before: before.map(|v| v.to_string()),
                    after: after.map(|v| v.to_string()),
                });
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
