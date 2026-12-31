//! What a Caddy publishes, and applying a reach through its admin API
//! (ADR 33 and 55).
//!
//! Reading: the running configuration, `GET /config/`. Each site (the
//! innermost route that names hosts, or a route of a server that names
//! none) is a route, with where it sends and what stands in front.
//!
//! Writing: one handler, `paapeos-reach-<service>`, put first in the site
//! that leads to the service, which answers 403 to whoever is outside the
//! list. Nothing else of the configuration is changed, and taking the
//! handler away gives it back as it was. The change is made to the running
//! configuration only: a reload from a Caddyfile drops it.

use super::traefik::{both, is_id, machine, networks, written, Front, Login};
use crate::http::{describe, json_with_headers, status_error, text};
use paapeos_core::async_trait;
use paapeos_core::exposure::enforce::{
    allow_list_refusal, Change, Plan, ReachEnforcer, Refusal, Target,
};
use paapeos_core::exposure::reach::{Published, PublishedRoutes, Reach, Route, RouteKind};
use paapeos_core::exposure::Network;
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{Client, Method};
use serde_json::{json, Value};
use std::net::IpAddr;

/// What the `@id` of paapeOS's handlers starts with.
const PREFIX: &str = "paapeos-reach-";
/// Where the servers are in the configuration.
const SERVERS: &str = "/apps/http/servers";
/// How deep routes inside routes are followed.
const MAX_DEPTH: usize = 16;
/// How often an undo reads the configuration again when it changed under it.
const UNDO_TRIES: usize = 3;

/// What a request went through on its way to a handler.
#[derive(Debug, Clone)]
struct Passed {
    /// Whether it had to sign in; `None` when it may have had to.
    sign_in: Option<bool>,
    /// The addresses of the forward authentications it went through, each
    /// one surely.
    asks: Vec<String>,
    /// The networks let in; `None` for everyone.
    allowed: Option<Vec<Network>>,
    /// Whether only some requests came this way, by their path or something
    /// else that they say.
    some: bool,
}

impl Passed {
    fn nothing() -> Passed {
        Passed {
            sign_in: Some(false),
            asks: Vec::new(),
            allowed: None,
            some: false,
        }
    }

    fn narrow(&mut self, list: Vec<Network>) {
        self.allowed = Some(match self.allowed.take() {
            Some(first) => both(first, &list),
            None => list,
        });
    }

    fn perhaps_signed_in(&mut self) {
        if self.sign_in == Some(false) {
            self.sign_in = None;
        }
    }
}

/// Something a site answers with that is not a fixed reply.
#[derive(Debug, Clone)]
struct Content {
    /// The upstreams of a `reverse_proxy`; null for files and for what a
    /// plugin answers.
    upstreams: Value,
    passed: Passed,
}

/// One site of the configuration.
#[derive(Debug, Clone)]
struct Site {
    name: String,
    server: String,
    /// Its route in the configuration, as a JSON pointer.
    path: String,
    hosts: Vec<String>,
    contents: Vec<Content>,
    /// Whether it has a handler this adapter does not know.
    unknown: bool,
    /// Whether it answers over TLS, when the server's listeners say.
    tls: Option<bool>,
    /// How many sites its server had when it first answered: a later one is
    /// only asked after it.
    before: Option<usize>,
    /// Of one without a host, the hosts of the sites after it.
    may_take: Vec<String>,
}

impl Site {
    /// Where it sends, as Caddy writes it.
    fn dials(&self) -> Vec<String> {
        self.contents
            .iter()
            .filter_map(|content| content.upstreams.get("upstreams")?.as_array())
            .flatten()
            .filter_map(|upstream| text(upstream, "/dial"))
            .collect()
    }

    /// Whether it may answer for `host` before a later site does.
    fn takes(&self, host: &str) -> bool {
        self.hosts.is_empty()
            || self.hosts.iter().any(|own| {
                let (own, host): (Vec<&str>, Vec<&str>) =
                    (own.split('.').collect(), host.split('.').collect());
                own.len() == host.len() && own.iter().zip(&host).all(|(a, b)| *a == "*" || a == b)
            })
    }

