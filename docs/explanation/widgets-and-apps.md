# Widgets and apps

This page explains what a "widget" is in paapeOS, which layers it touches,
and how far an integration can go. It separates what works in 0.9 from what
is planned for 0.10.

> **Two kinds of text on this page.**
> Sections marked **Works today (0.9)** describe code that ships.
> Sections marked **Draft, planned for 0.10** describe a specification that
> does not exist in the code yet. Do not build against them.

## What a widget is

A **widget** is any integration that shows up in paapeOS:

- an app with an icon in a section,
- a card on the overview,
- a screen of its own, built from blocks,
- an action a person can press,
- a notification,
- an entry in search.

paapeOS calls the whole integration an **app** once 0.10 ships. In 0.9 there
is one way to build one: a **native adapter** in Rust.

## The layers

```
 shell        web pages · paapeos CLI · paapeos tui · MCP clients · native apps
              draw blocks, send commands, know no service
                 ▲  Screen / Block / Cell (JSON at /api/v1/ui/{module})
 apps         (0.10) manifests: section, icon, levels, permissions
                 ▲
 core / API   use cases (paapeos-app), screens, registry, audit, roles
              knows capabilities, never products
                 ▲  ports: one trait per Capability (paapeos-core::ports)
 drivers      adapters (paapeos-providers): prometheus, plex, seerr, ...
              one file per kind of service, one entry in registry.rs
                 ▲
 services     what runs in your homelab, declared in [[services]]
```

| Layer | Crate or file | Job |
|---|---|---|
| Core and API | `paapeos-core`, `paapeos-app`, `paapeos-web` | Domain types, ports, use cases, screens in blocks, routes, MCP, roles, audit. |
| Drivers | `paapeos-providers` | Adapters. Each one fills one or more capabilities of the core. |
| Apps | none in 0.9 | Planned for 0.10: a manifest that names a section, an icon, the levels and the permissions of an integration. |
| Shell | `paapeos-web` (`render.rs`), `paapeos-cli` (text and TUI), any client of `/api/v1/` | Draws blocks. Never names a service. |

The rule that holds every layer together: **a front end never learns a
product**. The core turns data into blocks; the shell draws blocks.

## How a native widget works today (0.9)

**Works today (0.9).**

1. You write an adapter in `crates/paapeos-providers/src/<name>.rs`. It
   implements a port, a trait in `paapeos-core::ports`, such as
   `CheckProvider` or `RequestProvider`.
2. You add one `Adapter` entry to `ADAPTERS` in
   `crates/paapeos-providers/src/registry.rs`.
3. The owner adds a `[[services]]` block with `adapter = "<name>"`.
4. At start-up, `registry::build` turns each service into a `Plug`, then into
   `Providers`, the set of ports the use cases call.
5. Each module's use case (`paapeos_app::Service::media`, `::monitoring`,
   ...) asks its providers, each under a time limit, and wraps every answer in
   a `Section`: `ready`, `not_configured` or `failed`.
6. `paapeos_app::screens` turns the module's data into a `Screen` of blocks,
   translated.
7. Every front end gets the data for free: the web page, `/api/v1/<module>`,
   `/api/v1/ui/<module>`, the MCP tool of the module, `paapeos <module>`, the
   TUI and the context for agents.

When a port already fits your data, steps 1 to 3 are the whole job. When no
port fits, you add a **capability** to the core. That is a kernel change; the
guide [Build a native widget](../how-to/build-a-native-widget.md) shows one
end to end.

## Integration levels

Each level is something a widget can offer. The table says what exists in
0.9, how you get it, and what 0.10 plans.

