# Command line and terminal interface parity

Every route of the server's catalog (`GET /api/v1/routes`, declared once in `paapeos_web::routes`) is reachable from the `paapeos` command, and, where it makes sense, from its terminal interface (`paapeos tui`). The same table is in code, in `paapeos_cli::parity::ROUTES`, and tests in `crates/paapeos-cli/tests/parity.rs` fail when:

- a route of the catalog has no entry in `ROUTES`, or an entry names a route that no longer exists;
- an entry names a command or an option that `paapeos` does not have;
- a module has no place in the terminal interface;
- this document has no row for a route, or `docs/reference/cli.md` has no section for a command.

So a new route cannot ship without a command, and a new command cannot ship without its documentation.

Each row is classified for the terminal interface:

- **TUI**: reachable in the interface (a module or a tab, a conversation or a deck opened from one, the keys' help or a dialog).
- **Gap**: only on the command line, with the reason. A gap is a decision, not an oversight; closing one means adding the screen and changing the row.

The machine pool's routes for operators and viewers map to `paapeos pool` and `paapeos tasks`. The ones a machine calls (`/api/v1/pool/join`, `/session`, `/heartbeat`, `/work`, `/attempts/...`) have no `paapeos` command: `paapeos-agent` calls them, on the machine, with the machine's own credential. The Pool tab of the terminal interface reads the pool and opens a task or a machine; every change to the pool (enrolling, draining, labelling, removing, submitting, cancelling, retrying) is a command, which asks first where it is destructive.

Who may reach each service maps to `paapeos security` (show, declare, apply), and the house's authority on this machine to `paapeos trust` (status, install, remove); the Security tab shows what to look at. The network services map to `paapeos net`: a DNS filter in detail, its query log (only when the server allows it), a way in from outside with its devices, a firewall (read only), and every action, each asked first. The Network tab shows every filter's state, every way in and every firewall.

The communications layer maps to `paapeos comms`: the channels, the outbox, sending, a test message and sending a delivery again; sending asks first. `paapeos comms routes` reads and changes which messages go to which channel, as Settings, Communications does. The outbox is a screen of the web pages and the shell ([ADR 32](../adr/0032-outbox-and-section-buttons.md)), not yet of the terminal interface.

The game libraries map to `paapeos games`, the games of the gaming computers to `paapeos games play` and the computers to `paapeos games computers`, with a tab of their own that shows them all and the consoles behind a video converter, which `paapeos games` lists too; a console is chosen with its button in the tab or with `paapeos actions run consoles_select`. Your study decks map to `paapeos study`, with a tab that shows them and what is due; Enter opens a deck, a card with its front and back, reviews it card by card and can delete the deck from its own menu, while making decks, adding and changing cards are commands. Updates map to `paapeos updates`, with a tab that shows what is available and when; one item in detail and every action are commands, among them `paapeos updates index add`, `paapeos updates index remove` and `paapeos updates install`, for the indexes the tab lists. Projects map to `paapeos projects`, with a tab that shows what waits for you and one line per project; one project in detail is `paapeos projects show`.

Your own messages map to `paapeos messages`, with a tab that lists your conversations; Enter opens one and marks it read, while replying is `paapeos messages reply`. The server shows each person only their own inboxes ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)).

The smart home maps to `paapeos home`, and has a tab of its own in the terminal interface, after the modules; a device's button acts from the tab (Enter, and a yes for what opens the house), and `paapeos home act` does the rest (dimming, temperatures) ([ADR 26](../adr/0026-smart-home-actions-and-private-messages.md)).

Films and series are asked for and played with the actions `media_request`, `media_request_cancel`, `media_subtitle` and `media_watch` (`paapeos actions run`), and read with the tools `media_find`, `media_title`, `media_wanted`, `media_requests`, `media_players` and `media_subtitles` (`paapeos call`, whose arguments are one JSON object). The television and the shell have their own screens for them.

Installed apps, sections, events and notifications map to `paapeos app`, `paapeos sections`, `paapeos events` and `paapeos notifications`. The terminal interface lists installed apps and draws their first screens as tabs, and adds no action of its own; installing and managing them is the command. Each declared section the server lets the reader see is a tab after the modules': what it shows first (a personal section's data, [ADR 25](../adr/0025-personal-modules.md)), then its apps; a private one is not listed. The route where an installed app reads back what it was granted has no command: the app calls it, with its own secret.

Pages (`/`, `/apps`...) and their JSON (`/api/v1/overview`, `/api/v1/apps`...) map to the same command: without `--json` it draws the page's screen (`/api/v1/ui/{module}`), with `--json` it prints the JSON API's answer.

