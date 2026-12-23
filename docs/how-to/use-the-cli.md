# How to use the command line and terminal interface

`paapeos` is the command line and terminal interface of paapeOS. It runs on
Linux, macOS and Windows and talks to a running server over HTTPS, so it
works from any machine that can reach the server.

## Install it

On Debian and Ubuntu, install the package, which brings the manual pages and
the shell completions too: [install on Debian](install-on-debian.md).

Each release has the command ready to run, as
`paapeos-<version>-<target>.tar.gz` for Linux (`x86_64`/`aarch64-unknown-linux-musl`,
static) and macOS (`x86_64`/`aarch64-apple-darwin`) and
`paapeos-<version>-x86_64-pc-windows-msvc.zip` for Windows. Check it against
`SHA256SUMS` ([Verify a release](verify-a-release.md)), unpack it and put
`paapeos` (`paapeos.exe`) on the `PATH`.

Or build it from source with Rust (1.90 or newer, from
[rustup.rs](https://rustup.rs)):

```sh
cargo install --path crates/paapeos-cli     # from a clone of this repository
```

This installs `paapeos` (`paapeos.exe` on Windows) into `~/.cargo/bin`
(`%USERPROFILE%\.cargo\bin` on Windows), which rustup puts on the `PATH`.
CI also builds it for Linux, macOS and Windows on every push and keeps the
binaries as workflow artifacts.

## Sign in

```sh
paapeos login --url https://paapeos.homelab.example
```

It shows a code and an address: open the address on a device where you are
signed in, enter the code and approve. This computer then gets a credential of
its own, and the address and that credential are saved in the user
configuration file. No token is asked for ([sign in on a new
device](sign-in-on-a-new-device.md)). The file is:

| System | File |
|---|---|
| Linux, BSD | `~/.config/paapeos/config.toml` (or under `$XDG_CONFIG_HOME`) |
| macOS | `~/Library/Application Support/paapeos/config.toml` |
| Windows | `%APPDATA%\paapeos\config.toml` |

On Unix it is created readable only by you (mode 600).

To sign in with an API token instead, `--prompt` asks for it without echoing
it. It is checked against the server (`/api/v1/whoami`), and nothing is
written for a token the server refuses. To keep the token in a password
manager, save a command that prints it:

```sh
paapeos login --url https://paapeos.homelab.example --token-cmd "pass show homelab/paapeos"
```

Against a server with an internal certificate authority, add
`--ca-cert /path/to/ca.pem` when signing in. The file's path is remembered
beside the address, so the commands that follow need neither.

In open mode the commands that only read work without signing in: set
`PAAPEOS_URL` (or `--url`) and go.

## Read

```sh
paapeos status                 # the overview
paapeos infra                  # one module, drawn as text
paapeos history wiki           # one service's health samples
paapeos infra --json | jq .    # the server's JSON, for scripts
```

Every state carries a symbol (`●` up, `▲` degraded, `✖` down, `○` unknown),
so colour is never the only sign. `--no-color`, `NO_COLOR=1` and `TERM=dumb`
turn colours off; `--lang en|es|pt` picks the language.

## The terminal interface

```sh
paapeos tui
```

`↑`/`↓` or `j`/`k` move, `Tab` switches module, `Enter` opens the highlighted line, `/` filters,
`r` reloads, `y` copies the equivalent command, `?` shows every key and `q`
quits. The same keys work on Linux, macOS and Windows (crossterm). The
interface refuses to start without a terminal or with `TERM=dumb`, and
suggests `paapeos ui <module>`.

## Act

```sh
paapeos restart apps/deployment/wiki      # asks first; --yes skips it
```

Needs an operator token; see [allow the restart action](allow-restart.md).

## Shell completion

```sh
paapeos completions bash > ~/.local/share/bash-completion/completions/paapeos
paapeos completions zsh > "${fpath[1]}/_paapeos"
paapeos completions fish > ~/.config/fish/completions/paapeos.fish
paapeos completions powershell >> $PROFILE
```

Every command, option, variable and exit code is in
[the CLI reference](../reference/cli.md); the keys of the terminal interface
are explained in [its design](../explanation/tui-design.md).
