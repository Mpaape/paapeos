//! Nodes, virtual machines and containers of a Proxmox VE cluster,
//! read-only: it never starts, stops or restarts anything.
//!
//! In neutral words (ADR 24) a QEMU guest is a
//! [`WorkloadKind::VirtualMachine`] and an LXC container a
//! [`WorkloadKind::Unit`]; its scope is the node it is on and its name the
//! guest's, or its number (`vmid`) when the name cannot stand in a
//! reference or another guest of the node has it too.
//!
//! Calls, all under `/api2/json`: `GET /cluster/resources`, `/version`,
//! `/nodes/{node}/{qemu|lxc}/{vmid}/status/current` and
//! `/nodes/{node}/tasks`. The shapes of the answers come from the product's
//! documentation and have not been tried against a server, so the parsers
//! take a number or a flag written either way and skip what they cannot read.

use crate::http::{base, expect, json, secret, text, HttpSettings};
use async_trait::async_trait;
use paapeos_core::model::{
    time, App, ClusterNode, Filesystem, Machine, Workload, WorkloadKind, WorkloadRef, WorkloadVerb,
};
use paapeos_core::ports::{
    ClusterProvider, MachineProvider, ProviderError, ProviderResult, WorkloadDiagnostics,
};
use paapeos_core::workload::{
    Diagnosis, Instance, InstanceLogs, LogLimits, Phase, Reason, WorkloadEvent, MAX_EVENTS,
};
use reqwest::header::{HeaderValue, AUTHORIZATION};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

/// What this adapter can do to a guest: read, never change.
const VERBS: [WorkloadVerb; 1] = [WorkloadVerb::Diagnose];
/// The API answers `200` with what the token may see and leaves the rest
/// out, so no node at all is a permission that is missing.
const NO_NODE: &str = "proxmox: the answer lists no node. The API leaves out what a token may \
                       not read: give it the PVEAuditor role on / (a token with privilege \
                       separation needs a permission of its own)";

/// The Proxmox VE adapter.
pub struct Proxmox {
    client: Client,
    url: String,
    token_file: PathBuf,
}

/// A node of `GET /cluster/resources`.
struct Node {
    name: String,
    online: bool,
    /// Processor use, from 0 to 1.
    cpu: Option<f64>,
    mem: Option<u64>,
    maxmem: Option<u64>,
    disk: Option<u64>,
    maxdisk: Option<u64>,
}

/// A virtual machine or container of `GET /cluster/resources`.
struct Guest {
    kind: WorkloadKind,
    /// `qemu` or `lxc`, as the paths of the API say it.
    path: &'static str,
    vmid: u64,
    node: String,
    /// The name of its workload.
    name: String,
    status: String,
    /// What high availability wants of it, when it looks after it.
    hastate: Option<String>,
}

/// The nodes and guests one call lists, sorted by name.
struct Resources {
    nodes: Vec<Node>,
    guests: Vec<Guest>,
}

impl Proxmox {
    /// The adapter for the API at `url` (usually port 8006); `token_file`
    /// holds `user@realm!name=secret`, the token as the API takes it.
    #[must_use]
    pub fn new(client: Client, url: &str, token_file: PathBuf) -> Proxmox {
        Proxmox {
            client,
            url: base(url),
            token_file,
        }
    }

    /// Builds the adapter with a client of its own, which also trusts
    /// `ca_file`, the authority of the cluster.
    ///
    /// # Errors
    ///
    /// When the HTTP client cannot be built.
    pub fn from_settings(
        url: &str,
        token_file: PathBuf,
        ca_file: Option<&PathBuf>,
        http: &HttpSettings,
    ) -> ProviderResult<Proxmox> {
        Ok(Proxmox::new(
            crate::http::client(http, ca_file)?,
            url,
            token_file,
        ))
    }

