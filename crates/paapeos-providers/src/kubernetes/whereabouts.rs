//! Where each service of the cluster runs now, and the hosts that lead to it:
//! read from the same lists as the relations of the topology. A pod that moved
//! is on its new node at the next reading.
use super::topology::{ended, identity, is_picked, list, node_of, owner_of, owners, selector};
use super::{ingress_addresses, strings, text, Kubernetes, ProviderError, ProviderResult, Value};
use paapeos_core::whereabouts::{Front, Program, Seen};
use std::collections::BTreeSet;
use std::net::IpAddr;

/// The label by which an `EndpointSlice` says whose it is.
const SLICE_OF: &str = "kubernetes.io/service-name";

/// Whether where `service` leads is written elsewhere than in its spec.
fn leads_elsewhere(service: &Value) -> bool {
    selector(service).is_none() && text(service, "/spec/externalName").is_none()
}

/// Where the services without a selector lead. The shipped role does not
/// grant it, so it is asked only when the configuration says that the role of
/// this cluster does, and only when some service needs it.
pub(super) async fn slices(cluster: &Kubernetes, services: &[Value]) -> ProviderResult<Vec<Value>> {
    if !cluster.endpoints || !services.iter().any(leads_elsewhere) {
        return Ok(Vec::new());
    }
    match cluster
        .list("/apis/discovery.k8s.io/v1/endpointslices")
        .await
    {
        // Those services are not known; the others are.
        Err(ProviderError::Unauthorized(_)) => Ok(Vec::new()),
        result => result,
    }
}

/// The addresses under `path` of `item`, a list of `{"ip": ...}`, and the one
/// under `one`.
fn addresses<'a>(item: &'a Value, path: &str, one: &str) -> impl Iterator<Item = IpAddr> + 'a {
    let one = item.pointer(one).and_then(Value::as_str);
    let all: Vec<&str> = list(item, path)
        .filter_map(|at| at["ip"].as_str())
        .collect();
    all.into_iter().chain(one).filter_map(|ip| ip.parse().ok())
}

/// The numbers `key` of the ports of `service`.
fn ports(service: &Value, key: &str) -> Vec<u16> {
    list(service, "/spec/ports")
        .filter_map(|port| u16::try_from(port[key].as_u64()?).ok())
        .collect()
}

/// `host:port`, as an address is written.
fn at(host: &str, port: Option<u64>) -> String {
    match port {
        Some(port) if host.contains(':') => format!("[{host}]:{port}"),
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

/// Where a service that picks no pod sends: the name that it stands for, or
/// the addresses that its slices hold.
fn outside(service: &Value, slices: &[Value]) -> Vec<String> {
    if selector(service).is_some() {
        return Vec::new();
    }
    if let Some(name) = text(service, "/spec/externalName") {
        let port = list(service, "/spec/ports").find_map(|port| port["port"].as_u64());
        return vec![at(&name, port)];
    }
    let Some((ns, name)) = identity(service) else {
        return Vec::new();
    };
    let own = slices.iter().filter(|slice| {
        let of = &slice["metadata"]["labels"][SLICE_OF];
        slice["metadata"]["namespace"] == ns && *of == name
    });
    let mut out = BTreeSet::new();
    for slice in own {
        let port = list(slice, "/ports").find_map(|port| port["port"].as_u64());
        for endpoint in list(slice, "/endpoints") {
            let hosts = list(endpoint, "/addresses").filter_map(Value::as_str);
            out.extend(hosts.map(|host| at(host, port)));
        }
    }
    out.into_iter().collect()
}

/// The hosts of `route` that lead to the service `name`, each with its path.
fn fronts<'a>(route: &'a Value, name: &'a str) -> impl Iterator<Item = Front> + 'a {
    let secure: Vec<String> = list(route, "/spec/tls")
        .flat_map(|entry| strings(entry, "/hosts"))
        .collect();
    let leads = move |backend: &Value| {
        backend.pointer("/service/name").and_then(Value::as_str) == Some(name)
    };
    let rest = leads(&route["spec"]["defaultBackend"]);
    list(route, "/spec/rules").flat_map(move |rule| {
        let Some(host) = rule["host"].as_str() else {
            return Vec::new();
        };
        let mut paths: Vec<&str> = list(rule, "/http/paths")
            .filter(|path| leads(&path["backend"]))
            .map(|path| path["path"].as_str().unwrap_or("/"))
            .collect();
        // A host without paths of its own is of the default one.
        if rest && list(rule, "/http/paths").next().is_none() {
            paths.push("/");
        }
        let front = |path: &str| Front {
            host: host.to_ascii_lowercase(),
            path: path.to_string(),
            tls: secure.iter().any(|own| own == host),
        };
        paths.into_iter().map(front).collect()
    })
}

/// The services of a cluster and where each runs, from its lists.
pub(super) fn seen(
    pods: &[Value],
    services: &[Value],
    routes: &[Value],
    sets: &[Value],
    slices: &[Value],
) -> Seen {
    let owners = owners(sets);
    let mut out = Seen::default();
    for pod in pods {
        let Some(node) = node_of(pod) else { continue };
        for ip in addresses(pod, "/status/hostIPs", "/status/hostIP") {
            out.nodes.insert(ip, node.to_string());
        }
        for ip in addresses(pod, "/status/podIPs", "/status/podIP") {
            out.instances.insert(ip, node.to_string());
        }
    }
    for route in routes {
        let own = ingress_addresses(route);
        out.entrances
            .extend(own.iter().filter_map(|ip| ip.parse::<IpAddr>().ok()));
    }
    for service in services {
        let Some((ns, name)) = identity(service) else {
            continue;
        };
        let mut program = Program {
            name: format!("{name}.{ns}"),
            own: strings(service, "/spec/clusterIPs")
                .into_iter()
                .chain(text(service, "/spec/clusterIP"))
                .filter_map(|ip| ip.parse().ok())
                .collect(),
            network: ingress_addresses(service),
            ports: ports(service, "port"),
            node_ports: ports(service, "nodePort"),
            outside: outside(service, slices),
            ..Program::default()
        };
        program
            .network
            .extend(strings(service, "/spec/externalIPs"));
        let of_it = |item: &&Value| identity(item).is_some_and(|(own, _)| own == ns);
        if let Some(selector) = selector(service) {
            let own = pods.iter().filter(of_it);
            for pod in own.filter(|pod| !ended(pod) && is_picked(pod, selector)) {
                program.machines.extend(node_of(pod).map(str::to_string));
                program
                    .instances
                    .extend(addresses(pod, "/status/podIPs", "/status/podIP"));
                if let Some(owner) = owner_of(pod, &owners) {
                    let (kind, name) = (owner["kind"].as_str(), owner["name"].as_str());
                    if let Some((kind, name)) = kind.zip(name) {
                        program.workloads.insert(format!("{kind}/{ns}/{name}"));
                    }
                }
            }
        }
        for route in routes.iter().filter(of_it) {
            program.fronts.extend(fronts(route, name));
        }
        out.programs.push(program);
    }
    out
}

#[cfg(test)]
mod tests;