| Method | Path | Command | TUI | How |
|---|---|---|---|---|
| `GET` | `/` | `paapeos status` | TUI | module **overview** |
| `GET` | `/overview` | `paapeos status` | TUI | module **overview** |
| `GET` | `/apps` | `paapeos apps` | TUI | module **apps** |
| `GET` | `/media` | `paapeos media` | TUI | module **media** |
| `GET` | `/code` | `paapeos code` | TUI | module **code** |
| `GET` | `/code/repositories` | `paapeos code` | TUI | module **code**, its repositories tab |
| `GET` | `/agents` | `paapeos agents` | TUI | module **agents** |
| `GET` | `/infra/topology` | `paapeos topology` | Gap | paapeos topology |
| `GET` | `/infra` | `paapeos machines` | TUI | module **infra** |
| `GET` | `/infra/machines/{name}` | `paapeos open` | TUI | Enter on a machine of tab **infra** |
| `GET` | `/workloads/{source}/{scope}/{name}` | `paapeos workload` | Gap | no screen of its own yet; paapeos workload, with --logs for an operator |
| `GET` | `/storage` | `paapeos storage` | TUI | module **storage** |
| `GET` | `/network` | `paapeos addresses` | TUI | module **network** |
| `GET` | `/networking` | `paapeos network` | TUI | module **networking** |
| `GET` | `/security` | `paapeos security` | TUI | module **security** |
| `GET` | `/security/services/{id}` | `paapeos security show` | TUI | module **security** |
| `GET` | `/trust` | `paapeos trust status` | TUI | module **security** |
| `GET` | `/trust/house.crt` | `paapeos trust install` | Gap | a file for a browser or a phone; paapeos trust install puts it in this machine's store, after comparing its fingerprint |
| `GET` | `/trust/house.mobileconfig` | `paapeos trust install` | Gap | a file for a browser or a phone; paapeos trust install puts it in this machine's store, after comparing its fingerprint |
| `GET` | `/network/filters/{id}` | `paapeos net filter` | Gap | the Network tab shows every filter, way in and firewall; details and actions with paapeos net, which asks first |
| `GET` | `/network/access/{id}` | `paapeos net access` | Gap | the Network tab shows every filter, way in and firewall; details and actions with paapeos net, which asks first |
| `GET` | `/network/firewalls/{id}` | `paapeos net firewall` | Gap | the Network tab shows every filter, way in and firewall; details and actions with paapeos net, which asks first |
| `GET` | `/games/library` | `paapeos games` | TUI | Enter on a platform of tab **games** |
| `GET` | `/games/computers/{id}/play` | `paapeos games computers` | Gap | the page says what to open on the device that shows it |
| `GET` | `/games/converters/{id}` | `paapeos games` | TUI | Enter on a console of tab **games** |
| `GET` | `/games/send` | `paapeos actions run` | TUI | Enter on a game or on a computer's television of tab **games** |
| `GET` | `/games/play` | `paapeos actions run` | TUI | Enter on a game of the gaming computers of tab **games** |
| `GET` | `/packages` | `paapeos packages` | TUI | tab **packages** |
| `GET` | `/packages/{repository}` | `paapeos packages show` | Gap | the tab lists the repositories; paapeos packages show opens one, and paapeos packages use gives its lines |
| `GET` | `/packages/{repository}/use` | `paapeos packages use` | Gap | the tab lists the repositories; paapeos packages show opens one, and paapeos packages use gives its lines |
| `GET` | `/projects` | `paapeos projects` | TUI | module **code** |
| `GET` | `/projects/{service}/{owner}/{name}` | `paapeos projects show` | Gap | the tab lists the projects; paapeos projects show opens one |
| `GET` | `/media/titles` | `paapeos open` | TUI | module **media**: its libraries |
| `GET` | `/media/titles/{source}/{library}` | `paapeos open` | TUI | Enter on a library of module **media** |
| `GET` | `/media/title/{source}/{item}` | `paapeos open` | TUI | Enter on a title of a library |
| `GET` | `/media/requests` | `paapeos open` | TUI | Enter on the requests at the end of module **media**'s films |
| `GET` | `/media/ask` | `paapeos open` | TUI | Enter on the search at the end of module **media**'s films |
| `GET` | `/media/ask/{source}/{item}` | `paapeos open` | TUI | Enter on a title to ask for, in that search |
| `GET` | `/updates` | `paapeos updates` | TUI | tab **updates** |
| `GET` | `/updates/items/{*item}` | `paapeos updates show` | Gap | the tab lists the items; paapeos updates show opens one |
| `GET` | `/monitoring` | `paapeos monitoring` | TUI | module **monitoring** |
| `GET` | `/monitoring/checks` | `paapeos open` | TUI | Enter on a group of module **monitoring** |
| `GET` | `/ml` | `paapeos ml` | TUI | module **ml** |
| `GET` | `/vault` | `paapeos vault` | TUI | module **vault** |
| `GET` | `/services` | `paapeos tools` | TUI | module **services** |
| `GET` | `/pool` | `paapeos pool` | TUI | tab **pool** |
| `GET` | `/pool/enrol` | `paapeos pool enroll` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `GET` | `/pool/phone` | — | Gap | open it on the phone |
| `GET` | `/pool/tasks/new` | `paapeos tasks run` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `GET` | `/studio/{part}` | `paapeos studio` | TUI | tab **studio**: every part, one after the other |
| `GET` | `/messages/{inbox}/thread` | `paapeos messages show` | TUI | Enter on a conversation of tab **messages** |
| `GET` | `/files/search` | `paapeos files find` | Gap | the files tab shows your roots; paapeos files ls opens a folder, find searches and get downloads |
| `GET` | `/files/{source}` | `paapeos files ls` | Gap | the files tab shows your roots; paapeos files ls opens a folder, find searches and get downloads |
| `GET` | `/study/decks/{deck}` | `paapeos study cards` | TUI | Enter on a deck of tab **study** |
| `GET` | `/study/decks/{deck}/manage` | `paapeos study cards` | TUI | Enter on a deck of tab **study**, then its menu |
| `GET` | `/study/decks/{deck}/cards/{card}` | `paapeos study cards` | TUI | Enter on a card of an opened deck |
| `GET` | `/study/decks/{deck}/review` | `paapeos study review` | TUI | Start on an opened deck, one card at a time |
| `GET` | `/notifications` | `paapeos notifications list` | Gap | a person's own list, with the command |
| `GET` | `/outbox` | `paapeos comms outbox` | Gap | the outbox is a screen of the web and the shell; in the terminal, paapeos comms, which asks first before it sends |
| `GET` | `/settings` | `paapeos settings show` | TUI | tab **settings**: every part, one after the other; Enter runs a button, asking first when it removes something or ends an access |
| `GET` | `/settings/{part}` | `paapeos settings open` | TUI | tab **settings** |
| `GET` | `/settings/{part}/{item}` | `paapeos settings open` | TUI | tab **settings**; forms with `paapeos settings service`, `network`, `interface` and `paapeos people access` |
| `GET` | `/pool/tasks/{id}` | `paapeos tasks show` | TUI | tab **pool**: Enter on a task |
| `GET` | `/lang/{code}` | `--lang` | Gap | chosen once with --lang when the interface starts |
| `GET` | `/theme/{mode}` | `paapeos theme use` | Gap | the terminal's own themes, with `t` |
| `GET` | `/refresh/{state}` | `paapeos tui` | Gap | paapeos tui --interval sets how often it refreshes |
| `GET` | `/login` | `paapeos login` | Gap | sign in with paapeos login |
| `POST` | `/login` | `paapeos login` | Gap | sign in with paapeos login |
| `GET` | `/password` | — | Gap | a user chooses their password in a browser; paaped password does on the server |
| `POST` | `/password` | — | Gap | a user chooses their password in a browser; paaped password does on the server |
| `GET` | `/login/code` | `paapeos login` | Gap | paapeos login --user asks for the code |
| `POST` | `/login/code` | `paapeos login` | Gap | paapeos login --user asks for the code |
| `GET` | `/second-factor` | — | Gap | a user turns it on and off in a browser; paaped second-factor turns it off on the server |
| `POST` | `/second-factor` | — | Gap | a user turns it on and off in a browser; paaped second-factor turns it off on the server |
| `POST` | `/logout` | `paapeos logout` | Gap | sign out with paapeos logout |
| `GET` | `/sessions` | `paapeos devices list` | Gap | a list to act on once; paapeos devices |
| `GET` | `/get` | `paapeos updates programs` | Gap | the Updates tab lists the programs kept; paapeos updates programs gives each file's address, for a device to download |
| `GET` | `/get/{device}` | `paapeos updates programs` | Gap | the steps a person follows on the device itself; paapeos updates programs lists what is kept |
| `GET` | `/get/{key}/{platform}` | `paapeos updates programs` | Gap | the Updates tab lists the programs kept; paapeos updates programs gives each file's address, for a device to download |
| `POST` | `/sessions/revoke` | `paapeos devices revoke` | Gap | a list to act on once; paapeos devices |
| `GET` | `/credentials` | `paapeos agents list` | Gap | a token is shown once; paapeos agents |
| `POST` | `/credentials` | `paapeos agents new` | Gap | a token is shown once; paapeos agents |
| `POST` | `/credentials/revoke` | `paapeos agents revoke` | Gap | a token is shown once; paapeos agents |
| `POST` | `/login/sso` | `paapeos login` | Gap | a browser signs in at the identity provider; paapeos login is approved from such a session |
| `GET` | `/login/provider/{file}` | none | Gap | what the browser's sign-in page draws a provider's own button with |
| `GET` | `/login/sso/callback` | `paapeos login` | Gap | a browser signs in at the identity provider; paapeos login is approved from such a session |
| `POST` | `/login/sso/logout` | none | Gap | the identity provider calls it, never a person |
| `GET` | `/login/continue` | — | Gap | a browser on its way to an application behind the reverse proxy |
| `GET` | `/openid/authorize` | — | Gap | a browser on its way to an application that signs people in with paapeOS |
| `POST` | `/openid/authorize` | — | Gap | a browser on its way to an application that signs people in with paapeOS |
| `GET` | `/openid/confirm` | — | Gap | a code typed in a browser on its way to an application |
| `POST` | `/openid/confirm` | — | Gap | a code typed in a browser on its way to an application |
| `GET` | `/openid/sign-out` | — | Gap | a browser that an application sends to sign out |
| `POST` | `/openid/sign-out` | — | Gap | a browser that an application sends to sign out |
| `GET` | `/login/device` | `paapeos login` | Gap | paapeos login shows the code and waits |
| `POST` | `/login/device` | `paapeos login` | Gap | paapeos login shows the code and waits |
| `GET` | `/login/device/state` | `paapeos login` | Gap | paapeos login shows the code and waits |
| `POST` | `/login/administrator` | — | Gap | the first administrator gives a name in the browser that paaped approve let in |
| `POST` | `/login/known` | — | Gap | a browser that signed out comes back; a program's credential is revoked |
| `POST` | `/sessions/approves` | — | Gap | a choice of one browser, on its Devices page |
| `GET` | `/device/enrol` | — | Gap | open the invitation on the new device |
| `POST` | `/device/enrol` | — | Gap | open the invitation on the new device |
| `POST` | `/device/enrol/name` | — | Gap | open the invitation on the new device |
| `POST` | `/device/enrol/app` | — | Gap | open the invitation on the new device |
| `GET` | `/device/invite` | `paapeos people invite` | Gap | show a single-use link and QR code on the terminal |
| `POST` | `/device/invite` | `paapeos people invite` | Gap | show a single-use link and QR code on the terminal |
| `GET` | `/device` | none | Gap | a person approves in a browser, never a program |
| `POST` | `/device` | none | Gap | a person approves in a browser, never a program |
| `POST` | `/actions/restart` | `paapeos restart` | TUI | Enter on a row with ↻, then the confirmation dialog |
| `POST` | `/actions/command` | `paapeos restart`, `paapeos pool enroll`, `drain`, `resume`, `paapeos tasks run`, `cancel`, `retry` | Gap | the web interface's forms and buttons; the terminal interface restarts with its dialog and only reads the pool |
| `GET` | `/api/v1/context` | `paapeos context` | Gap | a long Markdown document, for a pager |
| `GET` | `/context.md` | `paapeos context` | Gap | a long Markdown document, for a pager |
| `GET` | `/api/v1/routes` | `paapeos routes` | Gap | a reference, not a state |
| `GET` | `/api/v1/version` | `paapeos version` | TUI | help (`?`) |
| `GET` | `/api/v1/schema` | `paapeos schema` | Gap | a reference, not a state |
| `GET` | `/api/v1/docs` | `paapeos docs` | Gap | a reference, not a state; paapeos docs reads the copy compiled in |
| `GET` | `/api/v1/docs/{slug}` | `paapeos docs` | Gap | a reference, not a state; paapeos docs reads the copy compiled in |
| `GET` | `/api/v1/failures` | — | Gap | the words a client shows for a failure; the terminal carries the same ones |
| `POST` | `/api/v1/reports` | `paapeos report` | Gap | the interface keeps what failed; the command shows it and sends it |
| `GET` | `/api/v1/reports` | `paapeos settings open` | TUI | tab **settings**: the Reports part |
| `POST` | `/api/v1/reports/{key}/solved` | `paapeos actions run` | Gap | the settings tab only shows; the command runs the action |
| `GET` | `/api/v1/whoami` | `paapeos whoami` | TUI | help (`?`) |
| `POST` | `/api/v1/device/invite` | `paapeos devices invite` | Gap | show a single-use link and QR code on the terminal |
| `POST` | `/api/v1/device/enrol` | — | Gap | native clients exchange the ticket directly |
| `POST` | `/api/v1/device/approve` | `paapeos devices approve` | Gap | approve a waiting device once with paapeos devices approve |
| `GET` | `/api/v1/device/requests` | — | Gap | a person answers on the home of a browser they signed in with, never a program |
| `GET` | `/api/v1/device/requests/{id}` | — | Gap | a person answers on the home of a browser they signed in with, never a program |
| `POST` | `/api/v1/device/requests/{id}` | `paapeos devices approve` | Gap | a person answers on the home of a browser they signed in with, never a program |
| `POST` | `/api/v1/device/approvals/{id}/undo` | `paapeos devices revoke` | Gap | a person answers on the home of a browser they signed in with, never a program |
| `POST` | `/api/v1/device/offer` | — | Gap | a person answers on the home of a browser they signed in with, never a program |
| `DELETE` | `/api/v1/device/offer` | — | Gap | a person answers on the home of a browser they signed in with, never a program |
| `POST` | `/api/v1/device/invitations` | `paapeos people invite` | Gap | a person answers on the home of a browser they signed in with, never a program |
| `DELETE` | `/api/v1/device/invitations/{id}` | — | Gap | a person answers on the home of a browser they signed in with, never a program |
| `POST` | `/api/v1/device/lookup` | `paapeos devices approve` | Gap | paapeos devices approve shows what asks before approving |
| `POST` | `/api/v1/device/code` | `paapeos login` | Gap | paapeos login shows the code and waits |
| `POST` | `/api/v1/device/token` | `paapeos login` | Gap | paapeos login shows the code and waits |
| `POST` | `/api/v1/session/password` | `paapeos login` | Gap | sign in with paapeos login --user |
| `POST` | `/api/v1/session/code` | `paapeos login` | Gap | paapeos login --user asks for the code |
| `POST` | `/api/v1/session/application` | — | Gap | a window of the desktop or phone client on its way to an application |
| `GET` | `/api/v1/settings` | `paapeos settings show` | TUI | tab **settings** |
| `GET` | `/api/v1/settings/history` | `paapeos settings history` | TUI | tab **settings**: the History part |
| `GET` | `/api/v1/sessions` | `paapeos devices list` | Gap | a list to act on once; paapeos devices |
| `DELETE` | `/api/v1/sessions/{id}` | `paapeos devices revoke` | Gap | a list to act on once; paapeos devices |
| `GET` | `/api/v1/audit` | `paapeos audit` | Gap | no screen yet; paapeos audit |
| `GET` | `/api/v1/credentials` | `paapeos agents list` | Gap | a token is shown once; paapeos agents |
| `POST` | `/api/v1/credentials` | `paapeos agents new` | Gap | a token is shown once; paapeos agents |
| `DELETE` | `/api/v1/credentials/{id}` | `paapeos agents revoke` | Gap | a token is shown once; paapeos agents |
| `GET` | `/api/v1/history/{service}` | `paapeos history` | Gap | no screen yet; paapeos history |
| `POST` | `/api/v1/actions/restart` | `paapeos restart` | TUI | Enter on a row with ↻, then the confirmation dialog |
| `GET` | `/api/v1/actions` | `paapeos actions list` | Gap | the interface runs the restart with its own dialog; any action of the catalog runs with paapeos actions run |
| `POST` | `/api/v1/actions/{id}` | `paapeos actions run` | Gap | the interface runs the restart with its own dialog; any action of the catalog runs with paapeos actions run |
| `GET` | `/api/v1/operations/{id}` | `paapeos actions operation` | Gap | the interface runs the restart with its own dialog; any action of the catalog runs with paapeos actions run |
| `GET` | `/api/v1/workloads/{source}/{scope}/{name}` | `paapeos workload` | Gap | no screen of its own yet; paapeos workload, with --logs for an operator |
| `GET` | `/api/v1/workloads/{source}/{scope}/{name}/logs` | `paapeos workload` | Gap | no screen of its own yet; paapeos workload, with --logs for an operator |
| `GET` | `/api/v1/overview` | `paapeos status` | TUI | module **overview** |
| `GET` | `/api/v1/apps` | `paapeos apps` | TUI | module **apps** |
| `GET` | `/api/v1/media` | `paapeos media` | TUI | module **media** |
| `GET` | `/api/v1/code` | `paapeos code` | TUI | module **code** |
| `GET` | `/api/v1/agents` | `paapeos agents` | TUI | module **agents** |
| `GET` | `/api/v1/infra/topology` | `paapeos topology` | Gap | paapeos topology |
| `GET` | `/api/v1/ui/infra/topology` | `paapeos topology` | Gap | paapeos topology |
| `GET` | `/api/v1/infra` | `paapeos machines` | TUI | module **infra** |
| `GET` | `/api/v1/storage` | `paapeos storage` | TUI | module **storage** |
| `GET` | `/api/v1/network` | `paapeos addresses` | TUI | module **network** |
| `GET` | `/api/v1/networking` | `paapeos network` | TUI | module **networking** |
| `GET` | `/api/v1/security` | `paapeos security` | TUI | module **security** |
| `GET` | `/api/v1/security/services/{id}` | `paapeos security show` | TUI | module **security** |
| `GET` | `/api/v1/trust` | `paapeos trust status` | TUI | module **security** |
| `GET` | `/api/v1/monitoring` | `paapeos monitoring` | TUI | module **monitoring** |
| `GET` | `/api/v1/ml` | `paapeos ml` | TUI | module **ml** |
| `GET` | `/api/v1/vault` | `paapeos vault` | TUI | module **vault** |
| `GET` | `/api/v1/services` | `paapeos tools` | TUI | module **services** |
| `GET` | `/api/v1/inventory` | `paapeos inventory` | Gap | no screen yet; paapeos inventory |
| `GET` | `/api/v1/adapters` | `paapeos adapters` | Gap | a reference, not a state |
| `GET` | `/api/v1/ui/{module}` | `paapeos ui` | TUI | module list (all modules) |
| `GET` | `/sections/{id}` | `paapeos sections` | TUI | a tab per declared section, after the modules |
| `GET` | `/apps/{id}/screens/{widget}` | `paapeos open` | TUI | Enter on the app in its section; `1` to `4` for its places, Enter on a row for a detail |
| `GET` | `/api/v1/sections` | `paapeos sections` | Gap | a reference, not a state |
| `GET` | `/api/v1/sections/{id}/apps` | `paapeos sections` | TUI | a tab per declared section, after the modules |
| `GET` | `/api/v1/sections/{id}/data` | `paapeos sections` | Gap | JSON for programs: `paapeos sections <id> --data`; the section's tab draws its screen |
| `GET` | `/api/v1/sections/{id}/screen` | `paapeos sections` | TUI | a tab per declared section, after the modules |
| `GET` | `/api/v1/apps/installed` | `paapeos app list` | TUI | an installed app's tab, which opens its first screen |
| `POST` | `/api/v1/apps/installed` | `paapeos app install` | Gap | the interface lists installed apps and draws their screens; installing and managing them is the command, which asks first where it is destructive |
| `GET` | `/api/v1/apps/installed/{id}` | `paapeos app show` | Gap | the interface lists installed apps and draws their screens; installing and managing them is the command, which asks first where it is destructive |
| `PUT` | `/api/v1/apps/installed/{id}` | `paapeos app update` | Gap | the interface lists installed apps and draws their screens; installing and managing them is the command, which asks first where it is destructive |
| `DELETE` | `/api/v1/apps/installed/{id}` | `paapeos app remove` | Gap | the interface lists installed apps and draws their screens; installing and managing them is the command, which asks first where it is destructive |
| `POST` | `/api/v1/apps/installed/{id}/enable` | `paapeos app enable` | Gap | the interface lists installed apps and draws their screens; installing and managing them is the command, which asks first where it is destructive |
| `POST` | `/api/v1/apps/installed/{id}/disable` | `paapeos app disable` | Gap | the interface lists installed apps and draws their screens; installing and managing them is the command, which asks first where it is destructive |
| `GET` | `/api/v1/apps/installed/{id}/screens/{widget}` | `paapeos app screen` | TUI | an installed app's tab, which opens its first screen |
| `GET` | `/api/v1/apps/installed/{id}/pictures/{picture}` | — | Gap | a terminal draws no images and says their words; paapeos actions run --file sends an app a file |
| `POST` | `/api/v1/apps/installed/{id}/actions/{action}` | `paapeos app run` | Gap | the interface lists installed apps and draws their screens; installing and managing them is the command, which asks first where it is destructive |
| `GET` | `/api/v1/apps/search` | `paapeos app search` | Gap | the search of the interface (/) finds tabs, things and actions; the global search is the command |
| `GET` | `/api/v1/apps/requests` | `paapeos requests` | TUI | module **overview**, as the panel of app requests |
| `GET` | `/api/v1/apps/self/capabilities/{capability}` | none | Gap | called by an installed app, with its own secret |
| `GET` | `/api/v1/events` | `paapeos events` | Gap | a feed to follow, for a terminal of its own: paapeos events --follow |
| `GET` | `/api/v1/events/stream` | `paapeos events --follow` | Gap | a feed to follow, for a terminal of its own: paapeos events --follow |
| `GET` | `/api/v1/notifications` | `paapeos notifications list` | Gap | a person's own list, with the command |
| `POST` | `/api/v1/notifications/read` | `paapeos notifications read` | Gap | a person's own list, with the command |
| `GET` | `/api/v1/notifications/subscriptions` | `paapeos notifications subscriptions` | Gap | a person's own list, with the command |
| `PUT` | `/api/v1/notifications/subscriptions` | `paapeos notifications subscribe` | Gap | a person's own list, with the command |
| `POST` | `/api/v1/ui/open` | `paapeos open` | TUI | Enter on a conversation, a deck, a library of films or a title (a task opens from the Pool tab; other places with paapeos open) |
| `POST` | `/api/v1/qr` | `paapeos command` | Gap | a terminal shows the text of a secret; it has no picture to draw |
| `POST` | `/api/v1/commands` | `paapeos command` | Gap | the terminal interface runs the restart with its own dialog; any other command of a screen runs with paapeos command |
| `GET` | `/api/v1/network/filters/{id}` | `paapeos net filter` | Gap | the Network tab shows every filter, way in and firewall; details and actions with paapeos net, which asks first |
| `GET` | `/api/v1/network/firewalls/{id}` | `paapeos net firewall` | Gap | the Network tab shows every filter, way in and firewall; details and actions with paapeos net, which asks first |
| `GET` | `/api/v1/network/access/{id}` | `paapeos net access` | Gap | the Network tab shows every filter, way in and firewall; details and actions with paapeos net, which asks first |
| `GET` | `/api/v1/network/filters/{id}/queries` | `paapeos net queries` | Gap | the Network tab shows every filter, way in and firewall; details and actions with paapeos net, which asks first |
| `POST` | `/api/v1/network/actions` | `paapeos net pause` | Gap | the Network tab shows every filter, way in and firewall; details and actions with paapeos net, which asks first |
| `GET` | `/api/v1/comms/channels` | `paapeos comms channels` | Gap | the outbox is a screen of the web and the shell; in the terminal, paapeos comms, which asks first before it sends |
| `GET` | `/api/v1/comms/outbox/ui` | `paapeos comms outbox` | Gap | the outbox is a screen of the web and the shell; in the terminal, paapeos comms, which asks first before it sends |
| `GET` | `/api/v1/comms/outbox` | `paapeos comms outbox` | Gap | the outbox is a screen of the web and the shell; in the terminal, paapeos comms, which asks first before it sends |
| `POST` | `/api/v1/comms/send` | `paapeos comms send` | Gap | the outbox is a screen of the web and the shell; in the terminal, paapeos comms, which asks first before it sends |
| `POST` | `/api/v1/comms/test` | `paapeos comms test` | Gap | the outbox is a screen of the web and the shell; in the terminal, paapeos comms, which asks first before it sends |
| `POST` | `/api/v1/comms/outbox/{id}/retry` | `paapeos comms retry` | Gap | the outbox is a screen of the web and the shell; in the terminal, paapeos comms, which asks first before it sends |
| `GET` | `/api/v1/home` | `paapeos home` | TUI | tab **home** |
| `GET` | `/api/v1/home/ui` | `paapeos home` | TUI | tab **home** |
| `POST` | `/api/v1/home/actions` | `paapeos home act` | TUI | tab **home**: one button per device, Enter presses it, and what opens the house asks first |
| `GET` | `/api/v1/games` | `paapeos games` | TUI | tab **games** |
| `GET` | `/api/v1/games/ui` | `paapeos games` | TUI | tab **games** |
| `GET` | `/api/v1/games/consoles` | `paapeos games` | TUI | tab **games** |
| `GET` | `/api/v1/games/televisions` | `paapeos games televisions` | TUI | the page of a game of tab **games** lists them |
| `GET` | `/api/v1/games/sent` | — | Gap | a television asks it for itself, with its own credential |
| `POST` | `/api/v1/games/sent/{id}` | — | Gap | a television answers for itself, with its own credential |
| `GET` | `/api/v1/games/play` | `paapeos games play` | TUI | tab **games** |
| `GET` | `/api/v1/games/computers` | `paapeos games computers` | TUI | tab **games** |
| `GET` | `/api/v1/games/computers/ui` | `paapeos games computers` | TUI | tab **games** |
| `GET` | `/api/v1/games/library` | `paapeos games` | TUI | Enter on a platform of tab **games** |
| `GET` | `/api/v1/games/library/ui` | `paapeos games` | TUI | Enter on a platform of tab **games** |
| `GET` | `/api/v1/games/{service}/{id}/cover` | — | Gap | a terminal draws no images; the games screens of a browser do |
| `GET` | `/api/v1/games/{service}/covers` | — | Gap | a terminal draws no images; a television asks for them in groups |
| `GET` | `/api/v1/files` | `paapeos files` | TUI | tab **files** |
| `GET` | `/api/v1/files/ui` | `paapeos files` | TUI | tab **files** |
| `GET` | `/api/v1/files/search` | `paapeos files find` | Gap | the files tab shows your roots; paapeos files ls opens a folder, find searches and get downloads |
| `GET` | `/api/v1/files/archive` | `paapeos files get` | Gap | the files tab shows your roots; paapeos files ls opens a folder, find searches and get downloads |
| `PUT` | `/api/v1/files/sent` | `paapeos actions run` | Gap | a terminal draws no images and says their words; paapeos actions run --file sends an app a file |
| `GET` | `/api/v1/files/recent` | `paapeos files recent` | Gap | the interface only shows your roots; paapeos files changes them, and lists the trash, the uploads and what is recent |
| `GET` | `/api/v1/files/{source}` | `paapeos files ls` | Gap | the files tab shows your roots; paapeos files ls opens a folder, find searches and get downloads |
| `GET` | `/api/v1/files/{source}/item` | `paapeos files ls` | Gap | the files tab shows your roots; paapeos files ls opens a folder, find searches and get downloads |
| `GET` | `/api/v1/files/{source}/content` | `paapeos files get` | Gap | the files tab shows your roots; paapeos files ls opens a folder, find searches and get downloads |
| `GET` | `/api/v1/files/{source}/thumb` | `paapeos files thumb` | Gap | the interface only shows your roots; paapeos files changes them, and lists the trash, the uploads and what is recent |
| `GET` | `/api/v1/files/{source}/trash` | `paapeos files trash` | Gap | the interface only shows your roots; paapeos files changes them, and lists the trash, the uploads and what is recent |
| `GET` | `/api/v1/files/{source}/uploads` | `paapeos files uploads` | Gap | the interface only shows your roots; paapeos files changes them, and lists the trash, the uploads and what is recent |
| `GET` | `/api/v1/files/{source}/uploads/{upload}` | `paapeos files put` | Gap | the interface only shows your roots; paapeos files changes them, and lists the trash, the uploads and what is recent |
| `PUT` | `/api/v1/files/{source}/uploads/{upload}` | `paapeos files put` | Gap | the interface only shows your roots; paapeos files changes them, and lists the trash, the uploads and what is recent |
| `GET` | `/api/v1/packages` | `paapeos packages` | TUI | tab **packages** |
| `GET` | `/api/v1/packages/ui` | `paapeos packages` | TUI | tab **packages** |
| `GET` | `/api/v1/packages/repositories/{repository}` | `paapeos packages show` | Gap | the tab lists the repositories; paapeos packages show opens one, and paapeos packages use gives its lines |
| `GET` | `/api/v1/packages/repositories/{repository}/ways` | `paapeos packages use` | Gap | the tab lists the repositories; paapeos packages show opens one, and paapeos packages use gives its lines |
| `GET` | `/api/v1/projects` | `paapeos projects` | TUI | module **code** |
| `GET` | `/api/v1/projects/ui` | `paapeos projects` | TUI | module **code** |
| `GET` | `/api/v1/projects/{service}/{owner}/{name}` | `paapeos projects show` | Gap | the tab lists the projects; paapeos projects show opens one |
| `GET` | `/api/v1/updates/programs` | `paapeos updates programs` | Gap | the Updates tab lists the programs kept; paapeos updates programs gives each file's address, for a device to download |
| `GET` | `/api/v1/updates/programs/{key}` | `paapeos updates programs` | Gap | the Updates tab lists the programs kept; paapeos updates programs gives each file's address, for a device to download |
| `GET` | `/api/v1/updates/programs/{key}/files/{platform}` | `paapeos updates programs` | Gap | the Updates tab lists the programs kept; paapeos updates programs gives each file's address, for a device to download |
| `GET` | `/api/v1/updates` | `paapeos updates list` | TUI | tab **updates** |
| `GET` | `/api/v1/updates/ui` | `paapeos updates` | TUI | tab **updates** |
| `GET` | `/api/v1/updates/runs` | `paapeos updates runs` | Gap | the Updates tab shows what is available and when; paapeos updates acts, and any action runs with paapeos actions run |
| `GET` | `/api/v1/study` | `paapeos study` | TUI | tab **study** |
| `GET` | `/api/v1/study/ui` | `paapeos study` | TUI | tab **study** |
| `POST` | `/api/v1/study/decks` | `paapeos study new` | Gap | the interface opens, reviews and deletes a deck, but has no text box; paapeos study new, add, update-card and delete-card |
| `DELETE` | `/api/v1/study/decks/{id}` | `paapeos study delete-deck` | TUI | the button of the deck's own menu, which asks first |
| `GET` | `/api/v1/study/decks/{id}/cards` | `paapeos study cards` | TUI | an opened deck: its cards, fronts only |
| `POST` | `/api/v1/study/decks/{id}/cards` | `paapeos study add` | Gap | the interface opens, reviews and deletes a deck, but has no text box; paapeos study new, add, update-card and delete-card |
| `GET` | `/api/v1/study/decks/{id}/due` | `paapeos study due` | TUI | an opened deck and its review |
| `GET` | `/api/v1/study/decks/{id}/due/ui` | `paapeos study due` | TUI | an opened deck and its review |
| `POST` | `/api/v1/study/cards/{id}/review` | `paapeos study review` | TUI | the grades of a review |
| `PUT` | `/api/v1/study/cards/{id}` | `paapeos study update-card` | Gap | the interface opens, reviews and deletes a deck, but has no text box; paapeos study new, add, update-card and delete-card |
| `DELETE` | `/api/v1/study/cards/{id}` | `paapeos study delete-card` | Gap | the interface opens, reviews and deletes a deck, but has no text box; paapeos study new, add, update-card and delete-card |
| `GET` | `/api/v1/messages` | `paapeos messages` | TUI | tab **messages** |
| `GET` | `/api/v1/messages/ui` | `paapeos messages` | TUI | tab **messages** |
| `GET` | `/api/v1/messages/{inbox}/thread` | `paapeos messages show` | TUI | Enter on a conversation of tab **messages** |
| `GET` | `/api/v1/messages/{inbox}/thread/ui` | `paapeos messages show` | TUI | Enter on a conversation of tab **messages** |
| `POST` | `/api/v1/messages/{inbox}/read` | `paapeos messages read` | TUI | the button of an opened conversation |
| `POST` | `/api/v1/messages/{inbox}/reply` | `paapeos messages reply` | Gap | the interface opens a conversation and marks it read, but has no text box; paapeos messages reply answers |
| `GET` | `/api/v1/studio/ui` | `paapeos studio` | TUI | tab **studio** |
| `GET` | `/api/v1/studio/photos` | `paapeos studio photos` | TUI | tab **studio** |
| `GET` | `/api/v1/studio/photos/ui` | `paapeos studio photos` | TUI | tab **studio** |
| `GET` | `/api/v1/studio/photos/search` | `paapeos studio photos` | Gap | the tab shows the Studio; paapeos studio photos --search |
| `GET` | `/api/v1/studio/photos/{service}/{id}/thumbnail` | `paapeos studio thumbnail` | Gap | a terminal draws no images; paapeos studio thumbnail writes it to a file |
| `GET` | `/api/v1/studio/images` | `paapeos studio images` | TUI | tab **studio** |
| `GET` | `/api/v1/studio/images/ui` | `paapeos studio images` | TUI | tab **studio** |
| `POST` | `/api/v1/studio/images` | `paapeos studio generate` | Gap | the tab only reads the Studio; the command acts |
| `GET` | `/api/v1/studio/images/{service}/{job}` | `paapeos studio image` | Gap | the tab only reads the Studio; the command acts |
| `GET` | `/api/v1/studio/images/{service}/{job}/{index}` | `paapeos studio image` | Gap | a terminal draws no images; paapeos studio thumbnail writes it to a file |
| `GET` | `/api/v1/studio/videos` | `paapeos studio videos` | TUI | tab **studio** |
| `GET` | `/api/v1/studio/videos/ui` | `paapeos studio videos` | TUI | tab **studio** |
| `POST` | `/api/v1/studio/videos` | `paapeos studio video` | Gap | the tab only reads the Studio; the command acts |
| `GET` | `/api/v1/studio/games` | `paapeos studio games` | TUI | tab **studio** |
| `GET` | `/api/v1/studio/games/ui` | `paapeos studio games` | TUI | tab **studio** |
| `POST` | `/api/v1/studio/games/{project}/builds` | `paapeos studio build` | Gap | the tab only reads the Studio; the command acts |
| `POST` | `/api/v1/pool/enrolments` | `paapeos pool enroll` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `GET` | `/api/v1/pool/machines` | `paapeos pool machines` | TUI | tab **pool**: the machines, with CPU and memory meters |
| `GET` | `/api/v1/pool/machines/{id}` | `paapeos pool show` | TUI | tab **pool**: Enter on a machine |
| `DELETE` | `/api/v1/pool/machines/{id}` | `paapeos pool remove` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `POST` | `/api/v1/pool/machines/{id}/drain` | `paapeos pool drain`, `paapeos pool resume` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `PUT` | `/api/v1/pool/machines/{id}/labels` | `paapeos pool label` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `POST` | `/api/v1/tasks` | `paapeos tasks run` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `GET` | `/api/v1/tasks` | `paapeos tasks list` | TUI | tab **pool**: the newest tasks |
| `GET` | `/api/v1/tasks/{id}` | `paapeos tasks show` | TUI | tab **pool**: Enter on a task |
| `GET` | `/api/v1/tasks/{id}/logs` | `paapeos tasks logs` | TUI | tab **pool**: Enter on a task shows the end of its output |
| `GET` | `/api/v1/tasks/{id}/artifacts` | `paapeos tasks artifacts` | Gap | the studio tab lists the files of its jobs; any task's with paapeos tasks artifacts |
| `GET` | `/api/v1/tasks/{id}/artifacts/{generation}/{*name}` | `paapeos tasks artifacts` | Gap | a file to save, with paapeos tasks artifacts ID GENERATION/NAME |
| `POST` | `/api/v1/tasks/{id}/cancel` | `paapeos tasks cancel` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `POST` | `/api/v1/tasks/{id}/retry` | `paapeos tasks retry` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `PUT` | `/api/v1/pool/bundles/{digest}` | `paapeos pool bundles add` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `GET` | `/api/v1/pool/bundles` | `paapeos pool bundles` | Gap | a list to read while adding or removing one, with paapeos pool bundles |
| `DELETE` | `/api/v1/pool/bundles/{digest}` | `paapeos pool bundles remove` | Gap | the interface only reads the pool; the command acts, and asks first where it is destructive |
| `GET` | `/api/v1/pool/attempts/bundles/{digest}` | — (`paapeos-agent run`) | Gap | called by `paapeos-agent`, with the machine's own credential |
| `POST` | `/api/v1/pool/join` | — (`paapeos-agent join`) | Gap | on the new machine, with a token from `paapeos pool enroll` |
| `POST` | `/api/v1/pool/session` | — (`paapeos-agent run`) | Gap | called by `paapeos-agent`, with the machine's own credential |
| `POST` | `/api/v1/pool/heartbeat` | — (`paapeos-agent run`) | Gap | called by `paapeos-agent`, with the machine's own credential |
| `POST` | `/api/v1/pool/work` | — (`paapeos-agent run`) | Gap | called by `paapeos-agent`, with the machine's own credential |
| `POST` | `/api/v1/pool/attempts/start` | — (`paapeos-agent run`) | Gap | called by `paapeos-agent`, with the machine's own credential |
| `POST` | `/api/v1/pool/attempts/logs` | — (`paapeos-agent run`) | Gap | called by `paapeos-agent`, with the machine's own credential |
| `PUT` | `/api/v1/pool/attempts/artifacts` | — (`paapeos-agent run`) | Gap | called by `paapeos-agent`, with the machine's own credential |
| `POST` | `/api/v1/pool/attempts/report` | — (`paapeos-agent run`) | Gap | called by `paapeos-agent`, with the machine's own credential |
| `POST` | `/mcp` | `paapeos call` | Gap | a bridge for agents |
| `GET` | `/.well-known/openid-configuration` | — | Gap | asked by an application, never by a person |
| `GET` | `/openid/keys` | — | Gap | asked by an application, never by a person |
| `POST` | `/openid/token` | — | Gap | asked by an application, never by a person |
| `GET` | `/openid/userinfo` | — | Gap | asked by an application, never by a person |
| `POST` | `/openid/userinfo` | — | Gap | asked by an application, never by a person |
| `GET` | `/healthz` | `paapeos ping` | TUI | help (`?`) |
| `GET` | `/forward-auth` | — | Gap | asked by the reverse proxy, never by a person |
| `GET` | `/assets/{file}` | — | Gap | the web interface's files |
| `GET` | `/api/v1/media/requests/search` | `paapeos call media_find` | Gap | the television and the shell have their own screens; a command finds what the house has and what can be asked for |
| `GET` | `/api/v1/media/requests` | `paapeos call media_requests` | Gap | the television and the shell have their own screens; a command follows the requests |
| `GET` | `/api/v1/media/search` | `paapeos call media_find` | Gap | the television and the shell have their own screens; a command finds what the house has and what can be asked for |
| `POST` | `/api/v1/media/requests/{source}` | `paapeos actions run media_request` | Gap | the television and the shell have their own screens; a command asks for a title |
| `GET` | `/api/v1/media/requests/{source}/title/{item}` | `paapeos call media_wanted` | Gap | the television and the shell have their own screens; a command reads the seasons of a title |
| `DELETE` | `/api/v1/media/requests/{source}/{request}` | `paapeos actions run media_request_cancel` | Gap | the television and the shell have their own screens; a command takes a request back |
| `GET` | `/api/v1/media/requests/{source}/picture/{item}` | — | Gap | the television request screen |
| `GET` | `/api/v1/media/catalog` | — | Gap | the television catalogue and native media decoder |
| `GET` | `/api/v1/media/home` | `paapeos call media_title` | Gap | the television and the shell have their own screens; a command reads the shelves |
| `GET` | `/api/v1/media/catalog/{source}/titles/{library}` | — | Gap | the television catalogue and native media decoder |
| `GET` | `/api/v1/media/catalog/{source}/title/{item}` | `paapeos call media_title` | Gap | the television and the shell have their own screens; a command reads a title |
| `GET` | `/api/v1/media/catalog/{source}/picture/{item}` | — | Gap | the television catalogue and native media decoder |
| `GET` | `/api/v1/media/catalog/{source}/pictures` | — | Gap | the television catalogue and native media decoder |
| `GET` | `/api/v1/media/catalog/{source}/{library}` | — | Gap | the television catalogue and native media decoder |
| `POST` | `/api/v1/media/catalog/{source}/play` | — | Gap | the television catalogue and native media decoder |
| `GET` | `/api/v1/media/players` | `paapeos call media_players` | Gap | the television and the shell have their own screens; a command lists the players |
| `POST` | `/api/v1/media/catalog/{source}/watch` | `paapeos actions run media_watch` | Gap | the television and the shell have their own screens; a command plays on another device |
| `GET` | `/api/v1/media/watch/{id}` | `paapeos actions operation` | Gap | the television and the shell have their own screens; the operation of media_watch says how it ended |
| `GET` | `/api/v1/media/stream/{id}` | — | Gap | the television catalogue and native media decoder |
| `GET` | `/api/v1/media/subtitles` | `paapeos call media_subtitles` | Gap | the television and the shell have their own screens; a command reads the subtitles of a title |
| `POST` | `/api/v1/media/subtitles/{source}` | `paapeos actions run media_subtitle` | Gap | the television and the shell have their own screens; a command asks for a subtitle |
| `GET` | `/tv/` | — | Gap | optional television application, when configured |
| `GET` | `/tv/{file}` | — | Gap | optional television assets, when configured |
| `GET` | `/shell` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `GET` | `/shell/theme.css` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `GET` | `/shell/figure` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `GET` | `/theme.css` | — | Gap | the colours of the web pages; the terminal has themes of its own |
| `GET` | `/shell/wallpapers/night-city.webp` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `GET` | `/shell/wallpapers/{file}` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `GET` | `/shell/assets/{file}` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `GET` | `/shell/logos/{file}` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `GET` | `/api/v1/menu` | `paapeos sections` | TUI | the order of the tabs, the group of each and those turned off (all modules) |
| `GET` | `/api/v1/shell/prefs` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `PUT` | `/api/v1/shell/prefs` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `GET` | `/api/v1/shell/themes` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `POST` | `/api/v1/shell/themes/check` | — | Gap | the visual shell's own: its files, and the preferences of the person signed in to it |
| `GET` | `/manifest.webmanifest` | — | Gap | installs the web interface as an app |
| `GET` | `/sw.js` | — | Gap | the web interface's service worker |
| `GET` | `/install` | — | Gap | fetched by the machine being installed, before it has any paapeOS program; `paapeos pool enroll` prints the join command |
| `GET` | `/install.ps1` | — | Gap | fetched by the machine being installed, before it has any paapeOS program; `paapeos pool enroll` prints the join command |
| `GET` | `/offline` | — | Gap | the web interface's offline page |

