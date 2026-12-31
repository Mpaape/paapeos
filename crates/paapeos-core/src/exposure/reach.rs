//! Who may reach each service: what is declared, what is observed, and the
//! difference (ADR 33).
//!
//! Every service is `house` unless a [`Declaration`] says otherwise. What is
//! observed comes from read-only ports: the routes of reverse proxies and
//! tunnels ([`PublishedRoutes`]), the firewall's openings (ADR 28) and a
//! probe of each service's own page ([`PageProber`]). [`compare`] puts them
//! side by side. "Not known" is a state of its own: a service whose routes
//! could not be read is never counted as staying in the house.

use super::within::ClusterService;
use super::{place, House, Network, Place};
use crate::network::firewall::Opening;
use crate::ports::ProviderResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// Who may reach a service.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// The local network only. The default.
    #[default]
    House,
    /// The local network and the devices of the house's VPN.
    Vpn,
    /// Anyone on the internet, behind sign-in.
    Internet,
}

impl Reach {
    /// Every reach, narrowest first.
    pub const ALL: [Reach; 3] = [Reach::House, Reach::Vpn, Reach::Internet];

    /// Its name in the API and the screens.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            Reach::House => "house",
            Reach::Vpn => "vpn",
            Reach::Internet => "internet",
        }
    }

    /// The reach of `slug`, when it is one.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<Reach> {
        Reach::ALL.into_iter().find(|reach| reach.slug() == slug)
    }

    fn of(place: Place) -> Reach {
        match place {
            Place::House => Reach::House,
            Place::Vpn => Reach::Vpn,
            Place::Internet => Reach::Internet,
        }
    }
}

/// The owner's word on how far one service may be reached: who said it,
/// when, why, and until when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Declaration {
    /// The service's id.
    pub service: String,
    /// How far it may be reached.
    pub reach: Reach,
    /// Who declared it.
    pub by: String,
    /// When, in Unix seconds.
    pub at: u64,
    /// Why, in their words.
    #[serde(default)]
    pub reason: String,
    /// After this (Unix seconds) it counts as `house` again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
}

impl Declaration {
    /// The reach it gives at `now`: `house` once it has ended.
    #[must_use]
    pub fn effective(&self, now: u64) -> Reach {
        match self.until {
            Some(until) if until <= now => Reach::House,
            _ => self.reach,
        }
    }

    /// Whether it opened the service and has ended.
    #[must_use]
    pub fn ended(&self, now: u64) -> bool {
        self.reach != Reach::House && self.until.is_some_and(|until| until <= now)
    }
}

/// What carries a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RouteKind {
    /// A reverse proxy (an ingress controller, a proxy's router).
    Proxy,
    /// A tunnel that publishes the service through someone else's edge.
    Tunnel,
    /// Something this build does not know.
    #[serde(other)]
    Unknown,
}

/// Whose sign-in a route asks for before it lets a request through (ADR 85).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SignInBy {
    /// This server's forward authentication, on every way in.
    ThisServer,
    /// Another sign-in, or one this server cannot tell for its own.
    #[serde(other)]
    Other,
}

/// One route of a reverse proxy or a tunnel to a service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    /// The id of the source that reported it.
    pub source: String,
    /// What carries it.
    pub kind: RouteKind,
    /// Its name at the source (`namespace/name` for an ingress).
    pub name: String,
    /// The host names it answers for.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// The service id it leads to, when the source knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// The addresses it answers on.
    #[serde(default)]
    pub addresses: Vec<String>,
    /// Where it sends what it receives, as `host:port`: a service whose own
    /// address has that host and that port is behind this route. An address
    /// of the proxy's own machine (`localhost`) means nothing here, so an
    /// adapter that knows the machine writes the machine's address instead.
    #[serde(default)]
    pub backends: Vec<String>,
    /// Whether it is published to the internet, when the source says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public: Option<bool>,
    /// Whether sign-in is required in front of it, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<bool>,
    /// For each way in behind the route, the addresses that a forward
    /// authentication in front of it asks, as far as the source can read
    /// them. Only an address the proxy asks about the request it holds,
    /// with what the proxy itself says of it, is listed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<Vec<String>>,
    /// Whose sign-in is in front, when there is one. Filled in by
    /// [`AskedAt::judge`](crate::forward_auth::AskedAt::judge).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in_by: Option<SignInBy>,
    /// Whether it answers over TLS, when the source says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls: Option<bool>,
    /// Hosts of other routes whose requests this one may take although it
    /// does not name them: a rule of paths alone, or a pattern of names,
    /// that comes before theirs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub may_take: Vec<String>,
    /// Whether it takes only some of the requests for its hosts, by their path
    /// or by something else that they say: the host alone does not lead there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    /// The networks it lets in; empty for everyone.
    #[serde(default)]
    pub allow_list: Vec<Network>,
    /// Whether the proxy sees each client's own address (not a node's),
    /// when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_address: Option<bool>,
}

