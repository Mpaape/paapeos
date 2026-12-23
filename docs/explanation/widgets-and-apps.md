# Widgets and apps

This page explains what a "widget" is in paapeOS, which layers it touches,
and how far an integration can go. It separates what a native adapter does from
what an installed app does since 0.10.

> Native adapters work as they did in 0.9. Installed apps, sections as data
> and the event bus arrived in 0.10.

## What a widget is

A **widget** is any integration that shows up in paapeOS:

- an app with an icon in a section,
- a card on the overview,
- a screen of its own, built from blocks,
- an action a person can press,
- a notification,
- an entry in search.

paapeOS calls the whole integration an **app**. There are two ways to build
one: a **native adapter** in Rust, or an **installed app** described by a
manifest.

## The layers

```
 shell        web pages · paapeos CLI · paapeos tui · MCP clients · native apps
              draw blocks, send commands, know no service
                 ▲  Screen / Block / Cell (JSON at /api/v1/ui/{module})
 apps         manifests: section, icon, levels, permissions (0.10)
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
| Apps | `paapeos-core::apps`, `paapeos-app::apps` | Since 0.10: a manifest that names a section, an icon, the levels and the permissions of an integration; installed, granted and audited. |
| Shell | `paapeos-web` (`render.rs`), `paapeos-cli` (text and TUI), any client of `/api/v1/` | Draws blocks. Never names a service. |

The rule that holds every layer together: **a front end never learns a
product**. The core turns data into blocks; the shell draws blocks.

## How a native widget works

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

Each level is something a widget can offer. The table says what a native
adapter gives, and what an installed app gives since 0.10
([app manifest](../reference/app-manifest.md)).

| Level | What a person sees | Native adapter | Installed app (0.10) |
|---|---|---|---|
| **Shortcut** | A tile with a name, an icon and a link, in a section. | `[[apps]]` (`name`, `url`, `category`), or a `[[services]]` entry with `category`. | Any entry kind; the tile is in its section's page (`/sections/{id}`). |
| **Health** | Up or down, kept as an event when it changes. | Every service with a `url` is probed (`health_path`), with a history. | `[health]`: path, expected status, interval; a change is a `health_changed` event. |
| **Overview card** | A card on the overview. | Only the kinds the core already watches. | Declared and served (`placement = "overview"`, one block); drawn on the overview by the visual shell, which comes next. |
| **Own screen in blocks** | Blocks in a section, or a screen of its own. | Inside an existing module, through a capability. | Widgets served by the app as blocks, read as untrusted data: in the section's page and at `/api/v1/apps/installed/{id}/screens/{widget}`. |
| **Audited actions** | Something that changes, confirmed and audited. | `restart_workload`. | Declared actions with typed parameters, run by an operator when granted, audited before and after the app is asked. |
| **Notifications** | A message when something changes. | Built-in events: health, what needs attention, actions, apps, tasks. | Declared events, read from the app; notify only those who subscribed, when the app was granted `notify`. |
| **Search** | Results for a query. | None. | Declared kinds; `paapeos app search` and `/api/v1/apps/search`. |
| **Agents (MCP)** | An agent reads the widget's data. | The module's MCP tool and the context document. | `installed_apps`, `events` and the apps' management tools. |

## Why native first

- **One trust boundary.** A native adapter is reviewed, compiled and tested
  with the rest. It cannot reach anything the core does not hand it.
- **One contract for every front end.** Blocks are already the stable
  surface ([ADR 3](../adr/0003-core-as-a-stable-api.md)). A widget that fills
  a capability shows up everywhere at once.
- **No silent failure.** A `Section` is ready, not configured or failed. A
  widget cannot show "nothing" when it really failed.

The cost: a new kind of data, a new screen or a new action needs Rust and a
release. Installed apps remove that cost for what lives outside the binary.

## Installed apps (0.10)

- **Sections are data.** A section is an id, names in three languages, an
  icon name and an order; the built-in ones are the modules, and
  `[[sections]]` adds more ([ADR 16](../adr/0016-sections-as-data.md)).
- **A manifest is a contract.** Versioned, closed and bounded, refused with
  the field at fault ([ADR 13](../adr/0013-app-manifest.md)).
- **Three entry kinds.** `http` (a program that speaks the app protocol),
  `link` (a tile and a health check) and `native` (an adapter of this
  build, placed in a section).
- **Permissions are granted, not taken.** An app asks to read capabilities,
  to have its actions run and to notify; the operator grants at install,
  nothing by default; the use cases enforce every grant, never the clients.
- **Life cycle.** Install, update, remove, enable and disable, each audited,
  from the API, the command line and MCP.
- **The app protocol.** The core asks; the app answers, with blocks it
  never controls the drawing of ([ADR 14](../adr/0014-app-protocol.md), with
  its threat model).
- **The event bus.** A typed, durable, bounded feed; the notification
  centre and the event stream follow it ([ADR 15](../adr/0015-event-bus.md)).

## Personal sections

A module about someone's own life (money, health, reading, news) is neither
a new built-in module nor an installed app: it is a **personal capability**
with a native adapter, shown by a section the owner declares with
`shows = "finance"`, to the readers that section names within its audience. Sensitive ones are
private by default and never reach the context for agents
([ADR 25](../adr/0025-personal-modules.md),
[how-to](../how-to/set-up-personal-sections.md)).

### Sections that show data of their own (ADR 26)

Four domains need data paapeOS reads itself, with no app to serve it: the
smart home, a person's messages, game libraries and study decks. They are
not modules (ADR 3 keeps that list closed). Each has a neutral port in the
core (`home`, `messages`, `games`, `study`), an adapter or the internal
database behind it, routes, MCP tools, a command and a tab in the terminal
interface, and a **declared section** whose id is the domain's shows its
screen before the apps placed there. Messages and study decks are their
person's alone, whatever the reader's role; what opens the house is
read-only unless the owner names it, and then each action is confirmed
([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)).

The screen contract does not change: a screen an app returns is the same
`Screen` the core builds, described in the [blocks reference](../reference/blocks.md).

## Where to go next

| You want to | Read |
|---|---|
| Build a widget now | [Build a native widget](../how-to/build-a-native-widget.md) |
| Add an adapter behind an existing port | [Your first adapter](../tutorials/first-adapter.md) |
| Know every block and cell | [Blocks reference](../reference/blocks.md) |
| Install an app | [Install your first app](../tutorials/install-an-app.md) |
| Build an app served over HTTP | [Build an app served over HTTP](../how-to/build-an-http-app.md) |
| Write an app in Rust from zero, on the SDK | [Write an app from zero](../how-to/write-an-app-from-zero.md) |
| Know the manifest and protocol | [App manifest and app protocol](../reference/app-manifest.md) |
| Understand capabilities and the registry | [Services and adapters](services-and-adapters.md) |
