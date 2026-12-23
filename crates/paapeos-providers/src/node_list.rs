//! Machines from a plain list, for a house with no Kubernetes and no
//! Prometheus: a `node_exporter` is read directly, any other address is only
//! asked whether it answers.

use crate::exposition::{self, Line};
use crate::netprobe::NetProber;
use crate::prometheus::{build_filesystems, build_pools, is_real_filesystem, Sample};
use async_trait::async_trait;
use paapeos_core::model::{Filesystem, Machine, Pool};
use paapeos_core::ports::{MachineProvider, NetworkProber, ProviderResult};
use reqwest::Client;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use url::Url;

/// The most machines one list may name.
pub const MAX_NODES: usize = 64;

#[derive(Debug, PartialEq)]
enum Address {
    /// The URL of a `node_exporter`'s page of metrics.
    Exporter(String),
    /// A port that is only asked whether it answers.
    Port(String, u16),
}

#[derive(Debug, PartialEq)]
struct Node {
    name: String,
    /// The address without its scheme, such as `192.0.2.11:9100`.
    instance: String,
    address: Address,
}

/// Processor seconds counted since a machine started.
#[derive(Clone, Copy)]
struct Cpu {
    idle: f64,
    total: f64,
}

/// The counters of the last reading and what they gave.
struct Reading {
    cpu: Cpu,
    percent: Option<f64>,
}

/// A [`MachineProvider`] over the machines a configuration lists.
pub struct NodeList {
    client: Client,
    prober: NetProber,
    nodes: Vec<Node>,
    /// The time limit of a port; a page of metrics has the client's.
    limit: Duration,
    readings: Mutex<HashMap<String, Reading>>,
    /// Why each machine gave no page, as it was last logged.
    told: Mutex<HashMap<String, String>>,
}

