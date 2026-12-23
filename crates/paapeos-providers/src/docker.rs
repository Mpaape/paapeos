//! Containers of a Docker Engine, read-only: the second source of
//! workloads, which shows that the workload port is neutral (ADR 24).
//!
//! It reads the Engine API over HTTP (`url`), such as a socket proxy that
//! exposes the Unix socket read-only; it never starts, stops or changes a
//! container, so it declares no restart. In neutral words a container is a
//! [`WorkloadKind::Unit`]; its scope is its Compose project
//! (`com.docker.compose.project`), or `_` for a container outside any
//! project; the engine is the one node.
//!
//! What it reads of Compose projects also makes them items of updates
//! ([`crate::updates::compose`]).
//!
//! Calls: `GET /info`, `/containers/json?all=1`, `/containers/{name}/json`,
//! `/containers/{name}/logs`, `/images/{id}/json` and `/events` (bounded by
//! `since` and `until`, so the stream ends). Tried against Docker Engine 29.10.2.

use crate::http::{bytes_upto, json, text, HttpSettings};
use async_trait::async_trait;
use paapeos_core::model::{
    time, App, ClusterNode, Workload, WorkloadKind, WorkloadRef, WorkloadVerb,
};
use paapeos_core::ports::{ClusterProvider, ProviderError, ProviderResult, WorkloadDiagnostics};
use paapeos_core::topology::{Entity, Layer, Relation};
use paapeos_core::workload::{
    Diagnosis, Instance, InstanceLogs, LogLimits, Phase, Reason, Termination, WorkloadEvent,
    MAX_EVENTS,
};
use reqwest::Client;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The label Compose puts on a container with its project's name.
const PROJECT_LABEL: &str = "com.docker.compose.project";
/// The label with the service it is a container of.
const SERVICE_LABEL: &str = "com.docker.compose.service";
/// The label that says whether it was made for one command (`compose run`).
const ONE_OFF_LABEL: &str = "com.docker.compose.oneoff";
/// The scope of a container outside any Compose project. A project name
/// starts with a letter or a digit, so it never clashes.
pub const NO_PROJECT: &str = "_";
/// How far back the events of a diagnosis go.
const EVENT_WINDOW: u64 = 60 * 60;
/// The events of a container's life. The Engine also tells every command
/// run in it, so three for each health check: they would crowd out these.
const LIFE_EVENTS: [&str; 13] = [
    "create",
    "start",
    "restart",
    "stop",
    "kill",
    "die",
    "oom",
    "pause",
    "unpause",
    "rename",
    "update",
    "destroy",
    "health_status",
];
/// Most bytes of the event stream read.
const EVENT_BYTES: usize = 256 * 1024;
/// What this adapter can do to a container: read, never change.
const VERBS: [WorkloadVerb; 2] = [WorkloadVerb::Diagnose, WorkloadVerb::Logs];

/// The Docker adapter.
pub struct Docker {
    client: Client,
    url: String,
    token_file: Option<PathBuf>,
}

impl Docker {
    /// The adapter for the Engine API at `url`; `token_file`, when given,
    /// is sent as a bearer token (for a proxy that asks for one).
    #[must_use]
    pub fn new(client: Client, url: &str, token_file: Option<PathBuf>) -> Docker {
        Docker {
            client,
            url: crate::http::base(url),
            token_file,
        }
    }

    /// Builds the adapter with a client of its own.
    ///
    /// # Errors
    ///
    /// When the HTTP client cannot be built.
    pub fn from_settings(
        url: &str,
        token_file: Option<PathBuf>,
        http: &HttpSettings,
    ) -> ProviderResult<Docker> {
        Ok(Docker::new(
            crate::http::client(http, None)?,
            url,
            token_file,
        ))
    }

    async fn request(&self, path: &str) -> ProviderResult<reqwest::RequestBuilder> {
        let request = self.client.get(format!("{}{path}", self.url));
        Ok(match &self.token_file {
            Some(file) => request.bearer_auth(crate::http::secret(file, "docker token").await?),
            None => request,
        })
    }

