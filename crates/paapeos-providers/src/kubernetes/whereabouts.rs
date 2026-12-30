//! Where each service of the cluster runs now, and the hosts that lead to it:
//! read from the same lists as the relations of the topology. A pod that moved
//! is on its new node at the next reading.
use super::topology::{ended, identity, is_picked, list, node_of, owner_of, owners, selector};
use super::{
    has_tls, ingress_addresses, strings, text, Kubernetes, ProviderError, ProviderResult, Value,
};
use paapeos_core::whereabouts::{Front, Port, Program, Seen};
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

/// The containers of `pod` that run beside each other, for as long as it does.
fn containers(pod: &Value) -> impl Iterator<Item = &Value> {
    let beside = list(pod, "/spec/initContainers").filter(|one| one["restartPolicy"] == "Always");
    list(pod, "/spec/containers").chain(beside)
}

/// The container of `pod` that answers at `to`, a port by its number or its
/// name, and the number. The only one of a pod answers at all of its ports.
fn answers(pod: &Value, to: &Value) -> (Option<u16>, Option<String>) {
    let number = |port: &Value| u16::try_from(port.as_u64()?).ok();
    let is_it = |port: &&Value| port["name"] == *to || port["containerPort"] == *to;
    let declares = |one: &&Value| list(one, "/ports").any(|port| is_it(&port));
    let mut all = containers(pod);
    let one = all.next().filter(|_| all.next().is_none());
    let container = containers(pod).find(declares).or(one);
    let port = container.and_then(|one| list(one, "/ports").find(is_it));
    let port = port.and_then(|port| number(&port["containerPort"]));
    let name = container.and_then(|one| text(one, "/name"));
    (number(to).or(port), name)
}

/// The ports of `service`, each with what answers there in `pods`, its own.
fn ports(service: &Value, pods: &[&Value]) -> Vec<Port> {
    let number = |port: &Value| u16::try_from(port.as_u64()?).ok();
    let read = |port: &Value| {
        let to = Some(&port["targetPort"]).filter(|to| to.is_string() || to.as_u64() > Some(0));
        let to = to.unwrap_or(&port["port"]);
        let mut found = pods.iter().map(|pod| answers(pod, to));
        let (at, name) = found
            .find(|(_, name)| name.is_some())
            .unwrap_or((number(to), None));
        Some(Port {
            number: number(&port["port"])?,
            node: number(&port["nodePort"]),
            to: at,
            answers: name,
        })
    };
    list(service, "/spec/ports").filter_map(read).collect()
}

/// The number of the port of `service` that `backend`, of an ingress, names.
fn port_of(service: &Value, backend: &Value) -> Option<u16> {
    let port = backend.pointer("/service/port")?;
    let mut own = list(service, "/spec/ports");
    let named = own.find(|own| port["name"].is_string() && own["name"] == port["name"]);
    let number = named.map_or(&port["number"], |own| &own["port"]);
    u16::try_from(number.as_u64()?).ok()
}

/// Whether the program that was told that its cluster answers at `told` runs in
/// the one that was `seen`.
pub(super) fn runs_in(seen: &Seen, told: Option<&str>) -> bool {
    let told = told.and_then(|address| address.trim().parse::<IpAddr>().ok());
    let mut own = seen.programs.iter();
    let own = own.find(|one| one.name == "kubernetes.default");
    told.zip(own)
        .is_some_and(|(told, own)| own.own.contains(&told))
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

/// The hosts of `route` that lead to `service`, called `name`, each with its
/// path.
fn fronts<'a>(
    route: &'a Value,
    name: &'a str,
    service: &'a Value,
) -> impl Iterator<Item = Front> + 'a {
    let leads = move |backend: &Value| {
        backend.pointer("/service/name").and_then(Value::as_str) == Some(name)
    };
    let default = &route["spec"]["defaultBackend"];
    list(route, "/spec/rules").flat_map(move |rule| {
        let Some(host) = rule["host"].as_str() else {
            return Vec::new();
        };
        let paths = list(rule, "/http/paths").filter(|path| leads(&path["backend"]));
        let mut paths: Vec<(&str, &Value)> = paths
            .map(|path| (path["path"].as_str().unwrap_or("/"), &path["backend"]))
            .collect();
        // A host without paths of its own is of the default one.
        if leads(default) && list(rule, "/http/paths").next().is_none() {
            paths.push(("/", default));
        }
        let front = |(path, backend): (&str, &Value)| Front {
            host: host.to_ascii_lowercase(),
            path: path.to_string(),
            tls: has_tls(route, host),
            port: port_of(service, backend),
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
        let of_it = |item: &&Value| identity(item).is_some_and(|(own, _)| own == ns);
        let picks = |labels| {
            let own = pods.iter().filter(of_it);
            own.filter(|pod| !ended(pod) && is_picked(pod, labels))
                .collect()
        };
        let own: Vec<&Value> = selector(service).map(picks).unwrap_or_default();
        let outside = outside(service, slices);
        let mut program = Program {
            name: format!("{name}.{ns}"),
            own: strings(service, "/spec/clusterIPs")
                .into_iter()
                .chain(text(service, "/spec/clusterIP"))
                .filter_map(|ip| ip.parse().ok())
                .collect(),
            network: ingress_addresses(service),
            ports: ports(service, &own),
            untold: leads_elsewhere(service) && outside.is_empty(),
            outside,
            ..Program::default()
        };
        program
            .network
            .extend(strings(service, "/spec/externalIPs"));
        for pod in own {
            let node = node_of(pod).map(str::to_string);
            let called = text(pod, "/spec/hostname").or_else(|| text(pod, "/metadata/name"));
            program.each.extend(called.zip(node.clone()));
            program.machines.extend(node);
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
        for route in routes.iter().filter(of_it) {
            program.fronts.extend(fronts(route, name, service));
        }
        out.programs.push(program);
    }
    out
}

#[cfg(test)]
mod tests;
