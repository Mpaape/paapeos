# Architecture

paapeOS is a small hexagonal application: a domain with ports in the middle, adapters around it.

```
                 ┌──────────────── paaped (composition root) ────────────────┐
 browser / TV ──▶│ paapeos-web      HTML pages and the JSON API              │
 native client ─▶│      │                                                    │
                 │      ▼                                                    │
                 │ paapeos-app      use cases: one per module                │
                 │      │                                                    │
                 │      ▼                                                    │
                 │ paapeos-core     domain: model · ports · config           │
                 │                  presentation: screens · i18n · format    │
                 │      ▲                                                    │
                 │      │ implements                                         │
                 │ paapeos-providers  Prometheus · Alertmanager · Gatus ·    │──▶ your services
                 │                    Kubernetes · Vaultwarden · models      │
                 └───────────────────────────────────────────────────────────┘
```

| Crate | Role | Depends on |
|---|---|---|
| `paapeos-core` | The contract every client uses. Domain: model, ports, service registry types, the kernel's part of the configuration. Presentation (`presentation::{ui, i18n, format}`): screen blocks, translations, formatting. No I/O. | nothing internal |
| `paapeos-app` | Use cases. Calls ports concurrently with a time limit and returns what a screen shows. | core |
| `paapeos-providers` | Outbound adapters. One module per external service. Reads `[http]`, and migrates the deprecated `[providers]` section into services. | core |
| `paapeos-web` | Inbound adapter. A route catalog, controllers (pages, JSON API, MCP, system) and views. Reads `[server]`. | core, app |
| `paaped` | Splits the configuration file between the layers, builds the configured providers, serves. | all |

`paapeos-web` and `paapeos-app` never name a concrete provider, and `paapeos-providers` knows nothing about HTTP serving or HTML. Inside `paapeos-core`, the domain never uses `presentation`, and nothing in the core knows about routes, HTTP headers or product names ([ADR 3](adr/0003-core-as-a-stable-api.md)).

## The rule that keeps it honest

Every piece of data on a screen is a `Section<T>`:

- `NotConfigured`: no provider was configured for it.
- `Ready(T)`: what the provider returned.
- `Failed(String)`: the provider's error.

There is no fourth state and no default value. A view cannot render a number that no provider supplied.

## Adding a provider

1. If an existing port fits (for example `CheckProvider` for another health-check tool), implement it in a new module of `paapeos-providers`. Otherwise add a port to `paapeos-core::ports` first.
2. Keep parsing in a pure function that takes the response body, and test it with a small fixture.
3. Read its settings from the service's `options` (see `ServiceEntry`), and document them in `config.example.toml` (a test parses that file).
4. Add one entry to `ADAPTERS` in `paapeos-providers::registry`.

## Adding a module

Add the variant to `Module` and its translation key to `presentation::i18n::TextKey`, a use case to `paapeos-app`, two controllers (page and JSON), their two lines in the route catalog and the page path (`routes.rs`) to `paapeos-web`, an MCP tool, and the navigation text to the three files in `locales/`. Tests fail if a text key used by a view is missing in any language.

## Interface

Pages are rendered on the server. There is no client-side script: the same HTML works on a phone, a desktop and a TV browser, and the content security policy forbids scripts entirely. Pages refresh on a timer set in the configuration.

Native clients (desktop, mobile, TV) are meant to consume `/api/v1/`, which returns exactly what the pages render. AI agents use `/api/v1/context` and the MCP endpoint at `/mcp`. See [api.md](api.md).

How services, adapters, capabilities and screens fit together, and what to touch to add each, is in [services.md](services.md).

## Decisions

See [docs/adr](adr/).
