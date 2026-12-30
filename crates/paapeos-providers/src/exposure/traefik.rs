//! What a Traefik outside a cluster publishes, and applying a reach through
//! its file provider (ADR 33 and 55).
//!
//! Reading: the API's HTTP routers, services, middlewares and entry points.
//! Every router that is not disabled is a route, but Traefik's own. TCP and
//! UDP routers are not read.
//!
//! Writing, only when the owner names a directory Traefik's file provider
//! watches: one file, `paapeos-reach-<service>.toml`, with a copy of the
//! router that leads to the service, one step of priority above it and with
//! an allow-list in front. The owner's router is never edited: it stays,
//! shadowed by the copy, so taking the file away restores it.

use crate::http::{bearer, expect, json_with_headers, secret, text};
use paapeos_core::async_trait;
use paapeos_core::exposure::enforce::{
    allow_list_refusal, Change, Plan, ReachEnforcer, Refusal, Target,
};
use paapeos_core::exposure::reach::{Published, PublishedRoutes, Reach, Route, RouteKind};
use paapeos_core::exposure::Network;
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Client, RequestBuilder, Url};
use serde_json::Value;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What the names of paapeOS's file, routers and middleware start with.
const PREFIX: &str = "paapeos-reach-";
/// The start of every file paapeOS writes: one without it is the owner's.
const HEADER: &str = "# Written by paapeOS";
/// Pages read of one list, of a hundred each.
const MAX_PAGES: usize = 50;
/// How deep a chain of middlewares, or a service made of services, is
/// followed.
const MAX_DEPTH: usize = 8;
/// Between two looks at whether Traefik loaded a file.
const POLL: Duration = Duration::from_millis(250);

/// The four lists of the API a route is read from.
#[derive(Debug, Default)]
struct Api {
    routers: Vec<Value>,
    services: Vec<Value>,
    middlewares: Vec<Value>,
    entry_points: Vec<Value>,
}

/// What the API does not say, and the owner does.
#[derive(Debug, Clone, Default)]
pub struct Front {
    /// The addresses the proxy answers on, each with its port when the
    /// owner wrote one.
    pub addresses: Vec<String>,
    /// Whether the proxy sees each client's own address; `None` when the
    /// owner did not say.
    pub sees_clients: Option<bool>,
}

/// How paapeOS signs in to the API, when something in front of it asks.
#[derive(Debug, Clone, Default)]
pub struct Login {
    /// The user of HTTP Basic; without one the token is sent as a bearer.
    pub username: Option<String>,
    /// The file with the password or the token.
    pub token_file: Option<PathBuf>,
}

impl Login {
    /// `request` with the sign-in, read from its file each time.
    pub(super) async fn sign(&self, request: RequestBuilder) -> ProviderResult<RequestBuilder> {
        match (&self.username, &self.token_file) {
            (Some(user), Some(file)) => {
                Ok(request.basic_auth(user, Some(secret(file, "password").await?)))
            }
            (_, file) => bearer(request, file.as_deref(), "token").await,
        }
    }
}

/// `name` with its provider: a name without one is of the provider of what
/// names it.
fn qualified(name: &str, provider: &str) -> String {
    if name.contains('@') {
        name.to_string()
    } else {
        format!("{name}@{provider}")
    }
}

