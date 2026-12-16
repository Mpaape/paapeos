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
  short code or a QR code ([ADR 9](adr/0009-remembered-devices.md)) (0.9.1).

## Next

1. **More sign-in and actions.** OpenID Connect behind the same roles,
   reading logs, more actions.
2. **More adapters behind the existing ports.** Uptime Kuma (checks), plain
   node lists without Kubernetes, Proxmox and libvirt (virtual machines),
   Jellyfin (media), TrueNAS.
3. **A games module, and playback control in Media.**
4. **Native clients** (desktop, Android, Android TV) in Rust, on top of
   `/api/v1/` and the block contract.
5. **Update notice.** An opt-in check for a newer release. Off by default:
   paapeOS makes no outbound call you did not configure.
