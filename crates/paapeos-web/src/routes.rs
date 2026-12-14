//! The route catalog: every route the server answers is declared here, once.
//! The router is built from it, `/api/v1/routes` serves it, and the context
//! for agents lists it, so the three cannot drift apart.

use crate::controllers::{api, mcp, pages, system};
use crate::Shared;
use axum::routing::{get, post, MethodRouter};
use paapeos_core::model::Module;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An HTML page for people.
    Page,
    /// Read-only JSON (or Markdown) for clients and agents.
    Api,
    /// The Model Context Protocol endpoint.
    Mcp,
    /// What the server needs for itself.
    System,
}

impl Kind {
    pub fn slug(self) -> &'static str {
        match self {
            Kind::Page => "page",
            Kind::Api => "api",
            Kind::Mcp => "mcp",
            Kind::System => "system",
        }
    }
}

pub struct Route {
    pub method: &'static str,
    pub path: &'static str,
    pub kind: Kind,
    pub summary: &'static str,
    pub(crate) handler: fn() -> MethodRouter<Shared>,
}

const fn route(
    method: &'static str,
    path: &'static str,
    kind: Kind,
    summary: &'static str,
    handler: fn() -> MethodRouter<Shared>,
) -> Route {
    Route {
        method,
        path,
        kind,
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
        ),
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
        ),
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
        route("GET", "/assets/app.css", System, "Stylesheet", || {
            get(system::stylesheet)
        }),
    ]
}

pub fn as_json() -> Value {
    catalog()
        .iter()
        .map(|route| {
            json!({
                "method": route.method,
                "path": route.path,
                "kind": route.kind.slug(),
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
