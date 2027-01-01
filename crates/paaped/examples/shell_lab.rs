//! A lab for looking at the visual shell with every module full, never
//! shipped: one fake upstream on the loopback interface answers as the
//! products behind paapeOS's adapters do, from the fixtures the adapters'
//! own tests read, and the real `paaped` binary reads it through the real
//! adapters.
//!
//! ```sh
//! cargo build -p paaped
//! cargo run -p paaped --example shell_lab -- /tmp/paapeos-lab
//! ```
//!
//! It writes `<dir>/config.toml` (token sign-in, the shell on, a service of
//! each adapter it can feed, the declared sections, apps, inventory and
//! agents), starts `paaped` beside this example (`target/<profile>/paaped`,
//! or the program `PAAPED` names), and prints `SHELL_URL=...`,
//! `LOGIN_URL=...` and `TOKEN=...` once the server answers. The operator's
//! token is kept in `<dir>/token`, those of two members, ana and bo, in
//! `<dir>/token-ana` and `<dir>/token-bo` (printed as `TOKEN_ANA=...` and
//! `TOKEN_BO=...`), so a lab started again in the same
//! directory keeps its sign-in and its state. It runs until it is stopped
//! (Ctrl-C, `SIGTERM`, or with `--until-stdin-closes` the end of its
//! input); the server stops with it. The browser test of the shell
//! (`tests/shell_browser.rs`) starts it.
//!
//! Each product answers under a path of its own (`/prometheus`, `/sonarr`,
//! ...), and its service's `url` ends with that path: every adapter keeps
//! the path of its `url`. The fake checks no credential; the secret files
//! hold placeholders. Two DNS servers on the loopback interface answer the
//! comparison of DNS servers. What paapeOS keeps itself is made through
//! its API: this computer joins the pool with the real agent (its state in
//! `<dir>/agent`), runs one task (`paaped --version`), the operator gets a
//! study deck, and an app is installed that answers with the manifest and the
//! screen of `examples/apps/bookmarks`. Its folder source is `<dir>/files`, which
//! the operator may change, and `<dir>/shelf` is one they only read.
//!
//! `--door <state>` opens the pages of signing in (ADR 86) instead, on a
//! server with nothing else on it, and prints `LOGIN_URL=...`,
//! `COMMAND=...` (its `paaped approve`) and, but for a new server,
//! `TOKEN=...`, the operator's:
//!
//! - `new`: nobody ever signed in and there is no token. Open the address,
//!   run the command and type the code. Its state is made anew at each start;
//! - `asking`: a phone on the local network asks to be let in as Bo. Sign in
//!   with the token and open `/device`: three codes to choose among;
//! - `outside`: the same from another network: six digits to type;
//! - `no-approver`: the operator signed in once and is signed in nowhere;
//! - `invited`: Ana was invited. `INVITATION_URL=...` is the link to open;
//! - `signed-out`: the operator signed out on a browser that stays known.
//!   `COOKIE=...` is what that browser holds.
//! - `plain`: a server with no https;
//! - `certificate`: one at `https://paapeos.homelab.example`, where nothing
//!   answers, with a certificate of its own authority.
//!
//! For the last two, ask as another device would over http, with the header
//! `X-Forwarded-Proto: http`: this computer itself counts as secure.
//!
//! With `PAAPEOS_LAB_APP` naming the `host:port` of a running app, an app
//! may be installed from that address (the browser test installs the bookmarks
//! example to draw its chart). `PAAPEOS_LAB_DAY` is `busy`, `calm`,
//! `stopped`, `alike` or `aged`: the machines and the services of the day the figures are drawn
//! with (`shell_lab/day.rs`), whose scope may be restarted.
//! `PAAPEOS_LAB_PLACES` adds services and links that only the cluster reaches
//! (`shell_lab/places.rs`). With `PAAPEOS_LAB_MEDIA` a film of the library
//! plays and what was asked for is on its way, each with its picture; when it
//! is `refused` the request manager serves none, as Seerr does until "Enable
//! Image Caching" is on. With `PAAPEOS_LAB_NETWORK` set to `measured` the
//! server is told of no machine and no cable, and invented machines measure the
//! network they are on (`shell_lab/network.rs`).

#[path = "shell_lab/day.rs"]
mod day;
#[path = "shell_lab/network.rs"]
mod network;
#[path = "shell_lab/packages.rs"]
mod packages;
#[path = "shell_lab/places.rs"]
mod places;
#[path = "../tests/support/port.rs"]
mod port;
#[path = "../../paapeos-providers/src/gbs_control/stand_in.rs"]
#[allow(dead_code)]
mod stand_in;

use axum::body::{Body, Bytes};
use axum::http::{header, Method, StatusCode, Uri};
use axum::response::Response;
use paapeos_agent::setup::{self, JoinOptions, RunOptions};
use paapeos_agent::{AgentPaths, State};
use paapeos_client::{Client, ClientConfig};
use paapeos_core::api::apps::InstallRequest;
use paapeos_core::api::pool::CreateEnrolment;
use paapeos_core::apps::{Grants, Manifest};
use paapeos_core::pool::{ProcessSpec, TaskRequest, TaskSpec};
use port::Port;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// The fixtures of the adapters' tests, by product.
mod fixtures {
    macro_rules! fixture {
        ($name:ident, $path:literal) => {
            pub const $name: &str =
                include_str!(concat!("../../paapeos-providers/tests/fixtures/", $path));
        };
    }
    fixture!(PROMETHEUS_NAMES, "prometheus/names.json");
    fixture!(PROMETHEUS_POOLS, "prometheus/pools.json");
    fixture!(PROMETHEUS_DISKS, "prometheus/disks.json");
    fixture!(K8S_CRONJOBS, "kubernetes/cronjobs.json");
    fixture!(K8S_DAEMONSETS, "kubernetes/daemonsets.json");
    fixture!(K8S_INGRESSES, "kubernetes/ingresses.json");
    fixture!(K8S_JOBS, "kubernetes/jobs.json");
    fixture!(K8S_PVCS, "kubernetes/pvcs.json");
    fixture!(K8S_SERVICES, "kubernetes/services.json");
    fixture!(SONARR_QUEUE, "arr/sonarr-queue.json");
    fixture!(SONARR_MISSING, "arr/sonarr-missing.json");
    fixture!(RADARR_QUEUE, "arr/radarr-queue.json");
    fixture!(RADARR_MISSING, "arr/radarr-missing.json");
    fixture!(QBT_TRANSFER, "qbittorrent/transfer.json");
    fixture!(QBT_TORRENTS, "qbittorrent/torrents.json");
    fixture!(SEERR_COUNT, "seerr/count.json");
    fixture!(SEERR_REQUESTS, "seerr/requests.json");
    fixture!(SEERR_SEARCH, "seerr/search.json");
    fixture!(SEERR_MOVIE, "seerr/movie.json");
    fixture!(SEERR_TV, "seerr/tv.json");
    fixture!(FIREFLY_ACCOUNTS_1, "firefly-iii/accounts-1.json");
    fixture!(FIREFLY_ACCOUNTS_2, "firefly-iii/accounts-2.json");
    fixture!(WGER_PROFILE, "wger/userprofile.json");
    fixture!(WGER_WEIGHTS, "wger/weightentry.json");
    fixture!(WGER_SESSIONS, "wger/workoutsession.json");
    fixture!(KAVITA_LIBRARIES, "kavita/libraries.json");
    fixture!(KAVITA_ON_DECK, "kavita/on-deck.json");
    fixture!(MINIFLUX_COUNTERS, "miniflux/counters.json");
    fixture!(MINIFLUX_FEEDS, "miniflux/feeds.json");
    fixture!(MINIFLUX_ENTRIES, "miniflux/entries.json");
    fixture!(FORGEJO_REPOSITORY, "forgejo-projects/repository.json");
    fixture!(FORGEJO_MILESTONES, "forgejo-projects/milestones.json");
    fixture!(FORGEJO_ISSUES, "forgejo-projects/issues.json");
    fixture!(FORGEJO_PULLS, "forgejo-projects/pulls.json");
    fixture!(FORGEJO_BRANCHES, "forgejo-projects/branches.json");
    fixture!(FORGEJO_RELEASES, "forgejo-projects/releases.json");
    fixture!(FORGEJO_STATUS, "forgejo-projects/status.json");
    fixture!(GITHUB_REPOSITORY, "github/repository.json");
    fixture!(GITHUB_MILESTONES, "github/milestones.json");
    fixture!(GITHUB_ISSUES, "github/issues.json");
    fixture!(GITHUB_ISSUES_CLOSED, "github/issues-closed.json");
    fixture!(GITHUB_PULLS, "github/pulls.json");
    fixture!(GITHUB_BRANCHES, "github/branches.json");
    fixture!(GITHUB_RELEASES, "github/releases.json");
    fixture!(GITHUB_CHECKS_PASSED, "github/check-runs-passed.json");
    fixture!(GITHUB_CHECKS_FAILED, "github/check-runs-failed.json");
    fixture!(GITHUB_STATUS_NONE, "github/status-none.json");
}

/// The name of the lab's operator token: who the personal sections, the
/// inbox, the photos and the folder belong to.
const OPERATOR: &str = "operator";

/// A one-pixel PNG, for the thumbnails of the photo library and the covers
/// of the games.
const PIXEL_PNG: [u8; 67] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// The members of the lab's household, each with a private web app of their
/// own; the media server is everybody's (ADR 49).
const MEMBERS: [(&str, &str); 2] = [("ana", "diary-ana"), ("bo", "notes-bo")];

/// One answer of the fake.
struct Reply {
    status: StatusCode,
    content_type: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn json(value: &Value) -> Reply {
        Reply::raw(value.to_string())
    }

    /// A fixture or any JSON text, as it is.
    fn raw(text: impl Into<String>) -> Reply {
        Reply {
            status: StatusCode::OK,
            content_type: "application/json",
            headers: Vec::new(),
            body: text.into().into_bytes(),
        }
    }

    fn text(text: &str) -> Reply {
        Reply {
            content_type: "text/plain; charset=utf-8",
            ..Reply::raw(text)
        }
    }

    fn status(status: StatusCode) -> Reply {
        Reply {
            status,
            ..Reply::json(&json!({ "message": "not found" }))
        }
    }

    fn header(mut self, name: &'static str, value: impl Into<String>) -> Reply {
        self.headers.push((name, value.into()));
        self
    }

    fn into_response(self) -> Response {
        let mut response = Response::builder()
            .status(self.status)
            .header(header::CONTENT_TYPE, self.content_type);
        for (name, value) in self.headers {
            response = response.header(name, value);
        }
        response
            .body(Body::from(self.body))
            .unwrap_or_else(|_| Response::new(Body::empty()))
    }
}

/// What the fake was asked.
struct Asked<'a> {
    method: &'a Method,
    /// The path after the product's prefix, starting with `/` (or empty).
    path: &'a str,
    query: &'a str,
    body: &'a [u8],
}

impl Asked<'_> {
    /// The value of `name` in the query string, decoded.
    fn param(&self, name: &str) -> Option<String> {
        url_decode_pairs(self.query)
            .into_iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }
}

/// The pairs of a query string, `+` and `%XX` decoded.
fn url_decode_pairs(query: &str) -> Vec<(String, String)> {
    fn decode(text: &str) -> String {
        let bytes = text.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut at = 0;
        while at < bytes.len() {
            let escaped = (bytes[at] == b'%')
                .then(|| bytes.get(at + 1..at + 3))
                .flatten()
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok());
            match (bytes[at], escaped) {
                (_, Some(byte)) => {
                    out.push(byte);
                    at += 2;
                }
                (b'+', None) => out.push(b' '),
                (byte, None) => out.push(byte),
            }
            at += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(key), decode(value))
        })
        .collect()
}

