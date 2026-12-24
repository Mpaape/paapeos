//! What a reverse proxy may let through in front of an application, when it
//! asks paapeOS first (ADR 85).
//!
//! `[forward_auth]` names each application by its host. The proxy asks about
//! every request; [`ForwardAuth::about`] says what kind of question it is
//! from the request alone, before anybody is looked for. Who the person is
//! and what they are granted ([`crate::access`]) is asked after that, and
//! only for [`About::Guarded`].
//!
//! No I/O, no transport and no product here: the front end reads the
//! headers and writes the answers.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::forward_auth::{About, ForwardAuth, Request};
//!
//! let apps: ForwardAuth = toml::from_str(r#"
//!     [apps.wiki]
//!     host = "wiki.home.example.org"
//!     name = "Wiki"
//!     link = "wiki"
//!     skip = ["/api/"]
//! "#).unwrap();
//! apps.validate().unwrap();
//! let asked = |host, uri| Request {
//!     method: Some("GET"),
//!     proto: Some("https"),
//!     host: Some(host),
//!     uri: Some(uri),
//!     ..Request::default()
//! };
//!
//! let guarded = asked("wiki.home.example.org", "/page");
//! assert!(matches!(apps.about(&guarded), About::Guarded { page: false, .. }));
//! let skipped = asked("wiki.home.example.org", "/api/pages");
//! assert!(matches!(apps.about(&skipped), About::Skipped));
//! let climbing = asked("wiki.home.example.org", "/api/..%2fadmin");
//! assert!(matches!(apps.about(&climbing), About::Guarded { .. }));
//! let forgotten = asked("notes.home.example.org", "/");
//! assert!(matches!(apps.about(&forgotten), About::UnknownHost));
//! ```

use crate::access::{link_slug, Resource};
use crate::config::Config;
use crate::exposure::reach::{Route, SignInBy};
use crate::model::Audience;
use crate::sections::check_text;
use serde::Deserialize;
use std::collections::BTreeMap;

/// The paths of an application's host that paapeOS answers itself. They
/// never reach the application.
pub const RESERVED: &str = "/.paapeos/";
/// Where a browser that signed in hands its ticket over.
pub const ENTER: &str = "/.paapeos/enter";
/// The longest pass, in hours: thirty days.
pub const MAX_PASS_HOURS: u64 = 720;
/// The longest way back that is kept; a longer one starts at `/`.
pub const BACK_MAX: usize = 4096;

/// `[forward_auth]`: the applications a reverse proxy asks about.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ForwardAuth {
    /// How long a browser's pass to one application lasts, in hours.
    pub pass_hours: u64,
    /// The addresses at which a reverse proxy asks this server, when they
    /// are not under its public address: `<public_url>/forward-auth`
    /// always counts.
    pub asked_at: Vec<String>,
    /// `[forward_auth.apps.<name>]`, one per host. A host that no entry
    /// names is refused.
    pub apps: BTreeMap<String, Entry>,
}

impl Default for ForwardAuth {
    fn default() -> Self {
        ForwardAuth {
            pass_hours: 12,
            asked_at: Vec::new(),
            apps: BTreeMap::new(),
        }
    }
}

/// One application behind the reverse proxy. Exactly one of `link`,
/// `service` and `app` says whose rule of `[access]` decides.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Its host, exact and in lowercase.
    pub host: String,
    /// Its name on the sign-in page; the host when absent.
    #[serde(default)]
    pub name: Option<String>,
    /// The slug of a link of `[[apps]]`.
    #[serde(default)]
    pub link: Option<String>,
    /// The id of a service.
    #[serde(default)]
    pub service: Option<String>,
    /// The id of an installed app.
    #[serde(default)]
    pub app: Option<String>,
    /// The paths the application answers for by itself.
    #[serde(default)]
    pub skip: Vec<String>,
    /// Whether the application is told who asks.
    #[serde(default)]
    pub identity_headers: bool,
}

