# Architecture decision records

Each record states one decision about the structure of paapeOS, with its
context and consequences, in the style of Michael Nygard. Records are
numbered in order and never renumbered; a decision that changes gets a new
record that supersedes or amends the old one, which keeps its text and gets
a new status.

| # | Decision | Date | Status |
|---|---|---|---|
| [1](0001-read-only-first.md) | Read-only first; actions only with sign-in | 2026-12-13 | Superseded by 4 |
| [2](0002-server-rendered-interface.md) | Server-rendered HTML, no client-side script | 2026-12-13 | Accepted, amended by 5 |
| [3](0003-core-as-a-stable-api.md) | The core is the contract: domain and presentation, no edges | 2026-12-14 | Accepted |
| [4](0004-actions-with-tokens-and-audit.md) | Actions behind tokens, roles and an audit log | 2026-12-14 | Accepted, amended by 12 and 86 |
| [5](0005-installable-app-and-service-worker.md) | An installable app, and the one script it needs | 2026-12-14 | Accepted, amended by 11 |
| [6](0006-command-line-and-terminal-interface.md) | A command line and terminal interface over the JSON API | 2026-12-14 | Accepted |
| [7](0007-service-registry.md) | A service registry instead of fixed provider blocks | 2026-12-14 | Accepted |
| [8](0008-mcp-over-plain-http.md) | MCP over plain HTTP, without sessions or streams | 2026-12-14 | Accepted |
| [9](0009-machine-pool-and-scheduler.md) | A pool of machines, tasks with attempts, and a scheduler of our own | 2026-12-15 | Proposed |
| [10](0010-agent-protocol.md) | The agent protocol: pull only, single-use enrolment, fenced attempts | 2026-12-15 | Proposed |
| [11](0011-copy-buttons.md) | Copy buttons, revealed by the page's one script | 2026-12-15 | Proposed |
| [12](0012-remembered-devices.md) | Remembered devices, and signing in from another device | 2026-12-15 | Proposed, amended by 40 and 86 |
| [13](0013-app-manifest.md) | The app manifest is a versioned, closed contract | 2026-12-15 | Proposed |
| [14](0014-app-protocol.md) | The app protocol over HTTP, and its threat model | 2026-12-15 | Proposed, amended by 65 |
| [15](0015-event-bus.md) | A typed event bus over a durable log | 2026-12-15 | Proposed |
| [16](0016-sections-as-data.md) | Sections are declared values | 2026-12-15 | Proposed |
| [17](0017-single-sign-on.md) | Single sign-on: paapeOS as an OpenID Connect relying party | 2026-12-16 | Proposed, amended by 84 and 85 |
| [18](0018-communications.md) | One outbound port for messages, a durable outbox, channels as adapters | 2026-12-16 | Proposed |
| [19](0019-screens-are-the-front-end-contract.md) | Front ends open places and run commands as the screen carried them | 2026-12-17 | Proposed, amended by 65 |
| [20](0020-binaries-install-themselves-as-services.md) | The binaries install themselves as services | 2026-12-17 | Proposed |
| [21](0021-public-contract-and-extension.md) | A public contract that does not break silently, and extension by a separate process | 2026-12-17 | Proposed, amended by 67 |
| [22](0022-credentials-and-audience.md) | Credentials of programs, and who sees what | 2026-12-17 | Proposed, amended by 49 and 52 |
| [23](0023-action-catalog.md) | One action catalog, one execution path, operations that can be asked | 2026-12-17 | Proposed |
| [24](0024-neutral-workloads.md) | Workloads in neutral words, from several sources, with their diagnosis | 2026-12-17 | Proposed |
| [25](0025-personal-modules.md) | A module is a personal capability shown by a declared section; sensitive ones are private by default | 2026-12-17 | Proposed, amended by 49 |
| [26](0026-smart-home-actions-and-private-messages.md) | Smart-home actions and private messages | 2026-12-17 | Proposed |
| [27](0027-visual-shell.md) | The visual shell draws the API, keeps only each person's preferences | 2026-12-17 | Proposed, amended by 86 and 92 |
| [28](0028-network-services.md) | Network services: product-neutral ports, confirmed actions, nothing exposed by itself | 2026-12-17 | Proposed |
| [29](0029-studio.md) | The Studio: photos, images, videos and game builds on the lab's machines | 2026-12-17 | Proposed |
| [30](0030-settings.md) | Settings: a checked overlay over the file, applied live | 2026-12-17 | Proposed, amended by 44 and 86 |
| [31](0031-household-people.md) | The household reaches its own things: whose data a section shows | 2026-12-17 | Proposed, amended by 49, 52 and 84 |
| [32](0032-outbox-and-section-buttons.md) | The outbox as a screen, its retention, and buttons where a section asked for a command | 2026-12-17 | Proposed |
| [33](0033-certificates-and-reach.md) | Certificates the house trusts, and services that stay in the house | 2026-12-17 | Proposed, amended by 55 |
| [34](0034-updates.md) | Updates: what is installed, what is newer, what is vulnerable, fixed by policy | 2026-12-17 | Proposed, amended by 91 |
| [36](0036-files.md) | Files: each person's folders and the shared ones, read only, through a neutral port | 2026-12-17 | Proposed |
| [37](0037-projects.md) | Projects: progress read from where the work already lives | 2026-12-17 | Proposed |
| [38](0038-television-client-on-tizen.md) | The television client on Tizen: Rust to WebAssembly, drawn from the blocks, measured on the television | 2026-12-17 | Accepted |
| [39](0039-topology.md) | One lab graph with sourced relationships and five views | 2026-12-17 | Proposed |
| [40](0040-device-enrolment.md) | A single-use invitation for the first device | 2026-12-18 | Proposed, amended by 86 |
| [41](0041-android-client.md) | The Android client: the visual shell in the system's webview | 2026-12-19 | Proposed |
| [42](0042-desktop-client.md) | The desktop client: the system's webview, the shell through a local scheme, the credential in the system's vault | 2026-12-18 | Accepted |
| [43](0043-installers.md) | Installers: one checked line per system, and packages that only wrap the binaries | 2026-12-18 | Proposed |
| [44](0044-people-in-settings.md) | People, their sign-in and their devices, set from Settings | 2026-12-18 | Accepted, amended by 49, 84 and 86 |
| [45](0045-networking.md) | Networking: declared probes, throughput and speed tests | 2026-12-19 | Proposed |
| [46](0046-television-client-on-android-tv.md) | The television client on Android TV: the same module, in an installed application | 2026-12-19 | Accepted |
| [47](0047-tizen-https.md) | HTTPS trust for installed television clients | 2026-12-20 | Proposed |
| [48](0048-media-direct-play.md) | Direct playback of media through a stream-specific credential | 2026-12-20 | Proposed |
| [49](0049-access-to-services.md) | Who reaches each service, app and link | 2026-12-22 | Proposed, amended by 85 |
| [50](0050-playing-games.md) | Playing games: hand over to the products that play them | 2026-12-22 | Proposed |
| [51](0051-phones-as-machines.md) | Phones as machines: the agent built for Android, under a terminal app | 2026-12-22 | Proposed |
| [52](0052-what-a-program-of-ones-own-reads.md) | What a program of one's own reads | 2026-12-22 | Proposed |
| [53](0053-agent-upgrades.md) | An agent upgrades itself through a small root helper | 2026-12-22 | Proposed |
| [54](0054-video-links.md) | Video links are handed to an application on the device | 2026-12-22 | Proposed |
| [55](0055-certificates-and-proxies-outside-a-cluster.md) | Certificates paapeOS obtains itself, and proxies outside a cluster | 2026-12-22 | Proposed |
| [56](0056-machine-packages.md) | A machine's security packages, installed by a small root helper | 2026-12-22 | Proposed |
| [57](0057-libvirt-remote-protocol.md) | Virtual machines of libvirt, read with a small client of our own | 2026-12-22 | Proposed |
| [58](0058-virtual-machine-runner.md) | A virtual machine for a task, as one process of QEMU | 2026-12-23 | Proposed |
| [59](0059-updates-of-apps-and-programs.md) | Updates of apps and programs: an index, and items of the updates engine | 2026-12-22 | Proposed |
| [60](0060-failures-and-reports.md) | One way to say what went wrong, and reports that stay in the house | 2026-12-23 | Proposed |
| [61](0061-consoles-through-a-converter.md) | Consoles through a video converter: a device without a sign-in, only at a private address | 2026-12-23 | Proposed |
| [62](0062-the-house-around-the-players.md) | The house around the players: watching in the media server's own application | 2026-12-22 | Proposed |
| [63](0063-what-is-told-without-being-looked-at.md) | What is told without being looked at: confirmed, remembered, and as loud as it is bad | 2026-12-23 | Proposed |
| [64](0064-films-and-series-in-the-browser.md) | Films and series in the browser and the applications | 2026-12-22 | Proposed |
| [65](0065-what-an-apps-screen-may-hold.md) | What an app's screen may hold: its own declared actions as buttons and forms | 2026-12-23 | Proposed |
| [66](0066-modules-are-neutral-apis.md) | Modules are neutral APIs, and the open program behind one is data | 2026-12-23 | Proposed |
| [67](0067-apps-live-in-repositories-of-their-own.md) | Apps live in repositories of their own | 2026-12-23 | Proposed |
| [84](0084-provider-accounts-belong-to-people.md) | An account of the identity provider belongs to a person | 2026-12-23 | Proposed |
| [85](0085-forward-authentication.md) | One sign-in for the applications behind the reverse proxy, and an OpenID Connect provider | 2026-12-23 | Proposed; amended on 2026-12-30 |
| [86](0086-signing-in-without-a-token.md) | Signing in without a token: the verification code, the server's own approval, and what a device may be given | 2026-12-24 | Accepted |
| [87](0087-the-screen-language-of-an-app.md) | One screen language for apps: places, fields and marks | 2026-12-23 | Proposed; amended by 88 |
| [88](0088-one-figure-a-screen.md) | One figure a screen: the server reads what a screen holds and draws it | 2026-12-24 | Proposed; amended by 92 |
| [89](0089-a-name-and-a-password.md) | A user signs in with a name and a password | 2026-12-25 | Accepted |
| [90](0090-a-second-factor.md) | A second factor, from an authenticator app | 2026-12-25 | Accepted |
| [91](0091-packages-and-images.md) | Packages and images: a repository is a place, here or in a cloud | 2026-12-25 | Proposed; the reading half is in place |
| [92](0092-one-place-each.md) | One place each: the shell shows the places of the system | 2026-12-30 | Proposed; amended by 94 |
| [93](0093-writing-files.md) | Writing files: read only until it is written who may, and nothing lost on the way | 2026-12-30 | Accepted |
| [94](0094-the-network-measures-itself.md) | The network measures itself: where each device is joined, with nothing declared | 2026-12-30 | Proposed |

## Writing a new record

1. Copy [template.md](template.md) to `NNNN-short-title.md`, with the next
   number.
2. Fill in the context, the decision, the consequences and the alternatives.
   Start with status `proposed`; it becomes `accepted` when the change that
   carries it is merged.
3. Add a row to the table above, and update the status of any record it
   supersedes or amends.
