# Command line and terminal interface parity

Every route of the server's catalog (`GET /api/v1/routes`, declared once in `paapeos_web::routes`) is reachable from the `paapeos` command, and, where it makes sense, from its terminal interface (`paapeos tui`). The same table is in code, in `paapeos_cli::parity::ROUTES`, and tests in `crates/paapeos-cli/tests/parity.rs` fail when:

- a route of the catalog has no entry in `ROUTES`, or an entry names a route that no longer exists;
- an entry names a command or an option that `paapeos` does not have;
- a module has no place in the terminal interface;
- this document has no row for a route, or `docs/reference/cli.md` has no section for a command.

So a new route cannot ship without a command, and a new command cannot ship without its documentation.

Each row is classified for the terminal interface:

- **TUI**: reachable in the interface (a module, the header or the restart dialog).
- **Gap**: only on the command line, with the reason. A gap is a decision, not an oversight; closing one means adding the screen and changing the row.

Pages (`/`, `/apps`...) and their JSON (`/api/v1/overview`, `/api/v1/apps`...) map to the same command: without `--json` it draws the page's screen (`/api/v1/ui/{module}`), with `--json` it prints the JSON API's answer.

| Method | Path | Command | TUI | How |
|---|---|---|---|---|
| `GET` | `/` | `paapeos status` | TUI | module **overview** |
| `GET` | `/apps` | `paapeos apps` | TUI | module **apps** |
| `GET` | `/media` | `paapeos media` | TUI | module **media** |
| `GET` | `/code` | `paapeos code` | TUI | module **code** |
| `GET` | `/agents` | `paapeos agents` | TUI | module **agents** |
| `GET` | `/infra` | `paapeos infra` | TUI | module **infra** |
| `GET` | `/storage` | `paapeos storage` | TUI | module **storage** |
| `GET` | `/network` | `paapeos dns` | TUI | module **network** |
| `GET` | `/monitoring` | `paapeos monitoring` | TUI | module **monitoring** |
| `GET` | `/ml` | `paapeos ml` | TUI | module **ml** |
| `GET` | `/vault` | `paapeos vault` | TUI | module **vault** |
| `GET` | `/services` | `paapeos services` | TUI | module **services** |
| `GET` | `/lang/{code}` | `--lang` | Gap | chosen once with --lang when the interface starts |
| `GET` | `/theme/{mode}` | `--no-color` | Gap | the terminal's own colours |
| `GET` | `/refresh/{state}` | `paapeos tui` | Gap | paapeos tui --interval sets how often it refreshes |
| `GET` | `/login` | `paapeos login` | Gap | sign in with paapeos login |
| `POST` | `/login` | `paapeos login` | Gap | sign in with paapeos login |
| `POST` | `/logout` | `paapeos logout` | Gap | sign out with paapeos logout |
| `GET` | `/sessions` | `paapeos sessions list` | Gap | a list to act on once; paapeos sessions |
| `POST` | `/sessions/revoke` | `paapeos sessions revoke` | Gap | a list to act on once; paapeos sessions |
| `GET` | `/login/device` | `paapeos login` | Gap | paapeos login shows the code and waits |
| `POST` | `/login/device` | `paapeos login` | Gap | paapeos login shows the code and waits |
| `GET` | `/device` | none | Gap | a person approves in a browser, never a program |
| `POST` | `/device` | none | Gap | a person approves in a browser, never a program |
| `POST` | `/actions/restart` | `paapeos restart` | TUI | Enter on a row with ↻, then the confirmation dialog |
| `GET` | `/api/v1/context` | `paapeos context` | Gap | a long Markdown document, for a pager |
| `GET` | `/context.md` | `paapeos context` | Gap | a long Markdown document, for a pager |
| `GET` | `/api/v1/routes` | `paapeos routes` | Gap | a reference, not a state |
| `GET` | `/api/v1/version` | `paapeos version` | TUI | header |
| `GET` | `/api/v1/whoami` | `paapeos whoami` | TUI | header |
| `POST` | `/api/v1/device/code` | `paapeos login` | Gap | paapeos login shows the code and waits |
| `POST` | `/api/v1/device/token` | `paapeos login` | Gap | paapeos login shows the code and waits |
| `GET` | `/api/v1/sessions` | `paapeos sessions list` | Gap | a list to act on once; paapeos sessions |
| `DELETE` | `/api/v1/sessions/{id}` | `paapeos sessions revoke` | Gap | a list to act on once; paapeos sessions |
| `GET` | `/api/v1/audit` | `paapeos audit` | Gap | no screen yet; paapeos audit |
| `GET` | `/api/v1/history/{service}` | `paapeos history` | Gap | no screen yet; paapeos history |
| `POST` | `/api/v1/actions/restart` | `paapeos restart` | TUI | Enter on a row with ↻, then the confirmation dialog |
| `GET` | `/api/v1/overview` | `paapeos status` | TUI | module **overview** |
| `GET` | `/api/v1/apps` | `paapeos apps` | TUI | module **apps** |
| `GET` | `/api/v1/media` | `paapeos media` | TUI | module **media** |
| `GET` | `/api/v1/code` | `paapeos code` | TUI | module **code** |
| `GET` | `/api/v1/agents` | `paapeos agents` | TUI | module **agents** |
| `GET` | `/api/v1/infra` | `paapeos infra` | TUI | module **infra** |
| `GET` | `/api/v1/storage` | `paapeos storage` | TUI | module **storage** |
| `GET` | `/api/v1/network` | `paapeos dns` | TUI | module **network** |
| `GET` | `/api/v1/monitoring` | `paapeos monitoring` | TUI | module **monitoring** |
| `GET` | `/api/v1/ml` | `paapeos ml` | TUI | module **ml** |
| `GET` | `/api/v1/vault` | `paapeos vault` | TUI | module **vault** |
| `GET` | `/api/v1/services` | `paapeos services` | TUI | module **services** |
| `GET` | `/api/v1/inventory` | `paapeos inventory` | Gap | no screen yet; paapeos inventory |
| `GET` | `/api/v1/adapters` | `paapeos adapters` | Gap | a reference, not a state |
| `GET` | `/api/v1/ui/{module}` | `paapeos ui` | TUI | module list (all modules) |
| `POST` | `/mcp` | `paapeos call` | Gap | a bridge for agents |
| `GET` | `/healthz` | `paapeos ping` | TUI | header |
| `GET` | `/assets/{file}` | — | Gap | the web interface's files |
| `GET` | `/manifest.webmanifest` | — | Gap | installs the web interface as an app |
| `GET` | `/sw.js` | — | Gap | the web interface's service worker |
| `GET` | `/offline` | — | Gap | the web interface's offline page |

## Terminal interface keys and their commands

`y` in the terminal interface copies the command that shows what is highlighted: `paapeos <module>` for a module, `paapeos restart <namespace>/<kind>/<name>` on a row that can restart. The confirmation dialog of the interface and the `[y/N]` question of `paapeos restart` are the same step; `--yes` skips the question on the command line only.
