# Roadmap

Not promises; the order the work makes sense in. What has shipped is in
[CHANGELOG.md](../CHANGELOG.md).

## Done

- **Read-only modules** for apps, infrastructure, storage, monitoring, models
  and the vault (0.1); agents and network (0.2); media with Plex and code with
  Forgejo or Gitea (0.3).
- **The context for agents** (0.4), **the route catalog and the MCP
  server** (0.5).
- **The service registry** (`[[services]]`) and the service map (0.6).
- **Every screen on the block contract** (0.7): the kernel builds all twelve
  screens as blocks, the web layer only draws them, and
  `/api/v1/ui/{module}` serves them to other front ends
  ([UI in blocks](explanation/ui-blocks.md)).
- **The Hangar adapter and the inventory** (0.8).
- **Media managers** (Sonarr, Radarr, qBittorrent, Seerr), ZFS pools, SMART
  disks, scheduled jobs, claims, load balancers and ingresses
  (0.9).
- **Sign-in and actions**: API tokens with roles, browser sessions, an
  audit log and the first action, restarting a workload
  ([ADR 4](adr/0004-actions-with-tokens-and-audit.md)) (0.9).
- **The `paapeos` command and terminal interface** for Linux, macOS and
  Windows, and **the installable app** for phones (0.9).
- **Remembered devices and signing in from another device**: sessions that
  survive a restart, a Devices page, and approving a new device with a
  short code or a QR code ([ADR 12](adr/0012-remembered-devices.md)) (0.9.1).
- **The machine pool** (0.10, unreleased): any machine joins with a
  single-use token and runs `paapeos-agent`; tasks say what they need and
  a scheduler picks the machine; a Kubernetes cluster's nodes can be
  machines too ([the pool and its scheduler](explanation/pool-and-scheduler.md),
  [ADR 9](adr/0009-machine-pool-and-scheduler.md),
  [ADR 10](adr/0010-agent-protocol.md)).

## Next

The order of 0.10 is kept in [AGENTS.md](../AGENTS.md#next-010-in-this-order).

1. **Single sign-on**, in progress ([ADR 17](adr/0017-single-sign-on.md)):
   paapeOS signs people in through any OpenID Connect provider, with roles
   from the provider's groups, and keeps tokens for machines and agents;
   the apps it lists sign in through the same provider
   ([how-to](how-to/put-apps-behind-the-same-provider.md)). Then reading
   logs and more actions.
2. **App and section manifests**, per-app permissions and an event bus
   ([draft](reference/widget-manifest.md)).
3. **Communications.** One outbound port with channel adapters (SMTP
   e-mail, push, webhook, the in-app notification centre); a message has a
   kind (alert, notice, transactional, digest) and policy routes kinds to
   channels. Apps publish events and never talk to a mail server
   themselves. Delivery is recorded and retried.
4. **The pool, further.** Sending input bundles from the server, files a
   task keeps after it ends, more runners (virtual machines), and Windows
   job objects for the process runner.
5. **More adapters behind the existing ports.** Uptime Kuma (checks), plain
   node lists without Kubernetes, Proxmox and libvirt (virtual machines),
   Jellyfin (media), TrueNAS.
6. **The visual shell** (desktop and phone), drawn from the API, then
   **modules as apps**: library, news, finance, health, study, games, and
   playback control in Media.
7. **Native clients** (desktop, Android, Android TV) in Rust, on top of
   `/api/v1/` and the block contract.
8. **Update notice.** An opt-in check for a newer release. Off by default:
   paapeOS makes no outbound call you did not configure.