impl NodeList {
    /// The machines of `entries`, each `name=address`: `http://` or
    /// `https://` for a `node_exporter`, `tcp://host:port` for a port.
    ///
    /// # Errors
    ///
    /// A sentence on the first wrong entry: none or more than [`MAX_NODES`],
    /// no name or address, another scheme, credentials, or a name or address
    /// listed twice.
    pub fn new(client: Client, entries: &[String], limit: Duration) -> Result<NodeList, String> {
        if entries.is_empty() || entries.len() > MAX_NODES {
            return Err(format!(
                "options.nodes must list from 1 to {MAX_NODES} entries of the form name=address"
            ));
        }
        let mut names = HashSet::new();
        let mut instances = HashSet::new();
        let mut nodes = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let node = node(entry).map_err(|why| format!("options.nodes[{index}]: {why}"))?;
            if !names.insert(node.name.clone()) {
                return Err(format!(
                    "options.nodes lists the name {:?} twice",
                    node.name
                ));
            }
            if !instances.insert(node.instance.clone()) {
                return Err(format!(
                    "options.nodes lists the address {:?} twice",
                    node.instance
                ));
            }
            nodes.push(node);
        }
        Ok(NodeList {
            prober: NetProber::new(client.clone()),
            client,
            nodes,
            limit,
            readings: Mutex::new(HashMap::new()),
            told: Mutex::new(HashMap::new()),
        })
    }

    /// The page of the `node_exporter` of the machine `name`; `None` when it
    /// gives none, and then the log says why.
    async fn read(&self, name: &str, url: &str) -> Option<Vec<Line>> {
        let page = self.fetch(url).await;
        self.log(name, page.as_ref().err().map(String::as_str));
        page.ok()
    }

    /// The page at `url`, or why there is none; never with the address.
    async fn fetch(&self, url: &str) -> Result<Vec<Line>, String> {
        let page = exposition::page(self.client.get(url), "node-list")
            .await
            .map_err(|error| error.message().to_string())?;
        let lines = exposition::parse(&page);
        // Something else answering at that address is not the machine.
        if lines.iter().any(|line| line.metric.starts_with("node_")) {
            Ok(lines)
        } else {
            Err("node-list: the page it answers with has no node_ line".to_string())
        }
    }

    /// Logs why the machine `name` is shown as down, when that is news.
    fn log(&self, name: &str, trouble: Option<&str>) {
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(reason) = news(&mut told, name, trouble) {
            tracing::warn!(machine = name, reason, "a machine is shown as down");
        }
    }

    /// The pages of every `node_exporter` that answers, read together.
    async fn pages(&self) -> Vec<(&Node, Vec<Line>)> {
        let reads = self.nodes.iter().map(|node| async move {
            match &node.address {
                Address::Exporter(url) => {
                    self.read(&node.name, url).await.map(|lines| (node, lines))
                }
                Address::Port(..) => None,
            }
        });
        futures::future::join_all(reads)
            .await
            .into_iter()
            .flatten()
            .collect()
    }

    /// Processor use since the last reading; `None` on the first one.
    fn cpu_percent(&self, instance: &str, now: Cpu) -> Option<f64> {
        let mut readings = self.readings.lock().unwrap_or_else(PoisonError::into_inner);
        let percent = match readings.get(instance) {
            None => None,
            Some(last) => {
                let idle = now.idle - last.cpu.idle;
                let total = now.total - last.cpu.total;
                // Two screens asking at once: too little time to say
                // anything new, so the older counters stay.
                if (0.0..1.0).contains(&total) {
                    return last.percent;
                }
                // Negative when the machine started again.
                (total > 0.0 && idle >= 0.0)
                    .then(|| (100.0 * (1.0 - idle / total)).clamp(0.0, 100.0))
            }
        };
        readings.insert(instance.to_string(), Reading { cpu: now, percent });
        percent
    }

    fn machine(&self, node: &Node, lines: &[Line]) -> Machine {
        let value = |metric: &str| {
            lines
                .iter()
                .find(|line| line.metric == metric)
                .map(|line| line.value)
        };
        let root = |metric: &str| {
            lines
                .iter()
                .find(|line| line.metric == metric && line.label("mountpoint") == "/")
                .and_then(|line| whole(line.value))
        };
        let total = value("node_memory_MemTotal_bytes");
        let memory_percent = total
            .zip(value("node_memory_MemAvailable_bytes"))
            .filter(|(total, _)| *total > 0.0)
            .map(|(total, available)| (100.0 * (1.0 - available / total)).clamp(0.0, 100.0));
        let mut cpu = Cpu {
            idle: 0.0,
            total: 0.0,
        };
        for line in lines
            .iter()
            .filter(|l| l.metric == "node_cpu_seconds_total")
        {
            cpu.total += line.value;
            if line.label("mode") == "idle" {
                cpu.idle += line.value;
            }
        }
        Machine {
            cpu_percent: (cpu.total > 0.0)
                .then(|| self.cpu_percent(&node.instance, cpu))
                .flatten(),
            memory_percent,
            memory_total_bytes: total.and_then(whole),
            root_avail_bytes: root("node_filesystem_avail_bytes"),
            root_size_bytes: root("node_filesystem_size_bytes"),
            ..silent(node, true)
        }
    }
}

/// What to log after a reading of the machine `name` that gave `trouble`:
/// a reason once, again when it changes, and again after the machine
/// answered in between.
fn news<'a>(
    told: &mut HashMap<String, String>,
    name: &str,
    trouble: Option<&'a str>,
) -> Option<&'a str> {
    let Some(reason) = trouble else {
        told.remove(name);
        return None;
    };
    let before = told.insert(name.to_string(), reason.to_string());
    (before.as_deref() != Some(reason)).then_some(reason)
}

/// A machine about which only whether it answers is known.
fn silent(node: &Node, up: bool) -> Machine {
    Machine {
        name: node.name.clone(),
        instance: node.instance.clone(),
        up,
        cpu_percent: None,
        memory_percent: None,
        memory_total_bytes: None,
        root_avail_bytes: None,
        root_size_bytes: None,
    }
}

fn whole(value: f64) -> Option<u64> {
    // Saturating cast of a finite, non-negative value.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (value >= 0.0).then(|| value.round() as u64)
}

