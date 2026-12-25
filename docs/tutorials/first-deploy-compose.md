# Tutorial: your first paapeOS with Docker Compose

In this tutorial you run paapeOS on one machine with Docker Compose, point it
at one Prometheus, and open the overview in a browser. It takes about ten
minutes. At the end you will have a working panel and know where its
configuration lives, so you can add the rest of your homelab later.

## What you need

- A machine with Docker and the Compose plugin (`docker compose version`
  answers).
- A Prometheus with `node_exporter` metrics, reachable from that machine. If
  you have none, follow along anyway: the panel starts and says "not
  configured" or shows the error, which is part of what you will learn.
- A copy of this repository (`git clone`), or at least `deploy/compose/` and
  `config.example.toml`.

## 1. Write the configuration

paapeOS reads one TOML file. Start from the smallest file that shows
something:

```sh
cd deploy/compose
cat > config.toml <<'TOML'
[server]
title = "My homelab"

[state]
path = "/var/lib/paapeos/paapeos.redb"

[[services]]
id = "prometheus"
adapter = "prometheus"
url = "http://10.0.0.5:9090"
TOML
```

Replace `http://10.0.0.5:9090` with your Prometheus address. Every section is
optional; a module whose service is missing says "not configured" instead of
showing made-up data. `[state] path` is where the server keeps what you change
in the interface; `compose.yaml` mounts a named volume there.

## 2. Check it

The image carries the server, `paaped`, which can check a file without
starting:

```sh
docker compose run --rm paapeos --config /etc/paapeos/config.toml --check
```

You should see that the configuration is valid. Try a typo, such as
`adaptr = "prometheus"`, and run the check again: unknown keys are an error
that names the line, on purpose.

## 3. Start it

```sh
docker compose up -d
docker compose logs -f paapeos
```

The log says `paapeOS is serving` with the address. It also warns that the
access mode is `open`: anyone who reaches the port can read every page. That
is fine on your own machine for now; the
[how-to on token sign-in](../how-to/enable-token-login.md) closes it.

The container runs read-only, with every Linux capability dropped and the
configuration mounted read-only (see `compose.yaml`). What it may write is the
named volume of its state, so people, devices and settings are still there
after `docker compose up -d` makes the container again. `docker compose down
-v` deletes the volume with them.

## 4. Look at it

Open `http://<machine>:8080`. You see:

- the **Overview**, with one headline (everything is running, or what needs
  you) and how many machines are up;
- **Infrastructure** and **Storage**, filled from Prometheus;
- every other module saying "not configured", each with the block of
  configuration that would fill it.

Reading needs no sign-in here, so plain `http` is enough. Signing in needs
`https`, or a browser on the machine itself at `http://localhost:8080`:
browsers keep a sign-in nowhere else, and the page says so.

The same data is JSON for scripts:

```sh
curl -s http://<machine>:8080/api/v1/infra | head -c 400
```

## 5. Change something

Add a web app that has no adapter, so it shows on the Apps screen and is
checked:

```toml
[[services]]
id = "wiki"
adapter = "web"
url = "https://wiki.homelab.example"
category = "docs"
```

Restart with `docker compose restart paapeos` and open **Apps** and
**Services**.

## What you learned

- paapeOS is one binary and one configuration file; what it keeps is under
  `[state] path`, here on a named volume.
- Every service is one `[[services]]` block with an `adapter`.
- `--check` catches mistakes before the server starts.

## Next steps

- [Add a service](../how-to/add-a-service.md) for every tool you run.
- [Turn on token sign-in](../how-to/enable-token-login.md) before anyone else
  can reach the port.
- [The configuration reference](../reference/configuration.md) lists every
  key.
- Running Kubernetes? [Deploy it in the cluster](first-deploy-kubernetes.md)
  instead.
