# paapeOS

One panel for a homelab: apps, infrastructure, storage, network, monitoring, media, code, models, AI agents and the password vault, in one place, for people, terminals and AI agents.

[Português](README.pt-BR.md) · [Español](README.es.md)

paapeOS does not replace the tools you already run. It reads them (Prometheus, Alertmanager, Gatus, Kubernetes, Longhorn, Vaultwarden, Forgejo, Plex, Sonarr, Radarr, qBittorrent, Seerr, any OpenAI-compatible model server, Hugging Face-compatible hubs) and shows one coherent picture.

- **Nothing is made up.** Every number comes from a service. A module whose service is missing says "not configured"; one whose service fails shows the error.
- **Agnostic.** Nothing about any particular network is in the code. Everything lives in one configuration file, and every service is optional.
- **Reads first, acts only when allowed.** It never reads secrets. Every action (a rolling restart of a workload, and the machine pool's tasks and machines) needs an operator token, is off until you turn it on, and every attempt is recorded in an audit log.
- **One static binary**, written in Rust. Its own small embedded database (audit log, health history), no external one. Server-rendered pages that install on a phone as an app, with no framework and a single small service worker.
- **Every front end draws the same screens**: the web pages, the `paapeos` command line and terminal interface, and any other client of the JSON API.
- **English, Spanish and Portuguese**, chosen from the browser or with one click.

## Modules

| Module | Shows | Services |
|---|---|---|
| Overview | Overall health and what needs attention | all of the below |
| Apps | Every web app, with whether it answers | configuration file, Kubernetes Ingress |
| Media | Libraries, what is playing, downloads, missing items, pending requests, indexers, missing subtitles | Plex, Sonarr, Radarr, qBittorrent, Overseerr/Jellyseerr/Seerr, Prowlarr, Bazarr |
| Code | Repositories | Forgejo, Gitea |
| Agents | Your AI agents, with the workload that runs each | configuration file, Kubernetes |
| Infrastructure | Machines, cluster nodes, workloads (DaemonSets included), scheduled jobs and failed runs | Prometheus (node_exporter), Kubernetes |
| Storage | Filesystems, ZFS pools, disk SMART health, storage claims, replicated volumes | Prometheus (node_exporter, zfs_exporter, smartctl_exporter), Kubernetes, Longhorn |
| Network | DNS filtering with its lists (pause, local records, allow and block); ways in from outside and their devices (enrol once, revoke); what a firewall leaves open, read only; DHCP leases and certificates ending soon; every name as each DNS server resolves it; load balancer addresses and ingress routes | AdGuard Home, Pi-hole 6, Headscale, wg-easy 15, Tailscale (read only), OPNsense, built-in DNS client, Kubernetes |
| Networking | Ports and network health checks probed by paapeOS, interface bandwidth, speed test results | `[[networking.ports]]`, `[[networking.health]]`, Prometheus, Speedtest Tracker |
| Monitoring | Firing alerts, health checks | Alertmanager, Gatus |
| Machine learning | Models you serve and publish | OpenAI-compatible servers, Hugging Face-compatible hubs, Hangar |
| Vault | Whether the password vault answers | Vaultwarden |
| Services | The service map: every registered service, what it feeds and whether it answers, with its health history | the configuration file |
| Pool | Machines that joined to run tasks, with their live load and free capacity; tasks, and why each runs where it does | `paapeos-agent` on any machine, Kubernetes nodes |

Each module is a page, a JSON endpoint under `/api/v1/`, a screen of generic blocks at `/api/v1/ui/{module}` and an MCP tool. The machines themselves, as you describe them in `[[inventory]]`, are served at `/api/v1/inventory`.

## Quick start

```sh
cp config.example.toml config.toml     # keep only the services you have
paaped --config config.toml --check    # validate it
paaped --config config.toml            # http://localhost:8080
```

Step by step with [Docker Compose](docs/tutorials/first-deploy-compose.md) or [Kubernetes](docs/tutorials/first-deploy-kubernetes.md); also [systemd](docs/how-to/run-with-systemd.md) and [installs without a registry](docs/how-to/install-offline.md).

## From a terminal

`paapeos` is the command line and terminal interface, for Linux, macOS and Windows. It reads the same screens and JSON as the web pages:

```sh
cargo install --path crates/paapeos-cli
paapeos login --url https://paapeos.homelab.example
paapeos status            # the overview, as text
paapeos infra --json      # the JSON API's answer, for scripts and agents
paapeos tui               # the interactive interface
```

See [how to use it](docs/how-to/use-the-cli.md) and [every command](docs/reference/cli.md).

## Machine pool

Any machine (Linux, macOS or Windows, any architecture, with or without a GPU) can join the pool by running one program, `paapeos-agent`, which only connects out to the server. A task says what it needs (processors, memory, an architecture, GPUs, labels) and never names a machine: the scheduler picks one, and shows why. Off by default.

```sh
paapeos pool enroll                                   # a single-use token, and the line to run on the machine
paapeos tasks run --profile builds --cpu 4 --memory 8G -f -- cargo test --locked
```

Start with [add a machine to the pool](docs/tutorials/add-a-machine-to-the-pool.md); then [enrol a machine](docs/how-to/enroll-a-machine.md), [run a task](docs/how-to/run-a-task.md) and [how the scheduler decides](docs/explanation/pool-and-scheduler.md).

## For AI agents

`GET /api/v1/context` is one Markdown document with your notes and the live state of every module. `POST /mcp` offers every module as a Model Context Protocol tool, plus an audited restart for operator tokens. See [connect an agent](docs/how-to/connect-an-agent-mcp.md).

## Documentation

The [documentation index](docs/README.md) is organized as tutorials, how-to guides, reference and explanation. A few starting points:

- [Architecture](docs/explanation/architecture.md): the layers and where a change belongs
- [Configuration reference](docs/reference/configuration.md): every key and its default
- [HTTP API](docs/reference/api.md) and [MCP](docs/reference/mcp.md) references
- [Adapters](docs/reference/adapters.md): every kind of service, what it reads and its options
- [Security model](docs/explanation/security.md) and [decision records](docs/adr/README.md)
- [Changelog](CHANGELOG.md) and [roadmap](docs/roadmap.md)

## Status

Reading works without sign-in by default (`[auth] mode = "open"`, with a warning); `mode = "token"` closes everything behind API tokens and browser sessions ([how](docs/how-to/enable-token-login.md)). A phone can stay signed in across restarts, and a new device signs in by being approved from one already signed in, with no token to type ([how](docs/how-to/sign-in-on-a-new-device.md)). Actions need an operator token and are audited ([ADR 4](docs/adr/0004-actions-with-tokens-and-audit.md)). Do not expose paapeOS to the internet; see the [security policy](SECURITY.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and the [code of conduct](CODE_OF_CONDUCT.md). Report vulnerabilities privately, as [SECURITY.md](SECURITY.md) explains.

## License

[Apache-2.0](LICENSE).