impl Entry {
    /// Its name for people.
    #[must_use]
    pub fn shown(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.host)
    }

    /// What the rules of `[access]` are asked about; `None` when the entry
    /// names none or several, which [`ForwardAuth::validate`] refuses.
    #[must_use]
    pub fn resource(&self) -> Option<Resource<'_>> {
        match (&self.link, &self.service, &self.app) {
            (Some(link), None, None) => Some(Resource::Link(link)),
            (None, Some(service), None) => Some(Resource::Service(service)),
            // It always has a rule ([`ForwardAuth::check`]), so this
            // audience is never asked; were it, it is the narrowest.
            (None, None, Some(app)) => Some(Resource::App(app, Audience::Operator)),
            _ => None,
        }
    }

    /// Whether the application answers for `path` by itself. `path` is
    /// decoded once; one that could mean another path to the application is
    /// never skipped.
    fn skips(&self, path: &str) -> bool {
        decoded(path).is_some_and(|path| {
            !ambiguous(&path) && self.skip.iter().any(|prefix| path.starts_with(prefix))
        })
    }
}

/// `path` decoded once, `None` when an encoded slash hides in it or it is
/// not text.
fn decoded(path: &str) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    if lower.contains("%2f") {
        return None;
    }
    percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()
        .map(std::borrow::Cow::into_owned)
}

/// Whether servers disagree about where `path` leads. A `%` left after
/// decoding once is one more encoding, for an application that decodes
/// twice.
fn ambiguous(path: &str) -> bool {
    path.contains("..")
        || path.contains("//")
        || path.contains(['\\', '%'])
        || path.chars().any(char::is_control)
}

/// Where a browser goes back to on the application's host: `uri` when it is
/// a path of that host, else `/`.
///
/// ```
/// use paapeos_core::forward_auth::way_back;
///
/// assert_eq!(way_back("/page?x=1"), "/page?x=1");
/// assert_eq!(way_back("//evil.example"), "/");
/// assert_eq!(way_back("/.paapeos/enter?ticket=1"), "/");
/// ```
#[must_use]
pub fn way_back(uri: &str) -> &str {
    let local = uri.starts_with('/')
        && !uri.starts_with("//")
        && uri.len() <= BACK_MAX
        && uri
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'\\');
    if local && !reserved(path_of(uri)) {
        uri
    } else {
        "/"
    }
}

fn path_of(uri: &str) -> &str {
    uri.split(['?', '#']).next().unwrap_or_default()
}

/// Whether `path` is one of paapeOS's own on the application's host, however
/// it is encoded.
fn reserved(path: &str) -> bool {
    let decoded = percent_encoding::percent_decode_str(path).decode_utf8_lossy();
    decoded.starts_with(RESERVED) || decoded == RESERVED.trim_end_matches('/')
}

/// The host of `authority` without the port a scheme has by default, in
/// lowercase.
fn host_of(authority: &str, default_port: &str) -> String {
    let host = authority.strip_suffix(default_port).unwrap_or(authority);
    host.to_ascii_lowercase()
}

/// Where a proxy asks, below the server's address.
pub const CHECK: &str = "/forward-auth";

/// An `http` or `https` address, to tell whether two are one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    scheme: &'static str,
    host: String,
    port: u16,
    path: String,
}

impl Place {
    /// `None` for anything else, and for an address with a user in it.
    fn of(address: &str) -> Option<Place> {
        let (scheme, rest) = address.split_once("://")?;
        let (scheme, usual) = match scheme.to_ascii_lowercase().as_str() {
            "http" => ("http", 80),
            "https" => ("https", 443),
            _ => return None,
        };
        let rest = rest.split(['?', '#']).next().unwrap_or_default();
        let (authority, path) = match rest.find('/') {
            Some(at) => rest.split_at(at),
            None => (rest, "/"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            // The colons of an IPv6 address are inside its brackets.
            Some((host, port)) if !port.contains(']') => (host, port.parse().ok()?),
            _ => (authority, usual),
        };
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        (!host.is_empty() && !host.contains('@')).then(|| Place {
            scheme,
            host,
            port,
            path: path.to_string(),
        })
    }
}

/// The addresses at which a proxy asks this server: what tells whose
/// sign-in a route asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AskedAt(Vec<Place>);

impl AskedAt {
    /// `asked_at` and, with `public_url`, the forward authentication under
    /// it.
    ///
    /// ```
    /// use paapeos_core::forward_auth::AskedAt;
    ///
    /// let asked = AskedAt::new(
    ///     &["http://paapeos.internal.example:8080/forward-auth".to_string()],
    ///     Some("https://paapeos.home.example.org/"),
    /// );
    /// assert!(asked.is_this_server("https://paapeos.home.example.org:443/forward-auth"));
    /// assert!(asked.is_this_server("http://PAAPEOS.internal.example:8080/forward-auth"));
    /// assert!(!asked.is_this_server("http://paapeos.internal.example:8081/forward-auth"));
    /// assert!(!asked.is_this_server("http://paapeos.home.example.org/forward-auth"));
    /// ```
    #[must_use]
    pub fn new(asked_at: &[String], public_url: Option<&str>) -> AskedAt {
        let own = public_url.map(|url| format!("{}{CHECK}", url.trim().trim_end_matches('/')));
        AskedAt(
            asked_at
                .iter()
                .chain(&own)
                .filter_map(|address| Place::of(address))
                .collect(),
        )
    }