    /// The `data` of one `GET`.
    async fn get(&self, path: &str, query: &[(&str, String)]) -> ProviderResult<Value> {
        let token = secret(&self.token_file, "proxmox token").await?;
        let mut authorization =
            HeaderValue::from_str(&format!("PVEAPIToken={token}")).map_err(|_| {
                ProviderError::Invalid("proxmox: the token file does not hold a token".to_string())
            })?;
        authorization.set_sensitive(true);
        let request = self
            .client
            .get(format!("{}/api2/json{path}", self.url))
            .query(query)
            .header(AUTHORIZATION, authorization);
        let mut body = json(request, "proxmox").await?;
        Ok(body.get_mut("data").map(Value::take).unwrap_or_default())
    }

    async fn resources(&self) -> ProviderResult<Resources> {
        parse_resources(&self.get("/cluster/resources", &[]).await?)
    }
}

/// A number the API may write as such or as text.
fn number(value: &Value, key: &str) -> Option<f64> {
    let value = value.get(key)?;
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| n.is_finite() && *n >= 0.0)
}

/// Like [`number`], for counts.
fn count(value: &Value, key: &str) -> Option<u64> {
    let value = value.get(key)?;
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

/// The `data` of `GET /cluster/resources`; templates are left out.
fn parse_resources(data: &Value) -> ProviderResult<Resources> {
    let items = expect(Some(data), "proxmox", "data")?;
    let mut nodes = Vec::new();
    let mut guests = Vec::new();
    for item in items {
        let node = text(item, "/node").filter(|node| WorkloadRef::is_part(node));
        let Some(node) = node else {
            continue;
        };
        let status = text(item, "/status").unwrap_or_default();
        let (kind, path) = match text(item, "/type").as_deref() {
            Some("node") => {
                nodes.push(Node {
                    name: node,
                    online: status == "online",
                    cpu: number(item, "cpu"),
                    mem: count(item, "mem"),
                    maxmem: count(item, "maxmem"),
                    disk: count(item, "disk"),
                    maxdisk: count(item, "maxdisk"),
                });
                continue;
            }
            Some("qemu") => (WorkloadKind::VirtualMachine, "qemu"),
            Some("lxc") => (WorkloadKind::Unit, "lxc"),
            _ => continue,
        };
        let template = item.get("template").and_then(Value::as_bool) == Some(true)
            || count(item, "template") == Some(1);
        let Some(vmid) = count(item, "vmid").filter(|_| !template) else {
            continue;
        };
        guests.push(Guest {
            kind,
            path,
            vmid,
            node,
            name: text(item, "/name").unwrap_or_default(),
            status,
            hastate: text(item, "/hastate"),
        });
    }
    if nodes.is_empty() {
        return Err(ProviderError::Unauthorized(NO_NODE.to_string()));
    }
    name_guests(&mut guests);
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    guests.sort_by(|a, b| a.node.cmp(&b.node).then(a.name.cmp(&b.name)));
    Ok(Resources { nodes, guests })
}

/// Gives each guest the name of its workload: its own when a reference can
/// hold it and no other guest of its node has it, else its number. A name
/// of digits only could be another guest's number, so it gives way too.
fn name_guests(guests: &mut [Guest]) {
    let mut used: HashMap<(String, String), usize> = HashMap::new();
    for guest in guests.iter() {
        *used
            .entry((guest.node.clone(), guest.name.clone()))
            .or_default() += 1;
    }
    for guest in guests {
        let own = WorkloadRef::is_part(&guest.name)
            && !guest.name.bytes().all(|b| b.is_ascii_digit())
            && used.get(&(guest.node.clone(), guest.name.clone())) == Some(&1);
        if !own {
            guest.name = guest.vmid.to_string();
        }
    }
}

/// A guest that is stopped is wanted by no one, unless high availability
/// says it should be started; anything else that does not run is not ready.
fn workload(guest: &Guest) -> Workload {
    let running = guest.status == "running";
    let off = guest.status == "stopped" && guest.hastate.as_deref() != Some("started");
    Workload {
        source: String::new(),
        scope: guest.node.clone(),
        name: guest.name.clone(),
        kind: guest.kind,
        ready: u64::from(running),
        desired: u64::from(!off),
        verbs: VERBS.to_vec(),
        rollout: None,
    }
}

fn machine(node: &Node) -> Machine {
    // What an offline node last reported is not what it is doing now.
    let live = |value: Option<u64>| value.filter(|_| node.online);
    let total = live(node.maxmem).filter(|total| *total > 0);
    let root = live(node.maxdisk).filter(|size| *size > 0);
    #[allow(clippy::cast_precision_loss)]
    let memory_percent = total
        .zip(node.mem)
        .map(|(total, used)| (used as f64 / total as f64 * 100.0).min(100.0));
    Machine {
        name: node.name.clone(),
        instance: node.name.clone(),
        up: node.online,
        cpu_percent: node
            .cpu
            .filter(|_| node.online)
            .map(|cpu| (cpu * 100.0).min(100.0)),
        memory_percent,
        memory_total_bytes: total,
        root_avail_bytes: root
            .zip(node.disk)
            .map(|(size, used)| size.saturating_sub(used)),
        root_size_bytes: root,
    }
}

/// How a task of the node's log ended: the API says `OK`, `WARNINGS: n` or
/// the error itself. `None` while it runs, which it says as `RUNNING`.
fn outcome(task: &Value) -> Option<String> {
    text(task, "/status").filter(|status| status != "RUNNING")
}

/// A task that has ended with something else than success.
fn failed(task: &Value) -> bool {
    outcome(task).is_some_and(|status| status != "OK" && !status.starts_with("WARNINGS"))
}

/// The tasks of one guest, newest first.
fn newest_first(tasks: &[Value]) -> Vec<&Value> {
    let mut tasks: Vec<&Value> = tasks.iter().collect();
    tasks.sort_by_key(|task| std::cmp::Reverse(count(task, "starttime")));
    tasks
}

/// `GET .../tasks?vmid=` as events.
fn events(tasks: &[Value], object: &str) -> Vec<WorkloadEvent> {
    newest_first(tasks)
        .into_iter()
        .filter_map(|task| {
            let kind = text(task, "/type")?;
            let status = outcome(task);
            let warning = status.as_deref().is_some_and(|status| status != "OK");
            Some(WorkloadEvent {
                at: count(task, "endtime")
                    .or_else(|| count(task, "starttime"))
                    .map(time::rfc3339),
                warning,
                object: object.to_string(),
                message: format!("{kind}: {}", status.as_deref().unwrap_or("running")),
                reason: kind,
                count: 1,
            })
        })
        .take(MAX_EVENTS)
        .collect()
}

/// The guest as its one instance, from `status/current` and its tasks. A
/// guest that does not run says why: its latest start failed, or high
/// availability wants it running.
fn instance(guest: &Guest, current: &Value, tasks: &[Value], now: u64) -> Instance {
    let status = text(current, "/status").unwrap_or_else(|| guest.status.clone());
    let paused = status == "paused" || text(current, "/qmpstatus").as_deref() == Some("paused");
    let running = status == "running" && !paused;
    let lock = text(current, "/lock").map(|lock| format!("lock: {lock}"));
    let failed_start = newest_first(tasks)
        .into_iter()
        .find(|task| {
            matches!(
                text(task, "/type").as_deref(),
                Some("qmstart" | "vzstart" | "qmresume" | "vzresume")
            )
        })
        .filter(|task| failed(task))
        .and_then(|task| text(task, "/status"));
    let hastate = guest.hastate.as_deref();
    let (phase, reason, detail) = if paused {
        (Phase::Stopped, None, Some("paused".to_string()))
    } else if running {
        (Phase::Running, None, lock)
    } else if status != "stopped" {
        (Phase::Unknown, None, lock)
    } else if let Some(error) = failed_start {
        (Phase::Failed, Some(Reason::Other), Some(error))
    } else if hastate == Some("error") {
        (
            Phase::Failed,
            Some(Reason::Other),
            Some("hastate: error".to_string()),
        )
    } else if hastate == Some("started") {
        (
            Phase::Stopped,
            Some(Reason::Other),
            Some("hastate: started".to_string()),
        )
    } else {
        (Phase::Stopped, None, lock)
    };
    Instance {
        name: guest.name.clone(),
        machine: Some(guest.node.clone()),
        phase,
        ready: running,
        reason,
        detail,
        restarts: 0,
        last_termination: None,
        started_at: count(current, "uptime")
            .filter(|uptime| running && *uptime > 0)
            .map(|uptime| time::rfc3339(now.saturating_sub(uptime))),
    }
}

#[async_trait]
impl ClusterProvider for Proxmox {
    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
        let (resources, version) = futures::try_join!(self.resources(), self.get("/version", &[]))?;
        let version = text(&version, "/version").unwrap_or_default();
        Ok(resources
            .nodes
            .into_iter()
            .map(|node| ClusterNode {
                name: node.name,
                ready: node.online,
                roles: Vec::new(),
                // The one that answered; an offline node says nothing.
                version: if node.online {
                    version.clone()
                } else {
                    String::new()
                },
            })
            .collect())
    }

    async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
        Ok(self
            .resources()
            .await?
            .guests
            .iter()
            .map(workload)
            .collect())
    }

    async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl MachineProvider for Proxmox {
    async fn machines(&self) -> ProviderResult<Vec<Machine>> {
        Ok(self.resources().await?.nodes.iter().map(machine).collect())
    }

    async fn filesystems(&self) -> ProviderResult<Vec<Filesystem>> {
        Err(ProviderError::Unsupported(
            "proxmox: filesystems are not read".to_string(),
        ))
    }
}