    fn route(&self, front: &Front, machine: Option<IpAddr>) -> Route {
        let signs: Vec<Option<bool>> = self.contents.iter().map(|c| c.passed.sign_in).collect();
        // One way in without a sign-in is a way in.
        let sign_in = if signs.contains(&Some(false)) {
            Some(false)
        } else if signs.contains(&None) {
            None
        } else {
            Some(true)
        };
        let lists: Option<Vec<Vec<Network>>> = self
            .contents
            .iter()
            .map(|content| content.passed.allowed.clone())
            .collect();
        let mut allow_list: Vec<Network> = Vec::new();
        for network in lists.into_iter().flatten().flatten() {
            if !allow_list.contains(&network) {
                allow_list.push(network);
            }
        }
        let mut backends: Vec<String> = self
            .dials()
            .iter()
            .filter_map(|dial| backend(dial, machine))
            .collect();
        backends.sort();
        backends.dedup();
        Route {
            source: String::new(),
            kind: RouteKind::Proxy,
            name: self.name.clone(),
            hosts: self.hosts.clone(),
            service: None,
            addresses: front.addresses.clone(),
            backends,
            public: None,
            sign_in,
            allow_list,
            client_address: front.sees_clients,
            asks: self
                .contents
                .iter()
                .map(|c| c.passed.asks.clone())
                .collect(),
            sign_in_by: None,
            tls: self.tls,
            may_take: self.may_take.clone(),
            partial: self.contents.iter().all(|content| content.passed.some),
        }
    }
}