    async fn get(&self, path: &str, query: &[(&str, String)]) -> ProviderResult<Value> {
        json(self.request(path).await?.query(query), "docker").await
    }

    /// The containers Compose keeps for the services `wanted` takes, by
    /// project and service, each as the Engine describes it in full.
    pub(crate) async fn services(
        &self,
        wanted: impl Fn(&str, &str) -> bool,
    ) -> ProviderResult<BTreeMap<(String, String), Vec<Value>>> {
        let list = self
            .get("/containers/json", &[("all", "1".to_string())])
            .await?;
        let mut services: BTreeMap<_, Vec<Value>> = BTreeMap::new();
        for item in list.as_array().into_iter().flatten() {
            let label = |name: &str| {
                item.get("Labels")
                    .and_then(|labels| labels.get(name))
                    .and_then(Value::as_str)
            };
            let (Some(project), Some(service), Some(id)) = (
                label(PROJECT_LABEL),
                label(SERVICE_LABEL),
                text(item, "/Id"),
            ) else {
                continue;
            };
            if label(ONE_OFF_LABEL) == Some("True")
                || !wanted(project, service)
                || !container_name(&id)
            {
                continue;
            }
            match self.get(&format!("/containers/{id}/json"), &[]).await {
                Ok(container) => services
                    .entry((project.to_string(), service.to_string()))
                    .or_default()
                    .push(container),
                // Removed since the list was made.
                Err(ProviderError::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(services)
    }

    /// The digests the image `id` is known by in its registries
    /// (`repository@sha256:...`); none when the Engine no longer has it.
    pub(crate) async fn repo_digests(&self, id: &str) -> ProviderResult<Vec<String>> {
        if !paapeos_core::updates::is_digest(id) {
            return Ok(Vec::new());
        }
        match self.get(&format!("/images/{id}/json"), &[]).await {
            Ok(image) => Ok(image
                .get("RepoDigests")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|digest| digest.as_str().map(str::to_string))
                .collect()),
            Err(ProviderError::NotFound(_)) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// The container `workload` names, refused unless it is in the scope
    /// the reference says.
    async fn container(&self, workload: &WorkloadRef) -> ProviderResult<Value> {
        if !workload.is_valid() || !container_name(&workload.name) {
            return Err(ProviderError::Invalid(format!(
                "docker: \"{}/{}\" is not a valid project/container",
                workload.scope, workload.name
            )));
        }
        let container = self
            .get(&format!("/containers/{}/json", workload.name), &[])
            .await?;
        if scope_of(container.pointer("/Config/Labels")) != workload.scope {
            return Err(ProviderError::NotFound(format!(
                "docker: no container \"{}\" in project \"{}\"",
                workload.name, workload.scope
            )));
        }
        Ok(container)
    }
}

/// Whether `text` is a container name the Engine accepts:
/// `[a-zA-Z0-9][a-zA-Z0-9_.-]*`.
#[must_use]
pub fn container_name(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && text.len() <= 253
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// A container's scope: its Compose project, or [`NO_PROJECT`].
fn scope_of(labels: Option<&Value>) -> String {
    labels
        .and_then(|labels| labels.get(PROJECT_LABEL))
        .and_then(Value::as_str)
        .filter(|project| WorkloadRef::is_part(project))
        .map_or_else(|| NO_PROJECT.to_string(), str::to_string)
}

/// The containers of `GET /containers/json?all=1` as workloads, sorted by
/// scope and name. A container that exited cleanly is wanted by no one
/// (desired 0); one that runs but is unhealthy is not ready.
#[must_use]
pub fn parse_containers(items: &[Value]) -> Vec<Workload> {
    let mut workloads: Vec<Workload> = items
        .iter()
        .filter_map(|item| {
            let name = item
                .pointer("/Names/0")
                .and_then(Value::as_str)?
                .trim_start_matches('/')
                .to_string();
            let state = text(item, "/State").unwrap_or_default();
            let status = text(item, "/Status").unwrap_or_default();
            let clean_exit = state == "exited" && status.starts_with("Exited (0)");
            let ready = state == "running" && !status.contains("(unhealthy)");
            Some(Workload {
                source: String::new(),
                scope: scope_of(item.get("Labels")),
                name,
                kind: WorkloadKind::Unit,
                ready: u64::from(ready),
                desired: u64::from(!clean_exit && state != "created"),
                verbs: VERBS.to_vec(),
                rollout: None,
            })
        })
        .collect();
    workloads.sort_by(|a, b| a.scope.cmp(&b.scope).then(a.name.cmp(&b.name)));
    workloads
}

/// Docker writes a zero time for "never".
fn when(value: Option<String>) -> Option<String> {
    value.filter(|at| !at.starts_with("0001-01-01"))
}

/// The neutral reason of an engine error message.
fn reason_of_error(error: &str) -> Reason {
    let lower = error.to_ascii_lowercase();
    if lower.contains("mount") || lower.contains("volume") {
        Reason::Volume
    } else if lower.contains("image") || lower.contains("manifest") || lower.contains("pull") {
        Reason::Image
    } else {
        Reason::Other
    }
}

/// `GET /containers/{name}/json` as one instance.
#[must_use]
pub fn parse_container(container: &Value) -> Instance {
    let state = container.get("State").cloned().unwrap_or(Value::Null);
    let status = text(&state, "/Status").unwrap_or_default();
    let exit_code = state.get("ExitCode").and_then(Value::as_i64);
    let oom = state.get("OOMKilled").and_then(Value::as_bool) == Some(true);
    let restarts = container
        .get("RestartCount")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let health = text(&state, "/Health/Status");
    let error = text(&state, "/Error").filter(|e| !e.is_empty());
    let phase = match status.as_str() {
        "created" => Phase::Pending,
        "running" | "restarting" => Phase::Running,
        "paused" | "removing" => Phase::Stopped,
        "exited" if exit_code == Some(0) => Phase::Stopped,
        "exited" | "dead" => Phase::Failed,
        _ => Phase::Unknown,
    };
    let ready = status == "running" && health.as_deref() != Some("unhealthy");
    let last_health = state
        .pointer("/Health/Log")
        .and_then(Value::as_array)
        .and_then(|log| log.last())
        .and_then(|entry| text(entry, "/Output"));
    let (reason, detail) = if oom {
        (Some(Reason::OutOfMemory), Some("OOMKilled".to_string()))
    } else if status == "restarting" || (phase == Phase::Failed && restarts >= 3) {
        (Some(Reason::CrashLoop), error.clone())
    } else if let Some(error) = &error {
        (Some(reason_of_error(error)), Some(error.clone()))
    } else if health.as_deref() == Some("unhealthy") {
        (Some(Reason::Other), last_health)
    } else if phase == Phase::Failed {
        (
            Some(Reason::Other),
            exit_code.map(|code| format!("exit {code}")),
        )
    } else {
        (None, None)
    };
    let finished_at = when(text(&state, "/FinishedAt"));
    let last_termination = finished_at.as_ref().map(|_| Termination {
        exit_code,
        reason: if oom {
            Some(Reason::OutOfMemory)
        } else if exit_code.is_some_and(|code| code != 0) && restarts > 0 {
            Some(Reason::CrashLoop)
        } else {
            None
        },
        detail: error.clone(),
        finished_at: finished_at.clone(),
    });
    Instance {
        name: text(container, "/Name")
            .map(|name| name.trim_start_matches('/').to_string())
            .unwrap_or_default(),
        machine: None,
        phase,
        ready,
        reason,
        detail,
        restarts,
        last_termination,
        started_at: when(text(&state, "/StartedAt")),
    }
}

/// The lines of `GET /events`, one JSON object each, newest first.
#[must_use]
pub fn parse_events(body: &str, container: &str) -> Vec<WorkloadEvent> {
    let mut events: Vec<WorkloadEvent> = body
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|event| {
            let action = text(&event, "/Action")?;
            let exit = text(&event, "/Actor/Attributes/exitCode");
            let at = event.get("time").and_then(Value::as_u64).map(time::rfc3339);
            let warning =
                matches!(action.as_str(), "die" | "oom" | "kill") || action.contains("unhealthy");
            let message = match exit {
                Some(code) => format!("{action} (exit {code})"),
                None => action.clone(),
            };
            Some(WorkloadEvent {
                at,
                warning,
                object: container.to_string(),
                reason: action.split(':').next().unwrap_or_default().to_string(),
                message,
                count: 1,
            })
        })
        .collect();
    events.sort_by(|a, b| b.at.cmp(&a.at));
    events.truncate(MAX_EVENTS);
    events
}

/// The lines of a container's log: the Engine multiplexes stdout and
/// stderr in frames (an 8-byte header, then the payload) unless the
/// container has a terminal, when the body is the raw text.
#[must_use]
pub fn log_lines(body: &[u8]) -> Vec<String> {
    let framed = body.len() >= 8 && body[0] <= 2 && body[1..4] == [0, 0, 0];
    let text = if framed {
        let mut out = Vec::with_capacity(body.len());
        let mut at = 0;
        while at + 8 <= body.len() {
            let size = u32::from_be_bytes([body[at + 4], body[at + 5], body[at + 6], body[at + 7]])
                as usize;
            let start = at + 8;
            let end = (start + size).min(body.len());
            out.extend_from_slice(&body[start..end]);
            at = end;
        }
        String::from_utf8_lossy(&out).into_owned()
    } else {
        String::from_utf8_lossy(body).into_owned()
    };
    text.lines().map(str::to_string).collect()
}

/// Read placement, network membership and named volumes from the list
/// response. Never collect environment variables, bind paths or commands.
fn relationships(host: Option<&str>, items: &[Value]) -> Vec<Relation> {
    let mut out = Vec::new();
    for item in items {
        let Some(name) = text(item, "/Names/0") else {
            continue;
        };
        let project = scope_of(item.get("Labels"));
        let unit = Entity::new("unit", &project, name.trim_start_matches('/'));
        if let Some(host) = host.filter(|h| !h.is_empty()) {
            out.push(Relation::new(
                Layer::Compute,
                Entity::host(host),
                unit.clone(),
                "runs",
            ));
        }
        if let Some(networks) = item
            .pointer("/NetworkSettings/Networks")
            .and_then(Value::as_object)
        {
            for (name, attachment) in networks {
                let network = Entity::new("network", "", name);
                let ip = text(attachment, "/IPAddress")
                    .filter(|s| s.parse::<std::net::IpAddr>().is_ok());
                out.push(Relation::new(
                    Layer::Logical,
                    network,
                    unit.clone(),
                    ip.unwrap_or_else(|| "network".into()),
                ));
            }
        }
        for mount in item
            .get("Mounts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if mount["Type"] == "volume" {
                if let Some(name) = text(mount, "/Name") {
                    out.push(Relation::new(
                        Layer::Storage,
                        unit.clone(),
                        Entity::new("volume", "", name),
                        "mount",
                    ));
                }
            }
        }
        // Only explicit Compose dependencies. A shared network alone says
        // nothing about which container consumes another service.
        if let Some(service) = text(item, "/Labels/com.docker.compose.service") {
            let app = Entity::new("backend", &project, service);
            out.push(Relation::new(
                Layer::Applications,
                app.clone(),
                unit.clone(),
                "instance",
            ));
            if let Some(deps) = text(item, "/Labels/com.docker.compose.depends_on") {
                for dep in deps
                    .split(',')
                    .filter_map(|s| s.split(':').next())
                    .filter(|s| container_name(s))
                {
                    out.push(Relation::new(
                        Layer::Applications,
                        app.clone(),
                        Entity::new("backend", &project, dep),
                        "depends",
                    ));
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[test]
fn diagram_only_takes_explicit_dependencies_and_named_volumes() {
    let row = serde_json::json!({"Names":["/web"], "NetworkSettings":{"Networks":{"lan":{"IPAddress":"192.0.2.4"}}},
        "Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"front","com.docker.compose.depends_on":"db:service_started:false"},
        "Mounts":[{"Type":"bind","Source":"private"},{"Type":"volume","Name":"cache"}]});
    let edges = relationships(Some("host"), &[row]);
    assert_eq!(edges.len(), 5);
    assert!(edges
        .iter()
        .any(|e| e.from.name == "front" && e.to.name == "db"));
    assert!(edges
        .iter()
        .any(|e| e.to.name == "cache" && e.layer == Layer::Storage));
    assert!(!format!("{edges:?}").contains("private"));
}

#[async_trait]
impl ClusterProvider for Docker {
    async fn relations(&self) -> ProviderResult<Vec<Relation>> {
        let query = [("all", "1".to_string())];
        let (info, containers) =
            futures::try_join!(self.get("/info", &[]), self.get("/containers/json", &query),)?;
        let items = containers
            .as_array()
            .ok_or_else(|| ProviderError::Invalid("docker: missing container list".into()))?;
        Ok(relationships(text(&info, "/Name").as_deref(), items))
    }

    async fn nodes(&self) -> ProviderResult<Vec<ClusterNode>> {
        let info = self.get("/info", &[]).await?;
        Ok(vec![ClusterNode {
            name: text(&info, "/Name").unwrap_or_default(),
            ready: true,
            roles: Vec::new(),
            version: text(&info, "/ServerVersion").unwrap_or_default(),
        }])
    }

    async fn workloads(&self) -> ProviderResult<Vec<Workload>> {
        let list = self
            .get("/containers/json", &[("all", "1".to_string())])
            .await?;
        let items = list.as_array().cloned().ok_or_else(|| {
            ProviderError::Invalid("docker: the container list is not a list".to_string())
        })?;
        Ok(parse_containers(&items))
    }

    async fn exposed_apps(&self) -> ProviderResult<Vec<App>> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl WorkloadDiagnostics for Docker {
    async fn diagnose(&self, workload: &WorkloadRef) -> ProviderResult<Diagnosis> {
        let container = self.container(workload).await?;
        let id = text(&container, "/Id").unwrap_or_else(|| workload.name.clone());
        let now = time::now_unix();
        let filters = serde_json::json!({
            "type": ["container"],
            "container": [id],
            "event": LIFE_EVENTS,
        })
        .to_string();
        let request = self.request("/events").await?.query(&[
            ("since", now.saturating_sub(EVENT_WINDOW).to_string()),
            ("until", now.to_string()),
            ("filters", filters),
        ]);
        let (events, _) = bytes_upto(request, "docker", EVENT_BYTES).await?;
        Ok(Diagnosis {
            workload: workload.clone(),
            kind: WorkloadKind::Unit,
            instances: vec![parse_container(&container)],
            events: parse_events(&String::from_utf8_lossy(&events), &workload.name),
            verbs: VERBS.to_vec(),
        })
    }

    async fn logs(
        &self,
        workload: &WorkloadRef,
        limits: LogLimits,
    ) -> ProviderResult<Vec<InstanceLogs>> {
        let limits = limits.clamped();
        self.container(workload).await?;
        let since = time::now_unix().saturating_sub(limits.since_seconds);
        let request = self
            .request(&format!("/containers/{}/logs", workload.name))
            .await?
            .query(&[
                ("stdout", "1".to_string()),
                ("stderr", "1".to_string()),
                ("tail", limits.lines.to_string()),
                ("since", since.to_string()),
            ]);
        let (body, cut) = bytes_upto(request, "docker", limits.bytes).await?;
        Ok(vec![InstanceLogs {
            instance: workload.name.clone(),
            lines: log_lines(&body),
            truncated: cut,
        }])
    }
}

#[cfg(test)]
pub(crate) mod tests;
