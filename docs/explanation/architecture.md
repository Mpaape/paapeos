# Architecture

paapeOS is a small hexagonal application ("ports and adapters"): a kernel
with the domain and its ports in the middle, adapters around it, and one
composition root that wires them together at start-up. This page explains
the layers, the rule that keeps the data honest, and where a change belongs.

## The hexagon

```mermaid
flowchart LR
    subgraph inbound["Inbound adapters (front ends)"]
        web["paapeos-web<br/>pages · JSON API · MCP"]
        cli["paapeos-cli<br/>command line · TUI"]
        client["paapeos-client<br/>typed HTTP client"]
        agent["paapeos-agent<br/>machine agent"]
    end

    subgraph kernel["Kernel"]
        app["paapeos-app<br/>use cases · screens"]
        core["paapeos-core<br/>domain: model · ports · api · config<br/>presentation: ui · i18n · format"]
    end

    subgraph outbound["Outbound adapters"]
        providers["paapeos-providers<br/>Prometheus · Alertmanager · Gatus · Kubernetes<br/>Vaultwarden · Forgejo · Plex · *arr · models · DNS · web"]
        store["paapeos-store<br/>audit log · health history · pool (redb)"]
    end

    paaped(["paaped<br/>composition root"])

    people["browser · phone · TV"] --> web
    agents["AI agents"] --> web
    cli --> client -- HTTP --> web
    agent --> client
    agent --> tasks[("a pool machine's tasks")]
    web --> app --> core
    providers -. implements ports .-> core
    store -. implements ports .-> core
    providers --> services[("your services")]
    paaped --> web & app & providers & store
```

Arrows point the way dependencies go. Nothing points out of the kernel: the
core depends on no other crate of the workspace, and the app crate only on
the core.

| Crate | Role | Depends on |
|---|---|---|
| `paapeos-core` | The contract every client uses. Domain: model, ports, service registry types, the aggregates of the JSON API (`api`), the kernel's part of the configuration. Presentation (`presentation::{ui, i18n, format}`): screen blocks, translations, formatting. No I/O. | nothing internal |
| `paapeos-app` | Use cases. Calls ports concurrently with a time limit, reuses each module's data for a few seconds, and builds every screen as blocks (`screens`). | core |
| `paapeos-providers` | Outbound adapters, one module per kind of service, and the registry that builds them from `[[services]]`. Reads `[http]`, and migrates the deprecated `[providers]` section. | core |
| `paapeos-store` | paapeOS's own state: the audit log, the health history, a day and a month of a few numbers, the browser sessions, the machine pool's machines, tasks, attempts and output, the installed apps and their manifests, the event log, notifications, and small key-value state, in one redb file or in memory. Reads `[state]`. | core |
| `paapeos-web` | Inbound adapter. A route catalog with each route's access rule, controllers (pages, JSON API, MCP, sign-in, actions, system), API tokens and sessions, one renderer of screen blocks. Reads `[server]` and `[auth]`. | core, app |
| `paaped` | The composition root: splits the configuration file between the layers, builds the configured adapters and the store, serves. | all |
| `paapeos-client` | A typed HTTP client of the JSON API and the MCP endpoint, for Rust front ends. Reads answers into the server's own types, all from `paapeos-core` (`model`, `api`, `presentation::ui`). | core |
| `paapeos-cli` | The `paapeos` command: a command line and a terminal interface over `paapeos-client`. Draws screen blocks as text. | client, core |
| `paapeos-agent` | The `paapeos-agent` command, run on every machine of the pool: joins it, sends heartbeats, takes the attempts the scheduler places there, runs them (a process, or a container through Podman or Docker) and reports them. Only connects out ([the pool and its scheduler](pool-and-scheduler.md)). | client, core |

`paapeos-web` and `paapeos-app` never name a concrete adapter, and
`paapeos-providers` knows nothing about HTTP serving or HTML. Inside
`paapeos-core`, the domain never uses `presentation`, and nothing in the
core knows about routes, HTTP headers or product names
([ADR 3](../adr/0003-core-as-a-stable-api.md)).

## A request, end to end

```mermaid
sequenceDiagram
    participant B as Browser
    participant W as paapeos-web
    participant A as paapeos-app (Service)
    participant P as Adapters (ports)
    B->>W: GET /infra
    W->>W: identify caller, check the route's access rule
    W->>A: screen(Infra, language, caller)
    A->>A: reuse data younger than 10 s, else load
    par concurrently, each with a time limit
        A->>P: MachineProvider::machines()
        A->>P: ClusterProvider::nodes(), workloads(), jobs()
    end
    P-->>A: Ok(data) or Err(reason)
    A->>A: each answer becomes a Section; build the screen as blocks
    A-->>W: Screen { title, blocks }
    W-->>B: HTML (render.rs)
```

`GET /api/v1/infra` takes the same path and returns the aggregate as JSON;
`GET /api/v1/ui/infra` returns the blocks; the MCP tool `infra` returns the
same JSON as the API. One load serves them all.

## The rule that keeps it honest

Every piece of data on a screen is a `Section<T>`:

- `NotConfigured`: no service was configured for it.
- `Ready(T)`: what the service returned.
- `Failed(Failure)`: the service's error: its kind (`timeout`, `unauthorized`, `unreachable`...) and a sentence for people.

There is no fourth state and no default value. A front end cannot draw a
number that no service supplied, and an unreachable service is itself
something that needs attention, never a green screen.

## What is kept of the numbers