/// The fake upstream: the first segment of the path names the product.
async fn answer(method: Method, uri: Uri, body: Bytes) -> Response {
    let path = uri.path();
    let trimmed = path.trim_start_matches('/');
    let (product, rest) = match trimmed.find('/') {
        Some(at) => (&trimmed[..at], &trimmed[at..]),
        None => (trimmed, ""),
    };
    let asked = Asked {
        method: &method,
        path: rest,
        query: uri.query().unwrap_or_default(),
        body: &body,
    };
    // Every product answers at its own address, for the health checks.
    if matches!(
        asked.path,
        "" | "/" | "/healthcheck" | "/-/healthy" | "/health"
    ) {
        return Reply::text("OK").into_response();
    }
    let reply = match product {
        "prometheus" => prometheus(&asked),
        "alertmanager" => alertmanager(&asked),
        "gatus" => gatus(&asked),
        "kubernetes" => kubernetes(&asked),
        "traefik" => traefik(&asked),
        "sonarr" => arr(&asked, fixtures::SONARR_QUEUE, fixtures::SONARR_MISSING),
        "radarr" => arr(&asked, fixtures::RADARR_QUEUE, fixtures::RADARR_MISSING),
        "qbittorrent" => qbittorrent(&asked),
        "seerr" => seerr(&asked),
        "plex" => plex(&asked),
        "firefly" => firefly(&asked),
        "wger" => wger(&asked),
        "kavita" => kavita(&asked),
        "miniflux" => miniflux(&asked),
        "forgejo" => packages::of_the_code_host(&asked).or_else(|| forgejo(&asked)),
        // A container registry answers at the root of its host.
        "v2" => packages::registry(&asked),
        "github" => github(&asked),
        "home-assistant" => home_assistant(&asked),
        "matrix" => matrix(&asked),
        "romm" => romm(&asked),
        "sunshine" => sunshine(&asked),
        "immich" => immich(&asked),
        "comfyui" => comfyui(&asked),
        "openai" => openai(&asked),
        "vaultwarden" => vaultwarden(&asked),
        "adguard" => adguard(&asked),
        "headscale" => headscale(&asked),
        "wg-easy" => wg_easy(&asked),
        "opnsense" => opnsense(&asked),
        "bookmarks" => bookmarks(&asked),
        // The webhook channel's deliveries.
        "hook" => Some(Reply::json(&json!({ "ok": true }))),
        // Web apps and plain web services: a page.
        "apps" | "web" => Some(Reply {
            content_type: "text/html; charset=utf-8",
            ..Reply::raw("<!doctype html><title>A web app of the lab</title><p>It answers.")
        }),
        _ => None,
    };
    reply
        .unwrap_or_else(|| Reply::status(StatusCode::NOT_FOUND))
        .into_response()
}

/// The proxy in front, as its API says it (ADR 85): one route asks paapeOS
/// about each request, and one lets everything by.
fn traefik(asked: &Asked) -> Option<Reply> {
    let route = |id: &str, middlewares: &[&str]| {
        json!({
            "name": format!("{id}@file"), "provider": "file", "status": "enabled",
            "rule": format!("Host(`{id}.homelab.example`)"), "entryPoints": ["websecure"],
            "tls": {}, "service": id, "middlewares": middlewares,
        })
    };
    let list = match asked.path {
        "/api/http/routers" => json!([route("wiki", &["sign-in@file"]), route("handbook", &[])]),
        "/api/http/middlewares" => json!([{
            "name": "sign-in@file", "provider": "file", "status": "enabled", "type": "forwardauth",
            "forwardAuth": { "address": "https://paapeos.homelab.example/forward-auth" },
        }]),
        "/api/http/services" => json!([]),
        "/api/entrypoints" => json!([{ "name": "websecure", "address": ":443" }]),
        _ => return None,
    };
    Some(Reply::json(&list))
}

// --- Monitoring ------------------------------------------------------------

/// The two machines of the Prometheus fixtures: their metrics address,
/// CPU %, memory %, memory, root free and root size.
const MACHINES: [(&str, f64, f64, f64, f64, f64); 2] = [
    (
        "10.0.0.20:9100",
        23.5,
        61.0,
        34_359_738_368.0,
        180_000_000_000.0,
        480_000_000_000.0,
    ),
    (
        "10.0.0.30:9100",
        7.25,
        34.0,
        17_179_869_184.0,
        52_000_000_000.0,
        240_000_000_000.0,
    ),
];

fn vector(samples: Vec<(Value, f64)>) -> Reply {
    let result: Vec<Value> = samples
        .into_iter()
        .map(|(metric, value)| json!({ "metric": metric, "value": [1_767_225_600.0, value.to_string()] }))
        .collect();
    Reply::json(
        &json!({ "status": "success", "data": { "resultType": "vector", "result": result } }),
    )
}

fn per_machine(pick: impl Fn(&(&str, f64, f64, f64, f64, f64)) -> f64) -> Reply {
    vector(
        MACHINES
            .iter()
            .map(|machine| {
                (
                    json!({ "instance": machine.0, "job": "node" }),
                    pick(machine),
                )
            })
            .collect(),
    )
}

fn prometheus(asked: &Asked) -> Option<Reply> {
    if asked.path != "/api/v1/query" {
        return None;
    }
    let query = asked.param("query").unwrap_or_default();
    if let Some(reply) = day::asked().and_then(|day| day::metrics(&day, &query)) {
        return Some(reply);
    }
    let reply = if query.starts_with("last_over_time(node_uname_info") {
        Reply::raw(fixtures::PROMETHEUS_NAMES)
    } else if query.contains("node_zfs_zpool_state") {
        Reply::raw(fixtures::PROMETHEUS_POOLS)
    } else if query.contains("smartctl_device") {
        Reply::raw(fixtures::PROMETHEUS_DISKS)
    } else if query.contains("node_network_up") {
        // The topology: the machines and one interface each.
        let mut samples: Vec<(Value, f64)> = Vec::new();
        for (instance, nodename) in [("10.0.0.20:9100", "nas-1"), ("10.0.0.30:9100", "backup-1")] {
            samples.push((
                json!({ "__name__": "node_uname_info", "instance": instance, "job": "node",
                        "nodename": nodename, "sysname": "Linux", "machine": "x86_64" }),
                1.0,
            ));
            samples.push((
                json!({ "__name__": "node_network_up", "instance": instance, "job": "node",
                        "device": "eth0" }),
                1.0,
            ));
        }
        vector(samples)
    } else if query == "up" {
        per_machine(|_| 1.0)
    } else if query.contains("node_cpu_seconds_total") {
        per_machine(|machine| machine.1)
    } else if query.starts_with("100 * (1 - node_memory") {
        per_machine(|machine| machine.2)
    } else if query == "node_memory_MemTotal_bytes" {
        per_machine(|machine| machine.3)
    } else if query.starts_with("max by (instance) (node_filesystem_avail_bytes") {
        per_machine(|machine| machine.4)
    } else if query.starts_with("max by (instance) (node_filesystem_size_bytes") {
        per_machine(|machine| machine.5)
    } else if query.starts_with("node_filesystem_size_bytes")
        || query.starts_with("node_filesystem_avail_bytes")
    {
        let size = query.starts_with("node_filesystem_size_bytes");
        let mut samples = Vec::new();
        for machine in MACHINES {
            samples.push((
                json!({ "instance": machine.0, "job": "node", "mountpoint": "/",
                        "fstype": "ext4", "device": "/dev/sda2" }),
                if size { machine.5 } else { machine.4 },
            ));
            samples.push((
                json!({ "instance": machine.0, "job": "node", "mountpoint": "/srv",
                        "fstype": "xfs", "device": "/dev/sdb1" }),
                if size {
                    2_000_000_000_000.0
                } else {
                    1_700_000_000_000.0
                },
            ));
        }
        vector(samples)
    } else {
        vector(Vec::new())
    };
    Some(reply)
}

fn alertmanager(asked: &Asked) -> Option<Reply> {
    (asked.path == "/api/v2/alerts").then(|| {
        if let Some(reply) = day::asked().and_then(|day| day::alerts(&day)) {
            return reply;
        }
        Reply::json(&json!([
            {"labels": {"alertname": "Watchdog", "severity": "none"}, "annotations": {},
             "startsAt": "2026-12-01T00:00:00Z"},
            {"labels": {"alertname": "DiskFilling", "severity": "warning", "instance": "nas-1"},
             "annotations": {"description": "/srv is filling: 15% free"},
             "startsAt": "2026-12-17T08:00:00Z"},
            {"labels": {"alertname": "PoolDegraded", "severity": "critical", "instance": "backup-1"},
             "annotations": {"summary": "The pool cold is degraded"},
             "startsAt": "2026-12-17T09:30:00Z"}
        ]))
    })
}

fn gatus(asked: &Asked) -> Option<Reply> {
    (asked.path == "/api/v1/endpoints/statuses").then(|| {
        if let Some(reply) = day::asked().and_then(|day| day::checks(&day)) {
            return reply;
        }
        Reply::json(&json!([
            {"name": "web", "group": "apps", "key": "apps_web", "results": [
                {"success": false, "duration": 9_000_000, "timestamp": "2026-12-18T08:00:00Z"},
                {"success": true, "duration": 8_417_066, "timestamp": "2026-12-18T08:01:00Z"}]},
            {"name": "git", "group": "apps", "key": "apps_git", "results": [
                {"success": true, "duration": 21_000_000, "timestamp": "2026-12-18T08:01:00Z"}]},
            {"name": "dns", "group": "network", "key": "network_dns", "results": [
                {"success": false, "duration": 5_000_000_000u64, "timestamp": "2026-12-18T08:01:00Z"}]},
            {"name": "never-ran", "group": "apps", "key": "apps_never", "results": []}
        ]))
    })
}

// --- The cluster -----------------------------------------------------------

fn list(kind: &str, items: &Value) -> Reply {
    Reply::json(&json!({ "kind": kind, "apiVersion": "v1", "metadata": {}, "items": items }))
}

fn node(name: &str, role: &str, ready: bool) -> Value {
    // node-1 is 192.0.2.41, as the inventory says.
    let address = format!("192.0.2.4{}", name.trim_start_matches("node-"));
    json!({
        "metadata": { "name": name, "labels": {
            format!("node-role.kubernetes.io/{role}"): "",
            "kubernetes.io/arch": "amd64", "kubernetes.io/os": "linux" } },
        "status": {
            "conditions": [{ "type": "Ready", "status": if ready { "True" } else { "Unknown" } }],
            "nodeInfo": { "kubeletVersion": "v1.35.1", "architecture": "amd64",
                          "operatingSystem": "linux" },
            "addresses": [{ "type": "InternalIP", "address": address }],
            "capacity": { "cpu": "8", "memory": "32Gi" },
            "allocatable": { "cpu": "8", "memory": "31Gi" }
        }
    })
}

fn deployment(namespace: &str, name: &str, desired: u64, ready: u64) -> Value {
    json!({
        "metadata": { "namespace": namespace, "name": name, "generation": 3,
                      "labels": { "app": name } },
        "spec": { "replicas": desired, "selector": { "matchLabels": { "app": name } } },
        "status": { "observedGeneration": 3, "replicas": desired, "updatedReplicas": desired,
                    "readyReplicas": ready, "availableReplicas": ready }
    })
}

fn pod(namespace: &str, name: &str, app: &str, node: &str, ready: bool) -> Value {
    json!({
        "metadata": { "namespace": namespace, "name": name, "labels": { "app": app },
                      "ownerReferences": [{ "kind": "ReplicaSet", "name": format!("{app}-5d9c"),
                                            "controller": true }] },
        "spec": { "nodeName": node, "containers": [{ "name": app, "image": format!("example.org/{app}:1") }] },
        "status": { "phase": "Running", "podIP": "10.42.0.10",
                    "conditions": [{ "type": "Ready", "status": if ready { "True" } else { "False" } }],
                    "containerStatuses": [{ "name": app, "ready": ready,
                        "restartCount": if ready { 0 } else { 7 },
                        "state": if ready { json!({ "running": {} }) }
                                 else { json!({ "waiting": { "reason": "CrashLoopBackOff" } }) } }] }
    })
}

/// The deployments of the lab: namespace, name, desired, ready.
const DEPLOYMENTS: [(&str, &str, u64, u64); 6] = [
    ("web", "site", 2, 2),
    ("code", "git", 1, 1),
    ("docs", "wiki", 1, 1),
    ("media", "player", 1, 1),
    ("ai", "assistant", 1, 1),
    ("ai", "summariser", 1, 0),
];