| Level | What a person sees | Today (0.9) | Planned (0.10) |
|---|---|---|---|
| **Shortcut** | A tile with a name, a monogram and a link, grouped by category on the Apps screen. | Yes. `[[apps]]` (`name`, `url`, `category`), or a `[[services]]` entry with `category`. No code. | Declared in a manifest with `entry.kind = "link"` and an SVG icon. |
| **Health** | Up or down on the tile, on the Services map, with a sparkline of the last samples. | Yes. Every service with a `url` is probed (`health_path` sets the path). History is kept by the `HealthHistory` port. | `[health]` in the manifest: path, expected status, interval. |
| **Overview card** | A card under "needs attention" or a number in the overview hero. | Only for the kinds the core already watches: alerts, checks, machines, apps, agents, DNS, jobs, pools and disks. A new kind needs a change to `load_overview` and `screens::overview`. | A declared `overview` widget with a block type and a rule for when it needs attention. |
| **Own screen in blocks** | A block, or a screen, built from `hero`, `table`, `cards` and `notice`. | Yes, inside an existing module, through a capability. A module of its own is a larger kernel change (see the how-to). | Apps get a section and screens of their own, served by the app as `Screen` JSON. |
| **Audited actions** | A button that changes something, behind a confirmation. | One action: `restart_workload`. A new action is a kernel change: a `Command` variant, a use case that checks the role and writes the audit log, a route and a front-end case. | Declared actions, each with a required role, a confirmation text and an audit name, carried out by the app through the core. |
| **Notifications** | A message when something changes. | No. paapeOS has no event bus and sends nothing. | Events declared in the manifest, delivered on a bus, with per-person opt-in. |
| **Search** | The widget's items in a global search. | No global search. The TUI has a line filter (`/`) over the current screen. | Declared search providers that answer a query with typed results. |
| **Agents (MCP)** | An agent reads the widget's data. | Yes, through the module's MCP tool and the context document. | Per-app tools, generated from the manifest. |

## Why native first

- **One trust boundary.** A native adapter is reviewed, compiled and tested
  with the rest. It cannot reach anything the core does not hand it.
- **One contract for every front end.** Blocks are already the stable
  surface ([ADR 3](../adr/0003-core-as-a-stable-api.md)). A widget that fills
  a capability shows up everywhere at once.
- **No silent failure.** A `Section` is ready, not configured or failed. A
  widget cannot show "nothing" when it really failed.

The cost: a new kind of data, a new screen or a new action needs Rust and a
release. 0.10 targets that cost.

## What 0.10 adds

**Draft, planned for 0.10.** Nothing below exists in the code.

- **Sections and apps by manifest.** Each app ships a TOML manifest: id,
  names per language, version, section, SVG icon, entry point, the
  capabilities it asks for, the levels it offers, its widgets, actions,
  events and search. Specification:
  [Widget manifest](../reference/widget-manifest.md).
- **Three entry kinds.** `native` (an adapter compiled in, as today),
  `http` (an app that speaks the paapeOS app protocol over HTTP) and `link`
  (a shortcut with a health check).
- **Permissions by capability.** An app asks for capabilities. The owner
  grants them at install time. The core refuses everything else.
- **Life cycle.** Install, update and remove, each recorded in the audit
  log.
- **Event bus.** Apps publish events; the core turns some into
  notifications.
- **The paapeOS app protocol.** An HTTP app serves its manifest at
  `/.well-known/paapeos/manifest`, its screens as `Screen` JSON, and accepts
  actions that the core has already checked and audited.

The screen contract does not change in 0.10. A screen an HTTP app returns is
the same `Screen` the core builds today, described in the
[blocks reference](../reference/blocks.md).

## Where to go next

| You want to | Read |
|---|---|
| Build a widget now | [Build a native widget](../how-to/build-a-native-widget.md) |
| Add an adapter behind an existing port | [Your first adapter](../tutorials/first-adapter.md) |
| Know every block and cell | [Blocks reference](../reference/blocks.md) |
| Prepare for 0.10 | [Widget manifest (draft)](../reference/widget-manifest.md) |
| Understand capabilities and the registry | [Services and adapters](services-and-adapters.md) |
