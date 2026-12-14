# Roadmap

Not promises; the order the work makes sense in.

0. **Done in 0.7: every screen on the block contract.** The kernel builds all twelve screens as blocks, the web layer only draws them, and `/api/v1/ui/{module}` serves them to native clients. See [services.md](services.md).
1. **Sign-in and actions.** API tokens with roles, browser sessions, an audit log and the first action (restart a workload) arrived in 0.9 ([ADR 4](adr/0004-actions-with-tokens-and-audit.md)). Next: OpenID Connect, reading logs, more actions.
2. **More providers behind the existing ports.** Uptime Kuma (checks), plain node lists without Kubernetes, Proxmox and libvirt (virtual machines), Jellyfin and Plex (media), TrueNAS.
3. **Games module, and playback control in Media.** Agents and Network arrived in 0.2; Media (Plex) and Code (Forgejo, Gitea) in 0.3.
4. **Native clients** (desktop, Android, Android TV) in Rust, on top of `/api/v1/`.
5. **Update notice.** An opt-in check for a newer release. Off by default: paapeOS makes no outbound call you did not configure.