fn names(item: &Value, pointer: &str) -> Vec<String> {
    item.pointer(pointer)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

fn name_of(item: &Value) -> String {
    text(item, "/name").unwrap_or_default()
}

fn provider_of(item: &Value) -> String {
    text(item, "/provider").unwrap_or_default()
}

/// Whether Traefik serves it: a router with a `warning` answers too.
fn works(item: &Value) -> bool {
    text(item, "/status").as_deref() != Some("disabled")
}

/// The full name of the service a router sends to.
fn service_of(router: &Value) -> Option<String> {
    let service = text(router, "/service").filter(|s| !s.is_empty())?;
    Some(qualified(&service, &provider_of(router)))
}

/// Its priority: the length of its rule unless it has one of its own.
fn priority_of(router: &Value) -> i64 {
    let own = router.get("priority").and_then(Value::as_i64);
    own.filter(|p| *p != 0).unwrap_or_else(|| {
        let rule = text(router, "/rule").unwrap_or_default();
        i64::try_from(rule.len()).unwrap_or(i64::MAX)
    })
}

/// Whether paapeOS wrote the router, for whatever service.
fn ours(router: &Value) -> bool {
    name_of(router).starts_with(PREFIX) && provider_of(router) == "file"
}

/// Whether paapeOS wrote the router for `service`. An id has no `_`, so
/// the copies of `wiki` are never taken for those of `wiki-web`.
fn ours_for(router: &Value, service: &str) -> bool {
    let name = name_of(router);
    let own = name.split('@').next().unwrap_or_default();
    ours(router)
        && own
            .strip_prefix(PREFIX)
            .and_then(|rest| rest.split('_').next())
            == Some(service)
}

/// Whether nothing reaches `router` any more, because paapeOS's `copy` of
/// it takes every request first. On one entry point, a router with TLS and
/// one without it never take each other's.
fn shadows(copy: &Value, router: &Value) -> bool {
    let entries = names(copy, "/entryPoints");
    let tls = |router: &Value| router.get("tls").is_some_and(|tls| !tls.is_null());
    ours(copy)
        && !ours(router)
        && works(copy)
        && text(copy, "/rule") == text(router, "/rule")
        && service_of(copy) == service_of(router)
        && tls(copy) == tls(router)
        && priority_of(copy) > priority_of(router)
        && names(router, "/entryPoints")
            .iter()
            .all(|entry| entries.contains(entry))
}

/// Whether the router answers over TLS.
fn secure(router: &Value) -> bool {
    router.get("tls").is_some_and(|tls| !tls.is_null())
}

/// Whether a rule may take a request for a host it does not write: one of its
/// alternatives is a pattern of names, a path alone or a name denied.
fn takes_unnamed(rule: &str) -> bool {
    let rule = bare(rule);
    let either = split(rule, "||");
    if either.len() > 1 {
        return either.into_iter().any(takes_unnamed);
    }
    let all = split(rule, "&&");
    if all.len() > 1 {
        return all.into_iter().all(takes_unnamed);
    }
    rule.starts_with('!') || hosts(rule).is_empty()
}

/// Whether a rule takes only some of the requests for a host that it names, by
/// their path or something else that they say.
fn takes_some(rule: &str) -> bool {
    let rule = bare(rule);
    let either = split(rule, "||");
    if either.len() > 1 {
        let mut named = either.into_iter().filter(|one| !hosts(one).is_empty());
        return named.any(takes_some);
    }
    let all = split(rule, "&&");
    all.len() > 1
        && all.into_iter().any(|one| {
            if hosts(one).is_empty() {
                narrows(one)
            } else {
                takes_some(one)
            }
        })
}

/// Whether a part of a rule that names no host leaves the first page of one
/// out. Who asks, and what is denied, does not.
fn narrows(rule: &str) -> bool {
    let rule = bare(rule).to_ascii_lowercase();
    let either = split(&rule, "||");
    if either.len() > 1 {
        return either.into_iter().all(narrows);
    }
    let all = split(&rule, "&&");
    if all.len() > 1 {
        return all.into_iter().any(narrows);
    }
    let path = rule.strip_prefix("pathprefix(");
    let path = path.map(|rest| rest.trim_matches([' ', ')', '`', '"']));
    let of_all = ["!", "hostregexp(", "clientip("];
    path != Some("/") && !of_all.iter().any(|start| rule.starts_with(start))
}

/// Where each character of a rule outside quotes is, and how many
/// parentheses it is inside.
fn unquoted(rule: &str) -> Vec<(usize, usize)> {
    let (mut out, mut depth, mut quoted) = (Vec::new(), 0_usize, None);
    for (at, c) in rule.char_indices() {
        if quoted.is_some() {
            quoted = quoted.filter(|quote| *quote != c);
            continue;
        }
        match c {
            '`' | '"' => quoted = Some(c),
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        out.push((at, depth));
        depth += usize::from(c == '(');
    }
    out
}

/// The parts of a rule between each `operator` that is in no parentheses.
fn split<'a>(rule: &'a str, operator: &str) -> Vec<&'a str> {
    let (mut parts, mut start) = (Vec::new(), 0);
    for (at, depth) in unquoted(rule) {
        if depth == 0 && at >= start && rule[at..].starts_with(operator) {
            parts.push(&rule[start..at]);
            start = at + operator.len();
        }
    }
    parts.push(&rule[start..]);
    parts
}

/// A rule without the parentheses around the whole of it.
fn bare(rule: &str) -> &str {
    let mut rule = rule.trim();
    while let Some(inner) = rule.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        // `(a) || (b)` opens and closes too, and not around the whole.
        let within = |(at, depth): (usize, usize)| at == 0 || at + 1 == rule.len() || depth > 0;
        if !unquoted(rule).into_iter().all(within) {
            break;
        }
        rule = inner.trim();
    }
    rule
}