/// Something that answers on every interface of a machine or every node
/// of a cluster (a node port, a load balancer, a published container port).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listener {
    /// The id of the source that reported it.
    pub source: String,
    /// Its name at the source.
    pub name: String,
    /// The service id it belongs to, when the source knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    /// The addresses it answers on, when given.
    #[serde(default)]
    pub addresses: Vec<String>,
    /// Its ports, such as `8080/TCP`.
    #[serde(default)]
    pub ports: Vec<String>,
}

/// What one source publishes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    /// Routes of proxies and tunnels.
    #[serde(default)]
    pub routes: Vec<Route>,
    /// What answers on every interface.
    #[serde(default)]
    pub listeners: Vec<Listener>,
    /// The services of a cluster, each with the addresses that mean something
    /// to what runs in it alone, and what the network reaches of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cluster: Vec<ClusterService>,
}

/// The routes a reverse proxy or a tunnel publishes. Read only.
#[async_trait]
pub trait PublishedRoutes: Send + Sync {
    /// Its routes and listeners.
    async fn published(&self) -> ProviderResult<Published>;
}

/// What a service's own page shows when asked once without credentials.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageProbe {
    /// The address asked.
    pub url: String,
    /// Whether it answered at all.
    pub answers: bool,
    /// The HTTP status it answered with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// Whether the address is plain `http`.
    pub plain_http: bool,
    /// Whether it asked for sign-in (a 401, a redirect to a sign-in page,
    /// a sign-in form), when it could be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks_sign_in: Option<bool>,
    /// Whether it looks like an administration page.
    pub admin: bool,
    /// Whether it has a password field.
    pub password_field: bool,
    /// Why it could not be asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl PageProbe {
    /// Whether it still works: it answered, with a status that is not a
    /// server error (a proxy that lost its backend answers 502 or 503).
    #[must_use]
    pub fn works(&self) -> bool {
        self.answers && self.error.is_none() && self.status.is_none_or(|s| s < 500)
    }
}

/// Asks a page once, without credentials, and reads what it shows.
#[async_trait]
pub trait PageProber: Send + Sync {
    /// What `url` shows.
    async fn probe(&self, url: &str) -> PageProbe;
}

/// A service as the comparison knows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subject {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its address, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl Subject {
    /// The host of its address, lowercase.
    #[must_use]
    pub fn host(&self) -> Option<String> {
        host_of(self.url.as_deref()?)
    }
}

