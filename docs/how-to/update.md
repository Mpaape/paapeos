# How to update paapeOS

paapeOS is one binary, one configuration file and one state file. Updating is
replacing the binary (or the image tag). The new version opens the state file
as it is, and may write in it what an older one does not know: a copy made
before the update is the way back that always works.

1. **Read the changes.** [CHANGELOG.md](../../CHANGELOG.md) lists what each
   version adds, changes, deprecates and removes. Versions follow semantic
   versioning: within a major version, a configuration file that worked keeps
   working.

2. **Check your configuration with the new version** before switching.
   Unknown keys are an error, on purpose: a typo fails at start instead of
   being silently ignored.

   ```sh
   docker run --rm -v "$PWD/config.toml:/etc/paapeos/config.toml:ro" \
     ghcr.io/mpaape/paapeos:<new version> --config /etc/paapeos/config.toml --check
   ```

3. **Stop the server and copy its state.** Copy the file of `[state] path`
   and what stands beside it with the same beginning (`state.redb.artifacts`,
   `state.redb.bundles`, `state.redb.programs`), and the configuration file.
   Never copy while the server runs. The copy opens everything the server
   does: keep it readable by the server's account only.

   ```sh
   sudo systemctl stop paapeos
   sudo cp -a /var/lib/paapeos /var/lib/paapeos.before
   ```

4. **Switch.**
   - **Kubernetes:** change the image tag in `deploy/kubernetes/paapeos.yaml`
     and `kubectl apply -k deploy/kubernetes`. The deployment uses
     `strategy: Recreate`: the old pod stops before the new one starts,
     because the state file has a single writer. Expect a few seconds
     without the panel. The server finishes in-flight requests on `SIGTERM`.
   - **Docker Compose:** change the tag in `compose.yaml`, then
     `docker compose up -d`.
   - **Debian package:** `sudo apt install ./paapeos-server_<new version>_amd64.deb`;
     your configuration is kept and the service restarts.
   - **systemd:** replace `/usr/local/bin/paaped` and
     `systemctl restart paapeos`.

5. **Confirm** the running version at the bottom of the navigation, with
   `paapeos version` or with `GET /api/v1/version`.

## From 0.15.0 to 0.16.0

Whoever is signed in stays signed in, with the same role, and tokens,
programs, agents and the clients of 0.15.0 go on working. Look at these
before you switch; `--check` of a version after 0.16.0 notes the first two and
the application:

- **A server whose `[server] public_url` is `https` refuses plain http**
  ([`https_required`](../reference/errors.md#https_required)). Give programs
  and machine agents that call an `http://` address inside the network the
  `https` one.
- **The reverse proxy must say `X-Forwarded-Proto: https`.** With two proxies
  in a row, see that the second keeps what the first said. If it says `http`,
  the command line, the applications and the agents are answered "Use HTTPS"
  though they do, and an old browser cannot send its forms. The server's log
  names the proxy. To see what
  a program gets, from another computer:

  ```sh
  curl -i https://paapeos.homelab.example/api/v1/version
  ```

  It must answer `200`; `400` means that the proxy does not say it.
- **"Initial setup" on the sign-in page of a server you already use** means
  that nothing says an administrator was ever here: none is signed in, and
  none did anything the audit log keeps (0.16.0 itself says it also when they
  had only signed out). Nothing was lost: choose **Sign in
  with a token**, or run the line it shows and name yourself
  (`paaped approve <code> --user <you>`).
- The default theme is another one, and the server downloads its Android
  application from the project's release. `[interface] theme = "auto"` and
  `[updates] keep_clients = false` keep both as they were.

## Rolling back

Stop the server, put the copy of the state and the configuration file back,
and set the previous tag (or binary). What was done since the copy is lost, a
device revoked since is signed in again: revoke it once more under **Devices**.

```sh
sudo systemctl stop paapeos
sudo mv /var/lib/paapeos /var/lib/paapeos.after
sudo cp -a /var/lib/paapeos.before /var/lib/paapeos
```

A version older than 0.19.0 does not know [two-step
verification](sign-in-on-a-new-device.md#with-a-code-of-an-authenticator-app-too): it
asks everybody for the password alone, until the newer one runs again.

### Without the copy, from 0.16.0 to 0.15.0

0.15.0 opens the state file of 0.16.0, but does not know all that is in it.
While 0.16.0 still runs:

1. **If an account of the identity provider was given to somebody in Settings**,
   go back to the version of the settings before the first one, in **Settings →
   History** or with `paapeos settings restore <version>`. After 0.16.0, taking
   the account out is enough.
   Otherwise 0.15.0 does not start: "the saved settings
   cannot be read: unknown field `accounts`". It then proposes `paaped settings
   reset`, which **forgets every user, role and service added in Settings**
   and signs those users out: use it last.
2. **Take the new keys out of the configuration file**: `[forward_auth]`,
   `local_networks`, `keep_clients`, `accounts` and `confirm`. 0.15.0 names the
   one it does not know and does not start. It also needs a token in
   `[[auth.tokens]]` when `mode = "token"`.

A device that signed out, or whose approval was undone, stays out when a version
after 0.16.0 wrote it: 0.15.0 asks it to sign in again. One of 0.16.0 itself is
signed in again: revoke it under **Devices**.

Then set the previous tag (or binary). Themes and arrangements of the home
that were saved in 0.16.0 are read as the default ones.

### Before 0.9

A version before 0.9 refuses a file with `[auth]`, `[actions]` or `[state]`
(unknown keys are errors): take those sections out to roll back that far.