#[async_trait]
impl WorkloadDiagnostics for Proxmox {
    async fn diagnose(&self, reference: &WorkloadRef) -> ProviderResult<Diagnosis> {
        if !reference.is_valid() {
            return Err(ProviderError::Invalid(format!(
                "proxmox: \"{}/{}\" is not a valid node/guest",
                reference.scope, reference.name
            )));
        }
        // A name becomes a number only through the list, which also holds
        // the guest to the node the reference says.
        let resources = self.resources().await?;
        let guest = resources
            .guests
            .iter()
            .find(|guest| guest.node == reference.scope && guest.name == reference.name)
            .ok_or_else(|| {
                ProviderError::NotFound(format!(
                    "proxmox: no guest \"{}\" on node \"{}\"",
                    reference.name, reference.scope
                ))
            })?;
        let online = resources
            .nodes
            .iter()
            .any(|node| node.name == guest.node && node.online);
        let (instance, events) = if online {
            let status = format!(
                "/nodes/{}/{}/{}/status/current",
                guest.node, guest.path, guest.vmid
            );
            let log = format!("/nodes/{}/tasks", guest.node);
            let query = [
                ("vmid", guest.vmid.to_string()),
                ("limit", MAX_EVENTS.to_string()),
                // The finished ones alone by default: what runs now is part
                // of a diagnosis.
                ("source", "all".to_string()),
            ];
            let (current, tasks) =
                futures::try_join!(self.get(&status, &[]), self.get(&log, &query))?;
            let tasks = expect(Some(&tasks), "proxmox", "task")?;
            (
                instance(guest, &current, tasks, time::now_unix()),
                events(tasks, &guest.name),
            )
        } else {
            // Its node would have to answer for it.
            let unknown = Instance {
                name: guest.name.clone(),
                machine: Some(guest.node.clone()),
                phase: Phase::Unknown,
                ready: false,
                reason: Some(Reason::Other),
                detail: Some("node offline".to_string()),
                restarts: 0,
                last_termination: None,
                started_at: None,
            };
            (unknown, Vec::new())
        };
        Ok(Diagnosis {
            workload: reference.clone(),
            kind: guest.kind,
            instances: vec![instance],
            events,
            verbs: VERBS.to_vec(),
        })
    }

    async fn logs(&self, _: &WorkloadRef, _: LogLimits) -> ProviderResult<Vec<InstanceLogs>> {
        Err(ProviderError::Unsupported(
            "proxmox: the API keeps no log of a guest".to_string(),
        ))
    }
}

#[cfg(test)]
mod tests;