/// The host names of every `Host(...)` of a rule that is not negated.
fn hosts(rule: &str) -> Vec<String> {
    let lower = rule.to_ascii_lowercase();
    let mut out: Vec<String> = Vec::new();
    for (at, _) in lower.match_indices("host(") {
        let before = lower[..at].trim_end();
        if before.ends_with(|c: char| c == '!' || c.is_ascii_alphanumeric()) {
            continue;
        }
        let mut rest = rule[at + "host(".len()..].trim_start();
        while let Some(quote) = rest.chars().next().filter(|c| matches!(c, '`' | '"')) {
            let Some((host, after)) = rest[1..].split_once(quote) else {
                break;
            };
            let host = host.trim().to_ascii_lowercase();
            if !host.is_empty() && !out.contains(&host) {
                out.push(host);
            }
            rest = after.trim_start().trim_start_matches(',').trim_start();
        }
    }
    out
}

/// The network each entry of a list names, or `None` when one of them
/// cannot be read: a list known in part would look narrower than it is.
pub(super) fn networks(list: &[String]) -> Option<Vec<Network>> {
    list.iter().map(|entry| Network::parse(entry)).collect()
}

/// What both lists let in, when something is; the first otherwise.
pub(super) fn both(first: Vec<Network>, second: &[Network]) -> Vec<Network> {
    let mut out: Vec<Network> = Vec::new();
    for a in &first {
        for b in second {
            let narrow = if a.covers(b) {
                b
            } else if b.covers(a) {
                a
            } else {
                continue;
            };
            if !out.contains(narrow) {
                out.push(*narrow);
            }
        }
    }
    if out.is_empty() {
        first
    } else {
        out
    }
}

/// `address` as a route writes it: IPv6 in brackets.
pub(super) fn written(address: IpAddr) -> String {
    match address {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    }
}

/// The address in the text of `[services.options] addresses`: an IP, with a
/// port or not.
///
/// # Errors
///
/// A message that names the option.
pub fn front_address(given: &str) -> Result<String, String> {
    let given = given.trim();
    if let Ok(address) = given
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
    {
        return Ok(written(address));
    }
    given
        .parse::<std::net::SocketAddr>()
        .map(|address| address.to_string())
        .map_err(|_| {
            format!("options.addresses: {given:?} is not an IP address, with or without a port")
        })
}

/// The address of the API's own machine, when its URL has it.
pub(super) fn machine(url: &str) -> Option<IpAddr> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?;
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        .ok()
        // Only the machine itself says this: it is no address of the house.
        .filter(|address| !address.is_loopback() && !address.is_unspecified())
}