/// The host of `url`, lowercase, without brackets.
#[must_use]
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next()?
    } else {
        authority.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The host and the port, when it has one, of an address, of `host:port` or
/// of a URL without the port its scheme stands for.
pub(crate) fn endpoint(text: &str) -> Option<(String, Option<u16>)> {
    // A bare IPv6 address has colons and no port.
    if let Ok(address) = text.parse::<IpAddr>() {
        return Some((address.to_string(), None));
    }
    let rest = text.split_once("://").map_or(text, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next()?;
    let after_host = authority.rsplit_once(']').map_or(authority, |(_, a)| a);
    let port = after_host
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse().ok());
    Some((host_of(text)?, port))
}

/// The port the scheme of `url` stands for.
pub(crate) fn usual_port(url: &str) -> Option<u16> {
    match url.split_once("://")?.0 {
        "https" => Some(443),
        "http" => Some(80),
        _ => None,
    }
}

/// Whether `backend` (`host:port`) is the address `url` of a service: the
/// same host and the same port, never the host alone, because one machine
/// runs many services. An address of the proxy's own machine matches none.
pub(crate) fn is_backend(url: &str, backend: &str) -> bool {
    let Some((host, Some(port))) = endpoint(backend) else {
        return false;
    };
    if host == "localhost"
        || host
            .parse::<IpAddr>()
            .is_ok_and(|a| a.is_loopback() || a.is_unspecified())
    {
        return false;
    }
    let known = usual_port(url);
    endpoint(url).is_some_and(|(own, own_port)| own == host && own_port.or(known) == Some(port))
}

/// Everything observed, as the use case gathered it.
#[derive(Debug, Clone, Default)]
pub struct Observations {
    /// How many sources of routes are configured.
    pub route_sources: usize,
    /// What they publish, merged.
    pub published: Published,
    /// Sources of routes that could not be read: their id and error.
    pub unreadable: Vec<(String, String)>,
    /// The firewall's openings, when a firewall is configured and read.
    pub openings: Option<Vec<Opening>>,
    /// Each service's probe, by service id.
    pub probes: Vec<(String, PageProbe)>,
}

/// Something that differs from what was declared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "finding", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Finding {
    /// A route, a tunnel, a listener or a firewall opening publishes the
    /// service further than its declared reach.
    PublishedBeyond {
        /// What publishes it: `proxy`, `tunnel`, `listener` or `firewall`.
        via: String,
        /// Its name.
        name: String,
        /// How far it reaches.
        reach: Reach,
    },
    /// It answers on every interface without sign-in.
    OpenWithoutSignIn {
        /// The listener.
        name: String,
    },
    /// An administration page answers without authentication.
    AdminWithoutSignIn {
        /// The page.
        url: String,
    },
    /// A page asks for a password over plain `http`.
    CredentialsOverHttp {
        /// The page.
        url: String,
    },
    /// Opened to `vpn` or `internet` with no sign-in seen in front.
    NoSignInInFront {
        /// The declared reach.
        reach: Reach,
    },
    /// An opening whose end date passed, still published.
    Ended {
        /// When it ended, in Unix seconds.
        until: u64,
    },
    /// An application that is to ask for this server's sign-in (ADR 85)
    /// can be reached without it.
    SignInBeside {
        /// The address that answers without it.
        address: String,
    },
}

impl Finding {
    /// Its name in the API and the screens.
    #[must_use]
    pub fn slug(&self) -> &'static str {
        match self {
            Finding::PublishedBeyond { .. } => "published_beyond",
            Finding::OpenWithoutSignIn { .. } => "open_without_sign_in",
            Finding::AdminWithoutSignIn { .. } => "admin_without_sign_in",
            Finding::CredentialsOverHttp { .. } => "credentials_over_http",
            Finding::NoSignInInFront { .. } => "no_sign_in_in_front",
            Finding::Ended { .. } => "ended",
            Finding::SignInBeside { .. } => "sign_in_beside",
        }
    }
}

/// Whether an application is reached only through this server's sign-in,
/// as far as this server can see (ADR 85).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SignInState {
    /// Every route of its host asks this server, and its own address did
    /// not answer without a sign-in.
    Required,
    /// A route of its host asks for no sign-in, or its own address answers
    /// without asking, or answers at all while the application trusts the
    /// user name it is sent.
    Beside,
    /// Not seen, or not told.
    #[serde(other)]
    Unknown,
}

impl SignInState {
    /// Its name in the API and the screens.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            SignInState::Required => "required",
            SignInState::Beside => "beside",
            SignInState::Unknown => "unknown",
        }
    }
}

/// What is seen of the sign-in of one application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInSeen {
    /// How it stands.
    pub state: SignInState,
    /// Of [`SignInState::Beside`], the address that answers without the
    /// sign-in.
    pub address: Option<String>,
    /// Whether that address is a route of the host, not the application's
    /// own.
    pub by_route: bool,
    /// Whether some route of the host asks this server.
    pub asked: bool,
    /// Whether the address asks for a sign-in of its own, and leaves it
    /// open all the same: the application trusts the user name sent to it,
    /// and whoever reaches it there writes that name.
    pub direct: bool,
    /// The own address that lets in without this server's sign-in, when it is
    /// one of a cluster's own and nobody on the network was seen to reach it.
    pub inside: Option<InCluster>,
}

/// An address of a cluster's own that lets in without this server's sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InCluster {
    /// The address.
    pub address: String,
    /// Whether the cluster says that nothing on the network reaches it. When
    /// it does not, nobody knows, and it is not to be taken for safe.
    pub alone: bool,
}

/// The application's own address, besides the one its reverse proxy gives.
#[derive(Debug, Clone, Copy)]
pub enum OwnAddress<'a> {
    /// None is known that is not the host.
    None,
    /// There is one, and it was not asked: not a page, or pages are not
    /// asked here.
    NotAsked,
    /// What it showed when asked without credentials.
    Asked(&'a PageProbe),
    /// It is one of a cluster's own ([`Published::within`]).
    InCluster {
        /// The address.
        url: &'a str,
        /// What it showed, when it was asked.
        probe: Option<&'a PageProbe>,
        /// Whether the cluster says that nothing on the network reaches it.
        alone: bool,
    },
}

