//! What the daemon of a tunnel outside a cluster publishes (ADR 33 and 55):
//! `cloudflared` and the client of frp. Read only: no reach is applied
//! through either.
//!
//! `cloudflared`: `GET /config` of its metrics server, the ingress rules it
//! runs. The product's documentation does not give this route; it was
//! written from its source (2026.12.2: `metrics/metrics.go`,
//! `orchestration/orchestrator.go` and `ingress/`). Each host name is a
//! route published to the internet. An answer of any other shape is an
//! error, never an empty list.
//!
//! frp: `GET /api/status` of the client's web server, the proxies it has by
//! type, written from its source (0.72.1: `client/http/controller.go` and
//! `client/http/model/types.go`), and tried against it. Each running proxy
//! that the server opens to others is a route; `stcp`, `sudp` and `xtcp` ones are reached only by
//! a visitor who holds their key, and are left out.
//!
//! A daemon writes its own machine as `localhost`. It is matched with a
//! service only when the machine's address is known.

use super::caddy::backend;
use super::traefik::{machine, Login};
use crate::http::{base, json, text};
use paapeos_core::async_trait;
use paapeos_core::exposure::reach::{host_of, Published, PublishedRoutes, Route, RouteKind};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Client, Url};
use serde_json::Value;
use std::collections::BTreeMap;
use std::net::IpAddr;

const CLOUDFLARED: &str = "cloudflared";
const FRP: &str = "frp";

fn unexpected(provider: &str, what: &str) -> ProviderError {
    ProviderError::Invalid(format!("{provider}: unexpected response, no {what}"))
}

/// A route of a tunnel, of which only the daemon's side is known.
fn route(name: String, hosts: Vec<String>, mut backends: Vec<String>) -> Route {
    backends.sort();
    backends.dedup();
    Route {
        source: String::new(),
        kind: RouteKind::Tunnel,
        name,
        hosts,
        service: None,
        addresses: Vec::new(),
        backends,
        public: None,
        sign_in: None,
        allow_list: Vec::new(),
        client_address: None,
    }
}

/// Where an ingress rule sends, as `host:port`; `None` for what is no
/// address (a socket, `hello_world`, a bastion).
fn origin(service: &str, machine: Option<IpAddr>) -> Option<String> {
    let url = Url::parse(service).ok()?;
    let host = url.host_str()?;
    let port = url.port_or_known_default()?;
    backend(&format!("{host}:{port}"), machine)
}

/// Reads `GET /config` of `cloudflared`: one route for each host name of
/// its ingress rules. Rules without a host name and rules that only answer
/// a status are left out.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the answer is not a configuration of
/// ingress rules.
pub fn parse_cloudflared(body: &Value, machine: Option<IpAddr>) -> ProviderResult<Published> {
    body.get("version")
        .and_then(Value::as_i64)
        .ok_or_else(|| unexpected(CLOUDFLARED, "version"))?;
    let rules = body
        .pointer("/config/ingress")
        .and_then(Value::as_array)
        .ok_or_else(|| unexpected(CLOUDFLARED, "config.ingress"))?;
    // Of each host name: where it sends, and whether every rule asks for
    // Access.
    let mut hosts: BTreeMap<String, (Vec<String>, bool)> = BTreeMap::new();
    for rule in rules {
        let host = text(rule, "/hostname").ok_or_else(|| unexpected(CLOUDFLARED, "hostname"))?;
        let service = text(rule, "/service").ok_or_else(|| unexpected(CLOUDFLARED, "service"))?;
        if matches!(host.as_str(), "" | "*") || service.starts_with("http_status:") {
            continue;
        }
        let access = rule
            .pointer("/originRequest/access/required")
            .and_then(Value::as_bool)
            == Some(true);
        let entry = hosts
            .entry(host.to_ascii_lowercase())
            .or_insert_with(|| (Vec::new(), true));
        entry.0.extend(origin(&service, machine));
        entry.1 &= access;
    }
    let routes = hosts
        .into_iter()
        .map(|(host, (backends, access))| Route {
            public: Some(true),
            // Without it, Access may still be set at the provider.
            sign_in: access.then_some(true),
            ..route(host.clone(), vec![host], backends)
        })
        .collect();
    Ok(Published {
        routes,
        listeners: Vec::new(),
    })
}

/// Reads `GET /api/status` of a frp client: one route for each running
/// proxy that the server opens to others.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the answer is not lists of proxies by
/// type.
pub fn parse_frp(body: &Value, machine: Option<IpAddr>) -> ProviderResult<Published> {
    let groups = body
        .as_object()
        .ok_or_else(|| unexpected(FRP, "lists of proxies"))?;
    let mut routes = Vec::new();
    for group in groups.values() {
        let proxies = group
            .as_array()
            .ok_or_else(|| unexpected(FRP, "list of proxies"))?;
        for proxy in proxies {
            let field =
                |name: &str| text(proxy, &format!("/{name}")).ok_or_else(|| unexpected(FRP, name));
            let (name, kind, status) = (field("name")?, field("type")?, field("status")?);
            let local = field("local_addr")?;
            let remote = field("remote_addr")?;
            if status != "running" || matches!(kind.as_str(), "stcp" | "sudp" | "xtcp") {
                continue;
            }
            // A port of the server for TCP and UDP (`server:6000`); for
            // the others, the host names it answers for, with their port
            // when it is not the usual one.
            let (hosts, addresses) = if matches!(kind.as_str(), "tcp" | "udp") {
                (Vec::new(), backend(&remote, machine).into_iter().collect())
            } else {
                let mut hosts: Vec<String> = remote.split(',').filter_map(host_of).collect();
                hosts.sort();
                hosts.dedup();
                (hosts, Vec::new())
            };
            // A plugin answers itself: there is no local address.
            let backends = backend(&local, machine).into_iter().collect();
            routes.push(Route {
                addresses,
                ..route(name, hosts, backends)
            });
        }
    }
    routes.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Published {
        routes,
        listeners: Vec::new(),
    })
}

/// A `cloudflared`, read through its metrics server.
pub struct Cloudflared {
    client: Client,
    url: String,
    machine: Option<IpAddr>,
}

impl Cloudflared {
    /// The one whose metrics server is at `url`, on the machine `on`; the
    /// address in `url` when it is not given and is not the loopback.
    #[must_use]
    pub fn new(client: Client, url: &str, on: Option<IpAddr>) -> Cloudflared {
        Cloudflared {
            client,
            url: base(url),
            machine: on.or_else(|| machine(url)),
        }
    }
}

#[async_trait]
impl PublishedRoutes for Cloudflared {
    async fn published(&self) -> ProviderResult<Published> {
        let request = self.client.get(format!("{}/config", self.url));
        parse_cloudflared(&json(request, CLOUDFLARED).await?, self.machine)
    }
}

/// A frp client, read through its web server.
pub struct Frp {
    client: Client,
    url: String,
    login: Login,
    machine: Option<IpAddr>,
}

impl Frp {
    /// The client whose web server is at `url`, on the machine `on`, as
    /// for [`Cloudflared::new`].
    #[must_use]
    pub fn new(client: Client, url: &str, login: Login, on: Option<IpAddr>) -> Frp {
        Frp {
            client,
            url: base(url),
            login,
            machine: on.or_else(|| machine(url)),
        }
    }
}

#[async_trait]
impl PublishedRoutes for Frp {
    async fn published(&self) -> ProviderResult<Published> {
        let request = self.client.get(format!("{}/api/status", self.url));
        let request = self.login.sign(request).await?;
        parse_frp(&json(request, FRP).await?, self.machine)
    }
}

#[cfg(test)]
mod tests;