fn kubernetes(asked: &Asked) -> Option<Reply> {
    if let Some(reply) = places::cluster(asked.path) {
        return Some(reply);
    }
    if let Some(reply) = day::asked().and_then(|day| day::cluster(&day, asked.path)) {
        return Some(reply);
    }
    let reply = match asked.path {
        "/api/v1/nodes" => list(
            "NodeList",
            &json!([
                node("node-1", "control-plane", true),
                node("node-2", "worker", true),
                node("node-3", "worker", true)
            ]),
        ),
        "/apis/apps/v1/deployments" => list(
            "DeploymentList",
            &Value::Array(
                DEPLOYMENTS
                    .iter()
                    .map(|(namespace, name, desired, ready)| {
                        deployment(namespace, name, *desired, *ready)
                    })
                    .collect(),
            ),
        ),
        "/apis/apps/v1/statefulsets" => list(
            "StatefulSetList",
            &json!([deployment("db", "postgres", 1, 1)]),
        ),
        "/apis/apps/v1/replicasets" => list(
            "ReplicaSetList",
            &Value::Array(
                DEPLOYMENTS
                    .iter()
                    .map(|(namespace, name, _, _)| {
                        json!({ "metadata": { "namespace": namespace, "name": format!("{name}-5d9c"),
                            "ownerReferences": [{ "kind": "Deployment", "name": name, "controller": true }] } })
                    })
                    .collect(),
            ),
        ),
        "/apis/apps/v1/daemonsets" => Reply::raw(fixtures::K8S_DAEMONSETS),
        "/apis/batch/v1/cronjobs" => Reply::raw(fixtures::K8S_CRONJOBS),
        "/apis/batch/v1/jobs" => Reply::raw(fixtures::K8S_JOBS),
        "/api/v1/persistentvolumeclaims" => Reply::raw(fixtures::K8S_PVCS),
        "/api/v1/services" => Reply::raw(fixtures::K8S_SERVICES),
        "/apis/networking.k8s.io/v1/ingresses" => Reply::raw(fixtures::K8S_INGRESSES),
        "/api/v1/pods" => list("PodList", &all_pods()),
        "/apis/longhorn.io/v1beta2/volumes" => list(
            "VolumeList",
            &json!([
                {"metadata": {"name": "pvc-1a2b"},
                 "spec": {"size": "10737418240", "numberOfReplicas": 3},
                 "status": {"state": "attached", "robustness": "healthy",
                            "kubernetesStatus": {"namespace": "db", "pvcName": "postgres"}}},
                {"metadata": {"name": "pvc-3c4d"},
                 "spec": {"size": "53687091200", "numberOfReplicas": 2},
                 "status": {"state": "attached", "robustness": "degraded",
                            "kubernetesStatus": {"namespace": "code", "pvcName": "data"}}},
                {"metadata": {"name": "pvc-5e6f"},
                 "spec": {"size": "524288000", "numberOfReplicas": 3},
                 "status": {"state": "detached", "robustness": "unknown",
                            "kubernetesStatus": {"namespace": "web", "pvcName": "cache"}}}
            ]),
        ),
        path if path.starts_with("/api/v1/namespaces/") && path.ends_with("/pods") => {
            let namespace = path
                .trim_start_matches("/api/v1/namespaces/")
                .trim_end_matches("/pods");
            let pods: Vec<Value> = all_pods()
                .as_array()
                .into_iter()
                .flatten()
                .filter(|pod| pod.pointer("/metadata/namespace") == Some(&json!(namespace)))
                .cloned()
                .collect();
            list("PodList", &Value::Array(pods))
        }
        path if path.starts_with("/api/v1/namespaces/") && path.ends_with("/events") => {
            list("EventList", &json!([]))
        }
        path if path.starts_with("/apis/apps/v1/namespaces/") => {
            // One workload, as diagnosing it reads it.
            let parts: Vec<&str> = path.split('/').collect();
            let (namespace, name) = (parts.get(5)?, parts.get(7)?);
            let (_, _, desired, ready) = DEPLOYMENTS
                .iter()
                .find(|(n, w, _, _)| n == namespace && w == name)?;
            Reply::json(&deployment(namespace, name, *desired, *ready))
        }
        _ => return None,
    };
    Some(reply)
}

fn all_pods() -> Value {
    let mut pods = Vec::new();
    for (index, (namespace, name, desired, ready)) in DEPLOYMENTS.iter().enumerate() {
        for replica in 0..*desired {
            let node = format!(
                "node-{}",
                (index + usize::try_from(replica).unwrap_or(0)) % 3 + 1
            );
            pods.push(pod(
                namespace,
                &format!("{name}-5d9c-{replica}"),
                name,
                &node,
                replica < *ready,
            ));
        }
    }
    Value::Array(pods)
}

// --- Media -----------------------------------------------------------------

fn arr(asked: &Asked, queue: &'static str, missing: &'static str) -> Option<Reply> {
    match asked.path {
        "/api/v3/queue" => Some(Reply::raw(queue)),
        "/api/v3/wanted/missing" => Some(Reply::raw(missing)),
        _ => None,
    }
}

fn qbittorrent(asked: &Asked) -> Option<Reply> {
    match asked.path {
        "/api/v2/transfer/info" => Some(Reply::raw(fixtures::QBT_TRANSFER)),
        "/api/v2/torrents/info" => Some(Reply::raw(fixtures::QBT_TORRENTS)),
        _ => None,
    }
}

/// The series of the request manager, whose first season is in the house.
fn seerr_series() -> Value {
    let season = |number: u32| {
        json!({ "seasonNumber": number, "episodeCount": 10,
            "airDate": format!("201{number}-04-17") })
    };
    let mut series: Value =
        serde_json::from_str(fixtures::SEERR_TV).expect("the fixture is written as JSON");
    series["overview"] = "Letters that fall from the sky, and who delivers them.".into();
    series["seasons"] = (1..=4).map(season).collect();
    series["nextEpisodeToAir"] = json!({ "airDate": "2099-01-14" });
    series["mediaInfo"] =
        json!({ "status": 4, "seasons": [{ "seasonNumber": 1, "status": 5 }], "requests": [] });
    series
}

/// What `PAAPEOS_LAB_MEDIA` says.
fn pictured() -> Option<String> {
    std::env::var("PAAPEOS_LAB_MEDIA").ok()
}

fn seerr(asked: &Asked) -> Option<Reply> {
    match asked.path {
        "/api/v1/request/count" => Some(Reply::raw(fixtures::SEERR_COUNT)),
        "/api/v1/request" if pictured().is_some() => {
            let mut list: Value =
                serde_json::from_str(fixtures::SEERR_REQUESTS).expect("the fixture is JSON");
            let requests = list["results"].as_array_mut().expect("results");
            // Approved, and not there yet.
            for request in requests {
                request["status"] = 2.into();
                request["media"]["status"] = 3.into();
            }
            Some(Reply::json(&list))
        }
        "/api/v1/request" => Some(Reply::raw(fixtures::SEERR_REQUESTS)),
        "/api/v1/movie/603" => Some(Reply::raw(fixtures::SEERR_MOVIE)),
        "/api/v1/tv/1399" => Some(Reply::raw(seerr_series().to_string())),
        "/api/v1/search" => {
            let mut found: Value =
                serde_json::from_str(fixtures::SEERR_SEARCH).expect("the fixture is JSON");
            let results = found["results"].as_array_mut().expect("results");
            for series in results.iter_mut().filter(|one| one["mediaType"] == "tv") {
                *series = seerr_series();
                series["mediaType"] = "tv".into();
            }
            Some(Reply::raw(found.to_string()))
        }
        // Its image proxy, with the caching of pictures turned on, or off.
        path if path.starts_with("/imageproxy/") && pictured().as_deref() == Some("refused") => {
            Some(Reply::status(StatusCode::NOT_FOUND))
        }
        path if path.starts_with("/imageproxy/") => Some(Reply {
            content_type: "image/webp",
            body: plex_picture(15, false).to_vec(),
            ..Reply::raw("")
        }),
        _ => None,
    }
}

/// The films of the media server: key, title, year, minutes and the minutes
/// watched; the last has no picture.
const FILMS: [(u32, &str, u32, u32, u32); 7] = [
    (11, "Satellite 12", 2024, 118, 0),
    (12, "The Fox and the Clock", 2019, 96, 40),
    (13, "Kilometre Ninety-Four", 2021, 104, 56),
    (14, "Lightning in August", 2023, 131, 0),
    (15, "The Cloud Post", 2024, 88, 0),
    (16, "Echo Valley", 2018, 109, 0),
    (17, "A Film Without a Picture", 2002, 95, 0),
];

fn plex_film(film: &(u32, &str, u32, u32, u32)) -> Value {
    let (key, title, year, minutes, watched) = film;
    let mut entry = json!({
        "ratingKey": key.to_string(), "type": "movie", "title": title, "year": year,
        "summary": "Somebody finds a map behind the wardrobe. A piece of it is missing, \
                    and one of the neighbours knows where it is.",
        "duration": minutes * 60_000, "viewOffset": watched * 60_000, "librarySectionID": 1,
    });
    if *key != 17 {
        entry["thumb"] = format!("/library/metadata/{key}/thumb/1").into();
        entry["art"] = format!("/library/metadata/{key}/art/1").into();
    }
    entry
}

/// An episode of the second season: the first was watched, the second begun.
fn plex_episode(number: u32) -> Value {
    json!({
        "ratingKey": (820 + number).to_string(), "type": "episode",
        "title": format!("The map on the wall, part {number}"),
        "summary": "Behind the wardrobe there is a map. A piece of it is missing.",
        "grandparentTitle": "Three Glass Moons", "grandparentRatingKey": "800",
        "parentRatingKey": "802", "parentIndex": 2, "index": number, "librarySectionID": 2,
        "duration": 48 * 60_000, "viewCount": u32::from(number == 1),
        "viewOffset": if number == 2 { 1_512_000 } else { 0 },
        "thumb": format!("/library/metadata/{}/thumb/1", 820 + number),
        "grandparentArt": "/library/metadata/800/art/1",
    })
}

fn plex_season(number: u32) -> Value {
    json!({
        "ratingKey": (800 + number).to_string(), "type": "season",
        "title": format!("Season {number}"), "index": number, "parentRatingKey": "800",
        "parentTitle": "Three Glass Moons", "leafCount": 8,
        "viewedLeafCount": if number == 1 { 8 } else { 1 },
        "thumb": format!("/library/metadata/{}/thumb/1", 800 + number),
        "art": "/library/metadata/800/art/1",
    })
}

fn plex_series() -> Value {
    json!({
        "ratingKey": "800", "type": "show", "title": "Three Glass Moons", "year": 2024,
        "summary": "Nina moves to a village where nobody lights the lighthouse.",
        "childCount": 2, "leafCount": 16, "viewedLeafCount": 9, "librarySectionID": 2,
        "thumb": "/library/metadata/800/thumb/1", "art": "/library/metadata/800/art/1",
        "OnDeck": { "Metadata": plex_episode(2) },
    })
}

/// A picture of the title `key`, from the ones drawn for the television's
/// tests.
fn plex_picture(key: u32, backdrop: bool) -> &'static [u8] {
    macro_rules! drawn {
        ($name:literal) => {
            include_bytes!(concat!("../../paapeos-tv/tests/house/", $name, ".webp"))
        };
    }
    match (key, backdrop) {
        (12, true) => drawn!("raposa-1-7.still"),
        (13, true) => drawn!("km94.backdrop"),
        (14, true) => drawn!("trem-1-3.still"),
        (16, true) => drawn!("vale-4-1.still"),
        (_, true) => drawn!("luas.backdrop"),
        (11, _) => drawn!("satelite.poster"),
        (12, _) => drawn!("raposa.poster"),
        (13, _) => drawn!("km94.poster"),
        (14, _) => drawn!("trem.poster"),
        (15, _) => drawn!("nuvens.poster"),
        (16, _) => drawn!("vale.poster"),
        (821 | 823, _) => drawn!("luas-2-3.still"),
        (822 | 824, _) => drawn!("luas-2-4.still"),
        (825, _) => drawn!("luas-2-5.still"),
        (826, _) => drawn!("luas-2-6.still"),
        (827, _) => drawn!("luas-2-7.still"),
        (828, _) => drawn!("luas-2-8.still"),
        _ => drawn!("luas.poster"),
    }
}

/// The titles of the media server, or a picture of one.
fn plex_titles(asked: &Asked) -> Option<Reply> {
    let films = || FILMS.iter().map(plex_film);
    let entries: Vec<Value> = match asked.path {
        "/photo/:/transcode" => {
            let path = asked.param("url")?;
            let key: u32 = path.split('/').nth(3)?.parse().ok()?;
            let bytes = plex_picture(key, path.contains("/art/"));
            return Some(Reply {
                content_type: "image/webp",
                body: bytes.to_vec(),
                ..Reply::raw("")
            });
        }
        "/library/onDeck" => std::iter::once(plex_episode(2))
            .chain(films().filter(|film| film["viewOffset"] != 0))
            .collect(),
        "/library/recentlyAdded" => std::iter::once(plex_series()).chain(films()).collect(),
        "/library/metadata/800" => vec![plex_series()],
        "/library/metadata/800/children" => vec![plex_season(1), plex_season(2)],
        "/library/metadata/801" => vec![plex_season(1)],
        "/library/metadata/802" => vec![plex_season(2)],
        "/library/metadata/801/children" => Vec::new(),
        "/library/metadata/802/children" => (1..=8).map(plex_episode).collect(),
        path => {
            let key = path.strip_prefix("/library/metadata/")?;
            let episode = (1..=8).map(plex_episode);
            films()
                .chain(episode)
                .filter(|entry| entry["ratingKey"] == key)
                .collect()
        }
    };
    (!entries.is_empty() || asked.path.ends_with("/children")).then(|| {
        Reply::json(&json!({ "MediaContainer": {
            "size": entries.len(), "totalSize": entries.len(), "Metadata": entries
        }}))
    })
}