/// The part of `url` that is not the host of `host` as a reverse proxy
/// serves it: `None` when `url` is that host, on the port of its scheme.
///
/// ```
/// use paapeos_core::exposure::reach::own_address;
///
/// let host = "wiki.example.org";
/// assert_eq!(own_address(host, "https://wiki.example.org/start"), None);
/// assert_eq!(own_address(host, "http://WIKI.example.org:80"), None);
/// let port = "http://wiki.example.org:8080";
/// assert_eq!(own_address(host, port), Some(port));
/// let inside = "http://192.0.2.21:3000";
/// assert_eq!(own_address(host, inside), Some(inside));
/// ```
#[must_use]
pub fn own_address<'a>(host: &str, url: &'a str) -> Option<&'a str> {
    let usual = usual_port(url);
    let at_the_host = endpoint(url).is_some_and(|(own, port)| {
        own.trim_end_matches('.') == host && usual.is_some() && port.or(usual) == usual
    });
    (!url.is_empty() && !at_the_host).then_some(url)
}

/// Whether the name `pattern` of a route stands for `host`: `*` stands for
/// one label.
pub(crate) fn stands_for(pattern: &str, host: &str) -> bool {
    let (mut own, mut asked) = (pattern.trim_end_matches('.').split('.'), host.split('.'));
    loop {
        match (own.next(), asked.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) if a == "*" || a.eq_ignore_ascii_case(b) => {}
            _ => return false,
        }
    }
}

/// How the sign-in of the application at `host` stands, from the `routes`
/// that were read, each already judged
/// ([`AskedAt::judge`](crate::forward_auth::AskedAt::judge)), and from its
/// own address. `unread` says that a source of routes could not be read,
/// and `trusts` that the application is told who asks and believes it.
///
/// Nothing is [`SignInState::Required`] without being seen: a source that
/// could not be read, a route that cannot be told for this server's, or an
/// own address that was not asked, leaves it [`SignInState::Unknown`].
#[must_use]
pub fn sign_in_seen(
    host: &str,
    routes: &[Route],
    unread: bool,
    own: OwnAddress<'_>,
    trusts: bool,
) -> SignInSeen {
    let names = |route: &&Route, exactly: bool| {
        route
            .hosts
            .iter()
            .any(|name| name.contains('*') != exactly && stands_for(name, host))
    };
    let exact: Vec<&Route> = routes.iter().filter(|r| names(r, true)).collect();
    let wider: Vec<&Route> = routes.iter().filter(|r| names(r, false)).collect();
    // A site of its own comes before a pattern of names.
    let primary = if exact.is_empty() { &wider } else { &exact };
    let asked = primary
        .iter()
        .any(|r| r.sign_in_by == Some(SignInBy::ThisServer));
    // An application that believes the name it is sent is open to whoever
    // reaches it, whatever its own page asks.
    let lets_in = |probe: &&PageProbe| {
        let open = probe.asks_sign_in == Some(false);
        probe.answers && (open || trusts)
    };
    // What only a cluster reaches is on the network all the same when a route
    // of another host leads to it, and does not ask this server.
    let others: Vec<&Route> = match own {
        OwnAddress::InCluster { url, .. } => routes
            .iter()
            .filter(|r| !names(r, true) && !names(r, false))
            .filter(|r| r.sign_in_by != Some(SignInBy::ThisServer))
            .filter(|r| r.backends.iter().any(|backend| is_backend(url, backend)))
            .collect(),
        _ => Vec::new(),
    };
    let inside = match own {
        OwnAddress::InCluster { url, probe, alone } => probe.filter(lets_in).map(|_| InCluster {
            address: url.to_string(),
            alone: alone && others.is_empty(),
        }),
        _ => None,
    };
    let seen = |state, address: Option<String>, by_route| SignInSeen {
        state,
        address,
        by_route,
        asked,
        direct: false,
        inside: inside.clone(),
    };
    // An application is judged only when the proxy showed its host.
    if primary.is_empty() {
        return seen(SignInState::Unknown, None, false);
    }
    if let OwnAddress::Asked(probe) = own {
        if lets_in(&probe) {
            return SignInSeen {
                direct: probe.asks_sign_in != Some(false),
                ..seen(SignInState::Beside, Some(probe.url.clone()), false)
            };
        }
    }
    let at = |route: &Route, host: &str| match route.tls {
        Some(true) => format!("https://{host}"),
        Some(false) => format!("http://{host}"),
        None => host.to_string(),
    };
    if let Some(open) = primary.iter().find(|r| r.sign_in == Some(false)) {
        return seen(SignInState::Beside, Some(at(open, host)), true);
    }
    if inside.is_some() {
        let mut open = others.iter().filter(|r| r.sign_in == Some(false));
        if let Some(address) = open.find_map(|r| Some(at(r, r.hosts.first()?))) {
            return SignInSeen {
                inside: None,
                ..seen(SignInState::Beside, Some(address), false)
            };
        }
    }
    let every_route_asks = primary
        .iter()
        .chain(&wider)
        .copied()
        .chain(
            routes
                .iter()
                .filter(|r| r.may_take.iter().any(|h| h == host)),
        )
        .all(|r| r.sign_in_by == Some(SignInBy::ThisServer));
    let own_shut = match own {
        OwnAddress::None => true,
        OwnAddress::NotAsked => false,
        OwnAddress::Asked(probe) => !probe.answers || probe.asks_sign_in == Some(true),
        // Whatever it answers to the cluster alone, nobody on the network is
        // let in there. Of any other only a page that asks for a sign-in shuts
        // it: what does not answer this server may answer somebody else.
        OwnAddress::InCluster { probe, alone, .. } => {
            let asks = |probe: &PageProbe| probe.answers && probe.asks_sign_in == Some(true);
            (alone && others.is_empty()) || (!trusts && probe.is_some_and(asks))
        }
    };
    if every_route_asks && own_shut && !unread {
        seen(SignInState::Required, None, false)
    } else {
        seen(SignInState::Unknown, None, false)
    }
}

