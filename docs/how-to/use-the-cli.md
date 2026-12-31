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

Against a server with an internal certificate authority, `paapeos login` shows
the authority's SHA-256 fingerprint and asks you to compare it with the one a
device already in the house shows (Settings, Certificates). It is then
remembered beside the address. Where nobody can answer, as in a script, give the
authority with `--ca-cert /path/to/ca.pem`: its path is remembered the same way.

The credential in the file is sent to the server the file names, and to no
other: with another `--url`, give a `--token` too. An address without a scheme
is taken as `https://`. A warning says when a credential goes over plain `http`
to another machine.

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
turn colours off; `--lang en|es|pt` picks the language, which is otherwise the
one this system is set to.

## When it does not work

What went wrong is said in your language, with the command that repairs it and a
code to quote; `--verbose` adds what the connection or the server said.

| It says | What to do |
|---|---|
| You are not signed in / no longer accepts this computer | `paapeos login` |
| This device does not know who signs the certificate | `paapeos login`: it shows the fingerprint to compare |
| The certificate is for another name | Use the name the house uses, not another name or the bare address |
| Does not speak https | The port is of a plain `http` server, or of something else |
| You are signed in as … (member), which may not do this | Ask the administrator |
| This program does not fit this server | Update the one that is behind: `paapeos updates` |

## The terminal interface

```sh
paapeos tui
```

It opens on the overview: what is worst, the last 24 hours, and one area a
module. `0` to `9` open an area, `/` searches applications, machines and
actions, `Esc` goes up one level. On a screen, `↑`/`↓` or `j`/`k` choose, `Enter`
opens, `Tab` passes from the figure to the list and back, `f` filters the list
and `x` shows what may be done. `r` reloads, `y` copies the equivalent command,
`?` shows every key and `q` quits. `paapeos status` draws the overview once and
leaves it on the terminal. The same keys work on Linux, macOS and Windows (crossterm). The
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