impl Api {
    fn find<'a>(list: &'a [Value], name: &str) -> Option<&'a Value> {
        list.iter()
            .find(|item| item.get("name").and_then(Value::as_str) == Some(name))
    }

    /// The middlewares `wanted` names, those of a chain in place of it.
    fn middlewares<'a>(
        &'a self,
        wanted: &[String],
        provider: &str,
        depth: usize,
    ) -> Vec<&'a Value> {
        let mut out = Vec::new();
        for name in wanted {
            let Some(found) = Api::find(&self.middlewares, &qualified(name, provider)) else {
                continue;
            };
            if found.get("chain").is_some() && depth < MAX_DEPTH {
                let inside = names(found, "/chain/middlewares");
                out.extend(self.middlewares(&inside, &provider_of(found), depth + 1));
            } else {
                out.push(found);
            }
        }
        out
    }

    /// Every middleware a request of `router` goes through. The entry
    /// points' come first, and Traefik already lists them in the router;
    /// they are added here for a version that does not.
    fn through<'a>(&'a self, router: &Value) -> Vec<&'a Value> {
        let mut wanted: Vec<String> = self.entry_middlewares(router);
        for name in names(router, "/middlewares") {
            let name = qualified(&name, &provider_of(router));
            if !wanted.contains(&name) {
                wanted.push(name);
            }
        }
        self.middlewares(&wanted, &provider_of(router), 0)
    }

    /// What every entry point of `router` puts in front of it.
    fn entry_middlewares(&self, router: &Value) -> Vec<String> {
        let mut each = names(router, "/entryPoints").into_iter().map(|entry| {
            Api::find(&self.entry_points, &entry)
                .map(|e| names(e, "/http/middlewares"))
                .unwrap_or_default()
        });
        let first = each.next().unwrap_or_default();
        let rest: Vec<Vec<String>> = each.collect();
        first
            .into_iter()
            .filter(|name| rest.iter().all(|other| other.contains(name)))
            .collect()
    }

    /// The names of `service` and of every service it is made of.
    fn tree(&self, service: &str, depth: usize) -> Vec<String> {
        let mut out = vec![service.to_string()];
        let Some(found) = Api::find(&self.services, service).filter(|_| depth < MAX_DEPTH) else {
            return out;
        };
        let provider = provider_of(found);
        let parts = ["weighted", "highestRandomWeight"]
            .iter()
            .filter_map(|kind| found.pointer(&format!("/{kind}/services"))?.as_array())
            .flatten()
            .filter_map(|part| text(part, "/name"));
        let mirrors = found
            .pointer("/mirroring/mirrors")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|part| text(part, "/name"));
        let named = [
            "/mirroring/service",
            "/failover/service",
            "/failover/fallback",
        ]
        .iter()
        .filter_map(|pointer| text(found, pointer));
        for part in parts.chain(mirrors).chain(named) {
            for name in self.tree(&qualified(&part, &provider), depth + 1) {
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        out
    }

    /// Where `service` sends, as `host:port`. The proxy's own machine is
    /// written with its address, when it is known.
    fn backends(&self, service: &str, machine: Option<IpAddr>) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for name in self.tree(service, 0) {
            let servers = Api::find(&self.services, &name)
                .and_then(|s| s.pointer("/loadBalancer/servers"))
                .and_then(Value::as_array);
            for server in servers.into_iter().flatten() {
                let Some(url) = text(server, "/url").and_then(|u| Url::parse(&u).ok()) else {
                    continue;
                };
                let Some(host) = url.host_str() else { continue };
                let own = host == "localhost"
                    || host
                        .trim_matches(['[', ']'])
                        .parse::<IpAddr>()
                        .is_ok_and(|a| a.is_loopback());
                let host = match machine.filter(|_| own) {
                    Some(address) => written(address),
                    None => host.to_ascii_lowercase(),
                };
                // `h2c`, which has no port of its own, is plain HTTP.
                let port = url.port_or_known_default().unwrap_or(80);
                out.push(format!("{host}:{port}"));
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The hosts of other routers whose requests `router` may take without
    /// naming them: those it shares an entry point and TLS or not with,
    /// and comes before.
    fn may_take(&self, router: &Value) -> Vec<String> {
        let rule = text(router, "/rule").unwrap_or_default();
        if !takes_unnamed(&rule) {
            return Vec::new();
        }
        let entries = names(router, "/entryPoints");
        let mut out: Vec<String> = self
            .routers
            .iter()
            .filter(|other| works(other) && provider_of(other) != "internal")
            .filter(|other| secure(other) == secure(router))
            .filter(|other| priority_of(router) >= priority_of(other))
            .filter(|other| {
                names(other, "/entryPoints")
                    .iter()
                    .any(|entry| entries.contains(entry))
            })
            .flat_map(|other| hosts(&text(other, "/rule").unwrap_or_default()))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// The routes of the routers that answer, without those a copy of
    /// paapeOS's shadows.
    fn routes(&self, front: &Front, machine: Option<IpAddr>) -> Vec<Route> {
        let copies: Vec<&Value> = self.routers.iter().filter(|r| ours(r)).collect();
        let mut routes: Vec<Route> = self
            .routers
            .iter()
            .filter(|router| works(router) && provider_of(router) != "internal")
            .filter(|router| !copies.iter().any(|copy| shadows(copy, router)))
            .map(|router| {
                let through = self.through(router);
                let has = |kind: &str| through.iter().any(|m| m.get(kind).is_some());
                let sign_in = if has("forwardAuth") || has("basicAuth") || has("digestAuth") {
                    Some(true)
                } else if has("plugin") {
                    // It may ask for sign-in, and its name says nothing.
                    None
                } else {
                    Some(false)
                };
                let allow_list = through
                    .iter()
                    .filter_map(|m| m.get("ipAllowList").or_else(|| m.get("ipWhiteList")))
                    // With a strategy it judges a header, not who connects.
                    .filter(|list| list.get("ipStrategy").is_none_or(Value::is_null))
                    .filter_map(|list| networks(&names(list, "/sourceRange")))
                    .filter(|list| !list.is_empty())
                    .reduce(|first, second| both(first, &second))
                    .unwrap_or_default();
                // What it asks is kept only when Traefik tells the other
                // server of the request it holds itself: with
                // `trustForwardHeader` a browser says which application,
                // and which path, the question is about.
                let asks: Vec<String> = through
                    .iter()
                    .filter_map(|m| m.get("forwardAuth"))
                    .filter(|auth| auth.get("trustForwardHeader") != Some(&Value::Bool(true)))
                    .filter_map(|auth| text(auth, "/address"))
                    .collect();
                Route {
                    source: String::new(),
                    kind: RouteKind::Proxy,
                    name: name_of(router),
                    hosts: hosts(&text(router, "/rule").unwrap_or_default()),
                    service: None,
                    addresses: front.addresses.clone(),
                    backends: service_of(router)
                        .map(|service| self.backends(&service, machine))
                        .unwrap_or_default(),
                    public: None,
                    sign_in,
                    allow_list,
                    client_address: front.sees_clients,
                    asks: if asks.is_empty() {
                        Vec::new()
                    } else {
                        vec![asks]
                    },
                    sign_in_by: None,
                    tls: Some(secure(router)),
                    may_take: self.may_take(router),
                    partial: takes_some(&text(router, "/rule").unwrap_or_default()),
                }
            })
            .collect();
        routes.sort_by(|a, b| a.name.cmp(&b.name));
        routes
    }

    /// The owner's routers a reach of `target` has to stand in front of:
    /// those of its routes, and those paapeOS's own copies shadow.
    ///
    /// Traefik splits a router that listens on several entry points, one
    /// for each. All of those, and routers written that way by hand, have
    /// one rule and one service: they are one door.
    fn originals(&self, target: &Target) -> Result<Vec<&Value>, Refusal> {
        let named: Vec<&Value> = target
            .routes
            .iter()
            .filter_map(|route| Api::find(&self.routers, &route.name))
            .filter(|router| works(router))
            .collect();
        let copies: Vec<&Value> = self.routers.iter().filter(|r| ours(r)).collect();
        for router in named.iter().filter(|router| ours(router)) {
            if !ours_for(router, &target.service) {
                return Err(Refusal::Shared {
                    object: format!("Router {}", name_of(router)),
                });
            }
        }
        Ok(self
            .routers
            .iter()
            .filter(|router| works(router) && !ours(router))
            .filter(|router| {
                named.iter().any(|one| name_of(one) == name_of(router))
                    || copies
                        .iter()
                        .any(|copy| ours_for(copy, &target.service) && shadows(copy, router))
            })
            .collect())
    }

    /// Why no copy of `originals`, for the service `own`, can stand for them.
    fn refusal(&self, own: &str, originals: &[&Value]) -> Option<Refusal> {
        let first = originals.first()?;
        let mut entries: Vec<String> = Vec::new();
        for router in originals {
            let unsupported = || Refusal::ProxyNotSupported {
                route: name_of(router),
            };
            // A router under another one is not a door of its own.
            if !names(router, "/parentRefs").is_empty() || text(router, "/rule").is_none() {
                return Some(unsupported());
            }
            let service = match service_of(router) {
                Some(service) if !service.ends_with("@internal") => service,
                _ => return Some(unsupported()),
            };
            // Two on one entry point: which of them answers is not known.
            let twice = names(router, "/entryPoints").iter().any(|entry| {
                let seen = entries.contains(entry);
                entries.push(entry.clone());
                seen
            });
            if twice
                || service_of(first).as_ref() != Some(&service)
                || text(first, "/rule") != text(router, "/rule")
            {
                return Some(Refusal::Shared {
                    object: format!("Router {}", name_of(router)),
                });
            }
        }
        let service = service_of(first)?;
        let several = self.tree(&service, 0).len() > 1;
        let elsewhere = self
            .routers
            .iter()
            .filter(|router| works(router) && !ours_for(router, own))
            .filter(|router| !originals.iter().any(|one| name_of(one) == name_of(router)))
            .filter_map(service_of)
            .any(|other| self.tree(&other, 0).contains(&service));
        (several || elsewhere).then(|| Refusal::Shared {
            object: format!("Service {service}"),
        })
    }

    /// The file that puts `allowed` in front of `originals`.
    fn file(
        &self,
        service: &str,
        originals: &[&Value],
        allowed: &[Network],
    ) -> ProviderResult<String> {
        let own = format!("{PREFIX}{service}");
        let mut routers = toml::Table::new();
        for router in originals {
            let provider = provider_of(router);
            let entries = names(router, "/entryPoints");
            let mut copy = toml::Table::new();
            for key in ["entryPoints", "rule", "ruleSyntax", "tls", "observability"] {
                if let Some(value) = router.get(key).and_then(to_toml) {
                    copy.insert(key.into(), value);
                }
            }
            if let Some(tls) = copy.get_mut("tls").and_then(toml::Value::as_table_mut) {
                let options = tls.get("options").and_then(toml::Value::as_str);
                if let Some(options) = options.filter(|o| !o.is_empty() && *o != "default") {
                    let options = qualified(options, &provider);
                    tls.insert("options".into(), options.into());
                }
            }
            let priority = priority_of(router).saturating_add(1);
            copy.insert("priority".into(), priority.into());
            copy.insert(
                "service".into(),
                service_of(router).unwrap_or_default().into(),
            );
            // The entry point adds its own to the copy as well.
            let added = self.entry_middlewares(router);
            let rest = names(router, "/middlewares").into_iter();
            let rest = rest
                .map(|name| qualified(&name, &provider))
                .filter(|name| !added.contains(name));
            let middlewares = std::iter::once(own.clone()).chain(rest);
            copy.insert(
                "middlewares".into(),
                toml::Value::Array(middlewares.map(Into::into).collect()),
            );
            let name = if originals.len() == 1 {
                own.clone()
            } else {
                format!("{own}_{}", entries.join("_"))
            };
            routers.insert(name, copy.into());
        }
        let list = |value| toml::Table::from_iter([("sourceRange".to_string(), value)]);
        let ranges = allowed.iter().map(|n| n.to_string().into()).collect();
        let nested = |key: &str, table: toml::Table| {
            toml::Table::from_iter([(key.to_string(), toml::Value::Table(table))])
        };
        let mut http = nested("routers", routers);
        http.extend(nested(
            "middlewares",
            nested(
                &own,
                nested("ipAllowList", list(toml::Value::Array(ranges))),
            ),
        ));
        let body = toml::to_string(&nested("http", http))
            .map_err(|error| ProviderError::Invalid(format!("traefik: {error}")))?;
        Ok(format!(
            "{HEADER}: who may reach {service}. It replaces and removes this file by itself.\n\n{body}"
        ))
    }
}

/// `value` in TOML, which has no null.
fn to_toml(value: &Value) -> Option<toml::Value> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(whole) => whole.into(),
            None => n.as_f64()?.into(),
        },
        Value::String(s) => s.clone().into(),
        Value::Array(items) => toml::Value::Array(items.iter().filter_map(to_toml).collect()),
        Value::Object(map) => toml::Value::Table(
            map.iter()
                .filter_map(|(k, v)| Some((k.clone(), to_toml(v)?)))
                .collect(),
        ),
    })
}