fn plex(asked: &Asked) -> Option<Reply> {
    // Asked for no title, a library tells how many it holds.
    let counted = asked.param("X-Plex-Container-Size").as_deref() == Some("0");
    let titles = |library: &str| match library {
        _ if counted => Vec::new(),
        "1" => FILMS.iter().map(plex_film).collect(),
        _ => vec![plex_series()],
    };
    let reply = match asked.path {
        "/identity" => json!({ "MediaContainer": {
            "machineIdentifier": "0123456789abcdef0123456789abcdef" } }),
        // One television with the application open.
        "/clients" => json!({ "MediaContainer": { "size": 1, "Server": [
            { "name": "Living room", "machineIdentifier": "tv0living0room",
              "product": "Plex for Samsung", "protocolCapabilities": "timeline,playback" }
        ]}}),
        "/library/sections" => json!({ "MediaContainer": { "size": 3, "Directory": [
            { "key": "1", "title": "Films", "type": "movie" },
            { "key": "2", "title": "Shows", "type": "show" },
            { "key": "3", "title": "Music", "type": "artist" }
        ]}}),
        "/library/sections/1/all" => json!({ "MediaContainer": {
            "totalSize": 412, "Metadata": titles("1") } }),
        "/library/sections/2/all" => json!({ "MediaContainer": {
            "totalSize": 57, "Metadata": titles("2") } }),
        "/library/sections/3/all" => json!({ "MediaContainer": { "size": 0, "totalSize": 1290 } }),
        "/status/sessions" if pictured().is_some() => json!({ "MediaContainer": { "size": 1,
            "Metadata": [{ "title": FILMS[1].1, "User": { "title": "ana" },
              "Player": { "title": "Living room TV", "state": "playing" } }] }}),
        "/status/sessions" => json!({ "MediaContainer": { "size": 2, "Metadata": [
            { "title": "Pilot", "grandparentTitle": "Some Series",
              "User": { "title": "ana" }, "Player": { "title": "Living room TV", "state": "playing" } },
            { "title": "A Film", "User": { "title": "bo" },
              "Player": { "title": "Phone", "state": "paused" } }
        ]}}),
        _ => return plex_titles(asked),
    };
    Some(Reply::json(&reply))
}

// --- Personal --------------------------------------------------------------

fn firefly(asked: &Asked) -> Option<Reply> {
    (asked.path == "/api/v1/accounts").then(|| {
        if asked.param("page").as_deref() == Some("2") {
            Reply::raw(fixtures::FIREFLY_ACCOUNTS_2)
        } else {
            Reply::raw(fixtures::FIREFLY_ACCOUNTS_1)
        }
    })
}

fn wger(asked: &Asked) -> Option<Reply> {
    match asked.path {
        "/api/v2/userprofile/" => Some(Reply::raw(fixtures::WGER_PROFILE)),
        "/api/v2/weightentry/" => Some(Reply::raw(fixtures::WGER_WEIGHTS)),
        "/api/v2/workoutsession/" => Some(Reply::raw(fixtures::WGER_SESSIONS)),
        _ => None,
    }
}

fn kavita(asked: &Asked) -> Option<Reply> {
    match asked.path {
        "/api/Library/libraries" => Some(Reply::raw(fixtures::KAVITA_LIBRARIES)),
        "/api/Series/on-deck" => Some(Reply::raw(fixtures::KAVITA_ON_DECK)),
        _ => None,
    }
}

fn miniflux(asked: &Asked) -> Option<Reply> {
    match asked.path {
        "/v1/feeds/counters" => Some(Reply::raw(fixtures::MINIFLUX_COUNTERS)),
        "/v1/feeds" => Some(Reply::raw(fixtures::MINIFLUX_FEEDS)),
        "/v1/entries" => Some(Reply::raw(fixtures::MINIFLUX_ENTRIES)),
        _ => None,
    }
}

// --- Code ------------------------------------------------------------------

fn forgejo(asked: &Asked) -> Option<Reply> {
    if asked.path == "/api/v1/repos/search" {
        return Some(
            Reply::json(&json!({ "ok": true, "data": [
                { "full_name": "ana/site", "html_url": "https://git.example.org/ana/site",
                  "description": "The family's web site", "private": false,
                  "updated_at": "2026-12-17T18:00:00Z", "open_issues_count": 2 },
                { "full_name": "ana/lab", "html_url": "https://git.example.org/ana/lab",
                  "description": "Configuration of the lab", "private": true,
                  "updated_at": "2026-12-16T09:00:00Z", "open_issues_count": 0 },
                { "full_name": "bo/recipes", "html_url": "https://git.example.org/bo/recipes",
                  "description": "", "private": false,
                  "updated_at": "2026-11-02T12:00:00Z", "open_issues_count": 5 }
            ]}))
            .header("x-total-count", "3"),
        );
    }
    let rest = asked.path.strip_prefix("/api/v1/repos/ana/site")?;
    let (name, total) = match rest {
        "" => return Some(Reply::raw(fixtures::FORGEJO_REPOSITORY)),
        "/milestones" => (fixtures::FORGEJO_MILESTONES, "1"),
        "/issues" if asked.query.contains("state=closed") => ("[]", "1"),
        "/issues" => (fixtures::FORGEJO_ISSUES, "2"),
        "/pulls" => (fixtures::FORGEJO_PULLS, "1"),
        "/branches" => (fixtures::FORGEJO_BRANCHES, "2"),
        "/releases" => (fixtures::FORGEJO_RELEASES, "2"),
        "/labels" => ("[]", "0"),
        rest if rest.ends_with("/status") => (fixtures::FORGEJO_STATUS, "2"),
        _ => return None,
    };
    Some(Reply::raw(name).header("x-total-count", total))
}

fn github(asked: &Asked) -> Option<Reply> {
    let name = match asked.path.strip_prefix("/repos/example/site")? {
        "" => fixtures::GITHUB_REPOSITORY,
        "/milestones" => fixtures::GITHUB_MILESTONES,
        "/issues" if asked.query.contains("state=closed") => fixtures::GITHUB_ISSUES_CLOSED,
        "/issues" => fixtures::GITHUB_ISSUES,
        "/pulls" => fixtures::GITHUB_PULLS,
        "/branches" => fixtures::GITHUB_BRANCHES,
        "/releases" => fixtures::GITHUB_RELEASES,
        rest if rest.ends_with("/check-runs") => {
            if rest.contains("6dcb09b5") {
                fixtures::GITHUB_CHECKS_PASSED
            } else {
                fixtures::GITHUB_CHECKS_FAILED
            }
        }
        rest if rest.ends_with("/status") => fixtures::GITHUB_STATUS_NONE,
        _ => return None,
    };
    Some(Reply::raw(name))
}

// --- The household ---------------------------------------------------------

fn home_assistant(asked: &Asked) -> Option<Reply> {
    match (asked.method.as_str(), asked.path) {
        ("GET", "/api/states") => Some(Reply::json(&json!([
            {"entity_id": "light.kitchen", "state": "on",
             "attributes": {"friendly_name": "Kitchen light", "brightness": 255}},
            {"entity_id": "light.living_room", "state": "off",
             "attributes": {"friendly_name": "Living room lamp"}},
            {"entity_id": "switch.coffee", "state": "off",
             "attributes": {"friendly_name": "Coffee machine"}},
            {"entity_id": "sensor.living_room_temperature", "state": "21.4",
             "attributes": {"friendly_name": "Living room temperature",
                            "unit_of_measurement": "°C", "device_class": "temperature"}},
            {"entity_id": "lock.front_door", "state": "locked",
             "attributes": {"friendly_name": "Front door"}},
            {"entity_id": "lock.back_door", "state": "jammed",
             "attributes": {"friendly_name": "Back door", "battery_level": 9}},
            {"entity_id": "cover.garage", "state": "closed",
             "attributes": {"friendly_name": "Garage", "device_class": "garage"}}
        ]))),
        // Home Assistant answers a template as plain text.
        ("POST", "/api/template") => Some(Reply::text(
            &json!({
                "areas": ["Kitchen", "Living room", "Entrance"],
                "entities": [
                    ["light.kitchen", "Kitchen", "d1"],
                    ["switch.coffee", "Kitchen", "d5"],
                    ["light.living_room", "Living room", "d6"],
                    ["sensor.living_room_temperature", "Living room", "d7"],
                    ["lock.front_door", "Entrance", "d2"],
                    ["lock.back_door", "Entrance", "d3"],
                    ["cover.garage", "", ""]
                ]
            })
            .to_string(),
        )),
        ("POST", path) if path.starts_with("/api/services/") => Some(Reply::json(&json!([]))),
        _ => None,
    }
}

fn matrix_sync() -> Value {
    json!({
        "next_batch": "s1",
        "rooms": {"join": {
            "!family:example.org": {
                "state": {"events": [
                    {"type": "m.room.name", "state_key": "", "content": {"name": "Family"}}
                ]},
                "timeline": {"events": [
                    {"type": "m.room.message", "event_id": "$2", "sender": "@ana:example.org",
                     "origin_server_ts": 1_800_000_100_000_u64,
                     "content": {"msgtype": "m.text", "body": "Dinner at 8?"}}
                ]},
                "unread_notifications": {"notification_count": 3, "highlight_count": 1}
            },
            "!secret:example.org": {
                "state": {"events": [
                    {"type": "m.room.encryption", "state_key": "",
                     "content": {"algorithm": "m.megolm.v1.aes-sha2"}}
                ]},
                "timeline": {"events": [
                    {"type": "m.room.encrypted", "event_id": "$9", "sender": "@bo:example.org",
                     "origin_server_ts": 1_800_000_000_000_u64, "content": {"ciphertext": "x"}}
                ]},
                "summary": {"m.heroes": ["@bo:example.org"]},
                "unread_notifications": {"notification_count": 1}
            }
        }}
    })
}

fn matrix(asked: &Asked) -> Option<Reply> {
    let path = asked.path.strip_prefix("/_matrix/client/v3")?;
    let reply = match path {
        "/sync" => matrix_sync(),
        "/account/whoami" => json!({ "user_id": "@me:example.org" }),
        path if path.ends_with("/messages") => json!({ "chunk": [
            {"type": "m.room.message", "event_id": "$2", "sender": "@ana:example.org",
             "origin_server_ts": 1_800_000_100_000_u64,
             "content": {"msgtype": "m.text", "body": "Dinner at 8?"}},
            {"type": "m.room.message", "event_id": "$1", "sender": "@me:example.org",
             "origin_server_ts": 1_800_000_000_000_u64,
             "content": {"msgtype": "m.text", "body": "Who cooks tonight?"}}
        ]}),
        path if path.ends_with("/state/m.room.name") && path.contains("family") => {
            json!({ "name": "Family" })
        }
        path if path.contains("/state/") => {
            return Some(Reply {
                status: StatusCode::NOT_FOUND,
                ..Reply::json(&json!({ "errcode": "M_NOT_FOUND" }))
            })
        }
        path if path.ends_with("/read_markers") => json!({}),
        path if path.contains("/send/") => json!({ "event_id": "$3" }),
        _ => return None,
    };
    Some(Reply::json(&reply))
}

/// The bookmarks taken out of the app since the lab started.
static REMOVED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The bookmarks added to the app since the lab started.
static ADDED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// The app of `examples/apps/bookmarks`, as it answers with three bookmarks.
fn bookmarks(asked: &Asked) -> Option<Reply> {
    const KEPT: [(&str, &str); 3] = [
        ("Docs", "https://docs.example.org/"),
        ("Recipes", "https://recipes.example.org/"),
        ("Trains", "https://trains.example.org/"),
    ];
    let mut removed = REMOVED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut added = ADDED.lock().unwrap_or_else(PoisonError::into_inner);
    let reply = match (asked.method.as_str(), asked.path) {
        ("GET", "/healthz") => json!({}),
        ("GET", "/.well-known/paapeos/manifest") => {
            let manifest = include_str!("../../../examples/apps/bookmarks/paapeos-app.toml");
            serde_json::to_value(Manifest::from_toml(manifest).ok()?).ok()?
        }
        ("GET", "/paapeos/v1/screens/bookmarks") => {
            let own = added.iter().map(|(title, url)| (&**title, &**url));
            let rows: Vec<Value> = KEPT
                .into_iter()
                .chain(own)
                .filter(|(title, _)| !removed.iter().any(|gone| gone == title))
                .map(|(title, url)| {
                    json!([
                        { "type": "text", "text": title },
                        { "type": "link", "text": url, "url": url },
                        { "type": "command", "label": "Remove", "command": {
                            "action": "call", "id": "app.bookmarks.remove",
                            "arguments": { "title": title } } }
                    ])
                })
                .collect();
            json!({ "blocks": [{ "type": "table", "title": "Addresses", "note": null,
                "columns": [{ "label": "Title", "numeric": false },
                            { "label": "Address", "numeric": false },
                            { "label": "", "numeric": false }],
                "rows": rows },
                { "type": "form", "title": "Add a bookmark", "note": null, "fields": [],
                  "submit": "Add a bookmark", "error": null, "command": {
                      "action": "call", "id": "app.bookmarks.add", "arguments": {} } }] })
        }
        // What the real app draws there is walked with the app itself.
        ("GET", "/paapeos/v1/screens/filing") => json!({ "blocks": [] }),
        ("POST", "/paapeos/v1/actions/add") => {
            let request: Value = serde_json::from_slice(asked.body).ok()?;
            let title = request["params"]["title"].as_str()?;
            let url = request["params"]["url"].as_str()?;
            added.push((title.to_string(), url.to_string()));
            json!({ "outcome": "succeeded", "message": format!("{title} was added") })
        }
        ("POST", "/paapeos/v1/actions/remove") => {
            let request: Value = serde_json::from_slice(asked.body).ok()?;
            let title = request["params"]["title"].as_str()?;
            removed.push(title.to_string());
            json!({ "outcome": "succeeded", "message": format!("{title} was removed") })
        }
        ("GET", "/paapeos/v1/events") => json!({ "events": [], "next": "" }),
        ("GET", "/paapeos/v1/search") => json!({ "results": [] }),
        _ => return None,
    };
    Some(Reply::json(&reply))
}

