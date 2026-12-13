# Roadmap

Not promises; the order the work makes sense in.

1. **Sign-in and actions.** Local accounts or OpenID Connect; then restart a workload and read logs, with an audit record. See ADR 1.
2. **More providers behind the existing ports.** Uptime Kuma (checks), plain node lists without Kubernetes, Proxmox and libvirt (virtual machines), Jellyfin and Plex (media), TrueNAS.
3. **Media and games modules.** Agents and Network (DNS comparison) arrived in 0.2.
4. **Native clients** (desktop, Android, Android TV) in Rust, on top of `/api/v1/`.
5. **Update notice.** An opt-in check for a newer release. Off by default: paapeOS makes no outbound call you did not configure.
