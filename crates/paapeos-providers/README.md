# paapeos-providers

The outbound adapters of paapeOS: each module talks to one real service
(Prometheus, Alertmanager, Gatus, Uptime Kuma, a plain list of machines, Kubernetes, Proxmox VE, libvirt, `TrueNAS`, Vaultwarden, Forgejo, Plex, Jellyfin,
Sonarr, Radarr, qBittorrent, Seerr, Prowlarr, Bazarr, Speedtest Tracker, OpenAI-compatible model servers, Hugging
Face hubs, Hangar, DNS resolvers, AdGuard Home, Pi-hole, Headscale, wg-easy, Tailscale,
OPNsense, local folders, SMB 3 shares, Sunshine, gbs-control) and implements one or more ports of
`paapeos-core`.

## Place in the architecture

paapeOS is a hexagon. `paapeos-core` declares the ports (traits such as
`MachineProvider` or `AlertProvider`); this crate is the ring of adapters
that fills them; `paapeos-app` uses the ports without knowing which adapter
is behind them; `paaped` wires everything together at start-up.

```text
paapeos-web ──> paapeos-app ──> paapeos-core (ports) <── paapeos-providers
```

Two modules are not adapters for one product:

- `registry` turns the `[[services]]` entries of the configuration file into
  adapters and checks them (unknown adapter, missing `url`, unknown option,
  a `token_file` the adapter would ignore). `registry::ADAPTERS` is the list
  of every adapter this build ships.
- `http` holds the HTTP client every adapter shares: one time limit, extra
  certificate authorities, and redirects only to the same host.

One module is not a `[[services]]` adapter: `kubernetes_jobs` is the machine
pool's cluster runner (the `TaskRunner` port), configured by
`[pool.kubernetes]`. It runs attempts as Kubernetes Jobs pinned to the node
the pool's scheduler chose, and describes the cluster's nodes as machines of
the pool.

Three adapters are not HTTP: `libvirt` speaks libvirt's own remote protocol,
read-only (ADR 57), `folder` reads a local folder through a
directory handle that cannot be left, and `smb` reads an SMB 3 share in
pure Rust. The last two pass the same contract (`files_contract`), which every new
source of files must pass too.

Parsing is kept in pure functions (`prometheus::parse_vector`,
`alertmanager::parse_alerts`, `gatus::parse_checks`...), so it is tested
against JSON fixtures without a network.

## Example

```rust
use paapeos_core::config::Config;
use paapeos_providers::http::HttpSettings;
use paapeos_providers::registry;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_toml(r#"
        [[services]]
        id = "metrics"
        adapter = "prometheus"
        url = "http://prometheus.homelab.example:9090"
    "#)?;
    let (providers, services) = registry::build(&config.services, &HttpSettings::default())?;
    assert_eq!(providers.machines.len(), 1);
    assert_eq!(services[0].adapter, "prometheus");
    Ok(())
}
```

Every adapter, with its options and the endpoints it calls, is listed in
[the adapter reference](../../docs/reference/adapters.md).