    /// Whether `address` is one at which this server is asked.
    #[must_use]
    pub fn is_this_server(&self, address: &str) -> bool {
        Place::of(address).is_some_and(|place| self.0.contains(&place))
    }

    /// Whose sign-in `route` asks for: this server's only when every way in
    /// behind it asks this server; `None` when it may ask for none.
    #[must_use]
    pub fn judge(&self, route: &Route) -> Option<SignInBy> {
        if route.sign_in != Some(true) {
            return None;
        }
        let own = !route.asks.is_empty()
            && route
                .asks
                .iter()
                .all(|way| way.iter().any(|address| self.is_this_server(address)));
        Some(if own {
            SignInBy::ThisServer
        } else {
            SignInBy::Other
        })
    }
}

/// A request to an application, as the reverse proxy tells it. What it does
/// not say, or says twice, is `None`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Request<'a> {
    /// `X-Forwarded-Method`.
    pub method: Option<&'a str>,
    /// `X-Forwarded-Proto`.
    pub proto: Option<&'a str>,
    /// `X-Forwarded-Host`.
    pub host: Option<&'a str>,
    /// `X-Forwarded-Uri`: the path and the query.
    pub uri: Option<&'a str>,
    /// The browser's `Accept`.
    pub accept: Option<&'a str>,
    /// The browser's `Sec-Fetch-Mode`.
    pub fetch_mode: Option<&'a str>,
    /// The browser's `Sec-Fetch-Dest`.
    pub fetch_dest: Option<&'a str>,
    /// Whether it opens a web socket.
    pub web_socket: bool,
}

impl Request<'_> {
    /// Whether a person is opening a page: the only request that is sent to
    /// sign in.
    fn opens_a_page(&self) -> bool {
        let page = match self.fetch_mode {
            Some(mode) => mode == "navigate" && self.fetch_dest == Some("document"),
            // A browser that does not say.
            None => self
                .accept
                .is_some_and(|accept| accept.contains("text/html")),
        };
        self.method == Some("GET") && !self.web_socket && page
    }
}

/// What kind of question a request is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum About<'a> {
    /// No entry names the host.
    UnknownHost,
    /// It came without TLS. `page` when it may be sent to the same address
    /// with it, at `back`.
    Insecure {
        /// The application.
        entry: &'a Entry,
        /// Where to, when it may be sent on.
        back: Option<&'a str>,
    },
    /// A ticket is being handed over.
    Enter {
        /// The application.
        entry: &'a Entry,
        /// The query, with the ticket in it.
        query: &'a str,
    },
    /// Another path of paapeOS's own: there is nothing there.
    Reserved,
    /// The application answers for this path by itself.
    Skipped,
    /// Only for who signed in and is granted the application.
    Guarded {
        /// The application.
        entry: &'a Entry,
        /// Whether it is a page being opened, which may be sent to sign in.
        page: bool,
        /// Where to come back to.
        back: &'a str,
    },
}

/// Where a browser asked to go on to after signing in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Destination<'a> {
    /// The application.
    pub entry: &'a Entry,
    /// The path and query on its host.
    pub back: &'a str,
}