/// Why something about a service is not known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "unknown", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Unknown {
    /// No source of routes is configured, so what publishes it is not
    /// known.
    NoRouteSource,
    /// A source of routes could not be read.
    RoutesUnreadable {
        /// The source's id.
        source: String,
        /// Its error.
        error: String,
    },
    /// A route leads to it, but how far the route reaches is not known.
    RouteReach {
        /// The route.
        name: String,
    },
    /// It has no address to ask.
    NoAddress,
    /// The owner's declarations could not be read, so what is declared
    /// is not known.
    DeclarationsUnreadable,
    /// Its page could not be asked.
    NotProbed {
        /// Why.
        error: String,
    },
}

impl Unknown {
    /// Its name in the API and the screens.
    #[must_use]
    pub fn slug(&self) -> &'static str {
        match self {
            Unknown::NoRouteSource => "no_route_source",
            Unknown::RoutesUnreadable { .. } => "routes_unreadable",
            Unknown::RouteReach { .. } => "route_reach",
            Unknown::NoAddress => "no_address",
            Unknown::DeclarationsUnreadable => "declarations_unreadable",
            Unknown::NotProbed { .. } => "not_probed",
        }
    }
}

/// One service, compared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceReach {
    /// The service.
    pub service: Subject,
    /// Its reach in force now.
    pub declared: Reach,
    /// The owner's declaration, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<Declaration>,
    /// The furthest reach observed, when anything was observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<Reach>,
    /// The routes that lead to it.
    #[serde(default)]
    pub routes: Vec<Route>,
    /// What its page showed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<PageProbe>,
    /// What differs.
    #[serde(default)]
    pub findings: Vec<Finding>,
    /// What is not known.
    #[serde(default)]
    pub unknown: Vec<Unknown>,
}

impl ServiceReach {
    /// How it stands, for a one-word badge.
    #[must_use]
    pub fn status(&self) -> Status {
        if !self.findings.is_empty() {
            Status::Look
        } else if !self.unknown.is_empty() {
            Status::NotKnown
        } else {
            Status::AsDeclared
        }
    }
}

/// How a service stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Reached as declared, as far as paapeOS can see.
    AsDeclared,
    /// Something differs.
    Look,
    /// Something is not known.
    NotKnown,
}

/// A public address (a route or tunnel to the internet) that leads to no
/// service of the registry, with what serves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenRoute {
    /// The public host name.
    pub host: String,
    /// What serves it, as the route's source names it.
    pub service: String,
    /// The route or tunnel.
    pub route: String,
    /// What carries it: `proxy`, `tunnel` or `route`.
    pub via: String,
    /// Whether its reach was declared as internet for its service.
    pub declared: bool,
}

