# Services and adapters: how paapeOS grows

paapeOS is a kernel and a registry. The kernel is the Rust code that knows what a homelab *has* (machines, alerts, repositories, media libraries, models). The registry is the list of the services of one particular homelab. Growing means adding to the registry, not changing the kernel.

## The three layers

```
 front ends          web pages · phone · TV · desktop · AI agents
                     draw blocks, call the API, know no service
        ▲  screens (blocks) · JSON · MCP
 kernel              use cases · screens · service registry
                     knows capabilities, not products
        ▲  ports (one trait per capability)
 adapters            prometheus · kubernetes · plex · forgejo · hf-hub · web · ...
                     one file per kind of service
        ▲
 your services       declared in the configuration file
```

- **A capability** is something a service can give: `machines`, `alerts`, `checks`, `cluster`, `volumes`, `models`, `vault`, `code`, `media`, `downloads`, `wanted`, `requests`, `indexers`, `subtitles`, `bandwidth`, `speed_tests`. Each one is a trait in `paapeos-core::ports`. The Networking screen also probes the ports and health checks declared in `[networking]` itself, without a service.
- **An adapter** is the code that gets one or more capabilities out of one kind of service. All of them are listed in one table, `crates/paapeos-providers/src/registry.rs`, and described with their options in [the adapter reference](../reference/adapters.md).
- **A service** is one entry in your configuration: an id, an adapter and an address.
- **A module** is a screen. It shows capabilities, whoever provides them: the Media screen has no idea whether the libraries come from Plex or from something else.

Seen from the house, a module is more than its screen: it is a neutral API, with its data, screens, actions and events, and an adapter is how that module speaks with a product. So the program behind a module can change while everything above it stays. [The modules of the house](modules.md) maps each one to its API and to the open programs that can stand behind it, and [ADR 66](../adr/0066-modules-are-neutral-apis.md) records the rule and what is not true yet.

## Adding a service of a kind paapeOS already knows

One block in the configuration file; nothing is compiled. The steps are in
[add a service](../how-to/add-a-service.md), and every key in
[the configuration reference](../reference/configuration.md#services).

`paaped --check` refuses to start half-working: an unknown adapter, a missing
address or a second provider for a one-at-a-time capability is an error that
names the service. Services that paapeOS has no adapter for still belong on
the map, with `adapter = "web"`: they are listed and checked, and nothing is
read from them.

## Seeing the map

- The **Services** screen.
- `GET /api/v1/services`: every service with its adapter, capabilities, the modules it feeds, where it runs and whether it answers.
- `GET /api/v1/adapters`: the kinds of service this build can talk to.
- The `services` and `adapters` MCP tools, and the "Services" section of `/api/v1/context`, so an agent starts with the map.

## Adding a kind of service (a new adapter)

1. A new file in `crates/paapeos-providers/src/` that implements a port from `paapeos-core::ports`. Keep parsing in pure functions and test it without a network.
2. One entry in `ADAPTERS` in `registry.rs`: name, summary, capabilities, options, whether it reads `token_file` (`TokenUse`), whether the product tells people apart (`Accounts`) and the function that builds it. A test builds every adapter and checks it delivers only the capabilities it declares.
3. A line with its description in each file of `locales/` (`adapter.<name>`).
4. Its options and the endpoints it calls in [the adapter reference](../reference/adapters.md), and test fixtures of its answers in `crates/paapeos-providers/tests/fixtures/<adapter>/`.

No module, screen, route or front end changes: the data shows up where the capability is already shown. [The first adapter tutorial](../tutorials/first-adapter.md) walks through it.

## Adding a capability (a new kind of data)

This is the only change that touches the kernel: a trait in `ports`, a variant in `Capability`, a use case in `paapeos-app` and a screen built from generic blocks in `paapeos-app::screens`. Front ends still do not change, because they draw blocks.

## Screens and front ends

A screen is a list of generic blocks, built by the kernel and already translated. A front end never names a service and never needs a release when a service or an adapter is added. How that contract works is explained in [UI in blocks](ui-blocks.md).

## Limits

- Every capability but `vault` takes any number of services. For `machines`, `alerts`, `checks`, `cluster` and `volumes`, the use cases ask each service and join the answers: a part is ready when one source answered, every aggregate says how each source did (`sources`), and a source that fails while the others answer is a notice and an attention item, not a blank part ([ADR 24](../adr/0024-neutral-workloads.md)). Workloads carry the id of the service that reports them (`source/scope/name`), so two clusters, or a cluster and a container engine, show side by side.
- The health shown on the map is "the address answered". It does not yet say whether the adapter could read data; the module screens show that.

## The inventory

Services say what answers; the inventory says what the machines are. `[[inventory]]` entries in the configuration file (name, address, role, os, hardware, access, runs, notes) are served as they are at `GET /api/v1/inventory`, as the MCP tool `inventory` and as a section of the context for agents. It is declared, not discovered: it holds what no service can report, such as how a machine is reached.
