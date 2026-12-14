# paapeOS

One panel for a homelab: apps, infrastructure, storage, monitoring, machine learning and the password vault, in one place.

[Português](README.pt-BR.md) · [Español](README.es.md)

paapeOS does not replace the tools you already run. It reads them (Prometheus, Alertmanager, Gatus, Kubernetes, Longhorn, Vaultwarden, any OpenAI-compatible model server, Hugging Face) and shows one coherent picture.

- **Nothing is made up.** Every number comes from a provider. A module whose provider is missing says "not configured"; one whose provider fails shows the error.
- **Agnostic.** Nothing about any particular network is in the code. Everything lives in one configuration file, and every provider is optional.
- **Reads first, acts only when allowed.** It never reads secrets. The one action, a rolling restart of a workload, needs an operator token, is off until you list the namespaces it may touch, and every attempt is recorded in an audit log.
- **One static binary**, written in Rust. Its own small embedded database (audit log, health history), no external one. Server-rendered pages that install on a phone as an app, with no framework and a single small service worker.
- **English, Spanish and Portuguese**, chosen from the browser or with one click.

## Modules

| Module | Shows | Provider |
|---|---|---|
| Overview | Overall health and what needs attention | all of the below |
| Apps | Every web app, with whether it answers | configuration file, Kubernetes Ingress |
| Media | Libraries, what is playing, downloads, missing items, pending requests | Plex, Sonarr, Radarr, qBittorrent, Overseerr/Jellyseerr/Seerr |
| Code | Repositories | Forgejo, Gitea |
| Agents | Your AI agents, with the workload that runs each | configuration file, Kubernetes |
| Infrastructure | Machines, cluster nodes, workloads (DaemonSets included), scheduled jobs and failed runs | Prometheus (node_exporter), Kubernetes |
| Storage | Filesystems, ZFS pools, disk SMART health, storage claims, replicated volumes | Prometheus (node_exporter, zfs_exporter, smartctl_exporter), Kubernetes, Longhorn |
| Network | Every name, as each DNS server resolves it; load balancer addresses and ingress routes | built-in DNS client, Kubernetes |
| Monitoring | Firing alerts, health checks | Alertmanager, Gatus |
| Machine learning | Models you serve and publish | OpenAI-compatible servers, Hugging Face |
| Vault | Whether the password vault answers | Vaultwarden |

Each module is a page and a JSON endpoint under `/api/v1/`, so native clients can use the same data.

## Run it

```sh
cp config.example.toml config.toml     # keep only the providers you have
paaped --config config.toml            # http://localhost:8080
```

With a container, Kubernetes or systemd: see [docs/deploy.md](docs/deploy.md), which also covers updates.

## From a terminal

`paapeos` is the command line and terminal interface, for Linux, macOS and Windows. It reads the same screens and JSON as the web pages:

```sh
cargo install --path crates/paapeos-cli
paapeos login --url https://paapeos.homelab.example
paapeos status            # the overview, as text
paapeos infra --json      # the JSON API's answer, for scripts and agents
paapeos tui               # the interactive interface
```

See [docs/cli.md](docs/cli.md).

## Documentation

- [Use cases](docs/use-cases.md): what each module is for
- [Architecture](docs/architecture.md): how the code is organized and how to add a provider
- [Adapters](docs/adapters.md): every kind of service, what it reads and its options
- [Command line](docs/cli.md), [terminal interface](docs/TUI_DESIGN.md) and their [parity with the server's routes](docs/CLI_TUI_PARITY.md)
- [Deploy and update](docs/deploy.md)
- [Security](SECURITY.md)

## Status

Reading works without sign-in by default (`[auth] mode = "open"`, with a warning); `mode = "token"` closes everything behind API tokens and browser sessions. Actions need an operator token and are audited ([ADR 4](docs/adr/0004-actions-with-tokens-and-audit.md)). See the [roadmap](docs/roadmap.md).

## License

Apache-2.0.
