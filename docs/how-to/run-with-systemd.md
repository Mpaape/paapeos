# How to run paapeOS as a service

Run the server's binary directly on a machine, without containers, started
at boot by the system: systemd or OpenRC on Linux, launchd on macOS, a
Windows service. On Debian and Ubuntu, [the packages](install-on-debian.md)
do this too.

1. On Linux, download `paaped-amd64` or `paaped-arm64` (static) and
   `SHA256SUMS` from the release, check it
   ([verify a release](verify-a-release.md)) and name it `paaped`:

   ```sh
   sha256sum --check --ignore-missing SHA256SUMS
   mv paaped-amd64 paaped && chmod +x paaped
   ```

   Releases do not carry the server for macOS and Windows yet: build it
   with Rust (1.90 or newer) from a clone of this repository,
   `cargo build --release --locked -p paaped`.

2. Install it, as root or administrator (`--dry-run` first shows the plan
   and changes nothing):

   ```sh
   sudo ./paaped install
   ```

   On Windows, in an elevated PowerShell: `.\paaped.exe install`.

It copies the binary to `/usr/local/bin` (or `C:\Program Files\paapeOS`),
writes a first configuration if there is none, and starts the service. That
configuration answers only on this machine (`127.0.0.1:8080`) and keeps
the state (audit log, history) on disk. An existing configuration is never
overwritten; `--config PATH` puts it elsewhere.

| System | Service | Runs as | Configuration | State |
|---|---|---|---|---|
| Linux, systemd | `paapeos.service` | a dynamic user | `/etc/paapeos/config.toml` | `/var/lib/paapeos` |
| Linux, OpenRC | `/etc/init.d/paapeos` | `paapeos` | `/etc/paapeos/config.toml` | `/var/lib/paapeos` |
| macOS | `/Library/LaunchDaemons/paapeos.plist` | `_paapeos` (hidden) | `/Library/Application Support/paapeos/config.toml` | `.../paapeos/data` |
| Windows | the service `paapeos` | `NT SERVICE\paapeos` | `C:\ProgramData\paapeos\config.toml` | `C:\ProgramData\paapeos` |

Nobody signs in as these accounts and none has a password; the state
directory is readable only by the service (on Windows: by it, SYSTEM and
the administrators). The logs are in the journal (`journalctl -u
paapeos`), or in `paaped.log` in the state directory on the other systems.

After you edit the configuration, check it and restart, or simply run
`install` again, which is also how you **upgrade** to a new binary:

```sh
paaped --check --config /etc/paapeos/config.toml
sudo ./paaped install
```

Before listening on the network, [turn on token sign-in](enable-token-login.md).
Token files named in the configuration must be readable by the service's
account; under systemd, `LoadCredential=` is a good way to hand them over.

## Remove it

```sh
sudo paaped uninstall           # the service and the binary; configuration and state stay
sudo paaped uninstall --purge   # also the configuration, the state and the account
```

Both commands print their plan, then each step as it runs. They end with
0 when done, 1 when a step failed (what the run did is undone, and the
message says what was left) and 4 when they refused before changing
anything: not root or administrator; on Linux with neither systemd nor
OpenRC (it says what to start at boot by hand); a package of the system
already installs `paapeos.service`; or a directory it would write in can be
written by users other than root. The unit files it writes are those of
[`deploy/`](../../deploy): `systemd/paapeos.service`,
`openrc/paapeos.openrc` and `launchd/paapeos.plist`.