/// `dial` as `host:port`; `None` for a socket, a range of ports or a
/// placeholder. The proxy's own machine is written with its address, when
/// it is known.
pub(super) fn backend(dial: &str, machine: Option<IpAddr>) -> Option<String> {
    let address = match dial.split_once('/') {
        Some((network, rest)) if network.starts_with("tcp") => rest,
        Some(_) => return None,
        None => dial,
    };
    let (host, port) = address.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    if host.contains('{') {
        return None;
    }
    let bare = host.trim_matches(['[', ']']);
    let own = bare.is_empty()
        || bare.eq_ignore_ascii_case("localhost")
        || bare
            .parse::<IpAddr>()
            .is_ok_and(|a| a.is_loopback() || a.is_unspecified());
    let host = match (machine, bare.parse::<IpAddr>()) {
        (Some(address), _) if own => written(address),
        (None, _) if own => "localhost".into(),
        (_, Ok(address)) => written(address),
        _ => bare.to_ascii_lowercase(),
    };
    Some(format!("{host}:{port}"))
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn kind(handler: &Value) -> &str {
    handler
        .get("handler")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// The hosts a route is for, in the order they are written.
fn hosts(route: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let named = list(route, "match")
        .iter()
        .flat_map(|set| list(set, "host"));
    for host in named.filter_map(Value::as_str) {
        let host = host.to_ascii_lowercase();
        if !out.contains(&host) {
            out.push(host);
        }
    }
    out
}

/// Whether `route` takes only some of the requests for its hosts: every set of
/// its matchers asks more than for whom and from where.
fn takes_some(route: &Value) -> bool {
    let sets = list(route, "match");
    let of_all = ["host", "remote_ip", "client_ip", "protocol", "not"];
    let every = |path: &Value| matches!(path.as_str(), Some("*" | "/*"));
    let narrows = |set: &Value| {
        let keys = set.as_object().into_iter().flatten();
        let mut asked = keys.filter(|(key, _)| !of_all.contains(&key.as_str()));
        asked.any(|(key, _)| key != "path" || !list(set, "path").iter().any(every))
    };
    !sets.is_empty() && sets.iter().all(narrows)
}

/// The one matcher set of a route, when it has just one.
fn only_set(route: &Value) -> Option<&Value> {
    match list(route, "match") {
        [set] => Some(set),
        _ => None,
    }
}

/// The networks of the address matcher of `set`. `client_ip` believes a
/// header when the server has `trusted_proxies`: it is not counted then.
fn addresses(set: &Value, trusts: bool) -> Option<Vec<Network>> {
    let matcher = set
        .get("remote_ip")
        .or_else(|| set.get("client_ip").filter(|_| !trusts))?;
    let ranges: Option<Vec<String>> = list(matcher, "ranges")
        .iter()
        .map(|range| range.as_str().map(str::to_string))
        .collect();
    networks(&ranges?).filter(|list| !list.is_empty())
}

/// Whether the first thing `handlers` do is to refuse.
fn refuses(handlers: &[Value], depth: usize) -> bool {
    let Some(first) = handlers.first() else {
        return false;
    };
    // A number, or the same in a string.
    let status = first.get("status_code").map(|code| {
        code.as_u64()
            .or_else(|| code.as_str()?.parse().ok())
            .unwrap_or_default()
    });
    let refusal = status.is_some_and(|code| (400..600).contains(&code));
    match kind(first) {
        "static_response" => refusal || first.get("abort").and_then(Value::as_bool) == Some(true),
        "error" => refusal || status.is_none(),
        "subroute" if depth < MAX_DEPTH => match list(first, "routes") {
            [route] => list(route, "match").is_empty() && refuses(list(route, "handle"), depth + 1),
            _ => false,
        },
        _ => false,
    }
}

/// The networks a route lets past, when all it does is to refuse whoever
/// is outside them.
fn denial(route: &Value, trusts: bool) -> Option<Vec<Network>> {
    let set = only_set(route)?.as_object().filter(|set| set.len() == 1)?;
    let [outside] = set.get("not")?.as_array()?.as_slice() else {
        return None;
    };
    // With another matcher beside the addresses, some outsiders get in.
    outside.as_object().filter(|set| set.len() == 1)?;
    let networks = addresses(outside, trusts)?;
    refuses(list(route, "handle"), 0).then_some(networks)
}

/// The networks a handler paapeOS writes lets in; `None` for any other.
fn guarded(handler: &Value) -> Option<Vec<Network>> {
    match list(handler, "routes") {
        [route] if kind(handler) == "subroute" => denial(route, true),
        _ => None,
    }
}

/// The handler that lets only `allowed` in.
fn guard(id: &str, allowed: &[Network]) -> Value {
    let ranges: Vec<String> = allowed.iter().map(ToString::to_string).collect();
    json!({
        "@id": id,
        "handler": "subroute",
        "routes": [{
            "match": [{ "not": [{ "remote_ip": { "ranges": ranges } }] }],
            "handle": [{ "handler": "static_response", "status_code": 403 }],
        }],
    })
}

/// Whether a `reverse_proxy` is what `forward_auth` writes: it asks another
/// service first, goes on when that answers 2xx, and otherwise gives the
/// client its answer.
fn asks_first(proxy: &Value) -> bool {
    let [good] = list(proxy, "handle_response") else {
        return false;
    };
    text(proxy, "/rewrite/method").as_deref() == Some("GET")
        && good.pointer("/match/status_code") == Some(&json!([2]))
        && list(good, "routes")
            .iter()
            .flat_map(|route| list(route, "handle"))
            .all(|handler| matches!(kind(handler), "vars" | "headers"))
}

/// The address a `reverse_proxy` of `forward_auth` asks, when Caddy tells
/// the other server of the request it holds itself: one upstream, and the
/// method, path, host and scheme as Caddy has them, never as the browser
/// wrote them.
fn asked_address(proxy: &Value) -> Option<String> {
    let [upstream] = list(proxy, "upstreams") else {
        return None;
    };
    if proxy.get("dynamic_upstreams").is_some() {
        return None;
    }
    let set = proxy.pointer("/headers/request/set")?;
    let writes = |header: &str, own: &[&str]| match set.get(header) {
        Some(value) => own.iter().any(|one| *value == json!([one])),
        // Caddy writes these two by itself; the method and the path it
        // passes on as the browser sent them.
        None => matches!(header, "X-Forwarded-Host" | "X-Forwarded-Proto"),
    };
    let told = writes("X-Forwarded-Method", &["{http.request.method}"])
        && writes("X-Forwarded-Uri", &["{http.request.uri}"])
        && writes(
            "X-Forwarded-Host",
            &["{http.request.host}", "{http.request.hostport}"],
        )
        && writes("X-Forwarded-Proto", &["{http.request.scheme}"]);
    if !told {
        return None;
    }
    let dial = text(upstream, "/dial")?;
    let tls = proxy
        .pointer("/transport/tls")
        .is_some_and(|v| !v.is_null());
    let scheme = if tls { "https" } else { "http" };
    let path = text(proxy, "/rewrite/uri")?;
    Some(format!("{scheme}://{dial}{path}"))
}

/// Whether a server answers over TLS: it says how, or listens on the port
/// of `https`; `false` on the port of `http`.
fn server_tls(server: &Value) -> Option<bool> {
    let port = |wanted: &str| {
        let listen = list(server, "listen");
        !listen.is_empty()
            && listen
                .iter()
                .filter_map(Value::as_str)
                .all(|address| address.rsplit_once(':').is_some_and(|(_, p)| p == wanted))
    };
    if server.get("tls_connection_policies").is_some() || port("443") {
        Some(true)
    } else if port("80") {
        Some(false)
    } else {
        None
    }
}

/// Reads the routes of one server.
struct Walk<'a> {
    server: &'a str,
    config: &'a Value,
    /// Whether the server has `trusted_proxies`.
    trusts: bool,
    sites: Vec<Site>,
}

impl Walk<'_> {
    /// Follows a list of routes, and says what a request that is not
    /// answered in it went through.
    fn routes(
        &mut self,
        routes: &[Value],
        path: &str,
        mut state: Passed,
        site: Option<usize>,
        depth: usize,
    ) -> Passed {
        let mut groups: Vec<&str> = Vec::new();
        // The groups of the routes that ask some requests to sign in.
        let mut asked: Vec<Option<&str>> = Vec::new();
        for (index, route) in routes.iter().enumerate() {
            let group = route
                .get("group")
                .and_then(Value::as_str)
                .filter(|g| !g.is_empty());
            // Of a group, only the first route that matches is followed.
            let skipped = group.is_some_and(|g| groups.contains(&g));
            groups.extend(group);
            if let Some(networks) = denial(route, self.trusts).filter(|_| !skipped) {
                state.narrow(networks);
                continue;
            }
            let path = format!("{path}/{index}");
            let own = hosts(route);
            let site = match site {
                Some(site) if own.is_empty() => site,
                _ => {
                    self.sites.push(Site {
                        name: String::new(),
                        server: self.server.to_string(),
                        path: path.clone(),
                        hosts: own,
                        contents: Vec::new(),
                        unknown: false,
                        tls: server_tls(self.config),
                        before: None,
                        may_take: Vec::new(),
                    });
                    self.sites.len() - 1
                }
            };
            let mut inside = state.clone();
            // What another route of its group asked, this one's did not go
            // through.
            if asked.iter().any(|other| other.is_none() || *other != group) {
                inside.perhaps_signed_in();
            }
            if let Some(networks) = only_set(route).and_then(|set| addresses(set, self.trusts)) {
                inside.narrow(networks);
            }
            inside.some |= takes_some(route);
            let handlers = list(route, "handle");
            let after = self.handlers(handlers, &format!("{path}/handle"), inside, site, depth);
            let terminal = route.get("terminal").and_then(Value::as_bool) == Some(true);
            if list(route, "match").is_empty() && group.is_none() {
                state = after;
                if terminal {
                    break;
                }
            } else if !terminal && after.sign_in != Some(false) {
                asked.push(group);
            }
        }
        if !asked.is_empty() {
            state.perhaps_signed_in();
        }
        state
    }

    fn handlers(
        &mut self,
        handlers: &[Value],
        path: &str,
        mut state: Passed,
        site: usize,
        depth: usize,
    ) -> Passed {
        if depth >= MAX_DEPTH {
            self.sites[site].unknown = true;
            state.perhaps_signed_in();
            return state;
        }
        for (index, handler) in handlers.iter().enumerate() {
            match kind(handler) {
                "subroute" => {
                    let inner = format!("{path}/{index}/routes");
                    let routes = list(handler, "routes");
                    state = self.routes(routes, &inner, state, Some(site), depth + 1);
                }
                "invoke" => {
                    let name = text(handler, "/name").unwrap_or_default();
                    let config = self.config;
                    let named = config.get("named_routes").and_then(|all| all.get(&name));
                    let handlers = named.map_or(&[][..], |route| list(route, "handle"));
                    let inner = format!("{path}/{index}/invoke");
                    state = self.handlers(handlers, &inner, state, site, depth + 1);
                }
                "authentication" => state.sign_in = Some(true),
                "reverse_proxy" if asks_first(handler) => {
                    state.sign_in = Some(true);
                    state.asks.extend(asked_address(handler));
                }
                "reverse_proxy" => {
                    self.answers(site);
                    self.sites[site].contents.push(Content {
                        upstreams: json!({
                            "upstreams": handler.get("upstreams"),
                            "dynamic": handler.get("dynamic_upstreams"),
                        }),
                        passed: state.clone(),
                    });
                    if list(handler, "handle_response").is_empty() {
                        return state;
                    }
                    // Some answers go on to the next handler.
                    state.perhaps_signed_in();
                }
                "file_server" => {
                    self.answers(site);
                    self.sites[site].contents.push(Content {
                        upstreams: Value::Null,
                        passed: state.clone(),
                    });
                    if handler.get("pass_thru").and_then(Value::as_bool) != Some(true) {
                        return state;
                    }
                }
                "static_response" | "error" => return state,
                "copy_response"
                | "copy_response_headers"
                | "encode"
                | "headers"
                | "intercept"
                | "log_append"
                | "map"
                | "push"
                | "request_body"
                | "rewrite"
                | "templates"
                | "tracing"
                | "vars" => {}
                _ => {
                    self.answers(site);
                    self.sites[site].unknown = true;
                    state.perhaps_signed_in();
                }
            }
        }
        state
    }

    /// `site` may answer from here on.
    fn answers(&mut self, site: usize) {
        let now = self.sites.len();
        self.sites[site].before.get_or_insert(now);
    }
}