const ROMM_COVER: &str = "/assets/romm/resources/roms/1/7/cover/small.png";

fn romm(asked: &Asked) -> Option<Reply> {
    let reply = match asked.path {
        "/api/platforms" => json!([
            {"id": 1, "slug": "snes", "name": "Super Nintendo Entertainment System",
             "custom_name": null, "display_name": "Super Nintendo", "rom_count": 12, "fs_size_bytes": 4096},
            {"id": 2, "slug": "gba", "name": "Game Boy Advance", "display_name": "Game Boy Advance",
             "rom_count": 30, "fs_size_bytes": 900},
            {"id": 3, "slug": "n64", "name": "Nintendo 64", "rom_count": 0, "fs_size_bytes": 0}
        ]),
        // The last one played, by the account of the token.
        "/api/roms" if asked.param("last_played").is_some() => json!({
            "items": [
                {"id": 8, "name": "Advance Wars", "fs_name": "Advance Wars (USA).gba",
                 "platform_display_name": "Game Boy Advance", "fs_size_bytes": 8_388_608,
                 "rom_user": {"last_played": "2026-12-22T21:00:00Z"}}
            ],
            "total": 1, "limit": 10, "offset": 0
        }),
        "/api/roms" => json!({
            "items": [
                {"id": 7, "name": null, "fs_name": "Chrono Trigger (USA).sfc",
                 "platform_display_name": "Super Nintendo", "fs_size_bytes": 4_194_304,
                 "path_cover_small": ROMM_COVER, "created_at": "2026-12-01T10:00:00Z"},
                {"id": 8, "name": "Advance Wars", "fs_name": "Advance Wars (USA).gba",
                 "platform_display_name": "Game Boy Advance", "fs_size_bytes": 8_388_608,
                 "created_at": "2026-11-20T10:00:00Z"}
            ],
            "total": 42, "limit": 10, "offset": 0
        }),
        "/api/roms/7" => json!({ "id": 7, "path_cover_small": ROMM_COVER }),
        "/api/roms/8" => json!({ "id": 8, "name": "Advance Wars" }),
        ROMM_COVER => {
            return Some(Reply {
                content_type: "image/png",
                body: PIXEL_PNG.to_vec(),
                ..Reply::raw(String::new())
            })
        }
        _ => return None,
    };
    Some(Reply::json(&reply))
}

/// Two gaming computers: `tower`, which somebody always uses, and `attic`,
/// free until `/start` and again once what it streams is ended.
fn sunshine(asked: &Asked) -> Option<Reply> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static PLAYING: AtomicBool = AtomicBool::new(false);
    let (computer, path) = asked.path.trim_start_matches('/').split_once('/')?;
    match path {
        "serverinfo" => {
            let busy = computer == "tower" || PLAYING.load(Ordering::SeqCst);
            let state = if busy { "BUSY" } else { "FREE" };
            Some(Reply {
                content_type: "application/xml",
                ..Reply::raw(format!(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?><root status_code=\"200\">\
                     <hostname>{computer}</hostname><uniqueid>{computer}-1</uniqueid>\
                     <state>SUNSHINE_SERVER_{state}</state></root>"
                ))
            })
        }
        "start" => {
            PLAYING.store(true, Ordering::SeqCst);
            Some(Reply::json(&json!({ "status": true })))
        }
        "api/apps/close" if asked.method == Method::POST => {
            PLAYING.store(false, Ordering::SeqCst);
            Some(Reply::json(&json!({ "status": true })))
        }
        _ => None,
    }
}

// --- The Studio ------------------------------------------------------------

const IMMICH_ME: &str = "11111111-1111-4111-8111-111111111111";
const IMMICH_PHOTO: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const COMFY_JOB: &str = "eeeeeeee-5555-4555-8555-555555555555";

fn immich_asset() -> Value {
    json!({ "id": IMMICH_PHOTO, "ownerId": IMMICH_ME, "type": "IMAGE",
        "originalFileName": "lighthouse.jpg", "localDateTime": "2026-12-01T10:00:00.000Z",
        "isFavorite": true, "duration": null,
        "exifInfo": { "city": "Hometown", "latitude": 1.0 } })
}

fn immich(asked: &Asked) -> Option<Reply> {
    let reply = match asked.path {
        "/api/users/me" => json!({ "id": IMMICH_ME }),
        "/api/assets/statistics" => json!({ "images": 1, "videos": 0, "total": 1 }),
        "/api/search/metadata" | "/api/search/smart" => {
            json!({ "assets": { "items": [immich_asset()], "nextPage": null } })
        }
        "/api/albums" => json!([]),
        path if path.ends_with("/thumbnail") => {
            return Some(Reply {
                content_type: "image/png",
                body: PIXEL_PNG.to_vec(),
                ..Reply::raw(String::new())
            })
        }
        path if path.starts_with("/api/assets/") => immich_asset(),
        _ => return None,
    };
    Some(Reply::json(&reply))
}

fn comfy_history() -> Value {
    json!({ COMFY_JOB: {
        "prompt": [1, COMFY_JOB, {}, { "paapeos": { "by": OPERATOR, "workflow": "poster" } }, ["9"]],
        "outputs": { "9": { "images": [{ "filename": "out_00001_.png", "subfolder": "", "type": "output" }] } },
        "status": { "status_str": "success", "completed": true, "messages": [
            ["execution_start", { "timestamp": 1_800_000_000_000u64 }],
            ["execution_success", { "timestamp": 1_800_000_004_000u64 }]
        ] }
    } })
}

fn comfyui(asked: &Asked) -> Option<Reply> {
    let reply = match asked.path {
        "/models/checkpoints" => json!(["sdxl.safetensors"]),
        "/queue" => json!({ "queue_running": [], "queue_pending": [] }),
        "/history" => comfy_history(),
        "/prompt" => json!({ "prompt_id": COMFY_JOB, "number": 1, "node_errors": {} }),
        path if path.starts_with("/history/") => {
            if path.ends_with(COMFY_JOB) {
                comfy_history()
            } else {
                json!({})
            }
        }
        "/view" => {
            return Some(Reply {
                content_type: "image/png",
                body: PIXEL_PNG.to_vec(),
                ..Reply::raw(String::new())
            })
        }
        _ => return None,
    };
    Some(Reply::json(&reply))
}

// --- Services --------------------------------------------------------------

fn openai(asked: &Asked) -> Option<Reply> {
    (asked.path == "/v1/models").then(|| {
        Reply::json(&json!({ "object": "list", "data": [
            {"id": "llama-3.3-8b-instruct", "object": "model", "owned_by": "library"},
            {"id": "qwen3-coder-14b", "object": "model", "owned_by": "library"},
            {"id": "nomic-embed-text", "object": "model", "owned_by": "library"}
        ]}))
    })
}

fn vaultwarden(asked: &Asked) -> Option<Reply> {
    (asked.path == "/api/config").then(|| {
        Reply::json(&json!({ "version": "2026.10.0", "gitHash": "abcdef0",
                             "server": { "name": "Vaultwarden" } }))
    })
}

// --- The network -----------------------------------------------------------

fn adguard(asked: &Asked) -> Option<Reply> {
    let reply = match (asked.method.as_str(), asked.path) {
        ("GET", "/control/status") => json!({"dns_addresses": ["192.0.2.53"], "dns_port": 53,
            "http_port": 80, "protection_enabled": true, "protection_disabled_duration": 0,
            "running": true, "version": "v1.0.2", "language": "en"}),
        ("GET", "/control/stats") => json!({"time_units": "hours", "num_dns_queries": 48_210,
            "num_blocked_filtering": 6_402,
            "top_blocked_domains": [{"ads.example.org": 2_100}, {"t.example.org": 930},
                                    {"metrics.example.net": 412}],
            "top_clients": [{"192.0.2.44": 300}]}),
        ("GET", "/control/rewrite/list") => json!([
            {"domain": "nas.example.org", "answer": "192.0.2.10", "enabled": true},
            {"domain": "tv.example.org", "answer": "192.0.2.12", "enabled": true},
            {"domain": "old.example.org", "answer": "192.0.2.11", "enabled": false}]),
        ("GET", "/control/filtering/status") => json!({"enabled": true,
            "user_rules": ["||ads.example.org^", "@@||ok.example.org^", "/regex/"]}),
        ("GET", "/control/dhcp/status") => json!({"enabled": true, "interface_name": "eth0",
            "leases": [{"mac": "00:11:22:33:44:55", "ip": "192.0.2.22", "hostname": "laptop",
                        "expires": "2026-12-19T10:00:00Z"}],
            "static_leases": [{"mac": "00:11:22:33:44:66", "ip": "192.0.2.23", "hostname": "printer"}]}),
        ("GET", "/control/querylog") => json!({"data": [{"client": "192.0.2.44",
            "client_info": {"name": "laptop", "disallowed": false, "disallowed_rule": "", "whois": {}},
            "question": {"name": "ads.example.org", "type": "A", "class": "IN"},
            "reason": "FilteredBlackList", "time": "2026-12-18T07:00:00Z"}]}),
        ("POST", _) => return Some(Reply::raw("")),
        _ => return None,
    };
    Some(Reply::json(&reply))
}

fn headscale(asked: &Asked) -> Option<Reply> {
    let reply = match (asked.method.as_str(), asked.path) {
        ("GET", "/api/v1/node") => json!({"nodes": [
            {"id": "12", "name": "laptop", "givenName": "ana-laptop", "user": {"id": "3", "name": "ana"},
             "ipAddresses": ["100.64.0.1", "fd7a:115c:a1e0::1"], "online": true,
             "lastSeen": "2026-12-18T07:00:00Z", "expiry": "0001-01-01T00:00:00Z"},
            {"id": "13", "name": "old-phone", "givenName": "", "user": {"id": "3", "name": "ana"},
             "ipAddresses": ["100.64.0.2"], "online": false,
             "lastSeen": "2026-01-01T10:00:00Z", "expiry": "2026-02-01T00:00:00Z"}]}),
        ("GET", "/api/v1/user") => json!({"users": [{"id": "7", "name": "family"}]}),
        ("POST", "/api/v1/preauthkey") => {
            json!({"preAuthKey": {"user": {"id": "7", "name": "family"},
            "id": "9", "key": "hskey-lab-not-a-real-key", "reusable": false, "ephemeral": false,
            "used": false}})
        }
        ("DELETE", _) => json!({}),
        _ => return None,
    };
    Some(Reply::json(&reply))
}

fn wg_easy(asked: &Asked) -> Option<Reply> {
    let reply = match (asked.method.as_str(), asked.path) {
        ("GET", "/api/client") => json!([
            {"id": 1, "name": "phone", "ipv4Address": "10.8.0.2", "ipv6Address": "fdcc::2",
             "enabled": true, "publicKey": "pk", "latestHandshakeAt": "2026-12-18T07:30:00.000Z",
             "transferRx": 1, "transferTx": 2},
            {"id": 2, "name": "laptop", "ipv4Address": "10.8.0.4", "enabled": false,
             "latestHandshakeAt": null}
        ]),
        _ => return None,
    };
    Some(Reply::json(&reply))
}

