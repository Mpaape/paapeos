# How to update paapeOS

paapeOS is one binary and one configuration file. Updating is replacing the
binary (or the image tag); its state file is left as it is.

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

3. **Switch.**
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

4. **Confirm** the running version at the bottom of the navigation, with
   `paapeos version` or with `GET /api/v1/version`.

## Rolling back

Set the previous tag (or binary) again. The state file is not migrated, so
an older version opens it as it is. A version before 0.9 refuses a file with
`[auth]`, `[actions]` or `[state]` (unknown keys are errors): take those
sections out to roll back that far.
