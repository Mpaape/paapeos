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
- **The machine pool** (0.10): any machine joins with a
  single-use token and runs `paapeos-agent`; tasks say what they need and
  a scheduler picks the machine; a Kubernetes cluster's nodes can be
  machines too ([the pool and its scheduler](explanation/pool-and-scheduler.md),
  [ADR 9](adr/0009-machine-pool-and-scheduler.md),
  [ADR 10](adr/0010-agent-protocol.md)).

- **Single sign-on** with any OpenID Connect provider
  ([ADR 17](adr/0017-single-sign-on.md)) and **communications**: SMTP, push,
  webhook and the notification centre behind one port
  ([ADR 18](adr/0018-communications.md)) (0.10).
- **Sections and installed apps by manifest**, the action catalog, and
  credentials and audiences for agents, programs and the household
  (ADR 13 to 16, 22, 23) (0.10).
- **Settings in the interface**: services, network and DNS, certificates,
  people, the interface and the routes of communications
  ([ADR 30](adr/0030-settings.md)).
- **Workloads in neutral words**, from several sources, with the reason one
  is not running and its logs ([ADR 24](adr/0024-neutral-workloads.md)) (0.10).
- **Personal and household sections**: finance, health, reading, news, the
  smart home, messages, games, study and the Studio (ADR 25, 26 and 29), and
  **network services**: DNS filters, ways in from outside and firewalls
  ([ADR 28](adr/0028-network-services.md)) (0.10).
- **The visual shell**, desktop and phone, drawn from the API
  ([ADR 27](adr/0027-visual-shell.md)), off by default (0.10).
- **Certificates and reach** ([ADR 33](adr/0033-certificates-and-reach.md)):
  the house's authority checked and trusted from each device, and every
  service's declared reach compared with what publishes it; applying a
  reach to a cluster, off by default (Unreleased).
- **The household reaches its own things**: members open their own
  messages, photos and decks, and the house and the games the owner shows
  them; programs read a person's things only with that person's grant
  ([ADR 31](adr/0031-household-people.md)). **Buttons** on the home,
  messages and study screens, and **the outbox screen** with a retention
  setting ([ADR 32](adr/0032-outbox-and-section-buttons.md)).
- **Updates**: what is installed, newer and vulnerable, fixed at night or
  once a month by policy, checked after and put back when worse
  ([ADR 34](adr/0034-updates.md)), off by default (unreleased).
- **Projects**: roadmaps, tasks, pull requests with their checks and
  releases read from GitHub, Forgejo or Gitea, with what waits for the
  owner on top; read only, nothing stored
  ([ADR 37](adr/0037-projects.md)) (unreleased).
- **The desktop client**: the visual shell in a window of its own on Linux,
  Windows and macOS, signed in by approval with its credential in the
  system's vault, and the services the server declares in windows of
  their own ([ADR 42](adr/0042-desktop-client.md),
  [how to](how-to/run-the-desktop-client.md)) (unreleased).
- **The Android TV client**: the television module (ADR 38) packaged as
  an installed Android application (`paapeos tv pack-android`) with a
  leanback launcher entry, a WebView host and the host's player
  ([ADR 46](adr/0046-television-client-on-android-tv.md)) (unreleased).
- **A member's own agent**: whoever approves a program chooses which of
  their own things it reads, and anyone signed in as themselves, a member
  included, issues credentials for programs of their own
  ([ADR 52](adr/0052-what-a-program-of-ones-own-reads.md),
  [#51](https://github.com/Mpaape/paapeos/issues/51)) (unreleased).

## Next

1. **Try `opnsense`, `plex` and `tailscale` against live products.** They
   need a virtual machine or an account
   ([what was tried](reference/adapters.md#tried-against-live-products)).
2. **The pool, further.** Sending input bundles from the server, files a
   task keeps after it ends, and more runners (virtual machines).
3. **Certificates and reach, further.** Observing Caddy, Traefik
   and tunnel daemons outside a cluster; applying a reach to a reverse
   proxy's own allow-list; a profile for iPhone signed by the house.
4. **More adapters behind the existing ports.** Uptime Kuma (checks), plain
   node lists without Kubernetes, Proxmox and libvirt (virtual machines),
   Jellyfin (media), TrueNAS.
5. **Native clients** (Android) in Rust, on top of
   `/api/v1/` and the block contract; the desktop and Android TV ones are
   in place. Next for the desktop: the shell's preferences of the person who
   approved it rather than its own, and notifications of the system.
6. **paapeOS on Samsung TVs** (Tizen). One app installed
   once, from which the household opens everything it watches:
   - **Its own media plays inside the app.** Libraries, what is being
     watched, requests and photos come from the services paapeOS already
     reads (Plex first, then Jellyfin and Immich), and play with the TV's
     own decoder.
   - **New services appear without installing again.** The app draws the
     block contract the server sends, so it changes when the server does.
   - **Streaming services that only exist as TV apps** open in their own
     app, from paapeOS, when the TV allows it.
   - **Rust compiled to WebAssembly**, the way a TV app can be written in
     Rust: the platform asks for a web package, so a manifest, one page
     and the generated glue around the module stay as small as they can
     be. Packing, signing and installing are the `paapeos` command's work.
   - It signs in with the short code or QR code of
     [ADR 12](adr/0012-remembered-devices.md), and is driven by the remote
     control alone.

   A prototype on a real TV (a QN90C with Tizen 8.0, on 2026-12-20 and
   2026-12-21) decided it: the module draws fast enough (first screen in
   709 ms, 56.5 frames per second), the player plays HEVC at 1080p (first
   prepared in 564 ms) and changes audio and subtitles, another
   app opens from it, and it reaches a server with a private certificate
   authority through its own TLS worker
   ([ADR 38](adr/0038-television-client-on-tizen.md), section 9;
   [how to try it](how-to/try-the-tv-prototype.md)). Still to be seen: how
   long an installation made in developer mode lasts, and the installed
   app against a deployed server with a real library. The Android TV client
   (above) shares everything but the player and the packaging.
7. **Updates, further.** Applying a machine's security packages through
   its agent (one machine at a time, never two control planes together,
   draining first), a snapshot adapter (CSI volume snapshots) so stateful
   items can be updated alone, SBOM attestations and
   language packages inside images, release notes from the images'
   source, and more updaters (Docker Compose). paapeOS's own new
   releases are already seen through `[updates] self_image`.
8. **Modules as data.** A module is a neutral API, and the open program
   behind it can be changed, and later installed, without a release: what
   each module has today and what is missing is in
   [the map of the modules](explanation/modules.md)
   ([ADR 66](adr/0066-modules-are-neutral-apis.md)).
