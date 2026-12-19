# How to install paapeOS on Debian and Ubuntu

The packages are a convenience: they wrap the same static binaries that run
on any Linux, so nothing in paapeOS needs Debian.

Each release has three packages, for `amd64` and `arm64`. Install the ones a
machine needs:

| Package | What it brings |
|---|---|
| `paapeos` | The `paapeos` command, its terminal interface, manual pages and completions for bash, zsh and fish |
| `paapeos-server` | The server (`paaped`) as the systemd service `paapeos` |
| `paapeos-agent` | The machine agent as the systemd service `paapeos-agent` |

The binaries are static, so the packages work on Debian 12 and 13 and on
Ubuntu 24.04, where CI installs them, and need nothing else from the system.
Download the packages and `SHA256SUMS` from the release and
[verify them](verify-a-release.md) first:

```sh
sha256sum --check --ignore-missing SHA256SUMS
```

## The command

```sh
sudo apt install ./paapeos_<version>_amd64.deb
paapeos login --url https://paapeos.homelab.example
paapeos status
paapeos tui
```

It works over SSH, on a machine without a screen. `man paapeos` lists every
command, and each has its page: `man paapeos-pool-enroll`. For scripts, add
`--json`. More in [the command line guide](use-the-cli.md).

## The server

```sh
sudo apt install ./paapeos-server_<version>_amd64.deb
paapeos --url http://127.0.0.1:8080 --token-file /etc/paapeos/operator.token status
```

It starts at once and listens **only on this machine**, with token sign-in
already on. The package creates `/etc/paapeos/operator.token` once, mode
`0600` and owned by root, with 64 random hexadecimal characters. Read it as
root; an update never replaces it. Declare your services
in `/etc/paapeos/config.toml`; every key is in
`/usr/share/doc/paapeos-server/config.example.toml`. Then:

```sh
paaped --check                       # says what is wrong, if anything
sudo systemctl restart paapeos
journalctl -u paapeos -f
```

Keep sign-in on before it listens on your network. Add people with
`paaped token new --name me --role operator`, paste the entries it prints into
the configuration, and set `listen = "0.0.0.0:8080"` under `[server]`
([turn on token sign-in](enable-token-login.md)).

## A machine of the pool

An operator creates a token with `paapeos pool enroll`
([enrol a machine](enroll-a-machine.md)). On the new machine:

```sh
sudo apt install ./paapeos-agent_<version>_amd64.deb
sudo -u paapeos-agent env PAAPEOS_AGENT_DIR=/var/lib/paapeos-agent \
  PAAPEOS_ENROLMENT_TOKEN='paapeos_enrol_...' \
  paapeos-agent join --url https://paapeos.homelab.example
sudo systemctl enable --now paapeos-agent
```

The package makes the `paapeos-agent` user, without privileges, and its
directory. The service is not enabled before the machine joins.

## Update and remove

Install the newer package the same way. Your configuration is kept; the
server restarts by itself, while the agent waits for
`sudo systemctl restart paapeos-agent`, because a restart ends the tasks it
runs.

`sudo apt remove` keeps the configuration and the state. `sudo apt purge`
deletes the configuration and the agent's credential, but leaves the server's
state (the audit log and the history) in `/var/lib/private/paapeos`, to be
removed by hand.

## Build the packages yourself

```sh
rustup target add x86_64-unknown-linux-musl     # and: apt install musl-tools
cargo build --release --locked --target x86_64-unknown-linux-musl \
  -p paaped -p paapeos-cli -p paapeos-agent
bin=target/x86_64-unknown-linux-musl/release
packaging/debian/build.sh <version> amd64 $bin $bin debs
```