fn served_by(route: &Route) -> String {
    if let Some(service) = &route.service {
        return service.clone();
    }
    let namespace = route.name.split_once('/').map(|(namespace, _)| namespace);
    for backend in &route.backends {
        if let Some((mut host, port)) = endpoint(backend) {
            for suffix in [".svc.cluster.local", ".svc"] {
                if let Some(short) = host.strip_suffix(suffix) {
                    host = short.to_string();
                    break;
                }
            }
            if let Some(namespace) = namespace {
                if let Some(short) = host.strip_suffix(&format!(".{namespace}")) {
                    host = short.to_string();
                }
            }
            return match port {
                Some(port) => format!("{host}:{port}"),
                None => host,
            };
        }
    }
    route.name.clone()
}

/// The routes or tunnels that publish an address to the internet and lead to
/// no service of `services`.
#[must_use]
pub fn open_routes(
    house: &House,
    services: &[Subject],
    declarations: &[Declaration],
    observed: &Observations,
    now: u64,
) -> Vec<OpenRoute> {
    let mut out: Vec<OpenRoute> = Vec::new();
    for route in &observed.published.routes {
        if services.iter().any(|service| {
            leads_to(
                service,
                route.service.as_ref(),
                &route.hosts,
                &route.backends,
            )
        }) {
            continue;
        }
        if route_reach(house, route) != Some(Reach::Internet) {
            continue;
        }
        let via = match route.kind {
            RouteKind::Tunnel => "tunnel",
            RouteKind::Proxy => "proxy",
            _ => "route",
        }
        .to_string();
        let service = served_by(route);
        let hosts: Vec<String> = if route.hosts.is_empty() {
            vec![route.name.clone()]
        } else {
            route.hosts.iter().map(|host| super::normal(host)).collect()
        };
        for host in hosts {
            if out.iter().any(|one| one.host == host) {
                continue;
            }
            let short_service = service.split_once(':').map(|(name, _)| name);
            let short_host = host.split('.').next();
            let declared = [
                route.service.as_deref(),
                Some(service.as_str()),
                short_service,
                Some(route.name.as_str()),
                Some(host.as_str()),
                short_host,
            ]
            .into_iter()
            .flatten()
            .filter_map(|key| latest(declarations, key))
            .map(|declaration| declaration.effective(now))
            .max()
            .is_some_and(|reach| reach >= Reach::Internet);
            out.push(OpenRoute {
                host,
                service: service.clone(),
                route: route.name.clone(),
                via: via.clone(),
                declared,
            });
        }
    }
    out.sort_by(|a, b| a.host.cmp(&b.host));
    out
}

/// Every service, compared.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparison {
    /// Services with something to look at first, then those with something
    /// not known, then the rest; by name within each.
    pub services: Vec<ServiceReach>,
}

impl Comparison {
    /// How many findings in all.
    #[must_use]
    pub fn findings(&self) -> usize {
        self.services.iter().map(|s| s.findings.len()).sum()
    }

    /// How many services have something not known (and nothing to look at).
    #[must_use]
    pub fn not_known(&self) -> usize {
        self.services
            .iter()
            .filter(|s| s.status() == Status::NotKnown)
            .count()
    }

    /// The service with the id `id`.
    #[must_use]
    pub fn service(&self, id: &str) -> Option<&ServiceReach> {
        self.services.iter().find(|s| s.service.id == id)
    }
}

/// Where the address `text` (an IP address, maybe with a port) is, or
/// `None` for a host name.
fn place_of(house: &House, text: &str) -> Option<Place> {
    let bare = host_of(text).unwrap_or_else(|| text.to_string());
    bare.parse::<IpAddr>()
        .ok()
        .map(|address| place(house, address))
}

/// How far `route` reaches, or `None` when it cannot be told.
///
/// A tunnel reaches the internet unless it says it is not public. A proxy
/// route reaches as far as its furthest address, narrowed by an allow-list
/// of house networks only when the proxy sees each client's own address:
/// behind a proxy that sees a node's address, an allow-list does not hold.
#[must_use]
pub fn route_reach(house: &House, route: &Route) -> Option<Reach> {
    let wide = match (route.kind, route.public) {
        (_, Some(true)) => Some(Reach::Internet),
        (_, Some(false)) => Some(Reach::House),
        (RouteKind::Tunnel, None) => Some(Reach::Internet),
        (_, None) => {
            let places: Vec<Place> = route
                .addresses
                .iter()
                .map(|address| place_of(house, address))
                .collect::<Option<Vec<_>>>()?;
            places.into_iter().map(Reach::of).max()
        }
    }?;
    Some(if limited(house, route) {
        Reach::House
    } else {
        wide
    })
}