fn opnsense(asked: &Asked) -> Option<Reply> {
    let reply = match asked.path {
        "/api/firewall/filter/get_interface_list" => {
            json!({"floating": {"label": "Floating", "items": [{"value": "", "label": "Any"}]},
                   "groups": {"label": "Groups", "items": []},
                   "interfaces": {"label": "Interfaces", "items": [
                       {"value": "wan", "label": "WAN", "type": "interface"},
                       {"value": "lan", "label": "LAN", "type": "interface"}]}})
        }
        "/api/firewall/filter/search_rule" => {
            json!({"total": 3, "rowCount": 3, "current": 1, "rows": [
            {"uuid": "r1", "enabled": "1", "action": "pass", "interface": "wan", "direction": "in",
             "protocol": "TCP", "source_net": "any", "source_not": "0", "destination_net": "192.0.2.10",
             "destination_not": "0", "destination_port": "443", "description": "web"},
            {"uuid": "r2", "enabled": "1", "action": "pass", "interface": "lan", "direction": "in",
             "protocol": "any", "source_net": "lan", "source_not": "0", "destination_net": "any",
             "destination_not": "0", "destination_port": "", "description": "LAN out"},
            {"uuid": "r3", "enabled": "0", "action": "pass", "interface": "wan", "direction": "in",
             "protocol": "TCP", "source_net": "any", "destination_net": "192.0.2.11",
             "destination_port": "22", "description": "old ssh"}]})
        }
        "/api/firewall/d_nat/search_rule" => json!({"rows": [{"uuid": "f1", "disabled": "0",
            "interface": "wan", "protocol": "udp", "source.network": "any",
            "destination.port": "51820", "target": "192.0.2.61", "local-port": "51820",
            "descr": "WireGuard"}]}),
        "/api/kea/leases4/search" => json!({"total": 1, "rows": [{"address": "192.0.2.30",
            "hwaddr": "00:11:22:33:44:77", "hostname": "printer", "expire": 1_800_000_000u64,
            "state": 0}]}),
        "/api/trust/cert/search" => json!({"rows": [
            {"descr": "Web GUI", "commonname": "fw.example.org", "valid_to": "1800000000", "in_use": "1"}]}),
        _ => return None,
    };
    Some(Reply::json(&reply))
}

// --- The lab ---------------------------------------------------------------

/// A TOML string holding `text`, quoted and escaped.
fn toml_string(text: &str) -> String {
    toml::Value::String(text.to_string()).to_string()
}

fn toml_path(path: &Path) -> String {
    toml_string(&path.display().to_string())
}

/// Somebody's token: the one kept in `<dir>/<name>`, or a new one.
fn kept_token(dir: &Path, name: &str) -> anyhow::Result<String> {
    let file = dir.join(name);
    if let Ok(token) = std::fs::read_to_string(&file) {
        let token = token.trim().to_string();
        if token.len() >= 24 {
            return Ok(token);
        }
    }
    let token = paapeos_web::auth::new_token()
        .map_err(|error| anyhow::anyhow!("no randomness for a token: {error}"))?;
    std::fs::write(&file, &token)?;
    Ok(token)
}

/// The secret files the adapters read: placeholders, since the fake checks
/// none.
fn secrets(dir: &Path) -> anyhow::Result<PathBuf> {
    let secrets = dir.join("secrets");
    std::fs::create_dir_all(&secrets)?;
    for (name, content) in [
        ("token", "a-placeholder-the-fake-takes-any-credential"),
        ("opnsense", "key=lab-key\nsecret=lab-secret\n"),
        ("hook", "a-placeholder-key-for-the-lab-webhook"),
    ] {
        std::fs::write(secrets.join(name), content)?;
    }
    Ok(secrets)
}

/// The files of the lab's folder source, which the operator may change, and
/// beside it those of `shelf`, shared and only read.
fn folder(dir: &Path) -> anyhow::Result<PathBuf> {
    let files = dir.join("files");
    std::fs::create_dir_all(files.join("documents"))?;
    std::fs::create_dir_all(files.join("photos"))?;
    std::fs::write(
        files.join("documents").join("shopping.txt"),
        "milk\nbread\ncoffee\n",
    )?;
    std::fs::write(
        files.join("documents").join("notes.md"),
        "# Notes\n\nThe lab of the shell.\n",
    )?;
    std::fs::write(files.join("photos").join("pixel.png"), PIXEL_PNG)?;
    let shelf = dir.join("shelf");
    std::fs::create_dir_all(shelf.join("manuals"))?;
    std::fs::write(shelf.join("read me.txt"), "Only to read.\n")?;
    Ok(files)
}

/// The workflow of the Studio's image generator.
fn workflow(dir: &Path) -> anyhow::Result<PathBuf> {
    let file = dir.join("poster.json");
    std::fs::write(
        &file,
        json!({ "4": { "inputs": { "ckpt_name": "sdxl.safetensors" } },
                "6": { "inputs": { "text": "" } } })
        .to_string(),
    )?;
    Ok(file)
}

/// `paaped`'s configuration, every service on the fake at `upstream`.
/// What people read for each service of the lab.
fn service_name(id: &str) -> &'static str {
    match id {
        "metrics" => "Metrics",
        "alerts" => "Alerts",
        "checks" => "Health checks",
        "cluster" => "Cluster",
        "series" => "Sonarr",
        "films" => "Radarr",
        "torrents" => "qBittorrent",
        "requests" => "Requests",
        "player" => "Plex",
        "money" => "Finance",
        "health" => "Health",
        "books" => "Library",
        "news" => "News",
        "git" => "Forgejo",
        "hub" => "GitHub",
        "cloud-images" => "Registry",
        "house" => "Home Assistant",
        "inbox" => "Chat",
        "games" => "Games",
        "tower" => "Tower",
        "attic" => "Attic",
        "photos" => "Photos",
        "images" => "Image generator",
        "llm" => "Local models",
        "vault" => "Vault",
        "dns-filter" => "AdGuard Home",
        "mesh" => "Mesh VPN",
        "tunnel" => "WireGuard",
        "firewall" => "Firewall",
        "printer" => "Printer",
        "diary-ana" => "Diary",
        "notes-bo" => "Notebook of bo",
        _ => "Service",
    }
}

/// The two DNS servers of the lab, on the loopback interface.
struct Resolvers {
    router: String,
    filter: String,
}

/// The certificate of the lab's own authority: what a device compares and
/// installs on the page `/trust`. Its key is not kept.
fn authority(dir: &Path) -> anyhow::Result<PathBuf> {
    use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair};
    let mut params = CertificateParams::new(Vec::<String>::new())?;
    params
        .distinguished_name
        .push(DnType::CommonName, "Lab authority");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let file = dir.join("authority.pem");
    std::fs::write(&file, params.self_signed(&KeyPair::generate()?)?.pem())?;
    Ok(file)
}

/// A video converter with two consoles (ADR 61), whose slots were saved as it
/// draws now.
fn converter(device: &stand_in::StandIn) -> String {
    let mut held = device.device.lock().expect("the converter");
    held.saved = held.options;
    format!(
        r#"
[[services]]
id = "converter"
name = "Converter"
adapter = "gbs-control"
url = "http://127.0.0.1:{}"
[services.options]
socket_port = {}
consoles = [
  {{ name = "Dreamcast", slot = "A", input = "HDMI 1" }},
  {{ name = "Mega Drive", slot = "B", input = "HDMI 2" }},
]
"#,
        device.port, device.socket
    )
}

