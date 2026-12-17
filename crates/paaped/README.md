# paaped

The paapeOS server: one binary that reads the configuration file, builds the
configured adapters and serves the web interface, the JSON API and the MCP
endpoint.

## Place in the architecture

`paaped` is the composition root of the hexagon. It is the only crate that
knows every other one:

```text
paaped ──> paapeos-providers  (registry::build: adapters from [[services]])
       ──> paapeos-store      (audit log and health history from [state])
       ──> paapeos-app        (Service, the use cases)
       ──> paapeos-web        (router, auth, [server])
```

It holds no logic of its own beyond reading the file, wiring the parts and
sampling the health of every service in the background.

## Usage

```sh
paaped --config /etc/paapeos/config.toml      # serve (PAAPEOS_CONFIG also works)
paaped --config config.toml --check           # validate the file and exit
paaped --adapters                             # list the adapters this build ships
paaped token new --name ci --role viewer      # create an API token
printf '%s' "$TOKEN" | paaped token hash      # hash a token you already have
sudo paaped install [--config PATH] [--dry-run]   # install and start it as a service
sudo paaped uninstall [--purge] [--dry-run]       # remove the service
```

`install` and `uninstall` end with 0 when done, 1 when a step failed (what
the run did is undone, and the message says what was left) and 4 when they
refused before changing anything. See
[run as a service](../../docs/how-to/run-with-systemd.md).

`--check` refuses unknown keys, unknown adapters, missing URLs and tokens an
adapter would ignore, with a message that names the entry. See
[the configuration reference](../../docs/reference/configuration.md) and
[the first deployment with Docker Compose](../../docs/tutorials/first-deploy-compose.md).