/// Whether `route` lets in house networks only, with an allow-list that
/// holds because the proxy sees each client's own address.
fn limited(house: &House, route: &Route) -> bool {
    !route.allow_list.is_empty()
        && route.client_address == Some(true)
        && route.allow_list.iter().all(|network| {
            house.owns_network(network)
                || place(house, network.address) == Place::House && network.prefix >= 8
        })
}

/// Whether what `opening` lets in arrives at an address `route` answers on.
/// The ports must agree when both are known; one that is not known (a range,
/// a name, a proxy that does not say) is not taken for a closed one.
fn opens(opening: &Opening, route: &Route) -> bool {
    let Some((to, inside)) = endpoint(&opening.to) else {
        return false;
    };
    let outside = opening.port.parse::<u16>().ok();
    let port = if opening.to == to {
        // It names no port inside: the same one it listens on.
        outside
    } else {
        // Of a range, the port inside is only the first of several.
        inside.filter(|_| outside.is_some() || opening.port.is_empty())
    };
    route
        .addresses
        .iter()
        .filter_map(|address| endpoint(address))
        .any(|(host, own)| host == to && own.zip(port).is_none_or(|(own, port)| own == port))
}

fn leads_to(
    service: &Subject,
    named: Option<&String>,
    hosts: &[String],
    backends: &[String],
) -> bool {
    if named.is_some_and(|id| *id == service.id) {
        return true;
    }
    if service
        .url
        .as_ref()
        .is_some_and(|url| backends.iter().any(|backend| is_backend(url, backend)))
    {
        return true;
    }
    service.host().is_some_and(|host| {
        hosts.iter().any(|candidate| {
            super::normal(candidate) == host || host_of(candidate).as_deref() == Some(&host)
        })
    })
}

/// Compares what was declared for each service with what was observed.
///
/// `declarations` may hold several records per service; the latest (by
/// `at`) wins. `now` decides which have ended.
#[must_use]
pub fn compare(
    house: &House,
    services: &[Subject],
    declarations: &[Declaration],
    observed: &Observations,
    now: u64,
) -> Comparison {
    let mut out: Vec<ServiceReach> = services
        .iter()
        .map(|service| one(house, service, declarations, observed, now))
        .collect();
    out.sort_by(|a, b| {
        let rank = |s: &ServiceReach| match s.status() {
            Status::Look => 0,
            Status::NotKnown => 1,
            Status::AsDeclared => 2,
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| a.service.name.cmp(&b.service.name))
    });
    Comparison { services: out }
}

/// The latest declaration for `service`.
#[must_use]
pub fn latest<'a>(declarations: &'a [Declaration], service: &str) -> Option<&'a Declaration> {
    declarations
        .iter()
        .filter(|d| d.service == service)
        .max_by_key(|d| d.at)
}

