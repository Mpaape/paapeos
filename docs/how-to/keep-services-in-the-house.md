# Keep services in the house, and open one on purpose

Goal: every service is reachable from the local network only, paapeOS
shows anything that publishes one further, and opening a service through
a VPN or to the internet is a deliberate, recorded choice. The decision is
[ADR 33](../adr/0033-certificates-and-reach.md).

## 1. Say what the house is

```toml
[exposure]
house_domains = ["home.example.org"]
house_networks = ["192.0.2.0/24"]
vpn_networks = ["100.64.0.0/10"]   # the addresses your VPN gives devices
```

## 2. Let paapeOS see what publishes services

Security compares each service's declared reach with what it observes,
read only:

- a cluster's ingresses (the `kubernetes` adapter): their names, the
  addresses their controller answers on, sign-in annotations
  (`nginx.ingress.kubernetes.io/auth-url`, a Traefik middleware with
  `auth` in its name, or `paapeos.org/sign-in` on the ingress), the
  allow-list annotation, and whether the controller sees the client's own
  address. An ingress class with `tunnel` or `cloudflare` in its name is a
  tunnel route, published to the internet;
- the routers of a Traefik outside a cluster (the
  [`traefik`](../reference/adapters.md#traefik) adapter), and the sites of a
  Caddy (the [`caddy`](../reference/adapters.md#caddy) adapter), below;
- the daemons of [tunnels](#tunnels) outside a cluster, `cloudflared` and
  frp's client, below;
- node ports and load balancers of the cluster;
- a firewall's port forwards and rules ([ADR 28](../adr/0028-network-services.md)).
  A forward to a reverse proxy counts for every service behind it;
- each service's own page, asked once without credentials: does it ask
  for sign-in, is it an administration page, does it ask for a password
  over plain `http` (`[exposure] probe = false` turns this off).

Without a source of routes, a service is **not known**, never "in the
house".

### A Traefik outside a cluster

```toml
[[services]]
id = "proxy"
adapter = "traefik"
url = "http://192.0.2.30:8080"        # its API

[services.options]
addresses = ["192.0.2.30:443"]        # where the proxy answers
```

Turn the API on in Traefik (`api`, with `insecure = true` for port 8080, or
a router of your own to `api@internal`).

**Keep that API on a closed network.** As it comes it asks nobody to sign
in, and it tells whoever reaches it every host name, every address behind
the proxy and how each is guarded. Let only paapeOS's machine reach the
port: publish it on `127.0.0.1` when both run on one machine, or allow one
address in the firewall. Never forward it from the router. When it has to
cross a network you share, put a `basicAuth` and HTTPS in front of it and
give paapeOS the user (`username`) and the password (`token_file`).

### A Caddy

```toml
[[services]]
id = "proxy"
adapter = "caddy"
url = "http://127.0.0.1:2019"         # its admin API

[services.options]
addresses = ["192.0.2.30:443"]        # where the proxy answers
```

The admin API is on as Caddy comes, on `localhost:2019`, so this is all it
takes when paapeOS runs on the same machine.

**Never open port 2019 to a network.** That API asks nobody to sign in, and
whoever reaches it can change everything: publish any address, read the
secrets in the configuration, or stop Caddy. When paapeOS runs on another
machine, leave the API on `localhost` and put a site of Caddy's own in front
of it, with HTTPS, a password, and only paapeOS's machine let in:

```caddyfile
caddy-admin.home.example.org {
	@others not remote_ip 192.0.2.15      # paapeOS's machine
	abort @others
	basic_auth {
		paapeos <what `caddy hash-password` prints>
	}
	reverse_proxy localhost:2019 {
		header_up Host localhost:2019
	}
}
```

The `header_up` line is needed: on `localhost` the API answers only requests
that name it so (`host not allowed` otherwise). Then
`url = "https://caddy-admin.home.example.org"`, with `username = "paapeos"`
in the options and the password in the file `token_file` names.

In a container, `localhost` is the container's own. Set `admin :2019` in
the Caddyfile and publish the port on the machine's loopback only
(`-p 127.0.0.1:2019:2019`). Every container on the same Docker network can
then reach the API, so give Caddy's only containers you trust with it, or
use the site above.

### Tunnels

A tunnel needs no port forward: its daemon calls out, and someone else's
server takes the visitors in. So a firewall shows nothing, and the daemon
is what to ask. paapeOS reads it and changes nothing: what a tunnel
publishes is taken off in the tunnel.

For [`cloudflared`](../reference/adapters.md#cloudflared), give it a
metrics address paapeOS can reach (`--metrics 192.0.2.30:20241`):

```toml
[[services]]
id = "cloudflare-tunnel"
adapter = "cloudflared"
url = "http://192.0.2.30:20241"
```

That server asks nobody to sign in and tells every host name and address
behind the tunnel: let only paapeOS's machine reach it, and never publish
it through the tunnel itself.

For [frp](../reference/adapters.md#frp), turn on the web server of the
client, with a password, in `frpc.toml`:

```toml
webServer.addr = "192.0.2.30"
webServer.port = 7400
webServer.user = "paapeos"
webServer.password = "a long one"
```

```toml
[[services]]
id = "frp-client"
adapter = "frp"
url = "http://192.0.2.30:7400"
token_file = "/etc/paapeos/frpc-password"

[services.options]
username = "paapeos"
```

That web server can rewrite the client's configuration and stop it, and
sends the password as it is without `webServer.tls`: keep it on a closed
network.

A tunnel is matched with a service by the host name it answers for, or by
where it sends: the same address and port as the service's `url`. A daemon
writes its own machine as `localhost`. paapeOS knows which machine that is
when `url` has its IP; with the daemon on paapeOS's own machine, or behind
a name, say it with `machine = "192.0.2.30"` under `[services.options]`.
In a container, `localhost` is the container's own, not the machine's.

## 3. Read the Security page

One sentence ("Every service is reached as declared", or "panel answers to the internet"),
then the list with the correction next to each finding, then what is not
known, then every service. `paapeos security` shows the same; MCP has the
`security` tool.

## 4. Open a service on purpose

```sh
paapeos security declare wiki internet --reason "family abroad" --days 30
```

Opening beyond the house needs an operator, a reason, a confirmation, and
sign-in seen in front of the service (on its route, or its own sign-in
page). It is recorded with your name and the time, and ends by itself
after `--days`. It changes no network: it changes what Security expects.
`paapeos security declare wiki house` takes it back.

## 5. Apply a reach (optional, off by default)

```toml
[exposure]
apply = true
```

and grant the cluster role `create`, `update`, `delete` on
`networking.k8s.io` `networkpolicies` and `patch` on `ingresses`, only
where you want it (see `deploy/kubernetes/paapeos.yaml`, the
`paapeos-reach` role). Then:

```sh
paapeos security apply wiki
```

paapeOS shows the exact change first: a `NetworkPolicy` named
`paapeos-reach-<service>` that lets the house's networks, the ingress
controller's namespace and the service's own namespace reach the
service's own ports, and ingress-nginx's allow-list annotation, each as
it is and as it would be, and who loses access. Namespaces that must keep
reaching the service (a metrics scraper, a tunnel's connector) go in
`[exposure] allow_namespaces`. After you agree it writes them, checks
that the service and paapeOS itself still answer as they did before (a
new 401, 403 or 404 counts as broken), and puts everything back by itself
when one does not, even if your command gave up waiting; a change left
unchecked when the server stopped is put back at its next start.

### Through a Traefik outside a cluster

Add to its entry the directory its file provider watches
(`--providers.file.directory`), as paapeOS's machine sees it, and say that
Traefik sees who connects:

```toml
[services.options]
dynamic_dir = "/etc/traefik/dynamic"
sees_clients = true                   # read "The proxy trap" first
```

paapeOS needs to write there, and Traefik to read what it writes. As a
systemd service it runs as a user of its own and sees the system read
only: make the directory writable for a group, and let the service in with
`systemctl edit paapeos`:

```ini
[Service]
SupplementaryGroups=traefik-dynamic
ReadWritePaths=/etc/traefik/dynamic
```

What it writes is one file, `paapeos-reach-<service>.toml`: a copy of the
router that leads to the service, just above it, that lets in only the
house's networks. Your own files are never touched, and removing that one
gives your router back.

### Through a Caddy

Say that Caddy sees who connects, and nothing more:

```toml
[services.options]
sees_clients = true                   # read "The proxy trap" first
```

paapeOS puts one handler, `paapeos-reach-<service>`, first in the site that
leads to the service. It answers 403 to whoever is outside the house's
networks. The rest of the configuration is not changed, and undoing it
gives back the same configuration.

**A reload drops it.** The change is made to the configuration Caddy runs,
not to your Caddyfile: `caddy reload`, or a restart that reads the
Caddyfile, opens the service again. paapeOS says so when it shows the
change, and Security shows the finding again at its next look; apply it
again then. To keep it for good, write it in the site yourself:

```caddyfile
@outside not remote_ip 192.0.2.0/24
abort @outside
```

In a site made of `handle` blocks, Caddy runs that `abort` after them, too
late. Put it in a block of its own, before the others:

```caddyfile
handle @outside {
	abort
}
```

### When it refuses

It refuses, before anything is written, when:

- `[server] public_url` is not set: it could not check that paapeOS
  still answers;
- the reach is wider than the one declared: declare it first;
- the declarations cannot be read, or not every proxy and tunnel answered:
  the service might stay open through the silent one. The same when one you
  may not see leads to the service;
- the cluster's proxy is not ingress-nginx (its allow-list annotation
  means nothing to Traefik and others, so paapeOS does not count it
  either), or the Traefik outside it has no `dynamic_dir`;
- routes of several sources lead to the service: a change to one proxy
  would leave the others open;
- an allow-list, a network policy or a file is there that you wrote:
  paapeOS never changes or removes one it did not write;
- an ingress or a host leads to several services, or the service is behind
  several ingresses, routers or sites;
- the router leads to Traefik itself (`api@internal`);
- the service's pods use the machine's network (`hostNetwork`), which a
  network policy does not cover.

### The proxy trap

An address allow-list is only as good as the address the proxy sees.
Behind a load balancer that rewrites the source
(`externalTrafficPolicy: Cluster`, a NAT, a tunnel), every client looks
like a node of the cluster: an allow-list of house networks then lets the
whole internet in, or locks everyone out. paapeOS refuses to apply one
unless it saw that the client's address is kept: the controller's
service has `externalTrafficPolicy: Local`, or the annotation
`paapeos.org/proxy-protocol: "true"` when the proxy protocol carries it.
When it is not known, it refuses too.

A Traefik outside a cluster or a Caddy cannot say, so you do, with
`sees_clients = true`. Before you write it, open one service from two
devices, one of them on another network, and look at the proxy's access log
(in Caddy, `log` in the site, and `remote_ip` in what it writes): it must
show each device's own address. A container whose port Docker
publishes may see Docker's gateway instead, for every client or for those
over IPv6.

### What a check from the house cannot see

The checks run from the paapeOS server. A service still reachable from
there but no longer from a phone on another network segment is a case it
cannot see: try one device after applying.
