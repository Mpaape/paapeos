//! The route catalog: every route the server answers is declared here, once.
//! The router is built from it, `/api/v1/routes` serves it, and the context
//! for agents lists it, so the three cannot drift apart.

use crate::controllers::{actions, api, device, mcp, pages, session, system};
use crate::Shared;
use axum::routing::{delete, get, post, MethodRouter};
use paapeos_core::model::Module;
use serde_json::{json, Value};

/// What a route is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An HTML page for people.
    Page,
    /// JSON (or Markdown) for clients and agents; one route carries out an action.
    Api,
    /// The Model Context Protocol endpoint.
    Mcp,
    /// What the server needs for itself.
    System,
}

impl Kind {
    /// The name `/api/v1/routes` uses for it: `page`, `api`, `mcp` or `system`.
    pub fn slug(self) -> &'static str {
        match self {
            Kind::Page => "page",
            Kind::Api => "api",
            Kind::Mcp => "mcp",
            Kind::System => "system",
        }
    }
}

/// Who may call a route. See `docs/reference/api.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Anyone, in every mode: the liveness probe, the interface's files,
    /// signing in, and the reader's preferences.
    Public,
    /// Anyone in open mode; a token or a session in token mode.
    Read,
    /// A token or a session in every mode. The action itself checks the role.
    Act,
}

impl Access {
    /// The name `/api/v1/routes` uses for it: `public`, `read` or `act`.
    pub fn slug(self) -> &'static str {
        match self {
            Access::Public => "public",
            Access::Read => "read",
            Access::Act => "act",
        }
    }
}

/// One entry of the catalog.
pub struct Route {
    /// The HTTP method, such as `"GET"`.
    pub method: &'static str,
    /// The path, in axum's syntax (`/api/v1/ui/{module}`).
    pub path: &'static str,
    /// What the route is for.
    pub kind: Kind,
    /// Who may call it.
    pub access: Access,
    /// One line on what it answers.
    pub summary: &'static str,
    pub(crate) handler: fn() -> MethodRouter<Shared>,
}

impl Route {
    const fn with(self, access: Access) -> Route {
        Route { access, ..self }
    }
}

/// A route; system routes are public, the others need read access.
const fn route(
    method: &'static str,
    path: &'static str,
    kind: Kind,
    summary: &'static str,
    handler: fn() -> MethodRouter<Shared>,
) -> Route {
    let access = match kind {
        Kind::System => Access::Public,
        _ => Access::Read,
    };
    Route {
        method,
        path,
        kind,
        access,
        summary,
        handler,
    }
}

/// The address of a module's page. Routes are a concern of this crate, not of
/// the kernel, which only knows modules by their slug.
pub fn page_path(module: Module) -> &'static str {
    match module {
        Module::Overview => "/",
        Module::Apps => "/apps",
        Module::Media => "/media",
        Module::Code => "/code",
        Module::Agents => "/agents",
        Module::Network => "/network",
        Module::Infra => "/infra",
        Module::Storage => "/storage",
        Module::Monitoring => "/monitoring",
        Module::Ml => "/ml",
        Module::Vault => "/vault",
        Module::Services => "/services",
    }
}

