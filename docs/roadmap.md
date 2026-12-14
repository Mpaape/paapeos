# Roadmap

Not promises; the order the work makes sense in.

0. **Every screen on the block contract.** The service registry and the screen contract arrived in 0.6 with the Services screen; the other screens move to blocks next, then `/api/v1/ui/{module}` serves them to native clients. See [services.md](services.md).
1. **Sign-in and actions.** Local accounts or OpenID Connect; then restart a workload and read logs, with an audit record. See ADR 1.
2. **More providers behind the existing ports.** Uptime Kuma (checks), plain node lists without Kubernetes, Proxmox and libvirt (virtual machines), Jellyfin and Plex (media), TrueNAS.
3. **Games module, and playback control in Media.** Agents and Network arrived in 0.2; Media (Plex) and Code (Forgejo, Gitea) in 0.3.
4. **Native clients** (desktop, Android, Android TV) in Rust, on top of `/api/v1/`.
5. **Update notice.** An opt-in check for a newer release. Off by default: paapeOS makes no outbound call you did not configure.