/// The sites of a configuration that answer with something.
fn sites(config: &Value) -> Vec<Site> {
    let servers = config.pointer(SERVERS).and_then(Value::as_object);
    let mut out: Vec<Site> = Vec::new();
    for (server, own) in servers.into_iter().flatten() {
        let mut walk = Walk {
            server,
            config: own,
            trusts: own.get("trusted_proxies").is_some_and(|v| !v.is_null()),
            sites: Vec::new(),
        };
        let path = format!("{SERVERS}/{server}/routes");
        walk.routes(list(own, "routes"), &path, Passed::nothing(), None, 0);
        for at in 0..walk.sites.len() {
            let Some(before) = walk.sites[at]
                .before
                .filter(|_| walk.sites[at].hosts.is_empty())
            else {
                continue;
            };
            let after = walk.sites[before..].iter().flat_map(|site| &site.hosts);
            let mut after: Vec<String> = after.cloned().collect();
            after.sort();
            after.dedup();
            walk.sites[at].may_take = after;
        }
        let listen = list(own, "listen").first().and_then(Value::as_str);
        for mut site in walk.sites {
            if site.contents.is_empty() {
                if !site.unknown {
                    continue;
                }
                let mut passed = Passed::nothing();
                passed.perhaps_signed_in();
                site.contents.push(Content {
                    upstreams: Value::Null,
                    passed,
                });
            }
            let first = site.hosts.first().map(String::as_str);
            let name = format!("{server}/{}", first.or(listen).unwrap_or("*"));
            let same = out
                .iter()
                .filter(|other| other.name == name || other.name.starts_with(&format!("{name} #")))
                .count();
            site.name = if same == 0 {
                name
            } else {
                format!("{name} #{}", same + 1)
            };
            out.push(site);
        }
    }
    out
}