/// The path of `File paapeos-reach-<service>.toml` in `dir`; `None` for any
/// other object.
fn path_of(dir: &Path, object: &str) -> Option<PathBuf> {
    let name = object.strip_prefix("File ")?;
    let service = name.strip_prefix(PREFIX)?.strip_suffix(".toml")?;
    is_id(service).then(|| dir.join(name))
}

/// Whether `text` is an id a service may have, so a plain file name too.
pub(super) fn is_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 100
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn read(path: &Path) -> ProviderResult<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(unwritable("read", &error)),
    }
}

/// Never the path: the message reaches whoever reads the screen.
fn unwritable(what: &str, error: &std::io::Error) -> ProviderError {
    ProviderError::Invalid(format!(
        "traefik: cannot {what} the file in options.dynamic_dir: {}",
        error.kind()
    ))
}

/// Makes `path` hold `to`, or takes it away. What is there is looked at
/// again first: only a file of paapeOS's own is replaced or removed.
fn put(path: &Path, to: Option<&str>) -> ProviderResult<()> {
    let now = read(path)?;
    if now.is_some_and(|text| !text.starts_with(HEADER))
        || to.is_some_and(|text| !text.starts_with(HEADER))
    {
        return Err(ProviderError::Invalid(
            "traefik: that file was not written by paapeOS".into(),
        ));
    }
    let Some(to) = to else {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(unwritable("remove", &error))
            }
            _ => Ok(()),
        };
    };
    // Whole or not at all, and under a name Traefik does not read until
    // then: it takes only .toml, .yaml and .yml.
    let temporary = path.with_extension("tmp");
    let written = std::fs::write(&temporary, to).and_then(|()| std::fs::rename(&temporary, path));
    written.map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        unwritable("write", &error)
    })
}