The screens show what a service reported now. So that a figure can also show
the day before, the last day and the last month, the server keeps a few of the
numbers it reads (the `MeasureHistory` port, ADR 88): a machine's processor,
memory and root filesystem, a pool's space used, a disk's temperature and how
long a passing check took to answer.

The round that samples health and what needs attention records them; nothing
is asked of a service for this. Each series is two rings of fixed size, 96
quarters of an hour and 32 days (from midnight UTC), and a slot holds the mean
of what it got. A slot with no reading is unknown, never zero. A series is
kept under the source that said it, so whoever does not see the source does
not see its numbers.

The cost does not grow with time: 524 bytes a series, so about 138 KB for 50
machines, 4 pools and 60 checks, and at most 512 series (a new one past that is
not kept). A series with no reading for 35 days is forgotten. `[state]
history_days = 0` keeps none of them, and without `[state] path` they live in
memory and are lost on restart. A metrics provider, where one is configured,
is asked for its own series as before.

## Where a change belongs

**A service of a kind paapeOS knows:** one `[[services]]` block in the
configuration; nothing is compiled. See
[add a service](../how-to/add-a-service.md).

**A new kind of service (an adapter):** a module in `paapeos-providers` that
implements an existing port, with its parsing in pure functions and tests,
and one entry in `registry::ADAPTERS`. No screen, route or front end changes.
See [the first adapter tutorial](../tutorials/first-adapter.md).

**A new kind of data (a capability):** a port in `paapeos-core::ports`, a
variant of `Capability`, a field in `Plug` and `Providers`, a use case in
`paapeos-app`, and its blocks in `paapeos-app::screens`. Front ends still do
not change, because they draw blocks.

**A new module (a screen):**

1. a variant of `Module` and its text key (`presentation::i18n::TextKey`);
2. its aggregate and use case in `paapeos-app`, and its arm in
   `Service::screen`;
3. its screen in `paapeos-app::screens`, built from generic blocks;
4. in `paapeos-web`: its page path (`routes::page_path`), a page route and a
   JSON route in the catalog with their controllers (one line each, no
   logic), and an MCP tool;
5. its command in `paapeos-cli` and its row in `parity::ROUTES`;
6. its texts in the three files of `locales/`;
7. its rows in [the API reference](../reference/api.md) and
   [the MCP reference](../reference/mcp.md).

The web layer has no module-specific view: one renderer (`render.rs`) draws
every screen. Tests fail when a route has no command, when a reference page
misses a route or a tool, or when a text key is missing in a language.

## Access and actions

The `identify` middleware of `paapeos-web` finds the caller (a bearer token:
a configured token, a device credential, or a machine's credential when the
pool is on; else a session cookie), and each route's guard applies its rule
from the catalog: `public`, `read` (anyone in open mode, a person signed in
in token mode), `act` (a person signed in) or `machine` (a machine of the
pool, about itself). Sessions are records in the state store, behind the
`SessionStore` port, and only a person (viewer or operator) ever holds one.
Whether the caller may carry out an action is decided by the use case in
`paapeos-app`, which also writes the audit log; the web layer never calls a
write port itself. See [the security model](security.md),
[ADR 4](../adr/0004-actions-with-tokens-and-audit.md),
[ADR 10](../adr/0010-agent-protocol.md) and
[ADR 12](../adr/0012-remembered-devices.md).

## Interface

Pages are rendered on the server: the same HTML works on a phone, a desktop
and a TV browser. The only scripts are the service worker that makes the
interface installable and the small script that registers it and shows the
copy buttons ([ADR 5](../adr/0005-installable-app-and-service-worker.md),
[ADR 11](../adr/0011-copy-buttons.md)); every page works without them. Pages refresh on a timer that each reader can turn off;
a page whose data takes longer than `[server] deadline_seconds` says it is
still loading and asks again, while the load finishes in the background.

The look is one stylesheet of design tokens (CSS custom properties) with a
light and a dark theme, system fonts and inline SVG icons; phones get a
bottom tab bar and tables that become cards. See
`crates/paapeos-web/assets/app.css` and [UI in blocks](ui-blocks.md).

## Modular services

A service can combine an existing project with a custom application.
Its integration depends on the capabilities it exposes. For example, an
existing library can own the books while a separate app keeps a reading
log. Each owns its own records. A reader can replace the library behind a
compatible adapter without changing the log or the layout of the portal.

Choose the smallest integration that serves the person.

- A link opens an existing interface. Its health check can tell the portal
  whether it answers.
- An adapter maps an existing API to a shared capability. A custom app can
  also use the [app protocol](../adr/0014-app-protocol.md) to supply its
  own screens, events and actions under explicit grants.
- Hosting and managing the underlying service are separate operations.
  Registering its manifest alone does not deploy a workload or back up its
  data. Only offer management actions the environment actually supports.

Clients use the same contracts and can offer different subsets. A TV can
put playback first while a desktop also offers service administration.
Access checks belong on the server regardless of which controls are shown.

## Apps and events

Installed apps are use cases too (`paapeos_app::apps`): an operator
installs, updates, removes, enables and disables them, each audited; their
grants are enforced there; what an app sends over the app protocol
(`paapeos_providers::app_protocol`, behind the `AppClient` port) is read as
untrusted data. Built-in modules and apps publish typed events on a bus
(`paapeos_app::events::Bus`, the `EventSink` port) over a durable log in the
store; the notification centre and the event stream follow that log from
their own cursors. Sections are data: the built-in modules plus
`[[sections]]`. See [widgets and apps](widgets-and-apps.md) and ADR 13 to
ADR 16.

## Decisions

Every structural decision, with its context and consequences, is an
[architecture decision record](../adr/README.md).