/// One `name=address` entry. The errors never repeat the address: it may
/// have been written with a password in it.
fn node(entry: &str) -> Result<Node, &'static str> {
    let (name, address) = entry.split_once('=').ok_or("write it as name=address")?;
    let (name, address) = (name.trim(), address.trim());
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err("the name is missing or not text");
    }
    let url = Url::parse(address).map_err(|_| "the address is not a URL")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("an address carries no user or password");
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("an address has no query or fragment");
    }
    let host = url
        .host_str()
        .filter(|host| !host.is_empty())
        .ok_or("the address has no host")?;
    let path = url.path().trim_end_matches('/');
    let (instance, address) = match url.scheme() {
        "http" | "https" => {
            let port = url.port_or_known_default().ok_or("the port is missing")?;
            let base = url.as_str().trim_end_matches('/');
            (
                format!("{host}:{port}{path}"),
                Address::Exporter(format!("{base}/metrics")),
            )
        }
        "tcp" => {
            let port = url.port().ok_or("a tcp address needs a port")?;
            if !path.is_empty() {
                return Err("a tcp address has no path");
            }
            // The brackets of an IPv6 address are the URL's, not the host's.
            let bare = host.trim_start_matches('[').trim_end_matches(']');
            (
                format!("{host}:{port}"),
                Address::Port(bare.to_string(), port),
            )
        }
        _ => return Err("an address starts with http://, https:// or tcp://"),
    };
    Ok(Node {
        name: name.to_string(),
        instance,
        address,
    })
}

/// The samples of the metrics named, as if Prometheus had answered for this
/// machine, so that its joins serve here too.
fn samples(node: &Node, lines: &[Line], metrics: &[&str]) -> Vec<Sample> {
    lines
        .iter()
        .filter(|line| metrics.contains(&line.metric.as_str()))
        .filter(|line| {
            !line.metric.starts_with("node_filesystem_")
                || is_real_filesystem(line.label("fstype"), line.label("mountpoint"))
        })
        .map(|line| {
            let mut labels = line.labels.clone();
            labels.insert("__name__".to_string(), line.metric.clone());
            labels.insert("instance".to_string(), node.instance.clone());
            Sample {
                labels,
                value: line.value,
            }
        })
        .collect()
}

/// The name the configuration gives each machine, as `node_uname_info` would
/// give it to Prometheus.
fn names(nodes: &[Node]) -> Vec<Sample> {
    nodes
        .iter()
        .map(|node| Sample {
            labels: HashMap::from([
                ("instance".to_string(), node.instance.clone()),
                ("nodename".to_string(), node.name.clone()),
            ]),
            value: 1.0,
        })
        .collect()
}

#[async_trait]
impl MachineProvider for NodeList {
    async fn machines(&self) -> ProviderResult<Vec<Machine>> {
        let reads = self.nodes.iter().map(|node| async move {
            match &node.address {
                Address::Exporter(url) => match self.read(&node.name, url).await {
                    Some(lines) => self.machine(node, &lines),
                    None => silent(node, false),
                },
                Address::Port(host, port) => {
                    let outcome =
                        tokio::time::timeout(self.limit, self.prober.tcp(host, *port)).await;
                    silent(node, outcome.is_ok_and(|outcome| outcome.up))
                }
            }
        });
        let mut machines = futures::future::join_all(reads).await;
        machines.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(machines)
    }

    async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>> {
        let (mut size, mut avail) = (Vec::new(), Vec::new());
        for (node, lines) in self.pages().await {
            size.extend(samples(node, &lines, &["node_filesystem_size_bytes"]));
            avail.extend(samples(node, &lines, &["node_filesystem_avail_bytes"]));
        }
        Ok(build_filesystems(&names(&self.nodes), &size, &avail))
    }

    async fn pools(&self) -> ProviderResult<Vec<Pool>> {
        let mut states = Vec::new();
        for (node, lines) in self.pages().await {
            states.extend(samples(node, &lines, &["node_zfs_zpool_state"]));
        }
        Ok(build_pools(&names(&self.nodes), &states))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use axum::Router;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    const FIXTURE: &str = include_str!("../tests/fixtures/node-list/metrics.txt");

    fn list(entries: &[String]) -> Result<NodeList, String> {
        NodeList::new(Client::new(), entries, Duration::from_secs(3))
    }

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    /// An address nothing listens on.
    fn closed() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().to_string()
    }

