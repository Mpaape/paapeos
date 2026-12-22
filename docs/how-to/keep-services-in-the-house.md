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
- node ports and load balancers of the cluster;
- a firewall's port forwards and rules ([ADR 28](../adr/0028-network-services.md)).
  A forward to a reverse proxy counts for every service behind it;
- each service's own page, asked once without credentials: does it ask
  for sign-in, is it an administration page, does it ask for a password
  over plain `http` (`[exposure] probe = false` turns this off).

Without a source of routes, a service is **not known**, never "in the
house".

## 3. Read the Security page

One sentence ("Everything stays in the house", or "2 things to look at"),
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

It refuses, before anything is written, when:

- `[server] public_url` is not set: it could not check that paapeOS
  still answers;
- the reach is wider than the one declared: declare it first;
- the declarations, or the routes in front of the service, cannot be
  read;
- the proxy is not ingress-nginx (its allow-list annotation means
  nothing to Traefik and others, so paapeOS does not count it either);
- routes of several sources lead to the service: a change to one proxy
  would leave the others open;
- an allow-list or a network policy is there that you wrote: paapeOS
  never changes or removes one it did not write;
- an ingress leads to several services, or the service is behind several
  ingresses;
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

### What a check from the house cannot see

The checks run from the paapeOS server. A service still reachable from
there but no longer from a phone on another network segment is a case it
cannot see: try one device after applying.