/// Every route the server answers, in the order they are listed.
///
/// # Examples
///
/// ```
/// use paapeos_web::routes::{catalog, Access};
///
/// let routes = catalog();
/// let health = routes.iter().find(|route| route.path == "/healthz").unwrap();
/// assert_eq!(health.access, Access::Public);
/// ```
pub fn catalog() -> Vec<Route> {
    use Kind::{Api, Mcp, Page, System};
    vec![
        route(
            "GET",
            "/",
            Page,
            "Overview: overall health and what needs attention",
            || get(pages::overview),
        ),
        route(
            "GET",
            "/apps",
            Page,
            "Every web app, with whether it answers",
            || get(pages::apps),
        ),
        route(
            "GET",
            "/media",
            Page,
            "Media libraries and what is playing",
            || get(pages::media),
        ),
        route(
            "GET",
            "/code",
            Page,
            "Repositories on the code host",
            || get(pages::code),
        ),
        route(
            "GET",
            "/agents",
            Page,
            "AI agents and the workloads that run them",
            || get(pages::agents),
        ),
        route(
            "GET",
            "/infra",
            Page,
            "Machines, cluster nodes and workloads",
            || get(pages::infra),
        ),
        route(
            "GET",
            "/storage",
            Page,
            "Filesystems and replicated volumes",
            || get(pages::storage),
        ),
        route(
            "GET",
            "/network",
            Page,
            "Every name, as each DNS server resolves it",
            || get(pages::network),
        ),
        route(
            "GET",
            "/monitoring",
            Page,
            "Firing alerts and health checks",
            || get(pages::monitoring),
        ),
        route("GET", "/ml", Page, "Models served and published", || {
            get(pages::machine_learning)
        }),
        route(
            "GET",
            "/vault",
            Page,
            "Whether the password vault answers",
            || get(pages::vault),
        ),
        route(
            "GET",
            "/services",
            Page,
            "The service map: every registered service, what it feeds and whether it answers",
            || get(pages::services),
        ),
        route(
            "GET",
            "/lang/{code}",
            Page,
            "Choose the interface language (en, es, pt) and go back",
            || get(pages::set_lang),
        )
        .with(Access::Public),
        route(
            "GET",
            "/theme/{mode}",
            Page,
            "Choose the theme (auto, light, dark) and go back",
            || get(pages::set_theme),
        )
        .with(Access::Public),
        route(
            "GET",
            "/refresh/{state}",
            Page,
            "Turn the automatic refresh of pages on or off for this browser, and go back",
            || get(pages::set_refresh),
        )
        .with(Access::Public),
        route(
            "GET",
            "/login",
            Page,
            "Sign in: exchange an API token for a browser session",
            || get(session::login_page),
        )
        .with(Access::Public),
        route(
            "POST",
            "/login",
            Page,
            "Sign in form (token, next, remember): sets an HttpOnly session cookie",
            || post(session::login),
        )
        .with(Access::Public),
        route(
            "POST",
            "/logout",
            Page,
            "Sign out form (csrf): closes the session",
            || post(session::logout),
        )
        .with(Access::Act),
        route(
            "GET",
            "/sessions",
            Page,
            "Devices: the signed-in sessions the caller may see, to sign out or revoke",
            || get(session::sessions_page),
        )
        .with(Access::Act),
        route(
            "POST",
            "/sessions/revoke",
            Page,
            "Revoke button of the Devices page (id, csrf); audited",
            || post(session::form_revoke),
        )
        .with(Access::Act),
        route(
            "GET",
            "/login/device",
            Page,
            "Sign in from another device: the code and QR code to approve, looked at again until approved",
            || get(device::waiting_page),
        )
        .with(Access::Public),
        route(
            "POST",
            "/login/device",
            Page,
            "Ask for a code to be approved from a signed-in device; same site only",
            || post(device::start),
        )
        .with(Access::Public),
        route(
            "GET",
            "/device",
            Page,
            "Approve a device (code): shows what asks to sign in; changes nothing",
            || get(device::approve_page),
        )
        .with(Access::Act),
        route(
            "POST",
            "/device",
            Page,
            "Approve or deny a device (code, role, decision, csrf; token to grant operator, remember for a browser); audited",
            || post(device::decide),
        )
        .with(Access::Act),
        route(
            "POST",
            "/actions/restart",
            Page,
            "Restart button of the Infra page (namespace, kind, name, csrf); audited",
            || post(actions::form_restart),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/context",
            Api,
            "Markdown for agents: the owner's notes, then the live state of every module",
            || get(api::api_context),
        ),
        route(
            "GET",
            "/context.md",
            Api,
            "Same document as /api/v1/context",
            || get(api::api_context),
        ),
        route("GET", "/api/v1/routes", Api, "This catalog", || {
            get(api::api_routes)
        }),
        route(
            "GET",
            "/api/v1/version",
            Api,
            "Server name and version",
            || get(api::api_version),
        )
        .with(Access::Public),
        route(
            "GET",
            "/api/v1/whoami",
            Api,
            "Who the caller is: the access mode, and the token's name and role",
            || get(api::api_whoami),
        ),
        route(
            "POST",
            "/api/v1/device/code",
            Api,
            "Ask to sign in from another device (RFC 8628, form: device_name): device code, user code, approval link, QR code",
            || post(device::api_code),
        )
        .with(Access::Public),
        route(
            "POST",
            "/api/v1/device/token",
            Api,
            "Collect an approved device's credential (RFC 8628, form: grant_type, device_code); errors as RFC 6749",
            || post(device::api_token),
        )
        .with(Access::Public),
        route(
            "GET",
            "/api/v1/sessions",
            Api,
            "Signed-in sessions: all for an operator, the caller's token's otherwise; never a secret",
            || get(session::api_sessions),
        )
        .with(Access::Act),
        route(
            "DELETE",
            "/api/v1/sessions/{id}",
            Api,
            "Revoke one session the caller may see; audited",
            || delete(session::api_revoke),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/audit",
            Api,
            "The audit log, newest first (?limit=, at most 1000): who did what, when, and how it ended",
            || get(api::api_audit),
        ),
        route(
            "GET",
            "/api/v1/history/{service}",
            Api,
            "One service's health samples, newest first (?limit=, at most 10000)",
            || get(api::api_history),
        ),
        route(
            "POST",
            "/api/v1/actions/restart",
            Api,
            "Rolling restart of a workload ({namespace, kind, name}); operator only, audited",
            || post(actions::api_restart),
        )
        .with(Access::Act),
        route(
            "GET",
            "/api/v1/overview",
            Api,
            "Overall health and the list of what needs attention",
            || get(api::api_overview),
        ),
        route(
            "GET",
            "/api/v1/apps",
            Api,
            "Apps with URL, source and health",
            || get(api::api_apps),
        ),
        route(
            "GET",
            "/api/v1/media",
            Api,
            "Media servers: libraries and current playback",
            || get(api::api_media),
        ),
        route(
            "GET",
            "/api/v1/code",
            Api,
            "Code hosts and their repositories",
            || get(api::api_code),
        ),
        route(
            "GET",
            "/api/v1/agents",
            Api,
            "Agents with workload and health",
            || get(api::api_agents),
        ),
        route(
            "GET",
            "/api/v1/infra",
            Api,
            "Machines, cluster nodes, workloads",
            || get(api::api_infra),
        ),
        route(
            "GET",
            "/api/v1/storage",
            Api,
            "Filesystems and replicated volumes",
            || get(api::api_storage),
        ),
        route(
            "GET",
            "/api/v1/network",
            Api,
            "DNS servers and how each resolves every name",
            || get(api::api_network),
        ),
        route(
            "GET",
            "/api/v1/monitoring",
            Api,
            "Firing alerts and health checks",
            || get(api::api_monitoring),
        ),
        route(
            "GET",
            "/api/v1/ml",
            Api,
            "Model sources and their models",
            || get(api::api_machine_learning),
        ),
        route(
            "GET",
            "/api/v1/vault",
            Api,
            "Vault status; never secrets",
            || get(api::api_vault),
        ),
        route(
            "GET",
            "/api/v1/services",
            Api,
            "Registered services: adapter, capabilities, modules fed, where each runs, health",
            || get(api::api_services),
        ),
        route(
            "GET",
            "/api/v1/inventory",
            Api,
            "Machines and devices as the owner declared them: address, role, hardware, how to reach each",
            || get(api::api_inventory),
        ),
        route(
            "GET",
            "/api/v1/adapters",
            Api,
            "Kinds of service this build can talk to, with the options each accepts",
            || get(api::api_adapters),
        ),
        route(
            "GET",
            "/api/v1/ui/{module}",
            Api,
            "One module's screen as generic blocks, translated (Accept-Language): for any front end",
            || get(api::api_ui),
        ),
        route(
            "POST",
            "/mcp",
            Mcp,
            "Model Context Protocol over HTTP: one JSON-RPC message per request",
            || post(mcp::post),
        ),
        route("GET", "/healthz", System, "Liveness probe", || {
            get(system::healthz)
        }),
        route(
            "GET",
            "/assets/{file}",
            System,
            "Files of the web interface: app.css, pwa.js, icon.svg and the app icons",
            || get(system::asset),
        ),
        route(
            "GET",
            "/manifest.webmanifest",
            System,
            "Web app manifest, to install the interface as an app",
            || get(system::manifest),
        ),
        route(
            "GET",
            "/sw.js",
            System,
            "Service worker: keeps the offline page and the interface's files, never data",
            || get(system::service_worker),
        ),
        route(
            "GET",
            "/offline",
            System,
            "What the installed app shows when the server cannot be reached",
            || get(pages::offline),
        ),
    ]
}

/// The catalog as `/api/v1/routes` serves it: a list of objects with
/// `method`, `path`, `kind`, `access` and `summary`.
pub fn as_json() -> Value {
    catalog()
        .iter()
        .map(|route| {
            json!({
                "method": route.method,
                "path": route.path,
                "kind": route.kind.slug(),
                "access": route.access.slug(),
                "summary": route.summary,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_module_has_its_own_page_in_the_catalog() {
        let pages: Vec<&str> = catalog()
            .iter()
            .filter(|route| route.kind == Kind::Page)
            .map(|route| route.path)
            .collect();
        let mut paths: Vec<&str> = Module::ALL.iter().map(|m| page_path(*m)).collect();
        for path in &paths {
            assert!(pages.contains(path), "{path} is not a page route");
        }
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), Module::ALL.len());
    }
}