/// The object whose `@id` is `id`, and where it is.
fn find<'a>(value: &'a Value, id: &str, path: &str) -> Option<(String, &'a Value)> {
    match value {
        Value::Object(map) => {
            if map.get("@id").and_then(Value::as_str) == Some(id) {
                return Some((path.to_string(), value));
            }
            map.iter()
                .find_map(|(key, inner)| find(inner, id, &format!("{path}/{key}")))
        }
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(index, inner)| find(inner, id, &format!("{path}/{index}"))),
        _ => None,
    }
}

/// Whether `path` is one paapeOS may put in a URL: a route of a server, of
/// plain names and numbers.
fn is_route(path: &str) -> bool {
    path.strip_prefix(SERVERS)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|rest| {
            rest.split('/').all(|part| {
                !part.is_empty()
                    && part.chars().any(|c| c != '.')
                    && part
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            })
        })
}

/// What a change is made to, as its text names it.
#[derive(Debug, PartialEq, Eq)]
struct Place {
    /// The `@id` of paapeOS's handler.
    id: String,
    /// The route it is the first handler of.
    route: String,
    /// The hosts that route is for.
    hosts: Vec<String>,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hosts = self.hosts.join(", ");
        write!(f, "Handler {} at {} ({hosts})", self.id, self.route)
    }
}

impl Place {
    fn parse(object: &str) -> Option<Place> {
        let (id, rest) = object.strip_prefix("Handler ")?.split_once(" at ")?;
        let (route, hosts) = rest.strip_suffix(')')?.split_once(" (")?;
        let place = Place {
            id: id.to_string(),
            route: route.to_string(),
            hosts: hosts
                .split(", ")
                .filter(|host| !host.is_empty())
                .map(str::to_string)
                .collect(),
        };
        (is_id(id.strip_prefix(PREFIX)?) && is_route(route)).then_some(place)
    }