impl Destination<'_> {
    /// The whole address.
    #[must_use]
    pub fn address(&self) -> String {
        format!("https://{}{}", self.entry.host, self.back)
    }
}

/// What the rest of the configuration says of this server, for
/// [`ForwardAuth::check`].
#[derive(Debug, Clone, Copy)]
pub struct Server<'a> {
    /// Whether anyone reads without signing in.
    pub open: bool,
    /// Its own address, when it is known.
    pub public_url: Option<&'a str>,
    /// Whether it trusts some proxy.
    pub trusts_a_proxy: bool,
}

impl ForwardAuth {
    /// The entry of the host `host`, already in lowercase and without port.
    fn entry(&self, host: &str) -> Option<&Entry> {
        self.apps.values().find(|entry| entry.host == host)
    }

    /// Where a reverse proxy is told to ask this server: the first of
    /// `asked_at`, or the forward authentication under `public_url`.
    #[must_use]
    pub fn ask_address(&self, public_url: Option<&str>) -> Option<String> {
        self.asked_at.first().cloned().or_else(|| {
            public_url.map(|url| format!("{}{CHECK}", url.trim().trim_end_matches('/')))
        })
    }

    /// What kind of question `request` is. Everything not recognised is
    /// guarded or refused; nothing here lets a request through but
    /// [`About::Skipped`].
    #[must_use]
    pub fn about<'a>(&'a self, request: &Request<'a>) -> About<'a> {
        let proto = request.proto.unwrap_or_default();
        // A proxy may name the scheme of a web socket.
        let secure = matches!(proto, "https" | "wss");
        let port = if secure { ":443" } else { ":80" };
        let Some(entry) = request
            .host
            .and_then(|host| self.entry(&host_of(host, port)))
        else {
            return About::UnknownHost;
        };
        let uri = request.uri.unwrap_or_default();
        let (path, back) = (path_of(uri), way_back(uri));
        if !secure {
            // Only what surely came by http is sent on: a proxy that says
            // nothing would send the browser round for ever.
            let may = proto == "http" && matches!(request.method, Some("GET" | "HEAD"));
            return About::Insecure {
                entry,
                back: may.then_some(back),
            };
        }
        if path == ENTER {
            let query = uri.split_once('?').map_or("", |(_, query)| query);
            return About::Enter { entry, query };
        }
        if reserved(path) {
            return About::Reserved;
        }
        // A browser sends no `#`. To some applications it is part of the path,
        // and what follows it was not looked at.
        if !uri.contains('#') && entry.skips(path) {
            return About::Skipped;
        }
        About::Guarded {
            entry,
            page: request.opens_a_page(),
            back,
        }
    }