fn config_toml(
    dir: &Path,
    listen: u16,
    upstream: &str,
    token: &str,
    dns: &Resolvers,
    program: &Path,
) -> anyhow::Result<String> {
    let secrets = secrets(dir)?;
    let token_file = toml_path(&secrets.join("token"));
    let files = toml_path(&folder(dir)?);
    let workflow = toml_path(&workflow(dir)?);
    let state = toml_path(&dir.join("state.redb"));
    let at = |prefix: &str| toml_string(&format!("{upstream}/{prefix}"));
    let services: Vec<(&str, &str, &str, bool, &str)> = vec![
        // id, adapter, prefix, token file, more keys
        ("metrics", "prometheus", "prometheus", false, ""),
        ("alerts", "alertmanager", "alertmanager", false, ""),
        ("checks", "gatus", "gatus", false, ""),
        (
            "cluster",
            "kubernetes",
            "kubernetes",
            true,
            "[services.options]\nlonghorn = true\ndiscover_ingresses = false\n",
        ),
        ("series", "sonarr", "sonarr", true, ""),
        ("films", "radarr", "radarr", true, ""),
        ("torrents", "qbittorrent", "qbittorrent", false, ""),
        ("requests", "seerr", "seerr", true, ""),
        (
            "player",
            "plex",
            "plex",
            true,
            "[services.options]\npublic_url = \"https://films.example.org\"\n",
        ),
        ("money", "firefly-iii", "firefly", true, ""),
        ("health", "wger", "wger", true, ""),
        ("books", "kavita", "kavita", true, ""),
        (
            "news",
            "miniflux",
            "miniflux",
            true,
            "health_path = \"/healthcheck\"\n",
        ),
        (
            "git",
            "forgejo",
            "forgejo",
            true,
            "category = \"code\"\n[services.options]\nrepositories = [\"ana/site\"]\npackages = \"lab\"\npublic_url = \"https://git.example.org\"\nlimit_gb = 4\n",
        ),
        (
            "cloud-images",
            "oci",
            "",
            false,
            "category = \"code\"\n[services.options]\nimages = [\"example/reader\", \"example/site\"]\npublic_url = \"https://registry.example.org\"\n",
        ),
        (
            "hub",
            "github",
            "github",
            false,
            "[services.options]\nrepositories = [\"example/site\"]\n",
        ),
        ("house", "home-assistant", "home-assistant", true, ""),
        (
            "inbox",
            "matrix",
            "matrix",
            true,
            "[services.options]\nperson = \"operator\"\n",
        ),
        ("games", "romm", "romm", true, ""),
        (
            "photos",
            "immich",
            "immich",
            true,
            "[services.options]\nperson = \"operator\"\n",
        ),
        ("images", "comfyui", "comfyui", false, ""),
        ("llm", "openai", "openai", true, "category = \"ai\"\n"),
        ("vault", "vaultwarden", "vaultwarden", false, ""),
        ("dns-filter", "adguard-home", "adguard", false, ""),
        (
            "mesh",
            "headscale",
            "headscale",
            true,
            "[services.options]\nuser = \"family\"\npublic_url = \"https://vpn.example.org\"\n",
        ),
        (
            "tunnel",
            "wg-easy",
            "wg-easy",
            true,
            "[services.options]\nusername = \"admin\"\nendpoint = \"vpn.example.org:51820\"\n",
        ),
        ("firewall", "opnsense", "opnsense", true, ""),
        (
            "printer",
            "web",
            "web",
            false,
            "category = \"home\"\nruns_on = \"the office\"\n",
        ),
        ("diary-ana", "web", "web/diary-ana", false, ""),
        ("notes-bo", "web", "web/notes-bo", false, ""),
    ];
    // Where an app may be installed from: this lab's own, and the test's when
    // it runs one.
    let own = upstream.trim_start_matches("http://").to_string();
    let apps = Value::from_iter([own].into_iter().chain(std::env::var("PAAPEOS_LAB_APP")));
    // With an address people reach it at, a reverse proxy may ask it about an
    // application beside it (ADR 85).
    let behind = std::env::var("PAAPEOS_LAB_BEHIND_A_PROXY").ok();
    let public_url = behind
        .clone()
        .unwrap_or_else(|| format!("http://127.0.0.1:{listen}"));
    let proxies = Value::from_iter(behind.iter().map(|_| "127.0.0.1"));
    let mut text = format!(
        r#"# The shell lab: every service is the fake upstream at {upstream}.
# Written by `cargo run -p paaped --example shell_lab`; written again at
# every start.

[server]
listen = "127.0.0.1:{listen}"
title = "paapeOS lab"
shell = true
public_url = "{public_url}"
trusted_proxies = {proxies}

[auth]
mode = "token"

[[auth.tokens]]
name = "{OPERATOR}"
role = "operator"
sha256 = "{hash}"

[state]
path = {state}
history_days = 1
sample_seconds = 10

[pool]
enabled = true

[pool.profiles.lab]
commands = [{program}]
runners = ["process"]

[app_platform]
enabled = true
allowed_hosts = {apps}

[events]
retention = 1000

[home]
allow = ["light.*", "switch.*", "lock.front_door"]

[network]
measure = false
remote_access = true
query_log = true
names = ["nas.example.org", "tv.example.org", "git.example.org"]

[[network.resolvers]]
name = "Router"
address = "{dns_router}"

[[network.resolvers]]
name = "DNS filter"
address = "{dns_filter}"

[exposure]
house_domains = ["example.org"]
house_networks = ["192.0.2.0/24", "127.0.0.0/8"]
vpn_networks = ["100.64.0.0/10"]

[updates]
enabled = true
keep_clients = false

[comms]
enabled = true

[comms.channels.centre]
adapter = "centre"

[comms.channels.hook]
adapter = "webhook"
url = {hook}
secret_file = {hook_secret}
allow_http = true
allow_private = true

[[comms.routes]]
channels = ["centre", "hook"]

[[comms.events]]
topics = ["health", "actions", "tasks"]
to = ["{OPERATOR}"]

[pool.profiles.studio]
images = ["docker.io/jrottenberg/ffmpeg:*", "docker.io/barichello/godot-ci:*"]
runners = ["container"]

[studio.videos]
image = "docker.io/jrottenberg/ffmpeg:9.1-ubuntu2404"
profile = "studio"

[[studio.videos.presets]]
id = "web-720p"
name = "For the web, 720p"
kind = "transcode"
video = "h264"
quality = 23
max_height = 720
audio = "aac"
container = "mp4"

[[studio.videos.presets]]
id = "poster-frame"
name = "A poster frame"
kind = "thumbnail"

[studio.games]
profile = "studio"

[[studio.games.engines]]
id = "godot"
name = "Godot 4.8"
image = "docker.io/barichello/godot-ci:4.8"
program = "godot"
args = ["--headless", "--path", "{{project}}", "--export-release", "{{preset}}", "{{output}}"]

[[studio.games.projects]]
id = "maze"
name = "The maze"
engine = "godot"
repository = "https://git.example.org/ana/maze.git"
exports = [{{ preset = "Web", file = "maze.zip" }}, {{ preset = "Linux", file = "maze.x86_64" }}]

[actions.allowed_scopes]
cluster = ["web", "media", "apps"]

[[studio.images.workflows]]
id = "poster"
name = "Poster"
service = "images"
file = {workflow}
slots = {{ prompt = "/6/inputs/text", model = "/4/inputs/ckpt_name" }}

"#,
        hash = paapeos_web::auth::hash_token(token),
        hook = at("hook"),
        dns_router = dns.router,
        program = toml_path(program),
        dns_filter = dns.filter,
        hook_secret = toml_path(&secrets.join("hook")),
    );
    for computer in ["tower", "attic"] {
        let web = at(&format!("sunshine/{computer}"));
        text.push_str(&format!(
            "[[services]]\nid = \"{computer}\"\nname = \"{name}\"\nadapter = \"sunshine\"\n\
             url = {web}\nhealth_path = \"/serverinfo\"\ntoken_file = {token_file}\n\
             [services.options]\napps = [\"Desktop\", \"Night Rally\"]\n\
             username = \"admin\"\nadmin_url = {web}\n\n",
            name = service_name(computer),
        ));
    }
    for (id, adapter, prefix, with_token, more) in services {
        text.push_str(&format!(
            "[[services]]\nid = \"{id}\"\nname = \"{name}\"\nadapter = \"{adapter}\"\nurl = {url}\n",
            name = service_name(id),
            url = at(prefix)
        ));
        if adapter == "opnsense" {
            text.push_str(&format!(
                "token_file = {}\n[services.options]\noutside = [\"wan\"]\n",
                toml_path(&secrets.join("opnsense"))
            ));
        } else if with_token {
            text.push_str(&format!("token_file = {token_file}\n"));
        }
        text.push_str(more);
        text.push('\n');
    }
    text.push_str(&format!(
        "[[services]]\nid = \"house-ca\"\nname = \"Server authority\"\n\
         adapter = \"certificate-files\"\n[services.options]\nauthority_file = {}\n\n",
        toml_path(&authority(dir)?)
    ));
    text.push_str(&format!(
        "[access.services.player]\nhousehold = \"read\"\nagents = true\n\
         people = {{ {OPERATOR} = \"operate\" }}\n\n"
    ));
    for (name, app) in MEMBERS {
        text.push_str(&format!(
            "[[auth.tokens]]\nname = \"{name}\"\nrole = \"member\"\nsha256 = \"{}\"\n\n\
             [access.services.{app}]\npeople = {{ {name} = \"open\" }}\n\n",
            paapeos_web::auth::hash_token(&kept_token(dir, &format!("token-{name}"))?)
        ));
    }
    text.push_str(&format!(
        r#"[[services]]
id = "my-files"
adapter = "folder"
[services.options]
path = {files}
person = "{OPERATOR}"
writers = {{ {OPERATOR} = ["all"] }}

[[services]]
id = "shelf"
adapter = "folder"
[services.options]
path = {shelf}
readers = ["{OPERATOR}"]

"#,
        shelf = toml_path(&dir.join("shelf"))
    ));
    let sections = [
        ("home", "home", 15, "Home", "Casa", "Casa", None),
        (
            "messages",
            "chat",
            16,
            "Messages",
            "Mensajes",
            "Mensagens",
            None,
        ),
        ("games", "games", 17, "Games", "Juegos", "Jogos", None),
        ("study", "study", 18, "Study", "Estudio", "Estudo", None),
        (
            "projects",
            "projects",
            19,
            "Projects",
            "Proyectos",
            "Projetos",
            None,
        ),
        ("files", "folder", 13, "Files", "Archivos", "Arquivos", None),
        (
            "updates",
            "updates",
            14,
            "Updates",
            "Actualizaciones",
            "Atualizações",
            None,
        ),
        (
            "studio",
            "palette",
            45,
            "Studio",
            "Estudio creativo",
            "Estúdio",
            None,
        ),
        (
            "money",
            "wallet",
            35,
            "Money",
            "Dinero",
            "Dinheiro",
            Some("finance"),
        ),
        (
            "fitness",
            "heart",
            36,
            "Health",
            "Salud",
            "Saúde",
            Some("fitness"),
        ),
        (
            "reading",
            "book",
            37,
            "Reading",
            "Lectura",
            "Leitura",
            Some("reading"),
        ),
        (
            "news",
            "news",
            38,
            "News",
            "Noticias",
            "Notícias",
            Some("news"),
        ),
    ];
    for (id, icon, order, en, es, pt, shows) in sections {
        text.push_str(&format!(
            "[[sections]]\nid = \"{id}\"\nicon = \"{icon}\"\norder = {order}\nnames = {{ en = \"{en}\", es = \"{es}\", pt = \"{pt}\" }}\n"
        ));
        if let Some(shows) = shows {
            text.push_str(&format!(
                "shows = \"{shows}\"\n\n[sections.readers]\npeople = [\"{OPERATOR}\"]\n"
            ));
        }
        text.push('\n');
    }
    let apps = [
        ("Recipes", "apps/recipes", "home"),
        ("Photo frame", "apps/frame", "home"),
        ("Notebook", "apps/notebook", "work"),
    ];
    for (name, prefix, category) in apps {
        text.push_str(&format!(
            "[[apps]]\nname = \"{name}\"\nurl = {url}\ncategory = \"{category}\"\n\n",
            url = at(prefix)
        ));
    }
    if behind.is_some() {
        // Three applications the proxy in front knows differently: it asks
        // about the wiki, lets the handbook by, and has no route for the
        // journal.
        for (id, name) in [
            ("wiki", "Wiki"),
            ("handbook", "Handbook"),
            ("journal", "Journal"),
        ] {
            let host = format!("{id}.homelab.example");
            text.push_str(&format!(
                "[[apps]]\nname = \"{name}\"\nurl = \"https://{host}\"\n\n\
                 [forward_auth.apps.{id}]\nhost = \"{host}\"\nname = \"{name}\"\nlink = \"{id}\"\n\n"
            ));
        }
        // The installed app has a site of its own there too, which its
        // operator put among the things of every day (ADR 92).
        text.push_str(&format!(
            "[[apps]]\nname = \"Links\"\nurl = \"https://bookmarks.homelab.example/all\"\nplace = \"everyday\"\n\n\
             [forward_auth.apps.bookmarks]\nhost = \"bookmarks.homelab.example\"\nname = \"Bookmarks\"\napp = \"bookmarks\"\n\n\
             [access.apps.bookmarks]\npeople = {{ {OPERATOR} = \"operate\" }}\n\n"
        ));
        text.push_str(&format!(
            "[[services]]\nid = \"proxy\"\nname = \"Proxy\"\nadapter = \"traefik\"\nurl = {url}\n\n",
            url = at("traefik")
        ));
    }
    text.push_str(&format!(
        r#"[[agents]]
name = "Assistant"
role = "Answers questions about the lab"
url = {assistant}
workload = "ai/assistant"

[[agents]]
name = "Summariser"
role = "Summarises the news every morning"
workload = "ai/summariser"

[[inventory]]
name = "router"
address = "192.0.2.1"
role = "router"
os = "OPNsense 26.7"
access = "web interface only"
runs = ["Firewall", "DHCP"]

[[inventory]]
name = "switch"
role = "switch"
hardware = "24 ports, 4 SFP+"

[[inventory]]
name = "nas-1"
address = "192.0.2.20"
role = "storage"
os = "Debian 13"
hardware = "8 cores, 32 GB, 4 x 8 TB"
access = "ssh by key"
runs = ["Backups", "Media library"]

[[inventory]]
name = "backup-1"
address = "192.0.2.30"
role = "storage"
os = "Debian 13"
hardware = "4 cores, 16 GB, 2 x 4 TB"
runs = ["Off-site copies"]

[[inventory]]
name = "node-1"
address = "192.0.2.41"
role = "cluster node"
os = "Talos 1.12"
hardware = "8 cores, 32 GB"

[[topology.links]]
from = "router"
from_port = "LAN"
to = "switch"
to_port = "1"
label = "1 GbE"

[[topology.links]]
from = "switch"
from_port = "SFP1"
to = "nas-1"
to_port = "eth0"
label = "10 GbE"

[[topology.links]]
from = "switch"
from_port = "SFP2"
to = "backup-1"
to_port = "eth0"
label = "10 GbE"

[[topology.links]]
from = "switch"
from_port = "2"
to = "node-1"
to_port = "eth0"
label = "1 GbE"
"#,
        assistant = at("apps/assistant"),
    ));
    if places::asked() {
        text.push_str(places::CONFIG);
    }
    for (id, name) in day::asked().map_or(&[][..], |day| day::open(&day)) {
        let url = at(&format!("web/{id}/admin"));
        text.push_str(&format!(
            "\n[[services]]\nid = \"{id}\"\nname = \"{name}\"\nadapter = \"web\"\nurl = {url}\n"
        ));
    }
    Ok(text)
}

/// A DNS server on the loopback interface that answers every question for
/// an address with one in `192.0.2.0/24`; `filter` answers one name
/// differently, so the comparison of DNS servers has something to show.
/// Returns its address.
async fn dns_server(filter: bool) -> anyhow::Result<String> {
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let address = socket.local_addr()?.to_string();
    tokio::spawn(async move {
        let mut buffer = [0u8; 512];
        while let Ok((length, from)) = socket.recv_from(&mut buffer).await {
            if let Some(answer) = dns_answer(&buffer[..length], filter) {
                let _ = socket.send_to(&answer, from).await;
            }
        }
    });
    Ok(address)
}

/// The answer to one query of one question, or `None` for anything else.
fn dns_answer(query: &[u8], filter: bool) -> Option<Vec<u8>> {
    // The header, then the question: labels up to a zero, type and class.
    let mut at = 12;
    let mut labels = Vec::new();
    loop {
        let length = usize::from(*query.get(at)?);
        at += 1;
        if length == 0 {
            break;
        }
        labels.push(String::from_utf8_lossy(query.get(at..at + length)?).to_lowercase());
        at += length;
    }
    let question = query.get(12..at + 4)?;
    let name = labels.join(".");
    let last = match name.as_str() {
        "nas.example.org" => 10,
        "tv.example.org" if filter => 99,
        "tv.example.org" => 12,
        "git.example.org" => 40,
        _ => {
            // Not known: NXDOMAIN.
            let mut answer = query.get(..2)?.to_vec();
            answer.extend_from_slice(&[0x81, 0x83, 0, 1, 0, 0, 0, 0, 0, 0]);
            answer.extend_from_slice(question);
            return Some(answer);
        }
    };
    let mut answer = query.get(..2)?.to_vec();
    answer.extend_from_slice(&[0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0]);
    answer.extend_from_slice(question);
    // The name by a pointer to the question, A, IN, a minute, four bytes.
    answer.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 192, 0, 2, last]);
    Some(answer)
}

/// The `paaped` binary: the one `PAAPED` names, or the one beside this
/// example (`target/<profile>/examples/shell_lab` → `target/<profile>/paaped`).
fn paaped() -> anyhow::Result<PathBuf> {
    if let Some(program) = std::env::var_os("PAAPED") {
        return Ok(PathBuf::from(program));
    }
    let me = std::env::current_exe()?;
    let name = format!("paaped{}", std::env::consts::EXE_SUFFIX);
    let program = me
        .parent()
        .and_then(Path::parent)
        .map(|profile| profile.join(&name))
        .filter(|program| program.is_file())
        .ok_or_else(|| {
            anyhow::anyhow!("no {name} beside this example: build it first with `cargo build -p paaped`, or name it in PAAPED")
        })?;
    Ok(program)
}