    /// Whether the route is still there, for the same hosts.
    fn stands(&self, config: &Value) -> bool {
        config
            .pointer(&self.route)
            .is_some_and(|route| route.get("handle").is_some() && hosts(route) == self.hosts)
    }
}

/// Why no handler can stand in front of `site` for one service alone.
fn refusal(all: &[Site], site: &Site) -> Option<Refusal> {
    let shared = |name: &str| {
        Some(Refusal::Shared {
            object: format!("Route {name}"),
        })
    };
    if !is_route(&site.path) || site.server.contains('/') || site.path.contains("/invoke") {
        return Some(Refusal::ProxyNotSupported {
            route: site.name.clone(),
        });
    }
    let dials = site.dials();
    let mut proxied: Vec<&Value> = Vec::new();
    for content in site.contents.iter().filter(|c| !c.upstreams.is_null()) {
        if !proxied.contains(&&content.upstreams) {
            proxied.push(&content.upstreams);
        }
    }
    // A name with `*`, or a destination made from the request, is as many
    // services as there are names.
    if proxied.len() > 1
        || site.hosts.iter().any(|host| host.contains(['*', '{']))
        || dials.iter().any(|dial| dial.contains('{'))
    {
        return shared(&site.name);
    }
    let at = all.iter().position(|other| other.path == site.path);
    for (index, other) in all.iter().enumerate() {
        if other.path == site.path {
            continue;
        }
        if other.dials().iter().any(|dial| dials.contains(dial)) {
            return shared(&other.name);
        }
        // A name inside this site with something of its own: the handler
        // would stand in front of that too.
        if other.path.starts_with(&format!("{}/", site.path)) {
            return shared(&other.name);
        }
        // One that comes first may answer in its place.
        let first = other.server == site.server
            && at.is_some_and(|at| index < at)
            && !site.path.starts_with(&format!("{}/", other.path));
        if first && site.hosts.iter().any(|host| other.takes(host)) {
            return shared(&other.name);
        }
    }
    None
}

fn pretty(value: &Value) -> ProviderResult<String> {
    serde_json::to_string_pretty(value)
        .map_err(|error| ProviderError::Invalid(format!("caddy: {error}")))
}

fn parsed(text: Option<&String>) -> ProviderResult<Option<Value>> {
    text.map(|text| serde_json::from_str(text))
        .transpose()
        .map_err(|_| ProviderError::Invalid("caddy: the change is not JSON".into()))
}

fn changed() -> ProviderError {
    ProviderError::Invalid(
        "caddy: its configuration changed in the meantime, so nothing was written; look at the change again"
            .into(),
    )
}

/// Why a write did not happen.
enum Unwritten {
    /// The configuration changed after it was read.
    Stale,
    Other(ProviderError),
}

impl From<ProviderError> for Unwritten {
    fn from(error: ProviderError) -> Unwritten {
        Unwritten::Other(error)
    }
}

/// A Caddy, through its admin API.
pub struct Caddy {
    http: Client,
    base_url: String,
    login: Login,
    front: Front,
    machine: Option<IpAddr>,
}

impl Caddy {
    /// Over the admin API at `base_url`. Without addresses in `front`, the
    /// proxy's is the API's, when its URL has an IP that is not this
    /// machine's own `127.0.0.1`.
    #[must_use]
    pub fn new(http: Client, base_url: &str, login: Login, mut front: Front) -> Caddy {
        // The API is often on this machine's own address: then where the
        // proxy answers says which machine it is.
        let machine = machine(base_url).or_else(|| {
            let first = front.addresses.first()?;
            let bare = first.trim_matches(['[', ']']).parse::<IpAddr>().ok();
            bare.or_else(|| Some(first.parse::<std::net::SocketAddr>().ok()?.ip()))
        });
        if front.addresses.is_empty() {
            front.addresses.extend(machine.map(written));
        }
        Caddy {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            login,
            front,
            machine,
        }
    }

    async fn request(&self, method: Method, path: &str) -> ProviderResult<reqwest::RequestBuilder> {
        let request = self
            .http
            .request(method, format!("{}{path}", self.base_url))
            // Every change replaces the admin API's listener too: a
            // connection kept from before it would be closed under us.
            .header(reqwest::header::CONNECTION, "close");
        self.login.sign(request).await
    }