    /// The application `to`, a whole `https` address, leads to; `None` when
    /// no entry names its host.
    ///
    /// ```
    /// use paapeos_core::forward_auth::ForwardAuth;
    ///
    /// let apps: ForwardAuth = toml::from_str(
    ///     "[apps.wiki]\nhost = \"wiki.example.org\"\nlink = \"wiki\"\n",
    /// ).unwrap();
    /// let found = apps.destination("https://wiki.example.org/page?x=1").unwrap();
    /// assert_eq!(found.back, "/page?x=1");
    /// assert!(apps.destination("https://evil.example/").is_none());
    /// assert!(apps.destination("https://wiki.example.org@evil.example/").is_none());
    /// ```
    #[must_use]
    pub fn destination<'a>(&'a self, to: &'a str) -> Option<Destination<'a>> {
        let rest = to.strip_prefix("https://")?;
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':')))
            .unwrap_or(rest.len());
        let (authority, uri) = rest.split_at(end);
        // Anything but a path after the host (an `@`, a backslash) makes
        // another host of it to some readers.
        if !(uri.is_empty() || uri.starts_with(['/', '?'])) {
            return None;
        }
        Some(Destination {
            entry: self.entry(&host_of(authority, ":443"))?,
            back: way_back(uri),
        })
    }

    /// Checks what this section says by itself.
    ///
    /// # Errors
    ///
    /// A sentence naming the first key that breaks a rule.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_PASS_HOURS).contains(&self.pass_hours) {
            return Err(format!(
                "forward_auth.pass_hours must be from 1 to {MAX_PASS_HOURS}"
            ));
        }
        for address in &self.asked_at {
            let asks = Place::of(address).is_some_and(|place| place.path.ends_with(CHECK));
            if !asks || address.contains(['?', '#']) {
                return Err(format!(
                    "forward_auth.asked_at: \"{}\" is not an address of this server's forward authentication, such as \"http://paapeos.internal.example:8080/forward-auth\"",
                    address.escape_debug()
                ));
            }
        }
        let mut hosts = BTreeMap::new();
        for (id, entry) in &self.apps {
            let key = format!("forward_auth.apps.{id}");
            if !valid_host(&entry.host) {
                return Err(format!(
                    "{key}.host: \"{}\" is not one exact host in lowercase, without a port or a wildcard",
                    entry.host.escape_debug()
                ));
            }
            if let Some(other) = hosts.insert(entry.host.as_str(), id) {
                return Err(format!(
                    "{key}.host: \"{}\" is also the host of forward_auth.apps.{other}",
                    entry.host
                ));
            }
            if let Some(name) = &entry.name {
                check_text(name, 1, 60).map_err(|rule| format!("{key}.name {rule}"))?;
            }
            if entry.resource().is_none() {
                return Err(format!(
                    "{key}: give exactly one of link, service and app, whose rule of [access] decides who gets in"
                ));
            }
            for skip in &entry.skip {
                let whole = skip.len() > 1 && skip.starts_with('/') && skip.ends_with('/');
                if !whole || ambiguous(skip) || skip.contains(['?', '#']) || reserved(skip) {
                    return Err(format!(
                        "{key}.skip: \"{}\" is not the start of a path, such as \"/api/\": it starts and ends with / and names something",
                        skip.escape_debug()
                    ));
                }
            }
        }
        Ok(())
    }

    /// Checks this section against the rest of the configuration: `config`,
    /// once every service is in it, and what `server` says.
    ///
    /// # Errors
    ///
    /// A sentence naming the first key that breaks a rule.
    pub fn check(&self, config: &Config, server: &Server) -> Result<(), String> {
        if server.open {
            return Err(
                "[forward_auth] needs auth.mode = \"token\" (or \"oidc\"): an open server knows nobody"
                    .to_string(),
            );
        }
        let Some(own) = server
            .public_url
            .and_then(|url| url.trim().strip_prefix("https://"))
        else {
            return Err(
                "[forward_auth] needs server.public_url, an https:// address: browsers are sent there to sign in"
                    .to_string(),
            );
        };
        if !server.trusts_a_proxy {
            return Err(
                "[forward_auth] needs server.trusted_proxies: only a proxy named there is answered"
                    .to_string(),
            );
        }
        let own = own.split(['/', ':']).next().unwrap_or_default();
        for (id, entry) in &self.apps {
            let key = format!("forward_auth.apps.{id}");
            if entry.host.eq_ignore_ascii_case(own) {
                return Err(format!(
                    "{key}.host: \"{}\" is this server's own address, which checks who signs in by itself",
                    entry.host
                ));
            }
            let missing = match entry.resource() {
                Some(Resource::Link(slug)) => {
                    (!config.apps.iter().any(|link| link_slug(&link.name) == slug))
                        .then(|| format!("{key}.link: no [[apps]] entry has the slug \"{slug}\""))
                }
                Some(Resource::Service(service)) => {
                    (!config.services.iter().any(|one| one.id == service))
                        .then(|| format!("{key}.service: no service \"{service}\""))
                }
                // Which apps are installed is not in the configuration, so
                // the rule itself is what must be there.
                Some(Resource::App(app, _)) => (!config.access.apps.contains_key(app)).then(|| {
                    format!("{key}.app: write who may open \"{app}\" in [access.apps.{app}]")
                }),
                Some(Resource::Television(_)) | None => {
                    Some(format!("{key}: give one of link, service and app"))
                }
            };
            if let Some(missing) = missing {
                return Err(missing);
            }
        }
        Ok(())
    }
}

fn valid_host(host: &str) -> bool {
    host.len() <= 253
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
}

#[cfg(test)]
mod tests;
