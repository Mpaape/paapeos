# The modules

A module is a capability of the system in neutral words: a question a person
asks, the data that answers it, and what can be done about it. Front ends,
agents and other modules speak to the module. Behind it stands finished
open-source software, which can change without anything above it changing.
The decision, and what is not true yet, are in
[ADR 66](../adr/0066-modules-are-neutral-apis.md).

This page is a map, not a list of what works. It says for each module which
part of the API exists and which programs can stand behind it.

## How to read it

- **API today** names the port or the type and its file, below
  `crates/paapeos-core/src/`, or says **missing**.
- **First** is the open program that fills the module first. **Second** is
  another one that shows the API is not the first one's own.
- A name `like-this` is an adapter this build has. A program without one is a
  candidate that paapeOS does not speak with yet. Which adapters were tried
  against the real product, and which were not, is in
  [the adapters reference](../reference/adapters.md#tried-against-live-products).
- **Devices** are the ones the module is for: the portal (the classic pages),
  a computer, a phone, a terminal, a television.
- **Area** is one of eight, a way to read this map: Media, Files, Life, AI,
  Create, System, Network and Monitoring. The navigation does not change: it
  still shows one group per section.
- paapeOS ships none of these programs today. An adapter may also speak with
  a product that is closed or source-available when a house runs it, such as
  Plex, Tailscale's service or Hangar; those are never shipped nor offered,
  so they are not in the table.

Every licence was read on **2026-12-23** at the project's own repository: the
SPDX id its host shows, or what the project's licence file says where the host
shows none or a coarser one. An id such as `GPL-3.0` is what the host shows,
which does not say "only" or "or later".

## The map

| Module (area) | The question it answers | What a person does there | API today | First | Second | Devices |
|---|---|---|---|---|---|---|
| **DNS** (Network) | Do the names of the house resolve, and what is blocked? | Sees each name on each server; pauses the filter, allows or blocks a name, adds a local one | `DnsFilter` in `network/filter.rs`, `DnsClient` in `ports.rs`. The records of a plain DNS server: missing | AdGuard Home (`adguard-home`), GPL-3.0 | Pi-hole (`pihole`), EUPL-1.2 | portal, computer, phone, terminal |
| **Firewall** (Network) | What is open to the outside, and who is on the network? | Reads zones, rules and port forwards. Watching the network is for an app in a repository of its own, not published yet | `Firewall` in `network/firewall.rs`, read only. A list of the devices on the network: missing | OPNsense (`opnsense`), BSD-2-Clause | OpenWrt, GPL-2.0-only | portal, computer, phone, terminal |
| **Monitoring** (Monitoring) | Is anything wrong, and since when? | Reads alerts, checks and the history of each service; runs a speed test | `AlertProvider`, `CheckProvider`, `MachineProvider`, `BandwidthProvider` and `SpeedTestProvider` in `ports.rs` | Prometheus with Alertmanager (`prometheus`, `alertmanager`), Apache-2.0; for checks, Gatus (`gatus`), Apache-2.0 | For checks, Uptime Kuma (`uptime-kuma`), MIT | portal, computer, phone, terminal |
| **Multimedia** (Media) | What can we watch, what was asked for, what is playing? | Browses titles, asks for one and follows it, sends it to a player, asks for a subtitle | `MediaReader` in `media_catalog.rs`; `MediaProvider`, `RequestProvider`, `DownloadProvider`, `WantedProvider` and `SubtitleProvider` in `ports.rs` | Jellyfin (`jellyfin`), GPL-2.0 | Kyoo, GPL-3.0 | portal, computer, phone, terminal, television |
| **Files** (Files) | Where are my files, and can I get one here? | Browses own and shared folders, searches, opens, downloads; for who the configuration lets, sends, copies, moves, and throws away with a trash | `FileLibrary` in `files.rs`, and `FileEditor` for writing | Samba (`smb`), GPL-3.0; a folder of the machine needs no program (`folder`) | SFTPGo, over WebDAV, AGPL-3.0 | portal, computer, phone, terminal |
| **Virtual machines and containers** (System) | What runs here, where, and is it well? | Sees machines against their limits, what fills the memory of one, guests and containers, with the reason when one is down; restarts a workload of a cluster | `ClusterProvider`, `WorkloadControl` (restart) and `WorkloadDiagnostics` in `ports.rs`. Start, stop and create: missing | Kubernetes (`kubernetes`), Apache-2.0 | Docker Engine (`docker`), Apache-2.0; also Proxmox VE (`proxmox`), AGPL-3.0-or-later, and libvirt (`libvirt`), LGPL-2.1 | portal, computer, phone, terminal |
| **Password vault** (Files) | Is the vault there, and is it looked after? | Sees that it answers, and opens it. paapeOS never reads a secret | `VaultProvider` in `ports.rs`, its status only | Vaultwarden (`vaultwarden`), AGPL-3.0 | Passbolt, AGPL-3.0 | portal, computer, phone, terminal |
| **Catalogue of models** (AI) | Which AI models does the house keep? | Sees the models kept, their size and the downloads | `ModelProvider` in `ports.rs`. What a model is for, whether it fits a card, and bringing one here: missing | MatrixHub, which speaks the interface the `hf-hub` adapter reads, Apache-2.0 | The store of Ollama, with an interface of its own, MIT | portal, computer, phone, terminal |
| **AI factory** (AI) | Can the house make a model better for my use, and how did the last run go? | Nothing yet | missing | LLaMA-Factory, Apache-2.0 | Axolotl, Apache-2.0 | portal, computer, phone, terminal |
| **Agents and their catalogue** (AI) | Which agents work here, what may each do, what did it do last? | Sees a card for each agent, issues and revokes a program's credential, reads the audit log by actor | `AgentEntry` in `config.rs`, `CredentialRecord` in `credentials.rs`. A catalogue, and an agent as an installed thing: missing | Goose, Apache-2.0 | OpenHands, MIT | portal, computer, phone, terminal |
| **Sites** (Create) | Are my sites up for people outside, and is anything about to end? | Sees a link with its state and, in Security, what publishes each address | missing as a module. A part: `PublishedRoutes` in `exposure/reach.rs` | Ghost, MIT; for visits, Umami, MIT | WordPress, GPL-2.0-or-later; for visits, Matomo, GPL-3.0 | portal, computer, phone, terminal |
| **Finance** (Life) | Where does my money stand? | Reads accounts and balances, private unless the owner says otherwise | `FinanceProvider` in `ports.rs`. Movements and the month: missing | Firefly III (`firefly-iii`), AGPL-3.0 | ezBookkeeping, MIT | portal, computer, phone, terminal |
| **Health** (Life) | How is my body doing over time? | Reads weighings and workouts, private unless the owner says otherwise | `FitnessProvider` in `ports.rs`. Sleep, food and measurements: missing | wger (`wger`), AGPL-3.0 | openGym, AGPL-3.0 | portal, computer, phone, terminal |
| **Personal growth** (Life) | Did I touch today what matters to me? | Reviews study cards; sees what is being read and the unread news. Goals are for an app in a repository of its own, not published yet | `StudyStore` in `study.rs`; `ReadingProvider` and `NewsProvider` in `ports.rs`. Goals: missing | For reading, Kavita (`kavita`), GPL-3.0; for news, Miniflux (`miniflux`), Apache-2.0 | For reading, Komga, MIT; for news, FreshRSS, AGPL-3.0 | portal, computer, phone, terminal |
| **Emulators** (Media) | What can I play here, and on what? | Browses the game library, opens a game in the library's own player, wakes a computer that streams | `GameLibrary` in `games.rs`, `GamingComputer` in `gaming.rs` | RomM (`romm`), AGPL-3.0; for the computers, Sunshine (`sunshine`), GPL-3.0 | Gaseous Server, AGPL-3.0 | portal, computer, phone, terminal (lists), television |
| **Inference servers** (AI) | What is loaded, and who has the card? | Sees the names of the models of any server that speaks the common interface (`openai`) | `ModelProvider` in `ports.rs`, names only. What is loaded, loading and unloading: missing | llama-swap, MIT | The server of llama.cpp, MIT | portal, computer, phone, terminal |
| **Calendar** (Life) | What is planned, for me and for the house? | Nothing yet | missing | Radicale, GPL-3.0 | Baïkal, GPL-3.0: both speak CalDAV | portal, computer, phone, terminal |
| **Clock** (System) | What time is it for this house, and are the machines' clocks right? | Nothing yet: every hour is shown in UTC | missing | chrony, GPL-2.0-or-later | systemd-timesyncd, of systemd, LGPL-2.1-or-later | portal, computer, phone, terminal |
| **VPN** (Network) | How do I reach the house from outside, and which devices may? | Enrols and revokes a device, sees why a way in cannot work | `AccessPath` in `network/access.rs` | Headscale (`headscale`), BSD-3-Clause | wg-easy (`wg-easy`), AGPL-3.0 | portal, computer, phone, terminal |
| **Antivirus** (System) | Was anything harmful found on a machine or in a share? | Nothing yet | missing | ClamAV, GPL-2.0 | Linux Malware Detect, GPL-2.0 | portal, computer, phone, terminal |
| **Databases** (System) | Which databases does the house run, how large, when last copied? | Nothing yet: they are seen only as workloads | missing | PostgreSQL, PostgreSQL | MariaDB, GPL-2.0 | portal, computer, phone, terminal |
| **Wearable** (Life) | What did my watch measure, without its maker's application? | Nothing yet | missing | Gadgetbridge, on the phone, AGPL-3.0 | Open Wearables, MIT | phone first |
| **Smart home** (Life) | What is on at home, and can I change it? | Sees rooms and devices; turns things on and off within the limits the owner set | `HomeProvider` in `home.rs` | Home Assistant (`home-assistant`), Apache-2.0 | openHAB, EPL-2.0 | portal, computer, phone, terminal |

Sections that exist beside these keep their names: Code, Projects and the
Studio (Create), Messages and News (Life), Storage and the machine pool
(System), Security and Networking (Network), Updates (System).

## What was looked up

The programs that were compared, and chosen or passed over, on 2026-12-23.
Of the others above that paapeOS has no adapter for (OpenWrt, llama-swap, the
server of llama.cpp, Radicale, Baïkal, chrony, systemd-timesyncd, PostgreSQL
and MariaDB) only the licence was read. "HTTP interface" is where its
documentation was seen; "none seen" is not a proof that there is none.

| Module | Program | Licence | Last release | HTTP interface |
|---|---|---|---|---|
| Multimedia | [Kyoo](https://github.com/zoriya/Kyoo) | GPL-3.0 | 5.5.0, 2026-12-22 | [Swagger, linked from its README](https://kyoo.zoriya.dev/swagger) |
| Files | [SFTPGo](https://github.com/drakkan/sftpgo) | AGPL-3.0 | 2.8.0, 2026-12-08 | [OpenAPI in the repository](https://github.com/drakkan/sftpgo/blob/main/openapi/openapi.yaml), beside WebDAV itself |
| Files | [dufs](https://github.com/sigoden/dufs), it holds as well: also WebDAV | Apache-2.0 | 0.48.0, 2026-12-22 | [In its README](https://github.com/sigoden/dufs#api) |
| Password vault | [Passbolt](https://github.com/passbolt/passbolt_api) | AGPL-3.0 | 5.19.0, 2026-12-10 | [API documentation](https://www.passbolt.com/docs/api/) |
| Catalogue of models | [MatrixHub](https://github.com/matrixhub-ai/matrixhub) | Apache-2.0 | 0.2.0, 2026-09-18 | [Swagger files of its own API](https://github.com/matrixhub-ai/matrixhub/tree/main/api/openapiv2/v1alpha1). The hub's list of models, which `hf-hub` reads, was seen in [its source and tests](https://github.com/matrixhub-ai/matrixhub/tree/main/internal/apiserver/handler/hf) |
| Catalogue of models | [Ollama](https://github.com/ollama/ollama) | MIT | 0.40.25, 2026-12-19 | [In the repository](https://github.com/ollama/ollama/blob/main/docs/api.md) |
| Catalogue of models | [Olah](https://github.com/vtuber-plan/olah), passed over: it answers for one model at a time, and no list of models was seen | MIT | 0.5.6, 2026-11-28 | None seen beyond the hub's client in its guide |
| AI factory | [LLaMA-Factory](https://github.com/hiyouga/LlamaFactory) | Apache-2.0 | 0.9.5, 2026-05-30 | Not needed: a run is a command with a file |
| AI factory | [Axolotl](https://github.com/axolotl-ai-cloud/axolotl) | Apache-2.0 | 0.22.0, 2026-12-14 | Not needed: a run is a command with [a file](https://docs.axolotl.ai/docs/config-reference.html) |
| Agents | [Goose](https://github.com/aaif-goose/goose) | Apache-2.0 | 1.64.0, 2026-12-17 | [A server that speaks the Agent Client Protocol](https://github.com/aaif-goose/goose/blob/main/documentation/docs/guides/remote-goose-server.md) |
| Agents | [OpenHands](https://github.com/OpenHands/OpenHands), and its [agent server](https://github.com/OpenHands/software-agent-sdk) | MIT | 1.58.0, 2026-12-21 | [The agent server's REST API](https://docs.openhands.dev/sdk/arch/agent-server) |
| Sites | [Ghost](https://github.com/TryGhost/Ghost) | MIT | 6.85.1, 2026-12-22 | [Content API](https://docs.ghost.org/content-api) |
| Sites | [WordPress](https://github.com/WordPress/WordPress) | GPL-2.0-or-later | 7.2, 2026-12-08 | [REST API](https://developer.wordpress.org/rest-api/) |
| Sites | [Umami](https://github.com/umami-software/umami) | MIT | 3.5.1, 2026-12-02 | [API](https://docs.umami.is/docs/api) |
| Sites | [Matomo](https://github.com/matomo-org/matomo) | GPL-3.0 | 6.0.1, 2026-12-16 | [Reporting API](https://developer.matomo.org/api-reference/reporting-api) |
| Sites | [GoatCounter](https://github.com/arp242/goatcounter), passed over: its licence is a changed EUPL-1.2, not the approved text | none that is SPDX | 2.7.0, 2025-12-15 | [API](https://www.goatcounter.com/help/api) |
| Finance | [ezBookkeeping](https://github.com/mayswind/ezbookkeeping) | MIT | 2.2.0, 2026-11-21 | [API](https://ezbookkeeping.mayswind.net/httpapi/) |
| Finance | [Sure](https://github.com/we-promise/sure), it holds as well | AGPL-3.0 | 2026.12.9, 2026-12-10 | [OpenAPI in the repository](https://github.com/we-promise/sure/blob/main/docs/api/openapi.yaml) |
| Health | [openGym](https://github.com/DuarteSantos8/openGym) | AGPL-3.0 | 1.4.7, 2026-12-13 | [OpenAPI](https://opengym.ch/api.html) |
| Personal growth | [Komga](https://github.com/gotson/komga) | MIT | 1.30.3, 2026-12-08 | [OpenAPI](https://komga.org/docs/openapi/komga-api/) |
| Personal growth | [FreshRSS](https://github.com/FreshRSS/FreshRSS) | AGPL-3.0 | 1.31.0, 2026-11-23 | [In the repository](https://github.com/FreshRSS/FreshRSS/blob/edge/docs/en/developers/06_GoogleReader_API.md) |
| Emulators | [Gaseous Server](https://github.com/gaseous-project/gaseous-server) | AGPL-3.0 | 2.0.0, 2026-12-23 | No page seen. Its source has a versioned API and describes it with Swagger, [in a development build only](https://github.com/gaseous-project/gaseous-server/blob/main/gaseous-server/Program.cs) |
| Emulators | [RetroAssembly](https://github.com/arianrhodsandlot/retroassembly), passed over: no description of its API was seen | MIT | 7.260719.1051, 2026-07-19 | None seen; its source has one |
| Antivirus | [ClamAV](https://github.com/Cisco-Talos/clamav) | GPL-2.0 | 1.5.5, 2026-11-18 | None seen: a command and a daemon on a socket ([scanning](https://docs.clamav.net/manual/Usage/Scanning.html)) |
| Antivirus | [Linux Malware Detect](https://github.com/rfxn/linux-malware-detect) | GPL-2.0 | 2.0.1, 2026-04-29 | None seen: a command with [reports in JSON](https://github.com/rfxn/linux-malware-detect#json-reports) |
| Antivirus | [Wazuh](https://github.com/wazuh/wazuh), passed over: a whole security platform, of which [finding malware](https://documentation.wazuh.com/current/user-manual/capabilities/malware-detection/index.html) is one part | GPL-2.0, its engine AGPL-3.0-or-later | 5.0.0, 2026-12-15 | [API reference](https://documentation.wazuh.com/current/user-manual/api/reference.html) |
| Wearable | [Gadgetbridge](https://codeberg.org/Freeyourgadget/Gadgetbridge) | AGPL-3.0 | 2026.11.1, 2026-11-07 | None seen: it writes to [the phone's health store](https://gadgetbridge.org/basics/integrations/health-connect/) |
| Wearable | [Open Wearables](https://github.com/the-momentum/open-wearables) | MIT | 0.11.0, 2026-11-02 | [Documentation](https://openwearables.io/docs) |
| Smart home | [openHAB](https://github.com/openhab/openhab-distro) | EPL-2.0 | 5.3.0, 2026-12-22 | [REST API](https://www.openhab.org/docs/configuration/restdocs.html) |

## What the map does not say

- That a program is supported. That is
  [the adapters reference](../reference/adapters.md).
- That a program can be installed by paapeOS. None can yet
  ([ADR 66](../adr/0066-modules-are-neutral-apis.md), point 6).
- That the list is closed. A module is added when somebody asks a question
  of the house that none of these answers, with a row here: the question in
  neutral words, the first program and the second.