/// Stops the server when the lab stops, however it stops.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What a person studies, kept by the server itself: a deck for the
/// operator, made once.
async fn seed_study(client: &Client) -> anyhow::Result<()> {
    if !client.study().await?.decks.is_empty() {
        return Ok(());
    }
    let deck = client.create_deck("Castellano B1").await?;
    for (front, back) in [
        ("la llave", "the key"),
        ("el puente", "the bridge"),
        ("la ventana", "the window"),
    ] {
        client.add_card(deck.id, front, back).await?;
    }
    Ok(())
}

/// Waits for what stops the lab: Ctrl-C, `SIGTERM` on Unix, or, with
/// `--until-stdin-closes`, the end of its standard input (a test that
/// started it closes it, and the server stops with the lab on every system).
async fn stopped(until_stdin_closes: bool) {
    if until_stdin_closes {
        let closed = tokio::task::spawn_blocking(|| {
            let mut sink = Vec::new();
            let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut sink);
        });
        tokio::select! {
            () = signalled() => {}
            _ = closed => {}
        }
        return;
    }
    signalled().await;
}

/// Ctrl-C, or `SIGTERM` on Unix.
async fn signalled() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Starts `program` with `config` and waits until it answers.
async fn serve(
    dir: &Path,
    program: &Path,
    config: &Path,
    client: &Client,
) -> anyhow::Result<Server> {
    let log = std::fs::File::create(dir.join("paaped.log"))?;
    let mut server = Server(
        Command::new(program)
            .arg("--config")
            .arg(config)
            .env(
                "RUST_LOG",
                std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into()),
            )
            // The rounds of a lab follow each other at once.
            .env("PAAPEOS_MEASURE_PAUSE_SECONDS", "0")
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()?,
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    while client.health().await.is_err() {
        if let Some(status) = server.0.try_wait()? {
            anyhow::bail!(
                "paaped exited with {status}; see {}",
                dir.join("paaped.log").display()
            );
        }
        if Instant::now() > deadline {
            anyhow::bail!(
                "paaped did not answer in 60 s; see {}",
                dir.join("paaped.log").display()
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(server)
}

/// A server with nothing on it but its door, in the state `door` names.
async fn open_door(dir: &Path, door: &str, until_stdin_closes: bool) -> anyhow::Result<()> {
    anyhow::ensure!(
        [
            "new",
            "asking",
            "outside",
            "no-approver",
            "invited",
            "signed-out",
            "plain",
            "certificate"
        ]
        .contains(&door),
        "--door is new, asking, outside, no-approver, invited, signed-out, plain or certificate"
    );
    let new = door == "new";
    let state = dir.join("door.redb");
    // Each state starts from nothing: who signed in before is part of it.
    match std::fs::remove_file(&state) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let token = kept_token(dir, "token")?;
    let own = lab_port(dir)?;
    let port = own.number();
    let mut text = format!(
        "[server]\nlisten = \"127.0.0.1:{port}\"\npublic_url = \"http://127.0.0.1:{port}\"\nshell = true\n\
         trusted_proxies = [\"127.0.0.1/32\"]\n\n[state]\npath = {}\n\n\
         [updates]\nkeep_clients = false\n\n[auth]\nmode = \"token\"\n",
        toml_path(&state)
    );
    let address = format!("public_url = \"http://127.0.0.1:{port}\"\n");
    match door {
        "plain" => text = text.replace(&address, ""),
        "certificate" => {
            text = text.replace(
                &address,
                "public_url = \"https://paapeos.homelab.example\"\n",
            );
            let file = authority(dir)?;
            text.push_str(&format!(
                "\n[[services]]\nid = \"authority\"\nadapter = \"certificate-files\"\n\
                 [services.options]\nauthority_file = {}\n",
                toml_path(&file)
            ));
        }
        _ => {}
    }
    if new {
        text = text.replace("trusted_proxies = [\"127.0.0.1/32\"]\n", "");
    } else {
        text.push_str(&format!(
            "\n[[auth.tokens]]\nname = \"{OPERATOR}\"\nrole = \"operator\"\nsha256 = \"{}\"\n",
            paapeos_web::auth::hash_token(&token)
        ));
    }
    let config = dir.join("door.toml");
    std::fs::write(&config, text)?;
    let program = paaped()?;
    let url = format!("http://127.0.0.1:{port}");
    let client = Client::new(ClientConfig::new(&url)?.with_timeout(Duration::from_secs(30)))?;
    let _server = serve(dir, &program, &config, &client).await?;

    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let form = |path: &str, from: &str| {
        http.post(format!("{url}{path}"))
            .header("content-type", "application/x-www-form-urlencoded")
            .header(
                "user-agent",
                "Mozilla/5.0 (Linux; Android 15) Chrome/143.0 Mobile",
            )
            .header("x-forwarded-for", from)
    };
    match door {
        "asking" => {
            form("/login/device", "192.168.0.41")
                .body("name=Bo")
                .send()
                .await?;
        }
        "outside" => {
            form("/login/device", "203.0.113.9")
                .body("name=Bo")
                .send()
                .await?;
        }
        "no-approver" | "invited" | "signed-out" => {
            let held = |answer: &reqwest::Response| {
                answer
                    .headers()
                    .get_all("set-cookie")
                    .iter()
                    .filter_map(|value| value.to_str().ok()?.split(';').next())
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            let entered = form("/login", "192.168.0.41")
                .body(format!("token={token}&remember=on"))
                .send()
                .await?;
            let cookie = held(&entered);
            let page = http
                .get(format!("{url}/sessions"))
                .header("cookie", &cookie)
                .send()
                .await?
                .text()
                .await?;
            let csrf = page
                .split("name=\"csrf\" value=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .ok_or_else(|| anyhow::anyhow!("the operator did not sign in"))?;
            if door == "invited" {
                let made: Value = http
                    .post(format!("{url}/api/v1/device/invitations"))
                    .header("cookie", &cookie)
                    .header("x-csrf-token", csrf)
                    .json(&json!({ "name": "Ana", "role": "member" }))
                    .send()
                    .await?
                    .json()
                    .await?;
                let link = made["url"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("nobody was invited: {made}"))?;
                println!("INVITATION_URL={link}");
            } else {
                let forget = match door {
                    "no-approver" => "&forget=on",
                    _ => "",
                };
                let left = form("/logout", "192.168.0.41")
                    .header("cookie", &cookie)
                    .body(format!("csrf={csrf}{forget}"))
                    .send()
                    .await?;
                if door == "signed-out" {
                    println!("COOKIE={}", held(&left));
                }
            }
        }
        _ => {}
    }
    println!(
        "COMMAND={} --config {} approve",
        program.display(),
        config.display()
    );
    println!("LOGIN_URL={url}/login");
    if !new {
        println!("TOKEN={token}");
    }
    stopped(until_stdin_closes).await;
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or_else(|| {
            anyhow::anyhow!("usage: shell_lab <directory> [--door <state>] [--until-stdin-closes]")
        })?;
    let until_stdin_closes = std::env::args().any(|arg| arg == "--until-stdin-closes");
    let door = std::env::args().skip_while(|arg| arg != "--door").nth(1);
    std::fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;
    if let Some(door) = door {
        return open_door(&dir, &door, until_stdin_closes).await;
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let upstream = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        let app = axum::Router::new().fallback(answer);
        let _ = axum::serve(listener, app).await;
    });
    if network::asked() {
        return network::open(&dir, &upstream, until_stdin_closes).await;
    }

    let dns = Resolvers {
        router: dns_server(false).await?,
        filter: dns_server(true).await?,
    };
    let token = kept_token(&dir, "token")?;
    let own = lab_port(&dir)?;
    let port = own.number();
    let program = paaped()?;
    let config = dir.join("config.toml");
    let device = stand_in::StandIn::start().await;
    let mut text = config_toml(&dir, port, &upstream, &token, &dns, &program)?;
    text.push_str(&converter(&device));
    std::fs::write(&config, text)?;

    let url = format!("http://127.0.0.1:{port}");
    let client = Client::new(
        ClientConfig::new(&url)?
            .with_token(&token)
            .with_timeout(Duration::from_secs(30)),
    )?;
    let mut server = serve(&dir, &program, &config, &client).await?;
    if let Err(error) = seed_study(&client).await {
        eprintln!("the study deck was not made: {error}");
    }
    let (stop_agent, shutdown) = watch::channel(false);
    let agent = match machine(&dir, &url, &client).await {
        Ok(agent) => Some(tokio::spawn(Arc::new(agent).run(shutdown))),
        Err(error) => {
            eprintln!("this computer did not join the pool: {error:#}");
            None
        }
    };
    if let Err(error) = install_bookmarks(&client, &upstream).await {
        eprintln!("the bookmarks app was not installed: {error}");
    }
    if let Err(error) = first_task(&client, &program).await {
        eprintln!("the first task was not submitted: {error}");
    }

    println!("UPSTREAM_URL={upstream}");
    println!("CONFIG={}", config.display());
    for (name, _) in MEMBERS {
        let token = kept_token(&dir, &format!("token-{name}"))?;
        println!("TOKEN_{}={token}", name.to_uppercase());
    }
    println!("SHELL_URL={url}/shell");
    println!("LOGIN_URL={url}/login");
    println!("TOKEN={token}");

    let stop = stopped(until_stdin_closes);
    tokio::pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop => break,
            () = tokio::time::sleep(Duration::from_millis(500)) => {
                if let Some(status) = server.0.try_wait()? {
                    anyhow::bail!("paaped exited with {status}; see {}", dir.join("paaped.log").display());
                }
            }
        }
    }
    let _ = stop_agent.send(true);
    if let Some(agent) = agent {
        let _ = tokio::time::timeout(Duration::from_secs(5), agent).await;
    }
    Ok(())
}

/// The port of the lab's server: the one it had before in this directory
/// when it is free (the agent's state names the server's address), or a
/// new one. It is the lab's for as long as it is held.
fn lab_port(dir: &Path) -> anyhow::Result<Port> {
    let file = dir.join("port");
    let before = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| text.trim().parse::<u16>().ok())
        .and_then(Port::claim);
    let port = before.unwrap_or_else(Port::free);
    std::fs::write(&file, port.number().to_string())?;
    Ok(port)
}

/// This computer, as a machine of the pool: the real agent, joined once
/// with a single-use enrolment token and kept in `<dir>/agent`, offering
/// the process runner only.
async fn machine(dir: &Path, url: &str, client: &Client) -> anyhow::Result<paapeos_agent::Agent> {
    let paths = AgentPaths::new(dir.join("agent"));
    let state = match State::load(&paths.state_file())? {
        // The machine's credential holds wherever the server listens now.
        Some(state) => State {
            server: url.to_string(),
            ..state
        },
        None => {
            let _ = std::fs::remove_dir_all(paths.root());
            let enrolment = client
                .create_enrolment(&CreateEnrolment {
                    ttl_seconds: None,
                    note: Some("the shell lab's own computer".into()),
                    machine: None,
                })
                .await?;
            let mut options = JoinOptions::new(url, &enrolment.token);
            options.name = Some(day::own_name().unwrap_or("lab-machine").into());
            options.labels = vec!["lab=shell".into()];
            setup::join(&paths, options).await?
        }
    };
    let options = RunOptions {
        grace: Duration::from_secs(2),
        engines: Vec::new(),
        virtual_machines: false,
        ..RunOptions::default()
    };
    setup::agent(&paths, &state, options).await
}

/// Installs the bookmarks app, at the address it has now: a lab started again
/// in the same directory installed it at another.
async fn install_bookmarks(client: &Client, upstream: &str) -> anyhow::Result<()> {
    let manifest = include_str!("../../../examples/apps/bookmarks/paapeos-app.toml");
    let _ = client.remove_app("bookmarks").await;
    let request = InstallRequest {
        endpoint: Some(format!("{upstream}/bookmarks")),
        grants: Grants::all(&Manifest::from_toml(manifest)?),
        ..InstallRequest::default()
    };
    client.install_app(&request).await?;
    Ok(())
}

/// A task for the pool to have run: `paaped --version`, submitted once
/// (the same idempotency key gives back the same task).
async fn first_task(client: &Client, program: &Path) -> anyhow::Result<()> {
    let mut spec = ProcessSpec::new(&program.display().to_string());
    spec.args = vec!["--version".into()];
    let mut request = TaskRequest::new("paaped-version", "lab", "lab", TaskSpec::Process(spec));
    request.requirements.cpu_millis = 10;
    request.requirements.memory_bytes = 16 << 20;
    request.requirements.timeout_seconds = 60;
    request.idempotency_key = Some("shell-lab-version".into());
    client.submit_task(&request).await?;
    Ok(())
}