fn one(
    house: &House,
    service: &Subject,
    declarations: &[Declaration],
    observed: &Observations,
    now: u64,
) -> ServiceReach {
    let declaration = latest(declarations, &service.id).cloned();
    let declared = declaration
        .as_ref()
        .map_or(Reach::House, |d| d.effective(now));
    let ended = declaration
        .as_ref()
        .filter(|d| d.ended(now))
        .and_then(|d| d.until);
    let mut findings: Vec<Finding> = Vec::new();
    let mut unknown: Vec<Unknown> = Vec::new();
    let mut furthest: Option<Reach> = None;
    let mut seen = |reach: Reach, via: &str, name: &str, findings: &mut Vec<Finding>| {
        furthest = Some(furthest.map_or(reach, |f: Reach| f.max(reach)));
        if reach > declared {
            findings.push(match ended {
                Some(until) => Finding::Ended { until },
                None => Finding::PublishedBeyond {
                    via: via.to_string(),
                    name: name.to_string(),
                    reach,
                },
            });
        }
    };

    if observed.route_sources == 0 {
        unknown.push(Unknown::NoRouteSource);
    }
    for (source, error) in &observed.unreadable {
        unknown.push(Unknown::RoutesUnreadable {
            source: source.clone(),
            error: error.clone(),
        });
    }
    let routes: Vec<Route> = observed
        .published
        .routes
        .iter()
        .filter(|route| {
            leads_to(
                service,
                route.service.as_ref(),
                &route.hosts,
                &route.backends,
            )
        })
        .cloned()
        .collect();
    for route in &routes {
        let via = match route.kind {
            RouteKind::Tunnel => "tunnel",
            _ => "proxy",
        };
        match route_reach(house, route) {
            Some(reach) => seen(reach, via, &route.name, &mut findings),
            None => unknown.push(Unknown::RouteReach {
                name: route.name.clone(),
            }),
        }
    }
    let probe = observed
        .probes
        .iter()
        .find(|(id, _)| *id == service.id)
        .map(|(_, probe)| probe.clone());
    let open_page = probe
        .as_ref()
        .is_some_and(|p| p.answers && p.asks_sign_in == Some(false));
    for listener in &observed.published.listeners {
        let hosts: Vec<String> = listener.addresses.clone();
        if !leads_to(service, listener.service.as_ref(), &hosts, &[]) {
            continue;
        }
        let reach = listener
            .addresses
            .iter()
            .filter_map(|address| place_of(house, address))
            .map(Reach::of)
            .max()
            .unwrap_or(Reach::House);
        seen(reach, "listener", &listener.name, &mut findings);
        if open_page {
            findings.push(Finding::OpenWithoutSignIn {
                name: listener.name.clone(),
            });
        }
    }
    if let Some(openings) = &observed.openings {
        for opening in openings {
            let to = endpoint(&opening.to).map_or_else(|| opening.to.clone(), |(host, _)| host);
            // A forward to the proxy publishes every service behind it,
            // except where the proxy itself lets only the house in.
            let through_a_proxy = || {
                routes
                    .iter()
                    .any(|route| opens(opening, route) && !limited(house, route))
            };
            if service.host().is_some_and(|host| host == to) || through_a_proxy() {
                let reach = if opening.from == "any" {
                    Reach::Internet
                } else {
                    place_of(house, &opening.from).map_or(Reach::Internet, Reach::of)
                };
                seen(reach, "firewall", &opening.id, &mut findings);
            }
        }
    }
    match (&service.url, &probe) {
        (None, _) => unknown.push(Unknown::NoAddress),
        (Some(_), None) => unknown.push(Unknown::NotProbed {
            error: String::new(),
        }),
        (Some(_), Some(probe)) => {
            if let Some(error) = &probe.error {
                unknown.push(Unknown::NotProbed {
                    error: error.clone(),
                });
            }
            if probe.answers && probe.admin && probe.asks_sign_in == Some(false) {
                findings.push(Finding::AdminWithoutSignIn {
                    url: probe.url.clone(),
                });
            }
            if probe.answers && probe.plain_http && probe.password_field {
                findings.push(Finding::CredentialsOverHttp {
                    url: probe.url.clone(),
                });
            }
        }
    }
    if declared > Reach::House {
        let route_signs_in = !routes.is_empty() && routes.iter().all(|r| r.sign_in == Some(true));
        let page_signs_in = probe.as_ref().is_some_and(|p| p.asks_sign_in == Some(true));
        if !route_signs_in && !page_signs_in {
            findings.push(Finding::NoSignInInFront { reach: declared });
        }
    }
    ServiceReach {
        service: service.clone(),
        declared,
        declaration,
        observed: furthest,
        routes,
        probe,
        findings,
        unknown,
    }
}

/// Whether sign-in was seen in front of `service`: on every route that
/// leads to it, or on its own page. What opening it to `vpn` or `internet`
/// requires.
#[must_use]
pub fn signs_in(reach: &ServiceReach) -> bool {
    (!reach.routes.is_empty() && reach.routes.iter().all(|r| r.sign_in == Some(true)))
        || reach
            .probe
            .as_ref()
            .is_some_and(|p| p.asks_sign_in == Some(true))
}

/// Asks to declare how far one service may be reached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeclareRequest {
    /// The service's id.
    pub service: String,
    /// How far.
    pub reach: Reach,
    /// Why, in the owner's words; required to open beyond the house.
    #[serde(default)]
    pub reason: String,
    /// When an opening ends (Unix seconds); after it the service counts as
    /// `house` again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// `true` once the person agreed; required to open beyond the house.
    #[serde(default)]
    pub confirm: bool,
}