    /// The running configuration, and its `Etag`.
    async fn config(&self) -> ProviderResult<(Value, Option<String>)> {
        let request = self.request(Method::GET, "/config/").await?;
        let (headers, config) = json_with_headers(request, "caddy").await?;
        let ours = match &config {
            // A Caddy that was given none yet.
            Value::Null => true,
            Value::Object(map) => map
                .keys()
                .all(|key| ["@id", "admin", "apps", "logging", "storage"].contains(&key.as_str())),
            _ => false,
        };
        if !ours {
            return Err(ProviderError::Invalid(
                "caddy: unexpected response, no configuration".into(),
            ));
        }
        let etag = headers
            .get(reqwest::header::ETAG)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        Ok((config, etag))
    }

    /// Writes only if the configuration is still the one `etag` names.
    async fn write(
        &self,
        method: Method,
        path: &str,
        etag: &str,
        body: Option<&Value>,
    ) -> Result<(), Unwritten> {
        let request = self.request(method, path).await?;
        let mut request = request.header(reqwest::header::IF_MATCH, etag);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.map_err(|error| {
            let message = format!("caddy: {}", describe(&error));
            if error.is_timeout() {
                ProviderError::Timeout(message)
            } else {
                ProviderError::Unreachable(message)
            }
        })?;
        match response.status() {
            status if status.is_success() => Ok(()),
            reqwest::StatusCode::PRECONDITION_FAILED => Err(Unwritten::Stale),
            status => Err(status_error("caddy", status.as_u16()).into()),
        }
    }

    /// Makes the handler of `place` be `to`, or takes it away. With
    /// `expected`, only when it is that now and its route is as it was.
    async fn put(
        &self,
        place: &Place,
        expected: Option<Option<&Value>>,
        to: Option<&Value>,
    ) -> Result<(), Unwritten> {
        let (config, etag) = self.config().await?;
        let etag = etag.ok_or_else(no_etag)?;
        let now = find(&config, &place.id, "").map(|(_, value)| value);
        if now
            .into_iter()
            .chain(to)
            .any(|value| guarded(value).is_none())
        {
            return Err(ProviderError::Invalid(
                "caddy: that handler was not written by paapeOS".into(),
            )
            .into());
        }
        if expected.is_some_and(|expected| expected != now || !place.stands(&config)) {
            return Err(changed().into());
        }
        let by_id = format!("/id/{}", place.id);
        match (now, to) {
            (None, None) => Ok(()),
            (Some(now), Some(to)) if now == to => Ok(()),
            (Some(_), None) => self.write(Method::DELETE, &by_id, &etag, None).await,
            (Some(_), Some(to)) => self.write(Method::PATCH, &by_id, &etag, Some(to)).await,
            (None, Some(to)) => {
                if !place.stands(&config) {
                    return Err(changed().into());
                }
                let first = format!("/config{}/handle/0", place.route);
                self.write(Method::PUT, &first, &etag, Some(to)).await
            }
        }
    }

    async fn undo_one(&self, change: &Change) -> ProviderResult<()> {
        let place = place_of(change)?;
        let before = parsed(change.before.as_ref())?;
        for _ in 0..UNDO_TRIES {
            match self.put(&place, None, before.as_ref()).await {
                Ok(()) => return Ok(()),
                Err(Unwritten::Stale) => {}
                Err(Unwritten::Other(error)) => return Err(error),
            }
        }
        Err(changed())
    }
}

fn place_of(change: &Change) -> ProviderResult<Place> {
    Place::parse(&change.object)
        .ok_or_else(|| ProviderError::Invalid(format!("not an object: {}", change.object)))
}

fn no_etag() -> ProviderError {
    ProviderError::Unsupported(
        "caddy: its answer has no Etag, which applying a reach needs: Caddy 2.8 or later has it"
            .into(),
    )
}

