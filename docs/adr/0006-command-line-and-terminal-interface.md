# 6. A command line and terminal interface over the JSON API

Date: 2026-12-14. Status: accepted.

## Context

The owner operates the homelab from a terminal as often as from a browser,
and AI agents that run in a shell want a command they can call. paapeOS
already serves every module as JSON (`/api/v1/<module>`), every screen as
generic blocks (`/api/v1/ui/{module}`, [ADR 3](0003-core-as-a-stable-api.md))
and every tool over MCP. The command has to run on Linux, macOS and Windows.

Two shapes were possible: a command that reads the configuration and the
services itself (a second server in a terminal), or a client of a running
server.

## Decision

- **A client, not a second server.** `paapeos` (crate `paapeos-cli`) talks to
  a running `paaped` over HTTP through a typed client (`paapeos-client`) that
  reads answers into the server's own types. It shows what the API serves and
  nothing else, so access rules, the audit log and caching stay in one place.
- **One command per route.** Every route of the catalog is reached by a
  command; `paapeos_cli::parity::ROUTES` maps them, and tests fail when a
  route has no command, when a command named there does not exist, or when
  [the parity table](../reference/cli-tui-parity.md) misses a route.
- **Screens are drawn from blocks.** Module commands draw the module's
  screen as text, from `/api/v1/ui/{module}`, with a symbol for every state
  so colour is never the only sign. `--json` prints the server's JSON as it
  came: that is the contract for scripts and agents.
- **An interactive interface in the same binary.** `paapeos tui` is built on
  ratatui with the crossterm backend (one code path for the three systems),
  refreshes without blocking keys, and asks before an action.
- **Tokens never on disk unless asked.** The token comes from a flag, a
  variable, a file or a command that prints it (a password manager);
  `paapeos login` checks it before saving and writes the file with mode 600
  on Unix. The client never follows a redirect, so the token only goes to the
  configured server.
- `paapeos call` bridges the MCP tools for agents that cannot speak MCP.

## Consequences

- The command needs a running server; it cannot inspect a homelab on its own.
- A new route needs a command in the same change, or the tests fail.
- A new module or adapter needs no change in the command: it draws blocks.
- Text from providers is printed through a filter that escapes control
  characters and bidirectional overrides, so a provider cannot drive the
  terminal.
- The command is built and tested on Linux, macOS and Windows in CI.

## Alternatives

- **A standalone command that reads the services directly.** It would
  duplicate the adapters' configuration and secrets on every machine, and
  bypass the access rules and the audit log.
- **Only `curl` and `jq` against the API.** Enough for scripts, but no
  readable screens, no confirmation before an action and no token handling.
