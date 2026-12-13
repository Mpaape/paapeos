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
                 │ paapeos-core     model · ports (traits) · config · i18n   │
                 │      ▲                                                    │
                 │      │ implements                                         │
                 │ paapeos-providers  Prometheus · Alertmanager · Gatus ·    │──▶ your services
                 │                    Kubernetes · Vaultwarden · models      │
                 └───────────────────────────────────────────────────────────┘
```

| Crate | Role | Depends on |
|---|---|---|
| `paapeos-core` | Domain model, the ports, the configuration schema, translations. No I/O. | nothing internal |
| `paapeos-app` | Use cases. Calls ports concurrently with a time limit and returns what a screen shows. | core |
| `paapeos-providers` | Outbound adapters. One module per external service. | core |
| `paapeos-web` | Inbound adapter. Renders use-case results as HTML or JSON. | core, app |
| `paaped` | Reads the configuration, builds the configured providers, serves. | all |

`paapeos-web` and `paapeos-app` never name a concrete provider, and `paapeos-providers` knows nothing about HTTP serving or HTML.

## The rule that keeps it honest

Every piece of data on a screen is a `Section<T>`:

- `NotConfigured`: no provider was configured for it.
- `Ready(T)`: what the provider returned.
- `Failed(String)`: the provider's error.

There is no fourth state and no default value. A view cannot render a number that no provider supplied.

## Adding a provider

1. If an existing port fits (for example `CheckProvider` for another health-check tool), implement it in a new module of `paapeos-providers`. Otherwise add a port to `paapeos-core::ports` first.
2. Keep parsing in a pure function that takes the response body, and test it with a small fixture.
3. Add its settings to `paapeos-core::config` and to `config.example.toml` (a test parses that file).
4. Build it in `paaped::build_providers`.

## Adding a module

Add the variant to `Module`, a use case to `paapeos-app`, a view and two routes (page and JSON) to `paapeos-web`, and the navigation text to the three files in `locales/`. Tests fail if a text key used by a view is missing in any language.

## Interface

Pages are rendered on the server. There is no client-side script: the same HTML works on a phone, a desktop and a TV browser, and the content security policy forbids scripts entirely. Pages refresh on a timer set in the configuration.

Native clients (desktop, mobile, TV) are meant to consume `/api/v1/`, which returns exactly what the pages render.

## Decisions

See [docs/adr](adr/).
