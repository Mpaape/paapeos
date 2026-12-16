# How to run paapeOS with systemd

Run the static binary directly on a Linux machine, without containers. On
Debian and Ubuntu, [the packages](install-on-debian.md) do all of this.

1. Download `paaped-amd64` or `paaped-arm64` and `SHA256SUMS` from the
   release, check the binary and install it:

   ```sh
   sha256sum --check --ignore-missing SHA256SUMS
   sudo install -m 755 paaped-amd64 /usr/local/bin/paaped
   ```

2. Put the configuration at `/etc/paapeos/config.toml` (start from
   `config.example.toml`) and check it:

   ```sh
   sudo install -d /etc/paapeos
   sudo cp config.example.toml /etc/paapeos/config.toml   # then edit it
   paaped --config /etc/paapeos/config.toml --check
   ```

3. Install and start the unit:

   ```sh
   sudo cp deploy/systemd/paapeos.service /etc/systemd/system/
   sudo systemctl daemon-reload
   sudo systemctl enable --now paapeos
   journalctl -u paapeos -f
   ```

The unit runs the server as a dynamic user with no capabilities, a read-only
system and a private `/tmp`. To keep the audit log and the health history,
set `path = "/var/lib/paapeos/state.redb"` under `[state]`; the unit makes
that directory (`StateDirectory=paapeos`), readable only by the service.

Token files named in the configuration must be readable by the service's
dynamic user; `LoadCredential=` is a good way to hand them over.