/// What Traefik says of a file paapeOS wrote or took away.
fn loaded(api: &Api, service: &str, after: Option<&str>) -> ProviderResult<bool> {
    let copies: Vec<&Value> = api
        .routers
        .iter()
        .filter(|router| ours_for(router, service))
        .collect();
    let Some(after) = after else {
        return Ok(copies.is_empty());
    };
    let wanted: toml::Table = toml::from_str(after)
        .map_err(|_| ProviderError::Invalid("traefik: the change is not TOML".into()))?;
    let own = format!("{PREFIX}{service}");
    let http = wanted.get("http");
    let ranges = |value: Option<&toml::Value>| -> Vec<String> {
        value
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    let list = http
        .and_then(|h| h.get("middlewares")?.get(&own)?.get("ipAllowList"))
        .and_then(|l| l.get("sourceRange"));
    let listed = Api::find(&api.middlewares, &format!("{own}@file"))
        .map(|m| names(m, "/ipAllowList/sourceRange"));
    if listed != Some(ranges(list)) {
        return Ok(false);
    }
    let routers = http
        .and_then(|h| h.get("routers")?.as_table())
        .into_iter()
        .flatten();
    for (name, wanted) in routers {
        let Some(copy) = Api::find(&api.routers, &format!("{name}@file")) else {
            return Ok(false);
        };
        let same = ["rule", "service", "priority"]
            .iter()
            .all(|key| copy.get(key).and_then(to_toml).as_ref() == wanted.get(key));
        if !same {
            return Ok(false);
        }
        if !works(copy) {
            return Err(ProviderError::Invalid(format!(
                "traefik: it refused the router {name}: {}",
                names(copy, "/error").join("; ")
            )));
        }
    }
    Ok(true)
}

/// A Traefik outside a cluster.
pub struct Traefik {
    http: Client,
    base_url: String,
    login: Login,
    front: Front,
    /// The directory its file provider watches, when a reach is applied.
    dynamic_dir: Option<PathBuf>,
    /// How long it is given to load a file.
    patience: Duration,
}

impl Traefik {
    /// Over the API at `base_url`. Without addresses in `front`, the
    /// proxy's is the API's, when its URL has an IP that is not this
    /// machine's own `127.0.0.1`.
    #[must_use]
    pub fn new(http: Client, base_url: &str, login: Login, mut front: Front) -> Traefik {
        if front.addresses.is_empty() {
            front.addresses.extend(machine(base_url).map(written));
        }
        Traefik {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            login,
            front,
            dynamic_dir: None,
            patience: Duration::ZERO,
        }
    }

    /// Applies a reach through the files of `dir`, waiting at most
    /// `patience` for Traefik to load one.
    #[must_use]
    pub fn applying(mut self, dir: PathBuf, patience: Duration) -> Traefik {
        self.dynamic_dir = Some(dir);
        self.patience = patience;
        self
    }

    async fn list(&self, path: &str) -> ProviderResult<Vec<Value>> {
        let mut all = Vec::new();
        let mut page = 1_usize;
        for _ in 0..MAX_PAGES {
            let request = self
                .http
                .get(format!("{}/api/{path}", self.base_url))
                .query(&[("page", page), ("per_page", 100)]);
            let request = self.login.sign(request).await?;
            let (headers, body) = json_with_headers(request, "traefik").await?;
            all.extend(expect(Some(&body), "traefik", path)?.iter().cloned());
            // The last page names the first one again.
            let next = headers
                .get("x-next-page")
                .and_then(|value| value.to_str().ok()?.parse::<usize>().ok())
                .unwrap_or(1);
            if next <= page {
                return Ok(all);
            }
            page = next;
        }
        // A list cut short would hide what publishes a service.
        Err(ProviderError::Invalid(format!(
            "traefik: more than {MAX_PAGES} pages of {path}"
        )))
    }

    async fn api(&self) -> ProviderResult<Api> {
        let (routers, services, middlewares, entry_points) = tokio::try_join!(
            self.list("http/routers"),
            self.list("http/services"),
            self.list("http/middlewares"),
            self.list("entrypoints"),
        )?;
        Ok(Api {
            routers,
            services,
            middlewares,
            entry_points,
        })
    }

    /// Reads or writes in the directory, away from the async threads.
    async fn on_disk<T: Send + 'static>(
        &self,
        object: &str,
        work: impl FnOnce(&Path) -> ProviderResult<T> + Send + 'static,
    ) -> ProviderResult<T> {
        let Some(dir) = &self.dynamic_dir else {
            return Err(ProviderError::Unsupported(
                "traefik: options.dynamic_dir is not set".into(),
            ));
        };
        let path = path_of(dir, object)
            .ok_or_else(|| ProviderError::Invalid(format!("not an object: {object}")))?;
        tokio::task::spawn_blocking(move || work(&path))
            .await
            .map_err(|error| ProviderError::Invalid(format!("traefik: {error}")))?
    }

    /// Waits until Traefik says it loaded `change`.
    async fn confirm(&self, change: &Change, start: Instant) -> ProviderResult<()> {
        let service = change
            .object
            .strip_prefix("File ")
            .and_then(|name| name.strip_prefix(PREFIX)?.strip_suffix(".toml"))
            .unwrap_or_default();
        loop {
            // The middlewares first: a router read after them is not older.
            let middlewares = self.list("http/middlewares").await?;
            let api = Api {
                routers: self.list("http/routers").await?,
                middlewares,
                ..Api::default()
            };
            if loaded(&api, service, change.after.as_deref())? {
                return Ok(());
            }
            if start.elapsed() + POLL >= self.patience {
                return Err(ProviderError::Timeout(
                    "traefik: it did not load the file; is options.dynamic_dir the directory its file provider watches?"
                        .into(),
                ));
            }
            tokio::time::sleep(POLL).await;
        }
    }
}