## Terminal interface keys and their commands

| Key | In the interface | On the command line |
|---|---|---|
| `0` to `9` | open an area of the overview | `paapeos <module>` |
| `Enter` | open what is chosen; do what a line says, after the question | `paapeos open`, `paapeos restart`, `paapeos actions run` |
| `Tab` | the figure, or the list behind it | the list is what the command prints |
| `[` `]` | the thing before or after; the tab, on a screen without one | |
| `Esc` | up one level | |
| `/` | search tabs, things of the figures and actions of the screen | `paapeos app search` for the global search |
| `f` | filter the list | `paapeos <module> \| grep` |
| `x` | what may be done here | `paapeos actions` for the whole catalog |
| `y` | copy the command | |
| `?` | every key, the server and who you are | `paapeos whoami` |

The overview itself is `paapeos status`, which draws the same on a terminal and prints text into a pipe.

`y` in the terminal interface copies the command that shows what is highlighted: `paapeos <module>` for a module, `paapeos restart <source>/<scope>/<kind>/<name>` on a row that can restart. The confirmation dialog of the interface and the `[y/N]` question of `paapeos restart` are the same step; `--yes` skips the question on the command line only.

In the Pool tab, `Enter` on a machine or a task opens it, and `Esc` or `Backspace` comes back; `y` copies `paapeos pool`, `paapeos pool show <id>` or `paapeos tasks show <id>`. The tab draws the pool from its JSON (`/api/v1/pool/machines`, `/api/v1/tasks`), so it shows every task's state, why it waits, its current attempt, when each machine was last heard from and what the scheduler thought of every machine.