    #[test]
    fn wrong_and_duplicate_entries_are_refused() {
        for wrong in [
            "alpha",
            "=http://192.0.2.1:9100",
            "a=192.0.2.1:9100",
            "a=ftp://192.0.2.1",
            "a=tcp://192.0.2.1",
            "a=tcp://192.0.2.1:22/x",
            "a=http://u:secret@192.0.2.1:9100",
            "a=http://192.0.2.1:9100?x=1",
        ] {
            let error = list(&[wrong.to_string()]).err().expect(wrong);
            assert!(!error.contains("secret"), "{error}");
        }
        for twice in [
            ["a=tcp://192.0.2.1:22", "a=tcp://192.0.2.2:22"],
            ["a=http://192.0.2.1:9100", "b=http://192.0.2.1:9100/"],
        ] {
            let error = list(&twice.map(String::from)).err().expect("refused");
            assert!(error.contains("twice"), "{error}");
        }
        assert!(list(&[]).is_err());
        let many: Vec<String> = (0..=MAX_NODES)
            .map(|n| format!("n{n}=tcp://192.0.2.1:{}", n + 1))
            .collect();
        assert!(list(&many).is_err());
        assert!(list(&many[..MAX_NODES]).is_ok());
        assert!(list(&["a=tcp://[2001:db8::1]:22".to_string()]).is_ok());
    }

    #[test]
    fn why_a_machine_is_down_is_told_once_until_it_changes_or_it_answers() {
        let mut told = HashMap::new();
        let mut log = |name: &str, trouble: Option<&'static str>| news(&mut told, name, trouble);
        assert_eq!(log("nas", Some("timed out")), Some("timed out"));
        assert_eq!(log("nas", Some("timed out")), None);
        // Another machine has its own.
        assert_eq!(log("tower", Some("timed out")), Some("timed out"));
        assert_eq!(log("nas", Some("HTTP 500")), Some("HTTP 500"));
        assert_eq!(log("nas", Some("HTTP 500")), None);
        assert_eq!(log("nas", None), None);
        assert_eq!(log("nas", Some("HTTP 500")), Some("HTTP 500"));
    }

    #[tokio::test]
    async fn nodes_that_do_not_answer_are_down_and_the_others_are_read() {
        let readings = Arc::new(AtomicU32::new(0));
        let app = Router::new().route(
            "/metrics",
            get(move || {
                let first = readings.fetch_add(1, Ordering::SeqCst) == 0;
                async move {
                    if first {
                        FIXTURE.to_string()
                    } else {
                        // Ten seconds later, one of the two cores busy.
                        FIXTURE
                            .replace("mode=\"idle\"} 21.92", "mode=\"idle\"} 31.92")
                            .replace("mode=\"user\"} 6.04", "mode=\"user\"} 16.04")
                    }
                }
            }),
        );
        let url = serve(app).await;
        let port = url.trim_start_matches("http://").to_string();
        let open = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let answering = open.local_addr().unwrap();
        let gone = closed();
        let silent = closed();
        let nodes = list(&[
            format!("alpha={url}"),
            format!("beta=http://{gone}"),
            format!("gamma=tcp://{answering}"),
            format!("omega=tcp://{silent}"),
            format!("zeta={url}/elsewhere"),
        ])
        .unwrap();

        let machines = nodes.machines().await.unwrap();
        let up: Vec<(&str, bool)> = machines.iter().map(|m| (m.name.as_str(), m.up)).collect();
        assert_eq!(
            up,
            [
                ("alpha", true),
                ("beta", false),
                ("gamma", true),
                ("omega", false),
                ("zeta", false),
            ]
        );
        let alpha = &machines[0];
        assert_eq!(alpha.instance, port);
        assert_eq!(alpha.cpu_percent, None, "one reading says nothing");
        let memory = alpha.memory_percent.unwrap();
        assert!((memory - 9.366).abs() < 0.001, "{memory}");
        assert_eq!(alpha.memory_total_bytes, Some(16_758_353_920));
        assert_eq!(alpha.root_avail_bytes, Some(91_455_770_624));
        assert_eq!(alpha.root_size_bytes, Some(154_993_672_192));
        // 20 seconds counted, 10 of them idle.
        let cpu = nodes.machines().await.unwrap()[0].cpu_percent;
        assert!((cpu.unwrap() - 50.0).abs() < 0.001, "{cpu:?}");
        // The same counters again: what was last known.
        assert_eq!(nodes.machines().await.unwrap()[0].cpu_percent, cpu);

        let filesystems = nodes.filesystems().await.unwrap();
        assert_eq!(filesystems.len(), 1, "{filesystems:?}");
        assert_eq!(filesystems[0].machine, "alpha");
        assert_eq!(filesystems[0].mountpoint, "/");
        let pools = nodes.pools().await.unwrap();
        assert_eq!(pools.len(), 1);
        assert_eq!(
            (pools[0].machine.as_str(), pools[0].state.as_str()),
            ("alpha", "degraded")
        );
    }
}
