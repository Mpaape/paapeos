# Services: how paapeOS grows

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

- **A capability** is something a service can give: `machines`, `alerts`, `checks`, `cluster`, `volumes`, `models`, `vault`, `code`, `media`, `downloads`, `wanted`, `requests`. Each one is a trait in `paapeos-core::ports`.
- **An adapter** is the code that gets one or more capabilities out of one kind of service. All of them are listed in one table, `crates/paapeos-providers/src/registry.rs`, and described with their options in [adapters.md](adapters.md).
- **A service** is one entry in your configuration: an id, an adapter and an address.
- **A module** is a screen. It shows capabilities, whoever provides them: the Media screen has no idea whether the libraries come from Plex or from something else.

## Adding a service of a kind paapeOS already knows

One block in the configuration file. Nothing is compiled.

```toml
[[services]]
id = "hub"
name = "Model hub"
adapter = "hf-hub"
url = "http://hub.example.internal:8080"
token_file = "/etc/paapeos/secrets/hub-token"
runs_on = "nas"
category = "ai"
health_path = "/readyz"
```

| Key | Meaning |
|---|---|
| `id` | Short, unique, lowercase letters, digits and hyphens |
| `adapter` | The kind of service; `paaped --adapters` or `GET /api/v1/adapters` lists them |
| `name` | What people see; defaults to the id |
| `url` | Where it answers; a few adapters have a default |
| `token_file` | File with the token or key, when the adapter reads one. Never the token itself. Refused on adapters that send no token |
| `runs_on` | Where it runs, in your words; shown on the map |
| `category` | When set, the service is also a tile on the Apps screen |
| `health_path` | Path asked to learn whether it answers; defaults to `url` |
| `[services.options]` | Settings only that adapter understands ([adapters.md](adapters.md)); an unknown key is an error |

`paaped --check` validates the file and refuses to start half-working: an unknown adapter, a missing address or a second provider for a one-at-a-time capability is an error that names the service.

Services that paapeOS has no adapter for still belong on the map: use `adapter = "web"`. They are listed and checked, and nothing is read from them.

## Seeing the map

- The **Services** screen.
- `GET /api/v1/services`: every service with its adapter, capabilities, the modules it feeds, where it runs and whether it answers.
- `GET /api/v1/adapters`: the kinds of service this build can talk to.
- The `services` and `adapters` MCP tools, and the "Services" section of `/api/v1/context`, so an agent starts with the map.

## Adding a kind of service (a new adapter)

1. A new file in `crates/paapeos-providers/src/` that implements a port from `paapeos-core::ports`. Keep parsing in pure functions and test it without a network.
2. One entry in `ADAPTERS` in `registry.rs`: name, summary, capabilities, options, whether it reads `token_file` (`TokenUse`) and the function that builds it. A test builds every adapter and checks it delivers only the capabilities it declares.
3. A line with its description in each file of `locales/` (`adapter.<name>`).
4. Its options and the endpoints it calls in [adapters.md](adapters.md), and test fixtures of its answers in `crates/paapeos-providers/tests/fixtures/<adapter>/`.

No module, screen, route or front end changes: the data shows up where the capability is already shown.

## Adding a capability (a new kind of data)

This is the only change that touches the kernel: a trait in `ports`, a variant in `Capability`, a use case in `paapeos-app` and a screen built from generic blocks in `paapeos-app::screens`. Front ends still do not change, because they draw blocks.

## Screens and front ends

A screen is a list of blocks (`paapeos_core::presentation::ui`): a hero, tables, cards and notices, with text already translated. The built-in web pages are one renderer of those blocks; a phone, TV or desktop app is another. A front end never names a service and never needs a release when a service or an adapter is added.

Since 0.7 every screen is built this way. The web layer holds one renderer (`render.rs`) and no module-specific view. Any other front end reads the same screen from the API:

```
GET /api/v1/ui/{module}        # overview, apps, media, code, agents, infra, storage, network, monitoring, ml, vault, services
Accept-Language: pt            # or en, es
```

The answer is `{ module, title, blocks }`. A block is one of `hero`, `table`, `cards` or `notice`; a table cell is one of `text`, `code`, `link`, `status`, `meter`, `tags`, `warning` or `empty`. Health is always one of `up`, `degraded`, `down`, `unknown`, next to a label in the reader's language. A front end that can draw those four blocks can draw every module, including ones added later.

## Limits in this version

- `machines`, `alerts`, `checks`, `cluster`, `volumes` and `vault` take one service each. `models`, `code`, `media`, `downloads`, `wanted` and `requests` take any number.
- The health shown on the map is "the address answered". It does not yet say whether the adapter could read data; the module screens show that.

## The inventory

Services say what answers; the inventory says what the machines are. `[[inventory]]` entries in the configuration file (name, address, role, os, hardware, access, runs, notes) are served as they are at `GET /api/v1/inventory`, as the MCP tool `inventory` and as a section of the context for agents. It is declared, not discovered: it holds what no service can report, such as how a machine is reached.