#[async_trait]
impl PublishedRoutes for Traefik {
    async fn published(&self) -> ProviderResult<Published> {
        Ok(Published {
            routes: self
                .api()
                .await?
                .routes(&self.front, machine(&self.base_url)),
            ..Published::default()
        })
    }
}

#[async_trait]
impl ReachEnforcer for Traefik {
    async fn plan(&self, target: &Target) -> ProviderResult<Plan> {
        let mut plan = Plan {
            service: target.service.clone(),
            reach: target.reach,
            changes: Vec::new(),
            refusal: None,
            cut_off: Vec::new(),
            until_reload: false,
        };
        let narrows = target.reach != Reach::Internet;
        if narrows && target.house.networks.is_empty() {
            plan.refusal = Some(Refusal::NoHouseNetworks);
            return Ok(plan);
        }
        if target.reach == Reach::Vpn && target.vpn.is_empty() {
            plan.refusal = Some(Refusal::NoVpnNetworks);
            return Ok(plan);
        }
        if narrows {
            plan.refusal = allow_list_refusal(&target.routes);
            if plan.refusal.is_some() {
                return Ok(plan);
            }
        }
        let object = format!("File {PREFIX}{}.toml", target.service);
        let before = self.on_disk(&object, read).await?;
        if before
            .as_ref()
            .is_some_and(|text| !text.starts_with(HEADER))
        {
            plan.refusal = Some(Refusal::NotOurs { object });
            return Ok(plan);
        }
        let allowed = target.allowed();
        // Everyone let in is what the owner's own router does.
        let after = if narrows {
            let api = self.api().await?;
            let originals = match api.originals(target) {
                Ok(originals) if originals.is_empty() => Err(Refusal::NotFound),
                Ok(originals) => api
                    .refusal(&target.service, &originals)
                    .map_or(Ok(originals), Err),
                Err(refusal) => Err(refusal),
            };
            match originals {
                Ok(originals) => Some(api.file(&target.service, &originals, &allowed)?),
                Err(refusal) => {
                    plan.refusal = Some(refusal);
                    return Ok(plan);
                }
            }
        } else {
            None
        };
        if before != after {
            plan.changes.push(Change {
                object,
                before,
                after,
            });
        }
        if narrows {
            let list: Vec<String> = allowed.iter().map(ToString::to_string).collect();
            plan.cut_off
                .push(format!("addresses outside {}", list.join(",")));
        }
        Ok(plan)
    }

    async fn apply(&self, plan: &Plan) -> ProviderResult<()> {
        if plan.refusal.is_some() {
            return Err(ProviderError::Invalid("the plan was refused".into()));
        }
        let start = Instant::now();
        for change in &plan.changes {
            let after = change.after.clone();
            self.on_disk(&change.object, move |path| put(path, after.as_deref()))
                .await?;
            self.confirm(change, start).await?;
        }
        Ok(())
    }

    /// Does not wait for Traefik: it may be what stopped answering, and the
    /// file is what holds the change.
    async fn undo(&self, plan: &Plan) -> ProviderResult<()> {
        let mut first: Option<ProviderError> = None;
        for change in plan.changes.iter().rev() {
            let before = change.before.clone();
            let put_back = self
                .on_disk(&change.object, move |path| put(path, before.as_deref()))
                .await;
            if let Err(error) = put_back {
                first.get_or_insert(error);
            }
        }
        first.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests;
