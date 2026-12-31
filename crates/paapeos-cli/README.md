# paapeos-cli

`paapeos`, the command line and terminal interface of paapeOS, for Linux,
macOS and Windows.

## Place in the architecture

`paapeos-cli` is a front end, like the web interface, but it runs on the
reader's machine and talks to the server over HTTP through
`paapeos-client`. It shows what the JSON API serves and nothing else.

```text
paapeos ──> paapeos-client ──HTTP──> paaped
```

- Module commands (`paapeos machines`, `paapeos storage`...) draw the same
  screens as the web interface (`/api/v1/ui/{module}`) as text, with the
  `render` module: aligned tables, bars for meters, a symbol with every state
  so colour is never the only sign.
- `--json` prints the server's JSON as it came: the contract for scripts and
  agents.
- `paapeos tui` is an interactive interface on ratatui and crossterm: one
  figure a screen, drawn in cells, and the list one key behind it.
  `paapeos status` draws its overview once on a terminal.
- `parity` maps every route of the server's catalog to a command; a test
  fails when a route has no command.

## Example

```sh
export PAAPEOS_URL=https://paapeos.homelab.example
paapeos login                 # asks for a token, checks it and saves it
paapeos status                # the overview as text
paapeos machines --json | jq . # the raw JSON
paapeos restart media/deployment/player
paapeos tui
```

See [the CLI reference](../../docs/reference/cli.md) for every command and
option, and [the how-to](../../docs/how-to/use-the-cli.md) for installing it on
each system.
