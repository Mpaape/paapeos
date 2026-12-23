# How to add a service

Add one `[[services]]` block for a service of a kind paapeOS already knows.
Nothing is compiled.

1. Find the adapter for it:

   ```sh
   paaped --adapters
   ```

   or `GET /api/v1/adapters`, or [the adapter reference](../reference/adapters.md),
   which also lists each adapter's options and whether it needs a `url` and a
   `token_file`.

2. Add the block to the configuration file:

   ```toml
   [[services]]
   id = "hub"
   name = "Model hub"
   adapter = "hf-hub"
   url = "http://hub.homelab.example:8080"
   token_file = "/etc/paapeos/secrets/hub-token"
   runs_on = "storage server"
   category = "ai"
   health_path = "/readyz"

   [services.options]
   author = "your-user"
   ```

   Only `id` and `adapter` are required. Every key is described in
   [the configuration reference](../reference/configuration.md#services).

3. If the adapter reads a token, put the token alone in a file readable by
   the server (a Kubernetes Secret mounted as a file, or a file of mode 600)
   and point `token_file` at it. Never put the token itself in the
   configuration. A `token_file` on an adapter that sends no token
   (`vaultwarden`, `web`) is refused, so a token is never ignored in silence.

4. Check the file with the version you run:

   ```sh
   paaped --config config.toml --check
   ```

   An unknown adapter, a missing address, an unknown option or a second
   service for a capability that takes only one (`machines`, `alerts`,
   `checks`, `cluster`, `volumes`, `vault`) is an error that names the
   service.

5. Restart paapeOS (on Kubernetes, `kubectl apply -k` rolls the pod), then
   open **Services**: the new service is listed with its adapter, the modules
   it feeds and whether it answers. Its data shows on those modules.

## A service with no adapter

Services paapeOS cannot read still belong on the map. Use `adapter = "web"`:
the service is listed and checked, and nothing is read from it. With a
`category`, it is also a tile on the Apps screen.

```toml
[[services]]
id = "wiki"
adapter = "web"
url = "https://wiki.homelab.example"
category = "docs"
```

## Example: machines without Kubernetes or Prometheus

Run [`node_exporter`](https://github.com/prometheus/node_exporter) on each
machine you want figures of, and list them; a device that cannot run it is
only asked whether a port answers.

```toml
[[services]]
id = "nodes"
adapter = "node-list"
[services.options]
nodes = ["nas=http://192.0.2.11:9100", "router=tcp://192.0.2.1:22"]
```

A machine that is also read through Prometheus shows twice: list it in one of
the two. See [the adapters reference](../reference/adapters.md#node-list).

## Moving from `[providers]`

The older `[providers.*]` blocks still work but are deprecated: `paaped`
logs a warning and reads each block as the `[[services]]` entry with the same
id (`prometheus`, `alertmanager`, `gatus`, `kubernetes`, `vaultwarden`,
`openai`, `huggingface` as `hf-hub`, `forgejo`, `plex`). Replace each block
with its `[[services]]` equivalent; their keys are listed in
[the configuration reference](../reference/configuration.md#providers-deprecated).

## A kind of service paapeOS does not know

That needs a new adapter: see [the first adapter tutorial](../tutorials/first-adapter.md).