/// The changes that make `allowed` the list of `target`'s service, or take
/// paapeOS's own away when it is `None`.
fn changes(
    config: &Value,
    target: &Target,
    allowed: Option<&[Network]>,
) -> ProviderResult<Result<Vec<Change>, Refusal>> {
    let id = format!("{PREFIX}{}", target.service);
    let now = find(config, &id, "");
    let mut old: Option<(Place, &Value)> = None;
    if let Some((path, value)) = now {
        let route = path.rsplit_once("/handle/").map(|(route, _)| route);
        match route.filter(|route| is_route(route) && guarded(value).is_some()) {
            Some(route) => {
                let place = Place {
                    id: id.clone(),
                    route: route.to_string(),
                    hosts: config.pointer(route).map(hosts).unwrap_or_default(),
                };
                old = Some((place, value));
            }
            None => {
                return Ok(Err(Refusal::NotOurs {
                    object: format!("Handler {id}"),
                }))
            }
        }
    }
    let mut new: Option<(Place, Value)> = None;
    if let Some(allowed) = allowed {
        let all = sites(config);
        let own: Vec<&Site> = all
            .iter()
            .filter(|site| {
                target
                    .routes
                    .iter()
                    .any(|route| route.name == site.name && route.hosts == site.hosts)
            })
            .collect();
        let refused = match own.as_slice() {
            [] => Some(Refusal::NotFound),
            [site] => refusal(&all, site),
            [_, other, ..] => Some(Refusal::Shared {
                object: format!("Route {}", other.name),
            }),
        };
        if let Some(refused) = refused {
            return Ok(Err(refused));
        }
        let place = Place {
            id: id.clone(),
            route: own[0].path.clone(),
            hosts: own[0].hosts.clone(),
        };
        new = Some((place, guard(&id, allowed)));
    }
    let change = |place: &Place, before: Option<&Value>, after: Option<&Value>| {
        Ok::<Change, ProviderError>(Change {
            object: place.to_string(),
            before: before.map(pretty).transpose()?,
            after: after.map(pretty).transpose()?,
        })
    };
    Ok(Ok(match (&old, &new) {
        (None, None) => Vec::new(),
        (Some((was, before)), Some((is, after))) if was == is => {
            if *before == after {
                Vec::new()
            } else {
                vec![change(is, Some(before), Some(after))?]
            }
        }
        // The service moved to another site: an `@id` is there once only.
        _ => {
            let gone = old
                .iter()
                .map(|(place, was)| change(place, Some(was), None));
            let put = new.iter().map(|(place, is)| change(place, None, Some(is)));
            gone.chain(put).collect::<ProviderResult<_>>()?
        }
    }))
}

#[async_trait]
impl PublishedRoutes for Caddy {
    async fn published(&self) -> ProviderResult<Published> {
        let (config, _) = self.config().await?;
        Ok(Published {
            routes: sites(&config)
                .iter()
                .map(|site| site.route(&self.front, self.machine))
                .collect(),
            ..Published::default()
        })
    }
}

#[async_trait]
impl ReachEnforcer for Caddy {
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
        plan.refusal = if narrows && target.house.networks.is_empty() {
            Some(Refusal::NoHouseNetworks)
        } else if target.reach == Reach::Vpn && target.vpn.is_empty() {
            Some(Refusal::NoVpnNetworks)
        } else if narrows {
            allow_list_refusal(&target.routes)
        } else {
            None
        };
        if plan.refusal.is_some() {
            return Ok(plan);
        }
        let (config, etag) = self.config().await?;
        let allowed = target.allowed();
        match changes(&config, target, narrows.then_some(allowed.as_slice()))? {
            Ok(changes) => plan.changes = changes,
            Err(refusal) => {
                plan.refusal = Some(refusal);
                return Ok(plan);
            }
        }
        if !plan.changes.is_empty() && etag.is_none() {
            return Err(no_etag());
        }
        plan.until_reload = plan.changes.iter().any(|change| change.after.is_some());
        if narrows {
            let list: Vec<String> = allowed.iter().map(ToString::to_string).collect();
            plan.cut_off
                .push(format!("addresses outside {}", list.join(",")));
        }
        Ok(plan)
    }

    /// Caddy answers once the new configuration runs.
    async fn apply(&self, plan: &Plan) -> ProviderResult<()> {
        if plan.refusal.is_some() {
            return Err(ProviderError::Invalid("the plan was refused".into()));
        }
        for change in &plan.changes {
            let place = place_of(change)?;
            let before = parsed(change.before.as_ref())?;
            let after = parsed(change.after.as_ref())?;
            self.put(&place, Some(before.as_ref()), after.as_ref())
                .await
                .map_err(|error| match error {
                    Unwritten::Stale => changed(),
                    Unwritten::Other(error) => error,
                })?;
        }
        Ok(())
    }

    /// The handler is found by its `@id`, wherever its site is by now. One
    /// that a reload already dropped is not an error.
    async fn undo(&self, plan: &Plan) -> ProviderResult<()> {
        let mut first: Option<ProviderError> = None;
        for change in plan.changes.iter().rev() {
            if let Err(error) = self.undo_one(change).await {
                first.get_or_insert(error);
            }
        }
        first.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests;
